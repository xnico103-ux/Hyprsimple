//! Panneau rapide et menu de session de Hyprsimple.
//! Un module par sujet : [`audio`], [`brightness`] (et [`ddc`] pour les écrans externes),
//! [`devices`] (Wi-Fi, Bluetooth), [`session`]. Ici : radios, raccourcis, placement, commandes.
pub mod audio;
pub mod brightness;
pub mod ddc;
pub mod devices;
pub mod session;

pub use audio::*;
pub use brightness::*;
pub use session::*;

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

/// Raccourcis vers les autres applications Hyprsimple : (identifiant, titre, programme).
pub const LAUNCH: [(&str, &str, &str); 2] = [
    ("settings", "Hyprset", "hyprset"),
    ("monitor", "Moniteur", "hyprsimple-monitor"),
];

/// Lance un raccourci d'application sans l'attendre (il doit survivre à la fermeture du panneau).
///
/// Le panneau est lancé par Ironbar : un processus fils reste dans le groupe de contrôle de
/// `hyprsimple-ironbar.service`, que les réglages redémarrent à chaque changement de thème
/// (`systemctl restart`) ; systemd tuait alors l'application avec la barre (hyprset se fermait
/// à chaque « Appliquer »). `systemd-run --scope` la place dans sa propre unité, hors de la barre.
pub fn launch(id: &str) -> Result<(), String> {
    let (_, _, prog) = LAUNCH
        .iter()
        .find(|l| l.0 == id)
        .ok_or_else(|| format!("raccourci inconnu : {id}"))?;
    let quiet = |mut c: Command| {
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        c
    };
    let (scope_prog, scope_args) = scope_command(prog);
    let mut scoped = quiet(Command::new(scope_prog));
    scoped.args(scope_args);
    if let Ok(mut child) = scoped.spawn() {
        if started_ok(&mut child) {
            return Ok(());
        }
    }
    // Sans systemd-run : lancement direct (il suivra alors le sort de la barre).
    quiet(Command::new(prog))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("{prog} : {e}"))
}

/// Vrai si le processus tourne encore après un court délai, ou s'est terminé sans erreur. Si
/// systemd-run échoue (pas de gestionnaire utilisateur…), il sort en erreur presque aussitôt,
/// alors qu'une application lancée reste ouverte.
fn started_ok(child: &mut std::process::Child) -> bool {
    for _ in 0..6 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        if let Ok(Some(st)) = child.try_wait() {
            return st.success();
        }
    }
    true
}

/// `systemd-run --user --scope` : le programme remplace `systemd-run` (aucun processus en plus)
/// et vit dans son propre scope ; `--collect` libère l'unité même en cas d'échec.
fn scope_command(prog: &str) -> (&'static str, Vec<String>) {
    let args = ["--user", "--scope", "--quiet", "--collect", "--", prog];
    ("systemd-run", args.iter().map(|a| a.to_string()).collect())
}

/// Commande dont les messages sont en anglais : `nmcli` traduit ses valeurs (« yes » → « oui »,
/// « enabled » → « activé ») et le panneau les compare à l'anglais. Seuls les messages changent
/// (`LC_MESSAGES`) : l'encodage reste celui de l'utilisateur, donc les noms de réseau accentués
/// (« Café ») restent lisibles.
pub fn command(prog: &str) -> Command {
    let mut c = Command::new(prog);
    c.env("LC_MESSAGES", "C").env("LANGUAGE", "C");
    c
}

/// Sortie standard d'une commande, ou `None` si elle est absente ou échoue.
pub fn out(prog: &str, args: &[&str]) -> Option<String> {
    let o = protocols::proc::output(command(prog).args(args), Duration::from_secs(5)).ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Comme `run`, avec un délai choisi (connexion Wi-Fi ou Bluetooth : plus de 10 s possibles).
pub fn run_for(prog: &str, args: &[&str], limit: Duration) -> bool {
    protocols::proc::status(command(prog).args(args), limit).is_ok_and(|s| s.success())
}

/// Lance une commande et attend sa fin ; `true` si elle a réussi.
pub fn run(prog: &str, args: &[&str]) -> bool {
    protocols::proc::status(command(prog).args(args), Duration::from_secs(10))
        .is_ok_and(|s| s.success())
}

/// Où poser la fenêtre : bord de l'écran, alignement horizontal et marges.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub top: bool,
    pub h: HAlign,
    /// Écart avec la barre (la zone qu'elle réserve est déjà exclue par le compositeur).
    pub margin_v: i32,
    pub margin_h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HAlign {
    Left,
    Center,
    Right,
}

/// Placement du panneau : sous la barre (au-dessus si elle est en bas), du côté de son bouton.
pub fn placement(bar: &protocols::config::BarCfg, bar_margin: u32) -> Placement {
    use protocols::config::BarPosition;
    let h = if bar.left.iter().any(|b| b == "panel") {
        HAlign::Left
    } else if bar.center.iter().any(|b| b == "panel") {
        HAlign::Center
    } else {
        HAlign::Right
    };
    Placement {
        top: bar.position == BarPosition::Top,
        h,
        margin_v: 8,
        margin_h: 10 + bar_margin as i32,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn launch_goes_through_a_systemd_scope() {
        let (p, a) = super::scope_command("hyprset");
        assert_eq!(p, "systemd-run");
        assert!(a.contains(&"--scope".to_string()) && a.last().unwrap() == "hyprset");
    }

    use super::*;

    #[test]
    fn commands_speak_english() {
        let c = command("nmcli");
        let envs: Vec<_> = c.get_envs().collect();
        assert!(envs
            .iter()
            .any(|(k, v)| *k == "LC_MESSAGES" && *v == Some("C".as_ref())));
        assert!(envs.iter().any(|(k, _)| *k == "LANGUAGE"));
    }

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
    fn panel_goes_under_its_button() {
        use protocols::config::{BarCfg, BarPosition};
        let mut bar = BarCfg::default();
        bar.left.push("panel".into());
        let p = placement(&bar, 0);
        assert_eq!((p.top, p.h, p.margin_h), (true, HAlign::Left, 10));
        bar.left.retain(|b| b != "panel");
        assert_eq!(placement(&bar, 6).h, HAlign::Right);
        assert_eq!(placement(&bar, 6).margin_h, 16);
        bar.center.push("panel".into());
        assert_eq!(placement(&bar, 0).h, HAlign::Center);
        bar.position = BarPosition::Bottom;
        assert!(!placement(&bar, 0).top);
    }
}
