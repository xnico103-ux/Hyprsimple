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
}
