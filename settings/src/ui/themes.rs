//! Galerie de thèmes : essayer, enregistrer, importer, supprimer.

use super::*;

pub(super) fn bind(ui: &App, state: &Shared) {
    let b = ui.global::<Backend>();

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_theme_use(move |name| {
        let Some(ui) = w.upgrade() else { return };
        let mut st = s.borrow_mut();
        let b = ui.global::<Backend>();
        match protocols::themes::read(&name) {
            Ok(t) => {
                st.session.draft.set_theme(&t);
                // Un pack peut apporter son fond d'écran : il suit le thème à « Appliquer ».
                let wallpaper = protocols::themes::pack_wallpaper(&name);
                st.set_pack_wallpaper(wallpaper.map(|w| w.display().to_string()));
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
}
