//! Génère `generated/hyprlock.conf` depuis `theme.toml` : l'écran de verrouillage suit le thème.
//! Hyprlock est lancé avec `-c` sur ce fichier ; les couleurs sont validées en amont (`ThemeCfg`).
use protocols::config::ThemeCfg;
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

pub fn config(t: &ThemeCfg) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(o, "general {{\n    hide_cursor = true\n}}\n");
    let _ = writeln!(
        o,
        "background {{\n    monitor =\n    color = {}\n}}\n",
        color(&t.background)
    );
    let _ = writeln!(
        o,
        "label {{\n    monitor =\n    text = $TIME\n    color = {}\n    font_size = 72\n    font_family = {}\n    position = 0, 160\n    halign = center\n    valign = center\n}}\n",
        color(&t.foreground),
        t.font
    );
    let _ = writeln!(
        o,
        "input-field {{\n    monitor =\n    size = 260, 48\n    outline_thickness = {}\n    rounding = {}\n    inner_color = {}\n    outer_color = {}\n    check_color = {}\n    font_color = {}\n    font_family = {}\n    placeholder_text = Mot de passe\n    position = 0, -40\n    halign = center\n    valign = center\n}}",
        t.border_size.max(1),
        t.rounding,
        color(&t.background),
        color(&t.accent),
        color(&t.accent),
        color(&t.foreground),
        t.font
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
}
