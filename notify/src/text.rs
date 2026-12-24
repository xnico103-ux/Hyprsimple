//! Mise en forme d'une notification pour l'affichage de Hyprland (texte brut).

use std::time::Duration;

const MAX_CHARS: usize = 200;

/// Durée d'affichage : celle demandée par l'application, bornée entre 2 et 10 secondes.
/// -1 (au choix du serveur) donne 5 s ; 0 (jamais) et les alertes critiques, 10 s.
pub fn duration(expire_timeout_ms: i32, critical: bool) -> Duration {
    let ms = match expire_timeout_ms {
        _ if critical => 10_000,
        0 => 10_000,
        t if t < 0 => 5_000,
        t => t.clamp(2_000, 10_000),
    };
    Duration::from_millis(ms as u64)
}

/// Retire les balises simples autorisées par la spécification (`a < b` reste intact).
fn strip_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let tag = rest[1..].trim_start_matches('/');
        let name_end = tag
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(tag.len());
        let known = matches!(&tag[..name_end], "a" | "b" | "i" | "u" | "img" | "br");
        match rest.find('>') {
            Some(end) if known => rest = &rest[end + 1..],
            _ => {
                out.push('<');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// « Application — titre : texte » sur une ligne, sans caractères de contrôle, raccourci.
pub fn message(app: &str, summary: &str, body: &str) -> String {
    let body = strip_markup(body);
    let mut msg = String::new();
    for (part, separator) in [(app, ""), (summary, " — "), (&body, " : ")] {
        let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
        if part.is_empty() {
            continue;
        }
        if !msg.is_empty() {
            msg.push_str(separator);
        }
        msg.push_str(&part);
    }
    msg.retain(|c| !c.is_control());
    if msg.is_empty() {
        return "Notification".into();
    }
    match msg.char_indices().nth(MAX_CHARS) {
        Some((cut, _)) => format!("{}…", &msg[..cut]),
        None => msg,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_is_removed_but_not_plain_signs() {
        assert_eq!(
            message(
                "Discord",
                "Ami",
                "<b>salut</b>\n<a href=\"x/y\">lien</a> a &lt; b, 1 < 2"
            ),
            "Discord — Ami : salut lien a < b, 1 < 2"
        );
        assert_eq!(message("", "Titre", ""), "Titre");
        assert_eq!(message("", "", ""), "Notification");
        assert_eq!(
            message("é", &"é".repeat(500), "").chars().count(),
            MAX_CHARS + 1
        );
    }

    #[test]
    fn durations_are_bounded() {
        assert_eq!(duration(-1, false).as_secs(), 5);
        assert_eq!(duration(0, false).as_secs(), 10);
        assert_eq!(duration(100, false).as_secs(), 2);
        assert_eq!(duration(60_000, false).as_secs(), 10);
        assert_eq!(duration(100, true).as_secs(), 10);
    }
}
