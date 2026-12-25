//! Réactions aux gestes de l'utilisateur. Les commandes système partent dans des fils à part :
//! l'interface ne se bloque jamais.
use crate::state::{load_devices, next_generation, refresh, toggle, REFRESH_GEN};
use crate::touch::touched;
use crate::{Dev, Panel, Tile};
use hyprsimple_panel::devices;
use hyprsimple_panel::*;
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;

/// Fil qui exécute `f` avec la dernière valeur reçue (les valeurs intermédiaires sont ignorées).
fn latest_value_worker(f: impl Fn(u32) + Send + 'static) -> std::sync::mpsc::Sender<u32> {
    let (tx, rx) = std::sync::mpsc::channel::<u32>();
    std::thread::spawn(move || {
        while let Ok(mut v) = rx.recv() {
            while let Ok(n) = rx.try_recv() {
                v = n;
            }
            f(v);
        }
    });
    tx
}

/// Tuiles : bascule d'une radio ou du son.
pub(crate) fn radios(ui: &Panel) {
    let w = ui.as_weak();
    ui.on_toggle(move |id| {
        let Some(ui) = w.upgrade() else { return };
        let tiles: Vec<Tile> = ui.get_tiles().iter().collect();
        // Retour visuel immédiat ; l'état réel est relu une fois la commande terminée.
        let model = ui.get_tiles();
        for i in 0..model.row_count() {
            if let Some(mut t) = model.row_data(i).filter(|t| t.id == id) {
                t.on = !t.on;
                t.list = t.on && matches!(id.as_str(), "wifi" | "bluetooth");
                t.sub = match (id.as_str(), t.on) {
                    ("ethernet", true) => "Connexion…",
                    ("ethernet", false) => "Déconnexion…",
                    (_, true) => "Activé",
                    (_, false) => "Désactivé",
                }
                .into();
                model.set_row_data(i, t);
            }
        }
        // Une radio éteinte n'a plus de liste à montrer.
        if ui.get_list_kind() == id {
            ui.set_list_kind("".into());
            ui.set_pw_ssid("".into());
        }
        // Toute lecture déjà en cours date d'avant ce clic : son résultat annulerait l'effet.
        next_generation(&REFRESH_GEN);
        let w = ui.as_weak();
        let id = id.to_string();
        std::thread::spawn(move || {
            let r = toggle(&id, &tiles);
            let _ = slint::invoke_from_event_loop({
                let w = w.clone();
                move || {
                    if let (Err(e), Some(ui)) = (r, w.upgrade()) {
                        ui.set_message(e.into());
                    }
                }
            });
            refresh(w);
        });
    });
}

/// Curseurs de volume et de luminosité.
pub(crate) fn sliders(ui: &Panel) {
    // Le curseur suit la souris tout de suite (propriété mise à jour ici) ; la commande système
    // part dans un fil à part, sans bloquer l'interface, et seule la dernière valeur compte.
    let vol_tx = latest_value_worker(|v| {
        run(
            "pactl",
            &["set-sink-volume", "@DEFAULT_SINK@", &format!("{v}%")],
        );
    });
    let w = ui.as_weak();
    ui.on_set_volume(move |v| {
        touched();
        let v = v.round().clamp(0.0, 100.0);
        if let Some(ui) = w.upgrade() {
            ui.set_volume(v);
        }
        let _ = vol_tx.send(v as u32);
    });
    let br_tx = latest_value_worker(|v| {
        set_brightness(v);
    });
    let w = ui.as_weak();
    ui.on_set_brightness(move |v| {
        touched();
        let v = v.round().clamp(0.0, 100.0);
        if let Some(ui) = w.upgrade() {
            ui.set_brightness(v);
        }
        let _ = br_tx.send(v as u32);
    });
}

/// Liste des réseaux Wi-Fi et des appareils Bluetooth, mot de passe compris.
pub(crate) fn lists(ui: &Panel) {
    // Liste des réseaux / appareils : lecture et connexion dans un fil à part (nmcli et
    // bluetoothctl peuvent mettre plusieurs secondes), résultat rapporté à l'interface.
    let w = ui.as_weak();
    ui.on_expand(move |kind| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_pw_ssid("".into());
        if ui.get_list_kind() == kind {
            ui.set_list_kind("".into());
            return;
        }
        ui.set_devices(ModelRc::new(VecModel::from(Vec::<Dev>::new())));
        ui.set_list_note("recherche…".into());
        ui.set_list_kind(kind.clone());
        load_devices(w.clone(), kind.to_string());
        if kind == "bluetooth" {
            // Recherche d'appareils proches pendant quelques secondes, puis liste complète.
            let (w, kind) = (w.clone(), kind.to_string());
            std::thread::spawn(move || {
                devices::discover();
                let _ = slint::invoke_from_event_loop(move || load_devices(w, kind));
            });
        }
    });
    let w = ui.as_weak();
    ui.on_connect(move |kind, id, active| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_message("".into());
        // Cliquer un autre réseau abandonne la demande de mot de passe du précédent.
        ui.set_pw_ssid("".into());
        ui.set_list_note(
            if active {
                "déconnexion…"
            } else {
                "connexion…"
            }
            .into(),
        );
        let (w, kind, id) = (w.clone(), kind.to_string(), id.to_string());
        std::thread::spawn(move || {
            let r = devices::connect(&kind, &id, active);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                match r {
                    Err(devices::Failure::Password) => {
                        ui.set_list_note("".into());
                        ui.set_pw_ssid(id.clone().into());
                    }
                    Err(devices::Failure::Other(e)) => ui.set_message(e.into()),
                    Ok(()) => {}
                }
                load_devices(ui.as_weak(), kind);
            });
        });
    });
    let w = ui.as_weak();
    ui.on_submit_password(move |ssid, password| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_pw_ssid("".into());
        ui.set_list_note("connexion…".into());
        let (w, ssid, password) = (w.clone(), ssid.to_string(), password.to_string());
        std::thread::spawn(move || {
            let r = devices::connect_wifi_password(&ssid, &password);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                if let Err(e) = r {
                    ui.set_message(e.into());
                    ui.set_pw_ssid(ssid.into());
                }
                load_devices(ui.as_weak(), "wifi".into());
            });
        });
    });
}

/// Raccourcis d'applications et actions de session.
pub(crate) fn session(ui: &Panel) {
    // Une action destructrice demande une seconde pression ; toute autre action l'annule.
    let armed = Rc::new(RefCell::new(String::new()));
    let w = ui.as_weak();
    ui.on_act(move |id| {
        let Some(ui) = w.upgrade() else { return };
        if LAUNCH.iter().any(|l| l.0 == id.as_str()) {
            armed.borrow_mut().clear();
            match launch(&id) {
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(e) => ui.set_message(e.into()),
            }
            return;
        }
        let danger = SESSION.iter().any(|s| s.0 == id.as_str() && s.2);
        let mut a = armed.borrow_mut();
        if danger && *a != id.as_str() {
            *a = id.to_string();
            ui.set_armed(id);
            return;
        }
        a.clear();
        ui.set_armed("".into());
        match run_session(&id) {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => ui.set_message(e.into()),
        }
    });
}
