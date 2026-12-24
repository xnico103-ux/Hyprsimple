//! Page « Profils ».

use super::*;

pub(super) fn bind(ui: &App, state: &Shared) {
    let b = ui.global::<Backend>();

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
                st.pack_wallpaper = None;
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
}
