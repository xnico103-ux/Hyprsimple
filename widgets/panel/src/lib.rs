//! Panneau rapide et menu de session de Hyprsimple.
//! Ce module ne contient que ce qui se teste sans machine : lecture de la sortie des outils
//! (`nmcli`, `rfkill`, `pactl`, `brightnessctl`) et table des actions de session.
use std::process::Command;
use std::time::Duration;

/// `nmcli radio wifi` → `enabled` / `disabled`.
pub fn parse_wifi(out: &str) -> Option<bool> {
    match out.trim() {
        "enabled" => Some(true),
        "disabled" => Some(false),
        _ => None,
    }
}

/// Sortie de `rfkill -n -r` (« 0 bluetooth hci0 unblocked unblocked »).
/// `Some(true)` = au moins une radio de ce type est active ; `None` = aucune radio de ce type.
pub fn parse_radio(out: &str, kind: &str) -> Option<bool> {
    let mut seen = false;
    let mut on = false;
    for l in out.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 5 && f[1] == kind {
            seen = true;
            on |= f[3] == "unblocked" && f[4] == "unblocked";
        }
    }
    seen.then_some(on)
}

/// Mode avion : toutes les radios sont bloquées (et il y en a au moins une).
pub fn parse_airplane(out: &str) -> Option<bool> {
    let mut any = false;
    let mut all_blocked = true;
    for l in out.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() >= 5 {
            any = true;
            all_blocked &= f[3] == "blocked" || f[4] == "blocked";
        }
    }
    any.then_some(all_blocked)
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

/// `brightnessctl -m` → `intel_backlight,backlight,4000,42%,9000`.
pub fn parse_brightness(out: &str) -> Option<u32> {
    let f: Vec<&str> = out.lines().next()?.split(',').collect();
    f.get(3)?.trim_end_matches('%').parse().ok()
}

/// Raccourcis vers les autres applications Hyprsimple : (identifiant, titre, programme).
pub const LAUNCH: [(&str, &str, &str); 2] = [
    ("settings", "Réglages", "hyprsimple-settings"),
    ("monitor", "Moniteur", "hyprsimple-monitor"),
];

/// Lance un raccourci d'application sans l'attendre (il doit survivre à la fermeture du panneau).
pub fn launch(id: &str) -> Result<(), String> {
    let (_, _, prog) = LAUNCH
        .iter()
        .find(|l| l.0 == id)
        .ok_or_else(|| format!("raccourci inconnu : {id}"))?;
    Command::new(prog)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{prog} : {e}"))
}

/// Luminosité en pourcentage lue directement dans sysfs (aucun processus) : sert au suivi en
/// direct pendant que le panneau est ouvert. `None` sans rétroéclairage matériel.
pub fn backlight_percent() -> Option<u32> {
    let mut dirs: Vec<_> = std::fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    dirs.sort();
    let rd = |p: &std::path::Path, f: &str| -> Option<u64> {
        std::fs::read_to_string(p.join(f)).ok()?.trim().parse().ok()
    };
    dirs.iter().find_map(|d| {
        let (cur, max) = (rd(d, "brightness")?, rd(d, "max_brightness")?);
        (max > 0).then(|| ((cur * 100 + max / 2) / max).min(100) as u32)
    })
}

/// Suit les changements de volume : lance `pactl subscribe` (arrêté par le noyau si le panneau
/// disparaît) et appelle `on_event` pour chaque changement de sortie audio, regroupés sur 80 ms.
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
            std::thread::sleep(Duration::from_millis(80));
            while rx.try_recv().is_ok() {} // un geste de curseur envoie des dizaines d'événements
            on_event();
        }
        let _ = child.kill();
        let _ = child.wait();
    });
}

/// Actions de session. Les trois dernières coupent ou relancent la session : l'interface demande
/// une confirmation avant de les exécuter.
pub const SESSION: [(&str, &str, bool); 5] = [
    ("lock", "Verrouiller", false),
    ("suspend", "Veille", false),
    ("logout", "Déconnexion", true),
    ("reboot", "Redémarrer", true),
    ("poweroff", "Éteindre", true),
];

/// Commande (programme + arguments) d'une action de session.
pub fn session_command(action: &str) -> Option<(&'static str, Vec<&'static str>)> {
    Some(match action {
        "lock" => ("hyprlock", vec![]),
        // Hyprland ≥ 0.55 (config Lua) n'accepte plus `dispatch exit` : voir `logout`.
        "logout" => ("hyprctl", vec!["dispatch", "hl.dsp.exit()"]),
        "suspend" => ("systemctl", vec!["suspend"]),
        "reboot" => ("systemctl", vec!["reboot"]),
        "poweroff" => ("systemctl", vec!["poweroff"]),
        _ => return None,
    })
}

/// Lance l'action sans attendre (le verrouillage reste en vie après nous).
pub fn run_session(action: &str) -> Result<(), String> {
    let (prog, args) =
        session_command(action).ok_or_else(|| format!("action inconnue : {action}"))?;
    if action == "logout" {
        return logout();
    }
    let mut cmd = Command::new(prog);
    cmd.args(args);
    if action == "lock" {
        // L'écran de verrouillage suit le thème : on utilise la config générée si elle existe.
        let conf = protocols::config::config_dir().join("generated/hyprlock.conf");
        if conf.is_file() {
            cmd.arg("-c").arg(conf);
        }
    }
    cmd.spawn().map(|_| ()).map_err(|e| format!("{prog} : {e}"))
}

/// Quitte Hyprland : dispatcher Lua, puis ancien dispatcher, puis arrêt de la session logind.
fn logout() -> Result<(), String> {
    for arg in ["hl.dsp.exit()", "exit"] {
        if out("hyprctl", &["dispatch", arg]).is_some_and(|o| matches!(o.trim(), "" | "ok")) {
            return Ok(());
        }
    }
    let id =
        std::env::var("XDG_SESSION_ID").map_err(|_| "la session n'a pas pu quitter".to_string())?;
    if run("loginctl", &["terminate-session", &id]) {
        Ok(())
    } else {
        Err("la session n'a pas pu quitter".into())
    }
}

/// Sortie standard d'une commande, ou `None` si elle est absente ou échoue.
pub fn out(prog: &str, args: &[&str]) -> Option<String> {
    let o = protocols::proc::output(Command::new(prog).args(args), Duration::from_secs(5)).ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Lance une commande et attend sa fin ; `true` si elle a réussi.
pub fn run(prog: &str, args: &[&str]) -> bool {
    protocols::proc::status(Command::new(prog).args(args), Duration::from_secs(10))
        .is_ok_and(|s| s.success())
}

/// Géométrie logique d'un écran : x, y, largeur, hauteur.
pub type Rect = (i32, i32, i32, i32);

/// Position (x, y) en pixels logiques du panneau : sous la barre (ou au-dessus si elle est en bas),
/// du côté où se trouve son bouton. `mon` = (x, y, largeur, hauteur) logiques de l'écran.
pub fn panel_xy(
    mon: Rect,
    win: (i32, i32),
    bar: &protocols::config::BarCfg,
    margin: i32,
) -> (i32, i32) {
    use protocols::config::BarPosition;
    let side = 10 + margin;
    let x = if bar.left.iter().any(|b| b == "panel") {
        mon.0 + side
    } else if bar.center.iter().any(|b| b == "panel") {
        mon.0 + (mon.2 - win.0) / 2
    } else {
        mon.0 + mon.2 - win.0 - side
    };
    let off = margin + bar.height as i32 + 8;
    let y = match bar.position {
        BarPosition::Top => mon.1 + off,
        BarPosition::Bottom => mon.1 + mon.3 - win.1 - off,
    };
    (x.max(mon.0), y.max(mon.1))
}

/// Fenêtre du panneau et écran qui la porte, d'après `hyprctl -j clients` / `monitors`.
/// Renvoie (adresse, taille de la fenêtre, géométrie logique de l'écran).
pub fn parse_panel(clients: &str, monitors: &str) -> Option<(String, (i32, i32), Rect)> {
    let c: serde_json::Value = serde_json::from_str(clients).ok()?;
    let w = c
        .as_array()?
        .iter()
        .find(|w| w["class"] == "hyprsimple-panel" && w["mapped"].as_bool() != Some(false))?;
    let addr = w["address"].as_str()?.to_string();
    if !addr.starts_with("0x") || !addr[2..].bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let size = (w["size"][0].as_i64()? as i32, w["size"][1].as_i64()? as i32);
    let m: serde_json::Value = serde_json::from_str(monitors).ok()?;
    let id = w["monitor"].as_i64();
    let mon = m
        .as_array()?
        .iter()
        .find(|m| m["id"].as_i64() == id)
        .or_else(|| m.as_array()?.iter().find(|m| m["focused"] == true))?;
    let scale = mon["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
    let (mw, mh) = (mon["width"].as_f64()?, mon["height"].as_f64()?);
    // Rotation 90°/270° : largeur et hauteur sont échangées.
    let (mw, mh) = if matches!(mon["transform"].as_i64(), Some(1 | 3 | 5 | 7)) {
        (mh, mw)
    } else {
        (mw, mh)
    };
    Some((
        addr,
        size,
        (
            mon["x"].as_i64()? as i32,
            mon["y"].as_i64()? as i32,
            (mw / scale).round() as i32,
            (mh / scale).round() as i32,
        ),
    ))
}

/// Déplace la fenêtre du panneau à sa place. Hyprland ne laisse pas une application se placer
/// elle-même et la règle `move` dépend de la version : on attend que la fenêtre existe (≈1 s au
/// plus), puis on la déplace par `hyprctl`, en Lua d'abord puis avec l'ancien dispatcher.
/// Sans Hyprland ou sans `hyprctl`, ne fait rien.
pub fn place_panel() {
    use protocols::config::{BarCfg, Component, ThemeCfg};
    let bar = BarCfg::load().unwrap_or_default();
    let margin = ThemeCfg::load().map_or(0, |t| t.bar_margin as i32);
    for _ in 0..40 {
        std::thread::sleep(Duration::from_millis(25));
        let (Some(c), Some(m)) = (
            out("hyprctl", &["-j", "clients"]),
            out("hyprctl", &["-j", "monitors"]),
        ) else {
            return;
        };
        let Some((addr, size, mon)) = parse_panel(&c, &m) else {
            continue;
        };
        let (x, y) = panel_xy(mon, size, &bar, margin);
        let ok =
            |args: &[&str]| out("hyprctl", args).is_some_and(|r| matches!(r.trim(), "" | "ok"));
        let lua = |win: &str| format!("hl.dsp.window.move({{ x = {x}, y = {y}{win} }})");
        let _ = ok(&["dispatch", &lua(&format!(", window = \"address:{addr}\"")), ])
            || ok(&["dispatch", &lua("")]) // la fenêtre vient de s'ouvrir : c'est la fenêtre active
            || ok(&["dispatch", &format!("movewindowpixel exact {x} {y},address:{addr}")]);
        return;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wifi_and_radios() {
        assert_eq!(parse_wifi("enabled\n"), Some(true));
        assert_eq!(parse_wifi("disabled"), Some(false));
        assert_eq!(parse_wifi(""), None);
        let r = "0 wlan phy0 unblocked unblocked\n1 bluetooth hci0 blocked unblocked\n";
        assert_eq!(parse_radio(r, "bluetooth"), Some(false));
        assert_eq!(parse_radio(r, "wlan"), Some(true));
        assert_eq!(parse_radio(r, "wwan"), None);
        assert_eq!(parse_airplane(r), Some(false));
        let all = "0 wlan phy0 blocked unblocked\n1 bluetooth hci0 blocked unblocked\n";
        assert_eq!(parse_airplane(all), Some(true));
        assert_eq!(parse_airplane(""), None);
    }

    #[test]
    fn audio_and_light() {
        let v =
            "Volume: front-left: 27525 /  42% / -22.51 dB,   front-right: 27525 /  42% / -22.51 dB";
        assert_eq!(parse_volume(v), Some(42));
        assert_eq!(parse_volume("rien"), None);
        assert_eq!(parse_mute("Mute: yes"), Some(true));
        assert_eq!(parse_mute("Mute: no\n"), Some(false));
        assert_eq!(parse_mute("x"), None);
        assert_eq!(
            parse_brightness("intel_backlight,backlight,4000,42%,9000\n"),
            Some(42)
        );
        assert_eq!(parse_brightness(""), None);
    }

    #[test]
    fn destructive_actions_are_the_last_three() {
        let flagged: Vec<&str> = SESSION.iter().filter(|s| s.2).map(|s| s.0).collect();
        assert_eq!(flagged, ["logout", "reboot", "poweroff"]);
        for (id, _, _) in SESSION {
            assert!(session_command(id).is_some(), "{id}");
        }
        assert!(session_command("rm -rf").is_none());
    }

    #[test]
    fn panel_goes_under_its_button() {
        use protocols::config::{BarCfg, BarPosition};
        let mut bar = BarCfg::default(); // haut, hauteur 32
        bar.left.push("panel".into());
        let mon = (0, 0, 1920, 1080);
        assert_eq!(panel_xy(mon, (400, 500), &bar, 0), (10, 40));
        bar.left.retain(|b| b != "panel");
        assert_eq!(panel_xy(mon, (400, 500), &bar, 6), (1920 - 400 - 16, 46));
        bar.center.push("panel".into());
        assert_eq!(
            panel_xy((1920, 0, 1920, 1080), (400, 500), &bar, 0).0,
            1920 + 760
        );
        bar.position = BarPosition::Bottom;
        assert_eq!(panel_xy(mon, (400, 500), &bar, 0).1, 1080 - 500 - 40);
    }

    #[test]
    fn finds_the_panel_window_and_its_monitor() {
        let c = r#"[{"class":"foot","address":"0x1","mapped":true,"size":[1,1],"monitor":0},
            {"class":"hyprsimple-panel","address":"0xabc","mapped":true,"size":[400,520],"monitor":1}]"#;
        let m = r#"[{"id":0,"x":0,"y":0,"width":1920,"height":1080,"scale":1.0},
            {"id":1,"x":1920,"y":0,"width":2560,"height":1440,"scale":2.0,"focused":true}]"#;
        let (a, s, mon) = parse_panel(c, m).unwrap();
        assert_eq!(
            (a.as_str(), s, mon),
            ("0xabc", (400, 520), (1920, 0, 1280, 720))
        );
        assert!(parse_panel(&c.replace("0xabc", "0x;rm"), m).is_none());
        assert!(parse_panel("[]", m).is_none());
    }
}
