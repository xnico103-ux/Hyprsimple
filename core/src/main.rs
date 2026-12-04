//! Gestionnaire central Hyprsimple.
//!
//! Usage : `hyprsimple-core [run]` (démon), puis des sous-commandes de contrôle.
//! Le cœur n'est indispensable à rien : le fond d'écran, la barre et les widgets sont des
//! services indépendants qui continuent de tourner s'il s'arrête.
mod engine;
mod hypr;
mod hyprlock;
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
       hyprsimple-core theme list | <nom>       thèmes prédéfinis (dossiers themes/)
       hyprsimple-core wallpaper pause|resume|reload [écran]   (écran : pause/reprise d'un seul écran)
       hyprsimple-core windows tiling|floating|toggle   mosaïque ou fenêtres flottantes
       hyprsimple-core watch <widget>           une ligne par mise à jour (pour Ironbar)
composants : core wallpaper theme hyprland bar";

/// Commande de lancement d'un widget (binaire `hyprsimple-widget-<nom>` à côté du cœur).
pub fn widget_command(name: &str) -> Command {
    Command::new(sibling(&format!("hyprsimple-widget-{name}")))
}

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
    // Moniteur mis en pause par le plein écran en cours (None = pause globale ou rien).
    let mut paused_output: Option<String> = None;
    let mut global = false;
    loop {
        let r = hypr::events_at(&dir, |event| {
            if let hypr::Event::Fullscreen(on) = event {
                st.lock().unwrap_or_else(|e| e.into_inner()).fullscreen = on;
                if !engine.load().wallpaper.pause_on_fullscreen {
                    return;
                }
                let cmds = if on {
                    match hypr::active_monitor(&dir) {
                        Some(output) => {
                            paused_output = Some(output.clone());
                            vec![WallpaperCmd::PauseOutput { output }]
                        }
                        None => {
                            global = true;
                            vec![WallpaperCmd::Pause]
                        }
                    }
                } else {
                    let mut v = vec![];
                    if let Some(output) = paused_output.take() {
                        v.push(WallpaperCmd::ResumeOutput { output });
                    }
                    if std::mem::take(&mut global) {
                        v.push(WallpaperCmd::Resume);
                    }
                    v
                };
                for c in cmds {
                    let _ = engine.wallpaper(&c);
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

    supervisor::WIDGETS
        .get_or_init(supervisor::Pool::default)
        .sync(&engine.load().core.widgets, widget_command);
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

/// Dossiers de thèmes, du plus prioritaire au moins prioritaire.
fn theme_dirs() -> Vec<PathBuf> {
    let mut d = vec![protocols::config::config_dir().join("themes")];
    if let Ok(h) = std::env::var("HOME") {
        d.push(PathBuf::from(h).join(".local/share/hyprsimple/themes"));
    }
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        d.push(p.join("../share/hyprsimple/themes"));
        d.push(p.join("../../themes"));
    }
    d
}

/// Nom → fichier, en ignorant les noms invalides ; le premier dossier gagne.
fn themes() -> std::collections::BTreeMap<String, PathBuf> {
    let mut m = std::collections::BTreeMap::new();
    for dir in theme_dirs() {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let name = p
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if p.extension().is_some_and(|x| x == "toml") && protocols::config::is_name(&name) {
                m.entry(name).or_insert(p);
            }
        }
    }
    m
}

fn theme_cmd(arg: &str) -> ExitCode {
    let all = themes();
    if arg == "list" {
        all.keys().for_each(|k| println!("{k}"));
        return ExitCode::SUCCESS;
    }
    let Some(path) = all.get(arg) else {
        eprintln!("thème inconnu « {arg} » (voir : hyprsimple-core theme list)");
        return ExitCode::FAILURE;
    };
    match std::fs::read_to_string(path) {
        Ok(toml) => report(call(&Request::Apply {
            component: "theme".into(),
            toml,
        })),
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            ExitCode::FAILURE
        }
    }
}

/// Les sous-commandes CLI se coupent proprement quand leur sortie est fermée (`| head`, `| grep -q`),
/// au lieu de paniquer sur « Broken pipe ». Le démon (`run`) garde SIGPIPE ignoré : un client parti ne doit pas le tuer.
fn restore_default_sigpipe() {
    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }
    // SAFETY: appel unique au démarrage, avant tout thread ; SIGPIPE = 13, SIG_DFL = 0.
    unsafe {
        signal(13, 0);
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !matches!(args.first().map(String::as_str), None | Some("run")) {
        restore_default_sigpipe();
    }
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
        ["windows", mode @ ("tiling" | "floating" | "toggle")] => {
            use protocols::config::{Component, HyprlandCfg, WindowMode};
            let mut cfg = HyprlandCfg::load().unwrap_or_default();
            cfg.window_mode = WindowMode::from_name(mode).unwrap_or(cfg.window_mode.toggled());
            match cfg.render() {
                Ok(toml) => report(call(&Request::Apply {
                    component: "hyprland".into(),
                    toml,
                })),
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        ["profile", name] => {
            let name = if *name == "-" { "" } else { name };
            report(call(&Request::SetProfile { name: name.into() }))
        }
        ["wallpaper", cmd @ ("pause" | "resume" | "reload"), rest @ ..] if rest.len() <= 1 => {
            let c = match (*cmd, rest.first()) {
                ("pause", Some(o)) => WallpaperCmd::PauseOutput {
                    output: (*o).into(),
                },
                ("resume", Some(o)) => WallpaperCmd::ResumeOutput {
                    output: (*o).into(),
                },
                ("pause", None) => WallpaperCmd::Pause,
                ("resume", None) => WallpaperCmd::Resume,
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
        ["theme", arg] => theme_cmd(arg),
        ["watch", w] => watch(w),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use protocols::config::{Component, ThemeCfg};

    #[test]
    fn bundled_themes_are_valid() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut n = 0;
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let t = std::fs::read_to_string(e.path()).unwrap();
            ThemeCfg::parse(&t).unwrap_or_else(|er| panic!("{}: {er}", e.path().display()));
            n += 1;
        }
        assert!(n >= 5);
    }
}
