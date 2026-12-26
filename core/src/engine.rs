//! Chargement, génération et application des configurations.
//!
//! Règle : un composant cassé n'arrête jamais les autres. Au chargement on retombe sur les
//! valeurs par défaut du seul composant fautif (avec un avertissement) ; à l'application,
//! tout changement est validé, sauvegardé, activé, puis annulé si l'activation échoue.
use crate::{fuzzel, hypr, hyprlock, idle, ironbar, lua, paths::Paths, store};
use protocols::config::{BarCfg, Component, CoreCfg, HyprlandCfg, ThemeCfg, WallpaperCfg};
use protocols::WallpaperCmd;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Default)]
pub struct Loaded {
    pub core: CoreCfg,
    pub wallpaper: WallpaperCfg,
    pub theme: ThemeCfg,
    pub hyprland: HyprlandCfg,
    pub bar: BarCfg,
    pub warnings: Vec<String>,
}

impl Loaded {
    /// Widgets à faire tourner : uniquement ceux que la barre affiche (`widget:<nom>`).
    /// Ajouter un widget à la barre suffit à le démarrer, et le retirer l'arrête ; `widgets` de
    /// `core.toml` (ancien réglage) n'est plus lu, pour ne rien lancer d'inutilisé.
    pub fn wanted_widgets(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for m in self
            .bar
            .left
            .iter()
            .chain(&self.bar.center)
            .chain(&self.bar.right)
        {
            if let Some(n) = m.strip_prefix("widget:") {
                if !v.iter().any(|x| x == n) {
                    v.push(n.to_string());
                }
            }
        }
        v
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comp {
    Core,
    Wallpaper,
    Theme,
    Hyprland,
    Bar,
}

impl Comp {
    pub fn from_name(n: &str) -> Option<Self> {
        Some(match n {
            "core" => Self::Core,
            "wallpaper" => Self::Wallpaper,
            "theme" => Self::Theme,
            "hyprland" => Self::Hyprland,
            "bar" => Self::Bar,
            _ => return None,
        })
    }
    pub fn file(self) -> &'static str {
        match self {
            Self::Core => CoreCfg::FILE,
            Self::Wallpaper => WallpaperCfg::FILE,
            Self::Theme => ThemeCfg::FILE,
            Self::Hyprland => HyprlandCfg::FILE,
            Self::Bar => BarCfg::FILE,
        }
    }
    pub fn validate(self, text: &str) -> Result<(), String> {
        match self {
            Self::Core => CoreCfg::parse(text).map(drop),
            Self::Wallpaper => WallpaperCfg::parse(text).map(drop),
            Self::Theme => ThemeCfg::parse(text).map(drop),
            Self::Hyprland => HyprlandCfg::parse(text).map(drop),
            Self::Bar => BarCfg::parse(text).map(drop),
        }
    }
}

/// Une seule écriture/activation de réglages à la fois (les connexions sont traitées en parallèle).
static APPLY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Exécute une étape de l'application d'un réglage et note dans le journal celles qui durent
/// plus de 200 ms (`journalctl --user -u hyprsimple-core`) : aide à situer une lenteur ou une coupure.
fn timed<T>(step: &str, f: impl FnOnce() -> T) -> T {
    let t = std::time::Instant::now();
    let r = f();
    let ms = t.elapsed().as_millis();
    if ms >= 200 {
        eprintln!("apply : {step} a pris {ms} ms");
    }
    r
}

pub struct Engine {
    pub paths: Paths,
    /// Dossier des sockets de Hyprland, `None` hors session Hyprland.
    pub hypr_dir: Option<PathBuf>,
    pub wallpaper_sock: PathBuf,
    /// Redémarrer le service Ironbar après un changement de barre (désactivé en test).
    pub restart_bar: bool,
}

fn or_default<T: Component>(dir: &Path, warnings: &mut Vec<String>) -> T {
    T::load_from(dir).unwrap_or_else(|e| {
        warnings.push(format!("{e} — valeurs par défaut utilisées"));
        T::default()
    })
}

/// Le fichier n'existe pas (ou ne peut pas exister : un parent n'est pas un dossier).
fn absent(e: &std::io::Error) -> bool {
    matches!(
        e.kind(),
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
    )
}

impl Engine {
    pub fn from_env() -> Self {
        Self {
            paths: Paths::from_env(),
            hypr_dir: hypr::socket_dir(),
            wallpaper_sock: protocols::wallpaper_socket_path(),
            restart_bar: true,
        }
    }

    pub fn load(&self) -> Loaded {
        let mut w = Vec::new();
        let core: CoreCfg = or_default(&self.paths.root, &mut w);
        let dir = if self.paths.profile_exists(&core.profile) {
            self.paths.component_dir(&core.profile)
        } else {
            w.push(format!(
                "profil « {} » introuvable : racine utilisée",
                core.profile
            ));
            self.paths.root.clone()
        };
        Loaded {
            wallpaper: or_default(&dir, &mut w),
            theme: or_default(&dir, &mut w),
            hyprland: or_default(&dir, &mut w),
            bar: or_default(&dir, &mut w),
            core,
            warnings: w,
        }
    }

    fn dir_for(&self, c: Comp, profile: &str) -> PathBuf {
        if c == Comp::Core {
            self.paths.root.clone()
        } else {
            self.paths.component_dir(profile)
        }
    }

    /// Fichiers produits par `generate`.
    fn generated_files(&self) -> Vec<PathBuf> {
        vec![
            self.paths.hypr_generated.clone(),
            self.paths.ironbar_config(),
            self.paths.ironbar_css(),
            self.paths.hyprlock_config(),
            self.paths.fuzzel_config(),
            self.paths.hypridle_config(),
        ]
    }

    /// Écrit les fichiers générés (Lua et Ironbar) depuis l'état courant sur disque.
    /// Prend le verrou global : deux générations ne se croisent jamais.
    pub fn generate(&self) -> Result<Loaded, String> {
        let _guard = APPLY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.generate_locked()
    }

    /// Comme `generate`, pour un appelant qui tient déjà `APPLY_LOCK`.
    fn generate_locked(&self) -> Result<Loaded, String> {
        let l = self.load();
        let mut hypr_lua = lua::generate(&l.theme, &l.hyprland, &l.bar);
        // `~/.config/hypr` : deux niveaux au-dessus de `hyprsimple/generated.lua`.
        let user_dir = self.paths.hypr_generated.ancestors().nth(2);
        if !user_dir.is_some_and(|d| lua::user_has_gestures(d, 2)) {
            hypr_lua.push_str(&lua::gestures());
        }
        if let Some(dir) = &self.hypr_dir {
            hypr_lua.push_str(&crate::modes::pinned_lua_now(dir, &l.hyprland.monitors));
        }
        store::write_atomic(&self.paths.hypr_generated, &hypr_lua)
            .map_err(|e| format!("generated.lua: {e}"))?;
        store::write_atomic(
            &self.paths.ironbar_config(),
            &ironbar::config(&l.bar, &l.theme, l.hyprland.workspace_count),
        )
        .map_err(|e| format!("ironbar.toml: {e}"))?;
        store::write_atomic(
            &self.paths.ironbar_css(),
            &ironbar::css(&l.theme, l.bar.height),
        )
        .map_err(|e| format!("ironbar.css: {e}"))?;
        store::write_atomic(
            &self.paths.hyprlock_config(),
            &hyprlock::config(&l.theme, hyprlock::backdrop(&l.theme).as_deref()),
        )
        .map_err(|e| format!("hyprlock.conf: {e}"))?;
        store::write_atomic(&self.paths.fuzzel_config(), &fuzzel::config(&l.theme))
            .map_err(|e| format!("fuzzel.ini: {e}"))?;
        store::write_atomic(&self.paths.hypridle_config(), &idle::config(&l.core))
            .map_err(|e| format!("hypridle.conf: {e}"))?;
        Ok(l)
    }

    fn reload_hypr(&self) -> Result<(), String> {
        match &self.hypr_dir {
            Some(d) => hypr::reload(d),
            None => Ok(()),
        }
    }

    fn restart_bar(&self) {
        self.restart_unit("hyprsimple-ironbar.service");
    }

    /// Hypridle relit `generated/hypridle.conf` (délais de veille modifiés).
    fn restart_idle(&self) {
        self.restart_unit("hyprsimple-idle.service");
    }

    fn restart_unit(&self, unit: &str) {
        if self.restart_bar {
            // Chaque redémarrage compte pour la limite de démarrages d'systemd (5 par minute) :
            // en réglant un curseur, l'unité passait en échec et la barre disparaissait.
            let _ = protocols::proc::status(
                std::process::Command::new("systemctl").args(["--user", "reset-failed", unit]),
                Duration::from_secs(5),
            );
            match protocols::proc::status(
                std::process::Command::new("systemctl").args(["--user", "restart", unit]),
                Duration::from_secs(15),
            ) {
                Ok(s) if s.success() => {}
                Ok(s) => eprintln!("{unit}: systemctl a échoué ({s})"),
                Err(e) => eprintln!("{unit}: systemctl introuvable: {e}"),
            }
        }
    }

    /// Envoie une commande au moteur de fond d'écran. `Ok(false)` : il ne tourne pas.
    pub fn wallpaper(&self, cmd: &WallpaperCmd) -> std::io::Result<bool> {
        let Ok(mut s) = UnixStream::connect(&self.wallpaper_sock) else {
            return Ok(false);
        };
        s.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut line = serde_json::to_string(cmd).map_err(std::io::Error::other)?;
        line.push('\n');
        s.write_all(line.as_bytes())?;
        Ok(true)
    }

    pub fn wallpaper_running(&self) -> bool {
        UnixStream::connect(&self.wallpaper_sock).is_ok()
    }

    /// Met en place les effets d'un composant déjà écrit sur disque.
    fn activate(&self, c: Comp) -> Result<(), String> {
        match c {
            Comp::Wallpaper => {
                self.wallpaper(&WallpaperCmd::Reload)
                    .map_err(|e| e.to_string())?;
                Ok(())
            }
            Comp::Theme | Comp::Hyprland => {
                timed("génération", || self.generate_locked())?;
                timed("rechargement de Hyprland", || self.reload_hypr())?;
                if c == Comp::Theme {
                    let cfg = self.load();
                    timed("clair/sombre (gsettings)", || {
                        crate::appearance::apply_now(crate::appearance::wants_dark(
                            &cfg.hyprland.app_scheme,
                            &cfg.theme.background,
                        ))
                    });
                }
                // La config d'Ironbar dépend aussi de Hyprland (nombre de bureaux fixes → favoris) :
                // la barre est relancée dans les deux cas pour prendre le fichier régénéré.
                timed("redémarrage de la barre", || self.restart_bar());
                Ok(())
            }
            Comp::Bar => {
                if let Some(pool) = crate::supervisor::WIDGETS.get() {
                    pool.sync(&self.load().wanted_widgets(), crate::widget_command);
                }
                self.generate_locked()?;
                self.restart_bar();
                Ok(())
            }
            Comp::Core => {
                if let Some(pool) = crate::supervisor::WIDGETS.get() {
                    pool.sync(&self.load().wanted_widgets(), crate::widget_command);
                }
                self.generate_locked()?;
                self.reload_hypr()?;
                self.restart_bar();
                self.restart_idle();
                let _ = self.wallpaper(&WallpaperCmd::Reload);
                Ok(())
            }
        }
    }

    /// Valide, sauvegarde, écrit, active ; restaure l'ancien état en cas d'échec.
    pub fn apply(&self, name: &str, text: &str) -> Result<(), String> {
        let _guard = APPLY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.apply_locked(name, text)
    }

    /// Comme `apply`, pour un appelant qui tient déjà `APPLY_LOCK` (lecture-modification-écriture
    /// complète sous le même verrou : rollback, changement de profil).
    fn apply_locked(&self, name: &str, text: &str) -> Result<(), String> {
        let c = Comp::from_name(name).ok_or_else(|| format!("composant inconnu « {name} »"))?;
        let core = CoreCfg::load_from(&self.paths.root).unwrap_or_default();
        let dir = self.dir_for(c, &core.profile);
        let target = dir.join(format!("{}.toml", c.file()));
        let before_cfg = self.load().hyprland;
        let before = before_cfg.window_mode;
        // Le fond d'écran est lu depuis une copie dans le dossier de données, pas depuis l'original.
        let prepared;
        let text = if c == Comp::Wallpaper {
            prepared = protocols::wallpaper_store::prepare(text, &self.load().wallpaper)?;
            prepared.as_str()
        } else {
            text
        };
        store::apply(
            &target,
            text,
            &self.paths.backups(&dir),
            core.backups_kept,
            |t| c.validate(t),
            || self.activate(c),
        )?;
        // Les règles de fenêtre ne concernent que les nouvelles fenêtres : on convertit aussi
        // celles qui sont déjà ouvertes quand le mode change.
        if c == Comp::Hyprland {
            let now = self.load().hyprland;
            // Le curseur se change à chaud : `hyprland.start` ne repasse pas au rechargement.
            if (now.cursor_theme.as_str(), now.cursor_size)
                != (before_cfg.cursor_theme.as_str(), before_cfg.cursor_size)
            {
                crate::cursor::apply_now(&now.cursor_theme, now.cursor_size);
            }
            if now.app_scheme != before_cfg.app_scheme {
                crate::appearance::apply_now(crate::appearance::wants_dark(
                    &now.app_scheme,
                    &self.load().theme.background,
                ));
            }
            let after = now.window_mode;
            if after != before {
                if let Some(d) = &self.hypr_dir {
                    hypr::set_windows_floating(d, after == protocols::config::WindowMode::Floating);
                }
            }
        }
        Ok(())
    }

    /// Restaure la sauvegarde la plus récente d'un composant.
    pub fn rollback(&self, name: &str) -> Result<(), String> {
        let _guard = APPLY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let c = Comp::from_name(name).ok_or_else(|| format!("composant inconnu « {name} »"))?;
        let core = CoreCfg::load_from(&self.paths.root).unwrap_or_default();
        let dir = self.dir_for(c, &core.profile);
        let target = dir.join(format!("{}.toml", c.file()));
        let backups = self.paths.backups(&dir);
        let text = store::previous_state(&backups, &target)
            .ok_or_else(|| "aucun réglage précédent".to_string())?;
        // La copie d'un ancien fond a pu être supprimée : mieux vaut refuser qu'un écran noir.
        if c == Comp::Wallpaper {
            let cfg = WallpaperCfg::parse(&text)?;
            if let Some(p) = protocols::wallpaper_store::paths_of(&cfg)
                .into_iter()
                .find(|p| p.is_absolute() && !p.exists())
            {
                return Err(format!("l'ancien fond n'existe plus : {}", p.display()));
            }
        }
        self.apply_locked(name, &text)
    }

    pub fn set_profile(&self, name: &str) -> Result<(), String> {
        let _guard = APPLY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !self.paths.profile_exists(name) {
            return Err(format!("profil « {name} » inexistant"));
        }
        let mut core = CoreCfg::load_from(&self.paths.root).unwrap_or_default();
        core.profile = name.to_string();
        self.apply_locked("core", &core.render()?)
    }

    pub fn reload_all(&self) -> Result<Loaded, String> {
        let _guard = APPLY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Tous les fichiers générés sont sauvegardés : si Hyprland refuse, on les remet tous.
        let files = self.generated_files();
        // Seule l'absence d'un fichier signifie « à supprimer au retour arrière » : toute autre
        // erreur de lecture (droits, UTF-8…) interrompt avant de toucher à quoi que ce soit.
        let mut old: Vec<Option<String>> = Vec::new();
        for f in &files {
            match std::fs::read_to_string(f) {
                Ok(t) => old.push(Some(t)),
                Err(e) if absent(&e) => old.push(None),
                Err(e) => return Err(format!("lecture de {f:?} avant rechargement: {e}")),
            }
        }
        // Remet tous les fichiers générés dans leur état d'origine (puis recharge Hyprland).
        let restore = |reload: bool| -> Result<(), String> {
            for (f, o) in files.iter().zip(&old) {
                match o {
                    Some(t) => store::write_atomic(f, t).map_err(|e| format!("{f:?}: {e}"))?,
                    None => match std::fs::remove_file(f) {
                        Err(e) if !absent(&e) => return Err(format!("{f:?}: {e}")),
                        _ => {}
                    },
                }
            }
            if reload {
                self.reload_hypr()?;
            }
            Ok(())
        };
        let report = |e: String, back: Result<(), String>| match back {
            Ok(()) => format!("annulé: {e}"),
            Err(r) => format!("annulé: {e} ; ATTENTION, retour arrière incomplet ({r})"),
        };
        // Une erreur de génération (écriture, thème invalide…) peut survenir après que certains
        // fichiers aient déjà été réécrits : on les restaure aussi (Hyprland n'a rien vu).
        let l = match self.generate_locked() {
            Ok(l) => l,
            Err(e) => return Err(report(e, restore(false))),
        };
        // Hyprland valide d'abord ; barre et fond d'écran ne sont touchés qu'ensuite.
        if let Err(e) = self.reload_hypr() {
            return Err(report(e, restore(true)));
        }
        self.restart_bar();
        self.restart_idle();
        let _ = self.wallpaper(&WallpaperCmd::Reload);
        Ok(l)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn bar_widgets_are_started_without_duplicates() {
        let mut l = Loaded::default();
        l.core.widgets = vec!["clock".into()];
        l.bar.left = vec!["workspaces".into(), "widget:battery".into(), "panel".into()];
        l.bar.right = vec!["widget:clock".into()];
        // `core.widgets` (ancien réglage) est ignoré : rien ne tourne hors de la barre.
        assert_eq!(l.wanted_widgets(), ["battery", "clock"]);
    }

    use super::*;
    use std::fs;

    fn engine(tag: &str) -> Engine {
        let d = std::env::temp_dir().join(format!("hs-eng-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Engine {
            paths: Paths::under(&d),
            hypr_dir: None,
            wallpaper_sock: d.join("none.sock"),
            restart_bar: false,
        }
    }

    #[test]
    fn broken_component_falls_back_alone() {
        let e = engine("broken");
        fs::create_dir_all(&e.paths.root).unwrap();
        fs::write(e.paths.root.join("theme.toml"), "accent = 'rouge'").unwrap();
        fs::write(e.paths.root.join("bar.toml"), "height = 40").unwrap();
        let l = e.load();
        assert_eq!(l.theme, ThemeCfg::default());
        assert_eq!(l.bar.height, 40);
        assert_eq!(l.warnings.len(), 1);
    }

    #[test]
    fn apply_writes_generates_and_backs_up() {
        let e = engine("apply");
        e.apply("theme", "rounding = 20").unwrap();
        e.apply("theme", "rounding = 30").unwrap();
        let lua = fs::read_to_string(&e.paths.hypr_generated).unwrap();
        assert!(lua.contains("rounding = 30"));
        assert!(fs::read_to_string(e.paths.ironbar_css())
            .unwrap()
            .contains("30px"));
        let n = fs::read_dir(e.paths.backups(&e.paths.root))
            .unwrap()
            .count();
        assert_eq!(n, 1);
        e.rollback("theme").unwrap();
        assert!(fs::read_to_string(&e.paths.hypr_generated)
            .unwrap()
            .contains("rounding = 20"));
    }

    #[test]
    fn invalid_apply_changes_nothing() {
        let e = engine("invalid");
        e.apply("theme", "rounding = 20").unwrap();
        assert!(e
            .apply("theme", "rounding = 9999")
            .unwrap_err()
            .starts_with("invalide"));
        assert!(e.apply("nope", "").is_err());
        let t = fs::read_to_string(e.paths.root.join("theme.toml")).unwrap();
        assert!(t.contains("20"));
    }

    #[test]
    fn hyprland_refusal_rolls_back_files_and_generated_lua() {
        use std::os::unix::net::UnixListener;
        let mut e = engine("rollback");
        e.apply("theme", "rounding = 20").unwrap();
        let sock_dir = e.paths.root.join("hyprsock");
        fs::create_dir_all(&sock_dir).unwrap();
        let l = UnixListener::bind(sock_dir.join(".socket.sock")).unwrap();
        // Faux Hyprland : refuse tout, deux fois (apply puis rechargement de l'ancien état → ok).
        let t = std::thread::spawn(move || {
            let mut n = 0;
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0u8; 64];
                let len = std::io::Read::read(&mut s, &mut b).unwrap_or(0);
                // La relève des écrans (génération du Lua) n'est pas un rechargement.
                if b[..len].starts_with(b"j/monitors") {
                    let _ = s.write_all(b"[]");
                    continue;
                }
                n += 1;
                let _ = s.write_all(if n == 1 { b"erreur lua" } else { b"ok" });
                if n == 2 {
                    break;
                }
            }
        });
        e.hypr_dir = Some(sock_dir);
        let err = e.apply("theme", "rounding = 30").unwrap_err();
        t.join().unwrap();
        assert!(err.starts_with("annulé"), "{err}");
        assert!(fs::read_to_string(e.paths.root.join("theme.toml"))
            .unwrap()
            .contains("20"));
        assert!(fs::read_to_string(&e.paths.hypr_generated)
            .unwrap()
            .contains("rounding = 20"));
    }

    #[test]
    fn profiles_switch_component_directory() {
        let e = engine("profile");
        let pdir = e.paths.component_dir("jeu");
        fs::create_dir_all(&pdir).unwrap();
        fs::write(pdir.join("theme.toml"), "rounding = 0").unwrap();
        assert!(e.set_profile("inexistant").is_err());
        e.set_profile("jeu").unwrap();
        assert_eq!(e.load().theme.rounding, 0);
        assert!(fs::read_to_string(&e.paths.hypr_generated)
            .unwrap()
            .contains("rounding = 0"));
        e.set_profile("").unwrap();
        assert_eq!(e.load().theme.rounding, ThemeCfg::default().rounding);
    }

    #[test]
    fn reload_all_refusal_restores_every_generated_file() {
        use std::os::unix::net::UnixListener;
        let mut e = engine("reload-rb");
        e.apply("theme", "rounding = 20").unwrap();
        let files = e.generated_files();
        let before: Vec<String> = files
            .iter()
            .map(|f| fs::read_to_string(f).unwrap())
            .collect();
        // Le thème change sur disque ; Hyprland refusera le rechargement qui en découle.
        fs::write(e.paths.root.join("theme.toml"), "rounding = 30").unwrap();
        let sock_dir = e.paths.root.join("hyprsock");
        fs::create_dir_all(&sock_dir).unwrap();
        let l = UnixListener::bind(sock_dir.join(".socket.sock")).unwrap();
        let t = std::thread::spawn(move || {
            let mut n = 0;
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = [0u8; 64];
                let len = std::io::Read::read(&mut s, &mut b).unwrap_or(0);
                // La relève des écrans (génération du Lua) n'est pas un rechargement.
                if b[..len].starts_with(b"j/monitors") {
                    let _ = s.write_all(b"[]");
                    continue;
                }
                n += 1;
                let _ = s.write_all(if n == 1 { b"erreur lua" } else { b"ok" });
                if n == 2 {
                    break;
                }
            }
        });
        e.hypr_dir = Some(sock_dir);
        let err = e.reload_all().unwrap_err();
        t.join().unwrap();
        assert!(err.starts_with("annulé"), "{err}");
        let after: Vec<String> = files
            .iter()
            .map(|f| fs::read_to_string(f).unwrap())
            .collect();
        assert_eq!(before, after, "un fichier généré n'a pas été restauré");
    }

    #[test]
    fn reload_all_generation_error_restores_written_files() {
        let e = engine("reload-gen");
        e.apply("theme", "rounding = 20").unwrap();
        let lua = fs::read_to_string(&e.paths.hypr_generated).unwrap();
        // Le thème change ; `generated` est un fichier : generated.lua est réécrit, puis
        // l'écriture suivante échoue (le dossier ne peut pas être créé).
        fs::write(e.paths.root.join("theme.toml"), "rounding = 30").unwrap();
        let dir = e.paths.root.join("generated");
        fs::remove_dir_all(&dir).unwrap();
        fs::write(&dir, "x").unwrap();
        let err = e.reload_all().unwrap_err();
        assert!(err.starts_with("annulé"), "{err}");
        assert_eq!(fs::read_to_string(&e.paths.hypr_generated).unwrap(), lua);
    }

    #[test]
    fn reload_all_refuses_when_a_generated_file_is_unreadable() {
        let e = engine("reload-unreadable");
        e.apply("theme", "rounding = 20").unwrap();
        let css = e.paths.ironbar_css();
        fs::remove_file(&css).unwrap();
        fs::create_dir_all(&css).unwrap(); // lecture impossible, mais le fichier « existe »
        let lua = fs::read_to_string(&e.paths.hypr_generated).unwrap();
        let err = e.reload_all().unwrap_err();
        assert!(err.contains("lecture"), "{err}");
        assert_eq!(fs::read_to_string(&e.paths.hypr_generated).unwrap(), lua);
    }

    #[test]
    fn reload_all_waits_for_the_global_lock() {
        let e = std::sync::Arc::new(engine("reload-lock"));
        let guard = APPLY_LOCK.lock().unwrap_or_else(|x| x.into_inner());
        let (tx, rx) = std::sync::mpsc::channel();
        let e2 = e.clone();
        std::thread::spawn(move || {
            let _ = e2.reload_all();
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "reload_all s'est exécuté sans le verrou"
        );
        drop(guard);
        assert!(rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn generated_gestures_depend_on_the_users_config() {
        let e = engine("gestures");
        let user = e
            .paths
            .hypr_generated
            .ancestors()
            .nth(2)
            .unwrap()
            .to_path_buf();
        fs::create_dir_all(&user).unwrap();
        e.generate().unwrap();
        let out = || fs::read_to_string(&e.paths.hypr_generated).unwrap();
        assert!(out().contains("hl.gesture"));
        fs::write(user.join("hyprland.lua"), "hl.gesture({ fingers = 3 })\n").unwrap();
        e.generate().unwrap();
        assert!(!out().contains("hl.gesture"));
    }
}
