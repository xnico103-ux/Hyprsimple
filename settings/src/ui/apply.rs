//! Boutons « Appliquer », « Annuler » et « Précédent ».

use super::*;

pub(super) fn bind(ui: &App, state: &Shared) {
    let b = ui.global::<Backend>();

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_apply(move |idx| {
        let Some(ui) = w.upgrade() else { return };
        let Some(&comp) = Comp::ALL.get(idx as usize) else {
            return;
        };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        // « Appliquer » sur la page Thème emporte aussi le fond du pack choisi.
        let with_wallpaper = comp == Comp::Theme && st.has_pack_wallpaper();
        let res = st.apply(comp).and_then(|via| {
            if with_wallpaper {
                st.apply(Comp::Wallpaper)
                    .map_err(|e| format!("thème appliqué, mais pas son fond d'écran : {e}"))?;
                st.pack_wallpaper = None;
            }
            Ok(via)
        });
        match res {
            Ok(via) => {
                if comp == Comp::Wallpaper || with_wallpaper {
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
    b.on_rollback(move |comp| {
        let Some(ui) = w.upgrade() else { return };
        let Some(&comp) = Comp::ALL.get(comp as usize) else {
            return;
        };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        match st.env.rollback(comp) {
            Ok(()) => {
                st.reload(comp);
                push_all(&b, &st);
                if comp == Comp::Theme && st.skin {
                    if let Ok(t) = st.session.draft.build_theme() {
                        apply_skin(&ui, &t);
                    }
                }
                toast(
                    &b,
                    true,
                    &format!(
                        "{} : réglage précédent rétabli. Reclique pour revenir.",
                        page_label(comp)
                    ),
                );
            }
            Err(e) => toast(&b, false, &format!("{} inchangé : {e}", page_label(comp))),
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
}
