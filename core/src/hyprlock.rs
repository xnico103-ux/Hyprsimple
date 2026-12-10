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
        // Toujours opaque : un fond translucide laisserait voir ce qui est derrière l'écran verrouillé.
        color(&t.background[..7])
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
        // Juste sous l'horloge (y positif = vers le haut dans Hyprlock). Hyprlock ancre la boîte du
        // texte par son bord : centré → on décale du centre ; en haut → la date démarre sous toute
        // la hauteur de la boîte de l'horloge (~1,15 × la taille) ; en bas → sa boîte (~24 px) se
        // termine sur le bord bas de celle de l'horloge. Le x est décalé de la marge interne de la
        // grosse police (le chiffre le plus à gauche ne touche pas le bord de sa boîte).
        let s = i32::try_from(size).unwrap_or(72);
        let (dx, y) = match clock.1 {
            "top" => (s / 20, clock.3 - s * 115 / 100),
            "bottom" => (0, clock.3 - 24),
            _ => (0, clock.3 - s * 7 / 10),
        };
        let x = clock.2 + if clock.0 == "left" { dx } else { 0 };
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
        "input-field {{\n    monitor =\n    size = 280, 52\n    outline_thickness = {}\n    rounding = {}\n    inner_color = {}\n    outer_color = {}\n    check_color = {}\n    fail_color = {}\n    capslock_color = {}\n    font_color = {}\n    font_family = {}\n    dots_spacing = 0.3\n    fade_on_empty = false\n    placeholder_text = <span foreground=\"{}\">Mot de passe</span>\n    fail_text = $FAIL\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}",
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
    fn hash_signs_in_values_are_escaped() {
        // Dans un fichier Hyprlang, un « # » seul commence un commentaire : la valeur serait
        // tronquée (balise pango non fermée → champ de mot de passe cassé).
        let s = config(&ThemeCfg::default());
        let l = s.lines().find(|l| l.contains("placeholder_text")).unwrap();
        assert!(l.contains("foreground=\"##") && !l.contains("###"), "{l}");
        for l in s.lines().filter(|l| l.contains('#') && !l.starts_with('#')) {
            assert!(!l.replace("##", "").contains('#'), "# non échappé : {l}");
        }
    }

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
        assert!(
            s.contains("color = rgba(001122ff)"),
            "fond de verrouillage opaque"
        );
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
    fn date_sits_below_the_clock_box_in_every_layout() {
        // Position (y) de la date, lue dans la config générée : toujours plus bas que l'horloge, et
        // en haut de l'écran (Left) elle ne doit plus chevaucher la boîte de l'horloge.
        let ys = |l| {
            let t = ThemeCfg {
                lock_layout: l,
                lock_show_date: true,
                lock_clock_size: 120,
                ..Default::default()
            };
            let s = config(&t);
            let v: Vec<i32> = s
                .lines()
                .filter(|l| l.trim().starts_with("position = "))
                .filter_map(|l| l.trim()[11..].split(',').nth(1)?.trim().parse().ok())
                .collect();
            (v[0], v[1])
        };
        for l in [LockLayout::Center, LockLayout::Left, LockLayout::Bottom] {
            let (clock, date) = ys(l);
            assert!(date < clock, "date sous l'horloge");
        }
        let (c, d) = ys(LockLayout::Left);
        assert!(c - d >= 120, "pas de chevauchement : {c} → {d}");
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

    #[test]
    fn every_bundled_theme_gives_a_sound_lock_screen() {
        use protocols::config::Component;
        use protocols::palette::contrast;
        const KEYS: &[&str] = &[
            "hide_cursor",
            "monitor",
            "color",
            "text",
            "font_size",
            "font_family",
            "position",
            "halign",
            "valign",
            "size",
            "outline_thickness",
            "rounding",
            "inner_color",
            "outer_color",
            "check_color",
            "fail_color",
            "capslock_color",
            "font_color",
            "dots_spacing",
            "fade_on_empty",
            "placeholder_text",
            "fail_text",
        ];
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let text = std::fs::read_to_string(e.path()).unwrap();
            let t = ThemeCfg::parse(&text).unwrap();
            let s = config(&t);
            let who = &t.name;
            assert_eq!(
                s.matches('{').count(),
                s.matches('}').count(),
                "{who}: accolades"
            );
            assert_eq!(s.matches("background {").count(), 1, "{who}");
            assert_eq!(s.matches("input-field {").count(), 1, "{who}");
            assert!(
                s.contains("background {\n    monitor =\n    color = rgba(")
                    && !s.contains("rgba(00000000)")
            );
            for l in s.lines().filter(|l| l.starts_with("    ")) {
                let k = l.trim().split('=').next().unwrap().trim();
                assert!(KEYS.contains(&k), "{who}: clé inconnue « {k} »");
            }
            // Lisibilité : horloge sur le fond, contour du champ et alertes sur le fond.
            assert!(
                contrast(&t.foreground, &t.background) >= 4.5,
                "{who}: horloge"
            );
            assert!(contrast(&t.muted, &t.background) >= 3.0, "{who}: date");
            for (c, what) in [
                (&t.accent, "contour"),
                (&t.danger, "échec"),
                (&t.warn, "majuscules"),
            ] {
                assert!(
                    contrast(c, &t.background) >= 2.0,
                    "{who}: {what} peu visible"
                );
            }
            n += 1;
        }
        assert!(n >= 14);
    }
}
