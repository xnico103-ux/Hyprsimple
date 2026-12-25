//! Écriture atomique et rotation des sauvegardes (cœur et hyprset).
use std::fs;
use std::path::{Path, PathBuf};

/// Écrit dans un fichier temporaire puis renomme : jamais de fichier à moitié écrit.
pub fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    // Nom unique par appel : deux écritures simultanées ne partagent jamais le même fichier.
    let tmp = crate::unique_tmp(path);
    let r = fs::write(&tmp, content).and_then(|()| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

/// Garde les `keep` sauvegardes les plus récentes dont le nom commence par `prefix`. Les noms
/// portent un horodatage à largeur fixe : l'ordre alphabétique est l'ordre chronologique.
pub fn prune(backups: &Path, prefix: &str, keep: usize) {
    let Ok(rd) = fs::read_dir(backups) else {
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(prefix))
        })
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(keep);
    for old in files.into_iter().take(excess) {
        let _ = fs::remove_file(old);
    }
}
