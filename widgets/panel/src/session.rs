//! Menu de session : verrouiller, mettre en veille, quitter, redémarrer, éteindre.
use crate::{out, run};
use std::process::Command;
use std::time::Duration;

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
    // Hyprland d'abord : le panneau est lancé depuis la barre, donc dans le groupe systemd d'un
    // service Hyprsimple. Arrêter les services avant de quitter nous tuerait au milieu de la
    // déconnexion et Hyprland resterait seul (c'était le bug). Les services sont arrêtés ensuite
    // ici, puis de toute façon par le hook `hyprland.shutdown` et par le guetteur du cœur.
    let home = std::env::var("HOME").unwrap_or_default();
    let path = format!(
        "{home}/.local/bin:{}",
        std::env::var("PATH").unwrap_or_default()
    );
    let end_services = || {
        let _ = protocols::proc::status(
            Command::new("hyprsimple-core")
                .arg("session-end")
                .env("PATH", &path),
            Duration::from_secs(8),
        );
    };
    // Hyprland répond « ok » même quand un dispatcher n'a rien fait : on vérifie qu'il est
    // vraiment parti, sinon on passe au moyen suivant (sans quoi il reste sur l'autre écran).
    let gone = || {
        (0..30).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            out("hyprctl", &["version"]).is_none()
        })
    };
    for arg in ["hl.dsp.exit()", "exit"] {
        if out("hyprctl", &["dispatch", arg]).is_some() && gone() {
            end_services();
            return Ok(());
        }
    }
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        if run("loginctl", &["terminate-session", &id]) && gone() {
            end_services();
            return Ok(());
        }
    }
    // Dernier recours : demander poliment au compositeur de se terminer (SIGTERM).
    if run("pkill", &["-TERM", "-x", "Hyprland"]) && gone() {
        end_services();
        return Ok(());
    }
    Err("la session n'a pas pu quitter".into())
}

#[cfg(test)]
mod tests {
    use super::*;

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
