//! Thèmes installés : fichiers `<nom>.toml`.
//!
//! Chaque thème fourni est copié une seule fois dans le dossier de l'utilisateur
//! (`~/.config/hyprsimple/themes/`), d'où on peut le supprimer comme les siens.
//! Le fichier `.seeded` liste les thèmes déjà proposés : un thème supprimé ne revient pas, mais un
//! thème ajouté par une mise à jour (absent de cette liste) est copié au démarrage suivant.
use crate::config::{config_dir, is_name, Component, ThemeCfg, WidgetLabels};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const MARKER: &str = ".seeded";
/// Thèmes fournis avant que `.seeded` ne liste les noms (l'ancien fichier était vide) : ils ont
/// déjà tous été proposés à l'utilisateur.
const LEGACY_SEEDED: [&str; 14] = [
    "nuit",
    "clair",
    "braise",
    "foret",
    "minimal",
    "nothing",
    "nothing-clair",
    "industriel",
    "naturel",
    "android",
    "android-clair",
    "neon",
    "papier",
    "ocean",
];

/// Thèmes déjà proposés à l'utilisateur ; `None` si rien n'a encore été copié.
fn offered(user: &Path) -> Option<BTreeSet<String>> {
    let text = std::fs::read_to_string(user.join(MARKER)).ok()?;
    let names: BTreeSet<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if names.is_empty() {
        return Some(LEGACY_SEEDED.iter().map(|n| n.to_string()).collect());
    }
    Some(names)
}
/// Mots de la commande `theme` : un thème ne peut pas porter ces noms.
const RESERVED: [&str; 6] = ["list", "seed", "remove", "save", "from-color", "import"];
/// Extensions de fond d'écran acceptées dans un pack (`wallpaper.<ext>`).
const WALLPAPER_EXT: [&str; 9] = [
    "png", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "glsl", "frag",
];
const MAX_WALLPAPER: u64 = 64 << 20;
const MAX_FONT: u64 = 10 << 20;
const MAX_FONTS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    /// `true` : fichier de l'utilisateur (supprimable). `false` : thème du paquet pas encore copié.
    pub removable: bool,
    /// `true` : pack (dossier `<nom>/` avec `theme.toml`, et peut-être CSS, fond, polices).
    pub pack: bool,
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

/// (nom, fichier theme, est un pack) : `<nom>.toml` ou `<nom>/theme.toml`.
fn toml_files(dir: &Path) -> Vec<(String, PathBuf, bool)> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.is_dir() {
                let name = p.file_name()?.to_str()?.to_string();
                let t = p.join("theme.toml");
                return (is_name(&name) && t.is_file()).then_some((name, t, true));
            }
            let name = p.file_stem()?.to_str()?.to_string();
            (p.extension().is_some_and(|x| x == "toml") && is_name(&name))
                .then_some((name, p, false))
        })
        .collect()
}

pub fn list_in(user: &Path, bundled: &[PathBuf]) -> BTreeMap<String, Entry> {
    let mut m = BTreeMap::new();
    for (n, path, pack) in toml_files(user) {
        m.insert(
            n,
            Entry {
                path,
                removable: true,
                pack,
            },
        );
    }
    // Thèmes du paquet pas encore copiés : tous avant la première copie, puis seulement les nouveaux.
    let offered = offered(user).unwrap_or_default();
    for d in bundled {
        for (n, path, pack) in toml_files(d) {
            if !offered.contains(&n) {
                m.entry(n).or_insert(Entry {
                    path,
                    removable: false,
                    pack,
                });
            }
        }
    }
    m
}

pub fn list() -> BTreeMap<String, Entry> {
    list_in(&user_dir(), &bundled_dirs())
}

/// Copie chez l'utilisateur les thèmes du paquet qu'il n'a pas encore reçus (chacun une seule
/// fois). Retourne le nombre copié.
pub fn seed_in(user: &Path, bundled: &[PathBuf]) -> Result<usize, String> {
    let found = list_in(user, bundled);
    let pending: Vec<_> = found.iter().filter(|(_, e)| !e.removable).collect();
    if pending.is_empty() {
        return Ok(0); // rien de neuf (ou paquet introuvable) : on réessaiera plus tard
    }
    std::fs::create_dir_all(user).map_err(|e| format!("{}: {e}", user.display()))?;
    let mut names = offered(user).unwrap_or_default();
    for (name, e) in &pending {
        let dst = user.join(format!("{name}.toml"));
        // Un fichier du même nom créé par l'utilisateur est conservé tel quel.
        if !dst.exists() {
            std::fs::copy(&e.path, &dst).map_err(|er| format!("{}: {er}", dst.display()))?;
        }
        names.insert((*name).clone());
    }
    let text: String = names.iter().map(|n| format!("{n}\n")).collect();
    std::fs::write(user.join(MARKER), text).map_err(|e| e.to_string())?;
    Ok(pending.len())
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
        Some(e) if e.pack => {
            // Le dossier du pack vient de la liste du dossier utilisateur : rien d'autre n'est touché.
            let dir = e.path.parent().ok_or("chemin de pack invalide")?;
            std::fs::remove_dir_all(dir).map_err(|er| format!("{}: {er}", dir.display()))
        }
        Some(e) => {
            std::fs::remove_file(&e.path).map_err(|er| format!("{}: {er}", e.path.display()))
        }
    }
}

pub fn remove(name: &str) -> Result<(), String> {
    remove_in(&user_dir(), &bundled_dirs(), name)?;
    // Polices installées par l'import du pack (absentes si le thème n'en avait pas).
    let _ = std::fs::remove_dir_all(fonts_dir().join(name));
    Ok(())
}

/// Où les polices des packs sont installées (fontconfig les trouve sans réglage).
pub fn fonts_dir() -> PathBuf {
    match std::env::var("XDG_DATA_HOME") {
        Ok(d) if !d.is_empty() => PathBuf::from(d),
        _ => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share"),
    }
    .join("fonts/hyprsimple")
}

/// Fond d'écran d'un thème : `wallpaper.<ext>` d'un pack, ou `<nom>.<ext>` livré par le paquet à
/// côté d'un thème fourni.
pub fn pack_wallpaper(name: &str) -> Option<PathBuf> {
    pack_wallpaper_in(&user_dir(), &bundled_dirs(), name)
}

fn pack_wallpaper_in(user: &Path, bundled: &[PathBuf], name: &str) -> Option<PathBuf> {
    let e = list_in(user, bundled).remove(name)?;
    let (dirs, stem) = if e.pack {
        (vec![e.path.parent()?.to_path_buf()], "wallpaper")
    } else {
        (bundled.to_vec(), name)
    };
    dirs.iter()
        .flat_map(|d| {
            WALLPAPER_EXT
                .iter()
                .map(move |x| d.join(format!("{stem}.{x}")))
        })
        .find(|p| p.is_file())
}

fn ext_of(p: &Path) -> String {
    p.extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn regular_file(p: &Path, max: u64) -> Result<bool, String> {
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return Ok(false);
    };
    if m.file_type().is_symlink() {
        return Err(format!("{} : lien symbolique refusé", p.display()));
    }
    if !m.is_file() {
        return Ok(false);
    }
    if m.len() > max {
        return Err(format!("{} : plus de {} Mo", p.display(), max >> 20));
    }
    Ok(true)
}

/// Installe un pack de thème depuis un dossier : `theme.toml` (obligatoire), `bar.css`,
/// `wallpaper.<ext>`, `fonts/*.ttf|otf`. Seuls ces fichiers sont copiés, rien d'autre.
/// Retourne le nom du thème. Un thème déjà installé n'est jamais écrasé.
pub fn import_dir_in(user: &Path, fonts: &Path, src: &Path) -> Result<String, String> {
    let toml_p = src.join("theme.toml");
    if !regular_file(&toml_p, 64 << 10)? {
        return Err(format!("{} : pas de theme.toml", src.display()));
    }
    let text = std::fs::read_to_string(&toml_p).map_err(|e| format!("theme.toml: {e}"))?;
    let mut t = ThemeCfg::parse(&text)?;
    let name = t.name.clone();
    if !is_name(&name) || RESERVED.contains(&name.as_str()) {
        return Err(format!(
            "theme.toml : name « {name} » invalide (a-z, 0-9, - et _ ; pas un mot réservé)"
        ));
    }
    let css_p = src.join("bar.css");
    if regular_file(&css_p, crate::config::EXTRA_CSS_MAX as u64)? {
        if !t.extra_css.is_empty() {
            return Err("bar.css et extra_css sont tous deux présents : garde-en un".into());
        }
        t.extra_css = std::fs::read_to_string(&css_p).map_err(|e| format!("bar.css: {e}"))?;
    }
    t.validate()?;
    if list_in(user, &[]).contains_key(&name) {
        return Err(format!(
            "« {name} » est déjà installé (supprime-le d'abord : theme remove {name})"
        ));
    }
    // Fichiers à copier, tous vérifiés avant d'écrire quoi que ce soit.
    let wall = WALLPAPER_EXT
        .iter()
        .map(|x| src.join(format!("wallpaper.{x}")))
        .find_map(|p| {
            regular_file(&p, MAX_WALLPAPER)
                .map(|ok| ok.then_some(p))
                .transpose()
        })
        .transpose()?;
    let mut font_files = Vec::new();
    if let Ok(rd) = std::fs::read_dir(src.join("fonts")) {
        let mut names: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        names.sort();
        for p in names {
            if matches!(ext_of(&p).as_str(), "ttf" | "otf" | "ttc") && regular_file(&p, MAX_FONT)? {
                font_files.push(p);
            }
        }
        if font_files.len() > MAX_FONTS {
            return Err(format!("fonts/ : {MAX_FONTS} polices au plus"));
        }
    }
    let rendered = t.render()?;
    let tmp = user.join(format!(".import-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let build = || -> Result<(), String> {
        let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        std::fs::create_dir_all(&tmp).map_err(|e| io(&tmp, e))?;
        std::fs::write(tmp.join("theme.toml"), &rendered).map_err(|e| io(&tmp, e))?;
        if let Some(w) = &wall {
            let dst = tmp.join(format!("wallpaper.{}", ext_of(w)));
            std::fs::copy(w, &dst).map_err(|e| io(&dst, e))?;
        }
        if !font_files.is_empty() {
            let (fd, user_fd) = (tmp.join("fonts"), fonts.join(&name));
            for d in [&fd, &user_fd] {
                std::fs::create_dir_all(d).map_err(|e| io(d, e))?;
            }
            for f in &font_files {
                let n = f.file_name().ok_or("nom de police invalide")?;
                std::fs::copy(f, fd.join(n)).map_err(|e| io(f, e))?;
                std::fs::copy(f, user_fd.join(n)).map_err(|e| io(f, e))?;
            }
        }
        std::fs::rename(&tmp, user.join(&name)).map_err(|e| io(&tmp, e))
    };
    if let Err(e) = build() {
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(fonts.join(&name));
        return Err(e);
    }
    Ok(name)
}

/// Importe un dossier, un `theme.toml` seul, ou une archive `.tar.gz` / `.tgz`.
pub fn import(src: &Path) -> Result<String, String> {
    let (user, fonts) = (user_dir(), fonts_dir());
    std::fs::create_dir_all(&user).map_err(|e| format!("{}: {e}", user.display()))?;
    let name = import_any(&user, &fonts, src)?;
    // Polices neuves : on prévient fontconfig (facultatif, sans effet si absent).
    let _ = std::process::Command::new("fc-cache")
        .arg(fonts.join(&name))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    Ok(name)
}

fn import_any(user: &Path, fonts: &Path, src: &Path) -> Result<String, String> {
    if src.is_dir() {
        return import_dir_in(user, fonts, src);
    }
    let ext = ext_of(src);
    if ext == "toml" {
        // Un thème sans pack : on le traite comme un dossier d'un seul fichier.
        let tmp = std::env::temp_dir().join(format!("hs-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let r = std::fs::copy(src, tmp.join("theme.toml"))
            .map_err(|e| format!("{}: {e}", src.display()))
            .and_then(|_| import_dir_in(user, fonts, &tmp));
        let _ = std::fs::remove_dir_all(&tmp);
        return r;
    }
    if ext == "gz" || ext == "tgz" {
        return import_archive(user, fonts, src);
    }
    Err("import : un dossier, un theme.toml ou une archive .tar.gz".into())
}

/// Limites d'une archive : nombre d'entrées, taille d'un fichier et taille décompressée totale.
const ARCHIVE_MAX_ENTRIES: usize = 64;
const ARCHIVE_MAX_TOTAL: u64 = 160 << 20;

/// Décompresse `src` dans `dst` en ne gardant que fichiers et dossiers ordinaires : liens
/// symboliques ou physiques, fichiers spéciaux, chemins absolus ou `..` sont refusés, et le
/// nombre d'entrées comme la taille décompressée sont bornés (la lecture s'arrête au-delà).
fn unpack_limited(src: &Path, dst: &Path) -> Result<(), String> {
    use std::io::Read;
    let f = std::fs::File::open(src).map_err(|e| format!("{}: {e}", src.display()))?;
    let mut ar = tar::Archive::new(flate2::read::GzDecoder::new(f));
    let mut total = 0u64;
    let entries = ar
        .entries()
        .map_err(|e| format!("{} : archive illisible ({e})", src.display()))?;
    for (n, entry) in entries.enumerate() {
        let mut entry = entry.map_err(|e| format!("archive illisible ({e})"))?;
        if n >= ARCHIVE_MAX_ENTRIES {
            return Err(format!(
                "archive refusée : plus de {ARCHIVE_MAX_ENTRIES} entrées"
            ));
        }
        let kind = entry.header().entry_type();
        let path = entry.path().map_err(|e| e.to_string())?.into_owned();
        let name = path.display().to_string();
        let safe = path.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        });
        if !safe {
            return Err(format!("archive refusée : chemin dangereux « {name} »"));
        }
        if kind.is_dir() {
            std::fs::create_dir_all(dst.join(&path)).map_err(|e| e.to_string())?;
            continue;
        }
        if !kind.is_file() {
            return Err(format!(
                "archive refusée : « {name} » n'est ni un fichier ni un dossier"
            ));
        }
        total = total.saturating_add(entry.size());
        if entry.size() > MAX_WALLPAPER || total > ARCHIVE_MAX_TOTAL {
            return Err("archive refusée : contenu trop volumineux".into());
        }
        let out = dst.join(&path);
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // create_new : ne suit ni n'écrase rien ; `take` borne la lecture à la taille annoncée.
        let mut w = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&out)
            .map_err(|e| format!("{name}: {e}"))?;
        let want = entry.size();
        let copied = std::io::copy(&mut entry.by_ref().take(want), &mut w)
            .map_err(|e| format!("{name}: {e}"))?;
        if copied != want {
            return Err(format!("archive tronquée : « {name} »"));
        }
    }
    Ok(())
}

fn import_archive(user: &Path, fonts: &Path, src: &Path) -> Result<String, String> {
    let tmp = std::env::temp_dir().join(format!("hs-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let r = (|| {
        unpack_limited(src, &tmp)?;
        // Le pack est à la racine ou dans un unique dossier.
        let mut root = tmp.clone();
        if !root.join("theme.toml").exists() {
            let dirs: Vec<PathBuf> = std::fs::read_dir(&tmp)
                .map_err(|e| e.to_string())?
                .flatten()
                .map(|e| e.path())
                .collect();
            if let [d] = dirs.as_slice() {
                root = d.clone();
            }
        }
        import_dir_in(user, fonts, &root)
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    r
}

/// Enregistre un thème (validé) sous `<nom>.toml` chez l'utilisateur.
pub fn save_in(user: &Path, name: &str, theme: &ThemeCfg) -> Result<(), String> {
    if !is_name(name) || RESERVED.contains(&name) {
        return Err(
            "nom de thème : a-z, 0-9, - et _ (hors list, seed, remove, save, from-color)".into(),
        );
    }
    if user.join(name).is_dir() {
        return Err(format!(
            "« {name} » est un pack importé : choisis un autre nom"
        ));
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

/// Symbole d'un widget pour le style `glyph` (formes géométriques courantes dans les polices).
pub fn glyph(widget: &str) -> &'static str {
    match widget {
        "clock" => "◷",
        "sysinfo" | "cpu" | "ram" => "▤",
        "battery" => "▮",
        "volume" => "◖",
        _ => "●",
    }
}

/// Texte d'un widget tel que le thème veut l'afficher. Une alerte (`urgent`) reste visible
/// même si le thème ne peut pas colorer le texte : Ironbar ne change pas de classe à la volée.
pub fn decorate(labels: WidgetLabels, widget: &str, text: &str, urgent: bool) -> String {
    match (labels, urgent) {
        (WidgetLabels::Plain, false) => text.to_string(),
        (WidgetLabels::Plain, true) => format!("! {text}"),
        (WidgetLabels::Glyph, false) => format!("{} {text}", glyph(widget)),
        (WidgetLabels::Glyph, true) => format!("▲ {text}"),
        (WidgetLabels::Tag, false) => format!("[{text}]"),
        (WidgetLabels::Tag, true) => format!("[! {text}]"),
        (WidgetLabels::Gauge, false) => gauges(text),
        (WidgetLabels::Gauge, true) => format!("▲ {}", gauges(text)),
    }
}

const GAUGE_CELLS: u32 = 5;

/// Ajoute une jauge devant chaque pourcentage du texte. Elle a toujours le même nombre de cases :
/// la barre ne bouge pas quand la valeur change. Un texte sans pourcentage (l'heure) est intact.
fn gauges(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut rest = text;
    while let Some(end) = rest.find('%') {
        let head = &rest[..end];
        let start = head.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        if let Ok(v) = head[start..].parse::<u32>() {
            let full = (v.min(100) * GAUGE_CELLS + 50) / 100;
            out.push_str(&head[..start]);
            for i in 0..GAUGE_CELLS {
                out.push(if i < full { '▮' } else { '▯' });
            }
            out.push(' ');
            out.push_str(&head[start..]);
        } else {
            out.push_str(head);
        }
        out.push('%');
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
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
    fn new_bundled_theme_is_copied_after_an_update_but_deleted_ones_stay_gone() {
        let d = tmp("update");
        let (user, b) = (d.join("user"), pkg(&d));
        seed_in(&user, &b).unwrap();
        remove_in(&user, &b, "a").unwrap();
        // Mise à jour du paquet : un thème « c » apparaît.
        std::fs::write(b[0].join("c.toml"), "").unwrap();
        assert_eq!(list_in(&user, &b).keys().collect::<Vec<_>>(), ["b", "c"]);
        assert_eq!(seed_in(&user, &b).unwrap(), 1);
        assert_eq!(seed_in(&user, &b).unwrap(), 0);
        assert_eq!(
            list_in(&user, &b).keys().collect::<Vec<_>>(),
            ["b", "c"],
            "« a » supprimé ne revient pas"
        );
        assert!(user.join("c.toml").exists() && !user.join("a.toml").exists());
    }

    #[test]
    fn a_bundled_theme_keeps_its_wallpaper_after_being_copied() {
        let d = tmp("wall");
        let (user, b) = (d.join("user"), pkg(&d));
        std::fs::write(b[0].join("a.webp"), "x").unwrap();
        seed_in(&user, &b).unwrap();
        assert_eq!(pack_wallpaper_in(&user, &b, "a"), Some(b[0].join("a.webp")));
        assert_eq!(pack_wallpaper_in(&user, &b, "b"), None);
        remove_in(&user, &b, "a").unwrap();
        assert_eq!(pack_wallpaper_in(&user, &b, "a"), None);
    }

    #[test]
    fn old_empty_marker_counts_the_original_themes_as_offered() {
        let d = tmp("legacy");
        let (user, b) = (d.join("user"), pkg(&d));
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join(MARKER), "").unwrap();
        std::fs::write(b[0].join("nuit.toml"), "").unwrap(); // déjà proposé avant la mise à jour
        std::fs::write(b[0].join("verre.toml"), "").unwrap(); // nouveau
        let l = list_in(&user, &b);
        assert!(l.contains_key("verre") && !l.contains_key("nuit"));
        assert_eq!(seed_in(&user, &b).unwrap(), 3); // a, b (jamais vus ici) et verre
        assert!(user.join("verre.toml").exists() && !user.join("nuit.toml").exists());
    }

    fn make_pack(d: &Path, name: &str) -> PathBuf {
        let p = d.join(format!("src-{name}"));
        std::fs::create_dir_all(p.join("fonts")).unwrap();
        std::fs::write(
            p.join("theme.toml"),
            format!(
                "name = '{name}'\nwidget_labels = 'glyph'\n[widget_colors]\nclock = '#ff7a1a'\n"
            ),
        )
        .unwrap();
        std::fs::write(p.join("bar.css"), "#bar { letter-spacing: 1px; }").unwrap();
        std::fs::write(p.join("wallpaper.png"), b"png").unwrap();
        std::fs::write(p.join("fonts/a.ttf"), b"ttf").unwrap();
        std::fs::write(p.join("evil.sh"), b"rm -rf").unwrap();
        p
    }

    #[test]
    fn import_pack_copies_only_known_files_and_remove_cleans_up() {
        let d = tmp("imp");
        let (user, fonts) = (d.join("user"), d.join("fonts"));
        std::fs::create_dir_all(&user).unwrap();
        let src = make_pack(&d, "mien");
        assert_eq!(import_dir_in(&user, &fonts, &src).unwrap(), "mien");
        assert!(user.join("mien/theme.toml").is_file());
        assert!(user.join("mien/wallpaper.png").is_file());
        assert!(fonts.join("mien/a.ttf").is_file());
        assert!(
            !user.join("mien/evil.sh").exists(),
            "fichier inconnu non copié"
        );
        let t = ThemeCfg::parse(&std::fs::read_to_string(user.join("mien/theme.toml")).unwrap())
            .unwrap();
        assert!(
            t.extra_css.contains("letter-spacing"),
            "bar.css intégré au thème"
        );
        assert_eq!(t.widget_colors["clock"], "#ff7a1a");
        assert!(list_in(&user, &[])["mien"].pack);
        // Pas d'écrasement.
        assert!(import_dir_in(&user, &fonts, &src)
            .unwrap_err()
            .contains("déjà installé"));
        remove_in(&user, &[], "mien").unwrap();
        assert!(!user.join("mien").exists());
    }

    #[test]
    fn import_refuses_bad_packs() {
        let d = tmp("impbad");
        let (user, fonts) = (d.join("user"), d.join("fonts"));
        std::fs::create_dir_all(&user).unwrap();
        let bad = |tag: &str, toml: &str, css: &str| {
            let p = d.join(tag);
            std::fs::create_dir_all(&p).unwrap();
            std::fs::write(p.join("theme.toml"), toml).unwrap();
            if !css.is_empty() {
                std::fs::write(p.join("bar.css"), css).unwrap();
            }
            import_dir_in(&user, &fonts, &p)
        };
        assert!(bad("a", "name = 'x'\naccent = 'rouge'", "").is_err());
        assert!(bad("b", "name = '../x'", "").is_err());
        assert!(bad("c", "name = 'list'", "").is_err());
        assert!(bad("d", "name = 'd'", "@import 'http://x/y.css';").is_err());
        assert!(bad("e", "name = 'e'", "#a { background: url(http://x/y.png); }").is_err());
        assert!(bad("f", "name = 'f'", "#a { color: red;").is_err());
        assert!(bad("g", "name = 'g'\nchampinconnu = 1", "").is_err());
        assert!(import_dir_in(&user, &fonts, &d.join("vide")).is_err());
        assert_eq!(
            std::fs::read_dir(&user).unwrap().count(),
            0,
            "rien d'installé"
        );
        // Lien symbolique : refusé.
        let p = d.join("sym");
        std::fs::create_dir_all(&p).unwrap();
        std::fs::write(p.join("theme.toml"), "name = 'sym'").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", p.join("bar.css")).unwrap();
        assert!(import_dir_in(&user, &fonts, &p).is_err());
    }

    #[test]
    fn panel_look_follows_theme_and_old_copies() {
        use crate::config::{PanelStyle, WidgetStyle};
        let mut t = ThemeCfg {
            widget_style: WidgetStyle::Pill,
            ..Default::default()
        };
        assert_eq!(t.panel_look(), PanelStyle::Pill);
        // Copie d'un thème fourni faite avant `panel_style` : retrouvée par son nom.
        t.name = "metro".into();
        assert_eq!(t.panel_look(), PanelStyle::Metro);
        t.panel_style = PanelStyle::Hud;
        assert_eq!(t.panel_look(), PanelStyle::Hud);
    }

    #[test]
    fn decorate_styles_and_urgent() {
        use WidgetLabels::*;
        assert_eq!(decorate(Plain, "clock", "12:34", false), "12:34");
        assert_eq!(decorate(Glyph, "clock", "12:34", false), "◷ 12:34");
        assert_eq!(decorate(Glyph, "inconnu", "x", false), "● x");
        assert_eq!(decorate(Tag, "clock", "12:34", false), "[12:34]");
        assert_eq!(decorate(Gauge, "clock", "12:34", false), "12:34");
        assert_eq!(
            decorate(Gauge, "sysinfo", "CPU 12% · RAM 41%", false),
            "CPU ▮▯▯▯▯ 12% · RAM ▮▮▯▯▯ 41%"
        );
        assert_eq!(
            decorate(Gauge, "volume", "VOL muet (100%)", false),
            "VOL muet (▮▮▮▮▮ 100%)"
        );
        assert_eq!(
            decorate(Gauge, "battery", "BAT ⚡0%", false),
            "BAT ⚡▯▯▯▯▯ 0%"
        );
        assert_eq!(decorate(Gauge, "x", "% é %", false), "% é %");
        for l in [Plain, Glyph, Tag, Gauge] {
            assert!(decorate(l, "sysinfo", "CPU 95%", true).contains(['!', '▲']));
        }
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
