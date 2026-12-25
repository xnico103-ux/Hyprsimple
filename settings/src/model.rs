//! Modèle d'édition, pur Rust (aucune dépendance à Slint).
//!
//! Le brouillon ([`Draft`]) garde exactement ce que l'utilisateur a tapé, sous
//! forme de texte. À chaque modification on reconstruit les configurations
//! typées de `protocols::config` : si la construction ou `validate()` échoue,
//! l'erreur est montrée dans l'interface et « Appliquer » est désactivé.
//! Garder du texte évite qu'une saisie en cours (« 1. ») soit écrasée.
use protocols::config::{
    Animations, BarCfg, BarPosition, Bind, BindAction, Component, CoreCfg, Fit, HyprlandCfg, Kind,
    LockLayout, Monitor, PanelStyle, Source, ThemeCfg, WallpaperCfg, WidgetLabels, WidgetStyle,
};
use std::collections::BTreeMap;

/// Les fichiers de configuration éditables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Comp {
    Wallpaper,
    Theme,
    Bar,
    Hyprland,
    Core,
}

impl Comp {
    pub const ALL: [Comp; 5] = [
        Comp::Wallpaper,
        Comp::Theme,
        Comp::Bar,
        Comp::Hyprland,
        Comp::Core,
    ];

    /// Nom du composant dans le protocole (`Request::Apply`).
    pub fn name(self) -> &'static str {
        match self {
            Comp::Wallpaper => WallpaperCfg::FILE,
            Comp::Theme => ThemeCfg::FILE,
            Comp::Bar => BarCfg::FILE,
            Comp::Hyprland => HyprlandCfg::FILE,
            Comp::Core => CoreCfg::FILE,
        }
    }

    #[cfg(test)]
    pub fn from_name(n: &str) -> Option<Comp> {
        Comp::ALL.into_iter().find(|c| c.name() == n)
    }

    /// Les fichiers de profil ; `core.toml` reste toujours à la racine.
    pub fn per_profile(self) -> bool {
        self != Comp::Core
    }
}

pub const KINDS: [&str; 4] = ["auto", "image", "video", "shader"];
pub const FITS: [&str; 3] = ["fill", "contain", "stretch"];
pub const POSITIONS: [&str; 2] = ["top", "bottom"];
pub const LAYOUTS: [&str; 4] = ["dwindle", "master", "scrolling", "monocle"];
pub use protocols::config::LID_ACTIONS;
pub use protocols::config::VRR_MODES;
pub const ACTIONS: [&str; 10] = [
    "exec",
    "close",
    "fullscreen",
    "float",
    "workspace",
    "move_to_workspace",
    "focus",
    "move_window",
    "scratchpad",
    "exit",
];

pub type BindRow = [String; 4]; // mods, key, action, arg
pub type MonitorRow = [String; 5]; // name, mode, position, scale, disabled
pub type OutputRow = [String; 5]; // name, path, fps, kind, fit

fn s(v: impl ToString) -> String {
    v.to_string()
}

fn parse_u32(field: &str, t: &str) -> Result<u32, String> {
    t.trim()
        .parse()
        .map_err(|_| format!("{field}: nombre entier attendu"))
}

fn parse_f32(field: &str, t: &str) -> Result<f32, String> {
    t.trim()
        .replace(',', ".")
        .parse()
        .map_err(|_| format!("{field}: nombre attendu"))
}

fn parse_bool(t: &str) -> bool {
    t == "true"
}

fn list(t: &str) -> Vec<String> {
    t.split(',')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(s)
        .collect()
}

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Auto => "auto",
        Kind::Image => "image",
        Kind::Video => "video",
        Kind::Shader => "shader",
    }
}
fn fit_name(f: Fit) -> &'static str {
    match f {
        Fit::Fill => "fill",
        Fit::Contain => "contain",
        Fit::Stretch => "stretch",
    }
}
fn parse_kind(t: &str) -> Result<Kind, String> {
    Ok(match t {
        "auto" => Kind::Auto,
        "image" => Kind::Image,
        "video" => Kind::Video,
        "shader" => Kind::Shader,
        _ => return Err(format!("type de fond inconnu « {t} »")),
    })
}
fn parse_fit(t: &str) -> Result<Fit, String> {
    Ok(match t {
        "fill" => Fit::Fill,
        "contain" => Fit::Contain,
        "stretch" => Fit::Stretch,
        _ => return Err(format!("ajustement inconnu « {t} »")),
    })
}
pub const WIDGET_STYLES: [&str; 4] = ["plain", "pill", "outline", "underline"];
pub const WIDGET_LABELS: [&str; 4] = ["plain", "glyph", "tag", "gauge"];
pub const PANEL_STYLES: [&str; 9] = [
    "auto", "pill", "outline", "plain", "metro", "keys", "cassette", "glass", "hud",
];
const PANEL_STYLE_VALUES: [PanelStyle; 9] = [
    PanelStyle::Auto,
    PanelStyle::Pill,
    PanelStyle::Outline,
    PanelStyle::Plain,
    PanelStyle::Metro,
    PanelStyle::Keys,
    PanelStyle::Cassette,
    PanelStyle::Glass,
    PanelStyle::Hud,
];
fn panel_style_name(p: PanelStyle) -> &'static str {
    PANEL_STYLE_VALUES
        .iter()
        .position(|v| *v == p)
        .map_or("auto", |i| PANEL_STYLES[i])
}
fn parse_panel_style(t: &str) -> Result<PanelStyle, String> {
    PANEL_STYLES
        .iter()
        .position(|n| *n == t)
        .map(|i| PANEL_STYLE_VALUES[i])
        .ok_or_else(|| format!("forme de panneau inconnue « {t} »"))
}
fn widget_labels_name(w: WidgetLabels) -> &'static str {
    match w {
        WidgetLabels::Plain => "plain",
        WidgetLabels::Glyph => "glyph",
        WidgetLabels::Tag => "tag",
        WidgetLabels::Gauge => "gauge",
    }
}
fn parse_widget_labels(t: &str) -> Result<WidgetLabels, String> {
    Ok(match t {
        "plain" => WidgetLabels::Plain,
        "glyph" => WidgetLabels::Glyph,
        "tag" => WidgetLabels::Tag,
        "gauge" => WidgetLabels::Gauge,
        _ => return Err(format!("habillage de widget inconnu « {t} »")),
    })
}
/// `clock=#ff7a1a, volume=#00ff88` ↔ table (champ caché : le formulaire le conserve tel quel).
fn colors_text(m: &std::collections::BTreeMap<String, String>) -> String {
    m.iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join(", ")
}
fn parse_colors(t: &str) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut m = std::collections::BTreeMap::new();
    for p in t.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = p
            .split_once('=')
            .ok_or("couleurs de widgets : nom=#RRGGBB")?;
        m.insert(k.trim().to_string(), v.trim().to_string());
    }
    Ok(m)
}
pub const LOCK_LAYOUTS: [&str; 3] = ["center", "left", "bottom"];
fn widget_style_name(w: WidgetStyle) -> &'static str {
    match w {
        WidgetStyle::Plain => "plain",
        WidgetStyle::Pill => "pill",
        WidgetStyle::Outline => "outline",
        WidgetStyle::Underline => "underline",
    }
}
fn parse_widget_style(t: &str) -> Result<WidgetStyle, String> {
    Ok(match t {
        "plain" => WidgetStyle::Plain,
        "pill" => WidgetStyle::Pill,
        "outline" => WidgetStyle::Outline,
        "underline" => WidgetStyle::Underline,
        _ => return Err(format!("style de widget inconnu « {t} »")),
    })
}
fn lock_layout_name(l: LockLayout) -> &'static str {
    match l {
        LockLayout::Center => "center",
        LockLayout::Left => "left",
        LockLayout::Bottom => "bottom",
    }
}
fn parse_lock_layout(t: &str) -> Result<LockLayout, String> {
    Ok(match t {
        "center" => LockLayout::Center,
        "left" => LockLayout::Left,
        "bottom" => LockLayout::Bottom,
        _ => return Err(format!("disposition de verrouillage inconnue « {t} »")),
    })
}
fn action_name(a: BindAction) -> &'static str {
    match a {
        BindAction::Exec => "exec",
        BindAction::Close => "close",
        BindAction::Fullscreen => "fullscreen",
        BindAction::Float => "float",
        BindAction::Workspace => "workspace",
        BindAction::MoveToWorkspace => "move_to_workspace",
        BindAction::Focus => "focus",
        BindAction::MoveWindow => "move_window",
        BindAction::Scratchpad => "scratchpad",
        BindAction::Exit => "exit",
    }
}
fn parse_action(t: &str) -> Result<BindAction, String> {
    Ok(match t {
        "exec" => BindAction::Exec,
        "close" => BindAction::Close,
        "fullscreen" => BindAction::Fullscreen,
        "float" => BindAction::Float,
        "workspace" => BindAction::Workspace,
        "move_to_workspace" => BindAction::MoveToWorkspace,
        "focus" => BindAction::Focus,
        "move_window" => BindAction::MoveWindow,
        "scratchpad" => BindAction::Scratchpad,
        "exit" => BindAction::Exit,
        _ => return Err(format!("action inconnue « {t} »")),
    })
}

/// Le brouillon : toutes les valeurs affichées dans l'interface, en texte.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    fields: BTreeMap<String, String>,
    pub binds: Vec<BindRow>,
    pub monitors: Vec<MonitorRow>,
    pub outputs: Vec<OutputRow>,
}

/// Modules proposables dans la barre : (identifiant, titre, description).
/// `widget:*` sont des widgets Hyprsimple (démarrés dès qu'ils sont dans la barre).
pub const CATALOG: [(&str, &str, &str); 13] = [
    (
        "workspaces",
        "Espaces de travail",
        "Pastilles des bureaux ; l'actif est mis en avant",
    ),
    ("widget:clock", "Horloge", "Heure, mise à jour à la minute"),
    (
        "widget:sysinfo",
        "Charge système",
        "Processeur et mémoire, toutes les 5 s",
    ),
    (
        "workspaces",
        "Bureaux virtuels",
        "Les bureaux d'Hyprland, cliquables",
    ),
    ("clock", "Horloge (Ironbar)", "Heure et date, module natif"),
    (
        "tray",
        "Applications en arrière-plan",
        "Icônes des logiciels qui tournent en arrière-plan (tray), pas les notifications",
    ),
    (
        "widget:cpu",
        "Processeur (CPU)",
        "Charge du processeur seule, toutes les 5 s",
    ),
    (
        "widget:ram",
        "Mémoire (RAM)",
        "Mémoire utilisée seule, toutes les 5 s",
    ),
    ("widget:battery", "Batterie", "Niveau et état de charge"),
    (
        "widget:volume",
        "Volume",
        "Niveau sonore, mis à jour à chaque changement",
    ),
    (
        "panel",
        "Panneau rapide",
        "Bouton ≡ : Wi-Fi, Bluetooth, volume, luminosité, session",
    ),
    (
        "focused",
        "Fenêtre active",
        "Titre de la fenêtre au premier plan",
    ),
    ("tray", "Applications en arrière-plan", "Icônes du tray"),
];

impl Draft {
    /// Zone de la barre (`left`, `center`, `right`) où se trouve le module, ou `""`.
    pub fn bar_zone(&self, id: &str) -> &'static str {
        for z in ["left", "center", "right"] {
            if list(self.get(&format!("bar.{z}"))).iter().any(|m| m == id) {
                return z;
            }
        }
        ""
    }

    /// Place un module dans une zone (il quitte l'ancienne) ; `zone` vide = le retirer.
    pub fn bar_place(&mut self, id: &str, zone: &str) {
        for z in ["left", "center", "right"] {
            let key = format!("bar.{z}");
            let mut items = list(self.get(&key));
            items.retain(|m| m != id);
            if z == zone {
                items.push(id.to_string());
            }
            self.set(&key, &items.join(", "));
        }
    }

    /// Nom du bureau `n` (vide = aucun), lu dans `hyprland.workspace_names`.
    pub fn ws_name(&self, n: u32) -> String {
        protocols::config::workspace_names(self.get("hyprland.workspace_names"))
            .unwrap_or_default()
            .into_iter()
            .find(|(i, _)| *i == n)
            .map(|(_, name)| name)
            .unwrap_or_default()
    }

    /// Nomme le bureau `n` ; un nom vide retire le sien. Les autres noms sont conservés.
    pub fn set_ws_name(&mut self, n: u32, name: &str) {
        let mut names = protocols::config::workspace_names(self.get("hyprland.workspace_names"))
            .unwrap_or_default();
        names.retain(|(i, _)| *i != n);
        let name = name.trim().replace([',', '='], " ");
        if !name.trim().is_empty() {
            names.push((n, name.trim().to_string()));
        }
        names.sort();
        let text = names
            .iter()
            .map(|(i, v)| format!("{i}={v}"))
            .collect::<Vec<_>>()
            .join(", ");
        self.set("hyprland.workspace_names", &text);
    }

    /// Modules de la barre dans l'ordre d'affichage : (zone, id).
    pub fn bar_items(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for z in ["left", "center", "right"] {
            for m in list(self.get(&format!("bar.{z}"))) {
                out.push((z, m));
            }
        }
        out
    }

    /// Décale un module dans sa zone (-1 = plus tôt, +1 = plus tard) ; sans effet aux bords.
    pub fn bar_move(&mut self, id: &str, delta: i32) {
        let z = self.bar_zone(id);
        if z.is_empty() {
            return;
        }
        let key = format!("bar.{z}");
        let mut items = list(self.get(&key));
        let Some(i) = items.iter().position(|m| m == id) else {
            return;
        };
        let j = i as i32 + delta;
        if j < 0 || j as usize >= items.len() {
            return;
        }
        items.swap(i, j as usize);
        self.set(&key, &items.join(", "));
    }

    pub fn from_configs(
        w: &WallpaperCfg,
        t: &ThemeCfg,
        b: &BarCfg,
        h: &HyprlandCfg,
        c: &CoreCfg,
    ) -> Draft {
        let mut f = BTreeMap::new();
        let mut put = |k: &str, v: String| {
            f.insert(k.to_string(), v);
        };
        put("wallpaper.path", w.default.path.clone().unwrap_or_default());
        put("wallpaper.kind", s(kind_name(w.default.kind)));
        put("wallpaper.fit", s(fit_name(w.default.fit)));
        put("wallpaper.fps", s(w.default.fps));
        put("wallpaper.pause_on_fullscreen", s(w.pause_on_fullscreen));
        put(
            "wallpaper.pause_when_screen_off",
            s(w.pause_when_screen_off),
        );
        put("wallpaper.hw_decode", s(w.hw_decode));
        put("theme.name", t.name.clone());
        put("theme.background", t.background.clone());
        put("theme.foreground", t.foreground.clone());
        put("theme.accent", t.accent.clone());
        put("theme.border_inactive", t.border_inactive.clone());
        put("theme.opacity", s(t.opacity));
        put("theme.rounding", s(t.rounding));
        put("theme.border_size", s(t.border_size));
        put("theme.gaps_in", s(t.gaps_in));
        put("theme.gaps_out", s(t.gaps_out));
        put("theme.blur", s(t.blur));
        put("theme.font", t.font.clone());
        put("theme.description", t.description.clone());
        put("theme.surface", t.surface.clone());
        put("theme.muted", t.muted.clone());
        put("theme.warn", t.warn.clone());
        put("theme.danger", t.danger.clone());
        put("theme.font_mono", t.font_mono.clone());
        put(
            "theme.widget_style",
            widget_style_name(t.widget_style).into(),
        );
        put("theme.bar_margin", s(t.bar_margin));
        put("theme.lock_layout", lock_layout_name(t.lock_layout).into());
        put("theme.lock_clock_size", s(t.lock_clock_size));
        put("theme.lock_show_date", s(t.lock_show_date));
        put(
            "theme.widget_labels",
            widget_labels_name(t.widget_labels).into(),
        );
        put("theme.panel_style", panel_style_name(t.panel_style).into());
        put("theme.widget_colors", colors_text(&t.widget_colors));
        put("theme.extra_css", t.extra_css.clone());
        put("bar.enabled", s(b.enabled));
        put(
            "bar.position",
            s(match b.position {
                BarPosition::Top => "top",
                BarPosition::Bottom => "bottom",
            }),
        );
        put("bar.height", s(b.height));
        put("bar.left", b.left.join(", "));
        put("bar.center", b.center.join(", "));
        put("bar.right", b.right.join(", "));
        put("hyprland.animations_enabled", s(h.animations.enabled));
        put("hyprland.titlebars", s(h.titlebars));
        put("hyprland.animations_speed", s(h.animations.speed));
        put("hyprland.layout", h.layout.clone());
        put("hyprland.vrr", h.vrr.clone());
        put("hyprland.direct_scanout", s(h.direct_scanout));
        put("hyprland.window_mode", h.window_mode.name().to_string());
        put("hyprland.terminal", h.terminal.clone());
        put("hyprland.launcher", h.launcher.clone());
        put("hyprland.launcher_icons", s(h.launcher_icons));
        put("hyprland.launcher_descriptions", s(h.launcher_descriptions));
        put("hyprland.keyboard_layout", h.keyboard_layout.clone());
        put("hyprland.keyboard_variant", h.keyboard_variant.clone());
        put("hyprland.cursor_theme", h.cursor_theme.clone());
        put("hyprland.cursor_size", s(h.cursor_size));
        put("hyprland.app_scheme", h.app_scheme.clone());
        put("hyprland.workspace_count", s(h.workspace_count));
        put("hyprland.workspace_names", h.workspace_names.clone());
        put("core.backups_kept", s(c.backups_kept));
        put("core.widgets", c.widgets.join(", "));
        put("core.lock_after", s(c.lock_after));
        put("core.screen_off_after", s(c.screen_off_after));
        put("core.suspend_after", s(c.suspend_after));
        put("core.lid_action", c.lid_action.clone());
        put("core.lid_keep_awake_external", s(c.lid_keep_awake_external));
        Draft {
            fields: f,
            binds: h
                .binds
                .iter()
                .map(|b| {
                    [
                        b.mods.clone(),
                        b.key.clone(),
                        s(action_name(b.action)),
                        b.arg.clone(),
                    ]
                })
                .collect(),
            monitors: h
                .monitors
                .iter()
                .map(|m| {
                    [
                        m.name.clone(),
                        m.mode.clone(),
                        m.position.clone(),
                        s(m.scale),
                        s(m.disabled),
                    ]
                })
                .collect(),
            outputs: w
                .outputs
                .iter()
                .map(|(n, o)| {
                    [
                        n.clone(),
                        o.path.clone().unwrap_or_default(),
                        s(o.fps),
                        s(kind_name(o.kind)),
                        s(fit_name(o.fit)),
                    ]
                })
                .collect(),
        }
    }

    pub fn get(&self, key: &str) -> &str {
        self.fields.get(key).map_or("", String::as_str)
    }

    /// Modifie un champ connu ; retourne `false` si la clé n'existe pas.
    /// Remplace tous les champs du thème (galerie) ; le reste du brouillon est inchangé.
    pub fn set_theme(&mut self, t: &ThemeCfg) {
        let tmp = Draft::from_configs(
            &WallpaperCfg::default(),
            t,
            &BarCfg::default(),
            &HyprlandCfg::default(),
            &CoreCfg::default(),
        );
        for (k, v) in tmp.fields {
            if k.starts_with("theme.") {
                self.fields.insert(k, v);
            }
        }
    }

    pub fn set(&mut self, key: &str, value: &str) -> bool {
        match self.fields.get_mut(key) {
            Some(v) => {
                *v = value.to_string();
                true
            }
            None => false,
        }
    }

    fn num(&self, key: &str) -> Result<u32, String> {
        parse_u32(key.rsplit('.').next().unwrap_or(key), self.get(key))
    }

    pub fn build_wallpaper(&self) -> Result<WallpaperCfg, String> {
        let src =
            |path: &str, fps: &str, kind: &str, fit: &str, who: &str| -> Result<Source, String> {
                Ok(Source {
                    path: (!path.trim().is_empty()).then(|| path.trim().to_string()),
                    kind: parse_kind(kind)?,
                    fit: parse_fit(fit)?,
                    fps: parse_u32(&format!("{who} fps"), fps)?,
                })
            };
        let mut outputs = BTreeMap::new();
        for r in &self.outputs {
            let name = r[0].trim();
            if name.is_empty() {
                return Err("écran : le nom est requis".into());
            }
            let source = src(&r[1], &r[2], &r[3], &r[4], name)?;
            if outputs.insert(name.to_string(), source).is_some() {
                return Err(format!("écran « {name} » en double"));
            }
        }
        let cfg = WallpaperCfg {
            default: src(
                self.get("wallpaper.path"),
                self.get("wallpaper.fps"),
                self.get("wallpaper.kind"),
                self.get("wallpaper.fit"),
                "fond",
            )?,
            outputs,
            pause_on_fullscreen: parse_bool(self.get("wallpaper.pause_on_fullscreen")),
            pause_when_screen_off: parse_bool(self.get("wallpaper.pause_when_screen_off")),
            hw_decode: parse_bool(self.get("wallpaper.hw_decode")),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn build_theme(&self) -> Result<ThemeCfg, String> {
        let cfg = ThemeCfg {
            name: self.get("theme.name").trim().to_string(),
            background: self.get("theme.background").trim().to_string(),
            foreground: self.get("theme.foreground").trim().to_string(),
            accent: self.get("theme.accent").trim().to_string(),
            border_inactive: self.get("theme.border_inactive").trim().to_string(),
            opacity: parse_f32("opacité", self.get("theme.opacity"))?,
            rounding: self.num("theme.rounding")?,
            border_size: self.num("theme.border_size")?,
            gaps_in: self.num("theme.gaps_in")?,
            gaps_out: self.num("theme.gaps_out")?,
            blur: parse_bool(self.get("theme.blur")),
            font: self.get("theme.font").trim().to_string(),
            description: self.get("theme.description").trim().to_string(),
            surface: self.get("theme.surface").trim().to_string(),
            muted: self.get("theme.muted").trim().to_string(),
            warn: self.get("theme.warn").trim().to_string(),
            danger: self.get("theme.danger").trim().to_string(),
            font_mono: self.get("theme.font_mono").trim().to_string(),
            widget_style: parse_widget_style(self.get("theme.widget_style"))?,
            bar_margin: self.num("theme.bar_margin")?,
            lock_layout: parse_lock_layout(self.get("theme.lock_layout"))?,
            lock_clock_size: self.num("theme.lock_clock_size")?,
            lock_show_date: parse_bool(self.get("theme.lock_show_date")),
            widget_labels: parse_widget_labels(self.get("theme.widget_labels"))?,
            panel_style: parse_panel_style(self.get("theme.panel_style"))?,
            widget_colors: parse_colors(self.get("theme.widget_colors"))?,
            extra_css: self.get("theme.extra_css").to_string(),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn build_bar(&self) -> Result<BarCfg, String> {
        let cfg = BarCfg {
            enabled: parse_bool(self.get("bar.enabled")),
            position: match self.get("bar.position") {
                "top" => BarPosition::Top,
                "bottom" => BarPosition::Bottom,
                p => return Err(format!("position inconnue « {p} »")),
            },
            height: self.num("bar.height")?,
            left: list(self.get("bar.left")),
            center: list(self.get("bar.center")),
            right: list(self.get("bar.right")),
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn build_hyprland(&self) -> Result<HyprlandCfg, String> {
        let mut monitors = Vec::new();
        for r in &self.monitors {
            monitors.push(Monitor {
                name: r[0].trim().to_string(),
                mode: r[1].trim().to_string(),
                position: r[2].trim().to_string(),
                scale: parse_f32("échelle", &r[3])?,
                disabled: parse_bool(&r[4]),
            });
        }
        let mut binds = Vec::new();
        for r in &self.binds {
            binds.push(Bind {
                mods: r[0].trim().to_string(),
                key: r[1].trim().to_string(),
                action: parse_action(&r[2])?,
                arg: r[3].trim().to_string(),
            });
        }
        let cfg = HyprlandCfg {
            monitors,
            binds,
            animations: Animations {
                enabled: parse_bool(self.get("hyprland.animations_enabled")),
                speed: self.num("hyprland.animations_speed")?,
            },
            terminal: self.get("hyprland.terminal").trim().to_string(),
            launcher: self.get("hyprland.launcher").trim().to_string(),
            launcher_icons: parse_bool(self.get("hyprland.launcher_icons")),
            launcher_descriptions: parse_bool(self.get("hyprland.launcher_descriptions")),
            layout: self.get("hyprland.layout").to_string(),
            vrr: self.get("hyprland.vrr").to_string(),
            direct_scanout: parse_bool(self.get("hyprland.direct_scanout")),
            // Le brouillon vient d'un fichier déjà complété par `migrate`.
            binds_version: HyprlandCfg::default().binds_version,
            keyboard_layout: self.get("hyprland.keyboard_layout").trim().to_string(),
            keyboard_variant: self.get("hyprland.keyboard_variant").trim().to_string(),
            titlebars: parse_bool(self.get("hyprland.titlebars")),
            cursor_theme: self.get("hyprland.cursor_theme").trim().to_string(),
            cursor_size: self.num("hyprland.cursor_size")?,
            app_scheme: self.get("hyprland.app_scheme").trim().to_string(),
            workspace_count: self.num("hyprland.workspace_count")?,
            workspace_names: self.get("hyprland.workspace_names").trim().to_string(),
            window_mode: protocols::config::WindowMode::from_name(self.get("hyprland.window_mode"))
                .ok_or("window_mode: tiling ou floating")?,
        };
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn build_core(&self, profile: &str) -> Result<CoreCfg, String> {
        let cfg = CoreCfg {
            profile: profile.to_string(),
            backups_kept: self.num("core.backups_kept")? as usize,
            widgets: list(self.get("core.widgets")),
            lock_after: self.num("core.lock_after")?,
            screen_off_after: self.num("core.screen_off_after")?,
            suspend_after: self.num("core.suspend_after")?,
            lid_action: self.get("core.lid_action").to_string(),
            lid_keep_awake_external: parse_bool(self.get("core.lid_keep_awake_external")),
        };
        cfg.validate()?;
        Ok(cfg)
    }
}

/// Brouillon + état appliqué : tout ce qu'il faut pour piloter l'interface.
#[derive(Debug, Clone)]
pub struct Session {
    pub draft: Draft,
    /// Profil actif (`""` = racine). Sert à `core.toml`.
    pub profile: String,
    /// TOML de la dernière version appliquée (ou chargée), par composant.
    applied: BTreeMap<Comp, String>,
}

impl Session {
    pub fn new(
        w: &WallpaperCfg,
        t: &ThemeCfg,
        b: &BarCfg,
        h: &HyprlandCfg,
        c: &CoreCfg,
    ) -> Session {
        let draft = Draft::from_configs(w, t, b, h, c);
        let mut se = Session {
            draft,
            profile: c.profile.clone(),
            applied: BTreeMap::new(),
        };
        for comp in Comp::ALL {
            if let Ok(t) = se.toml(comp) {
                se.applied.insert(comp, t);
            }
        }
        se
    }

    /// TOML du brouillon pour un composant, ou la raison pour laquelle il est invalide.
    pub fn toml(&self, c: Comp) -> Result<String, String> {
        match c {
            Comp::Wallpaper => self.draft.build_wallpaper()?.render(),
            Comp::Theme => self.draft.build_theme()?.render(),
            Comp::Bar => self.draft.build_bar()?.render(),
            Comp::Hyprland => self.draft.build_hyprland()?.render(),
            Comp::Core => self.draft.build_core(&self.profile)?.render(),
        }
    }

    pub fn error(&self, c: Comp) -> Option<String> {
        self.toml(c).err()
    }

    /// Modifié depuis la dernière application (un brouillon invalide compte comme modifié).
    pub fn dirty(&self, c: Comp) -> bool {
        match self.toml(c) {
            Ok(t) => self.applied.get(&c) != Some(&t),
            Err(_) => true,
        }
    }

    pub fn can_apply(&self, c: Comp) -> bool {
        self.error(c).is_none() && self.dirty(c)
    }

    pub fn mark_applied(&mut self, c: Comp) {
        if let Ok(t) = self.toml(c) {
            self.applied.insert(c, t);
        }
    }

    /// Annule les modifications d'un composant en reprenant l'état `fresh` (relu du disque).
    pub fn revert_component(&mut self, c: Comp, fresh: &Session) {
        let prefix = format!("{}.", c.name());
        for (k, v) in &fresh.draft.fields {
            if k.starts_with(&prefix) {
                self.draft.fields.insert(k.clone(), v.clone());
            }
        }
        match c {
            Comp::Wallpaper => self.draft.outputs = fresh.draft.outputs.clone(),
            Comp::Hyprland => {
                self.draft.binds = fresh.draft.binds.clone();
                self.draft.monitors = fresh.draft.monitors.clone();
            }
            _ => {}
        }
        match fresh.applied.get(&c) {
            Some(t) => self.applied.insert(c, t.clone()),
            None => self.applied.remove(&c),
        };
    }

    #[cfg(test)]
    pub fn any_dirty(&self) -> bool {
        Comp::ALL.into_iter().any(|c| self.dirty(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::new(
            &WallpaperCfg::default(),
            &ThemeCfg::default(),
            &BarCfg::default(),
            &HyprlandCfg::default(),
            &CoreCfg::default(),
        )
    }

    #[test]
    fn workspace_names_edit_one_by_one() {
        let mut se = session();
        se.draft.set_ws_name(2, "Code");
        se.draft.set_ws_name(1, " Web, ");
        assert_eq!(se.draft.get("hyprland.workspace_names"), "1=Web, 2=Code");
        assert_eq!(se.draft.ws_name(2), "Code");
        se.draft.set_ws_name(1, "");
        assert_eq!(se.draft.get("hyprland.workspace_names"), "2=Code");
        assert!(se.draft.build_hyprland().is_ok());
    }

    #[test]
    fn bar_modules_can_be_reordered_and_removed() {
        let mut se = session();
        se.draft.set("bar.right", "tray, widget:cpu, widget:clock");
        se.draft.bar_move("widget:clock", -1);
        assert_eq!(se.draft.get("bar.right"), "tray, widget:clock, widget:cpu");
        se.draft.bar_move("tray", -1); // déjà en tête : rien
        se.draft.bar_move("widget:cpu", 1); // déjà en queue : rien
        assert_eq!(se.draft.get("bar.right"), "tray, widget:clock, widget:cpu");
        se.draft.bar_place("clock", ""); // l'horloge native se retire comme les autres
        assert!(se.draft.bar_zone("clock").is_empty());
        se.draft.bar_place("widget:cpu", "");
        se.draft.set("bar.center", "");
        let b = se.draft.build_bar().unwrap();
        assert!(b.center.is_empty() && b.right == ["tray", "widget:clock"]);
    }

    #[test]
    fn every_bundled_theme_survives_the_form_roundtrip() {
        // Appliquer depuis l'interface ne doit perdre aucun champ du thème.
        for src in [
            include_str!("../../themes/nothing.toml"),
            include_str!("../../themes/android.toml"),
            include_str!("../../themes/industriel.toml"),
            include_str!("../../themes/naturel.toml"),
            include_str!("../../themes/papier.toml"),
            include_str!("../../themes/brutaliste.toml"),
            include_str!("../../themes/phosphore.toml"),
            include_str!("../../themes/hanko.toml"),
            include_str!("../../themes/verre.toml"),
            include_str!("../../themes/cyanotype.toml"),
            include_str!("../../themes/risographie.toml"),
            include_str!("../../themes/deco.toml"),
            include_str!("../../themes/jrpg.toml"),
            include_str!("../../themes/ardoise.toml"),
            include_str!("../../themes/etiqueteuse.toml"),
        ] {
            let t = ThemeCfg::parse(src).unwrap();
            let mut se = session();
            se.draft.set_theme(&t);
            assert_eq!(se.draft.build_theme().unwrap(), t, "{}", t.name);
            assert!(se.dirty(Comp::Theme) && se.can_apply(Comp::Theme));
        }
    }

    #[test]
    fn theme_form_rejects_bad_new_fields() {
        let mut se = session();
        se.draft.set("theme.widget_style", "carré");
        assert!(se.error(Comp::Theme).is_some());
        se.draft.set("theme.widget_style", "pill");
        se.draft.set("theme.lock_clock_size", "5");
        assert!(se.error(Comp::Theme).is_some());
        se.draft.set("theme.lock_clock_size", "80");
        se.draft.set("theme.warn", "orange");
        assert!(se.error(Comp::Theme).is_some());
        se.draft.set("theme.warn", "#ffaa00");
        assert!(se.error(Comp::Theme).is_none());
    }

    #[test]
    fn fresh_session_is_clean_and_valid() {
        let se = session();
        for c in Comp::ALL {
            assert!(!se.dirty(c), "{c:?}");
            assert!(se.error(c).is_none(), "{c:?}");
            assert!(!se.can_apply(c));
        }
        assert!(!se.any_dirty());
    }

    #[test]
    fn editing_marks_dirty_and_apply_clears() {
        let mut se = session();
        assert!(se.draft.set("theme.rounding", "20"));
        assert!(se.dirty(Comp::Theme) && se.can_apply(Comp::Theme));
        assert!(
            !se.dirty(Comp::Bar),
            "les autres composants restent propres"
        );
        se.mark_applied(Comp::Theme);
        assert!(!se.dirty(Comp::Theme));
        // Remettre la valeur d'origine → de nouveau modifié par rapport à l'appliqué.
        se.draft.set("theme.rounding", "10");
        assert!(se.dirty(Comp::Theme));
    }

    #[test]
    fn invalid_input_blocks_apply_with_message() {
        let mut se = session();
        se.draft.set("theme.accent", "rouge");
        assert!(se.error(Comp::Theme).unwrap().contains("accent"));
        assert!(!se.can_apply(Comp::Theme));
        assert!(se.dirty(Comp::Theme));
        se.draft.set("theme.accent", "#ff0000");
        se.draft.set("theme.gaps_in", "abc");
        assert!(se.error(Comp::Theme).unwrap().contains("gaps_in"));
        se.draft.set("theme.gaps_in", "4");
        assert!(se.error(Comp::Theme).is_none());
    }

    #[test]
    fn cursor_is_editable_and_validated() {
        let mut se = session();
        se.draft.set("hyprland.cursor_theme", "Bibata-Modern-Ice");
        se.draft.set("hyprland.cursor_size", "32");
        assert!(se.dirty(Comp::Hyprland) && se.error(Comp::Hyprland).is_none());
        se.draft.set("hyprland.cursor_theme", "x'; rm -rf ~; '");
        assert!(se.error(Comp::Hyprland).is_some());
        se.draft.set("hyprland.cursor_theme", "ok");
        se.draft.set("hyprland.cursor_size", "500");
        assert!(se.error(Comp::Hyprland).is_some());
    }

    #[test]
    fn window_mode_is_editable_and_validated() {
        let mut se = session();
        assert_eq!(se.draft.get("hyprland.window_mode"), "tiling");
        se.draft.set("hyprland.window_mode", "floating");
        assert!(se.dirty(Comp::Hyprland));
        assert!(se.error(Comp::Hyprland).is_none());
        se.draft.set("hyprland.window_mode", "tabbed");
        assert!(se.error(Comp::Hyprland).is_some());
    }

    #[test]
    fn unknown_key_is_rejected() {
        let mut se = session();
        assert!(!se.draft.set("theme.nope", "1"));
    }

    #[test]
    fn decimal_comma_accepted() {
        let mut se = session();
        se.draft.set("theme.opacity", "0,5");
        assert_eq!(se.draft.build_theme().unwrap().opacity, 0.5);
        se.draft.set("theme.opacity", "1.5");
        assert!(se.error(Comp::Theme).is_some());
    }

    #[test]
    fn binds_edit_validate() {
        let mut se = session();
        let n = se.draft.binds.len();
        se.draft
            .binds
            .push(["SUPER".into(), "T".into(), "exec".into(), "".into()]);
        assert!(se.error(Comp::Hyprland).unwrap().contains("arg requis"));
        se.draft.binds[n][3] = "foot".into();
        assert!(se.can_apply(Comp::Hyprland));
        se.draft.binds.remove(n);
        assert!(!se.dirty(Comp::Hyprland));
    }

    #[test]
    fn hostile_strings_cannot_reach_lua() {
        let mut se = session();
        se.draft.set("hyprland.terminal", "foot\"); os.execute(\"x");
        assert!(se.error(Comp::Hyprland).is_some());
    }

    #[test]
    fn monitors_and_outputs() {
        let mut se = session();
        se.draft.monitors.push([
            "DP-1".into(),
            "1920x1080@144".into(),
            "0x0".into(),
            "1,5".into(),
            "false".into(),
        ]);
        let h = se.draft.build_hyprland().unwrap();
        assert_eq!(h.monitors[0].scale, 1.5);
        se.draft.monitors[0][3] = "9".into();
        assert!(se.error(Comp::Hyprland).is_some());

        se.draft.outputs.push([
            "DP-1".into(),
            "/a/v.mp4".into(),
            "60".into(),
            "auto".into(),
            "fill".into(),
        ]);
        se.draft.outputs.push([
            "DP-1".into(),
            "".into(),
            "30".into(),
            "auto".into(),
            "fill".into(),
        ]);
        assert!(se.error(Comp::Wallpaper).unwrap().contains("double"));
        se.draft.outputs.pop();
        let w = se.draft.build_wallpaper().unwrap();
        assert_eq!(w.for_output("DP-1").fps, 60);
    }

    #[test]
    fn bar_lists_parse() {
        let mut se = session();
        se.draft.set("bar.left", "workspaces, widget:clock ,");
        assert_eq!(
            se.draft.build_bar().unwrap().left,
            vec!["workspaces", "widget:clock"]
        );
        se.draft.set("bar.left", "Pas Valide");
        assert!(se.error(Comp::Bar).is_some());
    }

    #[test]
    fn bar_modules_move_between_zones() {
        let mut se = session();
        se.draft.set("bar.left", "workspaces");
        se.draft.set("bar.center", "");
        se.draft.set("bar.right", "");
        se.draft.bar_place("widget:battery", "right");
        assert_eq!(se.draft.bar_zone("widget:battery"), "right");
        se.draft.bar_place("widget:battery", "left");
        assert_eq!(se.draft.bar_zone("widget:battery"), "left");
        assert_eq!(
            se.draft.build_bar().unwrap().left,
            vec!["workspaces", "widget:battery"]
        );
        assert!(se.draft.build_bar().unwrap().right.is_empty());
        se.draft.bar_place("widget:battery", "");
        assert_eq!(se.draft.bar_zone("widget:battery"), "");
        for (id, _, _) in CATALOG {
            se.draft.bar_place(id, "center");
        }
        se.draft.build_bar().expect("tout le catalogue est valide");
    }

    #[test]
    fn core_uses_session_profile() {
        let mut se = session();
        se.profile = "jeu".into();
        assert_eq!(se.draft.build_core(&se.profile).unwrap().profile, "jeu");
        se.profile = "Mauvais Nom".into();
        assert!(se.error(Comp::Core).is_some());
    }

    #[test]
    fn revert_restores_only_that_component() {
        let fresh = session();
        let mut se = session();
        se.draft.set("theme.rounding", "30");
        se.draft.set("bar.height", "50");
        se.draft.binds.pop();
        se.revert_component(Comp::Theme, &fresh);
        assert!(!se.dirty(Comp::Theme));
        assert!(se.dirty(Comp::Bar) && se.dirty(Comp::Hyprland));
        se.revert_component(Comp::Hyprland, &fresh);
        assert!(!se.dirty(Comp::Hyprland));
    }

    #[test]
    fn comp_names_roundtrip() {
        for c in Comp::ALL {
            assert_eq!(Comp::from_name(c.name()), Some(c));
        }
        assert!(Comp::from_name("x").is_none());
    }
}
