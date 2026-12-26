//! Ce que le panneau reprend du thème : couleurs, polices, arrondi et forme.
use crate::Skin;
use protocols::config::{PanelStyle, ThemeCfg};
use slint::{Color, SharedString};

fn color(s: &str) -> Color {
    let (r, g, b) = protocols::palette::rgb(s);
    Color::from_rgb_u8(r, g, b)
}

pub(crate) fn skin(t: &ThemeCfg) -> Skin {
    Skin {
        bg: color(&t.background),
        surface: color(&t.surface),
        text: color(&t.foreground),
        muted: color(&t.muted),
        accent: color(&t.accent),
        accent2: color(t.accent2_or_accent()),
        warn: color(&t.warn),
        danger: color(&t.danger),
        line: color(&t.border_inactive),
        radius: t.rounding.min(16) as f32,
        font: SharedString::from(t.font.as_str()),
        font_mono: SharedString::from(t.font_mono.as_str()),
        style: match t.panel_look() {
            PanelStyle::Pill => 0,
            PanelStyle::Outline => 1,
            PanelStyle::Plain | PanelStyle::Auto => 2,
            PanelStyle::Metro => 3,
            PanelStyle::Keys => 4,
            PanelStyle::Cassette => 5,
            PanelStyle::Glass => 6,
            PanelStyle::Hud => 7,
            PanelStyle::Holo => 8,
        },
    }
}
