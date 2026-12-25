//! Panneau rapide (Wi-Fi, Bluetooth, volume, luminosité) et menu de session.
//! Fenêtre Slint habillée par le thème : la forme vient du thème
//! (`panel_style`). Pas de processus de fond : elle lit l'état à l'ouverture et s'arrête à la
//! fermeture. `hyprsimple-panel lock|logout|suspend|reboot|poweroff` exécute directement l'action.
mod handlers;
mod layer;
mod live;
mod skin;
mod state;
mod touch;

use hyprsimple_panel::*;
use protocols::config::{Component, ThemeCfg};
use skin::skin;
use slint::{ComponentHandle, ModelRc, VecModel};
use state::refresh;

slint::include_modules!();

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: hyprsimple-panel [lock|suspend|logout|reboot|poweroff]");
        println!("  sans argument : ouvre le panneau rapide et le menu de session");
        return;
    }
    if let Some(a) = args.first() {
        if let Err(e) = run_session(a) {
            eprintln!("hyprsimple-panel: {e}");
            std::process::exit(1);
        }
        return;
    }
    let _lock = match protocols::single_instance("panel") {
        Ok(Some(l)) => Some(l),
        Ok(None) => return,
        Err(_) => None,
    };
    let theme = ThemeCfg::load().unwrap_or_default();
    let bar = protocols::config::BarCfg::load().unwrap_or_default();
    let shared = layer::install(placement(&bar, theme.bar_margin)).unwrap_or_else(|e| {
        eprintln!("hyprsimple-panel: {e}");
        std::process::exit(1);
    });
    let ui = Panel::new().unwrap_or_else(|e| {
        eprintln!("hyprsimple-panel: {e}");
        std::process::exit(1);
    });
    {
        let w = ui.as_weak();
        shared.set_size_fn(move || {
            w.upgrade()
                .map_or((400.0, 300.0), |u| (u.get_want_w(), u.get_want_h()))
        });
    }
    ui.set_skin(skin(&theme));
    // Raccourcis d'applications d'abord, puis actions de session (les destructrices en dernier).
    let acts = LAUNCH
        .iter()
        .map(|(id, title, _)| Act {
            id: (*id).into(),
            title: (*title).into(),
            danger: false,
        })
        .chain(SESSION.iter().map(|(id, title, danger)| Act {
            id: (*id).into(),
            title: (*title).into(),
            danger: *danger,
        }))
        .collect::<Vec<_>>();
    ui.set_acts(ModelRc::new(VecModel::from(acts)));
    refresh(ui.as_weak());
    handlers::radios(&ui);
    handlers::sliders(&ui);
    handlers::lists(&ui);
    handlers::session(&ui);
    let _live = live::follow(&ui);
    ui.on_dismiss(|| {
        let _ = slint::quit_event_loop();
    });
    if let Err(e) = ui.run() {
        eprintln!("hyprsimple-panel: {e}");
    }
}
