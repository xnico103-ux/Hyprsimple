//! Colle entre l'interface Slint et le modèle. Aucune logique métier ici.
use crate::login;
use crate::model::{
    Comp, Draft, Session, ACTIONS, FITS, KINDS, LAYOUTS, LID_ACTIONS, LOCK_LAYOUTS, POSITIONS,
    WIDGET_LABELS, WIDGET_STYLES,
};
use crate::service::Env;
use crate::store;
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

struct State {
    session: Session,
    env: Env,
    /// La fenêtre prend les couleurs du thème actif (sauf si --scheme est donné).
    skin: bool,
}
type Shared = Rc<RefCell<State>>;

thread_local! {
    /// État accessible depuis la boucle d'événements (résultat du sélecteur de fichier).
    static STATE: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

fn strs(v: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
    ))
}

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

fn form_from(d: &Draft) -> Form {
    let g = |k: &str| SharedString::from(d.get(k));
    let b = |k: &str| d.get(k) == "true";
    Form {
        wp_path: g("wallpaper.path"),
        wp_kind: g("wallpaper.kind"),
        wp_fit: g("wallpaper.fit"),
        wp_fps: g("wallpaper.fps"),
        wp_pause_fs: b("wallpaper.pause_on_fullscreen"),
        wp_pause_off: b("wallpaper.pause_when_screen_off"),
        wp_hw: b("wallpaper.hw_decode"),
        th_name: g("theme.name"),
        th_bg: g("theme.background"),
        th_fg: g("theme.foreground"),
        th_accent: g("theme.accent"),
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
        th_widget_style: g("theme.widget_style"),
        th_widget_labels: g("theme.widget_labels"),
        th_bar_margin: g("theme.bar_margin"),
        th_lock_layout: g("theme.lock_layout"),
        th_lock_size: g("theme.lock_clock_size"),
        th_lock_date: b("theme.lock_show_date"),
        bar_enabled: b("bar.enabled"),
        bar_position: g("bar.position"),
        bar_height: g("bar.height"),
        bar_left: g("bar.left"),
        bar_center: g("bar.center"),
        bar_right: g("bar.right"),
        hy_anim: b("hyprland.animations_enabled"),
        hy_speed: g("hyprland.animations_speed"),
        hy_layout: g("hyprland.layout"),
        hy_titlebars: b("hyprland.titlebars"),
        hy_floating: d.get("hyprland.window_mode") == "floating",
        hy_terminal: g("hyprland.terminal"),
        hy_launcher: g("hyprland.launcher"),
        hy_launcher_icons: b("hyprland.launcher_icons"),
        hy_launcher_desc: b("hyprland.launcher_descriptions"),
        hy_keyboard: g("hyprland.keyboard_layout"),
        hy_shortcuts: window_shortcuts(d).into(),
        hy_cursor_size: g("hyprland.cursor_size"),
        hy_scheme: g("hyprland.app_scheme"),
        hy_ws_count: g("hyprland.workspace_count"),
        hy_ws_names: g("hyprland.workspace_names"),
        co_backups: g("core.backups_kept"),
        co_widgets: g("core.widgets"),
        co_lock: g("core.lock_after"),
        co_screen_off: g("core.screen_off_after"),
        co_suspend: g("core.suspend_after"),
        co_lid: g("core.lid_action"),
        co_lid_external: b("core.lid_keep_awake_external"),
    }
}

/// Les raccourcis qui pilotent mosaïque / flottant, lus dans la liste réelle (page Raccourcis).
fn window_shortcuts(d: &Draft) -> String {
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

fn preview_from(d: &Draft) -> Preview {
    Preview {
        bg: color(d.get("theme.background")),
        fg: color(d.get("theme.foreground")),
        accent: color(d.get("theme.accent")),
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
        chips: chips_from(d),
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

/// Les widgets de la barre tels que le thème en cours d'édition les habille.
fn chips_from(d: &Draft) -> ModelRc<Chip> {
    let labels = match d.get("theme.widget_labels") {
        "glyph" => protocols::config::WidgetLabels::Glyph,
        "tag" => protocols::config::WidgetLabels::Tag,
        _ => protocols::config::WidgetLabels::Plain,
    };
    let colors: std::collections::BTreeMap<&str, &str> = d
        .get("theme.widget_colors")
        .split(',')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();
    let rows: Vec<Chip> = [
        ("clock", "12:34"),
        ("sysinfo", "CPU 23%"),
        ("volume", "70%"),
    ]
    .iter()
    .map(|(w, t)| Chip {
        text: ss(&protocols::themes::decorate(labels, w, t, false)),
        color: color(
            colors
                .get(w)
                .copied()
                .unwrap_or_else(|| d.get("theme.foreground")),
        ),
    })
    .collect();
    ModelRc::new(VecModel::from(rows))
}

/// Même teinte, sans transparence (les surfaces de la fenêtre doivent rester opaques).
fn opaque(s: &str) -> Color {
    let c = color(s);
    Color::from_rgb_u8(c.red(), c.green(), c.blue())
}

fn skin_from(t: &protocols::config::ThemeCfg) -> Skin {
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

/// Habille la fenêtre avec le thème (et choisit le mode clair/sombre des composants standard).
fn apply_skin(ui: &App, t: &protocols::config::ThemeCfg) {
    use protocols::palette::contrast;
    let dark = contrast(&t.background[..7], "#ffffff") > contrast(&t.background[..7], "#000000");
    ui.global::<Palette>().set_color_scheme(if dark {
        slint::language::ColorScheme::Dark
    } else {
        slint::language::ColorScheme::Light
    });
    ui.global::<Backend>().set_skin(skin_from(t));
}

fn push_themes(b: &Backend, st: &State) {
    let active = st.session.draft.get("theme.name").to_string();
    let mut rows: Vec<ThemeRow> = protocols::themes::list()
        .into_iter()
        .map(|(name, e)| {
            let parsed = std::fs::read_to_string(&e.path)
                .map_err(|er| er.to_string())
                .and_then(|t| {
                    <protocols::config::ThemeCfg as protocols::config::Component>::parse(&t)
                });
            match parsed {
                Ok(t) => ThemeRow {
                    description: ss(&if e.pack {
                        format!("Pack · {}", t.description)
                    } else {
                        t.description.clone()
                    }),
                    bg: opaque(&t.background),
                    fg: opaque(&t.foreground),
                    accent: opaque(&t.accent),
                    surface: opaque(&t.surface),
                    removable: e.removable,
                    active: name == active,
                    name: ss(&name),
                },
                Err(er) => ThemeRow {
                    description: ss(&format!("Fichier invalide : {er}")),
                    bg: Color::from_rgb_u8(80, 80, 80),
                    fg: Color::from_rgb_u8(160, 160, 160),
                    accent: Color::from_rgb_u8(200, 60, 60),
                    surface: Color::from_rgb_u8(110, 110, 110),
                    removable: e.removable,
                    active: false,
                    name: ss(&name),
                },
            }
        })
        .collect();
    rows.sort_by_key(|r| !r.active); // le thème en cours d'abord (tri stable : le reste reste alphabétique)
    b.set_themes(ModelRc::new(VecModel::from(rows)));
}

fn ss(s: &str) -> SharedString {
    SharedString::from(s)
}

fn push_rows(b: &Backend, d: &Draft) {
    b.set_binds(ModelRc::new(VecModel::from(
        d.binds
            .iter()
            .map(|r| BindRow {
                mods: ss(&r[0]),
                key: ss(&r[1]),
                action: ss(&r[2]),
                arg: ss(&r[3]),
            })
            .collect::<Vec<_>>(),
    )));
    b.set_monitors(ModelRc::new(VecModel::from(
        d.monitors
            .iter()
            .map(|r| MonitorRow {
                name: ss(&r[0]),
                mode: ss(&r[1]),
                position: ss(&r[2]),
                scale: ss(&r[3]),
                disabled: r[4] == "true",
            })
            .collect::<Vec<_>>(),
    )));
    b.set_outputs(ModelRc::new(VecModel::from(
        d.outputs
            .iter()
            .map(|r| OutputRow {
                name: ss(&r[0]),
                path: ss(&r[1]),
                fps: ss(&r[2]),
            })
            .collect::<Vec<_>>(),
    )));
}

/// Erreurs, indicateurs « modifié » et aperçu : après chaque modification.
fn push_flags(b: &Backend, st: &State) {
    let states: Vec<PageState> = Comp::ALL
        .into_iter()
        .map(|c| PageState {
            error: ss(&st.session.error(c).unwrap_or_default()),
            dirty: st.session.dirty(c),
            can_apply: st.session.can_apply(c),
        })
        .collect();
    b.set_states(ModelRc::new(VecModel::from(states)));
    b.set_preview(preview_from(&st.session.draft));
}

fn push_profiles(b: &Backend, st: &State) {
    let names: Vec<SharedString> = store::list_profiles(&st.env.root)
        .iter()
        .map(|n| ss(n))
        .collect();
    b.set_profiles(ModelRc::new(VecModel::from(names)));
    b.set_active_profile(ss(&st.session.profile));
}

fn bar_title(id: &str) -> String {
    crate::model::CATALOG
        .iter()
        .find(|(i, _, _)| *i == id)
        .map_or_else(|| id.to_string(), |(_, t, _)| (*t).to_string())
}

fn push_bar_rows(b: &Backend, d: &Draft) {
    let items = d.bar_items();
    let rows: Vec<BarRow> = items
        .iter()
        .enumerate()
        .map(|(i, (z, id))| BarRow {
            id: ss(id),
            title: ss(&bar_title(id)),
            zone: ss(z),
            first: i == 0 || items[i - 1].0 != *z,
            last: i + 1 == items.len() || items[i + 1].0 != *z,
        })
        .collect();
    b.set_bar_rows(ModelRc::new(VecModel::from(rows)));
}

fn push_catalog(b: &Backend, d: &Draft) {
    push_bar_rows(b, d);
    b.set_catalog(ModelRc::new(VecModel::from(
        crate::model::CATALOG
            .iter()
            .map(|(id, title, desc)| CatalogRow {
                id: ss(id),
                title: ss(title),
                desc: ss(desc),
                zone: ss(d.bar_zone(id)),
            })
            .collect::<Vec<_>>(),
    )));
}

/// Rafraîchit la page Barre au tour suivant de la boucle d'événements : la liste est reconstruite
/// alors que le bouton cliqué n'est plus en cours d'exécution (il disparaît avec sa ligne).
fn refresh_bar_later(w: slint::Weak<App>, s: Rc<RefCell<State>>) {
    slint::Timer::single_shot(std::time::Duration::from_millis(0), move || {
        let Some(ui) = w.upgrade() else { return };
        let Ok(st) = s.try_borrow() else { return };
        let b = ui.global::<Backend>();
        b.set_toast(ss(""));
        push_catalog(&b, &st.session.draft);
        b.set_form(form_from(&st.session.draft));
        push_flags(&b, &st);
    });
}

fn push_ws_rows(b: &Backend, d: &Draft) {
    let rows: Vec<WsRow> = (1..=9)
        .map(|n| WsRow {
            n,
            name: ss(&d.ws_name(n as u32)),
        })
        .collect();
    b.set_ws_rows(ModelRc::new(VecModel::from(rows)));
}

fn push_all(b: &Backend, st: &State) {
    push_ws_rows(b, &st.session.draft);
    push_catalog(b, &st.session.draft);
    b.set_form(form_from(&st.session.draft));
    push_rows(b, &st.session.draft);
    push_flags(b, st);
    push_profiles(b, st);
    push_themes(b, st);
}

fn meter(title: &str, detail: String, value: f32, known: bool) -> MeterRow {
    MeterRow {
        title: ss(title),
        detail: ss(&detail),
        value,
        known,
    }
}

/// Mesures brutes, relevées hors du fil de l'interface (les sondes lisent /sys et /proc).
struct MonData {
    cpu: Option<(u64, u64)>,
    mem: Option<(u64, u64)>,
    gpus: Vec<hyprsimple_monitor::probe::Gpu>,
    disks: Vec<hyprsimple_monitor::probe::Disk>,
}

fn sample_monitor() -> MonData {
    use hyprsimple_monitor::probe as p;
    MonData {
        cpu: std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| p::parse_cpu(&s)),
        mem: std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| p::parse_mem(&s)),
        gpus: p::gpus(),
        disks: p::disks(),
    }
}

fn push_monitor(b: &Backend, prev: &mut Option<(u64, u64)>, d: MonData) {
    use hyprsimple_monitor::probe as p;
    let rows = |v: Vec<MeterRow>| ModelRc::new(VecModel::from(v));
    let pct = (*prev).zip(d.cpu).map(|(a, c)| p::cpu_percent(a, c));
    *prev = d.cpu;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    b.set_mon_cpu(rows(vec![meter(
        "Utilisation",
        format!("{threads} threads"),
        pct.unwrap_or(0) as f32,
        pct.is_some(),
    )]));
    b.set_mon_mem(rows(
        d.mem
            .map(|(used, total)| {
                meter(
                    "RAM",
                    format!("{} / {}", p::human(used * 1024), p::human(total * 1024)),
                    (used * 100 / total.max(1)) as f32,
                    true,
                )
            })
            .into_iter()
            .collect(),
    ));
    b.set_mon_gpus(rows(
        d.gpus
            .into_iter()
            .map(|g| {
                let detail = g.detail();
                meter(
                    &g.name,
                    detail,
                    g.usage.unwrap_or(0) as f32,
                    g.usage.is_some(),
                )
            })
            .collect(),
    ));
    b.set_mon_disks(rows(
        d.disks
            .into_iter()
            .map(|d| {
                meter(
                    &d.mount,
                    format!("{} / {}", p::human(d.used), p::human(d.total)),
                    (d.used * 100 / d.total.max(1)) as f32,
                    true,
                )
            })
            .collect(),
    ));
}

fn push_cursors(b: &Backend, d: &Draft) {
    let current = d.get("hyprland.cursor_theme").to_string();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let mut rows = vec![CursorRow {
        active: current.is_empty(),
        id: ss(""),
        name: ss("Thème du système (ne rien imposer)"),
        has_preview: false,
        preview: Default::default(),
    }];
    for t in crate::cursor::list(&crate::cursor::default_dirs(&home)) {
        let image = std::fs::read(&t.pointer)
            .ok()
            .and_then(|bytes| crate::cursor::parse_xcursor(&bytes, 32))
            .map(|p| {
                let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(p.width, p.height);
                buf.make_mut_bytes().copy_from_slice(&p.rgba);
                slint::Image::from_rgba8_premultiplied(buf)
            });
        rows.push(CursorRow {
            active: t.id == current,
            id: ss(&t.id),
            name: ss(&t.name),
            has_preview: image.is_some(),
            preview: image.unwrap_or_default(),
        });
    }
    b.set_cursor_themes(ModelRc::new(VecModel::from(rows)));
}

fn push_boot(b: &Backend) {
    use crate::boot;
    let conf = std::fs::read_to_string(boot::PLYMOUTH_CONF).unwrap_or_default();
    let current = boot::current_theme(&conf).unwrap_or_default();
    let rows: Vec<BootTheme> = boot::list_plymouth(std::path::Path::new(boot::PLYMOUTH_DIR))
        .into_iter()
        .map(|t| {
            let (r, g, bl) = t.background.unwrap_or((24, 24, 32));
            let preview = t
                .preview
                .as_deref()
                .and_then(|p| slint::Image::load_from_path(p).ok());
            BootTheme {
                active: t.id == current,
                id: ss(&t.id),
                name: ss(&t.name),
                description: ss(&t.description),
                module: ss(&t.module),
                bg: Color::from_rgb_u8(r, g, bl),
                has_preview: preview.is_some(),
                preview: preview.unwrap_or_default(),
            }
        })
        .collect();
    b.set_boot_themes(ModelRc::new(VecModel::from(rows)));
    b.set_plymouth_status(ss(&boot::plymouth_text(&boot::plymouth_state())));
    b.set_keyring_note(ss(boot::secrets_text(boot::secrets_state())));
    b.set_keyring_enabled(!boot::secrets_disabled_at(&boot::secrets_override_path()));
    let login = login::login_state();
    b.set_login_status(ss(&login::login_text(&login)));
    let sessions: Vec<SessionRow> = login::sessions(&login)
        .into_iter()
        .map(|s| SessionRow {
            name: ss(&s.name),
            comment: ss(&s.comment),
            exec: ss(&s.exec),
            kind: ss(s.kind),
        })
        .collect();
    b.set_sessions(ModelRc::new(VecModel::from(sessions)));
}

fn toast(b: &Backend, ok: bool, msg: &str) {
    b.set_toast_ok(ok);
    b.set_toast(ss(msg));
}

fn page_label(c: Comp) -> &'static str {
    match c {
        Comp::Wallpaper => "Fond d'écran",
        Comp::Theme => "Thème",
        Comp::Bar => "Barre",
        Comp::Hyprland => "Réglages Hyprland",
        Comp::Core => "Réglages généraux",
    }
}

fn refresh_status(b: &Backend, st: &State) {
    let row = |l: &str, v: String| StatusRow {
        label: ss(l),
        value: ss(&v),
    };
    let yn = |v: bool| if v { "oui" } else { "non" }.to_string();
    let rows = match st.env.status() {
        Some(s) => {
            b.set_core_running(true);
            let mut r = vec![
                row("Version de l'API", s.api.to_string()),
                row(
                    "Profil",
                    if s.profile.is_empty() {
                        "principal".into()
                    } else {
                        s.profile
                    },
                ),
                row("Hyprland détecté", yn(s.hyprland)),
                row("Fond d'écran actif", yn(s.wallpaper_running)),
                row("Plein écran", yn(s.fullscreen)),
            ];
            if s.widgets.is_empty() {
                r.push(row("Widgets", "aucun".into()));
            }
            for w in s.widgets {
                r.push(row(&format!("Widget {}", w.name), w.text));
            }
            r
        }
        None => {
            b.set_core_running(false);
            vec![]
        }
    };
    b.set_status_rows(ModelRc::new(VecModel::from(rows)));
}

fn new_row(list: &str) -> Option<Vec<String>> {
    Some(match list {
        "binds" => vec!["SUPER".into(), "".into(), "exec".into(), "".into()],
        "monitors" => vec![
            "".into(),
            "max".into(),
            "auto".into(),
            "1".into(),
            "false".into(),
        ],
        "outputs" => vec![
            "".into(),
            "".into(),
            "30".into(),
            "auto".into(),
            "fill".into(),
        ],
        _ => return None,
    })
}

fn to_arr<const N: usize>(v: Vec<String>) -> [String; N] {
    std::array::from_fn(|i| v.get(i).cloned().unwrap_or_default())
}

pub struct Args {
    pub page: i32,
    pub scheme: Option<String>,
}

pub fn parse_args(args: &[String]) -> Args {
    let mut a = Args {
        page: 0,
        scheme: None,
    };
    let mut it = args.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--page" => a.page = it.next().and_then(|v| v.parse().ok()).unwrap_or(0),
            "--scheme" => a.scheme = it.next().cloned(),
            _ => {}
        }
    }
    a.page = a.page.clamp(0, 13);
    a
}

pub fn run(args: Args, env: Env) -> Result<(), slint::PlatformError> {
    let loaded = store::load(&env.root);
    let session = Session::new(
        &loaded.wallpaper,
        &loaded.theme,
        &loaded.bar,
        &loaded.hyprland,
        &loaded.core,
    );
    let _ = protocols::themes::seed(); // thèmes du paquet → chez l'utilisateur (supprimables)
    let skin = args.scheme.is_none();
    let state: Shared = Rc::new(RefCell::new(State { session, env, skin }));

    let ui = App::new()?;
    {
        let b = ui.global::<Backend>();
        b.set_kinds(strs(&KINDS));
        b.set_fits(strs(&FITS));
        b.set_positions(strs(&POSITIONS));
        b.set_layouts(strs(&LAYOUTS));
        b.set_app_schemes(strs(&["auto", "dark", "light"]));
        b.set_lid_actions(strs(&LID_ACTIONS));
        b.set_actions(strs(&ACTIONS));
        b.set_widget_styles(strs(&WIDGET_STYLES));
        b.set_widget_labels(strs(&WIDGET_LABELS));
        b.set_lock_layouts(strs(&LOCK_LAYOUTS));
        b.set_warning(ss(&loaded.warnings.join("\n")));
        push_all(&b, &state.borrow());
        refresh_status(&b, &state.borrow());
        push_boot(&b);
        push_cursors(&b, &state.borrow().session.draft);
    }
    ui.set_page(args.page);
    match args.scheme.as_deref() {
        Some("dark") => ui
            .global::<Palette>()
            .set_color_scheme(slint::language::ColorScheme::Dark),
        Some("light") => ui
            .global::<Palette>()
            .set_color_scheme(slint::language::ColorScheme::Light),
        _ => apply_skin(&ui, &loaded.theme),
    }

    let b = ui.global::<Backend>();

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_edit(move |key, value| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        if st.session.draft.set(&key, &value) {
            ui.global::<Backend>().set_toast(ss(""));
            push_flags(&ui.global::<Backend>(), &st);
            if key.starts_with("bar.") {
                push_catalog(&ui.global::<Backend>(), &st.session.draft);
            }
            if key == "hyprland.cursor_theme" {
                push_cursors(&ui.global::<Backend>(), &st.session.draft);
            }
        }
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_bar_place(move |id, zone| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.session.draft.bar_place(&id, &zone);
        }
        refresh_bar_later(w.clone(), s.clone());
    });
    let (w, s) = (ui.as_weak(), state.clone());
    b.on_ws_name(move |n, name| {
        let Some(ui) = w.upgrade() else { return };
        let Ok(mut st) = s.try_borrow_mut() else {
            return;
        };
        st.session.draft.set_ws_name(n as u32, &name);
        push_flags(&ui.global::<Backend>(), &st);
    });
    let (w, s) = (ui.as_weak(), state.clone());
    b.on_bar_move(move |id, delta| {
        if let Ok(mut st) = s.try_borrow_mut() {
            st.session.draft.bar_move(&id, delta);
        }
        refresh_bar_later(w.clone(), s.clone());
    });

    STATE.with(|c| *c.borrow_mut() = Some(state.clone()));
    let w = ui.as_weak();
    b.on_browse(move |target, idx| {
        let (w, target) = (w.clone(), target.to_string());
        // Le dialogue bloque : un fil dédié, le résultat revient par la boucle d'événements.
        std::thread::spawn(move || {
            let res = crate::picker::pick();
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                let b = ui.global::<Backend>();
                let path = match res {
                    Ok(Some(p)) => p,
                    Ok(None) => return,
                    Err(e) => return toast(&b, false, &e),
                };
                let Some(state) = STATE.with(|c| c.borrow().clone()) else {
                    return;
                };
                let mut st = state.borrow_mut();
                let d = &mut st.session.draft;
                let done = if target == "wallpaper.path" {
                    d.set("wallpaper.path", &path)
                } else if target == "outputs" {
                    match d.outputs.get_mut(idx as usize).and_then(|r| r.get_mut(1)) {
                        Some(c) => {
                            *c = path;
                            true
                        }
                        None => false,
                    }
                } else {
                    false
                };
                if done {
                    b.set_toast(ss(""));
                    push_all(&b, &st);
                }
            });
        });
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_row_edit(move |list, idx, col, value| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let (i, c) = (idx as usize, col as usize);
        let d = &mut st.session.draft;
        let cell = match list.as_str() {
            "binds" => d.binds.get_mut(i).and_then(|r| r.get_mut(c)),
            "monitors" => d.monitors.get_mut(i).and_then(|r| r.get_mut(c)),
            "outputs" => d.outputs.get_mut(i).and_then(|r| r.get_mut(c)),
            _ => None,
        };
        if let Some(cell) = cell {
            *cell = value.to_string();
            ui.global::<Backend>().set_toast(ss(""));
            push_flags(&ui.global::<Backend>(), &st);
        }
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_monitors_best(move || {
        let Some(ui) = w.upgrade() else { return };
        let b = ui.global::<Backend>();
        let found = crate::modes::detect();
        if found.is_empty() {
            toast(
                &b,
                false,
                "Aucun écran lu : Hyprland ne répond pas à hyprctl.",
            );
            return;
        }
        let mut st = s.borrow_mut();
        let d = &mut st.session.draft;
        let mut changed = Vec::new();
        for m in &found {
            // Ligne existante du même nom : on ne change que le mode (position, échelle gardées).
            if let Some(r) = d.monitors.iter_mut().find(|r| r[0] == m.name) {
                r[1] = m.best.clone();
            } else {
                // Nouvelle ligne : échelle et position actuelles pour ne rien bouger d'autre.
                d.monitors.push([
                    m.name.clone(),
                    m.best.clone(),
                    "auto".into(),
                    format!("{}", m.scale),
                    "false".into(),
                ]);
            }
            changed.push(format!("{} : {} → {}", m.name, m.current, m.best));
        }
        push_rows(&b, &st.session.draft);
        push_flags(&b, &st);
        toast(
            &b,
            true,
            &format!("{} — clique sur « Appliquer ».", changed.join(" ; ")),
        );
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_row_add(move |list| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let Some(r) = new_row(&list) else { return };
        let d = &mut st.session.draft;
        match list.as_str() {
            "binds" => d.binds.push(to_arr(r)),
            "monitors" => d.monitors.push(to_arr(r)),
            _ => d.outputs.push(to_arr(r)),
        }
        let b = ui.global::<Backend>();
        push_rows(&b, &st.session.draft);
        push_flags(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_row_remove(move |list, idx| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let i = idx as usize;
        let d = &mut st.session.draft;
        match list.as_str() {
            "binds" if i < d.binds.len() => drop(d.binds.remove(i)),
            "monitors" if i < d.monitors.len() => drop(d.monitors.remove(i)),
            "outputs" if i < d.outputs.len() => drop(d.outputs.remove(i)),
            _ => return,
        }
        let b = ui.global::<Backend>();
        push_rows(&b, &st.session.draft);
        push_flags(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_apply(move |idx| {
        let Some(ui) = w.upgrade() else { return };
        let Some(&comp) = Comp::ALL.get(idx as usize) else {
            return;
        };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        let res = st
            .session
            .toml(comp)
            .and_then(|t| st.env.apply(&st.session.profile, comp, &t));
        match res {
            Ok(via) => {
                st.session.mark_applied(comp);
                // Le fichier écrit pointe vers la copie : le champ affiche ce qui est réellement lu.
                if comp == Comp::Wallpaper {
                    let l = store::load_as(&st.env.root, Some(&st.session.profile));
                    let fresh = Session::new(&l.wallpaper, &l.theme, &l.bar, &l.hyprland, &l.core);
                    st.session.revert_component(comp, &fresh);
                    push_all(&b, &st);
                }
                if comp == Comp::Theme && st.skin {
                    if let Ok(t) = st.session.draft.build_theme() {
                        apply_skin(&ui, &t);
                    }
                }
                toast(
                    &b,
                    true,
                    &format!("{} : {}.", page_label(comp), via.label()),
                );
            }
            Err(e) => toast(
                &b,
                false,
                &format!("{} non appliqué : {e}", page_label(comp)),
            ),
        }
        push_flags(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_revert(move |idx| {
        let Some(ui) = w.upgrade() else { return };
        let Some(&comp) = Comp::ALL.get(idx as usize) else {
            return;
        };
        let mut st = s.borrow_mut();
        let l = store::load_as(&st.env.root, Some(&st.session.profile));
        let fresh = Session::new(&l.wallpaper, &l.theme, &l.bar, &l.hyprland, &l.core);
        st.session.revert_component(comp, &fresh);
        let b = ui.global::<Backend>();
        push_all(&b, &st);
        toast(
            &b,
            true,
            &format!("{} : modifications annulées.", page_label(comp)),
        );
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_profile_create(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let st = s.borrow();
        let b = ui.global::<Backend>();
        match store::create_profile(&st.env.root, &name) {
            Ok(()) => toast(&b, true, &format!("Profil « {name} » créé.")),
            Err(e) => toast(&b, false, &e),
        }
        push_profiles(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_profile_duplicate(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let st = s.borrow();
        let b = ui.global::<Backend>();
        match store::duplicate_profile(&st.env.root, &st.session.profile, &name) {
            Ok(()) => toast(
                &b,
                true,
                &format!("Profil « {name} » créé à partir de l'actif."),
            ),
            Err(e) => toast(&b, false, &e),
        }
        push_profiles(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_profile_activate(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        let res = st
            .session
            .draft
            .build_core(&name)
            .and_then(|c| protocols::config::Component::render(&c))
            .and_then(|t| st.env.activate_profile(&name, &t));
        match res {
            Ok(via) => {
                let l = store::load_as(&st.env.root, Some(&name));
                st.session = Session::new(&l.wallpaper, &l.theme, &l.bar, &l.hyprland, &l.core);
                b.set_warning(ss(&l.warnings.join("\n")));
                push_all(&b, &st);
                let n = if name.is_empty() {
                    "principal".to_string()
                } else {
                    name.to_string()
                };
                toast(
                    &b,
                    true,
                    &format!("Profil « {n} » activé ({}).", via.label()),
                );
            }
            Err(e) => toast(&b, false, &format!("Profil non activé : {e}")),
        }
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_theme_use(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        match protocols::themes::read(&name) {
            Ok(t) => {
                st.session.draft.set_theme(&t);
                // Un pack peut apporter son fond d'écran : il suit le thème à « Appliquer ».
                if let Some(w) = protocols::themes::pack_wallpaper(&name) {
                    st.session
                        .draft
                        .set("wallpaper.path", &w.display().to_string());
                }
                push_all(&b, &st);
                toast(
                    &b,
                    true,
                    &format!("Aperçu de « {name} » : « Appliquer » l'active partout."),
                );
            }
            Err(e) => toast(&b, false, &e),
        }
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_theme_delete(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let st = s.borrow();
        let b = ui.global::<Backend>();
        match protocols::themes::remove(&name) {
            Ok(()) => toast(&b, true, &format!("Thème « {name} » supprimé.")),
            Err(e) => toast(&b, false, &e),
        }
        push_themes(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_theme_save(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let st = s.borrow();
        let b = ui.global::<Backend>();
        match st
            .session
            .draft
            .build_theme()
            .and_then(|t| protocols::themes::save(name.trim(), &t))
        {
            Ok(()) => toast(&b, true, &format!("Thème « {} » enregistré.", name.trim())),
            Err(e) => toast(&b, false, &e),
        }
        push_themes(&b, &st);
    });

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_theme_import(move |path| {
        let Some(ui) = w.upgrade() else { return };
        let st = s.borrow();
        let b = ui.global::<Backend>();
        match protocols::themes::import(std::path::Path::new(path.trim())) {
            Ok(name) => toast(
                &b,
                true,
                &format!("Thème « {name} » importé : « Utiliser » pour l'essayer."),
            ),
            Err(e) => toast(&b, false, &e),
        }
        push_themes(&b, &st);
    });

    let w = ui.as_weak();
    let prev_cpu = std::sync::Arc::new(std::sync::Mutex::new(None));
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    b.on_monitor_refresh(move || {
        use std::sync::atomic::Ordering::AcqRel;
        // Pas de relevé en double : on saute si le précédent n'est pas fini.
        if busy
            .compare_exchange(false, true, AcqRel, std::sync::atomic::Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let (w, prev, busy) = (w.clone(), prev_cpu.clone(), busy.clone());
        std::thread::spawn(move || {
            let data = sample_monitor();
            let _ = w.upgrade_in_event_loop(move |ui| {
                let mut p = prev.lock().unwrap_or_else(|e| e.into_inner());
                push_monitor(&ui.global::<Backend>(), &mut p, data);
            });
            busy.store(false, std::sync::atomic::Ordering::Release);
        });
    });
    let w = ui.as_weak();
    b.on_boot_refresh(move || {
        if let Some(ui) = w.upgrade() {
            push_boot(&ui.global::<Backend>());
        }
    });
    let w = ui.as_weak();
    b.on_boot_set(move |id| {
        let Some(ui) = w.upgrade() else { return };
        let b = ui.global::<Backend>();
        if b.get_plymouth_busy() {
            return;
        }
        b.set_plymouth_busy(true);
        let id = id.to_string();
        let w = w.clone();
        // Fil séparé : la fenêtre de mot de passe et la reconstruction ne doivent pas figer les réglages.
        std::thread::spawn(move || {
            let r = crate::boot::choose_plymouth(&id);
            let _ = w.upgrade_in_event_loop(move |ui| {
                let b = ui.global::<Backend>();
                b.set_plymouth_busy(false);
                match r {
                    Ok(true) => toast(&b, true, "Thème choisi et initramfs reconstruit. Il sera visible au prochain démarrage."),
                    Ok(false) => toast(&b, true, "Thème choisi. Clique sur « Activer Plymouth » pour finir la mise en place."),
                    Err(e) => toast(&b, false, &format!("Plymouth : {e}")),
                }
                push_boot(&b);
            });
        });
    });

    let w = ui.as_weak();
    b.on_plymouth_enable(move || {
        let Some(ui) = w.upgrade() else { return };
        let b = ui.global::<Backend>();
        if b.get_plymouth_busy() {
            return;
        }
        b.set_plymouth_busy(true);
        // Thème à activer : le thème par défaut actuel, sinon celui de Hyprsimple.
        let theme = crate::boot::plymouth_state().theme.unwrap_or_else(|| "hyprsimple".into());
        let w = w.clone();
        // Fil séparé : la reconstruction de l'initramfs dure environ une minute.
        std::thread::spawn(move || {
            let r = crate::boot::enable_plymouth(&theme);
            let _ = w.upgrade_in_event_loop(move |ui| {
                let b = ui.global::<Backend>();
                b.set_plymouth_busy(false);
                match r {
                    Ok(()) => toast(&b, true, "Plymouth activé côté initramfs. Vérifie « splash » dans le noyau, puis redémarre."),
                    Err(e) => toast(&b, false, &format!("Plymouth : {e}")),
                }
                push_boot(&b);
            });
        });
    });

    let w = ui.as_weak();
    b.on_keyring_set(move |on| {
        let Some(ui) = w.upgrade() else { return };
        let b = ui.global::<Backend>();
        match crate::boot::set_secrets_enabled_at(&crate::boot::secrets_override_path(), on) {
            Ok(()) => toast(
                &b,
                true,
                if on {
                    "Trousseau activé (à la prochaine connexion)."
                } else {
                    "Trousseau désactivé (à la prochaine connexion)."
                },
            ),
            Err(e) => toast(&b, false, &e),
        }
        // Relit l'état réel : la bascule revient en arrière si l'écriture a échoué.
        push_boot(&b);
    });

    let (w, s) = (ui.as_weak(), state);
    b.on_refresh_status(move || {
        if let Some(ui) = w.upgrade() {
            refresh_status(&ui.global::<Backend>(), &s.borrow());
        }
    });

    ui.run()
}

#[cfg(test)]
mod preview_tests {
    use super::*;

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

    #[test]
    fn preview_ignores_other_selectors_and_missing_css() {
        // `.item.focused` n'est pas `.item` ; rien n'est inventé sans règle.
        let css = ".workspaces .item.focused { letter-spacing: 9px; }";
        assert_eq!(spacing_px(css, ".workspaces .item"), 0.0);
        assert_eq!(css_decl("", "#bar .label", "letter-spacing"), None);
    }
}
