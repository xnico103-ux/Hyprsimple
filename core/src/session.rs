//! Fin de session Hyprland : les services Hyprsimple (cœur, Ironbar, fond d'écran) appartiennent au
//! gestionnaire systemd *de l'utilisateur*, qui survit à la déconnexion. Sans cet arrêt, Ironbar
//! continuerait de tourner (et de redémarrer en boucle) et l'environnement de Hyprland resterait
//! visible de la session suivante, par exemple KDE.
use protocols::proc;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

const T: Duration = Duration::from_secs(5);

/// Variables de l'environnement systemd laissées par Hyprland et à retirer à sa fin.
/// `XDG_CURRENT_DESKTOP` / `XDG_SESSION_DESKTOP` ne sont retirées que si elles valent « Hyprland » :
/// on ne touche jamais à celles d'un autre bureau.
pub fn stale_vars(show_environment: &str) -> Vec<String> {
    let mut v = Vec::new();
    for l in show_environment.lines() {
        let Some((k, val)) = l.split_once('=') else {
            continue;
        };
        let hypr = match k {
            "HYPRLAND_INSTANCE_SIGNATURE" | "HYPRLAND_CMD" | "HYPRLAND_NO_RT" => true,
            "XDG_CURRENT_DESKTOP" | "XDG_SESSION_DESKTOP" => val.trim_matches('\'') == "Hyprland",
            _ => false,
        };
        if hypr {
            v.push(k.to_string());
        }
    }
    v
}

/// Hyprland a-t-il disparu ? Plus personne n'écoute sur son socket (qu'il ait été supprimé à la
/// sortie ou laissé là après un plantage).
pub fn hyprland_gone(dir: &Path) -> bool {
    !crate::hypr::alive(dir)
}

/// Arrête les services Hyprsimple et nettoie l'environnement systemd. Sans erreur fatale :
/// chaque étape est indépendante.
pub fn end() {
    let ctl = |args: &[&str]| {
        let _ = proc::status(Command::new("systemctl").arg("--user").args(args), T);
    };
    if let Ok(o) = proc::output(
        Command::new("systemctl").args(["--user", "show-environment"]),
        T,
    ) {
        let vars = stale_vars(&String::from_utf8_lossy(&o.stdout));
        if !vars.is_empty() {
            let mut a = vec!["unset-environment"];
            a.extend(vars.iter().map(String::as_str));
            ctl(&a);
        }
    }
    // Le portail de Hyprland ne doit pas rester pour la session suivante.
    ctl(&["stop", "--no-block", "xdg-desktop-portal-hyprland.service"]);
    // En dernier : cela arrête aussi le cœur, qui appelle cette fonction.
    ctl(&["stop", "--no-block", "hyprsimple.target"]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hyprland_variables_are_unset() {
        let env = "HOME=/home/a\nHYPRLAND_INSTANCE_SIGNATURE=abc\nXDG_CURRENT_DESKTOP=Hyprland\n\
                   XDG_SESSION_DESKTOP=KDE\nPATH=/usr/bin\nHYPRLAND_CMD=Hyprland";
        assert_eq!(
            stale_vars(env),
            [
                "HYPRLAND_INSTANCE_SIGNATURE",
                "XDG_CURRENT_DESKTOP",
                "HYPRLAND_CMD"
            ]
        );
        assert!(stale_vars("XDG_CURRENT_DESKTOP=KDE").is_empty());
    }

    #[test]
    fn nobody_listening_means_hyprland_is_gone() {
        let d = std::env::temp_dir().join(format!("hs-gone-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(hyprland_gone(&d));
        let l = std::os::unix::net::UnixListener::bind(d.join(".socket2.sock")).unwrap();
        assert!(!hyprland_gone(&d));
        drop(l); // le fichier reste, mais plus d'écoute : c'est un plantage
        assert!(hyprland_gone(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
