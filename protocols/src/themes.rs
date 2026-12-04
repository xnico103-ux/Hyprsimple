//! Thèmes installés : fichiers `<nom>.toml`.
//!
//! Les thèmes fournis sont copiés une seule fois dans le dossier de l'utilisateur
//! (`~/.config/hyprsimple/themes/`), d'où on peut les supprimer comme les siens.
//! Une fois cette copie faite (fichier `.seeded`), les dossiers du paquet ne sont plus lus :
//! un thème supprimé ne revient pas.
use crate::config::{config_dir, is_name, Component, ThemeCfg};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MARKER: &str = ".seeded";
/// Mots de la commande `theme` : un thème ne peut pas porter ces noms.
const RESERVED: [&str; 5] = ["list", "seed", "remove", "save", "from-color"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// `true` : fichier de l'utilisateur (supprimable). `false` : thème du paquet pas encore copié.
    pub removable: bool,
}

pub fn user_dir() -> PathBuf {
    config_dir().join("themes")
}

/// Dossiers où le paquet range ses thèmes.
pub fn bundled_dirs() -> Vec<PathBuf> {
    let mut d = Vec::new();
    if let Ok(h) = std::env::var("HOME") {
        d.push(PathBuf::from(h).join(".local/share/hyprsimple/themes"));
    }
    if let Some(p) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        d.push(p.join("../share/hyprsimple/themes"));
        d.push(p.join("../../themes"));
    }
    d
}

fn toml_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let p = e.path();
            let name = p.file_stem()?.to_str()?.to_string();
            (p.extension().is_some_and(|x| x == "toml") && is_name(&name)).then_some((name, p))
        })
        .collect()
}

pub fn list_in(user: &Path, bundled: &[PathBuf]) -> BTreeMap<String, Entry> {
    let mut m = BTreeMap::new();
    for (n, path) in toml_files(user) {
        m.insert(
            n,
            Entry {
                path,
                removable: true,
            },
        );
    }
    if !user.join(MARKER).exists() {
        for d in bundled {
            for (n, path) in toml_files(d) {
                m.entry(n).or_insert(Entry {
                    path,
                    removable: false,
                });
            }
        }
    }
    m
}

pub fn list() -> BTreeMap<String, Entry> {
    list_in(&user_dir(), &bundled_dirs())
}

/// Copie les thèmes du paquet chez l'utilisateur, une seule fois. Retourne le nombre copié.
pub fn seed_in(user: &Path, bundled: &[PathBuf]) -> Result<usize, String> {
    if user.join(MARKER).exists() {
        return Ok(0);
    }
    let found = list_in(user, bundled);
    if !found.values().any(|e| !e.removable) {
        return Ok(0); // rien à copier (paquet introuvable) : on réessaiera plus tard
    }
    std::fs::create_dir_all(user).map_err(|e| format!("{}: {e}", user.display()))?;
    let mut n = 0;
    for (name, e) in found.iter().filter(|(_, e)| !e.removable) {
        let dst = user.join(format!("{name}.toml"));
        std::fs::copy(&e.path, &dst).map_err(|er| format!("{}: {er}", dst.display()))?;
        n += 1;
    }
    std::fs::write(user.join(MARKER), "").map_err(|e| e.to_string())?;
    Ok(n)
}

pub fn seed() -> Result<usize, String> {
    seed_in(&user_dir(), &bundled_dirs())
}

pub fn read(name: &str) -> Result<ThemeCfg, String> {
    let e = list()
        .remove(name)
        .ok_or_else(|| format!("thème inconnu « {name} »"))?;
    let t = std::fs::read_to_string(&e.path).map_err(|er| format!("{}: {er}", e.path.display()))?;
    ThemeCfg::parse(&t).map_err(|er| format!("{name}: {er}"))
}

pub fn remove_in(user: &Path, bundled: &[PathBuf], name: &str) -> Result<(), String> {
    if !is_name(name) {
        return Err(format!("nom de thème invalide « {name} »"));
    }
    match list_in(user, bundled).get(name) {
        None => Err(format!("thème inconnu « {name} »")),
        Some(e) if !e.removable => Err(format!(
            "« {name} » n'est pas encore installé chez toi (lance : hyprsimple-core theme seed)"
        )),
        Some(e) => {
            std::fs::remove_file(&e.path).map_err(|er| format!("{}: {er}", e.path.display()))
        }
    }
}

pub fn remove(name: &str) -> Result<(), String> {
    remove_in(&user_dir(), &bundled_dirs(), name)
}

/// Enregistre un thème (validé) sous `<nom>.toml` chez l'utilisateur.
pub fn save_in(user: &Path, name: &str, theme: &ThemeCfg) -> Result<(), String> {
    if !is_name(name) || RESERVED.contains(&name) {
        return Err(
            "nom de thème : a-z, 0-9, - et _ (hors list, seed, remove, save, from-color)".into(),
        );
    }
    let mut t = theme.clone();
    t.name = name.to_string();
    t.validate()?; // rien n'est écrit si le thème est invalide
    let toml = t.render()?;
    std::fs::create_dir_all(user).map_err(|e| format!("{}: {e}", user.display()))?;
    std::fs::write(user.join(format!("{name}.toml")), toml).map_err(|e| e.to_string())
}

pub fn save(name: &str, theme: &ThemeCfg) -> Result<(), String> {
    save_in(&user_dir(), name, theme)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-themes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn pkg(d: &Path) -> Vec<PathBuf> {
        let p = d.join("pkg");
        std::fs::create_dir_all(&p).unwrap();
        for n in ["a", "b"] {
            std::fs::write(p.join(format!("{n}.toml")), format!("name = '{n}'")).unwrap();
        }
        std::fs::write(p.join("Mauvais Nom.toml"), "").unwrap();
        vec![p]
    }

    #[test]
    fn seed_once_then_delete_sticks() {
        let d = tmp("seed");
        let (user, b) = (d.join("user"), pkg(&d));
        // Avant la copie : visibles mais pas supprimables.
        let l = list_in(&user, &b);
        assert_eq!(l.keys().collect::<Vec<_>>(), ["a", "b"]);
        assert!(l.values().all(|e| !e.removable));
        assert!(remove_in(&user, &b, "a").is_err());

        assert_eq!(seed_in(&user, &b).unwrap(), 2);
        assert_eq!(seed_in(&user, &b).unwrap(), 0, "une seule fois");
        assert!(list_in(&user, &b).values().all(|e| e.removable));

        remove_in(&user, &b, "a").unwrap();
        let l = list_in(&user, &b);
        assert_eq!(
            l.keys().collect::<Vec<_>>(),
            ["b"],
            "un thème supprimé ne revient pas"
        );
        assert!(remove_in(&user, &b, "a").is_err());
        assert!(remove_in(&user, &b, "../x").is_err());
    }

    #[test]
    fn user_theme_wins_and_save_validates() {
        let d = tmp("save");
        let (user, b) = (d.join("user"), pkg(&d));
        let t = ThemeCfg {
            accent: "#ff0000".into(),
            ..Default::default()
        };
        save_in(&user, "a", &t).unwrap();
        let l = list_in(&user, &b);
        assert!(l["a"].removable);
        assert!(save_in(&user, "pas valide", &t).is_err());
        let bad = ThemeCfg {
            rounding: 999,
            ..Default::default()
        };
        assert!(save_in(&user, "x", &bad).is_err());
        assert!(!user.join("x.toml").exists());
    }

    #[test]
    fn nothing_to_seed_without_package() {
        let d = tmp("none");
        assert_eq!(seed_in(&d.join("user"), &[d.join("absent")]).unwrap(), 0);
        assert!(!d.join("user").join(MARKER).exists());
    }
}
