//! Palette « Material You » légère : un thème complet à partir d'une seule couleur d'accent.
//! Les tons sont fixes (même logique que Material 3 : tons clairs/sombres d'une teinte),
//! calculés en HSL : instantané, sans dépendance.
use crate::config::{is_hex_color, ThemeCfg};

fn hsl_to_hex(h: f32, s: f32, l: f32) -> String {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let q = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", q(r), q(g), q(b))
}

/// Composantes d'une couleur `#rrggbb[aa]` (0 pour ce qui est illisible).
pub fn rgb(hex: &str) -> (u8, u8, u8) {
    let h = hex.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    (p(0), p(2), p(4))
}

/// `(teinte 0..360, saturation 0..1)` d'une couleur `#rrggbb`.
fn hue_sat(hex: &str) -> (f32, f32) {
    let p = |i: usize| f32::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
    let (r, g, b) = (p(1), p(3), p(5));
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let d = mx - mn;
    if d < 1e-6 {
        return (0.0, 0.0);
    }
    let h = if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let l = (mx + mn) / 2.0;
    (h * 60.0, d / (1.0 - (2.0 * l - 1.0).abs()))
}

/// Vrai si la couleur (`#rrggbb`) est sombre : sert à annoncer le thème clair/sombre aux applications.
pub fn is_dark(hex: &str) -> bool {
    hex.len() == 7 && hex.starts_with('#') && luminance(hex) < 0.4
}

fn luminance(hex: &str) -> f32 {
    let ch = |i: usize| {
        let v = f32::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(1) + 0.7152 * ch(3) + 0.0722 * ch(5)
}

/// Rapport de contraste WCAG entre deux couleurs `#rrggbb[aa]` (1 à 21).
pub fn contrast(a: &str, b: &str) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// Construit un thème sombre ou clair depuis `seed` (`#rrggbb`).
pub fn from_seed(seed: &str, dark: bool) -> Result<ThemeCfg, String> {
    if !is_hex_color(seed) || seed.len() != 7 {
        return Err("couleur #RRGGBB attendue".into());
    }
    let (h, s) = hue_sat(seed);
    let s = s.clamp(0.35, 0.9); // une graine grise reste lisible
    let (bg, surf, fg, muted, line, acc) = if dark {
        (0.08, 0.13, 0.90, 0.62, 0.28, 0.76)
    } else {
        (0.97, 0.93, 0.13, 0.42, 0.78, 0.32)
    };
    let tint = |sat: f32, l: f32| hsl_to_hex(h, sat, l);
    Ok(ThemeCfg {
        name: if dark { "dynamique" } else { "dynamique-clair" }.into(),
        description: format!("Palette dérivée de {seed}"),
        background: tint(0.18, bg),
        surface: tint(0.20, surf),
        foreground: tint(0.14, fg),
        muted: tint(0.10, muted),
        border_inactive: tint(0.12, line),
        accent: tint(s, acc),
        warn: hsl_to_hex(42.0, 0.85, if dark { 0.70 } else { 0.38 }),
        danger: hsl_to_hex(352.0, 0.80, if dark { 0.70 } else { 0.45 }),
        rounding: 18,
        gaps_in: 6,
        gaps_out: 12,
        opacity: 0.96,
        widget_style: crate::config::WidgetStyle::Pill,
        bar_margin: 8,
        ..ThemeCfg::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Component;

    #[test]
    fn valid_for_any_seed_and_both_modes() {
        for seed in [
            "#ff0000", "#00ff00", "#0000ff", "#808080", "#000000", "#ffffff", "#3584e4",
        ] {
            for dark in [true, false] {
                let t = from_seed(seed, dark).unwrap();
                t.validate().unwrap_or_else(|e| panic!("{seed}: {e}"));
                assert_ne!(t.background, t.foreground);
            }
        }
    }

    #[test]
    fn dark_is_dark_light_is_light() {
        let lum = |h: &str| u8::from_str_radix(&h[1..3], 16).unwrap();
        let d = from_seed("#3584e4", true).unwrap();
        let l = from_seed("#3584e4", false).unwrap();
        assert!(lum(&d.background) < 60 && lum(&d.foreground) > 180);
        assert!(lum(&l.background) > 200 && lum(&l.foreground) < 90);
    }

    #[test]
    fn generated_palettes_are_readable() {
        for seed in [
            "#ff0000", "#00ff00", "#0000ff", "#808080", "#3584e4", "#ffd400",
        ] {
            for dark in [true, false] {
                let t = from_seed(seed, dark).unwrap();
                assert!(
                    contrast(&t.foreground, &t.background) >= 7.0,
                    "{seed} texte"
                );
                assert!(contrast(&t.foreground, &t.surface) >= 7.0, "{seed} surface");
                assert!(contrast(&t.accent, &t.background) >= 3.0, "{seed} accent");
                assert!(contrast(&t.muted, &t.background) >= 3.0, "{seed} muted");
                assert!(contrast(&t.danger, &t.background) >= 3.0, "{seed} danger");
            }
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(from_seed("rouge", true).is_err());
        assert!(from_seed("#ff000080", true).is_err());
    }
}
