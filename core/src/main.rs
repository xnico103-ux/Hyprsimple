mod config;
mod hypr;
mod store;
mod supervisor;

use protocols::{socket_path, Message};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn watch_hyprland() {
    let Some(dir) = hypr::socket_dir() else {
        eprintln!("Hyprland introuvable : événements désactivés");
        return;
    };
    loop {
        let r = hypr::events_at(&dir, |event| match event {
            hypr::Event::Fullscreen(on) => println!("plein écran: {on}"),
            hypr::Event::MonitorAdded(n) => println!("écran ajouté: {n}"),
            hypr::Event::MonitorRemoved(n) => println!("écran retiré: {n}"),
            hypr::Event::ConfigReloaded => println!("config Hyprland rechargée"),
            hypr::Event::Other => {}
        });
        if let Err(e) = r {
            eprintln!("événements Hyprland: {e}");
        }
        thread::sleep(Duration::from_secs(2));
    }
}

fn serve_widgets() -> std::io::Result<()> {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    println!("widgets: écoute sur {}", path.display());
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        // Un thread par widget : un plantage n'affecte pas les autres.
        thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                match serde_json::from_str::<Message>(&line) {
                    Ok(msg) => println!("reçu: {msg:?}"),
                    Err(e) => eprintln!("message ignoré: {e}"),
                }
            }
        });
    }
    Ok(())
}

/// `hyprsimple-core apply <source> <cible>` : applique un fichier avec
/// sauvegarde, rechargement de Hyprland et rollback en cas d'échec.
fn apply_cmd(src: &str, dst: &str) -> Result<(), String> {
    let content = std::fs::read_to_string(src).map_err(|e| e.to_string())?;
    let backups = config::Config::path().with_file_name("backups");
    store::apply(
        std::path::Path::new(dst),
        &content,
        &backups,
        10,
        |c| {
            if c.trim().is_empty() {
                Err("fichier vide".into())
            } else {
                Ok(())
            }
        },
        || match hypr::socket_dir() {
            Some(dir) => hypr::reload(&dir),
            None => Ok(()),
        },
    )
}

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let [cmd, src, dst] = args.as_slice() {
        if cmd == "apply" {
            if let Err(e) = apply_cmd(src, dst) {
                eprintln!("{e}");
                std::process::exit(1);
            }
            println!("appliqué");
            return Ok(());
        }
    }

    let cfg = config::Config::load().unwrap_or_else(|e| {
        eprintln!("config invalide, valeurs par défaut: {e}");
        config::Config::default()
    });

    if let Some(image) = cfg.wallpaper.path.clone() {
        supervisor::spawn("fond d'écran", move || {
            let mut c = Command::new(sibling("hyprsimple-wallpaper"));
            c.arg(&image);
            c
        });
    }
    thread::spawn(watch_hyprland);
    serve_widgets()
}
