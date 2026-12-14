//! hyprsimple-askpass : petite fenêtre qui demande le mot de passe administrateur.
//!
//! Programme appelé par `sudo -A` (variable `SUDO_ASKPASS`, voir sudo(8)) : sudo le lance quand
//! il a besoin d'un mot de passe et qu'il n'y a pas de terminal ; il lit le mot de passe sur la
//! SORTIE STANDARD de ce programme. Même technique de fenêtre que Hyprshot (`hyprsimple-capture`) :
//! une fenêtre flottante (règle Hyprland sur l'identifiant `hyprsimple-askpass`), thème Hyprsimple,
//! aucun service. Annuler ou fermer sort avec le code 1 : sudo abandonne.
//!
//! Le mot de passe n'est ni journalisé, ni écrit dans un fichier, ni passé en argument : il va
//! directement de la fenêtre vers sudo, puis le processus se termine.
use slint::ComponentHandle;
use std::io::Write;

slint::include_modules!();

fn color(s: &str) -> slint::Color {
    let h = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    slint::Color::from_rgb_u8(p(0), p(2), p(4))
}

/// Applique le thème Hyprsimple actif (couleurs, police, arrondi, style des contours).
fn apply_theme(win: &AskpassWindow) {
    let t =
        <protocols::config::ThemeCfg as protocols::config::Component>::load().unwrap_or_default();
    let g = win.global::<Theme>();
    g.set_bg(color(&t.background));
    g.set_surface(color(&t.surface));
    g.set_text(color(&t.foreground));
    g.set_accent(color(&t.accent));
    g.set_on_accent(color(&t.background));
    g.set_radius(t.rounding.min(16) as f32);
    g.set_font(t.font.as_str().into());
    g.set_outline(matches!(
        t.widget_style,
        protocols::config::WidgetStyle::Outline
    ));
}

/// Texte affiché venant d'un autre programme : une seule ligne, sans caractère de contrôle,
/// de longueur bornée (la fenêtre ne doit pas pouvoir être détournée pour afficher un roman).
fn clean(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn main() -> Result<(), slint::PlatformError> {
    // sudo passe son message (« [sudo] password for nix: ») en premier argument.
    let prompt = clean(&std::env::args().nth(1).unwrap_or_default(), 120);
    // Le programme appelant dit POURQUOI il demande (affichage seulement : rien ne s'y fie).
    let reason = clean(
        &std::env::var("HYPRSIMPLE_ASKPASS_REASON").unwrap_or_default(),
        160,
    );

    // La plateforme doit exister avant de définir l'identifiant : sans lui, la règle Hyprland
    // « popup flottant » ne reconnaît pas la fenêtre.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .select()?;
    if let Err(e) = slint::set_xdg_app_id("hyprsimple-askpass") {
        eprintln!("hyprsimple-askpass : identifiant d'application non défini : {e}");
    }
    let win = AskpassWindow::new()?;
    apply_theme(&win);
    win.set_reason(reason.into());
    win.set_prompt(prompt.into());
    win.on_accepted(|pw| {
        let mut out = std::io::stdout().lock();
        let ok = out
            .write_all(pw.as_bytes())
            .and_then(|()| out.write_all(b"\n"))
            .and_then(|()| out.flush());
        // On sort tout de suite : le mot de passe ne reste pas en mémoire plus que nécessaire.
        std::process::exit(if ok.is_ok() { 0 } else { 1 });
    });
    win.on_cancelled(|| std::process::exit(1));
    // Fermer la fenêtre = annuler.
    win.window().on_close_requested(|| std::process::exit(1));
    win.run()
}

#[cfg(test)]
mod tests {
    use super::clean;

    #[test]
    fn displayed_text_is_one_bounded_line() {
        assert_eq!(clean("a\nb\tc\u{1b}[31m", 50), "a b c [31m");
        assert_eq!(clean("x".repeat(500).as_str(), 10).len(), 10);
        assert_eq!(clean("  hop  ", 50), "hop");
    }
}
