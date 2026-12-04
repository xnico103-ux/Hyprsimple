//! Colle entre l'interface Slint et le modèle. Aucune logique métier ici.
use crate::model::{Comp, Draft, Session, ACTIONS, FITS, KINDS, LAYOUTS, POSITIONS};
use crate::service::Env;
use crate::store;
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

struct State {
    session: Session,
    env: Env,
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
        bar_enabled: b("bar.enabled"),
        bar_position: g("bar.position"),
        bar_height: g("bar.height"),
        bar_left: g("bar.left"),
        bar_center: g("bar.center"),
        bar_right: g("bar.right"),
        hy_anim: b("hyprland.animations_enabled"),
        hy_speed: g("hyprland.animations_speed"),
        hy_layout: g("hyprland.layout"),
        hy_floating: d.get("hyprland.window_mode") == "floating",
        hy_terminal: g("hyprland.terminal"),
        hy_launcher: g("hyprland.launcher"),
        co_backups: g("core.backups_kept"),
        co_widgets: g("core.widgets"),
    }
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
    }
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

fn push_all(b: &Backend, st: &State) {
    b.set_form(form_from(&st.session.draft));
    push_rows(b, &st.session.draft);
    push_flags(b, st);
    push_profiles(b, st);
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
            "preferred".into(),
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
    a.page = a.page.clamp(0, 7);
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
    let state: Shared = Rc::new(RefCell::new(State { session, env }));

    let ui = App::new()?;
    {
        let b = ui.global::<Backend>();
        b.set_kinds(strs(&KINDS));
        b.set_fits(strs(&FITS));
        b.set_positions(strs(&POSITIONS));
        b.set_layouts(strs(&LAYOUTS));
        b.set_actions(strs(&ACTIONS));
        b.set_warning(ss(&loaded.warnings.join("\n")));
        push_all(&b, &state.borrow());
        refresh_status(&b, &state.borrow());
    }
    ui.set_page(args.page);
    match args.scheme.as_deref() {
        Some("dark") => ui
            .global::<Palette>()
            .set_color_scheme(slint::language::ColorScheme::Dark),
        Some("light") => ui
            .global::<Palette>()
            .set_color_scheme(slint::language::ColorScheme::Light),
        _ => {}
    }

    let b = ui.global::<Backend>();

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_edit(move |key, value| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        if st.session.draft.set(&key, &value) {
            ui.global::<Backend>().set_toast(ss(""));
            push_flags(&ui.global::<Backend>(), &st);
        }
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

    let (w, s) = (ui.as_weak(), state);
    b.on_refresh_status(move || {
        if let Some(ui) = w.upgrade() {
            refresh_status(&ui.global::<Backend>(), &s.borrow());
        }
    });

    ui.run()
}
