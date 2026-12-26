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

/// Fond d'écran du thème utilisable derrière le verrou (image seulement).
pub fn backdrop(t: &ThemeCfg) -> Option<std::path::PathBuf> {
    if !t.glow {
        return None;
    }
    protocols::themes::pack_wallpaper(&t.name).filter(|p| {
        matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("png" | "jpg" | "jpeg" | "webp")
        )
    })
}

pub fn config(t: &ThemeCfg, backdrop: Option<&std::path::Path>) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(o, "general {{\n    hide_cursor = true\n}}\n");
    // Un « # » ou un saut de ligne dans le chemin casserait le fichier : on s'en passe alors.
    let picture = backdrop
        .and_then(|p| p.to_str())
        .filter(|p| !p.contains(['#', '\n', '$', '{', '}']))
        .map(|p| format!("    path = {p}\n    brightness = 0.55\n"))
        .unwrap_or_default();
    let _ = writeln!(
        o,
        "background {{\n    monitor =\n{picture}    color = {}\n}}\n",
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
    // Heure seule : le `$TIME` de Hyprlock. Avec la date : UN seul label sur deux lignes (heure en
    // grand, date en petit via le balisage pango), aligné par `text_align`. Deux labels séparés
    // ne s'alignaient jamais bien : Hyprlock ancre chaque boîte de texte par son bord, et la
    // marge interne d'une police de 120 px n'est pas celle d'une police de 16 px.
    let text_align = match clock.0 {
        "left" => "left",
        _ => "center",
    };
    let text = if t.lock_show_date {
        // Taille en 1024e de point, comme celle de la police du label (même unité).
        let small = 16 * 1024;
        format!(
            "cmd[update:1000] printf '%s\\n<span size=\"{small}\" foreground=\"{}\">%s</span>' \"$(date +%H:%M)\" \"$(date +'%A %-d %B')\"",
            pango(&t.muted)
        )
    } else {
        "$TIME".to_string()
    };
    // Aberration chromatique : deux fantômes décalés de l'heure, dessinés sous l'horloge.
    if t.glow && !t.accent2.is_empty() {
        for (tint, dx) in [(&t.accent2, -5), (&t.accent, 5)] {
            let ghost = if t.lock_show_date {
                "cmd[update:1000] printf '%s\\n<span size=\"16384\" alpha=\"1\">%s</span>' \"$(date +%H:%M)\" \"$(date +'%A %-d %B')\""
            } else {
                "$TIME"
            };
            let _ = writeln!(
                o,
                "label {{\n    monitor =\n    text = {ghost}\n    text_align = {text_align}\n    color = {}\n    font_size = {size}\n    font_family = {}\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}\n",
                color(&format!("{}b0", &tint[..7])),
                t.font_mono,
                clock.2 + dx,
                clock.3,
                clock.0,
                clock.1
            );
        }
    }
    let _ = writeln!(
        o,
        "label {{\n    monitor =\n    text = {text}\n    text_align = {text_align}\n    color = {}\n    font_size = {size}\n    font_family = {}\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}\n",
        color(&t.foreground),
        t.font_mono,
        clock.2,
        clock.3,
        clock.0,
        clock.1
    );
    let _ = writeln!(
        o,
        "input-field {{\n    monitor =\n    size = 280, 52\n    outline_thickness = {}\n    rounding = {}\n    inner_color = {}\n    outer_color = {}\n    check_color = {}\n    fail_color = {}\n    capslock_color = {}\n    font_color = {}\n    font_family = {}\n    dots_spacing = 0.3\n    fade_on_empty = false\n    placeholder_text = <span foreground=\"{}\">Mot de passe</span>\n    fail_text = $FAIL\n    position = {}, {}\n    halign = {}\n    valign = {}\n}}",
        t.border_size.max(1),
        t.rounding,
        color(&t.surface),
        if t.accent2.is_empty() {
            color(&t.accent)
        } else {
            format!("{} {} 45deg", color(&t.accent), color(&t.accent2))
        },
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
        let s = config(&ThemeCfg::default(), None);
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
        let s = config(&t, None);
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
            config(&t, None).contains(key)
        };
        assert!(at(LockLayout::Center, "position = 0, 160"));
        assert!(at(LockLayout::Left, "halign = left"));
        assert!(at(LockLayout::Bottom, "valign = bottom"));
    }

    #[test]
    fn date_shares_the_clock_label_so_edges_always_align() {
        let t = ThemeCfg {
            lock_layout: LockLayout::Left,
            lock_show_date: true,
            ..Default::default()
        };
        let s = config(&t, None);
        // Un seul label, aligné à gauche en mode Left ; plus de label séparé pour la date.
        assert_eq!(s.matches("label {").count(), 1, "{s}");
        assert!(s.contains("text_align = left"));
        assert!(s.contains("date +%H:%M") && s.contains("<span size=\"16384\""));
        assert!(!s.contains("font_size = 16\n"));
        let c = ThemeCfg {
            lock_show_date: true,
            ..Default::default()
        };
        assert!(config(&c, None).contains("text_align = center"));
        // Sans date : l'horloge native de Hyprlock, inchangée.
        assert!(config(&ThemeCfg::default(), None).contains("text = $TIME"));
    }

    #[test]
    fn date_only_when_asked_and_alerts_use_theme_colors() {
        let t = ThemeCfg {
            lock_show_date: true,
            danger: "#d71921".into(),
            ..Default::default()
        };
        let s = config(&t, None);
        assert!(s.contains("date +'%A %-d %B'"));
        assert!(s.contains("fail_color = rgba(d71921ff)"));
        assert!(!config(&ThemeCfg::default(), None).contains("date +"));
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
            "text_align",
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
            if e.path().extension().is_none_or(|x| x != "toml") {
                continue;
            }
            let text = std::fs::read_to_string(e.path()).unwrap();
            let t = ThemeCfg::parse(&text).unwrap();
            let s = config(&t, None);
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
        assert!(n >= 24);
    }
}
