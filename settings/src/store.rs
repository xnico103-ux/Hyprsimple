//! Accès disque : chargement par composant, écriture sûre (validation,
//! sauvegarde datée, écriture atomique) et profils.
use crate::model::Comp;
use protocols::config::{is_name, BarCfg, Component, CoreCfg, HyprlandCfg, ThemeCfg, WallpaperCfg};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Toutes les configurations chargées, chaque fichier indépendamment.
pub struct Loaded {
    pub wallpaper: WallpaperCfg,
    pub theme: ThemeCfg,
    pub bar: BarCfg,
    pub hyprland: HyprlandCfg,
    pub core: CoreCfg,
    /// Fichiers illisibles ou invalides (remplacés par les valeurs par défaut à l'écran).
    pub warnings: Vec<String>,
}

/// Dossier qui contient le fichier d'un composant pour un profil donné.
pub fn dir_for(root: &Path, comp: Comp, profile: &str) -> PathBuf {
    if comp.per_profile() && !profile.is_empty() {
        root.join("profiles").join(profile)
    } else {
        root.to_path_buf()
    }
}

fn or_default<T: Default>(r: Result<T, String>, warnings: &mut Vec<String>) -> T {
    r.unwrap_or_else(|e| {
        warnings.push(e);
        T::default()
    })
}

pub fn load(root: &Path) -> Loaded {
    load_as(root, None)
}

/// Comme [`load`], en forçant le profil (`Some("")` = racine) : activation d'un profil.
pub fn load_as(root: &Path, profile: Option<&str>) -> Loaded {
    let mut warnings = Vec::new();
    let mut core = or_default(CoreCfg::load_from(root), &mut warnings);
    if let Some(p) = profile {
        core.profile = p.to_string();
    }
    let dir = dir_for(root, Comp::Theme, &core.profile);
    let wallpaper = or_default(WallpaperCfg::load_from(&dir), &mut warnings);
    let theme = or_default(ThemeCfg::load_from(&dir), &mut warnings);
    let bar = or_default(BarCfg::load_from(&dir), &mut warnings);
    let hyprland = or_default(HyprlandCfg::load_from(&dir), &mut warnings);
    Loaded {
        wallpaper,
        theme,
        bar,
        hyprland,
        core,
        warnings,
    }
}

/// Date UTC `AAAAMMJJ-HHMMSS-mmm` (largeur fixe : l'ordre alphabétique est chronologique).
pub fn stamp(now: SystemTime) -> String {
    let d = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let (secs, ms) = (d.as_secs() as i64, d.subsec_millis());
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Jour civil depuis l'époque (algorithme de H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{ms:03}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// Vérifie qu'un TOML est valide pour ce composant.
pub fn validate(comp: Comp, toml: &str) -> Result<(), String> {
    match comp {
        Comp::Wallpaper => WallpaperCfg::parse(toml).map(drop),
        Comp::Theme => ThemeCfg::parse(toml).map(drop),
        Comp::Bar => BarCfg::parse(toml).map(drop),
        Comp::Hyprland => HyprlandCfg::parse(toml).map(drop),
        Comp::Core => CoreCfg::parse(toml).map(drop),
    }
}

fn write_atomic(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p)?;
    }
    let tmp = protocols::unique_tmp(path);
    let r = fs::write(&tmp, content).and_then(|()| fs::rename(&tmp, path));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r
}

fn prune(backups: &Path, prefix: &str, keep: usize) {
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

/// Écriture directe (repli si le cœur est absent) : valide, sauvegarde l'ancien
/// fichier en `.bak` daté, écrit atomiquement, garde les `keep` sauvegardes récentes.
pub fn write_component(dir: &Path, comp: Comp, toml: &str, keep: usize) -> Result<(), String> {
    validate(comp, toml).map_err(|e| format!("invalide: {e}"))?;
    let file = dir.join(format!("{}.toml", comp.name()));
    if let Ok(prev) = fs::read_to_string(&file) {
        let backups = dir.join("backups");
        let prefix = format!("{}.toml.", comp.name());
        let name = format!("{prefix}{}.bak", stamp(SystemTime::now()));
        write_atomic(&backups.join(name), &prev).map_err(|e| format!("sauvegarde: {e}"))?;
        prune(&backups, &prefix, keep.max(1));
    }
    write_atomic(&file, toml).map_err(|e| format!("écriture: {e}"))
}

// ───────────────────────── profils ─────────────────────────

pub fn list_profiles(root: &Path) -> Vec<String> {
    let Ok(rd) = fs::read_dir(root.join("profiles")) else {
        return vec![];
    };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_name(n))
        .collect();
    v.sort();
    v
}

fn check_new_name(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !is_name(name) {
        return Err("nom invalide (a-z, 0-9, - et _, 48 caractères max)".into());
    }
    let dir = root.join("profiles").join(name);
    if dir.exists() {
        return Err(format!("le profil « {name} » existe déjà"));
    }
    Ok(dir)
}

/// Nouveau profil avec les valeurs par défaut.
pub fn create_profile(root: &Path, name: &str) -> Result<(), String> {
    let dir = check_new_name(root, name)?;
    let w = |c: Comp, t: Result<String, String>| -> Result<(), String> {
        write_atomic(&dir.join(format!("{}.toml", c.name())), &t?).map_err(|e| e.to_string())
    };
    w(Comp::Wallpaper, WallpaperCfg::default().render())?;
    w(Comp::Theme, ThemeCfg::default().render())?;
    w(Comp::Bar, BarCfg::default().render())?;
    w(Comp::Hyprland, HyprlandCfg::default().render())?;
    Ok(())
}

/// Copie les fichiers d'un profil (`""` = configuration racine) vers un nouveau profil.
pub fn duplicate_profile(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let dst = check_new_name(root, to)?;
    if !from.is_empty() && !is_name(from) {
        return Err("profil source invalide".into());
    }
    let src = dir_for(root, Comp::Theme, from);
    if !from.is_empty() && !src.is_dir() {
        return Err(format!("profil « {from} » introuvable"));
    }
    fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
    for c in Comp::ALL.into_iter().filter(|c| c.per_profile()) {
        let f = format!("{}.toml", c.name());
        match fs::read_to_string(src.join(&f)) {
            Ok(t) => write_atomic(&dst.join(&f), &t).map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{f}: {e}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hs-settings-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn stamp_is_utc_and_fixed_width() {
        let t = UNIX_EPOCH + std::time::Duration::from_millis(1_764_713_045_123); // 2025-12-02 22:04:05.123
        assert_eq!(stamp(t), "20251202-220405-123");
        assert_eq!(stamp(UNIX_EPOCH), "19700101-000000-000");
        // 29 février d'une année bissextile
        let t = UNIX_EPOCH + std::time::Duration::from_secs(1_709_164_800); // 2024-02-29
        assert!(stamp(t).starts_with("20240229-"));
    }

    #[test]
    fn write_backs_up_and_prunes() {
        let d = tmp("write");
        let t = ThemeCfg::default().render().unwrap();
        write_component(&d, Comp::Theme, &t, 2).unwrap(); // premier : pas de sauvegarde
        assert!(!d.join("backups").exists());
        for i in 0..4 {
            let c = ThemeCfg {
                rounding: i,
                ..ThemeCfg::default()
            };
            write_component(&d, Comp::Theme, &c.render().unwrap(), 2).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(fs::read_dir(d.join("backups")).unwrap().count(), 2);
        assert!(ThemeCfg::load_from(&d).unwrap().rounding == 3);
        assert!(!d.join("theme.toml.tmp").exists());
    }

    #[test]
    fn invalid_write_touches_nothing() {
        let d = tmp("invalid");
        let t = ThemeCfg::default().render().unwrap();
        write_component(&d, Comp::Theme, &t, 5).unwrap();
        let err = write_component(&d, Comp::Theme, "accent = 'rouge'", 5).unwrap_err();
        assert!(err.starts_with("invalide"));
        assert_eq!(fs::read_to_string(d.join("theme.toml")).unwrap(), t);
        assert!(!d.join("backups").exists());
    }

    #[test]
    fn load_is_per_component() {
        let d = tmp("load");
        fs::write(d.join("theme.toml"), "n'importe quoi =").unwrap();
        fs::write(d.join("bar.toml"), "height = 40").unwrap();
        let l = load(&d);
        assert_eq!(
            l.bar.height, 40,
            "un fichier cassé n'affecte pas les autres"
        );
        assert_eq!(l.theme, ThemeCfg::default());
        assert_eq!(l.warnings.len(), 1);
        assert!(l.warnings[0].starts_with("theme.toml"));
    }

    #[test]
    fn profiles_create_duplicate_list_load() {
        let d = tmp("prof");
        assert!(list_profiles(&d).is_empty());
        create_profile(&d, "jeu").unwrap();
        assert!(create_profile(&d, "jeu").unwrap_err().contains("existe"));
        assert!(create_profile(&d, "../x").is_err());
        assert!(create_profile(&d, "Maj").is_err());
        let b = BarCfg {
            height: 50,
            ..BarCfg::default()
        };
        write_component(
            &dir_for(&d, Comp::Bar, "jeu"),
            Comp::Bar,
            &b.render().unwrap(),
            3,
        )
        .unwrap();
        duplicate_profile(&d, "jeu", "jeu2").unwrap();
        assert_eq!(list_profiles(&d), vec!["jeu", "jeu2"]);
        // activation : core.toml à la racine
        let c = CoreCfg {
            profile: "jeu2".into(),
            ..CoreCfg::default()
        };
        write_component(&d, Comp::Core, &c.render().unwrap(), 3).unwrap();
        let l = load(&d);
        assert_eq!(l.core.profile, "jeu2");
        assert_eq!(l.bar.height, 50);
        // duplication depuis la racine, fichiers absents ignorés
        duplicate_profile(&d, "", "copie").unwrap();
        assert!(duplicate_profile(&d, "absent", "x").is_err());
    }
}
