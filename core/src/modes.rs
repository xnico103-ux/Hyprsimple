//! Fréquence maximale automatique des écrans, avec la méthode de KWin (`chooseMode`, KDE).
//!
//! Le mode « preferred » de Hyprland est celui que l'écran DÉCLARE préféré : souvent 60 Hz même
//! sur un écran 144/165 Hz (KWin le sait : « some high refresh rate displays advertise a 60Hz mode as
//! preferred »). Règles de KWin reprises ici :
//!  1. la résolution native est celle du mode préféré (pas la plus grande résolution acceptée) ;
//!  2. à cette résolution, on prend la fréquence la plus haute, si elle est d'au moins 50 Hz ;
//!  3. sinon, parmi les modes à 50 Hz ou plus, le plus grand puis le plus rapide ;
//!  4. sinon le plus grand puis le plus rapide ; les écrans VGA ne sont pas touchés.
//!
//! Hyprland n'indique pas quel mode est « préféré » : on le lit dans `/sys/class/drm`, où le noyau
//! le place en tête. Ne pas se fier à la taille affichée : les réglages sont par port, et un
//! nouvel écran branché à la place d'un autre hérite d'abord de la résolution de l'ancien.
//! Sans cette lecture (session imbriquée, machine virtuelle), la taille affichée sert de repli.
//! Application par `hyprctl eval 'hl.monitor(...)'` (doc Hyprland « using-hyprctl »), appelée par la
//! boucle d'événements de `core` (démarrage, écran branché, rechargement) : aucun processus de plus.
//! Un réglage explicite (`preferred`, `1920x1080@60`, écran éteint) n'est jamais touché.
use protocols::config::Monitor;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// Délai maximal d'un appel `hyprctl` : cette boucle ne doit jamais rester bloquée sur un
/// Hyprland qui ne répond plus.
const HYPRCTL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Essais sans succès avant d'abandonner un mode pour un écran (câble ou bande passante en cause).
const MAX_ATTEMPTS: u32 = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct Mon {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub hz: u32,
    pub x: i64,
    pub y: i64,
    pub scale: f64,
    /// Taille du mode préféré déclaré par l'écran, si le noyau la donne.
    pub native: Option<(u32, u32)>,
    /// Modes proposés par l'écran : (largeur, hauteur, Hz).
    pub modes: Vec<(u32, u32, f64)>,
}

/// « 2560x1440@164.96Hz » → (2560, 1440, 164.96).
fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let (res, hz) = s.trim().split_once('@')?;
    let (w, h) = res.split_once('x')?;
    Some((
        w.parse().ok()?,
        h.parse().ok()?,
        hz.trim_end_matches("Hz").parse().ok()?,
    ))
}

/// Taille du premier mode (le préféré) du connecteur branché `name` sous `drm`
/// (`card1-DP-2/modes` contient « 2560x1440 » par ligne).
fn preferred_size(drm: &Path, name: &str) -> Option<(u32, u32)> {
    let suffix = format!("-{name}");
    std::fs::read_dir(drm).ok()?.flatten().find_map(|e| {
        let dir = e.file_name();
        let card = dir.to_str()?.strip_suffix(&suffix)?;
        // « card1 » seul : sinon « DP-1 » trouverait aussi « card1-eDP-1 » ou « card1-HDMI-A-1 ».
        if !card.starts_with("card") || card.contains('-') {
            return None;
        }
        let status = std::fs::read_to_string(e.path().join("status")).ok()?;
        if status.trim() != "connected" {
            return None;
        }
        let modes = std::fs::read_to_string(e.path().join("modes")).ok()?;
        let (w, h) = modes.lines().next()?.split_once('x')?;
        Some((w.parse().ok()?, h.trim_end_matches('i').parse().ok()?))
    })
}

/// Plus grand puis plus rapide (le « findBiggestFastest » de KWin).
fn biggest_fastest<'a>(it: impl Iterator<Item = &'a (u32, u32, f64)>) -> Option<(u32, u32, f64)> {
    it.copied().max_by(|a, b| {
        let (pa, pb) = (
            u64::from(a.0) * u64::from(a.1),
            u64::from(b.0) * u64::from(b.1),
        );
        pa.cmp(&pb).then(a.2.total_cmp(&b.2))
    })
}

/// Choix de KWin. `native` = taille du mode préféré si on la connaît.
pub fn choose(modes: &[(u32, u32, f64)], native: Option<(u32, u32)>) -> Option<(u32, u32, u32)> {
    let size = native.or_else(|| biggest_fastest(modes.iter()).map(|m| (m.0, m.1)))?;
    let top = modes
        .iter()
        .filter(|m| (m.0, m.1) == size)
        .map(|m| m.2)
        .max_by(f64::total_cmp);
    if let Some(hz) = top.filter(|hz| *hz >= 49.5) {
        return Some((size.0, size.1, hz.round() as u32));
    }
    let m = biggest_fastest(modes.iter().filter(|m| m.2 >= 49.5))
        .or_else(|| biggest_fastest(modes.iter()))?;
    Some((m.0, m.1, m.2.round() as u32))
}

pub fn parse_monitors(json: &str) -> Vec<Mon> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    list.iter()
        .filter_map(|m| {
            let modes: Vec<_> = m
                .get("availableModes")?
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter_map(parse_mode)
                .collect();
            Some(Mon {
                name: m.get("name")?.as_str()?.to_string(),
                w: m.get("width")?.as_u64()? as u32,
                h: m.get("height")?.as_u64()? as u32,
                hz: m.get("refreshRate")?.as_f64()?.round() as u32,
                x: m.get("x").and_then(Value::as_i64).unwrap_or(0),
                y: m.get("y").and_then(Value::as_i64).unwrap_or(0),
                scale: m.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
                native: None,
                modes,
            })
        })
        .collect()
}

impl Mon {
    /// Meilleur mode selon KWin, sauf écrans VGA.
    pub fn best(&self) -> Option<(u32, u32, u32)> {
        if self.name.contains("VGA") {
            return None;
        }
        choose(&self.modes, self.native.or(Some((self.w, self.h))))
    }
}

/// Vrai si l'écran est laissé au choix automatique : pas de ligne pour lui (ni de ligne de repli),
/// ou une ligne réglée sur « max ». Tout réglage explicite est respecté.
pub fn auto_max(rules: &[Monitor], name: &str) -> bool {
    match rules
        .iter()
        .find(|r| r.name == name)
        .or_else(|| rules.iter().find(|r| r.name.is_empty()))
    {
        None => true,
        Some(r) => !r.disabled && r.mode.trim() == "max",
    }
}

fn key(name: &str, m: (u32, u32, u32)) -> String {
    format!("{name}@{}x{}@{}", m.0, m.1, m.2)
}

/// Remet à zéro les essais d'un écran qui est au mode maximal. Rend `true` dans ce cas.
fn settled(m: &Mon, attempts: &mut HashMap<String, u32>) -> bool {
    let at_best = m.best().is_some_and(|b| (m.w, m.h, m.hz) == b);
    if at_best {
        attempts.retain(|k, _| !k.starts_with(&format!("{}@", m.name)));
    }
    at_best
}

/// Commandes Lua à envoyer. Un écran déjà au maximum remet son compteur à zéro ; un mode qui ne
/// « prend » pas est abandonné après `MAX_ATTEMPTS` essais, pour ne jamais boucler.
pub fn plan(
    mons: &[Mon],
    rules: &[Monitor],
    attempts: &mut HashMap<String, u32>,
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in mons {
        if !crate::hypr::valid_output(&m.name) || !auto_max(rules, &m.name) {
            continue;
        }
        let Some(best) = m.best() else { continue };
        if settled(m, attempts) {
            continue;
        }
        let n = attempts.entry(key(&m.name, best)).or_insert(0);
        if *n >= MAX_ATTEMPTS {
            continue;
        }
        *n += 1;
        let (w, h, hz) = best;
        out.push((
            format!("{} : {}x{}@{} → {w}x{h}@{hz}", m.name, m.w, m.h, m.hz),
            monitor_lua(m, best),
        ));
    }
    out
}

fn monitor_lua(m: &Mon, (w, h, hz): (u32, u32, u32)) -> String {
    format!(
        "hl.monitor({{ output = \"{}\", mode = \"{w}x{h}@{hz}\", position = \"{}x{}\", scale = \"{}\" }})",
        m.name, m.x, m.y, m.scale
    )
}

/// Lignes Lua qui figent, pour les écrans laissés au choix automatique, le mode maximal déjà
/// retenu. Sans elles, chaque rechargement de la config repassait l'écran en `preferred` (souvent
/// 60 Hz) avant que `core` ne remette le maximum : deux changements de mode, donc deux coupures
/// d'image. Ici le rechargement redemande le mode courant et Hyprland n'a rien à changer.
pub fn pinned_lua(mons: &[Mon], rules: &[Monitor]) -> String {
    mons.iter()
        .filter(|m| crate::hypr::valid_output(&m.name) && auto_max(rules, &m.name))
        .filter_map(|m| Some(monitor_lua(m, m.best()?) + "\n"))
        .collect()
}

/// Même chose depuis Hyprland en marche ; vide s'il ne répond pas (démarrage de session).
pub fn pinned_lua_now(dir: &Path, rules: &[Monitor]) -> String {
    read(dir).map_or_else(String::new, |m| pinned_lua(&m, rules))
}

fn read(dir: &Path) -> Option<Vec<Mon>> {
    crate::hypr::request_at(dir, "j/monitors all")
        .ok()
        .map(|j| {
            let mut mons = parse_monitors(&j);
            for m in &mut mons {
                m.native = preferred_size(Path::new("/sys/class/drm"), &m.name);
            }
            mons
        })
}

/// Relève les écrans et applique ce qui manque. Chaque essai est vérifié et noté dans le journal.
pub fn apply(dir: &Path, rules: &[Monitor], attempts: &mut HashMap<String, u32>) {
    let Some(mons) = read(dir) else { return };
    for (what, lua) in plan(&mons, rules, attempts) {
        let out = protocols::proc::output(
            std::process::Command::new("hyprctl").args(["eval", &lua]),
            HYPRCTL_TIMEOUT,
        );
        let said = match &out {
            Ok(o) => format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
            Err(e) => e.to_string(),
        };
        // Hyprland applique le mode pendant l'appel ou juste après : on revérifie un instant plus tard.
        std::thread::sleep(std::time::Duration::from_millis(400));
        let name = what.split(' ').next().unwrap_or("");
        let now = read(dir).and_then(|v| v.into_iter().find(|m| m.name == name));
        let state = match now {
            Some(m) => {
                // Un essai réussi ne compte pas : un rechargement de la config remet l'écran
                // au mode « preferred », et sans cela l'abandon survenait au 4ᵉ Apply.
                settled(&m, attempts);
                format!("écran maintenant en {}x{}@{}", m.w, m.h, m.hz)
            }
            None => "écran illisible".into(),
        };
        eprintln!(
            "fréquence maximale {what} ; réponse de Hyprland : « {} » ; {state}",
            said.trim()
        );
    }
}

/// Lignes utiles du journal de Hyprland (`hyprctl rollinglog`) : modes refusés au test DRM
/// (« REJECTED available mode … »), cause la plus fréquente d'un retour silencieux à 60 Hz.
pub fn rejected_lines(log: &str) -> Vec<String> {
    let v: Vec<String> = log
        .lines()
        .filter(|l| {
            l.contains("REJECTED")
                || l.contains("NO FALLBACK")
                || l.contains("INVALID one was requested")
        })
        .map(|l| l.trim().to_string())
        .collect();
    let skip = v.len().saturating_sub(12);
    v.into_iter().skip(skip).collect()
}

/// Texte de diagnostic (`hyprsimple-core modes`) : ce que `core` voit et ce qu'il ferait.
pub fn report(dir: &Path, rules: &[Monitor]) -> String {
    let Some(mons) = read(dir) else {
        return "Hyprland ne répond pas sur son socket.".into();
    };
    if mons.is_empty() {
        return "Aucun écran lu (réponse vide ou illisible).".into();
    }
    let mut t = String::new();
    for m in &mons {
        let best = m
            .best()
            .map(|b| format!("{}x{}@{}", b.0, b.1, b.2))
            .unwrap_or_else(|| "aucun".into());
        let verdict = if !auto_max(rules, &m.name) {
            "réglage explicite dans tes réglages : non touché"
        } else if m.best().is_some_and(|b| (m.w, m.h, m.hz) == b) {
            "déjà au maximum"
        } else {
            "serait changé"
        };
        t += &format!(
            "{} : actuel {}x{}@{} ; meilleur {best} ; {} modes proposés ; {verdict}\n",
            m.name,
            m.w,
            m.h,
            m.hz,
            m.modes.len()
        );
    }
    let log = protocols::proc::output(
        std::process::Command::new("hyprctl").arg("rollinglog"),
        HYPRCTL_TIMEOUT,
    )
    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    .unwrap_or_default();
    let bad = rejected_lines(&log);
    if bad.is_empty() {
        t += "Journal de Hyprland : aucun mode refusé par l'écran.\n";
    } else {
        t += "Journal de Hyprland : modes REFUSÉS par l'écran ou la carte (Hyprland retombe alors sur un autre mode) :\n";
        for l in bad {
            t += &format!("  {l}\n");
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, mode: &str) -> Monitor {
        Monitor {
            name: name.into(),
            mode: mode.into(),
            position: "auto".into(),
            scale: 1.0,
            disabled: false,
        }
    }

    const M1440: &[(u32, u32, f64)] = &[
        (2560, 1440, 59.95),
        (2560, 1440, 164.96),
        (1920, 1080, 239.76),
        (1920, 1080, 60.0),
    ];

    fn mon(hz: u32) -> Mon {
        Mon {
            name: "DP-2".into(),
            w: 2560,
            h: 1440,
            hz,
            x: 0,
            y: 0,
            scale: 1.0,
            native: None,
            modes: M1440.to_vec(),
        }
    }

    #[test]
    fn a_successful_change_does_not_use_up_the_attempts() {
        // Chaque rechargement de la config remet l'écran à 60 Hz : sans remise à zéro après un
        // essai réussi, `core` abandonnait la fréquence maximale au 4ᵉ rechargement.
        let rules = [];
        let mut tried = HashMap::new();
        for _ in 0..10 {
            assert_eq!(plan(&[mon(60)], &rules, &mut tried).len(), 1);
            assert!(settled(&mon(165), &mut tried));
        }
        // Un mode qui ne « prend » jamais reste limité à MAX_ATTEMPTS.
        let mut tried = HashMap::new();
        let n = (0..10)
            .filter(|_| !plan(&[mon(60)], &rules, &mut tried).is_empty())
            .count();
        assert_eq!(n as u32, MAX_ATTEMPTS);
    }

    #[test]
    fn reload_keeps_the_current_max_mode_instead_of_preferred() {
        let l = pinned_lua(&[mon(60)], &[]);
        assert_eq!(
            l,
            "hl.monitor({ output = \"DP-2\", mode = \"2560x1440@165\", position = \"0x0\", scale = \"1\" })\n"
        );
        // Un mode imposé par l'utilisateur n'est jamais figé par `core`.
        let fixed = [rule("DP-2", "1920x1080@60")];
        assert_eq!(pinned_lua(&[mon(60)], &fixed), "");
    }

    #[test]
    fn kwin_keeps_the_native_size_then_highest_refresh() {
        // Un 1080p à 240 Hz ne bat pas le 1440p natif.
        assert_eq!(choose(M1440, Some((2560, 1440))), Some((2560, 1440, 165)));
        // Taille native inconnue : le plus grand mode.
        assert_eq!(choose(M1440, None), Some((2560, 1440, 165)));
        // La taille préférée prime même si l'écran accepte plus grand (cas d'un panneau 1080p qui accepte du 4K).
        let m = [(3840, 2160, 30.0), (1920, 1080, 60.0), (1920, 1080, 144.0)];
        assert_eq!(choose(&m, Some((1920, 1080))), Some((1920, 1080, 144)));
        // Fréquence native trop basse (< 50 Hz) : repli sur un mode plus utilisable, comme KWin.
        let m = [(3840, 2160, 30.0), (2560, 1440, 60.0), (1920, 1080, 120.0)];
        assert_eq!(choose(&m, Some((3840, 2160))), Some((2560, 1440, 60)));
        assert_eq!(choose(&[], None), None);
    }

    #[test]
    fn vga_is_left_alone() {
        let mut m = mon(60);
        m.name = "VGA-1".into();
        assert_eq!(m.best(), None);
    }

    #[test]
    fn explicit_settings_are_respected() {
        assert!(auto_max(&[], "DP-2"));
        assert!(auto_max(&[rule("DP-2", "max")], "DP-2"));
        assert!(!auto_max(&[rule("DP-2", "preferred")], "DP-2"));
        assert!(!auto_max(&[rule("DP-2", "1920x1080@60")], "DP-2"));
        assert!(!auto_max(&[rule("", "preferred")], "HDMI-A-1")); // ligne de repli explicite
        assert!(auto_max(&[rule("DP-1", "preferred")], "DP-2")); // un autre écran est réglé, pas celui-ci
        let mut off = rule("DP-2", "max");
        off.disabled = true;
        assert!(!auto_max(&[off], "DP-2"));
    }

    #[test]
    fn retries_a_few_times_then_gives_up_and_resets_when_at_max() {
        let mut a = HashMap::new();
        let first = plan(&[mon(60)], &[], &mut a);
        assert_eq!(
            first[0].1,
            "hl.monitor({ output = \"DP-2\", mode = \"2560x1440@165\", position = \"0x0\", scale = \"1\" })"
        );
        // Un échec isolé (réponse perdue, démarrage trop tôt) ne bloque pas : on réessaie.
        assert_eq!(plan(&[mon(60)], &[], &mut a).len(), 1);
        assert_eq!(plan(&[mon(60)], &[], &mut a).len(), 1);
        // Après trois essais sans succès : on abandonne, pas de boucle.
        assert!(plan(&[mon(60)], &[], &mut a).is_empty());
        // Vu au maximum : compteur remis à zéro (un rechargement ultérieur réapplique le mode).
        assert!(plan(&[mon(165)], &[], &mut a).is_empty());
        assert_eq!(plan(&[mon(60)], &[], &mut a).len(), 1);
    }

    #[test]
    fn rejected_modes_are_picked_from_the_log() {
        let log = "DEBUG ok\nERR Monitor DP-2: REJECTED available mode 2560x1440@165.00Hz!\nDEBUG autre\n";
        let r = rejected_lines(log);
        assert_eq!(r.len(), 1);
        assert!(r[0].contains("2560x1440@165"));
        assert!(rejected_lines("rien").is_empty());
    }

    #[test]
    fn a_new_screen_on_the_same_port_gets_its_own_resolution() {
        // L'ancien 1080p a laissé sa résolution : le nouvel écran 1440p affiche 1920x1080.
        let mut m = mon(240);
        (m.w, m.h) = (1920, 1080);
        m.native = Some((2560, 1440));
        assert_eq!(m.best(), Some((2560, 1440, 165)));
        assert!(plan(&[m], &[], &mut HashMap::new())[0]
            .1
            .contains("2560x1440@165"));
    }

    #[test]
    fn preferred_size_comes_from_the_connected_connector() {
        let drm = std::env::temp_dir().join(format!("hs-drm-{}", std::process::id()));
        for (dir, status, modes) in [
            ("card0-DP-2", "disconnected", ""),
            ("card1-DP-2", "connected", "2560x1440\n1920x1080\n"),
            ("card1-eDP-1", "connected", "1366x768\n"),
        ] {
            let d = drm.join(dir);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("status"), format!("{status}\n")).unwrap();
            std::fs::write(d.join("modes"), modes).unwrap();
        }
        assert_eq!(preferred_size(&drm, "DP-2"), Some((2560, 1440)));
        assert_eq!(preferred_size(&drm, "DP-1"), None);
        assert_eq!(preferred_size(&drm, "eDP-1"), Some((1366, 768)));
        std::fs::remove_dir_all(drm).unwrap();
    }

    #[test]
    fn parses_hyprctl_json() {
        let j = r#"[{"name":"DP-2","width":2560,"height":1440,"refreshRate":59.951,"x":0,"y":0,"scale":1.25,
            "availableModes":["2560x1440@164.96Hz","2560x1440@59.95Hz"]},{"name":"bad"}]"#;
        let r = parse_monitors(j);
        assert_eq!(r.len(), 1);
        assert_eq!(
            (r[0].hz, r[0].best(), r[0].scale),
            (60, Some((2560, 1440, 165)), 1.25)
        );
        assert!(parse_monitors("pas du json").is_empty());
    }
}
