//! hyprshot-menu : fenêtre de capture d'écran (un bouton plein écran, zone, fenêtre).
//! Programme qui s'exécute puis se termine, sans service. Il masque sa fenêtre, laisse au
//! compositeur le temps de la retirer, puis lance `hyprshot` (qui enregistre l'image,
//! la copie dans le presse-papiers et notifie).
use slint::ComponentHandle;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

slint::include_modules!();

fn color(s: &str) -> slint::Color {
    let (r, g, b) = protocols::palette::rgb(s);
    slint::Color::from_rgb_u8(r, g, b)
}

/// Applique le thème Hyprsimple actif (couleurs, police, arrondi, style des contours).
fn apply_theme(win: &CaptureWindow) {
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

/// `hyprshot` à côté de ce binaire s'il y est, sinon dans le PATH.
fn shot_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprshot")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("hyprshot"))
}

fn main() -> Result<(), slint::PlatformError> {
    // Une seule fenêtre : la relancer pendant qu'elle est ouverte ne fait rien. Verrou impossible
    // (dossier d'exécution inaccessible) : on ouvre quand même.
    let lock = protocols::single_instance("hyprshot-menu");
    if matches!(lock, Ok(None)) {
        return Ok(());
    }
    // La plateforme doit exister avant de définir l'identifiant : sans lui, la règle Hyprland
    // « popup flottant » ne reconnaît pas la fenêtre.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .select()?;
    if let Err(e) = slint::set_xdg_app_id("hyprshot-menu") {
        eprintln!("hyprshot : identifiant d application non défini : {e}");
    }
    let win = CaptureWindow::new()?;
    apply_theme(&win);
    let weak = win.as_weak();
    win.on_capture(move |mode| {
        let mode = mode.to_string();
        if let Some(w) = weak.upgrade() {
            let _ = w.hide();
        }
        // Thread séparé : la boucle de la fenêtre doit pouvoir la retirer avant la capture.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            let status = Command::new(shot_binary()).arg(&mode).status();
            if !matches!(status, Ok(s) if s.success()) {
                let msg = match status {
                    Ok(s) => format!("hyprshot {mode} a échoué ({s})"),
                    Err(e) => format!("hyprshot introuvable ou illisible : {e}"),
                };
                eprintln!("hyprshot-menu: {msg}");
                let _ = Command::new("notify-send")
                    .args(["Hyprshot", &msg])
                    .status();
            }
            let _ = slint::quit_event_loop();
        });
    });
    // Test sans souris : `--click screen|region|window` déclenche le bouton après 1 s.
    let args: Vec<String> = std::env::args().collect();
    if let Some(mode) = args
        .iter()
        .position(|a| a == "--click")
        .and_then(|i| args.get(i + 1))
    {
        let (weak, mode) = (win.as_weak(), mode.clone());
        slint::Timer::single_shot(Duration::from_secs(1), move || {
            if let Some(w) = weak.upgrade() {
                w.invoke_capture(mode.clone().into());
            }
        });
    }
    // `run()` s'arrêterait dès que la fenêtre est masquée, avant la capture : on garde la boucle
    // jusqu'à `quit_event_loop`, appelé une fois `hyprshot` terminé.
    win.show()?;
    slint::run_event_loop_until_quit()
}
