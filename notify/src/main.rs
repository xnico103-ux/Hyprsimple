//! hyprsimple-notify : répond au service D-Bus « org.freedesktop.Notifications » et affiche le
//! texte avec les notifications intégrées à Hyprland.
//!
//! Ce n'est pas un démon : D-Bus le lance quand une application notifie, et il se ferme après
//! `IDLE` sans activité. Sans lui, certaines applications (Electron) se figent en attendant une
//! réponse qui ne vient pas.

mod hyprland;
mod text;

use std::collections::HashMap;
use std::process::{Command, ExitCode};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedValue, Value};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IDLE: Duration = Duration::from_secs(30);
/// Raisons de fermeture définies par la spécification.
const EXPIRED: u32 = 1;
const CLOSED_BY_APP: u32 = 3;

/// Ce que la boucle principale doit savoir : les notifications encore à l'écran.
struct State {
    next_id: u32,
    on_screen: Vec<(u32, Instant)>,
    last_activity: Instant,
}

impl State {
    fn new(now: Instant) -> Self {
        State {
            next_id: 1,
            on_screen: Vec::new(),
            last_activity: now,
        }
    }

    /// Enregistre une notification et renvoie son numéro (`replaces` s'il est donné, jamais 0).
    fn add(&mut self, replaces: u32, shown: Duration, now: Instant) -> u32 {
        let id = if replaces != 0 {
            self.on_screen.retain(|(i, _)| *i != replaces);
            replaces
        } else {
            let id = self.next_id;
            self.next_id = self.next_id.checked_add(1).unwrap_or(1);
            id
        };
        self.on_screen.push((id, now + shown));
        self.last_activity = now;
        id
    }

    fn take_expired(&mut self, now: Instant) -> Vec<u32> {
        let mut out = Vec::new();
        self.on_screen.retain(|(id, end)| {
            let expired = *end <= now;
            if expired {
                out.push(*id);
            }
            !expired
        });
        out
    }

    fn idle(&self, now: Instant) -> bool {
        self.on_screen.is_empty() && now.duration_since(self.last_activity) >= IDLE
    }
}

struct Server(Arc<Mutex<State>>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)] // signature imposée par la spécification
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        _actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let critical = matches!(hints.get("urgency").map(|v| &**v), Some(Value::U8(2)));
        let shown = text::duration(expire_timeout, critical);
        // Répondre vite compte plus que tout : un échec d'affichage n'est pas renvoyé à l'application.
        hyprland::show(&text::message(&app_name, &summary, &body), shown, critical);
        let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.add(replaces_id, shown, Instant::now())
    }

    fn close_notification(&self, id: u32, #[zbus(connection)] conn: &zbus::Connection) {
        {
            let mut s = self.0.lock().unwrap_or_else(|e| e.into_inner());
            s.on_screen.retain(|(i, _)| *i != id);
            s.last_activity = Instant::now();
        }
        let _ = zbus::block_on(conn.emit_signal(
            None::<&str>,
            PATH,
            NAME,
            "NotificationClosed",
            &(id, CLOSED_BY_APP),
        ));
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec!["body".into()]
    }

    fn get_server_information(&self) -> (String, String, String, String) {
        (
            "hyprsimple-notify".into(),
            "Hyprsimple".into(),
            env!("CARGO_PKG_VERSION").into(),
            "1.2".into(),
        )
    }
}

/// Hors de Hyprland (autre bureau installé à côté), on rend la main au service prévu par ce bureau.
fn outside_hyprland() -> ExitCode {
    match Command::new("plasma_waitforname").arg(NAME).status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

fn run() -> zbus::Result<()> {
    let state = Arc::new(Mutex::new(State::new(Instant::now())));
    let conn = Builder::session()?
        .serve_at(PATH, Server(state.clone()))?
        // Un vrai serveur de notifications lancé ensuite peut prendre la place.
        .allow_name_replacements(true)
        .replace_existing_names(false)
        .name(NAME)?
        .build()?;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = Instant::now();
        let (expired, idle) = {
            let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
            (s.take_expired(now), s.idle(now))
        };
        for id in expired {
            conn.emit_signal(
                None::<&str>,
                PATH,
                NAME,
                "NotificationClosed",
                &(id, EXPIRED),
            )?;
        }
        if idle {
            conn.release_name(NAME)?;
            // Un appel arrivé juste avant la libération du nom reçoit encore sa réponse.
            std::thread::sleep(Duration::from_millis(500));
            return Ok(());
        }
    }
}

fn main() -> ExitCode {
    if !hyprland::running() {
        return outside_hyprland();
    }
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hyprsimple-notify : {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_expiry_and_idle() {
        let t = Instant::now();
        let mut s = State::new(t);
        let a = s.add(0, Duration::from_secs(5), t);
        let b = s.add(0, Duration::from_secs(8), t);
        assert_eq!((a, b), (1, 2));
        assert_eq!(s.add(a, Duration::from_secs(5), t), a);
        assert_eq!(s.take_expired(t + Duration::from_secs(6)), vec![a]);
        assert!(!s.idle(t + Duration::from_secs(60)), "b encore à l'écran");
        assert_eq!(s.take_expired(t + Duration::from_secs(9)), vec![b]);
        assert!(!s.idle(t + Duration::from_secs(10)));
        assert!(s.idle(t + IDLE));
    }
}
