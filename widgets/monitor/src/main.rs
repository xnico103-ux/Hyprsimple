//! Moniteur système de Hyprsimple : CPU, mémoire, GPU, stockage. Fenêtre Slint habillée par le
//! thème ; elle ne mesure que lorsqu'elle est ouverte (une mesure par seconde).
use hyprsimple_monitor::probe;

use protocols::config::{Component, ThemeCfg};
use slint::{Color, ModelRc, SharedString, VecModel};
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
        font_mono: SharedString::from(t.font_mono.as_str()),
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

fn model(v: Vec<RowData>) -> ModelRc<Row> {
    ModelRc::new(VecModel::from(
        v.into_iter()
            .map(|(t, d, value, known)| row(&t, d, value, known))
            .collect::<Vec<_>>(),
    ))
}

/// Une ligne à afficher, sans type Slint : transmissible entre fils.
type RowData = (String, String, f32, bool);

struct Snapshot {
    cpu: Vec<RowData>,
    memory: Vec<RowData>,
    gpus: Vec<RowData>,
    disks: Vec<RowData>,
}

fn read_cpu() -> Option<(u64, u64)> {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| probe::parse_cpu(&s))
}

fn snapshot(cpu_pct: Option<u32>) -> Snapshot {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    let memory = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| probe::parse_mem(&s))
        .map(|(used, total)| {
            (
                "RAM".to_string(),
                format!(
                    "{} / {}",
                    probe::human(used * 1024),
                    probe::human(total * 1024)
                ),
                (used * 100 / total.max(1)) as f32,
                true,
            )
        })
        .into_iter()
        .collect();
    Snapshot {
        cpu: vec![(
            "Utilisation".into(),
            format!("{cores} threads"),
            cpu_pct.unwrap_or(0) as f32,
            cpu_pct.is_some(),
        )],
        memory,
        gpus: probe::gpus()
            .into_iter()
            .map(|g| {
                let detail = g.detail();
                (
                    g.name,
                    detail,
                    g.usage.unwrap_or(0) as f32,
                    g.usage.is_some(),
                )
            })
            .collect(),
        disks: probe::disks()
            .into_iter()
            .map(|d| {
                (
                    d.mount,
                    format!("{} / {}", probe::human(d.used), probe::human(d.total)),
                    (d.used * 100 / d.total.max(1)) as f32,
                    true,
                )
            })
            .collect(),
    }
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

    // Les mesures (lecture de /proc, nvidia-smi…) tournent sur un fil à part : l'interface ne
    // se fige jamais pendant une mesure lente. Le fil s'arrête quand la fenêtre est fermée.
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let mut prev = read_cpu();
        loop {
            let now = read_cpu();
            let pct = match (prev, now) {
                (Some(a), Some(b)) => Some(probe::cpu_percent(a, b)),
                _ => None,
            };
            prev = now;
            let snap = snapshot(pct);
            if weak
                .upgrade_in_event_loop(move |ui| {
                    ui.set_cpu(model(snap.cpu));
                    ui.set_memory(model(snap.memory));
                    ui.set_gpus(model(snap.gpus));
                    ui.set_disks(model(snap.disks));
                })
                .is_err()
            {
                return;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    if let Err(e) = ui.run() {
        eprintln!("hyprsimple-monitor: {e}");
        std::process::exit(1);
    }
}
