//! Moniteur système de Hyprsimple : CPU, mémoire, GPU, stockage. Fenêtre Slint habillée par le
//! thème ; elle ne mesure que lorsqu'elle est ouverte (une mesure par seconde).
use hyprsimple_monitor::probe;

use protocols::config::{Component, ThemeCfg};
use slint::{Color, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

slint::include_modules!();

fn color(s: &str) -> Color {
    let h = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    Color::from_rgb_u8(p(0), p(2), p(4))
}

fn skin(t: &ThemeCfg) -> Skin {
    Skin {
        bg: color(&t.background),
        surface: color(&t.surface),
        text: color(&t.foreground),
        muted: color(&t.muted),
        accent: color(&t.accent),
        warn: color(&t.warn),
        danger: color(&t.danger),
        line: color(&t.border_inactive),
        radius: t.rounding.min(16) as f32,
        font: SharedString::from(t.font.as_str()),
        frame_width: t.border_size.clamp(1, 4) as f32,
    }
}

fn row(title: &str, detail: String, value: f32, known: bool) -> Row {
    Row {
        title: title.into(),
        detail: detail.into(),
        value,
        known,
    }
}

fn model(v: Vec<Row>) -> ModelRc<Row> {
    ModelRc::new(VecModel::from(v))
}

fn main() {
    if std::env::args().any(|a| a == "--help" || a == "-h") {
        println!("usage: hyprsimple-monitor   (affiche CPU, mémoire, GPU et stockage)");
        return;
    }
    // Un seul exemplaire : relancer le raccourci ne doit pas ouvrir une seconde fenêtre.
    let _lock = match protocols::single_instance("monitor") {
        Ok(Some(l)) => Some(l),
        Ok(None) => return,
        Err(_) => None,
    };
    let ui = Monitor::new().unwrap_or_else(|e| {
        eprintln!("hyprsimple-monitor: {e}");
        std::process::exit(1);
    });
    ui.set_skin(skin(&ThemeCfg::load().unwrap_or_default()));

    let prev = Rc::new(RefCell::new(
        std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| probe::parse_cpu(&s)),
    ));
    let weak = ui.as_weak();
    let tick = move || {
        let Some(ui) = weak.upgrade() else { return };
        let now = std::fs::read_to_string("/proc/stat")
            .ok()
            .and_then(|s| probe::parse_cpu(&s));
        let pct = match (*prev.borrow(), now) {
            (Some(a), Some(b)) => Some(probe::cpu_percent(a, b)),
            _ => None,
        };
        *prev.borrow_mut() = now;
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        ui.set_cpu(model(vec![row(
            "Utilisation",
            format!("{cores} threads"),
            pct.unwrap_or(0) as f32,
            pct.is_some(),
        )]));

        let mem = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|s| probe::parse_mem(&s));
        ui.set_memory(model(
            mem.map(|(used, total)| {
                let (u, t) = (used * 1024, total * 1024);
                row(
                    "RAM",
                    format!("{} / {}", probe::human(u), probe::human(t)),
                    (used * 100 / total.max(1)) as f32,
                    true,
                )
            })
            .into_iter()
            .collect(),
        ));

        ui.set_gpus(model(
            probe::gpus()
                .into_iter()
                .map(|g| {
                    let detail = match g.vram {
                        Some((u, t)) => format!("VRAM {} / {}", probe::human(u), probe::human(t)),
                        None if g.usage.is_none() => "charge non exposée par le pilote".into(),
                        None => String::new(),
                    };
                    row(
                        &g.name,
                        detail,
                        g.usage.unwrap_or(0) as f32,
                        g.usage.is_some(),
                    )
                })
                .collect(),
        ));

        ui.set_disks(model(
            probe::disks()
                .into_iter()
                .map(|d| {
                    row(
                        &d.mount,
                        format!("{} / {}", probe::human(d.used), probe::human(d.total)),
                        (d.used * 100 / d.total.max(1)) as f32,
                        true,
                    )
                })
                .collect(),
        ));
    };
    tick();
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(1), tick);
    if let Err(e) = ui.run() {
        eprintln!("hyprsimple-monitor: {e}");
        std::process::exit(1);
    }
}
