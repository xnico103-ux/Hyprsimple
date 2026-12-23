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

/// Contenu de la sauvegarde la plus récente qui diffère du fichier actuel : appliquer deux fois
/// le même réglage ne doit pas donner un retour arrière sans effet.
pub fn previous_state(backups: &Path, target: &Path) -> Option<String> {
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
    let current = fs::read_to_string(target).ok();
    files
        .iter()
        .rev()
        .filter_map(|p| fs::read_to_string(p).ok())
        .find(|text| Some(text) != current.as_ref())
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

    // Fichier absent (première installation) ≠ fichier illisible : dans le second cas on refuse
    // d'écraser, sinon on ne pourrait plus rien restaurer.
    let previous = match fs::read_to_string(target) {
        Ok(t) => Some(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("lecture de l'ancien état: {e}")),
    };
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
        let restored = match &previous {
            Some(prev) => write_atomic(target, prev).map_err(|e| format!("restauration: {e}")),
            None => match fs::remove_file(target) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    Err(format!("suppression: {e}"))
                }
                _ => Ok(()),
            },
        };
        // On recharge l'ancien état seulement si le fichier a bien été remis en place.
        let reloaded = restored
            .and_then(|()| activate().map_err(|e| format!("rechargement de l'ancien état: {e}")));
        return Err(match reloaded {
            Ok(()) => format!("annulé: {e}"),
            Err(r) => format!("annulé: {e} ; ATTENTION, retour arrière incomplet ({r})"),
        });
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
    fn previous_state_skips_copies_of_the_current_file() {
        let d = temp_dir("prev");
        let (t, b) = (d.join("a.toml"), d.join("bak"));
        let set = |v| apply(&t, v, &b, 5, |_| Ok(()), || Ok(())).unwrap();
        set("v1");
        assert_eq!(previous_state(&b, &t), None);
        set("v2");
        set("v2");
        assert_eq!(previous_state(&b, &t).as_deref(), Some("v1"));
        // Revenir en arrière puis recommencer ramène au réglage quitté.
        set("v1");
        assert_eq!(previous_state(&b, &t).as_deref(), Some("v2"));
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

    #[test]
    fn unreadable_target_is_not_treated_as_absent() {
        let d = temp_dir("unread");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::create_dir(&t).unwrap(); // lecture impossible, mais le chemin existe
        let r = apply(&t, "v1", &b, 5, |_| Ok(()), || Ok(()));
        assert!(r.unwrap_err().contains("lecture de l'ancien état"));
        assert!(t.is_dir());
    }

    #[test]
    fn failed_reload_of_old_state_is_reported() {
        let d = temp_dir("rb2");
        let (t, b) = (d.join("a.lua"), d.join("bak"));
        fs::write(&t, "v1").unwrap();
        let r = apply(
            &t,
            "v2",
            &b,
            5,
            |_| Ok(()),
            || Err("toujours refusé".into()),
        );
        let e = r.unwrap_err();
        assert!(e.contains("retour arrière incomplet"), "{e}");
        assert_eq!(fs::read_to_string(&t).unwrap(), "v1");
    }
}
