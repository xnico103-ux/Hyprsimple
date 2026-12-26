//! `theme.toml` : l'identité visuelle complète et sa validation. Réexporté par [`crate::config`].
use crate::config::{is_hex_color, is_name, Component};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Forme des widgets de la barre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetStyle {
    /// Texte seul.
    #[default]
    Plain,
    /// Pastille pleine (surface arrondie).
    Pill,
    /// Simple contour.
    Outline,
    /// Soulignement fin d'accent.
    Underline,
}

/// Habillage du texte des widgets (glyphe ou étiquette autour de la valeur).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetLabels {
    /// Texte seul : `12:34`.
    #[default]
    Plain,
    /// Petit symbole devant : `● 12:34`.
    Glyph,
    /// Entre crochets : `[12:34]`.
    Tag,
    /// Jauge devant chaque pourcentage : `CPU ▮▮▯▯▯ 41%`.
    Gauge,
}

/// Forme du panneau rapide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PanelStyle {
    /// Celle qui va avec la forme des widgets (ou avec le thème fourni qui a la sienne).
    #[default]
    Auto,
    /// Tuiles pleines et arrondies.
    Pill,
    /// Contours fins et chasse fixe.
    Outline,
    /// Sobre.
    Plain,
    /// Stations d'un plan de métro.
    Metro,
    /// Touches de clavier.
    Keys,
    /// Étiquette de cassette.
    Cassette,
    /// Verres de vitrail.
    Glass,
    /// Instruments de cockpit.
    Hud,
    /// Plaques biseautées et jauges holographiques.
    Holo,
}

/// Disposition de l'écran de verrouillage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum LockLayout {
    /// Horloge et champ de mot de passe centrés.
    #[default]
    Center,
    /// Horloge en grand en haut à gauche, champ en bas à gauche.
    Left,
    /// Horloge en bas, champ au centre.
    Bottom,
}

/// Un thème = l'identité visuelle complète : Hyprland, barre, widgets, verrouillage, interface.
/// Tous les champs après `font` sont facultatifs : un ancien `theme.toml` reste valide.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThemeCfg {
    pub name: String,
    pub background: String,
    pub foreground: String,
    pub accent: String,
    /// Seconde couleur d'accent (bordures en dégradé, panneau « holo ») ; vide = aucune.
    pub accent2: String,
    /// Halo lumineux autour de la fenêtre active et de l'horloge de verrouillage.
    pub glow: bool,
    pub border_inactive: String,
    /// Opacité des fenêtres inactives et de la barre, 0.0..=1.0.
    pub opacity: f32,
    /// Rayon des coins en pixels.
    pub rounding: u32,
    pub border_size: u32,
    pub gaps_in: u32,
    pub gaps_out: u32,
    pub blur: bool,
    pub font: String,
    /// Phrase courte affichée dans la galerie de thèmes.
    pub description: String,
    /// Fond des pastilles, widgets et champs.
    pub surface: String,
    /// Texte secondaire.
    pub muted: String,
    /// Alerte modérée (batterie faible…).
    pub warn: String,
    /// Alerte forte (mot de passe faux, widget urgent…).
    pub danger: String,
    /// Police à chasse fixe des widgets (heure, mesures) et de l'horloge de verrouillage.
    pub font_mono: String,
    pub widget_style: WidgetStyle,
    /// Marge autour de la barre (0 = collée au bord, >0 = flottante).
    pub bar_margin: u32,
    pub lock_layout: LockLayout,
    pub lock_clock_size: u32,
    pub lock_show_date: bool,
    /// Habillage du texte des widgets.
    pub widget_labels: WidgetLabels,
    pub panel_style: PanelStyle,
    /// Couleur propre à un widget (`clock = "#ff7a1a"`), sinon la couleur du texte.
    pub widget_colors: BTreeMap<String, String>,
    /// CSS Ironbar supplémentaire de la direction artistique (ajouté après le CSS généré).
    pub extra_css: String,
}
/// Taille maximale du CSS supplémentaire d'un thème.
pub const EXTRA_CSS_MAX: usize = 16 * 1024;

/// Vérifie un CSS fourni par un thème : pas d'import ni d'URL (rien ne doit charger autre chose
/// que ce qui est dans le thème), accolades équilibrées.
pub fn check_extra_css(css: &str) -> Result<(), String> {
    if css.len() > EXTRA_CSS_MAX {
        return Err(format!("extra_css : {} Ko au plus", EXTRA_CSS_MAX / 1024));
    }
    let low = css.to_ascii_lowercase();
    if low.contains("@import") || low.contains("url(") || low.contains("</") {
        return Err("extra_css : @import et url() sont interdits".into());
    }
    if css.contains('\0') {
        return Err("extra_css : caractère nul".into());
    }
    let mut depth = 0i32;
    for c in css.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            break;
        }
    }
    if depth != 0 {
        return Err("extra_css : accolades non équilibrées".into());
    }
    Ok(())
}
impl Default for ThemeCfg {
    fn default() -> Self {
        Self {
            name: "nuit".into(),
            background: "#11111b".into(),
            foreground: "#cdd6f4".into(),
            accent: "#89b4fa".into(),
            accent2: String::new(),
            glow: false,
            border_inactive: "#45475a".into(),
            opacity: 0.95,
            rounding: 10,
            border_size: 2,
            gaps_in: 4,
            gaps_out: 8,
            blur: false,
            font: "Sans".into(),
            description: String::new(),
            surface: "#1e1e2e".into(),
            muted: "#7f849c".into(),
            warn: "#f9e2af".into(),
            danger: "#f38ba8".into(),
            font_mono: "Monospace".into(),
            widget_style: WidgetStyle::Plain,
            bar_margin: 0,
            lock_layout: LockLayout::Center,
            lock_clock_size: 72,
            lock_show_date: false,
            widget_labels: WidgetLabels::Plain,
            panel_style: PanelStyle::Auto,
            widget_colors: BTreeMap::new(),
            extra_css: String::new(),
        }
    }
}
impl ThemeCfg {
    /// Forme effective du panneau (jamais `Auto`). Le nom sert de repli pour les thèmes fournis
    /// copiés chez l'utilisateur avant l'existence de `panel_style` (ils ne sont copiés qu'une fois).
    pub fn panel_look(&self) -> PanelStyle {
        match (self.panel_style, self.name.as_str()) {
            (PanelStyle::Auto, "metro") => PanelStyle::Metro,
            (PanelStyle::Auto, "clavier") => PanelStyle::Keys,
            (PanelStyle::Auto, "cassette") => PanelStyle::Cassette,
            (PanelStyle::Auto, "vitrail") => PanelStyle::Glass,
            (PanelStyle::Auto, "cockpit") => PanelStyle::Hud,
            (PanelStyle::Auto, _) => match self.widget_style {
                WidgetStyle::Pill => PanelStyle::Pill,
                WidgetStyle::Outline => PanelStyle::Outline,
                _ => PanelStyle::Plain,
            },
            (style, _) => style,
        }
    }
}
impl ThemeCfg {
    /// Seconde couleur, ou l'accent quand le thème n'en a pas.
    pub fn accent2_or_accent(&self) -> &str {
        if self.accent2.is_empty() {
            &self.accent
        } else {
            &self.accent2
        }
    }
}
impl Component for ThemeCfg {
    const FILE: &'static str = "theme";
    fn validate(&self) -> Result<(), String> {
        for (n, c) in [
            ("background", &self.background),
            ("foreground", &self.foreground),
            ("accent", &self.accent),
            ("border_inactive", &self.border_inactive),
            ("surface", &self.surface),
            ("muted", &self.muted),
            ("warn", &self.warn),
            ("danger", &self.danger),
        ] {
            if !is_hex_color(c) {
                return Err(format!("{n}: couleur #RRGGBB ou #RRGGBBAA attendue"));
            }
        }
        if !self.accent2.is_empty() && !is_hex_color(&self.accent2) {
            return Err("accent2 : vide ou couleur #RRGGBB".into());
        }
        if !(0.0..=1.0).contains(&self.opacity) {
            return Err("opacity doit être entre 0 et 1".into());
        }
        if self.rounding > 64 || self.border_size > 16 || self.gaps_in > 64 || self.gaps_out > 128 {
            return Err("rounding ≤ 64, border_size ≤ 16, gaps_in ≤ 64, gaps_out ≤ 128".into());
        }
        for (n, f) in [("font", &self.font), ("font_mono", &self.font_mono)] {
            if f.is_empty() || f.contains(['"', '\\', '\n', ',']) {
                return Err(format!("{n} invalide"));
            }
        }
        if self.bar_margin > 64 {
            return Err("bar_margin ≤ 64".into());
        }
        if !(24..=240).contains(&self.lock_clock_size) {
            return Err("lock_clock_size entre 24 et 240".into());
        }
        if self.description.contains('\n') || self.description.len() > 120 {
            return Err("description : une ligne, 120 caractères au plus".into());
        }
        if self.widget_colors.len() > 64 {
            return Err("widget_colors : 64 widgets au plus".into());
        }
        for (w, c) in &self.widget_colors {
            if !is_name(w) || !is_hex_color(c) {
                return Err(format!(
                    "widget_colors.{w} : nom de widget et couleur #RRGGBB attendus"
                ));
            }
        }
        check_extra_css(&self.extra_css)?;
        Ok(())
    }
}
