//! hyprsimple-capture : fenêtre de capture d'écran (un bouton plein écran, zone, fenêtre).
//! Programme qui s'exécute puis se termine, sans service. Il masque sa fenêtre, laisse au
//! compositeur le temps de la retirer, puis lance `hyprsimple-shot` (qui enregistre l'image,
//! la copie dans le presse-papiers et notifie).
use slint::ComponentHandle;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

slint::include_modules!();

/// `hyprsimple-shot` à côté de ce binaire s'il y est, sinon dans le PATH.
fn shot_binary() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("hyprsimple-shot")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("hyprsimple-shot"))
}

fn main() -> Result<(), slint::PlatformError> {
    let _ = slint::set_xdg_app_id("hyprsimple-capture");
    let win = CaptureWindow::new()?;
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
                    Ok(s) => format!("hyprsimple-shot {mode} a échoué ({s})"),
                    Err(e) => format!("hyprsimple-shot introuvable ou illisible : {e}"),
                };
                eprintln!("hyprsimple-capture: {msg}");
                let _ = Command::new("notify-send").args(["Capture d'écran", &msg]).status();
            }
            let _ = slint::quit_event_loop();
        });
    });
    // Test sans souris : `--click screen|region|window` déclenche le bouton après 1 s.
    let args: Vec<String> = std::env::args().collect();
    if let Some(mode) = args.iter().position(|a| a == "--click").and_then(|i| args.get(i + 1)) {
        let (weak, mode) = (win.as_weak(), mode.clone());
        slint::Timer::single_shot(Duration::from_secs(1), move || {
            if let Some(w) = weak.upgrade() {
                w.invoke_capture(mode.clone().into());
            }
        });
    }
    // `run()` s'arrêterait dès que la fenêtre est masquée, avant la capture : on garde la boucle
    // jusqu'à `quit_event_loop`, appelé une fois `hyprsimple-shot` terminé.
    win.show()?;
    slint::run_event_loop_until_quit()
}
