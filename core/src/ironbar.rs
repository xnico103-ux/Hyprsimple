//! Génère la config et le CSS d'Ironbar depuis `bar.toml` et `theme.toml`.
//! Ironbar lit ces fichiers via `IRONBAR_CONFIG` / `IRONBAR_CSS` (voir l'unité systemd).
//!
//! Un module `widget:<nom>` devient un `label` alimenté par `hyprsimple-core watch <nom>`,
//! qui n'écrit une ligne qu'à chaque mise à jour du widget (aucun polling).
use protocols::config::{BarCfg, BarPosition, ThemeCfg, WidgetStyle};
use std::fmt::Write;

fn module(m: &str) -> String {
    if m == "panel" {
        // Bouton qui ouvre le panneau rapide ; rien ne tourne tant qu'on n'y touche pas.
        return "{ type = \"custom\", name = \"hs-panel\", bar = [{ type = \"button\", label = \"≡\", on_click = \"!hyprsimple-panel\" }] }".into();
    }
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

/// `workspaces` : nombre de bureaux fixes (0 = dynamiques). Fixes, ils restent tous affichés,
/// vides ou non, dans un ordre stable (sinon la rangée change de taille à chaque fenêtre).
pub fn config(bar: &BarCfg, t: &ThemeCfg, workspaces: u32) -> String {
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
    if t.bar_margin > 0 {
        // Barre flottante : marge sur le bord d'ancrage et sur les deux côtés.
        let m = t.bar_margin;
        let far = match bar.position {
            BarPosition::Top => "top",
            BarPosition::Bottom => "bottom",
        };
        let _ = writeln!(
            o,
            "margin.{far} = {m}\nmargin.left = {m}\nmargin.right = {m}\n"
        );
    }
    // Une seule horloge : si le widget Hyprsimple `clock` est présent, le module Ironbar natif
    // du même nom est ignoré (sinon l'heure s'afficherait deux fois).
    let has_widget_clock = bar
        .left
        .iter()
        .chain(&bar.center)
        .chain(&bar.right)
        .any(|m| m == "widget:clock");
    let keep = |v: &[String]| -> Vec<String> {
        v.iter()
            .filter(|m| !(has_widget_clock && m.as_str() == "clock"))
            .cloned()
            .collect()
    };
    o.push_str(&list("start", &keep(&bar.left)));
    o.push('\n');
    o.push_str(&list("center", &keep(&bar.center)));
    o.push('\n');
    o.push_str(&list("end", &keep(&bar.right)));
    if workspaces > 0 {
        let fav: Vec<String> = (1..=workspaces).map(|i| format!("\"{i}\"")).collect();
        o = o.replace(
            "{ type = \"workspaces\" }",
            &format!(
                "{{ type = \"workspaces\", favorites = [{}] }}",
                fav.join(", ")
            ),
        );
    }
    o
}

fn rgb(c: &str) -> (u8, u8, u8) {
    let h = c.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap_or(0);
    (p(0), p(2), p(4))
}

/// `bar_height` : hauteur de la barre, pour que les cases des bureaux soient de vrais carrés.
pub fn css(t: &ThemeCfg, bar_height: u32) -> String {
    // Case de 24 px (bordure de 2 px comprise) centrée dans la barre : largeur = hauteur.
    let ws_margin = bar_height.saturating_sub(24) / 2;
    let (r, g, b) = rgb(&t.background);
    let (sr, sg, sb) = rgb(&t.surface);
    let (fg, accent, muted, surface) = (
        &t.foreground[..7],
        &t.accent[..7],
        &t.muted[..7],
        format!("rgb({sr}, {sg}, {sb})"),
    );
    let rad = t.rounding;
    let mut o = format!(
        "/* Généré par Hyprsimple : ne pas modifier. */\n\
* {{ font-family: \"{font}\"; border: none; box-shadow: none; background-image: none; text-shadow: none; }}\n\
button {{ background-color: transparent; color: {fg}; min-height: 0; min-width: 0; }}\n\
window, window.background {{ background-color: transparent; }}\n\
#bar {{ background-color: rgba({r}, {g}, {b}, {op:.2}); color: {fg}; border-radius: {rad}px; }}\n\
#bar .label, #bar .clock {{ font-family: \"{mono}\"; font-size: 12px; letter-spacing: 0.3px; color: {fg}; }}\n\
#bar .label.urgent {{ color: {danger}; }}\n\
#bar .label.muted {{ color: {muted}; }}\n\
.workspaces .item {{ color: {muted}; min-width: 20px; min-height: 20px; padding: 0; margin: {wsm}px 2px; border: 2px solid transparent; border-radius: {rad}px; }}\n\
.workspaces .item label {{ padding: 0; margin: 0; }}\n\
.workspaces .item.inactive {{ opacity: 0.55; }}\n\
.workspaces .item.focused {{ color: {accent}; opacity: 1; }}\n\
#hs-panel button {{ background: transparent; color: {fg}; padding: 0 10px; margin: 0 3px; min-height: 0; }}\n",
        font = t.font,
        mono = t.font_mono,
        op = t.opacity,
        danger = &t.danger[..7],
        wsm = ws_margin,
    );
    // Forme des widgets et de l'espace de travail actif.
    o.push_str(&match t.widget_style {
        // Style par défaut : le même trait d'accent que les fenêtres, sous l'espace actif.
        WidgetStyle::Plain => format!(
            ".workspaces .item.focused {{ border-bottom-color: {accent}; }}\n"
        ),
        WidgetStyle::Pill => format!(
            "#bar .label, #bar .clock {{ background-color: {surface}; border-radius: 999px; padding: 2px 12px; margin: 4px 3px; }}\n\
#hs-panel button {{ background-color: {accent}; color: {bg}; border-radius: 999px; margin: 4px 3px; }}\n\
.workspaces .item.focused {{ background-color: {accent}; color: {bg}; }}\n",
            bg = &t.background[..7]
        ),
        WidgetStyle::Outline => format!(
            "#bar .label, #bar .clock {{ border: 1px solid {muted}; border-radius: {rad}px; padding: 1px 10px; margin: 4px 3px; }}\n\
#hs-panel button {{ border: 1px solid {accent}; color: {accent}; border-radius: {rad}px; margin: 4px 3px; }}\n\
.workspaces .item.focused {{ border-color: {accent}; }}\n"
        ),
        WidgetStyle::Underline => format!(
            "#bar .label, #bar .clock {{ border-bottom: 2px solid {muted}; padding: 0 8px; margin: 0 3px; }}\n\
.workspaces .item.focused {{ border-bottom-color: {accent}; }}\n"
        ),
    });
    o.push_str("#bar .clock .label { background: none; border: none; padding: 0; margin: 0; }\n");
    // Couleur propre à chaque widget (`#hs-<nom>` : voir `module`).
    for (w, c) in &t.widget_colors {
        let _ = writeln!(o, "#hs-{w} {{ color: {}; }}", &c[..7]);
    }
    // Direction artistique supplémentaire du thème, en dernier pour pouvoir tout surcharger.
    if !t.extra_css.trim().is_empty() {
        o.push_str("/* extra_css du thème */\n");
        o.push_str(t.extra_css.trim());
        o.push('\n');
    }
    // Les carreaux de bureau restent carrés quoi que dise le CSS du thème. Les thèmes sont copiés
    // chez l'utilisateur une seule fois : une copie ancienne garde des règles comme
    // `.workspaces .item.focused { border-bottom: none; }` (le carreau actif perd 2 px de haut)
    // ou `border-bottom-color: transparent` (contour ouvert en bas). Ce bloc vient donc APRÈS
    // l'extra_css : même épaisseur de bordure sur les quatre côtés et mêmes dimensions minimales
    // dans tous les états ; en style « contour », le carreau actif est entouré sur les quatre côtés.
    o.push_str(".workspaces .item, .workspaces .item.focused, .workspaces .item.inactive, .workspaces .item.visible, .workspaces .item.urgent { border-style: solid; border-width: 2px; min-width: 20px; min-height: 20px; padding: 0; }\n");
    if t.widget_style == WidgetStyle::Outline {
        let _ = writeln!(
            o,
            ".workspaces .item.focused {{ border-color: {}; }}",
            &t.accent[..7]
        );
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_contains_modules_and_is_valid_toml() {
        let mut b = BarCfg::default();
        b.right.push("widget:clock".into());
        let s = config(&b, &ThemeCfg::default(), 0);
        assert!(s.contains("position = \"top\""));
        assert!(s.contains("{ type = \"workspaces\" }"));
        assert!(s.contains("{{watch:hyprsimple-core watch clock}}"));
        let v: toml::Value = toml::from_str(&s).expect("TOML valide");
        assert_eq!(v["end"].as_array().unwrap().len(), 2);
        assert_eq!(v["height"].as_integer(), Some(32));
    }

    #[test]
    fn only_one_clock_is_shown() {
        let mut b = BarCfg::default(); // horloge native au centre
        b.right.push("widget:clock".into());
        let s = config(&b, &ThemeCfg::default(), 0);
        assert!(!s.contains("type = \"clock\""), "{s}");
        assert!(s.contains("watch:hyprsimple-core watch clock"));
        // Sans le widget, l'horloge native reste.
        let s = config(&BarCfg::default(), &ThemeCfg::default(), 0);
        assert!(s.contains("type = \"clock\""));
    }

    #[test]
    fn floating_bar_adds_margins_and_stays_valid_toml() {
        let t = ThemeCfg {
            bar_margin: 10,
            ..Default::default()
        };
        let s = config(&BarCfg::default(), &t, 0);
        let v: toml::Value = toml::from_str(&s).expect("TOML valide");
        assert_eq!(v["margin"]["top"].as_integer(), Some(10));
        assert_eq!(v["margin"]["left"].as_integer(), Some(10));
        assert!(toml::from_str::<toml::Value>(&config(
            &BarCfg::default(),
            &ThemeCfg::default(),
            0
        ))
        .unwrap()
        .get("margin")
        .is_none());
    }

    #[test]
    fn bar_window_is_transparent_so_rounded_corners_show_the_desktop() {
        // Sans cela le thème GTK peint la fenêtre : coins carrés gris autour de la barre arrondie.
        let c = css(&ThemeCfg::default(), 32);
        let w = c.find("window, window.background { background-color: transparent; }");
        assert!(w.is_some() && w < c.find("#bar {"), "{c}");
    }

    #[test]
    fn widget_styles_change_css() {
        use protocols::config::WidgetStyle::*;
        let css = |w| {
            css(
                &ThemeCfg {
                    widget_style: w,
                    ..Default::default()
                },
                32,
            )
        };
        assert!(css(Pill).contains("border-radius: 999px"));
        assert!(css(Outline).contains("border: 1px solid"));
        assert!(css(Underline).contains("border-bottom: 2px solid"));
        assert!(!css(Plain).contains("999px"));
        // Le bureau actif ne change que de couleur : la case garde sa taille.
        for w in [Plain, Pill, Outline, Underline] {
            let c = css(w);
            assert!(
                c.contains(".workspaces .item {") && c.contains("border: 2px solid transparent")
            );
            assert!(
                !c.contains(".workspaces .item.focused { border-bottom: 2px"),
                "{c}"
            );
        }
    }

    #[test]
    fn workspace_squares_survive_stale_theme_css() {
        // Ancienne copie du thème nothing (copiée une fois chez l'utilisateur) : ces règles
        // ôtaient le bord du bas du carreau actif. Le bloc final doit les annuler, dans tous les styles.
        for stale in [
            ".workspaces .item.focused { border-bottom: none; }",
            ".workspaces .item.focused { border-bottom-color: transparent; }",
        ] {
            for style in [
                WidgetStyle::Plain,
                WidgetStyle::Pill,
                WidgetStyle::Outline,
                WidgetStyle::Underline,
            ] {
                let t = ThemeCfg {
                    widget_style: style,
                    extra_css: stale.into(),
                    ..Default::default()
                };
                let c = css(&t, 36);
                let theme_rule = c.find(stale).expect("extra_css présent");
                let fix = c
                    .rfind("border-style: solid; border-width: 2px")
                    .expect("bloc final");
                assert!(
                    fix > theme_rule,
                    "{style:?}: le bloc doit venir après l'extra_css"
                );
                if style == WidgetStyle::Outline {
                    let last = c
                        .rfind(".workspaces .item.focused { border-color:")
                        .unwrap();
                    assert!(last > theme_rule, "contour fermé sur 4 côtés");
                }
            }
        }
    }

    #[test]
    fn fixed_workspaces_become_favorites() {
        let s = config(&BarCfg::default(), &ThemeCfg::default(), 3);
        assert!(
            s.contains("{ type = \"workspaces\", favorites = [\"1\", \"2\", \"3\"] }"),
            "{s}"
        );
        toml::from_str::<toml::Value>(&s).expect("TOML valide");
    }

    #[test]
    fn widget_colors_and_extra_css_come_last() {
        let mut t = ThemeCfg::default();
        t.widget_colors.insert("clock".into(), "#ff7a1a".into());
        t.extra_css = "#bar { letter-spacing: 1px; }".into();
        let s = css(&t, 32);
        let (a, b) = (
            s.find("#hs-clock { color: #ff7a1a; }"),
            s.find("#bar { letter-spacing: 1px; }"),
        );
        assert!(a.is_some() && b.is_some() && a < b);
        assert!(!css(&ThemeCfg::default(), 32).contains("extra_css"));
    }

    #[test]
    fn css_uses_theme() {
        let s = css(&ThemeCfg::default(), 32);
        assert!(s.contains("rgba(17, 17, 27, 0.95)"));
        assert!(s.contains("#89b4fa"));
        assert!(s.contains("border-radius: 10px"));
    }
}
