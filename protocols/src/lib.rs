//! API commune de Hyprsimple : messages JSON (un par ligne) sur des sockets Unix.
//!
//! Trois canaux, tous sous `$XDG_RUNTIME_DIR/hyprsimple/` :
//! - `core.sock` : les widgets (et l'interface) parlent au gestionnaire central ;
//! - `wallpaper.sock` : le gestionnaire commande le moteur de fond d'écran ;
//! - un widget peut être totalement indépendant : seul `Hello`/`Update` est requis.
//!
//! Chaque ligne fait au plus [`MAX_LINE`] octets : une ligne plus longue est refusée.
pub mod config;
pub mod fs;
pub mod palette;
pub mod proc;
mod theme_cfg;
pub mod themes;
pub mod wallpaper_store;
pub mod widget;

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Version de l'API. Incrémentée à chaque changement incompatible.
pub const API_VERSION: u32 = 1;
/// Taille maximale d'une ligne JSON (protège le cœur d'un widget fou).
pub const MAX_LINE: usize = 64 * 1024;

/// Widget → cœur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Message {
    /// Un widget se présente (à envoyer en premier).
    Hello {
        widget: String,
        #[serde(default)]
        api: u32,
    },
    /// Nouveau contenu à afficher (texte, avec classe CSS optionnelle).
    Update {
        widget: String,
        text: String,
        #[serde(default)]
        class: Option<String>,
    },
    /// Le widget s'arrête proprement.
    Bye { widget: String },
}

/// Interface / outils → cœur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Status,
    /// Recharge tous les composants (validation puis application, rollback si échec).
    Reload,
    /// Active un profil (`""` = racine).
    SetProfile {
        name: String,
    },
    /// Écrit un composant (`wallpaper`, `theme`, `hyprland`, `bar`, `core`) avec validation,
    /// sauvegarde et rollback.
    Apply {
        component: String,
        toml: String,
    },
    /// Restaure la sauvegarde la plus récente d'un composant.
    Rollback {
        component: String,
    },
    ListWidgets,
    /// Abonnement : le cœur envoie une ligne `Response::Widget` à chaque changement
    /// (aucun polling), jusqu'à fermeture de la connexion.
    Watch {
        widget: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Error { message: String },
    Status(Status),
    Widgets { widgets: Vec<WidgetInfo> },
    Widget(WidgetInfo),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Status {
    pub api: u32,
    pub profile: String,
    pub hyprland: bool,
    pub wallpaper_running: bool,
    pub fullscreen: bool,
    pub widgets: Vec<WidgetInfo>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WidgetInfo {
    pub name: String,
    pub text: String,
    pub class: Option<String>,
}

/// Cœur → moteur de fond d'écran.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WallpaperCmd {
    /// Suspend tout rendu et tout décodage (plein écran, écrans éteints).
    Pause,
    Resume,
    /// Suspend un seul écran (nom de sortie Wayland, ex. `DP-1`).
    PauseOutput {
        output: String,
    },
    ResumeOutput {
        output: String,
    },
    /// Relit `wallpaper.toml`.
    Reload,
    /// Arrêt propre (libère les ressources GL et le socket).
    Quit,
    /// Demande ce qui est affiché : une ligne `WallpaperStatus` répond sur la même connexion.
    Status,
}

/// Moteur de fond d'écran → interface : ce qui est affiché sur chaque écran.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct WallpaperStatus {
    pub screens: Vec<ScreenMedia>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ScreenMedia {
    pub output: String,
    /// Fichier affiché ; vide pour le fond uni.
    pub path: String,
    /// `false` : fichier illisible, remplacé par le fond uni.
    pub readable: bool,
    pub media: Media,
}

/// Ce que le moteur sait de la source chargée.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Media {
    /// Résolution du fichier en pixels (pas celle de l'écran).
    pub size: Option<(u32, u32)>,
    /// Vidéo seulement : le décodeur réellement utilisé.
    pub decoder: Option<Decoder>,
    /// Précision sur la façon d'afficher (chemin des images vidéo, shader).
    pub route: Option<String>,
    /// Fond dynamique seulement : couleur du voyant des réglages.
    pub health: Option<Health>,
}

/// État d'un fond dynamique, du meilleur au pire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    /// Le travail est fait par la carte graphique.
    Hardware,
    /// Le processeur décode ou recopie les images.
    Software,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Decoder {
    pub name: String,
    pub hardware: bool,
}

/// Dossier des sockets Hyprsimple (créé en 0700 par le premier qui en a besoin).
pub fn runtime_dir() -> PathBuf {
    let base = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(base).join("hyprsimple")
}
/// Socket du gestionnaire central.
pub fn socket_path() -> PathBuf {
    runtime_dir().join("core.sock")
}
/// Socket de commande du moteur de fond d'écran.
pub fn wallpaper_socket_path() -> PathBuf {
    runtime_dir().join("wallpaper.sock")
}

/// Crée le dossier des sockets avec des droits restreints.
/// Nom de fichier temporaire unique (processus + compteur + horloge) à côté de `path`,
/// pour écrire puis renommer sans que deux écritures simultanées se partagent un `.tmp`.
pub fn unique_tmp(path: &std::path::Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}.{n}.{t}.tmp", std::process::id()))
}

pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let d = runtime_dir();
    std::fs::create_dir_all(&d)?;
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
    Ok(d)
}

/// Verrou d'instance unique : tant qu'il est tenu, aucun autre exemplaire ne le prend.
/// Repose sur un socket Unix (libéré par le noyau si le processus meurt).
pub struct InstanceLock {
    _listener: std::os::unix::net::UnixListener,
    path: PathBuf,
}

impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Prend le verrou `name` ; `Ok(None)` si un autre exemplaire vivant le tient déjà.
pub fn single_instance(name: &str) -> std::io::Result<Option<InstanceLock>> {
    use std::os::unix::net::{UnixListener, UnixStream};
    let path = ensure_runtime_dir()?.join(format!("{name}.lock"));
    for _ in 0..2 {
        match UnixListener::bind(&path) {
            Ok(l) => return Ok(Some(InstanceLock { _listener: l, path })),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                if UnixStream::connect(&path).is_ok() {
                    return Ok(None);
                }
                let _ = std::fs::remove_file(&path); // reste d'un processus mort
            }
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_instance_excludes_second() {
        let dir = std::env::temp_dir().join(format!("hs-lock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("XDG_RUNTIME_DIR", &dir);
        let a = single_instance("t").unwrap();
        assert!(a.is_some());
        assert!(single_instance("t").unwrap().is_none());
        drop(a);
        assert!(single_instance("t").unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn message_roundtrip() {
        let m = Message::Update {
            widget: "clock".into(),
            text: "12:00".into(),
            class: None,
        };
        let json = serde_json::to_string(&m).unwrap();
        assert!(json.contains("\"type\":\"update\""));
        assert_eq!(serde_json::from_str::<Message>(&json).unwrap(), m);
    }

    #[test]
    fn old_minimal_hello_still_parses() {
        let m: Message = serde_json::from_str(r#"{"type":"hello","widget":"x"}"#).unwrap();
        assert_eq!(
            m,
            Message::Hello {
                widget: "x".into(),
                api: 0
            }
        );
    }

    #[test]
    fn request_and_response_roundtrip() {
        let r = Request::Apply {
            component: "theme".into(),
            toml: "x = 1".into(),
        };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<Request>(&j).unwrap(), r);
        let s = Response::Status(Status {
            api: API_VERSION,
            ..Default::default()
        });
        let j = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Response>(&j).unwrap(), s);
    }

    #[test]
    fn wallpaper_cmd_wire_format() {
        let j = serde_json::to_string(&WallpaperCmd::Pause).unwrap();
        assert_eq!(j, r#"{"type":"pause"}"#);
        let j = serde_json::to_string(&WallpaperCmd::PauseOutput {
            output: "DP-1".into(),
        })
        .unwrap();
        assert_eq!(j, r#"{"type":"pause_output","output":"DP-1"}"#);
    }
}
