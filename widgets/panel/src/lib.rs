//! Panneau rapide et menu de session de Hyprsimple.
//! Ce module ne contient que ce qui se teste sans machine : lecture de la sortie des outils
//! (`nmcli`, `rfkill`, `pactl`, `brightnessctl`) et table des actions de session.
pub mod devices;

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

/// `ddcutil getvcp 10 --brief` → `VCP 10 C 42 100` (valeur courante puis maximum) en pourcentage.
pub fn parse_ddc_brightness(out: &str) -> Option<u32> {
    let f: Vec<&str> = out
        .lines()
        .find(|l| l.starts_with("VCP"))?
        .split_whitespace()
        .collect();
    let (cur, max): (u64, u64) = (f.get(3)?.parse().ok()?, f.get(4)?.parse().ok()?);
    (max > 0).then(|| ((cur * 100 + max / 2) / max).min(100) as u32)
}

/// Luminosité : rétroéclairage du portable (`brightnessctl`), sinon écran externe de PC fixe en
/// DDC/CI (`ddcutil`, nécessite le module `i2c-dev` et l'appartenance au groupe `i2c`).
pub fn read_brightness() -> Option<u32> {
    out("brightnessctl", &["-m"])
        .and_then(|o| parse_brightness(&o))
        .or_else(|| {
            out("ddcutil", &["getvcp", "10", "--brief"]).and_then(|o| parse_ddc_brightness(&o))
        })
}

/// Règle la luminosité (1–100 %) par la même voie que `read_brightness`.
pub fn set_brightness(percent: u32) -> bool {
    let v = percent.clamp(1, 100);
    if backlight_percent().is_some() {
        run("brightnessctl", &["set", &format!("{v}%")])
    } else {
        // Le maximum DDC/CI est 100 sur la quasi-totalité des écrans ; sans vérification : plus rapide.
        run("ddcutil", &["setvcp", "10", &v.to_string(), "--noverify"])
    }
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
    fn ddc_brightness_is_a_percentage() {
        assert_eq!(parse_ddc_brightness("VCP 10 C 42 100\n"), Some(42));
        assert_eq!(parse_ddc_brightness("VCP 10 C 30 60\n"), Some(50));
        assert_eq!(parse_ddc_brightness("Display not found\n"), None);
        assert_eq!(parse_ddc_brightness("VCP 10 C 5 0\n"), None);
    }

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
