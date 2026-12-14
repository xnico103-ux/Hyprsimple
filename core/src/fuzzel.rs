//! Génère `generated/fuzzel.ini` depuis `theme.toml` : le lanceur d'applications suit le thème
//! (couleurs, police, arrondi, bordure). Seules des clés présentes dans toutes les versions récentes
//! de fuzzel sont écrites, pour qu'une version plus ancienne n'échoue pas sur une clé inconnue.
use protocols::config::ThemeCfg;
use std::fmt::Write;

/// `#rrggbb[aa]` → `rrggbbaa` (format de fuzzel), avec l'opacité `alpha` (0.0 – 1.0).
fn rgba(c: &str, alpha: f32) -> String {
    format!(
        "{}{:02x}",
        &c.trim_start_matches('#')[..6],
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
    )
}

pub fn config(t: &ThemeCfg) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Généré par Hyprsimple : ne pas modifier.");
    let _ = writeln!(o, "[main]");
    // Les noms de police ne contiennent ni « : » ni saut de ligne (validé en amont) ; on retire
    // malgré tout ce qui casserait la ligne.
    let font: String = t
        .font
        .chars()
        .filter(|c| !matches!(c, ':' | '\n' | '\r'))
        .collect();
    let _ = writeln!(o, "font={font}:size=13");
    let _ = writeln!(
        o,
        "prompt=\"› \"\nlines=10\nwidth=36\nhorizontal-pad=18\nvertical-pad=14\ninner-pad=8"
    );
    let _ = writeln!(o, "\n[colors]");
    let _ = writeln!(o, "background={}", rgba(&t.background, t.opacity.max(0.9)));
    let _ = writeln!(o, "text={}", rgba(&t.foreground, 1.0));
    let _ = writeln!(o, "match={}", rgba(&t.accent, 1.0));
    // Ligne sélectionnée bien visible : aplat de la couleur d'accent, texte dans la couleur de fond
    // (contraste maximal dans les thèmes sombres comme clairs). La lettre trouvée reste lisible :
    // même couleur que le texte, sur l'aplat.
    let _ = writeln!(o, "selection={}", rgba(&t.accent, 1.0));
    let _ = writeln!(o, "selection-text={}", rgba(&t.background, 1.0));
    let _ = writeln!(o, "selection-match={}", rgba(&t.background, 1.0));
    let _ = writeln!(o, "border={}", rgba(&t.accent, 1.0));
    let _ = writeln!(o, "\n[border]");
    // 2 px au minimum : avec 1 px (thème nothing, police Space Grotesk), fuzzel 1.15 perdait la
    // bordure du bas après quelques secondes. Constaté sur une machine : 2 px ou la police par
    // défaut de fuzzel la gardent ; la cause exacte dans fuzzel n'est pas identifiée.
    let _ = writeln!(o, "width={}", t.border_size.clamp(2, 4));
    let _ = writeln!(o, "radius={}", t.rounding.min(24));
    // Sélection arrondie comme le reste du thème (clé `selection-radius` de la section [border]).
    let _ = writeln!(o, "selection-radius={}", t.rounding.min(12));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_follows_the_theme() {
        let s = config(&ThemeCfg::default());
        assert!(s.contains("background=11111bf2"), "{s}");
        assert!(s.contains("match=89b4faff"), "{s}");
        assert!(s.contains("radius=10"));
        // La ligne sélectionnée est un aplat d'accent avec le texte en couleur de fond.
        assert!(s.contains("selection=89b4faff"), "{s}");
        assert!(s.contains("selection-text=11111bff"), "{s}");
        assert!(s.contains("selection-radius=10"), "{s}");
        assert!(s.starts_with("# Généré"));
    }

    #[test]
    fn border_is_never_thinner_than_two_pixels() {
        for (size, want) in [(0, 2), (1, 2), (3, 3), (9, 4)] {
            let t = ThemeCfg {
                border_size: size,
                ..Default::default()
            };
            assert!(
                config(&t).contains(&format!("[border]\nwidth={want}\n")),
                "{size}"
            );
        }
    }

    #[test]
    fn font_cannot_break_the_ini() {
        let t = ThemeCfg {
            font: "A:size=1\nfoo=bar".into(),
            ..Default::default()
        };
        let s = config(&t);
        assert!(!s.contains("\nfoo=bar"), "{s}");
    }
}
