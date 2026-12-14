//! Modes d'écran réels (`hyprctl monitors all -j`) : sert à régler la fréquence maximale.
//!
//! Pourquoi : le mode « preferred » est celui que l'écran DÉCLARE comme préféré, souvent du 60 Hz
//! même si l'écran sait faire 144 ou 165 Hz. La doc de Hyprland propose aussi « highrr », mais les
//! modes prédéfinis ne se combinent pas : il pourrait choisir une fréquence haute au prix d'une
//! résolution plus basse. On choisit donc nous-mêmes : résolution la plus haute, puis fréquence
//! la plus haute à cette résolution, écrite en clair (`2560x1440@165`).

use serde_json::Value;

#[derive(Debug, Clone, PartialEq)]
pub struct Mon {
    pub name: String,
    /// Mode actuel, ex. « 2560x1440@60 ».
    pub current: String,
    /// Meilleur mode proposé par l'écran, ex. « 2560x1440@165 ».
    pub best: String,
    pub scale: f64,
}

/// « 2560x1440@164.96Hz » → (2560, 1440, 164.96).
fn parse_mode(s: &str) -> Option<(u32, u32, f64)> {
    let (res, hz) = s.trim().split_once('@')?;
    let (w, h) = res.split_once('x')?;
    let hz = hz.trim_end_matches("Hz").parse::<f64>().ok()?;
    Some((w.parse().ok()?, h.parse().ok()?, hz))
}

fn fmt_mode(w: u32, h: u32, hz: f64) -> String {
    format!("{w}x{h}@{}", hz.round() as u32)
}

/// Résolution la plus haute, puis fréquence la plus haute à cette résolution.
pub fn best_mode(modes: &[String]) -> Option<String> {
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
    best.map(|(w, h, hz)| fmt_mode(w, h, hz))
}

pub fn parse_monitors(json: &str) -> Vec<Mon> {
    let Ok(Value::Array(list)) = serde_json::from_str::<Value>(json) else {
        return vec![];
    };
    list.iter()
        .filter_map(|m| {
            let name = m.get("name")?.as_str()?.to_string();
            let modes: Vec<String> = m
                .get("availableModes")?
                .as_array()?
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect();
            let current = fmt_mode(
                m.get("width")?.as_u64()? as u32,
                m.get("height")?.as_u64()? as u32,
                m.get("refreshRate")?.as_f64()?,
            );
            Some(Mon {
                name,
                current,
                best: best_mode(&modes)?,
                scale: m.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
            })
        })
        .collect()
}

/// Écrans branchés (lecture seule). Vide si Hyprland ne répond pas.
pub fn detect() -> Vec<Mon> {
    // Délai borné : cette fonction est appelée depuis le fil de l'interface.
    protocols::proc::output(
        std::process::Command::new("hyprctl").args(["monitors", "all", "-j"]),
        std::time::Duration::from_secs(3),
    )
    .ok()
    .filter(|o| o.status.success())
    .map(|o| parse_monitors(&String::from_utf8_lossy(&o.stdout)))
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn best_is_highest_resolution_then_highest_rate() {
        // Un 1080p à 240 Hz ne doit pas battre le 1440p natif.
        let m = v(&[
            "2560x1440@59.95Hz",
            "2560x1440@164.96Hz",
            "1920x1080@239.76Hz",
            "1920x1080@60.00Hz",
        ]);
        assert_eq!(best_mode(&m).as_deref(), Some("2560x1440@165"));
        assert_eq!(best_mode(&[]), None);
        assert_eq!(best_mode(&v(&["n'importe quoi"])), None);
    }

    #[test]
    fn parses_hyprctl_json() {
        let j = r#"[{"name":"DP-2","width":2560,"height":1440,"refreshRate":59.951,"scale":1.0,
            "availableModes":["2560x1440@164.96Hz","2560x1440@59.95Hz"]},
            {"name":"bad"}]"#;
        let r = parse_monitors(j);
        assert_eq!(r.len(), 1);
        assert_eq!(
            (
                r[0].name.as_str(),
                r[0].current.as_str(),
                r[0].best.as_str()
            ),
            ("DP-2", "2560x1440@60", "2560x1440@165")
        );
        assert!(parse_monitors("pas du json").is_empty());
    }
}
