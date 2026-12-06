//! Emplacements des fichiers. Un seul endroit décide où tout vit.
//!
//! - `core.toml` est toujours à la racine de `~/.config/hyprsimple/` ;
//! - les autres composants sont à la racine, ou dans `profiles/<nom>/` si un profil est actif ;
//! - les fichiers générés (Lua pour Hyprland, config et CSS d'Ironbar) ne sont jamais édités à la main.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    /// Fichier Lua inclus par `hyprland.lua` : `require("hyprsimple/generated")`.
    pub hypr_generated: PathBuf,
}

impl Paths {
    pub fn from_env() -> Self {
        let root = protocols::config::config_dir();
        let hypr_dir = root
            .parent()
            .map_or_else(|| PathBuf::from("hypr"), |p| p.join("hypr"));
        Self {
            root,
            hypr_generated: hypr_dir.join("hyprsimple/generated.lua"),
        }
    }

    /// Chemins sous un dossier arbitraire (tests).
    #[cfg(test)]
    pub fn under(dir: &Path) -> Self {
        Self {
            root: dir.join("hyprsimple"),
            hypr_generated: dir.join("hypr/hyprsimple/generated.lua"),
        }
    }

    pub fn component_dir(&self, profile: &str) -> PathBuf {
        if profile.is_empty() {
            self.root.clone()
        } else {
            self.root.join("profiles").join(profile)
        }
    }

    pub fn profile_exists(&self, profile: &str) -> bool {
        profile.is_empty() || self.root.join("profiles").join(profile).is_dir()
    }

    pub fn backups(&self, dir: &Path) -> PathBuf {
        dir.join(".backups")
    }

    pub fn ironbar_config(&self) -> PathBuf {
        self.root.join("generated/ironbar.toml")
    }
    pub fn hyprlock_config(&self) -> PathBuf {
        self.root.join("generated/hyprlock.conf")
    }
    pub fn hypridle_config(&self) -> PathBuf {
        self.root.join("generated/hypridle.conf")
    }
    pub fn fuzzel_config(&self) -> PathBuf {
        self.root.join("generated/fuzzel.ini")
    }
    pub fn ironbar_css(&self) -> PathBuf {
        self.root.join("generated/ironbar.css")
    }
}
