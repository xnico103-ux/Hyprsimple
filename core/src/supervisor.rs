//! Relance un service qui plante, avec un délai croissant.
//! Un service qui plante n'affecte ni le cœur ni les autres services.
use std::collections::BTreeMap;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1u64 << failures.min(5)).min(30))
}

/// Service supervisé ; `stop()` l'arrête (et tue le processus) sans toucher aux autres.
pub struct Service {
    stop: Arc<AtomicBool>,
}

impl Service {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Dort jusqu'à `d`, par tranches courtes, en s'arrêtant dès que `stop` est levé.
fn nap(d: Duration, stop: &AtomicBool) {
    let end = Instant::now() + d;
    while !stop.load(Ordering::SeqCst) && Instant::now() < end {
        thread::sleep(Duration::from_millis(100));
    }
}

pub fn spawn(name: &'static str, make: impl Fn() -> Command + Send + 'static) -> Service {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    thread::spawn(move || {
        let mut failures = 0u32;
        while !flag.load(Ordering::SeqCst) {
            let started = Instant::now();
            match make().spawn() {
                Ok(mut child) => loop {
                    if flag.load(Ordering::SeqCst) {
                        let _ = child.kill();
                        let _ = child.wait();
                        eprintln!("{name} arrêté sur demande");
                        break;
                    }
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            eprintln!("{name} arrêté ({status})");
                            break;
                        }
                        Ok(None) => thread::sleep(Duration::from_millis(100)),
                        Err(e) => {
                            eprintln!("{name}: attente impossible: {e}");
                            break;
                        }
                    }
                },
                Err(e) => eprintln!("{name}: lancement impossible: {e}"),
            }
            // Un service resté stable plus de 10 s repart de zéro.
            failures = if started.elapsed() > Duration::from_secs(10) {
                0
            } else {
                failures + 1
            };
            nap(backoff(failures), &flag);
        }
    });
    Service { stop }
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
                let leaked: &'static str = Box::leak(n.clone().into_boxed_str());
                r.insert(n.clone(), spawn(leaked, move || mk(&name)));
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
        let s = spawn("t", || {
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
