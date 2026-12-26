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
    // guest et guest_nice (colonnes 9 et 10) sont déjà comptés dans user et nice : on les écarte.
    let total: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((total.saturating_sub(idle), total))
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
    /// (actuelle, maximale) en MHz si le pilote l'expose (Intel).
    pub freq: Option<(u64, u64)>,
}

impl Gpu {
    /// Texte secondaire commun à la fenêtre Moniteur et à la page des réglages.
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some((u, t)) = self.vram {
            parts.push(format!("VRAM {} / {}", human(u), human(t)));
        }
        if let Some((a, m)) = self.freq {
            parts.push(format!("{a} / {m} MHz"));
        }
        if parts.is_empty() && self.usage.is_none() {
            return "charge non exposée par le pilote".into();
        }
        parts.join(" · ")
    }
}

/// Config d'un évènement PMU : le fichier `events/rcs0-busy` contient `config=0x…`.
pub fn parse_event_config(s: &str) -> Option<u64> {
    let v = s
        .trim()
        .split(',')
        .find_map(|p| p.trim().strip_prefix("config="))?;
    match v.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None => v.parse().ok(),
    }
}

/// Compteur « moteur de rendu occupé » du PMU i915 (même source que KDE et intel_gpu_top).
/// Le descripteur reste ouvert d'un appel à l'autre : la charge est le delta du compteur (ns
/// d'occupation) rapporté au temps écoulé. Sans droit perf (CAP_PERFMON ou paranoid ≤ 0), on
/// n'a pas de charge, seulement la fréquence.
struct Pmu {
    card: String,
    fd: i32,
    last: Option<(u64, std::time::Instant)>,
}

static PMUS: std::sync::Mutex<Vec<Pmu>> = std::sync::Mutex::new(Vec::new());

fn open_pmu(d: &str) -> Option<i32> {
    let drv = fs::read_link(format!("{d}/driver")).ok()?;
    let drv = drv.file_name()?.to_string_lossy().into_owned();
    if drv != "i915" {
        return None; // xe : pas de compteur équivalent stable, fréquence seulement
    }
    let pci = fs::read_link(d)
        .ok()?
        .file_name()?
        .to_string_lossy()
        .replace(':', "_");
    let base = ["i915_".to_string() + &pci, "i915".to_string()]
        .into_iter()
        .map(|n| format!("/sys/bus/event_source/devices/{n}"))
        .find(|p| fs::metadata(p).is_ok())?;
    let ty: u32 = fs::read_to_string(format!("{base}/type"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let cfg = parse_event_config(&fs::read_to_string(format!("{base}/events/rcs0-busy")).ok()?)?;
    let cpu: i32 = fs::read_to_string(format!("{base}/cpumask"))
        .ok()
        .and_then(|s| s.trim().split(['-', ',']).next()?.parse().ok())
        .unwrap_or(0);
    let mut attr = [0u8; 64]; // perf_event_attr (taille VER0) : type, size, config
    attr[0..4].copy_from_slice(&ty.to_ne_bytes());
    attr[4..8].copy_from_slice(&64u32.to_ne_bytes());
    attr[8..16].copy_from_slice(&cfg.to_ne_bytes());
    // SAFETY: appel système avec un tampon valide de la taille annoncée.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_perf_event_open,
            attr.as_ptr(),
            -1i32,
            cpu,
            -1i32,
            0u64,
        )
    };
    (fd >= 0).then_some(fd as i32)
}

fn intel_usage(card: &str, d: &str) -> Option<u32> {
    let mut all = PMUS.lock().ok()?;
    if !all.iter().any(|p| p.card == card) {
        let fd = open_pmu(d)?;
        all.push(Pmu {
            card: card.into(),
            fd,
            last: None,
        });
    }
    let pmu = all.iter_mut().find(|p| p.card == card)?;
    let mut buf = [0u8; 8];
    // SAFETY: lecture de 8 octets depuis un descripteur perf que nous possédons.
    let n = unsafe { libc::read(pmu.fd, buf.as_mut_ptr().cast(), 8) };
    if n != 8 {
        return None;
    }
    let (v, t) = (u64::from_ne_bytes(buf), std::time::Instant::now());
    let prev = pmu.last.replace((v, t));
    let (pv, pt) = prev?;
    let dt = t.duration_since(pt).as_nanos() as u64;
    (v.saturating_sub(pv) * 100)
        .checked_div(dt)
        .map(|x| x.min(100) as u32)
}

/// Fréquence (actuelle, max) en MHz : i915 (`gt_act_freq_mhz`) ou xe (`tile0/gt0/freq0`).
fn intel_freq(c: &str, d: &str) -> Option<(u64, u64)> {
    let i915 = num(&format!("/sys/class/drm/{c}/gt_act_freq_mhz"))
        .zip(num(&format!("/sys/class/drm/{c}/gt_RP0_freq_mhz")));
    i915.or_else(|| {
        num(&format!("{d}/tile0/gt0/freq0/act_freq"))
            .zip(num(&format!("{d}/tile0/gt0/freq0/max_freq")))
    })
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

/// Nom commercial d'un composant PCI d'après le texte de `pci.ids` (paquet `hwdata`) : le nom du
/// fabricant s'ajoute au nom du modèle, et pour les noms « code [Nom commercial] » seul le nom
/// entre crochets est gardé (« Navi 23 [Radeon RX 6600] » → « Radeon RX 6600 »).
pub fn pci_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let (vendor, device) = (
        vendor.trim().trim_start_matches("0x").to_ascii_lowercase(),
        device.trim().trim_start_matches("0x").to_ascii_lowercase(),
    );
    let mut in_vendor = false;
    for l in ids.lines() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        if !l.starts_with('\t') {
            in_vendor = l.starts_with(vendor.as_str()) && l[vendor.len()..].starts_with("  ");
            continue;
        }
        if in_vendor && !l.starts_with("\t\t") {
            let l = &l[1..];
            if l.starts_with(device.as_str()) && l[device.len()..].starts_with("  ") {
                let raw = l[device.len()..].trim();
                let name = match (raw.rfind('['), raw.rfind(']')) {
                    (Some(a), Some(b)) if a < b => raw[a + 1..b].trim(),
                    _ => raw,
                };
                let v = vendor_name(&format!("0x{vendor}"));
                return Some(if name.starts_with(v) || v == "GPU" {
                    name.to_string()
                } else {
                    format!("{v} {name}")
                });
            }
        }
    }
    None
}

/// Nom du GPU `card` : lu dans `pci.ids` s'il est installé, sinon « Fabricant cardN ».
fn gpu_name(dev: &str, vendor: &str, card: &str) -> String {
    static IDS: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let ids = IDS.get_or_init(|| {
        [
            "/usr/share/hwdata/pci.ids",
            "/usr/share/misc/pci.ids",
            "/usr/share/pci.ids",
            "/usr/share/hwdata/pci.ids.d/pci.ids",
        ]
        .iter()
        .find_map(|p| fs::read_to_string(p).ok())
    });
    let device = fs::read_to_string(format!("{dev}/device")).unwrap_or_default();
    ids.as_deref()
        .and_then(|t| pci_name(t, vendor, &device))
        .unwrap_or_else(|| format!("{} {card}", vendor_name(vendor)))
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
                freq: None,
            })
        })
        .collect()
}

pub fn gpus() -> Vec<Gpu> {
    let mut out = Vec::new();
    let mut nvidia = false;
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
                nvidia = true; // pas d'usage dans sysfs : nvidia-smi ci-dessous
                continue;
            }
            let intel = vendor.trim().eq_ignore_ascii_case("0x8086");
            let usage = if intel {
                // PMU (exact, mais demande CAP_PERFMON) sinon fdinfo DRM, lisible sans privilège.
                intel_usage(&c, &d).or_else(|| {
                    let pdev = fs::read_link(&d).ok()?;
                    crate::fdinfo::usage(pdev.file_name()?.to_str()?)
                })
            } else {
                num(&format!("{d}/gpu_busy_percent")).map(|v| v.min(100) as u32)
            };
            let freq = if intel { intel_freq(&c, &d) } else { None };
            let vram = num(&format!("{d}/mem_info_vram_used"))
                .zip(num(&format!("{d}/mem_info_vram_total")));
            out.push(Gpu {
                name: gpu_name(&d, &vendor, &c),
                usage,
                vram,
                freq,
            });
        }
    }
    // Sans carte NVIDIA, inutile de tenter de lancer nvidia-smi à chaque relevé.
    if nvidia {
        if let Ok(o) = protocols::proc::output(
            std::process::Command::new("nvidia-smi").args([
                "--query-gpu=name,utilization.gpu,memory.used,memory.total",
                "--format=csv,noheader,nounits",
            ]),
            std::time::Duration::from_secs(3),
        ) {
            if o.status.success() {
                out.extend(parse_nvidia(&String::from_utf8_lossy(&o.stdout)));
            }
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
    #[test]
    fn pmu_event_and_detail() {
        assert_eq!(
            super::parse_event_config("config=0x100000"),
            Some(0x10_0000)
        );
        assert_eq!(super::parse_event_config("x=1,config=12"), Some(12));
        assert_eq!(super::parse_event_config("nope"), None);
        let g = super::Gpu {
            name: "Intel".into(),
            usage: None,
            vram: None,
            freq: Some((350, 1100)),
        };
        assert_eq!(g.detail(), "350 / 1100 MHz");
        assert_eq!(
            super::Gpu::default().detail(),
            "charge non exposée par le pilote"
        );
    }

    use super::*;

    #[test]
    fn cpu_and_mem() {
        let a = parse_cpu("cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 1 1 1 1").unwrap();
        let b = parse_cpu("cpu  200 0 200 1000 0 0 0 0 0 0").unwrap();
        assert_eq!(cpu_percent(a, b), 50);
        assert_eq!(cpu_percent(a, a), 0);
        // guest / guest_nice ne sont pas comptés une seconde fois
        let g = parse_cpu("cpu  100 0 100 800 0 0 0 0 500 500").unwrap();
        assert_eq!(g, (200, 1000));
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
    fn pci_names_are_commercial_names() {
        let ids = "# commentaire\n8086  Intel Corporation\n\t5916  HD Graphics 620\n\t5917  UHD Graphics 620\n\t\t1028 0801  sous-système\n\
                   1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t73ff  Navi 23 [Radeon RX 6600/6600 XT/6600M]\n";
        assert_eq!(
            pci_name(ids, "0x8086", "0x5917").unwrap(),
            "Intel UHD Graphics 620"
        );
        assert_eq!(
            pci_name(ids, "0x1002", "0x73FF").unwrap(),
            "AMD Radeon RX 6600/6600 XT/6600M"
        );
        assert!(pci_name(ids, "0x8086", "0x9999").is_none());
        assert!(pci_name(ids, "0x10de", "0x5917").is_none());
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
