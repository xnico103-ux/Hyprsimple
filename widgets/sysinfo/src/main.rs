//! Widget : charge CPU et mémoire utilisée, toutes les 5 s (lecture de /proc, aucune dépendance).
//! Classe « urgent » au-delà de 90 % de CPU ou de mémoire. Se reconnecte si le cœur redémarre.
use protocols::widget::{self, Link};
use std::time::Duration;

/// Ce qu'affiche le widget : `hyprsimple-widget-sysinfo` (CPU et RAM), `… cpu` ou `… ram`.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Both,
    Cpu,
    Ram,
}

impl Mode {
    fn from_arg(a: Option<&str>) -> Mode {
        match a {
            Some("cpu") => Mode::Cpu,
            Some("ram") => Mode::Ram,
            _ => Mode::Both,
        }
    }
    /// Nom du widget côté cœur (`widget:cpu`, `widget:ram`, `widget:sysinfo`).
    fn name(self) -> &'static str {
        match self {
            Mode::Both => "sysinfo",
            Mode::Cpu => "cpu",
            Mode::Ram => "ram",
        }
    }
    fn text(self, cpu: u32, mem: u32) -> String {
        match self {
            Mode::Both => format!("CPU {cpu}% · RAM {mem}%"),
            Mode::Cpu => format!("CPU {cpu}%"),
            Mode::Ram => format!("RAM {mem}%"),
        }
    }
    fn urgent(self, cpu: u32, mem: u32) -> bool {
        match self {
            Mode::Both => cpu > 90 || mem > 90,
            Mode::Cpu => cpu > 90,
            Mode::Ram => mem > 90,
        }
    }
}

/// (temps total, temps inactif) cumulés, depuis la ligne « cpu » de /proc/stat.
fn parse_cpu(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().next()?.strip_prefix("cpu")?;
    let v: Vec<u64> = line
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    if v.len() < 5 {
        return None;
    }
    // guest et guest_nice sont déjà inclus dans user et nice : on ne somme que 8 champs.
    // idle + iowait comptent comme inactifs.
    Some((v.iter().take(8).sum(), v[3] + v[4]))
}

/// Pourcentage de CPU utilisé entre deux relevés.
fn cpu_percent(a: (u64, u64), b: (u64, u64)) -> u32 {
    let total = b.0.saturating_sub(a.0);
    let idle = b.1.saturating_sub(a.1);
    if total == 0 {
        return 0;
    }
    (100 * total.saturating_sub(idle) / total) as u32
}

/// Pourcentage de mémoire utilisée (MemTotal - MemAvailable).
fn parse_mem(info: &str) -> Option<u32> {
    let get = |k: &str| -> Option<u64> {
        info.lines()
            .find_map(|l| l.strip_prefix(k))?
            .trim_start_matches(':')
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    };
    let (total, avail) = (get("MemTotal")?, get("MemAvailable")?);
    if total == 0 {
        return None;
    }
    Some((100 * total.saturating_sub(avail) / total) as u32)
}

fn read_cpu() -> Option<(u64, u64)> {
    parse_cpu(&std::fs::read_to_string("/proc/stat").ok()?)
}

fn session(mode: Mode, link: &mut Link) -> std::io::Result<()> {
    let mut prev = read_cpu();
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let now = read_cpu();
        let cpu = match (prev, now) {
            (Some(a), Some(b)) => cpu_percent(a, b),
            _ => 0,
        };
        prev = now;
        let mem = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .and_then(|i| parse_mem(&i))
            .unwrap_or(0);
        let urgent = mode.urgent(cpu, mem);
        link.update(mode.text(cpu, mem), urgent.then(|| "urgent".to_string()))?;
    }
}

fn main() {
    let mode = Mode::from_arg(std::env::args().nth(1).as_deref());
    widget::run(mode.name(), |link| session(mode, link));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_time_is_not_counted_twice() {
        let l = "cpu  100 0 100 800 0 0 0 0 500 500\n";
        assert_eq!(parse_cpu(l), Some((1000, 800)));
    }

    #[test]
    fn cpu_percent_from_two_samples() {
        let a = parse_cpu("cpu  100 0 100 700 100 0 0 0\n").unwrap();
        let b = parse_cpu("cpu  200 0 200 750 150 0 0 0\n").unwrap();
        // total +300, inactif +100 → 66 %
        assert_eq!(cpu_percent(a, b), 66);
        assert_eq!(cpu_percent(a, a), 0);
    }

    #[test]
    fn modes_show_only_what_they_name() {
        assert_eq!(Mode::from_arg(Some("cpu")).text(12, 41), "CPU 12%");
        assert_eq!(Mode::from_arg(Some("ram")).text(12, 41), "RAM 41%");
        assert_eq!(Mode::from_arg(None).text(12, 41), "CPU 12% · RAM 41%");
        assert!(!Mode::Cpu.urgent(10, 95) && Mode::Ram.urgent(10, 95));
    }

    #[test]
    fn mem_percent() {
        let m = "MemTotal:       1000 kB\nMemFree: 10 kB\nMemAvailable:    250 kB\n";
        assert_eq!(parse_mem(m), Some(75));
        assert_eq!(parse_mem("rien"), None);
    }
}
