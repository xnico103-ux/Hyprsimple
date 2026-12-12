//! Fréquence maximale automatique des écrans.
//!
//! Le mode « preferred » de Hyprland est celui que l'écran DÉCLARE préféré : souvent 60 Hz même
//! sur un écran 144/165 Hz. Pour tout écran sans réglage de l'utilisateur (ou réglé sur « max »),
//! on relève les modes réels (`j/monitors`, `availableModes`) et on applique la résolution la plus
//! haute à la fréquence la plus haute, via `hyprctl eval 'hl.monitor(...)'` (doc : « using-hyprctl »).
//! Aucun processus de plus : appelé par la boucle d'événements de `core` (démarrage, écran branché,
//! rechargement). Un réglage explicite (`preferred`, `1920x1080@60`, écran éteint) n'est jamais touché.
use protocols::config::Monitor;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Mon {
    pub name: String,
    pub w: u32,
    pub h: u32,
    pub hz: u32,
    pub x: i64,
    pub y: i64,
    pub scale: f64,
    pub best: (u32, u32, u32),
}

/// « 2560x1440@164.96Hz » → (2560, 1440, 164.96).
fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let (res, hz) = s.trim().split_once('@')?;
    let (w, h) = res.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, hz.trim_end_matches("Hz").parse().ok()?))
}

/// Résolution la plus haute, puis fréquence la plus haute à cette résolution.
pub fn best_mode(modes: &[&str]) -> Option<(u32, u32, u32)> {
    let mut best: Option<(u32, u32, f64)> = None;
    for (w, h, hz) in modes.iter().filter_map(|m| parse_mode(m)) {
        let better = match best {
            None => true,
            Some((bw, bh, bhz)) => {
                let (a, b) = (u64::from(w) * u64::from(h), u64::from(bw) * u64::from(bh));
                a > b || (a == b && hz > bhz)
            }
        };
        if better {
            best = Some((w, h, hz));
        }
    }
    best.map(|(w, h, hz)| (w, h, hz.round() as u32))
}

pub fn parse_monitors(json: &str) -> Vec<Mon> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    list.iter()
        .filter_map(|m| {
            let modes: Vec<&str> = m.get("availableModes")?.as_array()?.iter().filter_map(Value::as_str).collect();
            Some(Mon {
                name: m.get("name")?.as_str()?.to_string(),
                w: m.get("width")?.as_u64()? as u32,
                h: m.get("height")?.as_u64()? as u32,
                hz: m.get("refreshRate")?.as_f64()?.round() as u32,
                x: m.get("x").and_then(Value::as_i64).unwrap_or(0),
                y: m.get("y").and_then(Value::as_i64).unwrap_or(0),
                scale: m.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
                best: best_mode(&modes)?,
            })
        })
        .collect()
}

/// Vrai si l'écran est laissé au choix automatique : pas de ligne pour lui (ni de ligne de repli),
/// ou une ligne réglée sur « max ». Tout réglage explicite est respecté.
pub fn auto_max(rules: &[Monitor], name: &str) -> bool {
    match rules.iter().find(|r| r.name == name).or_else(|| rules.iter().find(|r| r.name.is_empty())) {
        None => true,
        Some(r) => !r.disabled && r.mode.trim() == "max",
    }
}

/// Commandes Lua à envoyer. `tried` retient ce qui a déjà été essayé pour ne jamais boucler si un
/// écran refuse le mode (câble, bande passante) : un essai par écran et par mode.
pub fn plan(mons: &[Mon], rules: &[Monitor], tried: &mut HashSet<String>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in mons {
        if !crate::hypr::valid_output(&m.name) || !auto_max(rules, &m.name) {
            continue;
        }
        let (w, h, hz) = m.best;
        if (m.w, m.h, m.hz) == (w, h, hz) {
            continue;
        }
        if !tried.insert(format!("{}@{w}x{h}@{hz}", m.name)) {
            continue;
        }
        let lua = format!(
            "hl.monitor({{ output = \"{}\", mode = \"{w}x{h}@{hz}\", position = \"{}x{}\", scale = \"{}\" }})",
            m.name, m.x, m.y, m.scale
        );
        out.push((format!("{} : {}x{}@{} → {w}x{h}@{hz}", m.name, m.w, m.h, m.hz), lua));
    }
    out
}

/// Relève les écrans et applique ce qui manque. Une ligne de journal par changement.
pub fn apply(dir: &Path, rules: &[Monitor], tried: &mut HashSet<String>) {
    let Ok(json) = crate::hypr::request_at(dir, "j/monitors all") else { return };
    for (what, lua) in plan(&parse_monitors(&json), rules, tried) {
        let ok = std::process::Command::new("hyprctl")
            .args(["eval", &lua])
            .output()
            .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "ok")
            .unwrap_or(false);
        eprintln!("fréquence maximale {what} : {}", if ok { "appliquée" } else { "refusée" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str, mode: &str) -> Monitor {
        Monitor { name: name.into(), mode: mode.into(), position: "auto".into(), scale: 1.0, disabled: false }
    }

    fn mon(hz: u32) -> Mon {
        Mon { name: "DP-2".into(), w: 2560, h: 1440, hz, x: 0, y: 0, scale: 1.0, best: (2560, 1440, 165) }
    }

    #[test]
    fn best_keeps_native_resolution() {
        let m = ["2560x1440@59.95Hz", "2560x1440@164.96Hz", "1920x1080@239.76Hz"];
        assert_eq!(best_mode(&m), Some((2560, 1440, 165)));
        assert_eq!(best_mode(&[]), None);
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
    fn applies_once_and_never_loops() {
        let mut tried = HashSet::new();
        let p = plan(&[mon(60)], &[], &mut tried);
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].1,
            "hl.monitor({ output = \"DP-2\", mode = \"2560x1440@165\", position = \"0x0\", scale = \"1\" })"
        );
        // L'écran a refusé et reste à 60 Hz : pas de nouvel essai du même mode.
        assert!(plan(&[mon(60)], &[], &mut tried).is_empty());
        // Déjà au maximum : rien à faire.
        assert!(plan(&[mon(165)], &[], &mut HashSet::new()).is_empty());
    }

    #[test]
    fn parses_hyprctl_json() {
        let j = r#"[{"name":"DP-2","width":2560,"height":1440,"refreshRate":59.951,"x":0,"y":0,"scale":1.25,
            "availableModes":["2560x1440@164.96Hz","2560x1440@59.95Hz"]},{"name":"bad"}]"#;
        let r = parse_monitors(j);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].hz, r[0].best, r[0].scale), (60, (2560, 1440, 165), 1.25));
        assert!(parse_monitors("pas du json").is_empty());
    }
}
