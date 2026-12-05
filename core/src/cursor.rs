//! Curseur de souris : commandes qui appliquent le thème choisi (Hyprland, XWayland, GTK, Qt).
//! Le nom du thème est validé par la configuration (lettres, chiffres, `_ - .`) : sûr dans un shell.

/// Commandes shell, dans l'ordre. Vide si aucun thème n'est imposé.
pub fn commands(theme: &str, size: u32) -> Vec<String> {
    if theme.is_empty() {
        return Vec::new();
    }
    let env = format!(
        "XCURSOR_THEME={theme} XCURSOR_SIZE={size} HYPRCURSOR_THEME={theme} HYPRCURSOR_SIZE={size}"
    );
    vec![
        format!("hyprctl setcursor {theme} {size}"),
        format!("systemctl --user set-environment {env}"),
        format!("dbus-update-activation-environment --systemd {env}"),
        format!("gsettings set org.gnome.desktop.interface cursor-theme '{theme}' 2>/dev/null"),
        format!("gsettings set org.gnome.desktop.interface cursor-size {size} 2>/dev/null"),
    ]
}

/// Applique tout de suite (changement depuis les réglages). Meilleur effort : chaque commande
/// est indépendante, l'absence de gsettings ou de systemd ne bloque rien.
pub fn apply_now(theme: &str, size: u32) {
    for c in commands(theme, size) {
        let _ = std::process::Command::new("sh")
            .args(["-c", &c])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_without_theme() {
        assert!(commands("", 24).is_empty());
    }

    #[test]
    fn sets_every_layer() {
        let c = commands("Bibata-Modern-Ice", 32).join("\n");
        assert!(c.contains("hyprctl setcursor Bibata-Modern-Ice 32"));
        assert!(c.contains("XCURSOR_THEME=Bibata-Modern-Ice"));
        assert!(c.contains("cursor-size 32"));
    }
}
