//! Thèmes de curseur installés (comme les réglages KDE) et aperçu du pointeur.
//! Un thème est un dossier d'icônes qui contient `cursors/`. L'aperçu lit le format Xcursor.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct CursorTheme {
    /// Nom du dossier : c'est la valeur de `XCURSOR_THEME`.
    pub id: String,
    pub name: String,
    pub pointer: PathBuf,
}

/// Image du curseur : largeur, hauteur, pixels RGBA prémultipliés.
pub struct Pointer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn u32_at(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(o..o.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// Lit le fichier Xcursor et garde l'image dont la taille nominale est la plus proche de `want`.
pub fn parse_xcursor(b: &[u8], want: u32) -> Option<Pointer> {
    if b.get(0..4)? != b"Xcur" {
        return None;
    }
    let (header, ntoc) = (u32_at(b, 4)? as usize, u32_at(b, 12)? as usize);
    let mut best: Option<(u32, usize)> = None; // (écart, position)
    for i in 0..ntoc.min(4096) {
        let e = header.checked_add(i.checked_mul(12)?)?;
        if u32_at(b, e)? == 0xfffd_0002 {
            let size = u32_at(b, e + 4)?;
            let gap = size.abs_diff(want);
            if best.is_none_or(|(g, _)| gap < g) {
                best = Some((gap, u32_at(b, e + 8)? as usize));
            }
        }
    }
    let p = best?.1;
    let (w, h) = (
        u32_at(b, p.checked_add(16)?)?,
        u32_at(b, p.checked_add(20)?)?,
    );
    if w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for i in 0..(w * h) as usize {
        let argb = u32_at(b, p.checked_add(36)?.checked_add(i * 4)?)?;
        rgba.extend([
            (argb >> 16) as u8,
            (argb >> 8) as u8,
            argb as u8,
            (argb >> 24) as u8,
        ]);
    }
    Some(Pointer {
        width: w,
        height: h,
        rgba,
    })
}

fn pretty_name(index: &str) -> Option<String> {
    let mut inside = false;
    for l in index.lines().map(str::trim) {
        if l.starts_with('[') {
            inside = l == "[Icon Theme]";
        } else if inside {
            if let Some(v) = l.strip_prefix("Name=") {
                return Some(v.trim().to_string()).filter(|n| !n.is_empty());
            }
        }
    }
    None
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Parcourt les dossiers d'icônes dans l'ordre de priorité ; le premier thème d'un nom gagne.
pub fn list(dirs: &[PathBuf]) -> Vec<CursorTheme> {
    let mut out: Vec<CursorTheme> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            let cursors = e.path().join("cursors");
            // Sans fichier pointeur lisible, l'aperçu est impossible : on ne propose pas le thème.
            let pointer = ["left_ptr", "default", "arrow"]
                .iter()
                .map(|n| cursors.join(n))
                .find(|p| p.is_file());
            let Some(pointer) = pointer else { continue };
            if !valid_id(&id) || out.iter().any(|t| t.id == id) {
                continue;
            }
            let name = std::fs::read_to_string(e.path().join("index.theme"))
                .ok()
                .and_then(|s| pretty_name(&s))
                .unwrap_or_else(|| id.clone());
            out.push(CursorTheme { id, name, pointer });
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

pub fn default_dirs(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".local/share/icons"),
        home.join(".icons"),
        PathBuf::from("/usr/local/share/icons"),
        PathBuf::from("/usr/share/icons"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xcur(images: &[(u32, u32, u32, u32)]) -> Vec<u8> {
        // (taille nominale, largeur, hauteur, pixel ARGB)
        let mut b = Vec::new();
        for v in [0x7275_6358u32, 16, 1, images.len() as u32] {
            b.extend(v.to_le_bytes());
        }
        let mut pos = 16 + 12 * images.len() as u32;
        for (n, w, h, _) in images {
            for v in [0xfffd_0002u32, *n, pos] {
                b.extend(v.to_le_bytes());
            }
            pos += 36 + w * h * 4;
        }
        for (n, w, h, px) in images {
            for v in [36u32, 0xfffd_0002, *n, 1, *w, *h, 0, 0, 0] {
                b.extend(v.to_le_bytes());
            }
            for _ in 0..w * h {
                b.extend(px.to_le_bytes());
            }
        }
        b
    }

    #[test]
    fn picks_nearest_size_and_converts_argb() {
        let b = xcur(&[(24, 1, 1, 0xff10_2030), (48, 2, 2, 0x8001_0203)]);
        let p = parse_xcursor(&b, 32).unwrap(); // 24 (écart 8) bat 48 (écart 16)
        assert_eq!((p.width, p.height), (1, 1));
        assert_eq!(p.rgba, vec![0x10, 0x20, 0x30, 0xff]);
        let p = parse_xcursor(&b, 64).unwrap();
        assert_eq!((p.width, p.rgba[3]), (2, 0x80));
    }

    #[test]
    fn garbage_never_panics() {
        assert!(parse_xcursor(b"", 24).is_none());
        assert!(parse_xcursor(b"Xcur", 24).is_none());
        let mut b = xcur(&[(24, 2, 2, 0xffff_ffff)]);
        b.truncate(60);
        assert!(parse_xcursor(&b, 24).is_none());
    }

    #[test]
    fn lists_only_themes_with_a_pointer() {
        let d = std::env::temp_dir().join(format!("hs-cur-{}", std::process::id()));
        let good = d.join("Good/cursors");
        std::fs::create_dir_all(&good).unwrap();
        std::fs::write(good.join("left_ptr"), xcur(&[(24, 1, 1, 0)])).unwrap();
        std::fs::write(
            d.join("Good/index.theme"),
            "[Icon Theme]\nName=Joli curseur\n",
        )
        .unwrap();
        std::fs::create_dir_all(d.join("Icons-only/apps")).unwrap();
        std::fs::create_dir_all(d.join("Bad name/cursors")).unwrap();
        let t = list(std::slice::from_ref(&d));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(t.len(), 1);
        assert_eq!(
            (t[0].id.as_str(), t[0].name.as_str()),
            ("Good", "Joli curseur")
        );
    }
}
