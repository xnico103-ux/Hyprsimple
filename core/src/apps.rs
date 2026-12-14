//! Lanceur d'applications : `hyprsimple-core launcher <terminal> <fuzzel.ini> [--icons] [--descriptions]`.
//!
//! Lit les fichiers .desktop de tous les dossiers d'applications (XDG, KDE, Flatpak, Snap), retire les
//! doublons (même identifiant, même nom + commande),
//! puis affiche la liste dans fuzzel (mode dmenu). Aucun processus ne reste en arrière-plan : la
//! commande s'arrête dès que l'application est lancée.
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub name: String,
    pub exec: String,
    pub terminal: bool,
    /// Clé `Icon` (nom du thème d'icônes ou chemin), si présente.
    pub icon: Option<String>,
    /// `Comment` (sinon `GenericName`), dans la langue de l'utilisateur si traduit.
    pub comment: String,
}

/// Dossiers `applications/` à lire, par ordre de priorité, sans doublon (liens symboliques résolus).
/// Les dossiers usuels de KDE (`/usr/share`), Flatpak et Snap sont ajoutés même si `XDG_DATA_DIRS`
/// les oublie, ce qui arrive dans une session lancée hors de KDE.
pub fn data_dirs(home: &Path, xdg_home: Option<&str>, xdg_dirs: Option<&str>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    dirs.push(match xdg_home {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => home.join(".local/share"),
    });
    let sys = xdg_dirs
        .filter(|d| !d.is_empty())
        .unwrap_or("/usr/local/share:/usr/share");
    dirs.extend(sys.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
    for extra in [
        "/usr/local/share",
        "/usr/share",
        "/var/lib/flatpak/exports/share",
        "/var/lib/snapd/desktop",
    ] {
        dirs.push(PathBuf::from(extra));
    }
    dirs.push(home.join(".local/share/flatpak/exports/share"));
    let mut seen = HashSet::new();
    dirs.into_iter()
        .map(|d| d.join("applications"))
        .filter(|d| d.is_dir())
        .filter(|d| seen.insert(fs::canonicalize(d).unwrap_or_else(|_| d.clone())))
        .collect()
}

/// `fr_FR.UTF-8` → [`fr_FR`, `fr`] : clés `Name[…]` à essayer.
fn locale_keys(lang: &str) -> Vec<String> {
    let base = lang.split(['.', '@']).next().unwrap_or("");
    if base.is_empty() || base == "C" || base == "POSIX" {
        return Vec::new();
    }
    let mut v = vec![base.to_string()];
    if let Some((l, _)) = base.split_once('_') {
        v.push(l.to_string());
    }
    v
}

/// Retire les codes de champ (`%u`, `%F`, `%i`…) d'une ligne `Exec` ; `%%` devient `%`.
fn strip_field_codes(exec: &str) -> String {
    let mut out = String::new();
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        if it.next() == Some('%') {
            out.push('%');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Entrée .desktop → application affichable, ou `None` (masquée, autre type, autre bureau,
/// programme absent).
pub fn parse_entry(text: &str, locale: &[String], desktop: &str) -> Option<App> {
    let mut in_entry = false;
    let (mut name, mut exec) = (None::<String>, None::<String>);
    let mut localized: Option<(usize, String)> = None;
    let (mut icon, mut comment, mut generic) = (None::<String>, None::<String>, None::<String>);
    let mut comment_l: Option<(usize, String)> = None;
    let (mut terminal, mut kind_ok, mut hidden) = (false, true, false);
    let (mut only, mut not) = (Vec::<String>::new(), Vec::<String>::new());
    let mut try_exec = None::<String>;
    let list = |v: &str| {
        v.split(';')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        match k {
            "Type" => kind_ok = v == "Application",
            "Name" => name = Some(v.to_string()),
            "Exec" => exec = Some(v.to_string()),
            "NoDisplay" | "Hidden" => hidden |= v == "true",
            "Terminal" => terminal = v == "true",
            "OnlyShowIn" => only = list(v),
            "NotShowIn" => not = list(v),
            "TryExec" => try_exec = Some(v.to_string()),
            "Icon" => icon = Some(v.to_string()).filter(|i| !i.is_empty()),
            "Comment" => comment = Some(v.to_string()),
            "GenericName" => generic = Some(v.to_string()),
            _ => {
                if let Some(l) = k.strip_prefix("Comment[").and_then(|r| r.strip_suffix(']')) {
                    if let Some(rank) = locale.iter().position(|x| x == l) {
                        if comment_l.as_ref().is_none_or(|(r, _)| rank < *r) {
                            comment_l = Some((rank, v.to_string()));
                        }
                    }
                }
                if let Some(l) = k.strip_prefix("Name[").and_then(|r| r.strip_suffix(']')) {
                    // La première clé de la liste de locales qui existe gagne (plus précise d'abord).
                    if let Some(rank) = locale.iter().position(|x| x == l) {
                        if localized.as_ref().is_none_or(|(r, _)| rank < *r) {
                            localized = Some((rank, v.to_string()));
                        }
                    }
                }
            }
        }
    }
    if !kind_ok || hidden {
        return None;
    }
    if !only.is_empty() && !only.iter().any(|d| d.eq_ignore_ascii_case(desktop)) {
        return None;
    }
    if not.iter().any(|d| d.eq_ignore_ascii_case(desktop)) {
        return None;
    }
    if let Some(t) = try_exec {
        if !t.is_empty() && !program_exists(&t) {
            return None;
        }
    }
    let exec = strip_field_codes(&exec?);
    if exec.is_empty() {
        return None;
    }
    Some(App {
        name: localized
            .map(|(_, n)| n)
            .or(name)
            .filter(|n| !n.is_empty())?,
        exec,
        terminal,
        icon,
        comment: comment_l
            .map(|(_, c)| c)
            .or(comment)
            .or(generic)
            .unwrap_or_default(),
    })
}

fn program_exists(p: &str) -> bool {
    if p.contains('/') {
        return Path::new(p).is_file();
    }
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| !d.is_empty() && Path::new(d).join(p).is_file())
}

/// Identifiant .desktop d'un fichier (`kde/dolphin.desktop` → `kde-dolphin.desktop`).
fn desktop_id(root: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(root).ok()?;
    Some(rel.to_string_lossy().replace('/', "-"))
}

fn desktop_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            desktop_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "desktop") {
            out.push(p);
        }
    }
}

/// Applications des dossiers donnés, sans doublon. Un identifiant masqué par un dossier prioritaire
/// (`NoDisplay` dans ~/.local/share, par exemple) reste masqué dans les suivants.
pub fn load_apps(dirs: &[PathBuf], locale: &[String], desktop: &str) -> Vec<App> {
    let mut ids = HashSet::new();
    let mut pairs = HashSet::new();
    let mut apps = Vec::new();
    for root in dirs {
        let mut files = Vec::new();
        desktop_files(root, &mut files);
        for f in files {
            let Some(id) = desktop_id(root, &f) else {
                continue;
            };
            if !ids.insert(id) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&f) else {
                continue;
            };
            let Some(app) = parse_entry(&text, locale, desktop) else {
                continue;
            };
            if pairs.insert((app.name.to_lowercase(), app.exec.clone())) {
                apps.push(app);
            }
        }
    }
    apps
}

/// Texte d'une ligne de fuzzel : une seule ligne, sans octet de contrôle (le protocole d'icônes de
/// Rofi utilise `\0` et `\x1f`). Avec les descriptions : « Nom — Description » (la description est
/// aussi cherchée quand on tape) ; avec les icônes : suffixe `\0icon\x1f<icône>`.
pub fn line_for(app: &App, icons: bool, descriptions: bool) -> String {
    let clean = |t: &str| -> String {
        t.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut line = clean(&app.name);
    if descriptions {
        let d = clean(&app.comment);
        if !d.is_empty() && d != line {
            // Descriptions longues coupées : la fenêtre du lanceur a une largeur fixe.
            let d: String = if d.chars().count() > 70 {
                d.chars().take(69).chain(std::iter::once('…')).collect()
            } else {
                d
            };
            line = format!("{line}  —  {d}");
        }
    }
    if icons {
        let i = app.icon.as_deref().map(clean).filter(|i| !i.is_empty());
        line.push_str(&format!(
            "\0icon\x1f{}",
            i.as_deref().unwrap_or("application-x-executable")
        ));
    }
    line
}

/// Ligne de commande à lancer pour une application.
fn command_for(app: &App, terminal: &str) -> String {
    if app.terminal {
        format!("{terminal} -e {}", app.exec)
    } else {
        app.exec.clone()
    }
}

fn spawn_detached(cmd: &str) {
    let mut c = Command::new("sh");
    c.arg("-c")
        .arg(format!("exec {cmd}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid est sûr entre fork et exec ; l'application ne dépend plus de ce processus.
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = c.spawn();
}

pub fn run(terminal: &str, fuzzel_ini: &str, icons: bool, descriptions: bool) -> ExitCode {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let dirs = data_dirs(
        &home,
        std::env::var("XDG_DATA_HOME").ok().as_deref(),
        std::env::var("XDG_DATA_DIRS").ok().as_deref(),
    );
    let lang = std::env::var("LC_MESSAGES")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_else(|_| "Hyprland".into());
    // Plusieurs bureaux possibles (`KDE:GNOME`) : on teste le premier, celui de la session.
    let desktop = desktop.split(':').next().unwrap_or("Hyprland").to_string();
    let mut apps = load_apps(&dirs, &locale_keys(&lang), &desktop);
    apps.sort_by_key(|a| a.name.to_lowercase());
    // Les lignes sont des noms d'une seule ligne ; l'index renvoyé par fuzzel retrouve l'entrée.
    let lines: Vec<String> = apps
        .iter()
        .map(|a| line_for(a, icons, descriptions))
        .collect();

    let Ok(mut child) = Command::new("fuzzel")
        .args(["--config", fuzzel_ini, "--dmenu", "--index"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    else {
        eprintln!("hyprsimple-core: fuzzel introuvable");
        return ExitCode::FAILURE;
    };
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(lines.join("\n").as_bytes());
    }
    let Ok(out) = child.wait_with_output() else {
        return ExitCode::FAILURE;
    };
    // Échap : fuzzel sort en erreur sans rien écrire ; ce n'est pas une panne.
    let Ok(i) = String::from_utf8_lossy(&out.stdout).trim().parse::<usize>() else {
        return ExitCode::SUCCESS;
    };
    if let Some(app) = apps.get(i) {
        spawn_detached(&command_for(app, terminal));
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName=Dolphin\nExec=dolphin %u\n{extra}")
    }

    #[test]
    fn field_codes_are_removed() {
        assert_eq!(
            strip_field_codes("dolphin --new-window %u"),
            "dolphin --new-window"
        );
        assert_eq!(
            strip_field_codes("sh -c 'echo 100%%' %F"),
            "sh -c 'echo 100%'"
        );
    }

    #[test]
    fn hidden_and_foreign_entries_are_skipped() {
        let l: Vec<String> = Vec::new();
        assert!(parse_entry(&entry(""), &l, "Hyprland").is_some());
        assert!(parse_entry(&entry("NoDisplay=true\n"), &l, "Hyprland").is_none());
        assert!(parse_entry(&entry("OnlyShowIn=KDE;\n"), &l, "Hyprland").is_none());
        assert!(parse_entry(&entry("OnlyShowIn=KDE;\n"), &l, "KDE").is_some());
        assert!(parse_entry(&entry("NotShowIn=Hyprland;\n"), &l, "Hyprland").is_none());
        assert!(parse_entry(&entry("TryExec=/nonexistent/zz\n"), &l, "Hyprland").is_none());
    }

    #[test]
    fn icon_and_description_lines() {
        let l = locale_keys("fr_FR.UTF-8");
        let a = parse_entry(
            &entry("Icon=org.kde.dolphin\nComment=File manager\nComment[fr]=Gestionnaire de fichiers\n"),
            &l,
            "Hyprland",
        )
        .unwrap();
        assert_eq!(a.icon.as_deref(), Some("org.kde.dolphin"));
        assert_eq!(a.comment, "Gestionnaire de fichiers");
        // Réglages par défaut : exactement l'ancien affichage (le nom seul).
        assert_eq!(line_for(&a, false, false), "Dolphin");
        assert_eq!(
            line_for(&a, true, true),
            "Dolphin  —  Gestionnaire de fichiers\0icon\x1forg.kde.dolphin"
        );
        // Sans Comment : GenericName ; sans icône : icône générique ; octets de contrôle neutralisés.
        let b = parse_entry(&entry("GenericName=Fichiers\n"), &l, "Hyprland").unwrap();
        assert_eq!(b.comment, "Fichiers");
        assert!(line_for(&b, true, false).ends_with("\0icon\x1fapplication-x-executable"));
        let c = App {
            name: "A\x1fB\0C".into(),
            comment: "x\ny".into(),
            ..b.clone()
        };
        let line = line_for(&c, false, true);
        assert!(!line.contains(['\0', '\x1f', '\n']), "{line:?}");
        let long = App {
            comment: "é".repeat(200),
            ..b
        };
        assert!(line_for(&long, false, true).chars().count() < 90);
    }

    #[test]
    fn name_is_localized() {
        let l = locale_keys("fr_FR.UTF-8");
        let a = parse_entry(&entry("Name[fr]=Fichiers\n"), &l, "Hyprland").unwrap();
        assert_eq!(a.name, "Fichiers");
        let a = parse_entry(&entry("Name[de]=Dateien\n"), &l, "Hyprland").unwrap();
        assert_eq!(a.name, "Dolphin");
    }

    #[test]
    fn duplicates_across_directories_are_removed() {
        let t = std::env::temp_dir().join(format!("hs-apps-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let (a, b, c) = (
            t.join("a/applications"),
            t.join("b/applications"),
            t.join("c/applications"),
        );
        for d in [&a, &b, &c] {
            fs::create_dir_all(d).unwrap();
        }
        // Même identifiant dans deux dossiers, et même application sous un autre identifiant.
        fs::write(a.join("org.kde.dolphin.desktop"), entry("")).unwrap();
        fs::write(b.join("org.kde.dolphin.desktop"), entry("")).unwrap();
        fs::write(c.join("dolphin-copy.desktop"), entry("")).unwrap();
        // Masquée par le dossier prioritaire : reste masquée plus loin.
        fs::write(a.join("x.desktop"), entry("NoDisplay=true\n")).unwrap();
        fs::write(
            b.join("x.desktop"),
            "[Desktop Entry]\nType=Application\nName=X\nExec=x\n",
        )
        .unwrap();
        let apps = load_apps(&[a, b, c], &[], "Hyprland");
        assert_eq!(apps.len(), 1, "{apps:?}");
        assert_eq!(apps[0].exec, "dolphin");
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn kde_and_flatpak_dirs_are_added_when_missing_from_xdg() {
        let t = std::env::temp_dir().join(format!("hs-dirs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&t);
        let real = t.join("real/applications");
        fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(t.join("real"), t.join("link")).unwrap();
        let d = data_dirs(
            &t,
            Some(&t.join("real").to_string_lossy()),
            Some(&t.join("link").to_string_lossy()),
        );
        // `real` et `link` désignent le même dossier : une seule fois.
        assert_eq!(d.iter().filter(|p| p.starts_with(&t)).count(), 1, "{d:?}");
        let _ = fs::remove_dir_all(&t);
    }

    #[test]
    fn shipped_desktop_entries_are_listed() {
        // Les entrées livrées dans integrations/applications doivent apparaître dans le lanceur.
        let l = locale_keys("fr_FR.UTF-8");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../integrations/applications");
        let mut n = 0;
        for e in fs::read_dir(dir).unwrap().flatten() {
            let text = fs::read_to_string(e.path()).unwrap();
            let app = parse_entry(&text, &l, "Hyprland")
                .unwrap_or_else(|| panic!("{} ignorée par le lanceur", e.path().display()));
            assert!(!app.name.is_empty() && !app.exec.is_empty());
            n += 1;
        }
        assert!(n >= 2);
    }
}
