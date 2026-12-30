//! Page « Fond d'écran » : voyant et détail de ce que le moteur affiche réellement, à côté de
//! chaque case de fichier.

use super::*;
use protocols::config::{Kind, Source};
use protocols::{Health, ScreenMedia, WallpaperStatus};
use slint::Model;

/// Valeurs de `Light.state` (voir `common.slint`).
const OFF: i32 = 0;
const RED: i32 = 3;

fn state(health: Option<Health>) -> i32 {
    match health {
        None => OFF,
        Some(Health::Hardware) => 1,
        Some(Health::Software) => 2,
        Some(Health::Broken) => RED,
    }
}

/// Résolution, puis décodage pour une vidéo.
fn describe(s: &ScreenMedia) -> String {
    if !s.readable {
        return "Fichier illisible : fond uni à la place".into();
    }
    if s.media.health == Some(Health::Broken) {
        return "Lecture impossible : fichier abîmé ou format non géré".into();
    }
    let mut parts = Vec::new();
    if let Some((w, h)) = s.media.size {
        parts.push(format!("{w} × {h}"));
    }
    if let Some(d) = &s.media.decoder {
        let kind = if d.hardware { "matériel" } else { "logiciel" };
        parts.push(format!("décodage {kind} ({})", d.name));
    }
    // Après un décodage logiciel, le chemin des images n'apprend rien de plus.
    let software = s.media.decoder.as_ref().is_some_and(|d| !d.hardware);
    if let Some(route) = s.media.route.as_ref().filter(|_| !software) {
        parts.push(route.clone());
    }
    parts.join("  ·  ")
}

/// Voyant de la case contenant `path` (`output` : case d'un écran précis). Éteint et sans texte
/// tant que ce fichier n'est affiché nulle part (pas encore appliqué).
fn light(path: &str, output: Option<&str>, status: Option<&WallpaperStatus>) -> Light {
    let lit = |state: i32, detail: &str| Light {
        state,
        detail: ss(detail),
    };
    if path.is_empty() {
        return lit(OFF, "");
    }
    let Some(status) = status else {
        let source = Source {
            path: Some(path.into()),
            ..Source::default()
        };
        return match source.resolved_kind() {
            Some(Kind::Video | Kind::Shader) => lit(
                RED,
                "Moteur de fond d'écran arrêté, ou à relancer (reconnecte-toi)",
            ),
            _ => lit(OFF, ""),
        };
    };
    status
        .screens
        .iter()
        .filter(|s| s.path == path && output.is_none_or(|o| o == s.output))
        // Plusieurs écrans : le voyant montre le moins bon.
        .max_by_key(|s| s.media.health)
        .map_or_else(
            || lit(OFF, ""),
            |s| lit(state(s.media.health), &describe(s)),
        )
}

/// Met à jour les voyants, sans rien redessiner s'ils n'ont pas changé.
fn show(b: &Backend, status: Option<&WallpaperStatus>) {
    let default = light(&b.get_form().wp_path, None, status);
    if b.get_wp_light() != default {
        b.set_wp_light(default);
    }
    let rows: Vec<Light> = b
        .get_outputs()
        .iter()
        .map(|r| light(&r.path, Some(&r.name), status))
        .collect();
    if b.get_wp_row_lights().iter().ne(rows.iter().cloned()) {
        b.set_wp_row_lights(ModelRc::new(VecModel::from(rows)));
    }
}

pub(super) fn bind(ui: &App) {
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let w = ui.as_weak();
    ui.global::<Backend>().on_wallpaper_refresh(move || {
        use std::sync::atomic::Ordering::{AcqRel, Acquire, Release};
        // Pas de question en double : on saute si la précédente attend encore.
        if busy.compare_exchange(false, true, AcqRel, Acquire).is_err() {
            return;
        }
        let (w, busy) = (w.clone(), busy.clone());
        std::thread::spawn(move || {
            let status = crate::client::wallpaper_status_at(&protocols::wallpaper_socket_path());
            let _ =
                w.upgrade_in_event_loop(move |ui| show(&ui.global::<Backend>(), status.as_ref()));
            busy.store(false, Release);
        });
    });
    ui.global::<Backend>().invoke_wallpaper_refresh();
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::{Decoder, Media};

    fn screen(output: &str, health: Health) -> ScreenMedia {
        ScreenMedia {
            output: output.into(),
            path: "/a/v.mp4".into(),
            readable: true,
            media: Media {
                size: Some((2560, 1440)),
                decoder: Some(Decoder {
                    name: "vah264dec".into(),
                    hardware: health == Health::Hardware,
                }),
                route: None,
                health: Some(health),
            },
        }
    }

    #[test]
    fn the_light_shows_the_worst_screen_using_the_file() {
        let status = WallpaperStatus {
            screens: vec![
                screen("DP-1", Health::Hardware),
                screen("DP-2", Health::Software),
            ],
        };
        let all = light("/a/v.mp4", None, Some(&status));
        assert_eq!(all.state, 2);
        let one = light("/a/v.mp4", Some("DP-1"), Some(&status));
        assert_eq!(one.state, 1);
        assert_eq!(one.detail, "2560 × 1440  ·  décodage matériel (vah264dec)");
    }

    #[test]
    fn the_light_is_off_unless_the_file_is_displayed() {
        let status = WallpaperStatus::default();
        assert_eq!(light("/a/v.mp4", None, Some(&status)).state, OFF);
        assert_eq!(light("", None, None).state, OFF);
    }

    #[test]
    fn a_stopped_engine_is_red_only_for_a_dynamic_wallpaper() {
        assert_eq!(light("/a/v.mp4", None, None).state, RED);
        assert_eq!(light("/a/f.png", None, None).state, OFF);
    }
}
