//! Thème clair/sombre annoncé aux applications : GTK 3/4, libadwaita, Electron, Flutter et
//! Qt (via le portail) lisent `org.freedesktop.appearance` ; le portail GTK le tire de gsettings.
//! Sans cela, elles restent claires même sur un thème sombre.

/// Sombre ou clair pour les applications : le choix manuel (`dark`, `light`), sinon la couleur
/// de fond du thème (`auto`).
pub fn wants_dark(app_scheme: &str, background: &str) -> bool {
    match app_scheme {
        "dark" => true,
        "light" => false,
        _ => protocols::palette::is_dark(background),
    }
}

/// Commandes shell, indépendantes les unes des autres (meilleur effort).
pub fn commands(dark: bool) -> Vec<String> {
    let scheme = if dark { "prefer-dark" } else { "prefer-light" };
    vec![format!(
        "gsettings set org.gnome.desktop.interface color-scheme '{scheme}' 2>/dev/null"
    )]
}

/// Réglages gsettings que Hyprsimple modifie : ils vivent dans dconf, donc survivent à la session
/// et se retrouvent dans KDE ou GNOME. On les note au démarrage et on les remet à la fin.
const KEYS: [(&str, &str); 3] = [
    ("org.gnome.desktop.interface", "cursor-theme"),
    ("org.gnome.desktop.interface", "cursor-size"),
    ("org.gnome.desktop.interface", "color-scheme"),
];

fn snapshot_path() -> std::path::PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|x| !x.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state")
        });
    base.join("hyprsimple/gsettings-before")
}

/// Valeur gsettings sûre à réécrire : texte simple entre apostrophes, ou entier.
fn safe_value(v: &str) -> bool {
    let quoted = v.len() >= 2
        && v.starts_with('\'')
        && v.ends_with('\'')
        && v[1..v.len() - 1]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || " _-.".contains(c));
    quoted || (!v.is_empty() && v.chars().all(|c| c.is_ascii_digit()))
}

/// Lignes `schéma clé valeur` → (schéma, clé, valeur), en ignorant tout ce qui n'est pas connu.
pub fn parse_snapshot(text: &str) -> Vec<(String, String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.splitn(3, ' ');
            let (s, k, v) = (f.next()?, f.next()?, f.next()?.trim());
            (KEYS.contains(&(s, k)) && safe_value(v))
                .then(|| (s.to_string(), k.to_string(), v.to_string()))
        })
        .collect()
}

/// Note les valeurs actuelles, une seule fois : si une session précédente s'est mal terminée, le
/// fichier garde les valeurs d'origine de l'utilisateur, pas les nôtres.
pub fn save_snapshot() {
    let path = snapshot_path();
    if path.exists() {
        return;
    }
    let mut text = String::new();
    for (schema, key) in KEYS {
        let got = protocols::proc::output(
            std::process::Command::new("gsettings").args(["get", schema, key]),
            std::time::Duration::from_secs(3),
        );
        if let Some(o) = got.ok().filter(|o| o.status.success()) {
            text.push_str(&format!(
                "{schema} {key} {}\n",
                String::from_utf8_lossy(&o.stdout).trim()
            ));
        }
    }
    if text.is_empty() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, text);
}

/// Remet les valeurs notées au démarrage (fin de session) puis oublie le fichier.
pub fn restore_snapshot() {
    let path = snapshot_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    for (schema, key, value) in parse_snapshot(&text) {
        let _ = protocols::proc::status(
            std::process::Command::new("gsettings").args(["set", &schema, &key, &value]),
            std::time::Duration::from_secs(3),
        );
    }
    let _ = std::fs::remove_file(path);
}

/// Applique tout de suite (changement de thème depuis les réglages).
pub fn apply_now(dark: bool) {
    for c in commands(dark) {
        let _ = protocols::proc::status(
            std::process::Command::new("sh").args(["-c", &c]),
            std::time::Duration::from_secs(3),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_scheme_overrides_theme() {
        assert!(wants_dark("dark", "#ffffff"));
        assert!(!wants_dark("light", "#000000"));
        assert!(wants_dark("auto", "#101010"));
        assert!(!wants_dark("auto", "#f0f0f0"));
    }

    #[test]
    fn dark_and_light_differ() {
        assert!(commands(true)[0].contains("prefer-dark"));
        assert!(commands(false)[0].contains("prefer-light"));
    }

    #[test]
    fn snapshot_keeps_only_known_safe_lines() {
        let t = "org.gnome.desktop.interface cursor-theme 'Breeze_Snow'\n\
                 org.gnome.desktop.interface cursor-size 24\n\
                 org.gnome.desktop.interface color-scheme 'default'\n\
                 org.gnome.desktop.interface gtk-theme 'X'\n\
                 org.gnome.desktop.interface cursor-theme '$(rm -rf ~)'\n";
        let v = parse_snapshot(t);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].2, "'Breeze_Snow'");
        assert_eq!(v[1].2, "24");
    }
}
