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

/// Hauteur de ligne (px) imposée avec une bordure de 1 px : voir `config`.
const THIN_BORDER_LINE_HEIGHT: u32 = 25;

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
    // Bordure de 1 px : fuzzel 1.15 perdait la bordure du bas après quelques secondes (thème
    // nothing, Space Grotesk 13). Mesuré sur une machine : une hauteur de ligne fixe de 25 px la
    // garde (24 non ; 28 et 32 aussi, mais la fenêtre grandit). Cause exacte non identifiée dans fuzzel.
    // Les bordures plus épaisses n'ont pas ce défaut : hauteur naturelle de la police.
    if t.border_size <= 1 {
        let _ = writeln!(o, "line-height={THIN_BORDER_LINE_HEIGHT}");
    }
    let _ = writeln!(o, "\n[colors]");
    let _ = writeln!(o, "background={}", rgba(&t.background, t.opacity.max(0.9)));
    let _ = writeln!(o, "text={}", rgba(&t.foreground, 1.0));
    // Le texte saisi, l'invite, le texte d'aide et le compteur ont chacun leur couleur dans fuzzel
    // (man fuzzel.ini, [colors]) et, laissés à zéro, prennent les gris de Solarized clair : illisibles
    // sur un fond sombre. Ils suivent donc le thème, comme le reste.
    let _ = writeln!(o, "input={}", rgba(&t.foreground, 1.0));
    let _ = writeln!(o, "prompt={}", rgba(t.accent2_or_accent(), 1.0));
    let _ = writeln!(o, "placeholder={}", rgba(&t.muted, 1.0));
    let _ = writeln!(o, "counter={}", rgba(&t.muted, 1.0));
    let _ = writeln!(o, "match={}", rgba(t.accent2_or_accent(), 1.0));
    // Ligne sélectionnée bien visible : aplat de la couleur d'accent, texte dans la couleur de fond
    // (contraste maximal dans les thèmes sombres comme clairs). La lettre trouvée reste lisible :
    // même couleur que le texte, sur l'aplat.
    let _ = writeln!(o, "selection={}", rgba(&t.accent, 1.0));
    let _ = writeln!(o, "selection-text={}", rgba(&t.background, 1.0));
    let _ = writeln!(o, "selection-match={}", rgba(&t.background, 1.0));
    let _ = writeln!(o, "border={}", rgba(&t.accent, 1.0));
    let _ = writeln!(o, "\n[border]");
    let _ = writeln!(o, "width={}", t.border_size.clamp(1, 4));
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
    fn typed_text_prompt_and_hints_follow_the_theme() {
        // Sans ces clés fuzzel garde les gris de Solarized clair (illisibles sur fond sombre).
        let s = config(&ThemeCfg::default());
        for (key, want) in [
            ("input", "cdd6f4ff"),
            ("prompt", "89b4faff"),
            ("placeholder", "7f849cff"),
            ("counter", "7f849cff"),
        ] {
            let line = format!("\n{key}={want}\n");
            assert!(s.contains(&line), "{key}: {s}");
        }
        // Toutes ces clés sont dans [colors].
        assert!(s.find("input=") > s.find("[colors]"));
    }

    #[test]
    fn thin_border_gets_a_fixed_line_height_and_thick_ones_do_not() {
        let cfg = |size| {
            config(&ThemeCfg {
                border_size: size,
                ..Default::default()
            })
        };
        assert!(cfg(1).contains("line-height=25\n") && cfg(1).contains("[border]\nwidth=1\n"));
        for size in [2, 3, 4] {
            assert!(!cfg(size).contains("line-height"), "{size}");
        }
        // line-height reste dans [main], avant [colors].
        let s = cfg(1);
        assert!(s.find("line-height") < s.find("[colors]"));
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
