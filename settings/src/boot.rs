//! Démarrage et sessions : thèmes Plymouth installés, sessions de connexion installées.
//! Les analyseurs sont purs (testés) ; seuls `list_*` et `set_plymouth` touchent au système.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlymouthTheme {
    pub id: String,
    pub name: String,
    pub description: String,
    pub module: String,
    /// Couleur de fond (r, g, b) lue dans le script du thème quand il la fixe.
    pub background: Option<(u8, u8, u8)>,
    pub preview: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub kind: &'static str,
}

fn ini(text: &str, section: &str, key: &str) -> Option<String> {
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

/// Lit un fichier `.desktop` de session. `None` si la session est cachée.
pub fn parse_session(text: &str, kind: &'static str) -> Option<Session> {
    let get = |k| ini(text, "Desktop Entry", k);
    if get("Hidden").is_some_and(|v| v == "true") || get("NoDisplay").is_some_and(|v| v == "true") {
        return None;
    }
    Some(Session {
        name: get("Name")?,
        comment: get("Comment").unwrap_or_default(),
        exec: get("Exec").unwrap_or_default(),
        kind,
    })
}

/// `.plymouth` + script optionnel du thème.
pub fn parse_theme(id: &str, plymouth: &str, script: &str) -> PlymouthTheme {
    let get = |k| ini(plymouth, "Plymouth Theme", k);
    PlymouthTheme {
        id: id.to_string(),
        name: get("Name").unwrap_or_else(|| id.to_string()),
        description: get("Description").unwrap_or_default(),
        module: get("ModuleName").unwrap_or_default(),
        background: script_background(script),
        preview: None,
    }
}

/// `Window.SetBackgroundTopColor(0.07, 0.07, 0.11);` → (18, 18, 28).
pub fn script_background(script: &str) -> Option<(u8, u8, u8)> {
    let l = script
        .lines()
        .find(|l| l.contains("SetBackgroundTopColor") && !l.trim_start().starts_with('#'))?;
    let inner = l.split_once('(')?.1.split_once(')')?.0;
    let v: Vec<f32> = inner
        .split(',')
        .filter_map(|x| x.trim().parse().ok())
        .collect();
    let c = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    (v.len() >= 3).then(|| (c(v[0]), c(v[1]), c(v[2])))
}

/// `Theme=name` de plymouthd.conf.
pub fn current_theme(conf: &str) -> Option<String> {
    ini(conf, "Daemon", "Theme")
}

/// Un nom de thème sûr à passer à une commande : pas d'option, pas de chemin.
pub fn valid_theme_id(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['-', '.'])
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+'))
}

pub fn list_plymouth(root: &Path) -> Vec<PlymouthTheme> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(root) else {
        return out;
    };
    for e in rd.flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let dir = e.path();
        let Ok(p) = std::fs::read_to_string(dir.join(format!("{id}.plymouth"))) else {
            continue;
        };
        let script_name = ini(&p, "script", "ScriptFile").unwrap_or_default();
        let script = std::fs::read_to_string(&script_name).unwrap_or_default();
        let mut t = parse_theme(&id, &p, &script);
        t.preview = ["preview.png", "screenshot.png", "logo.png", "watermark.png"]
            .iter()
            .map(|n| dir.join(n))
            .find(|f| f.is_file());
        out.push(t);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

pub fn list_sessions(roots: &[(&Path, &'static str)]) -> Vec<Session> {
    let mut out = Vec::new();
    for (dir, kind) in roots {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "desktop"))
            .collect();
        files.sort();
        for f in files {
            if let Some(s) = std::fs::read_to_string(&f)
                .ok()
                .and_then(|t| parse_session(&t, kind))
            {
                out.push(s);
            }
        }
    }
    out
}

pub const PLYMOUTH_DIR: &str = "/usr/share/plymouth/themes";
pub const PLYMOUTH_CONF: &str = "/etc/plymouth/plymouthd.conf";

/// Change le thème par défaut (demande le mot de passe via pkexec). N'écrit pas l'initramfs.
pub fn set_plymouth(id: &str) -> Result<(), String> {
    if !valid_theme_id(id) {
        return Err("nom de thème invalide".into());
    }
    let st = std::process::Command::new("pkexec")
        .args(["plymouth-set-default-theme", "--", id])
        .status()
        .map_err(|e| format!("pkexec indisponible : {e}"))?;
    st.success()
        .then_some(())
        .ok_or_else(|| "changement refusé ou échoué".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_files() {
        let t = "[Desktop Entry]\nName=Hyprland\nComment=An independent tiling Wayland compositor\nExec=Hyprland\nType=Application\n";
        let s = parse_session(t, "wayland").unwrap();
        assert_eq!((s.name.as_str(), s.exec.as_str()), ("Hyprland", "Hyprland"));
        assert!(parse_session("[Desktop Entry]\nName=X\nNoDisplay=true\n", "x11").is_none());
        assert!(parse_session("rien", "x11").is_none());
    }

    #[test]
    fn plymouth_theme_parsing() {
        let p = "[Plymouth Theme]\nName=Hyprsimple\nDescription=Fond uni\nModuleName=script\n";
        let s = "# SetBackgroundTopColor(1,1,1)\nWindow.SetBackgroundTopColor(0.07, 0.07, 0.11);\n";
        let t = parse_theme("hyprsimple", p, s);
        assert_eq!(
            (t.name.as_str(), t.module.as_str()),
            ("Hyprsimple", "script")
        );
        assert_eq!(t.background, Some((18, 18, 28)));
        assert_eq!(parse_theme("x", "", "").name, "x");
        assert_eq!(
            current_theme("[Daemon]\nTheme=bgrt\nShowDelay=0\n").as_deref(),
            Some("bgrt")
        );
    }

    #[test]
    fn theme_ids_cannot_inject() {
        assert!(valid_theme_id("arch-charge"));
        assert!(!valid_theme_id("--reset"));
        assert!(!valid_theme_id("../x"));
        assert!(!valid_theme_id("a b"));
        assert!(!valid_theme_id(""));
    }
}
