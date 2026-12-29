//! Page « Fond d'écran » : ce que le moteur affiche réellement (résolution, décodage).

use super::*;
use protocols::{ScreenMedia, WallpaperStatus};
use slint::Model;

/// Une ligne par écran : fichier, résolution, puis décodage pour une vidéo.
fn describe(s: &ScreenMedia) -> String {
    let name = std::path::Path::new(&s.path)
        .file_name()
        .map_or("fond uni".into(), |n| n.to_string_lossy());
    if !s.readable {
        return format!("{name} : fichier illisible, fond uni à la place");
    }
    let mut parts = vec![name.into_owned()];
    if let Some((w, h)) = s.media.size {
        parts.push(format!("{w} × {h}"));
    }
    if let Some(d) = &s.media.decoder {
        let kind = if d.hardware { "matériel" } else { "logiciel" };
        parts.push(format!("décodage {kind} ({})", d.name));
    }
    if let Some(route) = &s.media.route {
        let what = if s.media.decoder.is_some() {
            format!("images : {route}")
        } else {
            route.clone()
        };
        parts.push(what);
    }
    parts.join("  ·  ")
}

fn rows(status: Option<WallpaperStatus>) -> Vec<StatusRow> {
    let row = |label: &str, value: String| StatusRow {
        label: ss(label),
        value: ss(&value),
    };
    match status {
        Some(s) => s
            .screens
            .iter()
            .map(|s| row(&s.output, describe(s)))
            .collect(),
        None => vec![row(
            "Moteur",
            "arrêté, ou à relancer après une mise à jour (reconnecte-toi)".into(),
        )],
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
            let _ = w.upgrade_in_event_loop(move |ui| {
                let b = ui.global::<Backend>();
                let new = rows(status);
                let old = b.get_wp_media();
                // Ne redessiner que si quelque chose a changé.
                if old.iter().ne(new.iter().cloned()) {
                    b.set_wp_media(ModelRc::new(VecModel::from(new)));
                }
            });
            busy.store(false, Release);
        });
    });
    ui.global::<Backend>().invoke_wallpaper_refresh();
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::{Decoder, Media};

    fn screen(path: &str, media: Media) -> ScreenMedia {
        ScreenMedia {
            output: "DP-1".into(),
            path: path.into(),
            readable: true,
            media,
        }
    }

    #[test]
    fn a_video_shows_its_size_and_decoder() {
        let media = Media {
            size: Some((2560, 1440)),
            decoder: Some(Decoder {
                name: "vah264dec".into(),
                hardware: true,
            }),
            route: Some("DMA-BUF zéro-copie".into()),
        };
        assert_eq!(
            describe(&screen("/a/v.mp4", media)),
            "v.mp4  ·  2560 × 1440  ·  décodage matériel (vah264dec)  ·  images : DMA-BUF zéro-copie"
        );
    }

    #[test]
    fn a_picture_shows_only_its_size() {
        let media = Media {
            size: Some((3840, 2160)),
            ..Media::default()
        };
        assert_eq!(
            describe(&screen("/a/f.png", media)),
            "f.png  ·  3840 × 2160"
        );
        assert_eq!(describe(&screen("", Media::default())), "fond uni");
    }
}
