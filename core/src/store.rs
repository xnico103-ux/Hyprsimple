//! Application sûre d'un fichier de config :
//! validation, sauvegarde, écriture atomique, activation, rollback.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Nom unique par appel : deux écritures simultanées ne partagent jamais le même fichier.
    let tmp = protocols::unique_tmp(path);
    let r = fs::write(&tmp, content).and_then(|()| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

fn backup_prefix(target: &Path) -> String {
    format!(
        "{}.",
        target.file_name().unwrap_or_default().to_string_lossy()
    )
}

fn prune(backups: &Path, target: &Path, keep: usize) {
    let prefix = backup_prefix(target);
    let Ok(rd) = fs::read_dir(backups) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
        })
        .collect();
    files.sort(); // horodatage à largeur fixe : ordre alphabétique = ordre chronologique
    let excess = files.len().saturating_sub(keep);
    for old in files.into_iter().take(excess) {
        let _ = fs::remove_file(old);
    }
}

/// Sauvegarde la plus récente de `target`, si elle existe.
pub fn latest_backup(backups: &Path, target: &Path) -> Option<PathBuf> {
    let prefix = backup_prefix(target);
    let mut files: Vec<PathBuf> = fs::read_dir(backups)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(&prefix))
        })
        .collect();
    files.sort();
    files.pop()
}

/// Applique `content` sur `target`.
/// - `validate` refuse un contenu invalide avant toute écriture ;
/// - l'ancien fichier est sauvegardé dans `backups` (les `keep` plus récents sont gardés) ;
/// - `activate` (ex. recharger Hyprland) échoue => l'ancien état est restauré.
pub fn apply(
    target: &Path,
    content: &str,
    backups: &Path,
    keep: usize,
    validate: impl Fn(&str) -> Result<(), String>,
    activate: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    validate(content).map_err(|e| format!("invalide: {e}"))?;

    let previous = fs::read_to_string(target).ok();
    if let Some(prev) = &previous {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let name = format!("{}{nanos:030}.bak", backup_prefix(target));
        write_atomic(&backups.join(name), prev).map_err(|e| format!("sauvegarde: {e}"))?;
        prune(backups, target, keep);
    }

    write_atomic(target, content).map_err(|e| format!("écriture: {e}"))?;

    if let Err(e) = activate() {
        match &previous {
            Some(prev) => {
                let _ = write_atomic(target, prev);
            }
            None => {
                let _ = fs::remove_file(target);
            }
        }
        let _ = activate(); // recharge l'ancien état
        return Err(format!("annulé: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-store-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn applies_and_backs_up() {
        let d = temp_dir("ok");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::write(&t, "v1").unwrap();
        apply(&t, "v2", &b, 5, |_| Ok(()), || Ok(())).unwrap();
        assert_eq!(fs::read_to_string(&t).unwrap(), "v2");
        assert_eq!(fs::read_dir(&b).unwrap().count(), 1);
    }

    #[test]
    fn invalid_content_touches_nothing() {
        let d = temp_dir("inv");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::write(&t, "v1").unwrap();
        let r = apply(
            &t,
            "",
            &b,
            5,
            |c| {
                if c.is_empty() {
                    Err("vide".into())
                } else {
                    Ok(())
                }
            },
            || Ok(()),
        );
        assert!(r.is_err());
        assert_eq!(fs::read_to_string(&t).unwrap(), "v1");
        assert!(!b.exists());
    }

    #[test]
    fn rolls_back_when_activation_fails() {
        let d = temp_dir("rb");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::write(&t, "v1").unwrap();
        let r = apply(
            &t,
            "v2",
            &b,
            5,
            |_| Ok(()),
            || {
                if fs::read_to_string(&t).unwrap() == "v2" {
                    Err("refusé".into())
                } else {
                    Ok(())
                }
            },
        );
        assert!(r.unwrap_err().starts_with("annulé"));
        assert_eq!(fs::read_to_string(&t).unwrap(), "v1");
    }

    #[test]
    fn first_install_rollback_removes_file() {
        let d = temp_dir("new");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        assert!(apply(&t, "v1", &b, 5, |_| Ok(()), || Err("non".into())).is_err());
        assert!(!t.exists());
    }

    #[test]
    fn keeps_only_recent_backups() {
        let d = temp_dir("prune");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::write(&t, "v0").unwrap();
        for i in 1..=6 {
            apply(&t, &format!("v{i}"), &b, 3, |_| Ok(()), || Ok(())).unwrap();
        }
        assert_eq!(fs::read_dir(&b).unwrap().count(), 3);
    }
}
