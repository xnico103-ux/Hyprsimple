//! Lecture des mesures système (CPU, RAM, GPU, stockage). Les analyseurs sont purs et testés.
use std::fs;

pub fn parse_cpu(stat: &str) -> Option<(u64, u64)> {
    let l = stat.lines().next()?.strip_prefix("cpu ")?;
    let v: Vec<u64> = l
        .split_whitespace()
        .filter_map(|x| x.parse().ok())
        .collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((v.iter().sum::<u64>() - idle, v.iter().sum()))
}

pub fn cpu_percent(a: (u64, u64), b: (u64, u64)) -> u32 {
    let (busy, total) = (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1));
    (busy * 100)
        .checked_div(total)
        .map_or(0, |v| v.min(100) as u32)
}

/// (utilisée, totale) en Kio ; « utilisée » = total − disponible, comme `free`.
pub fn parse_mem(info: &str) -> Option<(u64, u64)> {
    let get = |k: &str| -> Option<u64> {
        info.lines().find_map(|l| {
            l.strip_prefix(k)?
                .trim()
                .strip_suffix("kB")?
                .trim()
                .parse()
                .ok()
        })
    };
    let total = get("MemTotal:")?;
    Some((total.saturating_sub(get("MemAvailable:")?), total))
}

#[derive(Debug, PartialEq, Clone)]
pub struct Disk {
    pub mount: String,
    pub used: u64,
    pub total: u64,
}

const REAL_FS: &[&str] = &[
    "ext4", "ext3", "btrfs", "xfs", "f2fs", "vfat", "exfat", "ntfs", "ntfs3", "zfs",
];

/// Points de montage de vrais disques, un seul par périphérique (sous-volumes btrfs).
pub fn parse_mounts(mounts: &str) -> Vec<(String, String)> {
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for l in mounts.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 3 || !REAL_FS.contains(&f[2]) || !f[0].starts_with('/') && f[2] != "zfs" {
            continue;
        }
        if f[1].starts_with("/boot") && f[1] != "/boot" || f[1].starts_with("/var/lib/") {
            continue;
        }
        if seen.contains(&f[0]) {
            continue;
        }
        seen.push(f[0]);
        out.push((f[0].to_string(), f[1].replace("\\040", " ")));
    }
    out
}

fn statvfs(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` est une chaîne C valide et `s` un tampon statvfs initialisé à zéro.
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return None;
    }
    let bs = s.f_frsize as u64;
    let total = s.f_blocks as u64 * bs;
    let free = s.f_bavail as u64 * bs;
    (total > 0).then_some((total - (s.f_bfree as u64 * bs).min(total), total.max(free)))
}

pub fn disks() -> Vec<Disk> {
    let m = fs::read_to_string("/proc/mounts").unwrap_or_default();
    parse_mounts(&m)
        .into_iter()
        .filter_map(|(_, mount)| {
            let (used, total) = statvfs(&mount)?;
            Some(Disk { mount, used, total })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gpu {
    pub name: String,
    /// Charge en % si le pilote l'expose.
    pub usage: Option<u32>,
    /// (utilisée, totale) en octets si la VRAM est exposée.
    pub vram: Option<(u64, u64)>,
}

fn num(path: &str) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// `0x1002` → AMD, `0x8086` → Intel, `0x10de` → NVIDIA.
pub fn vendor_name(id: &str) -> &'static str {
    match id.trim().to_ascii_lowercase().as_str() {
        "0x1002" => "AMD",
        "0x8086" => "Intel",
        "0x10de" => "NVIDIA",
        _ => "GPU",
    }
}

/// Sortie de `nvidia-smi --query-gpu=name,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits`.
pub fn parse_nvidia(out: &str) -> Vec<Gpu> {
    out.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(',').map(str::trim).collect();
            if f.len() < 4 {
                return None;
            }
            let mib = |s: &str| s.parse::<u64>().ok().map(|v| v * 1024 * 1024);
            Some(Gpu {
                name: f[0].to_string(),
                usage: f[1].parse().ok(),
                vram: mib(f[2]).zip(mib(f[3])),
            })
        })
        .collect()
}

pub fn gpus() -> Vec<Gpu> {
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir("/sys/class/drm") {
        let mut cards: Vec<_> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("card") && n[4..].chars().all(|c| c.is_ascii_digit()))
            .collect();
        cards.sort();
        for c in cards {
            let d = format!("/sys/class/drm/{c}/device");
            let vendor = fs::read_to_string(format!("{d}/vendor")).unwrap_or_default();
            if vendor.trim().eq_ignore_ascii_case("0x10de") {
                continue; // NVIDIA : nvidia-smi ci-dessous (pas d'usage dans sysfs)
            }
            let usage = num(&format!("{d}/gpu_busy_percent")).map(|v| v.min(100) as u32);
            let vram = num(&format!("{d}/mem_info_vram_used"))
                .zip(num(&format!("{d}/mem_info_vram_total")));
            out.push(Gpu {
                name: format!("{} {c}", vendor_name(&vendor)),
                usage,
                vram,
            });
        }
    }
    if let Ok(o) = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
    {
        if o.status.success() {
            out.extend(parse_nvidia(&String::from_utf8_lossy(&o.stdout)));
        }
    }
    out
}

pub fn human(bytes: u64) -> String {
    let g = bytes as f64 / (1u64 << 30) as f64;
    if g >= 100.0 {
        format!("{g:.0} Go")
    } else if g >= 1.0 {
        format!("{g:.1} Go")
    } else {
        format!("{:.0} Mo", bytes as f64 / (1u64 << 20) as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_and_mem() {
        let a = parse_cpu("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 1 1 1 1").unwrap();
        let b = parse_cpu("cpu  200 0 200 1000 0 0 0 0 0 0").unwrap();
        assert_eq!(cpu_percent(a, b), 50);
        assert_eq!(cpu_percent(a, a), 0);
        let m = parse_mem("MemTotal: 16000 kB\nMemFree: 1 kB\nMemAvailable: 4000 kB\n").unwrap();
        assert_eq!(m, (12000, 16000));
        assert!(parse_mem("rien").is_none());
    }

    #[test]
    fn mounts_keep_real_disks_once() {
        let t = "proc /proc proc rw 0 0\n/dev/nvme0n1p2 / btrfs rw 0 0\n/dev/nvme0n1p2 /home btrfs rw 0 0\n\
                 /dev/nvme0n1p1 /boot vfat rw 0 0\ntmpfs /tmp tmpfs rw 0 0\n/dev/sda1 /mnt/Mes\\040jeux ext4 rw 0 0\n";
        let m = parse_mounts(t);
        let mounts: Vec<&str> = m.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(mounts, ["/", "/boot", "/mnt/Mes jeux"]);
    }

    #[test]
    fn nvidia_csv() {
        let g = parse_nvidia("NVIDIA GeForce RTX 3060, 37, 1200, 12288\n");
        assert_eq!(g[0].usage, Some(37));
        assert_eq!(g[0].vram, Some((1200 << 20, 12288 << 20)));
        assert!(parse_nvidia("erreur").is_empty());
    }

    #[test]
    fn units() {
        assert_eq!(human(512 << 20), "512 Mo");
        assert_eq!(human(3 << 30), "3.0 Go");
        assert_eq!(human(500 << 30), "500 Go");
        assert_eq!(vendor_name("0x8086"), "Intel");
    }

    #[test]
    fn root_is_readable() {
        assert!(statvfs("/").is_some());
    }
}
