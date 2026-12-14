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
    /// Écran éteint (`false`) ou rallumé (`true`) par la gestion d'énergie (DPMS).
    Dpms(String, bool),
    /// Changement d'espace de travail : l'état plein écran par écran est à relire.
    Workspace,
    /// Changement d'écran actif : l'état plein écran par écran est à relire.
    FocusedMon,
    ConfigReloaded,
    /// Rien reçu depuis un moment : filet de sécurité pour ce que Hyprland ne signale pas.
    Tick,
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
        "dpms" => {
            let (m, st) = data.split_once(',').unwrap_or((data, "1"));
            Event::Dpms(m.trim().to_string(), st.trim() != "0")
        }
        "workspacev2" => Event::Workspace,
        "focusedmonv2" => Event::FocusedMon,
        "configreloaded" => Event::ConfigReloaded,
        _ => Event::Other,
    }
}

/// L'instance Hyprland répond-elle ? (connexion au socket d'événements, fermée aussitôt : ce socket
/// ne fait que diffuser, il ne gèle pas Hyprland). Un socket resté après un plantage refuse la
/// connexion : il ne compte pas comme vivant.
pub fn alive(dir: &Path) -> bool {
    UnixStream::connect(dir.join(".socket2.sock")).is_ok()
}

/// Dossier des sockets de l'instance Hyprland en cours, s'il y en a une. La variable
/// `HYPRLAND_INSTANCE_SIGNATURE` peut manquer (le cœur démarre parfois avant que la session
/// systemd la reçoive) ou être périmée : sinon on prend l'instance vivante la plus récente.
pub fn socket_dir() -> Option<PathBuf> {
    let run = PathBuf::from(std::env::var("XDG_RUNTIME_DIR").ok()?).join("hypr");
    find_instance(
        &run,
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().as_deref(),
    )
}

fn find_instance(run: &Path, sig: Option<&str>) -> Option<PathBuf> {
    if let Some(sig) = sig.filter(|s| !s.is_empty() && !s.contains('/')) {
        let d = run.join(sig);
        if alive(&d) {
            return Some(d);
        }
    }
    std::fs::read_dir(run)
        .ok()?
        .filter_map(|e| e.ok())
        .filter(|e| alive(&e.path()))
        .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
        .map(|e| e.path())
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

/// État des écrans à un instant : plein écran sur l'espace affiché, écran éteint (DPMS).
#[derive(Debug, Default, PartialEq)]
pub struct Snapshot {
    pub fullscreen: Vec<String>,
    pub off: Vec<String>,
}

/// Relève l'état des écrans. Hyprland n'offre pas de requête unique pour les espaces de travail
/// ET les écrans : on lit les écrans, les espaces, puis de nouveau les écrans, et on recommence
/// si l'espace affiché a changé entre-temps (3 essais ; `None` si l'état ne se stabilise pas).
pub fn snapshot(dir: &Path) -> Option<Snapshot> {
    for _ in 0..3 {
        let m1 = request_at(dir, "j/monitors").ok()?;
        let ws = request_at(dir, "j/workspaces").ok()?;
        let m2 = request_at(dir, "j/monitors").ok()?;
        if shown_workspaces(&m1)? == shown_workspaces(&m2)? {
            return snapshot_from(&ws, &m2);
        }
    }
    None
}

fn shown_workspaces(monitors: &str) -> Option<Vec<(String, i64)>> {
    let mon: serde_json::Value = serde_json::from_str(monitors).ok()?;
    Some(
        mon.as_array()?
            .iter()
            .filter_map(|m| {
                Some((
                    m.get("name")?.as_str()?.to_string(),
                    m.get("activeWorkspace")?.get("id")?.as_i64()?,
                ))
            })
            .collect(),
    )
}

pub fn snapshot_from(workspaces: &str, monitors: &str) -> Option<Snapshot> {
    let ws: serde_json::Value = serde_json::from_str(workspaces).ok()?;
    let mon: serde_json::Value = serde_json::from_str(monitors).ok()?;
    let full: Vec<i64> = ws
        .as_array()?
        .iter()
        .filter(|w| w.get("hasfullscreen").and_then(|b| b.as_bool()) == Some(true))
        .filter_map(|w| w.get("id")?.as_i64())
        .collect();
    let mut snap = Snapshot::default();
    for m in mon.as_array()? {
        let Some(name) = m.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        let on_full = m
            .get("activeWorkspace")
            .and_then(|a| a.get("id")?.as_i64())
            .is_some_and(|id| full.contains(&id));
        if on_full {
            snap.fullscreen.push(name.to_string());
        }
        if m.get("dpmsStatus").and_then(|b| b.as_bool()) == Some(false) {
            snap.off.push(name.to_string());
        }
    }
    Some(snap)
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
        "dpms-off" => ("hl.dsp.dpms({ action = \"off\" })", "dpms off"),
        "dpms-on" => ("hl.dsp.dpms({ action = \"on\" })", "dpms on"),
        _ => return Err(format!("action inconnue : {action}")),
    };
    for c in [format!("dispatch {lua}"), format!("dispatch {legacy}")] {
        if matches!(request_at(dir, &c), Ok(r) if matches!(r.trim(), "" | "ok")) {
            return Ok(());
        }
    }
    Err("Hyprland a refusé la commande".into())
}

/// Pid de la fenêtre active d'après la réponse JSON de `activewindow`.
pub fn active_pid(json: &str) -> Option<i32> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let pid = v.get("pid")?.as_i64()?;
    i32::try_from(pid).ok().filter(|p| *p > 1)
}

/// Tue (SIGKILL) le processus de la fenêtre active : pour un jeu ou une appli figée qui ne répond
/// plus à la fermeture normale. Refuse Hyprland lui-même et ce processus. Renvoie le nom tué.
pub fn kill_active(dir: &Path) -> Result<String, String> {
    let json = request_at(dir, "j/activewindow").map_err(|e| e.to_string())?;
    let pid = active_pid(&json).ok_or("aucune fenêtre active")?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|c| c.trim().to_string())
        .unwrap_or_default();
    if pid == std::process::id() as i32 || comm.to_lowercase().contains("hyprland") {
        return Err("refus : ce processus fait tourner la session".into());
    }
    // SAFETY : appel système simple, sans pointeur.
    if unsafe { libc::kill(pid, libc::SIGKILL) } != 0 {
        return Err(format!("kill {pid} : {}", std::io::Error::last_os_error()));
    }
    Ok(if comm.is_empty() {
        pid.to_string()
    } else {
        comm
    })
}

fn valid_address(a: &str) -> bool {
    a.strip_prefix("0x")
        .is_some_and(|h| !h.is_empty() && h.len() <= 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Écoute les événements d'Hyprland (socket2), un par ligne ; envoie `Event::Tick` après `tick`
/// sans événement (si fourni). Le délai est celui d'une lecture bloquante du socket : aucun
/// thread ni minuteur supplémentaire.
pub fn events_with_tick(
    dir: &Path,
    tick: Option<Duration>,
    mut handler: impl FnMut(Event),
) -> io::Result<()> {
    let stream = UnixStream::connect(dir.join(".socket2.sock"))?;
    stream.set_read_timeout(tick)?;
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    loop {
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => return Ok(()),
            Ok(_) if buf.ends_with(b"\n") => {
                let line = String::from_utf8_lossy(&buf).trim_end().to_string();
                buf.clear();
                handler(parse_event(&line));
            }
            Ok(_) => {} // fin de flux au milieu d'une ligne : le prochain tour renvoie Ok(0)
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                // La ligne en cours (déjà lue en partie) reste dans `buf`.
                handler(Event::Tick);
            }
            Err(e) => return Err(e),
        }
        if buf.len() > 64 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "ligne trop longue",
            ));
        }
    }
}

/// Allume ou éteint (DPMS) un écran, ou tous si `monitor` est `None`. Lua d'abord, puis l'ancien
/// dispatcher. Le nom d'écran est contrôlé : il finit dans une commande.
pub fn dpms(dir: &Path, on: bool, monitor: Option<&str>) -> Result<(), String> {
    let act = if on { "on" } else { "off" };
    let (lua, legacy) = match monitor {
        Some(m) if valid_output(m) => (
            format!("hl.dsp.dpms({{ action = \"{act}\", monitor = \"{m}\" }})"),
            format!("dpms {act} {m}"),
        ),
        Some(m) => return Err(format!("nom d'écran invalide : {m}")),
        None => (
            format!("hl.dsp.dpms({{ action = \"{act}\" }})"),
            format!("dpms {act}"),
        ),
    };
    for c in [format!("dispatch {lua}"), format!("dispatch {legacy}")] {
        if matches!(request_at(dir, &c), Ok(r) if matches!(r.trim(), "" | "ok")) {
            return Ok(());
        }
    }
    Err("Hyprland a refusé la commande".into())
}

pub fn valid_output(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Noms des écrans (internes d'un portable, externes) d'après `j/monitors`. Un écran interne
/// s'appelle `eDP-*`, `LVDS-*` ou `DSI-*`.
pub fn outputs_split(monitors_json: &str) -> Option<(Vec<String>, Vec<String>)> {
    let v: serde_json::Value = serde_json::from_str(monitors_json).ok()?;
    let (mut internal, mut external) = (Vec::new(), Vec::new());
    for m in v.as_array()? {
        let Some(n) = m.get("name").and_then(|n| n.as_str()) else {
            continue;
        };
        if ["eDP", "LVDS", "DSI"].iter().any(|p| n.starts_with(p)) {
            internal.push(n.to_string());
        } else {
            external.push(n.to_string());
        }
    }
    Some((internal, external))
}

/// Écrans éteints (DPMS) : une seule requête, pour le filet de sécurité périodique.
pub fn dpms_off(dir: &Path) -> Option<Vec<String>> {
    let m = request_at(dir, "j/monitors").ok()?;
    Some(snapshot_from("[]", &m)?.off)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn splits_internal_and_external_outputs() {
        let j = r#"[{"name":"eDP-1"},{"name":"HDMI-A-1"},{"name":"DP-2"}]"#;
        let (i, e) = outputs_split(j).unwrap();
        assert_eq!(i, ["eDP-1"]);
        assert_eq!(e, ["HDMI-A-1", "DP-2"]);
        assert!(valid_output("eDP-1") && !valid_output("a b") && !valid_output("x\"y"));
    }

    #[test]
    fn finds_the_live_instance_without_the_variable() {
        let run = std::env::temp_dir().join(format!("hs-inst-{}", std::process::id()));
        let (dead, live) = (run.join("dead"), run.join("live"));
        std::fs::create_dir_all(&dead).unwrap();
        std::fs::create_dir_all(&live).unwrap();
        // Un socket resté après un plantage : le fichier existe mais personne n'écoute.
        drop(UnixListener::bind(dead.join(".socket2.sock")).unwrap());
        let _l = UnixListener::bind(live.join(".socket2.sock")).unwrap();
        assert!(!alive(&dead) && alive(&live));
        assert_eq!(find_instance(&run, None), Some(live.clone()));
        assert_eq!(find_instance(&run, Some("dead")), Some(live.clone()));
        assert_eq!(find_instance(&run, Some("live")), Some(live));
        assert_eq!(find_instance(&run.join("absent"), None), None);
        let _ = std::fs::remove_dir_all(&run);
    }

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
        assert_eq!(parse_event("workspacev2>>2,2"), Event::Workspace);
        assert_eq!(
            parse_event("dpms>>DP-1,0"),
            Event::Dpms("DP-1".into(), false)
        );
        assert_eq!(
            parse_event("dpms>>DP-1,1"),
            Event::Dpms("DP-1".into(), true)
        );
        assert_eq!(parse_event("n'importe quoi"), Event::Other);
    }

    #[test]
    fn fullscreen_is_reported_per_displayed_output() {
        let ws = r#"[{"id":1,"hasfullscreen":true},{"id":2,"hasfullscreen":false},{"id":3,"hasfullscreen":true}]"#;
        let mon = r#"[{"name":"DP-1","activeWorkspace":{"id":1}},{"name":"HDMI-A-1","activeWorkspace":{"id":2}},{"name":"eDP-1","activeWorkspace":{"id":9}}]"#;
        let s = snapshot_from(ws, mon).unwrap();
        assert_eq!(s.fullscreen, vec!["DP-1".to_string()]);
        assert!(s.off.is_empty());
        assert_eq!(snapshot_from("pas du json", mon), None);
    }

    #[test]
    fn dpms_status_is_read_from_monitors() {
        let mon = r#"[{"name":"DP-1","dpmsStatus":false,"activeWorkspace":{"id":1}},{"name":"eDP-1","dpmsStatus":true,"activeWorkspace":{"id":2}}]"#;
        let s = snapshot_from("[]", mon).unwrap();
        assert_eq!(s.off, vec!["DP-1".to_string()]);
        assert_eq!(parse_event("focusedmonv2>>DP-1,3"), Event::FocusedMon);
    }

    #[test]
    fn unstable_workspace_view_is_detected() {
        let a = r#"[{"name":"DP-1","activeWorkspace":{"id":1}}]"#;
        let b = r#"[{"name":"DP-1","activeWorkspace":{"id":2}}]"#;
        assert_ne!(shown_workspaces(a), shown_workspaces(b));
        assert_eq!(shown_workspaces(a), shown_workspaces(a));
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
    fn silence_produces_ticks_and_keeps_partial_lines() {
        let dir = temp_dir("tick");
        let l = UnixListener::bind(dir.join(".socket2.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            s.write_all(b"fullscr").unwrap(); // ligne coupée en deux par un silence
            std::thread::sleep(Duration::from_millis(250));
            s.write_all(b"een>>1\n").unwrap();
        });
        let mut got = Vec::new();
        events_with_tick(&dir, Some(Duration::from_millis(80)), |e| got.push(e)).unwrap();
        t.join().unwrap();
        assert!(got.contains(&Event::Tick));
        assert_eq!(got.last(), Some(&Event::Fullscreen(true)));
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
        events_with_tick(&dir, None, |e| got.push(e)).unwrap();
        t.join().unwrap();
        assert_eq!(got, vec![Event::Fullscreen(true), Event::Other]);
    }
}

#[cfg(test)]
mod kill_tests {
    #[test]
    fn active_pid_parses_and_rejects_bad_values() {
        assert_eq!(
            super::active_pid(r#"{"pid": 4242, "class":"x"}"#),
            Some(4242)
        );
        assert_eq!(super::active_pid(r#"{"pid": 1}"#), None);
        assert_eq!(super::active_pid("{}"), None);
        assert_eq!(super::active_pid("pas du json"), None);
    }
}
