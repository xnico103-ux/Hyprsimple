//! Moteur de fond d'écran Wayland : layer-shell, une surface par écran. La vidéo est remise telle
//! quelle au compositeur ; images, WebP animés et shaders passent par EGL/OpenGL ES.
//!
//! Principe : *rien ne tourne sans raison*. La boucle (calloop) dort tant qu'aucun événement
//! n'arrive. Chaque contenu annonce quand il change (`Content::next_change`) ; un seul timer est
//! armé pour le plus proche de ces instants, et la cadence est bornée par `fps` ET par les frame
//! callbacks du compositeur (surface cachée = pas de callback = pas de rendu).
mod app;
mod content;
mod control;
mod direct;
mod egl;
mod frame;
mod players;
mod render;
#[cfg(feature = "video")]
mod video;

use app::{App, Setup};
use control::Msg;
use protocols::WallpaperCmd;
use smithay_client_toolkit::reexports::{
    calloop::{
        channel::{self, Event as ChannelEvent, Sender},
        ping::make_ping,
        EventLoop,
    },
    calloop_wayland_source::WaylandSource,
    client::{globals::registry_queue_init, Connection},
};

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

/// SIGTERM/SIGINT → arrêt propre ; SIGHUP → rechargement de la configuration.
fn forward_signals(tx: Sender<Msg>) {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    match signal_hook::iterator::Signals::new([SIGTERM, SIGINT, SIGHUP]) {
        Ok(mut sigs) => {
            std::thread::spawn(move || {
                for sig in sigs.forever() {
                    let cmd = if sig == SIGHUP {
                        WallpaperCmd::Reload
                    } else {
                        WallpaperCmd::Quit
                    };
                    if tx.send(Msg::Cmd(cmd)).is_err() {
                        break;
                    }
                }
            });
        }
        Err(e) => eprintln!("signaux non gérés: {e}"),
    }
}

fn main() {
    let cli_path = std::env::args().nth(1);
    let conn = Connection::connect_to_env()
        .unwrap_or_else(|e| fail(format!("pas de session Wayland: {e}")));
    let (globals, queue) =
        registry_queue_init(&conn).unwrap_or_else(|e| fail(format!("registre Wayland: {e}")));
    let qh = queue.handle();

    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new().unwrap_or_else(|e| fail(e));
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(handle.clone())
        .unwrap_or_else(|e| fail(e));

    let (wake, wake_src) = make_ping().unwrap_or_else(|e| fail(e));
    handle
        .insert_source(wake_src, |_, _, app: &mut App| app.tick())
        .unwrap_or_else(|e| fail(e.error));

    let (tx, rx) = channel::channel::<Msg>();
    handle
        .insert_source(rx, |ev, _, app: &mut App| match ev {
            ChannelEvent::Msg(Msg::Cmd(cmd)) => app.command(cmd),
            ChannelEvent::Msg(Msg::Status(reply)) => app.report(reply),
            ChannelEvent::Closed => {}
        })
        .unwrap_or_else(|e| fail(e.error));
    forward_signals(tx.clone());
    control::spawn(&protocols::wallpaper_socket_path(), tx).unwrap_or_else(|e| fail(e));

    let setup = Setup {
        handle,
        wl_display: conn.backend().display_ptr().cast(),
        cli_path,
        wake,
        stop: event_loop.get_signal(),
    };
    let mut app = App::new(&globals, qh, setup).unwrap_or_else(|e| fail(e));

    // Dort jusqu'au prochain événement (Wayland, timer, commande) : 0 % CPU au repos.
    if let Err(e) = event_loop.run(None, &mut app, |_| {}) {
        fail(format!("boucle d'événements: {e}"));
    }
    // Sortie propre, puis suppression du socket de commande.
    app.shutdown();
    let _ = std::fs::remove_file(protocols::wallpaper_socket_path());
    eprintln!("arrêté proprement");
}
