//! Détection de l'environnement : disposition du clavier et terminal disponibles.
//! Les fonctions pures (`*_from`) sont testées ; les enveloppes lisent le système réel.

use std::path::Path;

/// Terminaux essayés dans l'ordre quand celui choisi n'est pas installé.
const TERMINALS: &[&str] = &[
    "foot",
    "kitty",
    "alacritty",
    "wezterm",
    "konsole",
    "gnome-terminal",
    "xfce4-terminal",
    "xterm",
];

fn in_path(bin: &str, path: &str) -> bool {
    path.split(':')
        .filter(|d| !d.is_empty())
        .any(|d| Path::new(d).join(bin).is_file())
}

/// Premier mot d'une commande (`foot -e fish` → `foot`).
fn program(cmd: &str) -> &str {
    cmd.split_whitespace().next().unwrap_or("")
}

/// Renvoie la commande demandée si son programme existe, sinon le premier terminal connu installé.
pub fn terminal_from(wanted: &str, path: &str) -> String {
    let p = program(wanted);
    if !p.is_empty() && (p.contains('/') && Path::new(p).is_file() || in_path(p, path)) {
        return wanted.to_string();
    }
    TERMINALS
        .iter()
        .find(|t| in_path(t, path))
        .map_or_else(|| wanted.to_string(), |t| (*t).to_string())
}

pub fn terminal(wanted: &str) -> String {
    terminal_from(wanted, &std::env::var("PATH").unwrap_or_default())
}

/// Garde la partie « disposition » d'un nom de keymap console (`fr-latin1` → `fr`, `us` → `us`).
fn layout_from_keymap(k: &str) -> Option<String> {
    let base = k.trim().split(['-', '.', '_']).next()?.to_ascii_lowercase();
    // Quelques keymaps console dont le nom n'est pas le code XKB.
    let xkb = match base.as_str() {
        "uk" => "gb",
        "br" => "br",
        "de" | "fr" | "us" | "es" | "it" | "be" | "ch" | "pt" | "se" | "no" | "dk" | "fi"
        | "pl" | "cz" | "ru" | "gb" | "ca" => base.as_str(),
        "azerty" => "fr",
        "qwertz" => "de",
        "dvorak" => "us",
        _ => return None,
    };
    Some(xkb.to_string())
}

/// `fr_FR.UTF-8` → `fr`, `en_US.UTF-8` → `us`, `en_GB` → `gb`, `de_CH` → `ch`.
fn layout_from_locale(l: &str) -> Option<String> {
    let l = l.split(['.', '@']).next()?;
    let (lang, country) = l.split_once('_').unwrap_or((l, ""));
    let country = country.to_ascii_lowercase();
    let lang = lang.to_ascii_lowercase();
    match (lang.as_str(), country.as_str()) {
        ("c" | "posix", _) | ("", _) => None,
        ("en", "us" | "") => Some("us".into()),
        ("en", c) => Some(if c == "uk" {
            "gb".into()
        } else {
            c.to_string()
        }),
        ("fr", "ca") => Some("ca".into()),
        ("fr", "be") => Some("be".into()),
        ("fr", "ch") | ("de", "ch") => Some("ch".into()),
        (l, _) if l.len() == 2 && l.chars().all(|c| c.is_ascii_lowercase()) => Some(l.to_string()),
        _ => None,
    }
}

/// Valeur d'une clé `KEY=valeur` / `KEY="valeur"` dans un fichier de réglages.
fn kv(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.trim().split_once('=')?;
        (k.trim() == key).then(|| v.trim().trim_matches(['"', '\'']).to_string())
    })
}

/// `Option "XkbLayout" "fr"` dans la config X11 écrite par localectl.
fn xkb_option(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let mut it = l.split('"');
        let _ = it.next()?;
        (it.next()? == "XkbLayout").then(|| it.nth(1).map(str::to_string))?
    })
}

/// Choisit la disposition : X11 (localectl) > keymap console > langue du système > `us`.
pub fn keyboard_from(x11: &str, vconsole: &str, locale: &str) -> String {
    let first = |s: &str| s.split(',').next().unwrap_or("").trim().to_string();
    xkb_option(x11)
        .map(|s| first(&s))
        .filter(|s| !s.is_empty())
        .or_else(|| kv(vconsole, "KEYMAP").and_then(|k| layout_from_keymap(&k)))
        .or_else(|| layout_from_locale(locale))
        .unwrap_or_else(|| "us".into())
}

/// `auto` → détecte ; toute autre valeur est gardée telle quelle.
pub fn keyboard(setting: &str) -> String {
    if setting != "auto" {
        return setting.to_string();
    }
    let read = |p: &str| std::fs::read_to_string(p).unwrap_or_default();
    let mut x11 = read("/etc/X11/xorg.conf.d/00-keyboard.conf");
    if x11.is_empty() {
        x11 = read("/etc/X11/xorg.conf.d/90-keyboard-layout.conf");
    }
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .or_else(|| kv(&read("/etc/locale.conf"), "LANG"))
        .unwrap_or_default();
    keyboard_from(&x11, &read("/etc/vconsole.conf"), &locale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_priorities() {
        let x11 = "Section \"InputClass\"\n  Option \"XkbLayout\" \"fr,us\"\nEndSection";
        assert_eq!(keyboard_from(x11, "KEYMAP=us", "en_US.UTF-8"), "fr");
        assert_eq!(keyboard_from("", "KEYMAP=fr-latin1\n", "en_US"), "fr");
        assert_eq!(keyboard_from("", "KEYMAP=de-latin1-nodeadkeys", ""), "de");
        assert_eq!(keyboard_from("", "", "fr_FR.UTF-8"), "fr");
        assert_eq!(keyboard_from("", "", "en_GB.UTF-8"), "gb");
        assert_eq!(keyboard_from("", "", "en_US.UTF-8"), "us");
        assert_eq!(keyboard_from("", "", "fr_BE.UTF-8"), "be");
        assert_eq!(keyboard_from("", "", "C"), "us");
        assert_eq!(keyboard_from("", "KEYMAP=inconnu", ""), "us");
    }

    #[test]
    fn explicit_layout_is_kept() {
        assert_eq!(keyboard("us"), "us");
    }

    #[test]
    fn terminal_falls_back() {
        let d = std::env::temp_dir().join(format!("hs-term-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("kitty"), "").unwrap();
        let p = d.to_str().unwrap();
        assert_eq!(terminal_from("foot", p), "kitty");
        assert_eq!(terminal_from("kitty -e fish", p), "kitty -e fish");
        assert_eq!(terminal_from("foot", "/nonexistent"), "foot");
        std::fs::remove_dir_all(d).ok();
    }
}
