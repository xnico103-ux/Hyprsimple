//! Couche d'adaptation Hyprland : tout ce qui dépend de lui est ici.
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum Event {
    Fullscreen(bool),
    MonitorAdded(String),
    MonitorRemoved(String),
    ConfigReloaded,
    Other,
}

pub fn parse_event(line: &str) -> Event {
    let (name, data) = line.split_once(">>").unwrap_or((line, ""));
    // Les variantes « v2 » donnent : ID,NOM,DESCRIPTION.
    let monitor = || data.split(',').nth(1).unwrap_or("").to_string();
    match name {
        "fullscreen" => Event::Fullscreen(data.trim() == "1"),
        "monitoraddedv2" => Event::MonitorAdded(monitor()),
        "monitorremovedv2" => Event::MonitorRemoved(monitor()),
        "configreloaded" => Event::ConfigReloaded,
        _ => Event::Other,
    }
}

/// Dossier des sockets de l'instance Hyprland en cours, s'il y en a une.
pub fn socket_dir() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let run = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(PathBuf::from(run).join("hypr").join(sig))
}

/// Envoie une commande (comme `hyprctl`) et lit la réponse.
/// Hyprland traite ce socket de façon synchrone et gèle si la connexion
/// reste ouverte : on borne tout à 2 s et on ferme dès la réponse reçue.
pub fn request_at(dir: &Path, cmd: &str) -> io::Result<String> {
    let mut s = UnixStream::connect(dir.join(".socket.sock"))?;
    let timeout = Some(Duration::from_secs(2));
    s.set_read_timeout(timeout)?;
    s.set_write_timeout(timeout)?;
    s.write_all(cmd.as_bytes())?;
    let mut out = String::new();
    s.read_to_string(&mut out)?;
    Ok(out)
}

/// Recharge la config. Une réponse autre que « ok » est une erreur ; ensuite on interroge
/// `configerrors` et on ne retient que les erreurs qui concernent Hyprsimple, pour ne pas
/// annuler nos changements à cause d'une faute présente dans le reste de la config de l'utilisateur.
pub fn reload(dir: &Path) -> Result<(), String> {
    let answer = request_at(dir, "reload").map_err(|e| e.to_string())?;
    match answer.trim() {
        "" | "ok" => {}
        other => return Err(other.to_string()),
    }
    let errors = request_at(dir, "configerrors").unwrap_or_default();
    match ours(&errors) {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Lignes d'erreur de config mentionnant Hyprsimple.
fn ours(errors: &str) -> Option<String> {
    let lines: Vec<&str> = errors
        .lines()
        .filter(|l| l.to_ascii_lowercase().contains("hyprsimple"))
        .collect();
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// Nom du moniteur qui porte le focus (`hyprctl activeworkspace -j` → champ `monitor`).
pub fn active_monitor(dir: &Path) -> Option<String> {
    let t = request_at(dir, "j/activeworkspace").ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    v.get("monitor")?.as_str().map(String::from)
}

/// Passe les fenêtres déjà ouvertes en flottant ou en mosaïque (les règles ne touchent que les
/// nouvelles). Au mieux : renvoie le nombre de fenêtres converties, les échecs sont ignorés.
pub fn set_windows_floating(dir: &Path, floating: bool) -> usize {
    let Ok(t) = request_at(dir, "j/clients") else {
        return 0;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else {
        return 0;
    };
    let action = if floating { "enable" } else { "disable" };
    let mut n = 0;
    for c in v.as_array().into_iter().flatten() {
        // Seules les fenêtres affichées ; l'adresse est contrôlée avant d'entrer dans le Lua.
        if c.get("mapped").and_then(|m| m.as_bool()) == Some(false) {
            continue;
        }
        let Some(addr) = c.get("address").and_then(|a| a.as_str()) else {
            continue;
        };
        if !valid_address(addr) {
            continue;
        }
        let cmd = format!(
            "dispatch hl.dsp.window.float({{ action = \"{action}\", window = \"address:{addr}\" }})"
        );
        if matches!(request_at(dir, &cmd), Ok(r) if matches!(r.trim(), "" | "ok")) {
            n += 1;
        }
    }
    n
}

/// Action Hyprland à une seule commande (`close`, `fullscreen`, `exit`), écrite en Lua puis, pour
/// une version plus ancienne, avec l'ancien dispatcher. Sert aux boutons des barres de titre.
pub fn simple_dispatch(dir: &Path, action: &str) -> Result<(), String> {
    let (lua, legacy) = match action {
        "close" => ("hl.dsp.window.close()", "killactive"),
        "fullscreen" => ("hl.dsp.window.fullscreen()", "fullscreen 1"),
        "exit" => ("hl.dsp.exit()", "exit"),
        _ => return Err(format!("action inconnue : {action}")),
    };
    for c in [format!("dispatch {lua}"), format!("dispatch {legacy}")] {
        if matches!(request_at(dir, &c), Ok(r) if matches!(r.trim(), "" | "ok")) {
            return Ok(());
        }
    }
    Err("Hyprland a refusé la commande".into())
}

fn valid_address(a: &str) -> bool {
    a.strip_prefix("0x")
        .is_some_and(|h| !h.is_empty() && h.len() <= 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Lit les événements jusqu'à la fin de la connexion.
pub fn events_at(dir: &Path, mut handler: impl FnMut(Event)) -> io::Result<()> {
    let stream = UnixStream::connect(dir.join(".socket2.sock"))?;
    for line in BufReader::new(stream).lines() {
        handler(parse_event(&line?));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn parses_events() {
        assert_eq!(parse_event("fullscreen>>1"), Event::Fullscreen(true));
        assert_eq!(parse_event("fullscreen>>0"), Event::Fullscreen(false));
        assert_eq!(
            parse_event("monitoraddedv2>>1,DP-1,Dell"),
            Event::MonitorAdded("DP-1".into())
        );
        assert_eq!(parse_event("configreloaded>>"), Event::ConfigReloaded);
        assert_eq!(parse_event("workspace>>2"), Event::Other);
        assert_eq!(parse_event("n'importe quoi"), Event::Other);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn request_roundtrip_with_fake_server() {
        let dir = temp_dir("req");
        let l = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 16];
            let n = s.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"reload");
            s.write_all(b"ok").unwrap();
        });
        assert!(reload(&dir).is_ok());
        t.join().unwrap();
    }

    #[test]
    fn active_monitor_is_read_from_json() {
        let dir = temp_dir("mon");
        let l = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 32];
            let n = s.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"j/activeworkspace");
            s.write_all(br#"{"id":1,"name":"1","monitor":"DP-2"}"#)
                .unwrap();
        });
        assert_eq!(active_monitor(&dir).as_deref(), Some("DP-2"));
        t.join().unwrap();
    }

    #[test]
    fn window_addresses_are_checked() {
        assert!(valid_address("0x5581a2b3c4d0"));
        assert!(!valid_address("0x"));
        assert!(!valid_address("5581"));
        assert!(!valid_address("0x12\"}) os.execute(\"x"));
    }

    #[test]
    fn existing_windows_are_converted() {
        let dir = temp_dir("float");
        let l = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let mut cmds = Vec::new();
            for s in l.incoming().take(3) {
                let mut s = s.unwrap();
                let mut b = [0u8; 256];
                let n = s.read(&mut b).unwrap();
                let c = String::from_utf8_lossy(&b[..n]).to_string();
                if c == "j/clients" {
                    s.write_all(br#"[{"address":"0xaa","mapped":true},{"address":"0xbb","mapped":false},{"address":"0xcc","mapped":true}]"#).unwrap();
                } else {
                    s.write_all(b"ok").unwrap();
                }
                cmds.push(c);
            }
            cmds
        });
        assert_eq!(set_windows_floating(&dir, true), 2);
        let cmds = t.join().unwrap();
        assert!(cmds[1].contains("action = \"enable\"") && cmds[1].contains("address:0xaa"));
        assert!(cmds[2].contains("address:0xcc"));
    }

    #[test]
    fn only_our_config_errors_count() {
        assert_eq!(ours(""), None);
        assert_eq!(
            ours("Config error in file /home/u/.config/hypr/custom.lua"),
            None
        );
        assert!(ours("a\nError in hypr/hyprsimple/generated.lua:3: oops").is_some());
    }

    #[test]
    fn reload_reports_errors() {
        let dir = temp_dir("err");
        let l = UnixListener::bind(dir.join(".socket.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 16];
            let _ = s.read(&mut buf);
            s.write_all(b"erreur de syntaxe").unwrap();
        });
        assert_eq!(reload(&dir), Err("erreur de syntaxe".into()));
        t.join().unwrap();
    }

    #[test]
    fn event_stream() {
        let dir = temp_dir("ev");
        let l = UnixListener::bind(dir.join(".socket2.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.write_all(b"fullscreen>>1\nworkspace>>2\n").unwrap();
        });
        let mut got = Vec::new();
        events_at(&dir, |e| got.push(e)).unwrap();
        t.join().unwrap();
        assert_eq!(got, vec![Event::Fullscreen(true), Event::Other]);
    }
}
