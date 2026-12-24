//! Démarrage (Plymouth, trousseau) et page « État ».

use super::*;

pub(super) fn push_boot(b: &Backend) {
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

pub(super) fn bind(ui: &App, state: &Shared) {
    let b = ui.global::<Backend>();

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

    let (w, s) = (ui.as_weak(), state.clone());
    b.on_refresh_status(move || {
        if let Some(ui) = w.upgrade() {
            refresh_status(&ui.global::<Backend>(), &s.borrow());
        }
    });
}
