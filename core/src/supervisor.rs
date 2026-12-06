//! Relance un service qui plante, avec un délai croissant.
//! Un service qui plante n'affecte ni le cœur ni les autres services.
use std::collections::BTreeMap;
use std::process::{Command, ExitStatus};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1u64 << failures.min(5)).min(30))
}

/// Événements reçus par le thread de supervision.
enum Ev {
    Stop,
    Exit(std::io::Result<ExitStatus>),
}

/// Service supervisé ; `stop()` l'arrête (et tue le processus) sans toucher aux autres.
pub struct Service {
    tx: Sender<Ev>,
}

impl Service {
    pub fn stop(&self) {
        let _ = self.tx.send(Ev::Stop);
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Lance le service et le relance s'il s'arrête. Aucun réveil périodique : le thread dort
/// sur un canal jusqu'à la fin du processus ou jusqu'à `stop()`.
pub fn spawn(name: String, make: impl Fn() -> Command + Send + 'static) -> Service {
    let (tx, rx) = channel::<Ev>();
    let events = tx.clone();
    thread::spawn(move || {
        let mut failures = 0u32;
        loop {
            let started = Instant::now();
            match make().spawn() {
                Ok(mut child) => {
                    let pid = child.id();
                    let tx = events.clone();
                    let waiter = thread::spawn(move || {
                        let _ = tx.send(Ev::Exit(child.wait()));
                    });
                    match rx.recv() {
                        Ok(Ev::Exit(Ok(status))) => eprintln!("{name} arrêté ({status})"),
                        Ok(Ev::Exit(Err(e))) => eprintln!("{name}: attente impossible: {e}"),
                        Ok(Ev::Stop) | Err(_) => {
                            // SIGTERM d'abord (le service peut nettoyer ses enfants), SIGKILL
                            // seulement s'il ne s'arrête pas dans la seconde.
                            if let Ok(pid) = i32::try_from(pid) {
                                // SAFETY: simple appel système sur le PID de notre enfant.
                                unsafe { libc::kill(pid, libc::SIGTERM) };
                                if !matches!(
                                    rx.recv_timeout(Duration::from_secs(1)),
                                    Ok(Ev::Exit(_))
                                ) {
                                    // SAFETY: idem ; le waiter reste seul à appeler `wait`.
                                    unsafe { libc::kill(pid, libc::SIGKILL) };
                                }
                            }
                            let _ = waiter.join();
                            eprintln!("{name} arrêté sur demande");
                            return;
                        }
                    }
                    let _ = waiter.join();
                }
                Err(e) => eprintln!("{name}: lancement impossible: {e}"),
            }
            // Un service resté stable plus de 10 s repart de zéro.
            failures = if started.elapsed() > Duration::from_secs(10) {
                0
            } else {
                failures + 1
            };
            match rx.recv_timeout(backoff(failures)) {
                Ok(Ev::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
        }
    });
    Service { tx }
}

/// Widgets lancés par le démon (absent hors `run`, ex. en test : rien n'est lancé).
pub static WIDGETS: std::sync::OnceLock<Pool> = std::sync::OnceLock::new();

/// Ensemble de widgets lancés par le cœur, synchronisé avec `core.toml`.
#[derive(Default)]
pub struct Pool {
    running: Mutex<BTreeMap<String, Service>>,
}

impl Pool {
    /// Lance les widgets nouveaux, arrête ceux qui ont disparu de la liste.
    pub fn sync(&self, wanted: &[String], make: impl Fn(&str) -> Command + Send + Clone + 'static) {
        let mut r = self.running.lock().unwrap_or_else(|e| e.into_inner());
        r.retain(|n, _| wanted.contains(n));
        for n in wanted {
            if !r.contains_key(n) {
                let (name, mk) = (n.clone(), make.clone());
                r.insert(n.clone(), spawn(name.clone(), move || mk(&name)));
            }
        }
    }

    #[cfg(test)]
    pub fn names(&self) -> Vec<String> {
        let r = self.running.lock().unwrap_or_else(|e| e.into_inner());
        r.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pool_adds_and_removes() {
        let pool = Pool::default();
        let mk = |_: &str| {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        };
        pool.sync(&["a".into(), "b".into()], mk);
        assert_eq!(pool.names(), ["a", "b"]);
        pool.sync(&["b".into(), "c".into()], mk);
        assert_eq!(pool.names(), ["b", "c"]);
        pool.sync(&[], mk);
        assert!(pool.names().is_empty());
    }

    #[test]
    fn stop_kills_the_child() {
        let s = spawn("t".into(), || {
            let mut c = Command::new("sleep");
            c.arg("30");
            c
        });
        thread::sleep(Duration::from_millis(300));
        let t = Instant::now();
        s.stop();
        thread::sleep(Duration::from_millis(500));
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn backoff_grows_then_caps() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(4), Duration::from_secs(16));
        assert_eq!(backoff(5), Duration::from_secs(30));
        assert_eq!(backoff(50), Duration::from_secs(30));
    }
}
