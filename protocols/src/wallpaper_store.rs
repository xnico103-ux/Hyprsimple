//! Copie des fonds d'écran dans le dossier de données de Hyprsimple : le fond est lu depuis la
//! copie, donc déplacer, renommer ou supprimer l'original (clé USB, Téléchargements) ne casse rien.

use crate::config::WallpaperCfg;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// `~/.local/share/hyprsimple` (ou `$XDG_DATA_HOME/hyprsimple`).
fn data_root() -> PathBuf {
    let base = std::env::var("XDG_DATA_HOME")
        .ok()
        .filter(|x| !x.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
        });
    base.join("hyprsimple")
}

pub fn store_dir() -> PathBuf {
    data_root().join("wallpapers")
}

/// Nom de la copie : nom d'origine nettoyé + empreinte (chemin, taille, date) ; deux fichiers de
/// même nom ne s'écrasent pas, et un fichier modifié est recopié.
fn copy_name(src: &Path, meta: &std::fs::Metadata) -> String {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    meta.len().hash(&mut h);
    if let Ok(t) = meta.modified() {
        t.hash(&mut h);
    }
    let clean = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect()
    };
    let stem = clean(src.file_stem().and_then(|s| s.to_str()).unwrap_or("fond"));
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(clean)
        .filter(|e| !e.is_empty());
    match ext {
        Some(e) => format!("{stem}-{:08x}.{e}", h.finish() as u32),
        None => format!("{stem}-{:08x}", h.finish() as u32),
    }
}

/// Copie `src` dans `dir` (une seule fois : même nom = même fichier) et rend le chemin de la copie.
fn import_file(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    let meta = std::fs::metadata(src).map_err(|e| format!("{} : {e}", src.display()))?;
    if !meta.is_file() {
        return Err(format!("{} n'est pas un fichier", src.display()));
    }
    let dest = dir.join(copy_name(src, &meta));
    if std::fs::metadata(&dest).is_ok_and(|m| m.len() == meta.len()) {
        return Ok(dest);
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{} : {e}", dir.display()))?;
    // Copie sous un nom provisoire puis renommage : jamais de fichier à moitié copié sous le bon nom.
    let tmp = dir.join(format!(".copie-{}", std::process::id()));
    std::fs::copy(src, &tmp).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("copie de {} : {e}", src.display())
    })?;
    std::fs::rename(&tmp, &dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("copie de {} : {e}", src.display())
    })?;
    Ok(dest)
}

/// Remplace chaque chemin du fond par sa copie (fond par défaut et écrans). Les fichiers déjà
/// dans le dossier de données de Hyprsimple (copies, packs de thème) restent tels quels.
pub fn import_all(cfg: &mut WallpaperCfg, dir: &Path, root: &Path) -> Result<(), String> {
    let mut sources = vec![&mut cfg.default];
    sources.extend(cfg.outputs.values_mut());
    for s in sources {
        let Some(p) = s.path.clone() else { continue };
        let p = PathBuf::from(&p);
        if p.starts_with(root) || !p.is_absolute() {
            continue;
        }
        s.path = Some(import_file(&p, dir)?.display().to_string());
    }
    Ok(())
}

/// Chemins de fond d'une configuration.
pub fn paths_of(cfg: &WallpaperCfg) -> Vec<PathBuf> {
    std::iter::once(&cfg.default)
        .chain(cfg.outputs.values())
        .filter_map(|s| s.path.as_deref().map(PathBuf::from))
        .collect()
}

/// Supprime les copies que ni la configuration courante ni la précédente (retour en arrière)
/// n'utilisent : sinon les vidéos s'accumuleraient.
pub fn prune(dir: &Path, keep: &[PathBuf]) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_file() && !keep.contains(&p) {
            let _ = std::fs::remove_file(&p);
        }
    }
}

/// Étape de `apply` : copie les fonds hors du dossier de données, renvoie le texte à écrire.
pub fn prepare(text: &str, previous: &WallpaperCfg) -> Result<String, String> {
    use crate::config::Component;
    let mut cfg = WallpaperCfg::parse(text)?;
    let (dir, root) = (store_dir(), data_root());
    import_all(&mut cfg, &dir, &root)?;
    let mut keep = paths_of(&cfg);
    keep.extend(paths_of(previous));
    prune(&dir, &keep);
    cfg.render()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-wp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn copies_once_and_original_can_disappear() {
        let t = tmp("copy");
        let src = t.join("Mon fond (1).png");
        std::fs::write(&src, b"abc").unwrap();
        let dir = t.join("store");
        let a = import_file(&src, &dir).unwrap();
        let b = import_file(&src, &dir).unwrap();
        assert_eq!(a, b);
        std::fs::remove_file(&src).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), b"abc");
        assert!(a.extension().is_some_and(|e| e == "png"));
        assert!(!a.file_name().unwrap().to_string_lossy().contains(' '));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn same_name_different_folders_do_not_clash() {
        let t = tmp("clash");
        for d in ["a", "b"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
            std::fs::write(t.join(d).join("f.png"), d.as_bytes()).unwrap();
        }
        let dir = t.join("store");
        let a = import_file(&t.join("a/f.png"), &dir).unwrap();
        let b = import_file(&t.join("b/f.png"), &dir).unwrap();
        assert_ne!(a, b);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn managed_and_missing_files() {
        let t = tmp("managed");
        let root = t.join("data");
        let dir = root.join("wallpapers");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("x.png"), b"1").unwrap();
        let mut cfg = WallpaperCfg::default();
        cfg.default.path = Some(dir.join("x.png").display().to_string());
        import_all(&mut cfg, &dir, &root).unwrap();
        assert_eq!(
            cfg.default.path,
            Some(dir.join("x.png").display().to_string())
        );
        cfg.default.path = Some(t.join("absent.png").display().to_string());
        assert!(import_all(&mut cfg, &dir, &root).is_err());
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn prune_keeps_listed_files() {
        let t = tmp("prune");
        std::fs::write(t.join("keep.png"), b"1").unwrap();
        std::fs::write(t.join("old.png"), b"1").unwrap();
        prune(&t, &[t.join("keep.png")]);
        assert!(t.join("keep.png").exists() && !t.join("old.png").exists());
        let _ = std::fs::remove_dir_all(&t);
    }
}
