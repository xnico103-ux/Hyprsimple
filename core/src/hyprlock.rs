//! Génère `generated/hyprlock.conf` depuis `theme.toml` : l'écran de verrouillage suit le thème.
//! Hyprlock est lancé avec `-c` sur ce fichier ; les couleurs sont validées en amont (`ThemeCfg`).
use protocols::config::{LockLayout, ThemeCfg};
use std::fmt::Write;

/// `#rrggbb` ou `#rrggbbaa` → `rgba(rrggbbaa)`.
fn color(c: &str) -> String {
    let hex = c.trim_start_matches('#');
    if hex.len() == 6 {
        format!("rgba({hex}ff)")
    } else {
        format!("rgba({hex})")
    }
}

/// `#rrggbb[aa]` → `##rrggbb` (échappement des couleurs dans le texte pango de Hyprlock).
fn pango(c: &str) -> String {
    format!("#{}", &c[..7])
}

/// Emplacement d'un élément : alignement horizontal, vertical, décalage x et y.
type Spot = (&'static str, &'static str, i32, i32);

pub fn config(t: &ThemeCfg) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(o, "general {{\n    hide_cursor = true\n}}\n");
    let _ = writeln!(
        o,
        "background {{\n    monitor =\n    color = {}\n}}\n",
        color(&t.background)
    );
    // (alignement de l'horloge, son décalage), (alignement du champ, son décalage).
    let size = t.lock_clock_size;
    let (clock, field): (Spot, Spot) = match t.lock_layout {
        LockLayout::Center => (("center", "center", 0, 160), ("center", "center", 0, -40)),
        LockLayout::Left => (("left", "top", 80, -80), ("left", "bottom", 80, 80)),
        LockLayout::Bottom => (("center", "bottom", 0, 90), ("center", "center", 0, 0)),
    };
    let _ = writeln!(
        o,
        "label {{\n    monitor =\n    text = $TIME\n    color = {}\n    font_size = {size}\n    font_family = {}\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}\n",
        color(&t.foreground),
        t.font_mono,
        clock.2,
        clock.3,
        clock.0,
        clock.1
    );
    if t.lock_show_date {
        // Juste sous l'horloge (y positif = vers le haut dans Hyprlock).
        let gap = i32::try_from(size).unwrap_or(72) * 7 / 10;
        let (x, y) = (clock.2, clock.3 - gap);
        let _ = writeln!(
            o,
            "label {{\n    monitor =\n    text = cmd[update:60000] date +'%A %-d %B'\n    color = {}\n    font_size = 16\n    font_family = {}\n    position = {x}, {y}\n    halign = {}\n    valign = {}\n}}\n",
            color(&t.muted),
            t.font_mono,
            clock.0,
            clock.1
        );
    }
    let _ = writeln!(
        o,
        "input-field {{\n    monitor =\n    size = 280, 52\n    outline_thickness = {}\n    rounding = {}\n    inner_color = {}\n    outer_color = {}\n    check_color = {}\n    fail_color = {}\n    capslock_color = {}\n    font_color = {}\n    font_family = {}\n    dots_spacing = 0.3\n    fade_on_empty = false\n    placeholder_text = <span foreground=\"#{}\">Mot de passe</span>\n    fail_text = $FAIL\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}",
        t.border_size.max(1),
        t.rounding,
        color(&t.surface),
        color(&t.accent),
        color(&t.warn),
        color(&t.danger),
        color(&t.warn),
        color(&t.foreground),
        t.font,
        pango(&t.muted),
        field.2,
        field.3,
        field.0,
        field.1
    );
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_theme() {
        let t = ThemeCfg {
            accent: "#ff0000".into(),
            background: "#00112233".into(),
            rounding: 7,
            font: "Fira Sans".into(),
            ..Default::default()
        };
        let s = config(&t);
        assert!(s.contains("outer_color = rgba(ff0000ff)"));
        assert!(s.contains("color = rgba(00112233)"));
        assert!(s.contains("rounding = 7"));
        assert!(s.contains("font_family = Fira Sans"));
    }

    #[test]
    fn layouts_move_the_widgets() {
        let at = |l, key: &str| {
            let t = ThemeCfg {
                lock_layout: l,
                ..Default::default()
            };
            config(&t).contains(key)
        };
        assert!(at(LockLayout::Center, "position = 0, 160"));
        assert!(at(LockLayout::Left, "halign = left"));
        assert!(at(LockLayout::Bottom, "valign = bottom"));
    }

    #[test]
    fn date_only_when_asked_and_alerts_use_theme_colors() {
        let t = ThemeCfg {
            lock_show_date: true,
            danger: "#d71921".into(),
            ..Default::default()
        };
        let s = config(&t);
        assert!(s.contains("date +'%A %-d %B'"));
        assert!(s.contains("fail_color = rgba(d71921ff)"));
        assert!(!config(&ThemeCfg::default()).contains("date +"));
    }
}
