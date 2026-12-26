//! Gestionnaire central Hyprsimple.
//!
//! Usage : `hyprsimple-core [run]` (démon), puis des sous-commandes de contrôle.
//! Le cœur n'est indispensable à rien : le fond d'écran, la barre et les widgets sont des
//! services indépendants qui continuent de tourner s'il s'arrête.
mod appearance;
mod apps;
mod cursor;
mod engine;
mod fuzzel;
mod hypr;
mod hyprlock;
mod idle;
mod ironbar;
mod lid;
mod lua;
mod memory;
mod modes;
mod paths;
mod server;
mod session;
mod shortcuts;
mod store;
mod supervisor;
mod system;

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
       hyprsimple-core theme list | seed | <nom>   thèmes installés ; seed = copie ceux du paquet chez toi
       hyprsimple-core theme remove <nom>       supprime un thème installé
       hyprsimple-core theme save <nom>         garde le thème actif sous ce nom
       hyprsimple-core theme import <dossier|theme.toml|archive.tar.gz>
       hyprsimple-core theme from-color #RRGGBB [dark|light]   palette dérivée d'une couleur
       hyprsimple-core wallpaper pause|resume|reload [écran]   (écran : pause/reprise d'un seul écran)
       hyprsimple-core windows tiling|floating|toggle   mosaïque ou fenêtres flottantes
       hyprsimple-core kill-active              tue de force le processus de la fenêtre active (appli figée)
       hyprsimple-core dispatch close|fullscreen|exit   action de fenêtre ou de session
       hyprsimple-core launcher <terminal> <fuzzel.ini> [--icons] [--descriptions]
                                                          lanceur d'applications sans doublon (fuzzel)
       hyprsimple-core shortcuts                aide-mémoire des raccourcis (fuzzel)
       hyprsimple-core memory                   mémoire utilisée par chaque processus du bureau (Hyprsimple, barre…)
       hyprsimple-core session-end              arrête les services Hyprsimple et nettoie l'environnement systemd
       hyprsimple-core modes [--apply]          écrans : mode actuel, meilleur mode (méthode KWin) ; --apply l'applique
       hyprsimple-core hyprland-alive           code 0 si Hyprland répond (pour les unités systemd)
       hyprsimple-core debug-window             affiche fenêtre active, écrans et couches (diagnostic plein écran)
       hyprsimple-core gsettings-save           note les réglages gsettings avant qu'ils soient changés
       hyprsimple-core bar-enabled              code 0 si la barre est activée (unité systemd)
       hyprsimple-core watch <widget>           une ligne par mise à jour (pour Ironbar)
composants : core wallpaper theme hyprland bar";

/// Commande de lancement d'un widget (binaire `hyprsimple-widget-<nom>` à côté du cœur).
pub fn widget_command(name: &str) -> Command {
    // `cpu` et `ram` sont deux affichages du même binaire que `sysinfo`.
    if matches!(name, "cpu" | "ram") {
        let mut c = Command::new(sibling("hyprsimple-widget-sysinfo"));
        c.arg(name);
        return c;
    }
    Command::new(sibling(&format!("hyprsimple-widget-{name}")))
}

fn sibling(name: &str) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Pauses envoyées au fond d'écran : on ne renvoie que la différence avec l'état voulu.
#[derive(Default)]
struct Pauses {
    sent: std::collections::BTreeSet<String>,
    sent_global: bool,
}

impl Pauses {
    /// Commandes à envoyer pour passer de l'état déjà envoyé à l'état voulu.
    fn diff(
        &mut self,
        want: &std::collections::BTreeSet<String>,
        want_global: bool,
    ) -> Vec<WallpaperCmd> {
        let mut v = Vec::new();
        for o in self.sent.difference(want) {
            v.push(WallpaperCmd::ResumeOutput { output: o.clone() });
        }
        for o in want.difference(&self.sent) {
            v.push(WallpaperCmd::PauseOutput { output: o.clone() });
        }
        if self.sent_global && !want_global {
            v.push(WallpaperCmd::Resume);
        } else if !self.sent_global && want_global {
            v.push(WallpaperCmd::Pause);
        }
        self.sent = want.clone();
        self.sent_global = want_global;
        v
    }
}

/// Suit les événements Hyprland : met le fond d'écran en pause (plein écran, écran éteint),
/// écran par écran. L'état voulu est recalculé à chaque événement, donc désactiver une option
/// pendant une pause reprend bien le fond d'écran.
fn watch_hyprland(engine: Arc<Engine>, st: server::Shared) {
    use std::collections::BTreeSet;
    let Some(dir) = engine.hypr_dir.clone() else {
        eprintln!("Hyprland introuvable : événements désactivés");
        return;
    };
    let mut fullscreen: BTreeSet<String> = BTreeSet::new();
    let mut global_fs = false; // plein écran vu sans pouvoir dire sur quel écran
    let mut off: BTreeSet<String> = BTreeSet::new();
    let mut pauses = Pauses::default();
    let mut wait = 2u64;
    let mut tried_modes: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    loop {
        // Recalcule les pauses voulues depuis l'état courant et envoie la différence.
        let mut recompute =
            |fullscreen: &BTreeSet<String>, off: &BTreeSet<String>, global_fs: bool| {
                let wp = engine.load().wallpaper;
                let mut want = BTreeSet::new();
                if wp.pause_on_fullscreen {
                    want.extend(fullscreen.iter().cloned());
                }
                if wp.pause_when_screen_off {
                    want.extend(off.iter().cloned());
                }
                for c in pauses.diff(&want, wp.pause_on_fullscreen && global_fs) {
                    let _ = engine.wallpaper(&c);
                }
            };
        // État initial (au démarrage et à chaque reconnexion à Hyprland) : on ne dépend pas
        // d'un événement futur pour savoir ce qui est déjà en plein écran ou éteint.
        modes::apply(&dir, &engine.load().hyprland.monitors, &mut tried_modes);
        if let Some(s) = hypr::snapshot(&dir) {
            st.lock().unwrap_or_else(|e| e.into_inner()).fullscreen = !s.fullscreen.is_empty();
            fullscreen = s.fullscreen.into_iter().collect();
            off = s.off.into_iter().collect();
            global_fs = false;
            recompute(&fullscreen, &off, global_fs);
        }
        // Filet de sécurité : Hyprland ne signale pas toujours l'extinction d'un écran (DPMS).
        // Tout autre événement le relit déjà ; ce délai ne joue que lorsque rien ne se passe.
        let r = hypr::events_with_tick(&dir, Some(Duration::from_secs(15)), |event| {
            let refresh = match event {
                hypr::Event::Fullscreen(on) => {
                    st.lock().unwrap_or_else(|e| e.into_inner()).fullscreen = on;
                    // Sans relevé possible, on retient au moins « un plein écran quelque part ».
                    global_fs = on;
                    true
                }
                // Espace, écran actif, écran branché ou débranché, rechargement : tout est relu
                // (ce dernier recalcule aussi les pauses avec les réglages éventuellement changés).
                hypr::Event::MonitorAdded(_) | hypr::Event::ConfigReloaded => {
                    // Écran branché ou config rechargée : fréquence maximale si rien n'est imposé.
                    modes::apply(&dir, &engine.load().hyprland.monitors, &mut tried_modes);
                    true
                }
                hypr::Event::Workspace | hypr::Event::FocusedMon => true,
                hypr::Event::MonitorRemoved(output) => {
                    tried_modes.retain(|k, _| !k.starts_with(&format!("{output}@")));
                    fullscreen.remove(&output);
                    off.remove(&output);
                    true
                }
                hypr::Event::Tick => {
                    if engine.load().wallpaper.pause_when_screen_off {
                        if let Some(v) = hypr::dpms_off(&dir) {
                            off = v.into_iter().collect();
                        }
                    }
                    false
                }
                hypr::Event::Dpms(output, on) => {
                    if on {
                        off.remove(&output);
                    } else {
                        off.insert(output);
                    }
                    false
                }
                hypr::Event::Other => return,
            };
            if refresh {
                if let Some(s) = hypr::snapshot(&dir) {
                    let any = !s.fullscreen.is_empty();
                    st.lock().unwrap_or_else(|e| e.into_inner()).fullscreen = any;
                    fullscreen = s.fullscreen.into_iter().collect();
                    off = s.off.into_iter().collect();
                    global_fs = false;
                } // sinon `global_fs` (ou l'état précédent) reste valable
            }
            recompute(&fullscreen, &off, global_fs);
        });
        // Hyprland a quitté (déconnexion) : ses sockets ont disparu. On arrête alors tous les
        // services de la session au lieu de les laisser tourner pour le bureau suivant (KDE…).
        std::thread::sleep(Duration::from_secs(1));
        if session::hyprland_gone(&dir) {
            eprintln!("Hyprland a quitté : arrêt des services Hyprsimple");
            session::end();
            return;
        }
        // Hyprland injoignable : on espace les tentatives (2 s → 30 s) au lieu de boucler.
        wait = if r.is_err() { (wait * 2).min(30) } else { 2 };
        if let Err(e) = r {
            eprintln!("événements Hyprland: {e}");
        }
        std::thread::sleep(Duration::from_secs(wait));
    }
}

fn run() -> std::io::Result<()> {
    protocols::ensure_runtime_dir()?;
    if let Err(e) = protocols::themes::seed() {
        eprintln!("thèmes: {e}");
    }
    let engine = Arc::new(Engine::from_env());
    match engine.generate() {
        Ok(l) => l.warnings.iter().for_each(|w| eprintln!("config: {w}")),
        Err(e) => eprintln!("génération: {e}"),
    }
    let st: server::Shared = Arc::default();

    supervisor::WIDGETS
        .get_or_init(supervisor::Pool::default)
        .sync(&engine.load().wanted_widgets(), widget_command);
    {
        let (e, s) = (engine.clone(), st.clone());
        std::thread::spawn(move || watch_hyprland(e, s));
    }
    {
        let e = engine.clone();
        std::thread::spawn(move || lid::watch(e));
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
        // Habillage du thème actif ; Ironbar est relancé quand le thème change, donc ce flux aussi.
        let labels = {
            use protocols::config::{active_dir, Component, ThemeCfg};
            ThemeCfg::load_from(&active_dir())
                .map(|t| t.widget_labels)
                .unwrap_or_default()
        };
        for l in BufReader::new(s).lines() {
            if let Ok(Response::Widget(i)) = serde_json::from_str(&l.map_err(|e| e.to_string())?) {
                let urgent = i.class.as_deref() == Some("urgent");
                let text =
                    protocols::themes::decorate(labels, widget, &i.text.replace('\n', " "), urgent);
                writeln!(out, "{text}").map_err(|e| e.to_string())?;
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

/// Applique un thème (déjà validé) comme `theme.toml` actif, via le démon.
fn apply_theme(t: &protocols::config::ThemeCfg) -> ExitCode {
    use protocols::config::Component;
    match t.validate().and_then(|()| t.render()) {
        Ok(toml) => report(call(&Request::Apply {
            component: "theme".into(),
            toml,
        })),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// Met le fond d'écran d'un pack, en gardant les autres réglages du fond.
fn apply_pack_wallpaper(path: &std::path::Path) -> ExitCode {
    use protocols::config::{active_dir, Component, Kind, WallpaperCfg};
    let mut w = WallpaperCfg::load_from(&active_dir()).unwrap_or_default();
    w.default.path = Some(path.display().to_string());
    w.default.kind = Kind::Auto;
    match w.validate().and_then(|()| w.render()) {
        Ok(toml) => report(call(&Request::Apply {
            component: "wallpaper".into(),
            toml,
        })),
        Err(e) => fail(e),
    }
}

fn fail(e: impl std::fmt::Display) -> ExitCode {
    eprintln!("{e}");
    ExitCode::FAILURE
}

fn theme_cmd(args: &[&str]) -> ExitCode {
    use protocols::{palette, themes};
    match args {
        ["list"] => {
            for (name, e) in themes::list() {
                println!(
                    "{name}{}",
                    if e.removable {
                        ""
                    } else {
                        "  (pas encore installé : theme seed)"
                    }
                );
            }
            ExitCode::SUCCESS
        }
        ["seed"] => match themes::seed() {
            Ok(0) => ExitCode::SUCCESS,
            Ok(n) => {
                println!("{n} thèmes installés dans {}", themes::user_dir().display());
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        ["remove", name] => match themes::remove(name) {
            Ok(()) => {
                println!("thème « {name} » supprimé");
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        // Enregistre le thème actif sous un nom, pour le retrouver plus tard.
        ["save", name] => {
            use protocols::config::{active_dir, Component, ThemeCfg};
            match ThemeCfg::load_from(&active_dir()).and_then(|t| themes::save(name, &t)) {
                Ok(()) => {
                    println!("thème actif enregistré sous « {name} »");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        // Palette dérivée d'une couleur (style Material You) ; `save` pour la garder.
        ["from-color", hex, rest @ ..] if rest.len() <= 1 => {
            let dark = match rest.first().copied() {
                None | Some("dark") => true,
                Some("light") => false,
                Some(o) => return fail(format!("mode « {o} » inconnu (dark ou light)")),
            };
            match palette::from_seed(hex, dark) {
                Ok(t) => apply_theme(&t),
                Err(e) => fail(e),
            }
        }
        // Aperçu : les widgets tels que le thème actif les habille (échantillons, sans démon).
        ["preview"] => {
            use protocols::config::{active_dir, Component, ThemeCfg};
            let labels = ThemeCfg::load_from(&active_dir())
                .map(|t| t.widget_labels)
                .unwrap_or_default();
            for (w, text, urgent) in [
                ("clock", "22:30", false),
                ("sysinfo", "CPU 12% · RAM 41%", false),
                ("sysinfo", "CPU 96% · RAM 41%", true),
                ("battery", "87%", false),
                ("volume", "45%", false),
            ] {
                println!("{w}\t{}", themes::decorate(labels, w, text, urgent));
            }
            ExitCode::SUCCESS
        }
        // Importe un pack (dossier, theme.toml ou .tar.gz) ; il n'est pas appliqué d'office.
        ["import", path] => match themes::import(std::path::Path::new(path)) {
            Ok(name) => {
                println!(
                    "thème « {name} » importé (pour l'utiliser : hyprsimple-core theme {name})"
                );
                ExitCode::SUCCESS
            }
            Err(e) => fail(e),
        },
        [name] => match themes::read(name) {
            Ok(t) => {
                let r = apply_theme(&t);
                // Un pack peut livrer son fond d'écran : on l'applique avec le thème.
                match (r == ExitCode::SUCCESS, themes::pack_wallpaper(name)) {
                    (true, Some(w)) => apply_pack_wallpaper(&w),
                    _ => r,
                }
            }
            Err(e) => fail(format!("{e} (voir : hyprsimple-core theme list)")),
        },
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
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
        // Pour l'unité systemd de la barre : code 0 = démarrer, 1 = barre désactivée (unité ignorée).
        // Pour les unités systemd : code 0 si une instance Hyprland répond vraiment sur son socket.
        ["hyprland-alive"] => {
            if hypr::socket_dir().is_some_and(|d| hypr::alive(&d)) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        // Diagnostic de la fréquence des écrans : ce que `core` voit et ferait ; `--apply` l'applique.
        ["modes"] | ["modes", "--apply"] => {
            let e = Engine::from_env();
            let Some(dir) = e.hypr_dir.clone() else {
                eprintln!("Hyprland introuvable");
                return ExitCode::FAILURE;
            };
            let rules = e.load().hyprland.monitors;
            print!("{}", modes::report(&dir, &rules));
            if args.get(1).map(String::as_str) == Some("--apply") {
                modes::apply(&dir, &rules, &mut Default::default());
                print!("Après :\n{}", modes::report(&dir, &rules));
            }
            ExitCode::SUCCESS
        }
        ["bar-enabled"] => {
            if Engine::from_env().load().bar.enabled {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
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
        ["theme", rest @ ..] => theme_cmd(rest),
        ["dispatch", a] => match hypr::socket_dir()
            .ok_or("Hyprland ne tourne pas".to_string())
            .and_then(|d| hypr::simple_dispatch(&d, a))
        {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hyprsimple-core: {e}");
                ExitCode::FAILURE
            }
        },
        ["kill-active"] => {
            let r = hypr::socket_dir()
                .ok_or("Hyprland ne tourne pas".to_string())
                .and_then(|d| hypr::kill_active(&d));
            match r {
                Ok(n) => {
                    let _ = std::process::Command::new("notify-send")
                        .args(["Hyprsimple", &format!("{n} arrêté de force")])
                        .status();
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("hyprsimple-core: {e}");
                    let _ = std::process::Command::new("notify-send")
                        .args(["Hyprsimple", &e])
                        .status();
                    ExitCode::FAILURE
                }
            }
        }
        // Fin de session (appelé par le menu de session et à la sortie de Hyprland).
        ["session-end"] => {
            session::end();
            ExitCode::SUCCESS
        }
        // Diagnostic plein écran : après 5 s (le temps de passer sur le jeu), affiche la fenêtre
        // active, les écrans et les couches ; à coller tel quel dans un rapport.
        ["debug-window"] => {
            eprintln!("Passe sur la fenêtre à examiner (jeu en plein écran), lecture dans 5 s…");
            std::thread::sleep(std::time::Duration::from_secs(5));
            for args in [
                &["activewindow", "-j"][..],
                &["monitors", "-j"],
                &["layers"],
                &["version"],
            ] {
                println!("$ hyprctl {}", args.join(" "));
                match protocols::proc::output(
                    std::process::Command::new("hyprctl").args(args),
                    std::time::Duration::from_secs(5),
                ) {
                    Ok(o) => print!("{}", String::from_utf8_lossy(&o.stdout)),
                    Err(e) => println!("(échec : {e})"),
                }
            }
            ExitCode::SUCCESS
        }
        // Au démarrage de Hyprland : note les réglages gsettings avant que Hyprsimple les change.
        ["gsettings-save"] => {
            appearance::save_snapshot();
            ExitCode::SUCCESS
        }
        // Lanceur d'applications (appelé par le raccourci) : .desktop de tous les dossiers, sans doublon.
        ["launcher", terminal, ini, flags @ ..]
            if flags
                .iter()
                .all(|f| matches!(*f, "--icons" | "--descriptions")) =>
        {
            apps::run(
                terminal,
                ini,
                flags.contains(&"--icons"),
                flags.contains(&"--descriptions"),
            )
        }
        ["shortcuts"] => shortcuts::show(),
        ["memory"] => {
            print!("{}", memory::report());
            ExitCode::SUCCESS
        }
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
    fn bundled_themes_are_valid_and_readable() {
        use protocols::palette::contrast;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../themes");
        let mut names = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.extension().is_none_or(|x| x != "toml") {
                continue;
            }
            let t = std::fs::read_to_string(&path).unwrap();
            let th = ThemeCfg::parse(&t).unwrap_or_else(|er| panic!("{}: {er}", path.display()));
            let stem = path.file_stem().unwrap().to_str().unwrap().to_string();
            assert_eq!(th.name, stem, "le nom doit être celui du fichier");
            assert!(!th.description.is_empty(), "{stem}: description manquante");
            let c = |a: &str, b: &str| contrast(a, b);
            assert!(
                c(&th.foreground, &th.background) >= 7.0,
                "{stem}: texte/fond"
            );
            assert!(
                c(&th.foreground, &th.surface) >= 7.0,
                "{stem}: texte/surface"
            );
            assert!(c(&th.accent, &th.background) >= 3.0, "{stem}: accent/fond");
            assert!(
                c(&th.muted, &th.background) >= 3.0,
                "{stem}: secondaire/fond"
            );
            assert!(
                c(&th.muted, &th.surface) >= 3.0,
                "{stem}: secondaire/surface"
            );
            assert!(c(&th.danger, &th.background) >= 3.0, "{stem}: alerte/fond");
            assert!(
                c(&th.warn, &th.background) >= 3.0,
                "{stem}: avertissement/fond"
            );
            for (w, col) in &th.widget_colors {
                assert!(c(col, &th.background) >= 3.0, "{stem}: {w}/fond");
                assert!(c(col, &th.surface) >= 3.0, "{stem}: {w}/surface");
            }
            names.push(stem);
        }
        for want in ["nuit", "nothing", "industriel", "naturel", "android"] {
            assert!(names.iter().any(|n| n == want), "thème manquant : {want}");
        }
    }
}

#[cfg(test)]
mod pause_tests {
    use super::*;
    use std::collections::BTreeSet;

    fn set(v: &[&str]) -> BTreeSet<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn pauses_are_tracked_per_output_and_resumed() {
        let mut p = Pauses::default();
        let c = p.diff(&set(&["DP-1", "HDMI-A-1"]), false);
        assert_eq!(c.len(), 2);
        assert!(p.diff(&set(&["DP-1", "HDMI-A-1"]), false).is_empty());
        // un seul écran quitte la pause : l'autre reste suspendu
        let c = p.diff(&set(&["HDMI-A-1"]), false);
        assert_eq!(
            c,
            vec![WallpaperCmd::ResumeOutput {
                output: "DP-1".into()
            }]
        );
        // option désactivée pendant la pause : tout reprend
        let c = p.diff(&set(&[]), false);
        assert_eq!(
            c,
            vec![WallpaperCmd::ResumeOutput {
                output: "HDMI-A-1".into()
            }]
        );
        assert_eq!(p.diff(&set(&[]), true), vec![WallpaperCmd::Pause]);
        assert_eq!(p.diff(&set(&[]), false), vec![WallpaperCmd::Resume]);
    }
}
