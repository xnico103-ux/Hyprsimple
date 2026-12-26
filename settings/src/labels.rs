//! Noms affichés dans les listes déroulantes. Les fichiers de configuration gardent les
//! identifiants ; la traduction se fait seulement à l'entrée et à la sortie de l'interface.

/// (identifiant, nom affiché). Un identifiant partagé par deux listes a le même nom dans les deux.
const NAMES: [(&str, &str); 45] = [
    ("auto", "Automatique"),
    ("image", "Image"),
    ("video", "Vidéo"),
    ("shader", "Shader"),
    ("fill", "Remplir"),
    ("contain", "Entière"),
    ("stretch", "Étirer"),
    ("top", "Haut"),
    ("bottom", "Bas"),
    ("center", "Centre"),
    ("left", "Gauche"),
    ("dwindle", "Spirale (dwindle)"),
    ("master", "Principale + pile (master)"),
    ("scrolling", "Défilement (scrolling)"),
    ("monocle", "Une à la fois (monocle)"),
    ("off", "Désactivé"),
    ("fullscreen", "Plein écran"),
    ("games", "Jeux et vidéos"),
    ("dark", "Sombre"),
    ("light", "Clair"),
    ("plain", "Simple"),
    ("pill", "Pastille"),
    ("outline", "Contour"),
    ("underline", "Souligné"),
    ("glyph", "Symbole"),
    ("tag", "Crochets"),
    ("gauge", "Jauges"),
    ("metro", "Métro"),
    ("keys", "Touches"),
    ("cassette", "Cassette"),
    ("glass", "Vitrail"),
    ("hud", "Cockpit"),
    ("holo", "Holographique"),
    ("suspend", "Mettre en veille"),
    ("screen-off", "Éteindre l'écran"),
    ("lock", "Verrouiller"),
    ("nothing", "Ne rien faire"),
    ("exec", "Lancer"),
    ("close", "Fermer"),
    ("float", "Flottante"),
    ("workspace", "Aller au bureau"),
    ("move_to_workspace", "Envoyer au bureau"),
    ("focus", "Changer de fenêtre"),
    ("move_window", "Déplacer"),
    ("scratchpad", "Tiroir"),
];
const EXIT: (&str, &str) = ("exit", "Quitter");

/// Champs du formulaire présentés par une liste déroulante.
pub const CHOICE_FIELDS: [&str; 11] = [
    "wallpaper.kind",
    "wallpaper.fit",
    "theme.widget_style",
    "theme.widget_labels",
    "theme.panel_style",
    "theme.lock_layout",
    "bar.position",
    "hyprland.layout",
    "hyprland.vrr",
    "hyprland.app_scheme",
    "core.lid_action",
];

fn all() -> impl Iterator<Item = &'static (&'static str, &'static str)> {
    NAMES.iter().chain(std::iter::once(&EXIT))
}

/// Nom affiché d'un identifiant (l'identifiant lui-même s'il n'a pas de nom).
pub fn label(id: &str) -> &str {
    all().find(|n| n.0 == id).map_or(id, |n| n.1)
}

/// Identifiant d'un nom affiché.
pub fn id(label: &str) -> &str {
    all().find(|n| n.1 == label).map_or(label, |n| n.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    #[test]
    fn every_choice_has_a_name_that_maps_back() {
        let lists: [&[&str]; 12] = [
            &KINDS,
            &FITS,
            &POSITIONS,
            &LAYOUTS,
            &LID_ACTIONS,
            &VRR_MODES,
            &ACTIONS,
            &WIDGET_STYLES,
            &WIDGET_LABELS,
            &PANEL_STYLES,
            &LOCK_LAYOUTS,
            &["auto", "dark", "light"],
        ];
        for v in lists.into_iter().flatten() {
            assert_ne!(label(v), *v, "« {v} » sans nom");
            assert_eq!(id(label(v)), *v);
        }
    }
}
