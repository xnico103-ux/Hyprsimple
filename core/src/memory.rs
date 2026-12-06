//! `hyprsimple-core memory` : mémoire réellement utilisée par chaque processus du bureau, pour
//! savoir *qui* consomme (et ne pas deviner). On lit la mémoire proportionnelle (PSS : les pages
//! partagées sont réparties entre les processus qui les utilisent, donc la somme est honnête) ;
//! à défaut, la mémoire résidente (RSS).
use std::fs;

/// Processus du bureau qu'on suit (Hyprsimple, sa barre et les outils de veille/verrouillage).
fn tracked(comm: &str) -> bool {
    comm.starts_with("hyprsimple")
        || matches!(
            comm,
            "ironbar" | "hypridle" | "hyprlock" | "Hyprland" | "systemd-inhibit"
        )
}

/// Valeur en ko d'une ligne `Pss:   1234 kB` / `VmRSS:  1234 kB`.
pub fn kb(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        l.strip_prefix(key)?
            .trim()
            .strip_suffix("kB")?
            .trim()
            .parse()
            .ok()
    })
}

pub fn report() -> String {
    let mut rows: Vec<(u64, String, u32)> = Vec::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(comm) = fs::read_to_string(format!("/proc/{pid}/comm")) else {
                continue;
            };
            let comm = comm.trim().to_string();
            if !tracked(&comm) {
                continue;
            }
            let mem = fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
                .ok()
                .and_then(|t| kb(&t, "Pss:"))
                .or_else(|| {
                    fs::read_to_string(format!("/proc/{pid}/status"))
                        .ok()
                        .and_then(|t| kb(&t, "VmRSS:"))
                });
            if let Some(m) = mem {
                rows.push((m, comm, pid));
            }
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    let mut o = String::from("Mémoire par processus (Mo, PSS) :\n");
    let mut total = 0;
    for (m, c, p) in &rows {
        total += m;
        o.push_str(&format!("{:>8.1}  {c} ({p})\n", *m as f64 / 1024.0));
    }
    o.push_str(&format!("{:>8.1}  total\n", total as f64 / 1024.0));
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kb_lines() {
        let t = "Rss:  900 kB\nPss:     1234 kB\n";
        assert_eq!(kb(t, "Pss:"), Some(1234));
        assert_eq!(kb(t, "Nope:"), None);
        assert!(tracked("hyprsimple-wallpaper") && tracked("ironbar") && !tracked("firefox"));
    }
}
