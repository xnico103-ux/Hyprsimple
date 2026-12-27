//! Du brouillon vers le formulaire : champs, listes déroulantes, habillage.

use super::*;

pub(super) fn ss(s: &str) -> SharedString {
    SharedString::from(s)
}

/// Modèle d'une liste déroulante, avec les noms affichés.
pub(super) fn strs(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter()
            .map(|s| SharedString::from(labels::label(s)))
            .collect::<Vec<_>>(),
    ))
}

pub(super) fn form_from(d: &Draft) -> Form {
    let g = |k: &str| SharedString::from(d.get(k));
    let b = |k: &str| d.get(k) == "true";
    // Listes déroulantes : le nom affiché, pas l'identifiant du fichier.
    let c = |k: &str| SharedString::from(labels::label(d.get(k)));
    Form {
        wp_path: g("wallpaper.path"),
        wp_kind: c("wallpaper.kind"),
        wp_fit: c("wallpaper.fit"),
        wp_fps: g("wallpaper.fps"),
        wp_pause_fs: b("wallpaper.pause_on_fullscreen"),
        wp_pause_off: b("wallpaper.pause_when_screen_off"),
        wp_hw: b("wallpaper.hw_decode"),
        wp_direct: b("wallpaper.direct_video"),
        th_name: g("theme.name"),
        th_bg: g("theme.background"),
        th_fg: g("theme.foreground"),
        th_accent: g("theme.accent"),
        th_accent2: g("theme.accent2"),
        th_glow: b("theme.glow"),
        th_border: g("theme.border_inactive"),
        th_opacity: d
            .get("theme.opacity")
            .replace(',', ".")
            .parse()
            .unwrap_or(1.0),
        th_rounding: g("theme.rounding"),
        th_border_size: g("theme.border_size"),
        th_gaps_in: g("theme.gaps_in"),
        th_gaps_out: g("theme.gaps_out"),
        th_blur: b("theme.blur"),
        th_font: g("theme.font"),
        th_description: g("theme.description"),
        th_surface: g("theme.surface"),
        th_muted: g("theme.muted"),
        th_warn: g("theme.warn"),
        th_danger: g("theme.danger"),
        th_font_mono: g("theme.font_mono"),
        th_widget_style: c("theme.widget_style"),
        th_widget_labels: c("theme.widget_labels"),
        th_panel_style: c("theme.panel_style"),
        th_bar_margin: g("theme.bar_margin"),
        th_lock_layout: c("theme.lock_layout"),
        th_lock_size: g("theme.lock_clock_size"),
        th_lock_date: b("theme.lock_show_date"),
        bar_enabled: b("bar.enabled"),
        bar_position: c("bar.position"),
        bar_height: g("bar.height"),
        bar_left: g("bar.left"),
        bar_center: g("bar.center"),
        bar_right: g("bar.right"),
        hy_anim: b("hyprland.animations_enabled"),
        hy_speed: g("hyprland.animations_speed"),
        hy_layout: c("hyprland.layout"),
        hy_titlebars: b("hyprland.titlebars"),
        hy_floating: d.get("hyprland.window_mode") == "floating",
        hy_terminal: g("hyprland.terminal"),
        hy_launcher: g("hyprland.launcher"),
        hy_launcher_icons: b("hyprland.launcher_icons"),
        hy_launcher_desc: b("hyprland.launcher_descriptions"),
        hy_vrr: c("hyprland.vrr"),
        hy_scanout: b("hyprland.direct_scanout"),
        hy_keyboard: g("hyprland.keyboard_layout"),
        hy_shortcuts: window_shortcuts(d).into(),
        hy_cursor_size: g("hyprland.cursor_size"),
        hy_scheme: c("hyprland.app_scheme"),
        hy_ws_count: g("hyprland.workspace_count"),
        hy_ws_names: g("hyprland.workspace_names"),
        co_backups: g("core.backups_kept"),
        co_widgets: g("core.widgets"),
        co_lock: g("core.lock_after"),
        co_screen_off: g("core.screen_off_after"),
        co_suspend: g("core.suspend_after"),
        co_lid: c("core.lid_action"),
        co_lid_external: b("core.lid_keep_awake_external"),
    }
}

/// Les raccourcis qui pilotent mosaïque / flottant, lus dans la liste réelle (page Raccourcis).
pub(super) fn window_shortcuts(d: &Draft) -> String {
    let keys = |r: &[String; 4]| {
        let mods: Vec<String> = r[0]
            .split_whitespace()
            .map(|m| {
                let mut c = m.chars();
                c.next().map_or(String::new(), |f| {
                    f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()
                })
            })
            .collect();
        let mut v = mods;
        v.push(r[1].clone());
        v.join(" + ")
    };
    let one = d.binds.iter().find(|r| r[2] == "float").map(keys);
    let all = d
        .binds
        .iter()
        .find(|r| r[2] == "exec" && r[3].contains("windows toggle"))
        .map(keys);
    let part = |k: Option<String>, what: &str| match k {
        Some(k) => format!("{k} : {what}"),
        None => format!("aucun raccourci pour {what} (à ajouter dans Raccourcis)"),
    };
    format!(
        "{}  ·  {}",
        part(one, "flottant/mosaïque pour la fenêtre active"),
        part(all, "bascule pour toutes les fenêtres")
    )
}

/// Habille la fenêtre avec le thème (et choisit le mode clair/sombre des composants standard).
pub(super) fn apply_skin(ui: &App, t: &protocols::config::ThemeCfg) {
    use protocols::palette::contrast;
    let dark = contrast(&t.background[..7], "#ffffff") > contrast(&t.background[..7], "#000000");
    ui.global::<Palette>().set_color_scheme(if dark {
        slint::language::ColorScheme::Dark
    } else {
        slint::language::ColorScheme::Light
    });
    ui.global::<Backend>().set_skin(skin_from(t));
}
