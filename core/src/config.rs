use serde::Deserialize;
use std::path::PathBuf;

#[derive(Debug, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub wallpaper: Wallpaper,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    pub path: Option<String>,
    pub fps: u32,
}

impl Default for Wallpaper {
    fn default() -> Self {
        Self {
            path: None,
            fps: 30,
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_default();
        PathBuf::from(home).join(".config/hyprsimple/config.toml")
    }

    /// Charge et valide. Une config absente donne les valeurs par défaut.
    pub fn load() -> Result<Self, String> {
        let Ok(text) = std::fs::read_to_string(Self::path()) else {
            return Ok(Self::default());
        };
        let cfg: Config = toml::from_str(&text).map_err(|e| e.to_string())?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), String> {
        if !(1..=240).contains(&self.wallpaper.fps) {
            return Err("wallpaper.fps doit être entre 1 et 240".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_valid() {
        assert!(Config::default().validate().is_ok());
    }

    #[test]
    fn rejects_bad_fps() {
        let cfg: Config = toml::from_str("[wallpaper]\nfps = 0").unwrap();
        assert!(cfg.validate().is_err());
    }
}
