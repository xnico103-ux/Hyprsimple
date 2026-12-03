//! API commune de Hyprsimple : messages JSON (un par ligne) sur des sockets Unix.
//!
//! Trois canaux, tous sous `$XDG_RUNTIME_DIR/hyprsimple/` :
//! - `core.sock` : les widgets (et l'interface) parlent au gestionnaire central ;
//! - `wallpaper.sock` : le gestionnaire commande le moteur de fond d'écran ;
//! - un widget peut être totalement indépendant : seul `Hello`/`Update` est requis.
//!
//! Chaque ligne fait au plus [`MAX_LINE`] octets : une ligne plus longue est refusée.
pub mod config;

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
pub fn ensure_runtime_dir() -> std::io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let d = runtime_dir();
    std::fs::create_dir_all(&d)?;
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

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
