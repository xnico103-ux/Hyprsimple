//! Applique une modification : par le cœur s'il tourne, sinon directement sur disque.
use crate::client::{request_at, ClientError};
use crate::model::Comp;
use crate::store;
use protocols::{Request, Response, Status};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Env {
    /// Dossier de configuration (`~/.config/hyprsimple`).
    pub root: PathBuf,
    /// Socket du gestionnaire central.
    pub sock: PathBuf,
    pub keep_backups: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Core,
    Disk,
}

impl Via {
    pub fn label(self) -> &'static str {
        match self {
            Via::Core => "appliqué par le gestionnaire",
            Via::Disk => "écrit sur disque (gestionnaire non lancé)",
        }
    }
}

impl Env {
    pub fn from_system() -> Env {
        Env {
            root: protocols::config::config_dir(),
            sock: protocols::socket_path(),
            keep_backups: 10,
        }
    }

    pub fn status(&self) -> Option<Status> {
        match request_at(&self.sock, &Request::Status) {
            Ok(Response::Status(s)) => Some(s),
            _ => None,
        }
    }

    /// Le cœur valide, sauvegarde, applique et annule en cas d'échec. S'il est
    /// injoignable, on écrit nous-mêmes (validation + sauvegarde + atomique).
    /// Une erreur renvoyée par le cœur n'entraîne jamais de repli.
    pub fn apply(&self, profile: &str, comp: Comp, toml: &str) -> Result<Via, String> {
        let req = Request::Apply {
            component: comp.name().into(),
            toml: toml.into(),
        };
        match request_at(&self.sock, &req) {
            Ok(Response::Ok) => Ok(Via::Core),
            Ok(Response::Error { message }) => Err(message),
            Ok(_) => Err("réponse inattendue du gestionnaire".into()),
            Err(ClientError::Failed(e)) => Err(format!("gestionnaire: {e}")),
            Err(ClientError::Unreachable(_)) => {
                let dir = store::dir_for(&self.root, comp, profile);
                // Même copie du fond que le cœur : sans lui, le fichier d'origine serait lu.
                let prepared;
                let toml = if comp == Comp::Wallpaper {
                    let prev = <protocols::config::WallpaperCfg as protocols::config::Component>::load_from(&dir).unwrap_or_default();
                    prepared = protocols::wallpaper_store::prepare(toml, &prev)?;
                    prepared.as_str()
                } else {
                    toml
                };
                store::write_component(&dir, comp, toml, self.keep_backups)?;
                Ok(Via::Disk)
            }
        }
    }

    /// Remet le réglage d'avant le dernier changement. Seul le cœur sait le faire.
    pub fn rollback(&self, comp: Comp) -> Result<(), String> {
        let req = Request::Rollback {
            component: comp.name().into(),
        };
        match request_at(&self.sock, &req) {
            Ok(Response::Ok) => Ok(()),
            Ok(Response::Error { message }) => Err(message),
            Ok(_) => Err("réponse inattendue du gestionnaire".into()),
            Err(ClientError::Failed(e)) => Err(format!("gestionnaire: {e}")),
            Err(ClientError::Unreachable(_)) => Err("le gestionnaire n'est pas lancé".into()),
        }
    }

    /// Active un profil (`core.toml` change de profil, le cœur recharge).
    pub fn activate_profile(&self, name: &str, core_toml: &str) -> Result<Via, String> {
        match request_at(&self.sock, &Request::SetProfile { name: name.into() }) {
            Ok(Response::Ok) => Ok(Via::Core),
            Ok(Response::Error { message }) => Err(message),
            Ok(_) => Err("réponse inattendue du gestionnaire".into()),
            Err(ClientError::Failed(e)) => Err(format!("gestionnaire: {e}")),
            Err(ClientError::Unreachable(_)) => {
                store::write_component(&self.root, Comp::Core, core_toml, self.keep_backups)?;
                Ok(Via::Disk)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::config::{Component, ThemeCfg};
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    fn env(tag: &str) -> Env {
        let root = std::env::temp_dir().join(format!("hs-svc-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Env {
            sock: root.join("core.sock"),
            root,
            keep_backups: 3,
        }
    }

    #[test]
    fn falls_back_to_disk_when_core_absent() {
        let e = env("disk");
        let t = ThemeCfg::default().render().unwrap();
        assert_eq!(e.apply("", Comp::Theme, &t), Ok(Via::Disk));
        assert!(e.root.join("theme.toml").exists());
        assert!(e
            .apply("", Comp::Theme, "accent = 'x'")
            .unwrap_err()
            .starts_with("invalide"));
        assert!(e.status().is_none());
        // profil actif : le fichier va dans le dossier du profil
        assert_eq!(e.apply("jeu", Comp::Theme, &t), Ok(Via::Disk));
        assert!(e.root.join("profiles/jeu/theme.toml").exists());
    }

    #[test]
    fn core_error_never_falls_back() {
        let e = env("err");
        let l = UnixListener::bind(&e.sock).unwrap();
        let th = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = String::new();
            BufReader::new(s.try_clone().unwrap())
                .read_line(&mut got)
                .unwrap();
            s.write_all(b"{\"type\":\"error\",\"message\":\"annul\xc3\xa9: refus\xc3\xa9\"}\n")
                .unwrap();
            got
        });
        let t = ThemeCfg::default().render().unwrap();
        assert_eq!(e.apply("", Comp::Theme, &t), Err("annulé: refusé".into()));
        assert!(!e.root.join("theme.toml").exists());
        assert!(th.join().unwrap().contains("\"type\":\"apply\""));
    }

    #[test]
    fn core_ok() {
        let e = env("ok");
        let l = UnixListener::bind(&e.sock).unwrap();
        let th = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = String::new();
            BufReader::new(s.try_clone().unwrap())
                .read_line(&mut got)
                .unwrap();
            s.write_all(b"{\"type\":\"ok\"}\n").unwrap();
        });
        assert_eq!(e.apply("", Comp::Bar, "height = 40"), Ok(Via::Core));
        th.join().unwrap();
        assert!(!e.root.join("bar.toml").exists(), "c'est le cœur qui écrit");
    }
}
