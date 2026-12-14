//! Petites lectures du système partagées : fichiers INI, dossiers `*.conf.d`, exécutables du PATH.
use std::path::{Path, PathBuf};

/// Valeur de `key` dans `[section]` d'un fichier INI (première occurrence).
pub fn ini(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == format!("[{section}]");
        } else if inside {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// Cherche un exécutable dans le PATH et les dossiers « sbin » (souvent absents du PATH d'un utilisateur).
pub fn find_in_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .chain(["/usr/sbin", "/usr/bin", "/sbin", "/bin"].map(PathBuf::from))
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// Fichiers `*.conf` d'un dossier, triés par nom, avec leur contenu (illisibles : ignorés).
pub fn read_conf_dir(dir: &Path) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "conf"))
        .filter_map(|e| {
            Some((
                e.file_name().to_string_lossy().into_owned(),
                std::fs::read_to_string(e.path()).ok()?,
            ))
        })
        .collect();
    v.sort();
    v
}
