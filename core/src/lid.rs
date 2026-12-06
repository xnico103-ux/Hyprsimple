//! Capot du portable : action à la fermeture (veille, écran éteint PC allumé, verrouillage, rien).
//!
//! Par défaut logind met le PC en veille à la fermeture. Dès que le réglage demande autre chose,
//! on pose un « inhibiteur » logind (processus `systemd-inhibit`, tué avec le cœur : logind reprend
//! alors la main) et c'est ce module qui agit. L'état du capot est relu toutes les 2 s dans
//! `/proc/acpi/button/lid` (un fichier de quelques octets, aucun processus) ; sans capot
//! (PC de bureau), le fil ne démarre pas.
use crate::engine::Engine;
use crate::hypr;
use protocols::config::CoreCfg;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Act {
    Suspend,
    ScreenOff,
    Lock,
    Nothing,
}

/// `state:      closed` → `Some(true)`.
pub fn parse_lid(text: &str) -> Option<bool> {
    match text.split(':').nth(1)?.trim() {
        "closed" => Some(true),
        "open" => Some(false),
        _ => None,
    }
}

/// Action réellement exécutée : avec un écran externe, la veille est remplacée par l'extinction
/// de l'écran du portable si le réglage le demande.
pub fn effective(c: &CoreCfg, externals: usize) -> Act {
    match c.lid_action.as_str() {
        "suspend" if c.lid_keep_awake_external && externals > 0 => Act::ScreenOff,
        "suspend" => Act::Suspend,
        "screen-off" => Act::ScreenOff,
        "lock" => Act::Lock,
        _ => Act::Nothing,
    }
}

/// Faut-il retenir logind ? Seulement si on veut agir autrement que par sa veille d'origine.
pub fn needs_inhibitor(c: &CoreCfg) -> bool {
    !(c.lid_action == "suspend" && !c.lid_keep_awake_external)
}

fn lid_file() -> Option<std::path::PathBuf> {
    std::fs::read_dir("/proc/acpi/button/lid")
        .ok()?
        .flatten()
        .map(|e| e.path().join("state"))
        .find(|p| p.is_file())
}

fn closed(path: &std::path::Path) -> Option<bool> {
    parse_lid(&std::fs::read_to_string(path).ok()?)
}

fn spawn_inhibitor() -> Option<Child> {
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new("systemd-inhibit");
    cmd.args([
        "--what=handle-lid-switch",
        "--who=Hyprsimple",
        "--why=Action du capot réglée dans Hyprsimple",
        "--mode=block",
        "sleep",
        "infinity",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    // SAFETY: `prctl` est async-signal-safe ; si le cœur disparaît, l'inhibiteur disparaît avec lui.
    unsafe {
        cmd.pre_exec(|| {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    cmd.spawn().ok()
}

fn act(engine: &Engine, action: Act) {
    let Some(dir) = &engine.hypr_dir else { return };
    let monitors = hypr::request_at(dir, "j/monitors").unwrap_or_default();
    match action {
        Act::Suspend => {
            let _ = protocols::proc::status(
                Command::new("systemctl").arg("suspend"),
                Duration::from_secs(10),
            );
        }
        Act::ScreenOff | Act::Lock => {
            if action == Act::Lock {
                let _ = protocols::proc::status(
                    Command::new("loginctl").arg("lock-session"),
                    Duration::from_secs(5),
                );
            }
            let (internal, _) = hypr::outputs_split(&monitors).unwrap_or_default();
            if internal.is_empty() {
                let _ = hypr::dpms(dir, false, None); // pas d'écran interne identifié : tous
            }
            for m in internal {
                let _ = hypr::dpms(dir, false, Some(&m));
            }
        }
        Act::Nothing => {}
    }
}

fn reopened(engine: &Engine) {
    if let Some(dir) = &engine.hypr_dir {
        let _ = hypr::dpms(dir, true, None);
    }
}

pub fn watch(engine: Arc<Engine>) {
    let Some(path) = lid_file() else { return }; // PC de bureau
    let mut inhibitor: Option<Child> = None;
    let mut cfg = engine.load().core;
    let mut cfg_at = Instant::now();
    let mut was_closed = closed(&path).unwrap_or(false);
    loop {
        if cfg_at.elapsed() > Duration::from_secs(20) {
            cfg = engine.load().core;
            cfg_at = Instant::now();
        }
        // L'inhibiteur suit le réglage : posé seulement quand il sert, relevé si le processus meurt.
        let want = needs_inhibitor(&cfg);
        if let Some(c) = inhibitor.as_mut() {
            if !want || c.try_wait().ok().flatten().is_some() {
                let _ = c.kill();
                let _ = c.wait();
                inhibitor = None;
            }
        }
        if want && inhibitor.is_none() {
            inhibitor = spawn_inhibitor();
        }
        if let Some(now) = closed(&path) {
            if now != was_closed {
                was_closed = now;
                cfg = engine.load().core; // réglage frais au moment de l'événement
                cfg_at = Instant::now();
                if inhibitor.is_some() {
                    if now {
                        let ext = engine
                            .hypr_dir
                            .as_ref()
                            .and_then(|d| hypr::request_at(d, "j/monitors").ok())
                            .and_then(|m| hypr::outputs_split(&m))
                            .map_or(0, |(_, e)| e.len());
                        act(&engine, effective(&cfg, ext));
                    } else {
                        reopened(&engine);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(action: &str, keep: bool) -> CoreCfg {
        CoreCfg {
            lid_action: action.into(),
            lid_keep_awake_external: keep,
            ..Default::default()
        }
    }

    #[test]
    fn lid_state_is_parsed() {
        assert_eq!(parse_lid("state:      closed\n"), Some(true));
        assert_eq!(parse_lid("state:      open\n"), Some(false));
        assert_eq!(parse_lid("n'importe quoi"), None);
    }

    #[test]
    fn external_screen_keeps_the_pc_awake() {
        assert_eq!(effective(&cfg("suspend", true), 0), Act::Suspend);
        assert_eq!(effective(&cfg("suspend", true), 1), Act::ScreenOff);
        assert_eq!(effective(&cfg("suspend", false), 1), Act::Suspend);
        assert_eq!(effective(&cfg("screen-off", true), 0), Act::ScreenOff);
        assert_eq!(effective(&cfg("lock", true), 1), Act::Lock);
        assert_eq!(effective(&cfg("nothing", true), 0), Act::Nothing);
    }

    #[test]
    fn logind_keeps_control_when_nothing_changes() {
        assert!(!needs_inhibitor(&cfg("suspend", false)));
        assert!(needs_inhibitor(&cfg("suspend", true)));
        assert!(needs_inhibitor(&cfg("screen-off", false)));
    }
}
