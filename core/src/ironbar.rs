//! Génère la config et le CSS d'Ironbar depuis `bar.toml` et `theme.toml`.
//! Ironbar lit ces fichiers via `IRONBAR_CONFIG` / `IRONBAR_CSS` (voir l'unité systemd).
//!
//! Un module `widget:<nom>` devient un `label` alimenté par `hyprsimple-core watch <nom>`,
//! qui n'écrit une ligne qu'à chaque mise à jour du widget (aucun polling).
use protocols::config::{BarCfg, BarPosition, ThemeCfg};
use std::fmt::Write;

fn module(m: &str) -> String {
    match m.strip_prefix("widget:") {
        Some(name) => format!(
            "{{ type = \"label\", name = \"hs-{name}\", label = \"{{{{watch:hyprsimple-core watch {name}}}}}\" }}"
        ),
        None => format!("{{ type = \"{m}\" }}"),
    }
}

fn list(key: &str, items: &[String]) -> String {
    let body: Vec<String> = items.iter().map(|m| format!("  {},", module(m))).collect();
    format!("{key} = [\n{}\n]\n", body.join("\n"))
}

pub fn config(bar: &BarCfg) -> String {
    let mut o = String::new();
    let pos = match bar.position {
        BarPosition::Top => "top",
        BarPosition::Bottom => "bottom",
    };
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(
        o,
        "position = \"{pos}\"\nheight = {}\nanchor_to_edges = true\n",
        bar.height
    );
    o.push_str(&list("start", &bar.left));
    o.push('\n');
    o.push_str(&list("center", &bar.center));
    o.push('\n');
    o.push_str(&list("end", &bar.right));
    o
}

fn rgb(c: &str) -> (u8, u8, u8) {
    let h = c.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    (p(0), p(2), p(4))
}

pub fn css(t: &ThemeCfg) -> String {
    let (r, g, b) = rgb(&t.background);
    format!(
        "/* Généré par Hyprsimple : ne pas modifier. */\n\
* {{ font-family: \"{font}\"; border: none; box-shadow: none; }}\n\
#bar {{ background-color: rgba({r}, {g}, {b}, {op:.2}); color: {fg}; border-radius: {rad}px; }}\n\
.workspaces .item.focused {{ color: {accent}; }}\n",
        font = t.font,
        op = t.opacity,
        fg = &t.foreground[..7],
        rad = t.rounding,
        accent = &t.accent[..7],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_contains_modules_and_is_valid_toml() {
        let mut b = BarCfg::default();
        b.right.push("widget:clock".into());
        let s = config(&b);
        assert!(s.contains("position = \"top\""));
        assert!(s.contains("{ type = \"workspaces\" }"));
        assert!(s.contains("{{watch:hyprsimple-core watch clock}}"));
        let v: toml::Value = toml::from_str(&s).expect("TOML valide");
        assert_eq!(v["end"].as_array().unwrap().len(), 2);
        assert_eq!(v["height"].as_integer(), Some(32));
    }

    #[test]
    fn css_uses_theme() {
        let s = css(&ThemeCfg::default());
        assert!(s.contains("rgba(17, 17, 27, 0.95)"));
        assert!(s.contains("#89b4fa"));
        assert!(s.contains("border-radius: 10px"));
    }
}
