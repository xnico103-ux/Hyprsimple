//! Aperçu et habillage : conversion des champs du formulaire (texte) en valeurs que l'interface
//! sait afficher (couleurs, longueurs, `Preview`, `Skin`). Aucune logique métier.
use super::{ss, BarItem, Preview, Skin};
use crate::model::Draft;
use slint::{Color, ModelRc, VecModel};

fn color(s: &str) -> Color {
    let s = s.trim();
    let hex = s.strip_prefix('#').unwrap_or("");
    let ok = matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok {
        return Color::from_rgb_u8(128, 128, 128);
    }
    let b = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
    let a = if hex.len() == 8 { b(6) } else { 255 };
    Color::from_argb_u8(a, b(0), b(2), b(4))
}

fn px(d: &Draft, key: &str, max: f32) -> f32 {
    d.get(key)
        .trim()
        .parse::<f32>()
        .unwrap_or(0.0)
        .clamp(0.0, max)
}

pub(super) fn preview_from(d: &Draft) -> Preview {
    Preview {
        bg: color(d.get("theme.background")),
        fg: color(d.get("theme.foreground")),
        accent: color(d.get("theme.accent")),
        accent2: color(d.get("theme.accent2")),
        border: color(d.get("theme.border_inactive")),
        opacity: d
            .get("theme.opacity")
            .replace(',', ".")
            .parse::<f32>()
            .unwrap_or(1.0)
            .clamp(0.0, 1.0),
        rounding: px(d, "theme.rounding", 64.0),
        border_size: px(d, "theme.border_size", 16.0),
        gap_in: px(d, "theme.gaps_in", 24.0),
        gap_out: px(d, "theme.gaps_out", 40.0),
        surface: color(d.get("theme.surface")),
        muted: color(d.get("theme.muted")),
        warn: color(d.get("theme.warn")),
        danger: color(d.get("theme.danger")),
        font: ss(d.get("theme.font")),
        font_mono: ss(d.get("theme.font_mono")),
        widget_style: ss(d.get("theme.widget_style")),
        bar_left: bar_zone(d, "bar.left"),
        bar_center: bar_zone(d, "bar.center"),
        bar_right: bar_zone(d, "bar.right"),
        bar_height: px(d, "bar.height", 96.0).max(16.0),
        bar_margin: px(d, "theme.bar_margin", 64.0),
        lock_layout: ss(d.get("theme.lock_layout")),
        lock_size: px(d, "theme.lock_clock_size", 240.0),
        lock_date: d.get("theme.lock_show_date") == "true",
        ws_font: ss(
            &css_decl(d.get("theme.extra_css"), ".workspaces .item", "font-family")
                .unwrap_or_else(|| d.get("theme.font").to_string()),
        ),
        ws_spacing: spacing_px(d.get("theme.extra_css"), ".workspaces .item"),
        label_spacing: spacing_px(d.get("theme.extra_css"), "#bar .label"),
    }
}

/// Valeur de `prop` dans la première règle `selecteur { … }` du CSS du thème (sans guillemets) :
/// l'aperçu reprend ainsi la police et l'espacement que le thème impose à la barre.
fn css_decl(css: &str, selector: &str, prop: &str) -> Option<String> {
    let mut rest = css;
    while let Some(i) = rest.find(selector) {
        let after = &rest[i + selector.len()..];
        let before_ok = rest[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric() && c != '-');
        let tail = after.trim_start();
        if before_ok && tail.starts_with('{') {
            let body = &tail[1..tail.find('}')?];
            return body.split(';').find_map(|d| {
                let (k, v) = d.split_once(':')?;
                (k.trim() == prop).then(|| v.trim().trim_matches(['"', '\'']).to_string())
            });
        }
        rest = after;
    }
    None
}

fn spacing_px(css: &str, selector: &str) -> f32 {
    css_decl(css, selector, "letter-spacing")
        .and_then(|v| v.trim_end_matches("px").trim().parse::<f32>().ok())
        .unwrap_or(0.0)
}

/// Une zone de la barre (`bar.left`, `bar.center` ou `bar.right`) telle que Ironbar l'affichera :
/// carreaux de bureau, horloge native, widgets Hyprsimple habillés par le thème, bouton du panneau.
/// Le `tray` (icônes des logiciels en arrière-plan) est figuré par trois pastilles ; les modules natifs
/// sans rendu simple dans l'aperçu sont omis.
fn bar_zone(d: &Draft, key: &str) -> ModelRc<BarItem> {
    let labels = match d.get("theme.widget_labels") {
        "glyph" => protocols::config::WidgetLabels::Glyph,
        "tag" => protocols::config::WidgetLabels::Tag,
        "gauge" => protocols::config::WidgetLabels::Gauge,
        _ => protocols::config::WidgetLabels::Plain,
    };
    let colors: std::collections::BTreeMap<&str, &str> = d
        .get("theme.widget_colors")
        .split(',')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let fg = color(d.get("theme.foreground"));
    let item = |kind: &str, text: &str, color: Color, active: bool| BarItem {
        kind: ss(kind),
        text: ss(text),
        color,
        active,
    };
    let mut rows = Vec::new();
    for m in d.get(key).split(',').map(str::trim) {
        match m {
            // Fixes : « 1 2 3 » (le premier est actif) ; l'aperçu n'a pas de vraie session.
            "workspaces" => rows.extend(
                ["1", "2", "3"]
                    .iter()
                    .enumerate()
                    .map(|(i, n)| item("ws", n, fg, i == 0)),
            ),
            // Module natif, sans habillage de widget. Heure seule : le format par défaut d'Ironbar est
            // plus long, mais l'aperçu est étroit.
            "clock" => rows.push(item("chip", "12:34", fg, false)),
            "panel" => rows.push(item("panel", "≡", fg, false)),
            // Les vraies icônes dépendent des applications ouvertes : trois pastilles les figurent.
            "tray" => rows.push(item("tray", "", color(d.get("theme.muted")), false)),
            w if w.starts_with("widget:") => {
                let name = &w["widget:".len()..];
                let sample = match name {
                    "clock" => "12:34",
                    "sysinfo" => "CPU 23%",
                    "battery" => "87%",
                    "volume" => "70%",
                    other => other,
                };
                let c = color(
                    colors
                        .get(name)
                        .copied()
                        .unwrap_or(d.get("theme.foreground")),
                );
                rows.push(item(
                    "chip",
                    &protocols::themes::decorate(labels, name, sample, false),
                    c,
                    false,
                ));
            }
            _ => {}
        }
    }
    ModelRc::new(VecModel::from(rows))
}

/// Même teinte, sans transparence (les surfaces de la fenêtre doivent rester opaques).
pub(super) fn opaque(s: &str) -> Color {
    let c = color(s);
    Color::from_rgb_u8(c.red(), c.green(), c.blue())
}

pub(super) fn skin_from(t: &protocols::config::ThemeCfg) -> Skin {
    use protocols::palette::contrast;
    let bg = opaque(&t.background);
    let dark = contrast(&t.background[..7], "#ffffff") > contrast(&t.background[..7], "#000000");
    let on_accent = if contrast(&t.accent[..7], &t.background[..7])
        >= contrast(&t.accent[..7], &t.foreground[..7])
    {
        &t.background
    } else {
        &t.foreground
    };
    Skin {
        on: true,
        bg,
        surface: opaque(&t.surface),
        sidebar: bg.mix(&opaque(&t.surface), 0.5),
        line: opaque(&t.border_inactive),
        text: opaque(&t.foreground),
        muted: opaque(&t.muted),
        accent: opaque(&t.accent),
        on_accent: opaque(on_accent),
        error: opaque(&t.danger),
        ok: if dark {
            Color::from_rgb_u8(0xa6, 0xe3, 0xa1)
        } else {
            Color::from_rgb_u8(0x1f, 0x7a, 0x3a)
        },
        warn: opaque(&t.warn),
        font: t.font.as_str().into(),
        font_mono: t.font_mono.as_str().into(),
        frame: opaque(&t.accent),
        frame_width: t.border_size.clamp(1, 4) as f32,
        radius: t.rounding.min(16) as f32,
    }
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    use protocols::config::ThemeCfg;

    const NOTHING: &str = "#bar .label { letter-spacing: 1.5px; }\n.workspaces .item { font-family: \"Space Mono\"; letter-spacing: 1px; }";

    #[test]
    fn preview_reads_font_and_spacing_from_the_theme_css() {
        assert_eq!(
            css_decl(NOTHING, ".workspaces .item", "font-family").as_deref(),
            Some("Space Mono")
        );
        assert_eq!(spacing_px(NOTHING, ".workspaces .item"), 1.0);
        assert_eq!(spacing_px(NOTHING, "#bar .label"), 1.5);
    }

    fn zone(left: &[&str], theme: ThemeCfg) -> Vec<(String, String, bool)> {
        use protocols::config::{BarCfg, CoreCfg, HyprlandCfg, WallpaperCfg};
        use slint::Model;
        let bar = BarCfg {
            left: left.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        let d = Draft::from_configs(
            &WallpaperCfg::default(),
            &theme,
            &bar,
            &HyprlandCfg::default(),
            &CoreCfg::default(),
        );
        let z = bar_zone(&d, "bar.left");
        (0..z.row_count())
            .map(|i| {
                let it = z.row_data(i).unwrap();
                (it.kind.to_string(), it.text.to_string(), it.active)
            })
            .collect()
    }

    #[test]
    fn bar_zone_follows_the_bar_configuration() {
        let z = zone(&["workspaces", "panel", "tray"], ThemeCfg::default());
        // Trois carreaux (le premier actif), le bouton du panneau et la zone des icônes (tray).
        assert_eq!(z.len(), 5);
        assert_eq!(z[0], ("ws".into(), "1".into(), true));
        assert_eq!(z[2], ("ws".into(), "3".into(), false));
        assert_eq!(z[3].0, "panel");
        assert_eq!(z[4].0, "tray");
    }

    #[test]
    fn bar_zone_dresses_widgets_with_the_theme_labels() {
        let t = ThemeCfg {
            widget_labels: protocols::config::WidgetLabels::Tag,
            ..Default::default()
        };
        let z = zone(&["widget:sysinfo", "widget:inconnu", "clock"], t);
        assert_eq!(z[0], ("chip".into(), "[CPU 23%]".into(), false));
        assert_eq!(z[1].1, "[inconnu]");
        assert_eq!(z[2].1, "12:34"); // horloge native : jamais habillée
    }

    #[test]
    fn preview_ignores_other_selectors_and_missing_css() {
        // `.item.focused` n'est pas `.item` ; rien n'est inventé sans règle.
        let css = ".workspaces .item.focused { letter-spacing: 9px; }";
        assert_eq!(spacing_px(css, ".workspaces .item"), 0.0);
        assert_eq!(css_decl("", "#bar .label", "letter-spacing"), None);
    }
}
