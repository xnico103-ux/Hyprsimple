//! Volume : lecture de `pactl` et suivi en direct des changements.
use crate::out;
use std::process::Command;

/// Volume actuel de la sortie par défaut, en pourcentage (borné à 100).
pub fn read_volume() -> Option<u32> {
    out("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])
        .and_then(|o| parse_volume(&o))
        .map(|v| v.min(100))
}

/// `pactl get-sink-volume` → premier pourcentage (« Volume: front-left: 42000 / 64% / … »).
pub fn parse_volume(out: &str) -> Option<u32> {
    out.split_whitespace()
        .find_map(|w| w.strip_suffix('%').and_then(|n| n.parse::<u32>().ok()))
}

/// `pactl get-sink-mute` → `Mute: yes`.
pub fn parse_mute(out: &str) -> Option<bool> {
    match out.split(':').nth(1)?.trim() {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

/// Suit les changements de volume : lance `pactl subscribe` (arrêté par le noyau si le panneau
/// disparaît) et appelle `on_event` pour chaque changement de sortie audio, les rafales regroupées.
/// Ne fait rien si `pactl` est absent. Le fil se termine avec le panneau.
pub fn watch_sink(on_event: impl Fn() + Send + 'static) {
    use std::io::{BufRead, BufReader};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    use std::sync::mpsc::channel;
    let mut cmd = Command::new("pactl");
    cmd.arg("subscribe")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: `prctl` est async-signal-safe et ne touche à aucune mémoire de Rust.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let Ok(mut child) = cmd.spawn() else { return };
    let Some(out) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };
    let (tx, rx) = channel::<()>();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if (l.contains(" on sink #") || l.contains(" on server")) && tx.send(()).is_err() {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            // Lecture immédiate (pas de délai fixe). Un geste de curseur envoie des dizaines
            // d'événements : ceux arrivés pendant une lecture sont regroupés en une seule.
            while rx.try_recv().is_ok() {}
            on_event();
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio() {
        let v =
            "Volume: front-left: 27525 /  42% / -22.51 dB,   front-right: 27525 /  42% / -22.51 dB";
        assert_eq!(parse_volume(v), Some(42));
        assert_eq!(parse_volume("rien"), None);
        assert_eq!(parse_mute("Mute: yes"), Some(true));
        assert_eq!(parse_mute("Mute: no\n"), Some(false));
        assert_eq!(parse_mute("x"), None);
    }
}
