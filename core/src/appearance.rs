//! Thème clair/sombre annoncé aux applications : GTK 3/4, libadwaita, Electron, Flutter et
//! Qt (via le portail) lisent `org.freedesktop.appearance` ; le portail GTK le tire de gsettings.
//! Sans cela, elles restent claires même sur un thème sombre.

/// Commandes shell, indépendantes les unes des autres (meilleur effort).
pub fn commands(dark: bool) -> Vec<String> {
    let scheme = if dark { "prefer-dark" } else { "prefer-light" };
    vec![format!(
        "gsettings set org.gnome.desktop.interface color-scheme '{scheme}' 2>/dev/null"
    )]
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
    fn dark_and_light_differ() {
        assert!(commands(true)[0].contains("prefer-dark"));
        assert!(commands(false)[0].contains("prefer-light"));
    }
}
