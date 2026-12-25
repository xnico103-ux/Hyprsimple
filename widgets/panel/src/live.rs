//! Suivi en direct du volume et de la luminosité, seulement tant que le panneau est ouvert.
use crate::touch::{recently_touched, touched_within};
use crate::Panel;
use hyprsimple_panel::*;
use slint::{ComponentHandle, Model};
use std::time::Duration;

/// Le minuteur rendu doit rester en vie aussi longtemps que la fenêtre.
pub(crate) fn follow(ui: &Panel) -> slint::Timer {
    // Suivi en direct (seulement tant que le panneau est ouvert) : la luminosité est relue dans
    // sysfs chaque seconde, sans processus ; le volume suit les événements de l'audio.
    let timer = slint::Timer::default();
    if backlight_percent().is_some() {
        let w = ui.as_weak();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                let (Some(ui), Some(b)) = (w.upgrade(), backlight_percent()) else {
                    return;
                };
                if !recently_touched() && (ui.get_brightness() - b as f32).abs() >= 1.0 {
                    ui.set_brightness(b as f32);
                }
            },
        );
    }
    // Filet de sécurité tant que le panneau est ouvert : relecture toutes les 2 s du volume (si
    // `pactl subscribe` rate un événement) et de la luminosité d'un écran externe (DDC/CI, pas de
    // sysfs à surveiller). Un fil léger, arrêté avec le panneau ; rien ne tourne une fois fermé.
    {
        let w = ui.as_weak();
        let hw_backlight = backlight_percent().is_some();
        std::thread::spawn(move || {
            let mut tick = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                tick += 1;
                let vol = read_volume();
                // Écran externe : relu toutes les 4 s (réglage fait avec ses boutons), bus déjà connu.
                let br = if hw_backlight || !tick.is_multiple_of(2) {
                    None
                } else {
                    read_brightness()
                };
                let w = w.clone();
                if slint::invoke_from_event_loop(move || {
                    let Some(ui) = w.upgrade() else { return };
                    if recently_touched() {
                        return;
                    }
                    if let Some(v) = vol.map(|v| v as f32) {
                        if (ui.get_volume() - v).abs() >= 1.0 {
                            ui.set_volume(v);
                        }
                    }
                    // Un écran DDC/CI met ~1 s à appliquer un réglage : on lui laisse le temps.
                    if let Some(b) = br.map(|b| b as f32).filter(|_| !touched_within(2500)) {
                        if (ui.get_brightness() - b).abs() >= 1.0 {
                            ui.set_brightness(b);
                        }
                    }
                })
                .is_err()
                {
                    break;
                }
            }
        });
    }
    let w = ui.as_weak();
    watch_sink(move || {
        let vol = read_volume();
        let mute = out("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).and_then(|o| parse_mute(&o));
        let w = w.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            if let Some(v) = vol {
                if !recently_touched() {
                    ui.set_volume(v as f32);
                }
            }
            if let Some(m) = mute {
                let tiles = ui.get_tiles();
                for i in 0..tiles.row_count() {
                    if let Some(mut t) = tiles.row_data(i).filter(|t| t.id == "mute") {
                        t.on = m;
                        t.sub = (if m { "Oui" } else { "Non" }).into();
                        tiles.set_row_data(i, t);
                    }
                }
            }
        });
    });
    timer
}
