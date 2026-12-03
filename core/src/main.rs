//! Gestionnaire central Hyprsimple.
//!
//! Usage : `hyprsimple-core [run]` (démon), puis des sous-commandes de contrôle.
//! Le cœur n'est indispensable à rien : le fond d'écran, la barre et les widgets sont des
//! services indépendants qui continuent de tourner s'il s'arrête.
mod engine;
mod hypr;
mod ironbar;
mod lua;
mod paths;
mod server;
mod store;
mod supervisor;

use engine::Engine;
use protocols::{Request, Response, WallpaperCmd};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str = "usage: hyprsimple-core [run]
       hyprsimple-core generate                 écrit generated.lua et la config Ironbar
       hyprsimple-core status | reload | widgets
       hyprsimple-core apply <composant> <fichier.toml>
       hyprsimple-core rollback <composant>
       hyprsimple-core profile <nom|->
       hyprsimple-core wallpaper pause|resume|reload
       hyprsimple-core watch <widget>           une ligne par mise à jour (pour Ironbar)
composants : core wallpaper theme hyprland bar";

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Suit les événements Hyprland : met le fond d'écran en pause en plein écran.
fn watch_hyprland(engine: Arc<Engine>, st: server::Shared) {
    let Some(dir) = engine.hypr_dir.clone() else {
        eprintln!("Hyprland introuvable : événements désactivés");
        return;
    };
    loop {
        let r = hypr::events_at(&dir, |event| {
            if let hypr::Event::Fullscreen(on) = event {
                st.lock().unwrap_or_else(|e| e.into_inner()).fullscreen = on;
                if engine.load().wallpaper.pause_on_fullscreen {
                    let cmd = if on {
                        WallpaperCmd::Pause
                    } else {
                        WallpaperCmd::Resume
                    };
                    let _ = engine.wallpaper(&cmd);
                }
            }
        });
        if let Err(e) = r {
            eprintln!("événements Hyprland: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

fn run() -> std::io::Result<()> {
    protocols::ensure_runtime_dir()?;
    let engine = Arc::new(Engine::from_env());
    match engine.generate() {
        Ok(l) => l.warnings.iter().for_each(|w| eprintln!("config: {w}")),
        Err(e) => eprintln!("génération: {e}"),
    }
    let st: server::Shared = Arc::default();

    for name in engine.load().core.widgets {
        let bin = format!("hyprsimple-widget-{name}");
        supervisor::spawn(Box::leak(name.into_boxed_str()), move || {
            Command::new(sibling(&bin))
        });
    }
    {
        let (e, s) = (engine.clone(), st.clone());
        std::thread::spawn(move || watch_hyprland(e, s));
    }
    eprintln!(
        "hyprsimple-core: écoute sur {}",
        protocols::socket_path().display()
    );
    server::serve(&protocols::socket_path(), engine, st)
}

fn call(req: &Request) -> Result<Response, String> {
    let mut s = UnixStream::connect(protocols::socket_path())
        .map_err(|e| format!("cœur injoignable ({e}) : lancez hyprsimple-core"))?;
    s.set_read_timeout(Some(Duration::from_secs(15)))
        .map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(req).map_err(|e| e.to_string())?;
    line.push('\n');
    s.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let l = server::read_line(&mut BufReader::new(s)).map_err(|e| e.to_string())?;
    serde_json::from_str(&l.ok_or("réponse vide")?).map_err(|e| e.to_string())
}

fn report(r: Result<Response, String>) -> ExitCode {
    match r {
        Ok(Response::Ok) => {
            println!("ok");
            ExitCode::SUCCESS
        }
        Ok(Response::Error { message }) => {
            eprintln!("erreur : {message}");
            ExitCode::FAILURE
        }
        Ok(other) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&other).unwrap_or_default()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Flux de lignes pour `{{watch:…}}` d'Ironbar : une ligne à chaque mise à jour.
fn watch(widget: &str) -> ExitCode {
    let go = || -> Result<(), String> {
        let mut s = UnixStream::connect(protocols::socket_path()).map_err(|e| e.to_string())?;
        let mut line = serde_json::to_string(&Request::Watch {
            widget: widget.into(),
        })
        .map_err(|e| e.to_string())?;
        line.push('\n');
        s.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
        let mut out = std::io::stdout().lock();
        for l in BufReader::new(s).lines() {
            if let Ok(Response::Widget(i)) = serde_json::from_str(&l.map_err(|e| e.to_string())?) {
                writeln!(out, "{}", i.text.replace('\n', " ")).map_err(|e| e.to_string())?;
                out.flush().map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    };
    match go() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        [] | ["run"] => match run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hyprsimple-core: {e}");
                ExitCode::FAILURE
            }
        },
        ["generate"] => match Engine::from_env().generate() {
            Ok(l) => {
                l.warnings.iter().for_each(|w| eprintln!("config: {w}"));
                println!("généré");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("{e}");
                ExitCode::FAILURE
            }
        },
        ["status"] => report(call(&Request::Status)),
        ["reload"] => report(call(&Request::Reload)),
        ["widgets"] => report(call(&Request::ListWidgets)),
        ["apply", comp, file] => match std::fs::read_to_string(file) {
            Ok(toml) => report(call(&Request::Apply {
                component: (*comp).into(),
                toml,
            })),
            Err(e) => {
                eprintln!("{file}: {e}");
                ExitCode::FAILURE
            }
        },
        ["rollback", comp] => report(call(&Request::Rollback {
            component: (*comp).into(),
        })),
        ["profile", name] => {
            let name = if *name == "-" { "" } else { name };
            report(call(&Request::SetProfile { name: name.into() }))
        }
        ["wallpaper", cmd @ ("pause" | "resume" | "reload")] => {
            let c = match *cmd {
                "pause" => WallpaperCmd::Pause,
                "resume" => WallpaperCmd::Resume,
                _ => WallpaperCmd::Reload,
            };
            // Direct : fonctionne même si le cœur est arrêté (ex. appelé par Hypridle).
            match Engine::from_env().wallpaper(&c) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => {
                    eprintln!("moteur de fond d'écran non lancé");
                    ExitCode::FAILURE
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        ["watch", w] => watch(w),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
