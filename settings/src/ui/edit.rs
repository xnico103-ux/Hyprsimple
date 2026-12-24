//! Saisie dans le brouillon : champs, barre, lignes de tableaux, sélecteur de fichier.

use super::*;

pub(super) fn new_row(list: &str) -> Option<Vec<String>> {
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

pub(super) fn to_arr<const N: usize>(v: Vec<String>) -> [String; N] {
    std::array::from_fn(|i| v.get(i).cloned().unwrap_or_default())
}

pub(super) fn bind(ui: &App, state: &Shared) {
    let b = ui.global::<Backend>();

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_edit(move |key, value| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let value = if labels::CHOICE_FIELDS.contains(&key.as_str()) {
            labels::id(&value)
        } else {
            value.as_str()
        };
        if st.session.draft.set(&key, value) {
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
            // Seule la colonne « Action » des raccourcis est une liste déroulante.
            *cell = if list.as_str() == "binds" && c == 2 {
                labels::id(&value).to_string()
            } else {
                value.to_string()
            };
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
}
