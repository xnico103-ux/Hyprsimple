//! Luminosité : écran intégré (sysfs et `brightnessctl`) ou externe ([`crate::ddc`]).
use crate::{ddc, run};

/// Luminosité : rétroéclairage du portable, lu dans sysfs, sinon écran externe de PC fixe en
/// DDC/CI (`ddcutil`). `brightnessctl` ne sert pas à la lecture : sans rétroéclairage il se rabat
/// sur la première LED trouvée (verrouillage majuscule du clavier) et annonçait 0 %.
pub fn read_brightness() -> Option<u32> {
    backlight_percent().or_else(ddc::read)
}

/// Règle la luminosité (1–100 %) par la même voie que `read_brightness`.
pub fn set_brightness(percent: u32) -> bool {
    let v = percent.clamp(1, 100);
    if backlight_percent().is_some() {
        run(
            "brightnessctl",
            &["-c", "backlight", "set", &format!("{v}%")],
        )
    } else {
        ddc::write(v)
    }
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
