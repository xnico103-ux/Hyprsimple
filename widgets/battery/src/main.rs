//! Widget : niveau de batterie (lecture de /sys/class/power_supply, aucune dépendance).
//! Sans batterie (poste fixe), il reste silencieux. Classe « urgent » sous 15 % hors charge.
use protocols::widget::{self, Link};
use std::path::Path;
use std::time::Duration;

const NAME: &str = "battery";

/// (capacité %, statut) de la première batterie trouvée.
fn read_battery(dir: &Path) -> Option<(u32, String)> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .collect();
    names.sort();
    for p in names {
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        // Batteries de périphériques (souris, manette…) : `scope = Device`, pas celle du PC.
        if std::fs::read_to_string(p.join("scope")).is_ok_and(|s| s.trim() == "Device") {
            continue;
        }
        let Some(cap) = std::fs::read_to_string(p.join("capacity"))
            .ok()
            .and_then(|c| c.trim().parse::<u32>().ok())
        else {
            continue;
        };
        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        return Some((cap.min(100), status.trim().to_string()));
    }
    None
}

fn render(cap: u32, status: &str) -> (String, Option<String>) {
    let icon = match status {
        "Charging" => "⚡",
        "Full" => "✓",
        _ => "",
    };
    let urgent = cap < 15 && status != "Charging" && status != "Full";
    (
        format!("BAT {icon}{cap}%"),
        urgent.then(|| "urgent".to_string()),
    )
}

fn session(link: &mut Link) -> std::io::Result<()> {
    loop {
        if let Some((cap, st)) = read_battery(Path::new("/sys/class/power_supply")) {
            let (text, class) = render(cap, &st);
            link.update(text, class)?;
        }
        std::thread::sleep(Duration::from_secs(30));
    }
}

fn main() {
    widget::run(NAME, session);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_levels() {
        assert_eq!(render(80, "Discharging"), ("BAT 80%".into(), None));
        assert_eq!(render(10, "Discharging").1.as_deref(), Some("urgent"));
        assert_eq!(render(10, "Charging"), ("BAT ⚡10%".into(), None));
    }

    #[test]
    fn reads_fake_sysfs() {
        let d = std::env::temp_dir().join(format!("hs-bat-{}", std::process::id()));
        let b = d.join("BAT0");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("type"), "Battery\n").unwrap();
        std::fs::write(b.join("capacity"), "42\n").unwrap();
        std::fs::write(b.join("status"), "Discharging\n").unwrap();
        assert_eq!(read_battery(&d), Some((42, "Discharging".into())));
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(read_battery(&d), None);
    }
}
