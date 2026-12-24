//! Recopie l'état dans l'interface (listes, drapeaux, message).

use super::*;

pub(super) fn push_themes(b: &Backend, st: &State) {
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

pub(super) fn push_rows(b: &Backend, d: &Draft) {
    b.set_binds(ModelRc::new(VecModel::from(
        d.binds
            .iter()
            .map(|r| BindRow {
                mods: ss(&r[0]),
                key: ss(&r[1]),
                action: ss(labels::label(&r[2])),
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
pub(super) fn push_flags(b: &Backend, st: &State) {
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

pub(super) fn push_profiles(b: &Backend, st: &State) {
    let names: Vec<SharedString> = store::list_profiles(&st.env.root)
        .iter()
        .map(|n| ss(n))
        .collect();
    b.set_profiles(ModelRc::new(VecModel::from(names)));
    b.set_active_profile(ss(&st.session.profile));
}

pub(super) fn bar_title(id: &str) -> String {
    crate::model::CATALOG
        .iter()
        .find(|(i, _, _)| *i == id)
        .map_or_else(|| id.to_string(), |(_, t, _)| (*t).to_string())
}

pub(super) fn push_bar_rows(b: &Backend, d: &Draft) {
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

pub(super) fn push_catalog(b: &Backend, d: &Draft) {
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
pub(super) fn refresh_bar_later(w: slint::Weak<App>, s: Rc<RefCell<State>>) {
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

pub(super) fn push_ws_rows(b: &Backend, d: &Draft) {
    let rows: Vec<WsRow> = (1..=9)
        .map(|n| WsRow {
            n,
            name: ss(&d.ws_name(n as u32)),
        })
        .collect();
    b.set_ws_rows(ModelRc::new(VecModel::from(rows)));
}

pub(super) fn push_all(b: &Backend, st: &State) {
    push_ws_rows(b, &st.session.draft);
    push_catalog(b, &st.session.draft);
    b.set_form(form_from(&st.session.draft));
    push_rows(b, &st.session.draft);
    push_flags(b, st);
    push_profiles(b, st);
    push_themes(b, st);
}

pub(super) fn push_cursors(b: &Backend, d: &Draft) {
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

pub(super) fn toast(b: &Backend, ok: bool, msg: &str) {
    b.set_toast_ok(ok);
    b.set_toast(ss(msg));
}

pub(super) fn page_label(c: Comp) -> &'static str {
    match c {
        Comp::Wallpaper => "Fond d'écran",
        Comp::Theme => "Thème",
        Comp::Bar => "Barre",
        Comp::Hyprland => "Réglages Hyprland",
        Comp::Core => "Réglages généraux",
    }
}

pub(super) fn refresh_status(b: &Backend, st: &State) {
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
