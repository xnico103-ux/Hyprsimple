//! Sélecteur de fichier : délègue à l'outil de dialogue présent sur le système
//! (zenity, kdialog, yad). Aucune dépendance de compilation ; absent → message clair.
use std::process::{Command, Stdio};

/// Outils essayés dans l'ordre, avec leurs arguments.
fn candidates() -> [(&'static str, Vec<&'static str>); 3] {
    [
        (
            "zenity",
            vec![
                "--file-selection",
                "--title=Choisir un fond d'écran",
                "--file-filter=Images, vidéos et shaders | *.png *.jpg *.jpeg *.webp *.gif *.mp4 *.webm *.mkv *.mov *.glsl *.frag",
                "--file-filter=Tous les fichiers | *",
            ],
        ),
        (
            "kdialog",
            vec![
                "--getopenfilename",
                ".",
                "*.png *.jpg *.jpeg *.webp *.gif *.mp4 *.webm *.mkv *.mov *.glsl *.frag|Images, vidéos et shaders\n*|Tous les fichiers",
            ],
        ),
        ("yad", vec!["--file", "--title=Choisir un fond d'écran"]),
    ]
}

/// Sortie standard d'un dialogue → chemin choisi (première ligne non vide).
pub fn parse_output(out: &[u8]) -> Option<String> {
    String::from_utf8_lossy(out)
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(String::from)
}

/// `Ok(Some(chemin))` choisi, `Ok(None)` annulé, `Err` si aucun outil n'est installé.
pub fn pick() -> Result<Option<String>, String> {
    for (tool, args) in candidates() {
        match Command::new(tool)
            .args(&args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            Ok(o) => {
                return Ok(if o.status.success() {
                    parse_output(&o.stdout)
                } else {
                    None
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{tool}: {e}")),
        }
    }
    Err("aucun sélecteur de fichier trouvé (installez zenity ou kdialog)".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_first_non_empty_line() {
        assert_eq!(
            parse_output(b"/home/u/fond.png\n"),
            Some("/home/u/fond.png".into())
        );
        assert_eq!(
            parse_output(b"\n  \n/a b/c.mp4  \n"),
            Some("/a b/c.mp4".into())
        );
        assert_eq!(parse_output(b""), None);
    }

    #[test]
    fn candidates_are_known_tools() {
        assert!(candidates().iter().any(|(t, _)| *t == "zenity"));
    }
}
