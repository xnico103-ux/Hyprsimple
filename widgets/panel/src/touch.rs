//! Le curseur que l'utilisateur tient ne doit pas être écrasé par un relevé externe.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

/// Instant (en ms depuis le lancement) du dernier réglage fait par l'utilisateur dans le panneau :
/// pendant ce court délai, les relevés externes n'écrasent pas le curseur qu'il est en train de tenir.
pub(crate) static LAST_SET: AtomicU64 = AtomicU64::new(0);
pub(crate) static START: OnceLock<Instant> = OnceLock::new();

pub(crate) fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}
pub(crate) fn touched() {
    LAST_SET.store(now_ms(), Ordering::Relaxed);
}
pub(crate) fn recently_touched() -> bool {
    touched_within(600)
}
pub(crate) fn touched_within(ms: u64) -> bool {
    let t = LAST_SET.load(Ordering::Relaxed);
    t != 0 && now_ms().saturating_sub(t) < ms
}
