//! Page « Moniteur » : relevés et affichage.

use super::*;
use hyprsimple_monitor::refresh;

pub(super) fn meter(title: &str, detail: String, value: f32, known: bool) -> MeterRow {
    MeterRow {
        title: ss(title),
        detail: ss(&detail),
        value,
        known,
    }
}

/// Mesures brutes, relevées hors du fil de l'interface (les sondes lisent /sys et /proc).
pub(super) struct MonData {
    pub(super) cpu: Option<(u64, u64)>,
    pub(super) mem: Option<(u64, u64)>,
    pub(super) gpus: Vec<hyprsimple_monitor::probe::Gpu>,
    pub(super) disks: Vec<hyprsimple_monitor::probe::Disk>,
}

pub(super) fn sample_monitor() -> MonData {
    use hyprsimple_monitor::probe as p;
    MonData {
        cpu: std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| p::parse_cpu(&s)),
        mem: std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| p::parse_mem(&s)),
        gpus: p::gpus(),
        disks: p::disks(),
    }
}

pub(super) fn push_monitor(b: &Backend, prev: &mut Option<(u64, u64)>, d: MonData) {
    use hyprsimple_monitor::probe as p;
    let pct = (*prev).zip(d.cpu).map(|(a, c)| p::cpu_percent(a, c));
    *prev = d.cpu;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    b.set_mon_cpu(refresh(
        b.get_mon_cpu(),
        vec![meter(
            "Utilisation",
            format!("{threads} threads"),
            pct.unwrap_or(0) as f32,
            pct.is_some(),
        )],
    ));
    b.set_mon_mem(refresh(
        b.get_mon_mem(),
        d.mem
            .map(|(used, total)| {
                meter(
                    "RAM",
                    format!("{} / {}", p::human(used * 1024), p::human(total * 1024)),
                    (used * 100 / total.max(1)) as f32,
                    true,
                )
            })
            .into_iter()
            .collect(),
    ));
    b.set_mon_gpus(refresh(
        b.get_mon_gpus(),
        d.gpus
            .into_iter()
            .map(|g| {
                let detail = g.detail();
                meter(
                    &g.name,
                    detail,
                    g.usage.unwrap_or(0) as f32,
                    g.usage.is_some(),
                )
            })
            .collect(),
    ));
    b.set_mon_disks(refresh(
        b.get_mon_disks(),
        d.disks
            .into_iter()
            .map(|d| {
                meter(
                    &d.mount,
                    format!("{} / {}", p::human(d.used), p::human(d.total)),
                    (d.used * 100 / d.total.max(1)) as f32,
                    true,
                )
            })
            .collect(),
    ));
}

pub(super) fn bind(ui: &App) {
    let b = ui.global::<Backend>();

    let w = ui.as_weak();
    let prev_cpu = std::sync::Arc::new(std::sync::Mutex::new(None));
    let busy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    b.on_monitor_refresh(move || {
        use std::sync::atomic::Ordering::AcqRel;
        // Pas de relevé en double : on saute si le précédent n'est pas fini.
        if busy
            .compare_exchange(false, true, AcqRel, std::sync::atomic::Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let (w, prev, busy) = (w.clone(), prev_cpu.clone(), busy.clone());
        std::thread::spawn(move || {
            let data = sample_monitor();
            let _ = w.upgrade_in_event_loop(move |ui| {
                let mut p = prev.lock().unwrap_or_else(|e| e.into_inner());
                push_monitor(&ui.global::<Backend>(), &mut p, data);
            });
            busy.store(false, std::sync::atomic::Ordering::Release);
        });
    });
}
