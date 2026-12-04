//! Widget : volume de sortie audio. Interroge `wpctl` (PipeWire), sinon `pactl`.
//! Sans aucun des deux, il reste silencieux. Classe « muted » quand le son est coupé.
use protocols::{socket_path, Message, API_VERSION};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::time::Duration;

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
    let o = Command::new(cmd).args(args).output().ok()?;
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
        std::thread::sleep(Duration::from_secs(2));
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
    fn render_states() {
        assert_eq!(render(30, false), ("VOL 30%".into(), None));
        assert_eq!(render(30, true).1.as_deref(), Some("muted"));
    }
}
