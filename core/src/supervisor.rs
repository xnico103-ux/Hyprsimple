//! Relance un service qui plante, avec un délai croissant.
//! Un service qui plante n'affecte ni le cœur ni les autres services.
use std::process::Command;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs((1u64 << failures.min(5)).min(30))
}

pub fn spawn(name: &'static str, make: impl Fn() -> Command + Send + 'static) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut failures = 0u32;
        loop {
            let started = Instant::now();
            match make().spawn() {
                Ok(mut child) => match child.wait() {
                    Ok(status) => eprintln!("{name} arrêté ({status})"),
                    Err(e) => eprintln!("{name}: attente impossible: {e}"),
                },
                Err(e) => eprintln!("{name}: lancement impossible: {e}"),
            }
            // Un service resté stable plus de 10 s repart de zéro.
            failures = if started.elapsed() > Duration::from_secs(10) {
                0
            } else {
                failures + 1
            };
            thread::sleep(backoff(failures));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_then_caps() {
        assert_eq!(backoff(0), Duration::from_secs(1));
        assert_eq!(backoff(1), Duration::from_secs(2));
        assert_eq!(backoff(4), Duration::from_secs(16));
        assert_eq!(backoff(5), Duration::from_secs(30));
        assert_eq!(backoff(50), Duration::from_secs(30));
    }
}
