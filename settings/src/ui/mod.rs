//! Colle entre l'interface Slint et le modèle. Aucune logique métier ici.
use crate::labels;
use crate::login;
use crate::model::{
    Comp, Draft, Session, ACTIONS, FITS, KINDS, LAYOUTS, LID_ACTIONS, LOCK_LAYOUTS, PANEL_STYLES,
    POSITIONS, WIDGET_LABELS, WIDGET_STYLES,
};
use crate::service::Env;
use crate::store;
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

slint::include_modules!();

mod apply;
mod edit;
mod form;
mod monitor;
mod preview;
mod profiles;
mod push;
mod state;
mod system;
mod themes;
mod wallpaper;
use form::*;
use preview::{opaque, preview_from, skin_from};
use push::*;
use state::*;
use system::push_boot;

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
    let state: Shared = Rc::new(RefCell::new(State {
        session,
        env,
        skin,
        pack_wallpaper: None,
    }));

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
        b.set_vrr_modes(strs(&crate::model::VRR_MODES));
        b.set_widget_styles(strs(&WIDGET_STYLES));
        b.set_widget_labels(strs(&WIDGET_LABELS));
        b.set_panel_styles(strs(&PANEL_STYLES));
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

    edit::bind(&ui, &state);
    apply::bind(&ui, &state);
    profiles::bind(&ui, &state);
    themes::bind(&ui, &state);
    monitor::bind(&ui);
    wallpaper::bind(&ui);
    system::bind(&ui, &state);

    ui.run()
}
