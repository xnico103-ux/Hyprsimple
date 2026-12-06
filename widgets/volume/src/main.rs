//! Widget : volume de sortie audio. Interroge `wpctl` (PipeWire), sinon `pactl`.
//! Sans aucun des deux, il reste silencieux. Classe « muted » quand le son est coupé.
use protocols::{socket_path, Message, API_VERSION};
use std::io::Write;
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

/// Intervalle de repli quand l'audio ne sait pas prévenir.
const POLL: Duration = Duration::from_secs(3);

const NAME: &str = "volume";

/// Analyse la sortie de `wpctl get-volume` : « Volume: 0.45 » ou « Volume: 0.45 [MUTED] ».
fn parse_wpctl(out: &str) -> Option<(u32, bool)> {
    let rest = out.trim().strip_prefix("Volume:")?.trim();
    let v: f64 = rest.split_whitespace().next()?.parse().ok()?;
    Some(((v * 100.0).round() as u32, rest.contains("[MUTED]")))
}

/// Analyse `pactl get-sink-volume` (« ... / 45% / ... ») et `pactl get-sink-mute` (« Mute: yes »).
fn parse_pactl(vol: &str, mute: &str) -> Option<(u32, bool)> {
    let pct = vol
        .split('/')
        .find_map(|p| p.trim().strip_suffix('%')?.trim().parse::<u32>().ok())?;
    Some((pct, mute.contains("yes")))
}

fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = protocols::proc::output(Command::new(cmd).args(args), Duration::from_secs(2)).ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

fn read_volume() -> Option<(u32, bool)> {
    if let Some(o) = run("wpctl", &["get-volume", "@DEFAULT_AUDIO_SINK@"]) {
        if let Some(r) = parse_wpctl(&o) {
            return Some(r);
        }
    }
    let v = run("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])?;
    let m = run("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).unwrap_or_default();
    parse_pactl(&v, &m)
}

fn render(pct: u32, muted: bool) -> (String, Option<String>) {
    if muted {
        (format!("VOL muet ({pct}%)"), Some("muted".into()))
    } else {
        (format!("VOL {pct}%"), None)
    }
}

fn send(s: &mut UnixStream, m: &Message) -> std::io::Result<()> {
    let mut line = serde_json::to_string(m).map_err(std::io::Error::other)?;
    line.push('\n');
    s.write_all(line.as_bytes())
}

/// Événements « sink » / « server » de `pactl subscribe` (PipeWire-pulse ou PulseAudio) : l'audio
/// prévient lui-même quand le volume ou la sortie par défaut change, sans interrogation périodique.
fn is_sink_event(line: &str) -> bool {
    line.contains(" on sink #") || line.contains(" on server")
}

/// Lance `pactl subscribe` ; chaque événement utile envoie un `()`. `None` si pactl est absent.
/// Tue `pactl subscribe` quand la session se termine (sinon il resterait jusqu'à son prochain écrit) ;
/// si le widget meurt sans passer par ici, `PR_SET_PDEATHSIG` (ci-dessous) prend le relais.
struct Guard(Child);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn subscribe() -> Option<(Guard, Receiver<()>)> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new("pactl");
    cmd.arg("subscribe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Le superviseur peut tuer le widget sans que `Guard` s'exécute (SIGKILL) : on demande au
    // noyau d'arrêter `pactl` dès que notre processus disparaît, quelle que soit la cause.
    // SAFETY: `prctl` est async-signal-safe et ne touche à aucune mémoire de Rust.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if is_sink_event(&l) && tx.send(()).is_err() {
                break;
            }
        }
        // Fin du flux : le récepteur voit la déconnexion et repasse en interrogation lente.
    });
    Some((Guard(child), rx))
}

fn session() -> std::io::Result<()> {
    let mut s = UnixStream::connect(socket_path())?;
    send(
        &mut s,
        &Message::Hello {
            widget: NAME.into(),
            api: API_VERSION,
        },
    )?;
    let mut last = None;
    let mut events = subscribe();
    loop {
        if let Some(cur) = read_volume() {
            if last != Some(cur) {
                let (text, class) = render(cur.0, cur.1);
                send(
                    &mut s,
                    &Message::Update {
                        widget: NAME.into(),
                        text,
                        class,
                    },
                )?;
                last = Some(cur);
            }
        }
        match &events {
            // Attente sans réveil jusqu'au prochain événement, puis on regroupe la rafale
            // (un glissement de curseur en envoie des dizaines) avant de relire.
            Some((_, rx)) => {
                if rx.recv().is_err() {
                    events = subscribe();
                    std::thread::sleep(POLL);
                    continue;
                }
                std::thread::sleep(Duration::from_millis(60));
                while rx.try_recv().is_ok() {}
            }
            // Sans `pactl subscribe` : interrogation lente (réessaie l'abonnement à chaque tour).
            None => {
                std::thread::sleep(POLL);
                events = subscribe();
            }
        }
    }
}

fn main() {
    let _lock = match protocols::single_instance("widget-volume") {
        Ok(Some(l)) => Some(l),
        Ok(None) => {
            eprintln!("volume: déjà lancé, je quitte");
            return;
        }
        Err(e) => {
            eprintln!("volume: verrou impossible ({e}), je continue sans");
            None
        }
    };
    loop {
        if let Err(e) = session() {
            eprintln!("volume: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpctl() {
        assert_eq!(parse_wpctl("Volume: 0.45\n"), Some((45, false)));
        assert_eq!(parse_wpctl("Volume: 1.00 [MUTED]\n"), Some((100, true)));
        assert_eq!(parse_wpctl("erreur"), None);
    }

    #[test]
    fn parses_pactl() {
        let v =
            "Volume: front-left: 29490 /  45% / -20.00 dB,   front-right: 29490 /  45% / -20.00 dB";
        assert_eq!(parse_pactl(v, "Mute: no"), Some((45, false)));
        assert_eq!(parse_pactl(v, "Mute: yes"), Some((45, true)));
    }

    #[test]
    fn only_sink_events_wake_us() {
        assert!(is_sink_event("Event 'change' on sink #52"));
        assert!(is_sink_event("Event 'change' on server #-1"));
        assert!(!is_sink_event("Event 'change' on sink-input #7"));
        assert!(!is_sink_event("Event 'new' on source #3"));
    }

    #[test]
    fn render_states() {
        assert_eq!(render(30, false), ("VOL 30%".into(), None));
        assert_eq!(render(30, true).1.as_deref(), Some("muted"));
    }
}
