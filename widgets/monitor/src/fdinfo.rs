//! Charge d'un GPU lue dans `/proc/<pid>/fdinfo/<fd>` (clés `drm-*` du noyau), comme le font
//! Mission Center ou nvtop. Aucun privilège : on voit les clients de l'utilisateur, donc le
//! compositeur et ses applications, ce qui couvre l'usage d'un poste de bureau.
//! Sert de repli quand le PMU i915 exige CAP_PERFMON.
use std::collections::HashMap;
use std::fs;
use std::sync::Mutex;
use std::time::Instant;

/// Un client DRM : périphérique PCI, identifiant, temps cumulé par moteur (ns).
#[derive(Debug, PartialEq)]
pub struct Client {
    pub pdev: String,
    pub id: u64,
    pub engines: Vec<(String, u64)>,
}

/// Lit un fichier fdinfo ; `None` si ce n'est pas un client DRM exposant des temps de moteur.
pub fn parse(text: &str) -> Option<Client> {
    let (mut pdev, mut id, mut engines) = (None, None, Vec::new());
    for l in text.lines() {
        let Some((k, v)) = l.split_once(':') else {
            continue;
        };
        let v = v.trim();
        match k {
            "drm-pdev" => pdev = Some(v.to_string()),
            "drm-client-id" => id = v.parse().ok(),
            _ => {
                if let Some(name) = k.strip_prefix("drm-engine-") {
                    if name.starts_with("capacity-") {
                        continue;
                    }
                    if let Some(ns) = v.strip_suffix("ns").and_then(|n| n.trim().parse().ok()) {
                        engines.push((name.to_string(), ns));
                    }
                }
            }
        }
    }
    if engines.is_empty() {
        return None;
    }
    Some(Client {
        pdev: pdev?,
        id: id?,
        engines,
    })
}

type Key = (String, u64, String); // (pdev, client, moteur)

#[derive(Default)]
pub struct Sampler {
    last: HashMap<Key, u64>,
    at: Option<Instant>,
}

impl Sampler {
    /// Ajoute un échantillon ; renvoie la charge (%) par périphérique : le moteur le plus occupé.
    pub fn update(&mut self, clients: &[Client], now: Instant) -> HashMap<String, u32> {
        let mut cur: HashMap<Key, u64> = HashMap::new();
        for c in clients {
            for (e, ns) in &c.engines {
                cur.insert((c.pdev.clone(), c.id, e.clone()), *ns);
            }
        }
        let mut res = HashMap::new();
        if let Some(prev_at) = self.at {
            let dt = now.duration_since(prev_at).as_nanos() as u64;
            {
                // somme des deltas par (périphérique, moteur), clients présents aux deux instants
                let mut per: HashMap<(String, String), u64> = HashMap::new();
                for (k, ns) in &cur {
                    if let Some(old) = self.last.get(k) {
                        *per.entry((k.0.clone(), k.2.clone())).or_default() +=
                            ns.saturating_sub(*old);
                    }
                }
                for ((p, _), d) in per {
                    let pct = (d * 100).checked_div(dt).map_or(0, |v| v.min(100) as u32);
                    let e = res.entry(p).or_insert(0);
                    *e = (*e).max(pct);
                }
                // périphériques vus mais sans delta : 0 %
                for c in clients {
                    res.entry(c.pdev.clone()).or_insert(0);
                }
            }
        }
        self.last = cur;
        self.at = Some(now);
        res
    }
}

/// Parcourt `/proc` : une lecture de fdinfo par fichier ouvert sur `/dev/dri/*`, une seule fois par client.
pub fn scan() -> Vec<Client> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let Ok(procs) = fs::read_dir("/proc") else {
        return out;
    };
    for p in procs.flatten() {
        let name = p.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let is_drm = fs::read_link(fd.path())
                .map(|t| t.to_string_lossy().starts_with("/dev/dri/"))
                .unwrap_or(false);
            if !is_drm {
                continue;
            }
            let n = fd.file_name();
            let Ok(text) =
                fs::read_to_string(format!("/proc/{pid}/fdinfo/{}", n.to_string_lossy()))
            else {
                continue;
            };
            if let Some(c) = parse(&text) {
                if seen.insert((c.pdev.clone(), c.id)) {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// État partagé : un seul échantillon par intervalle, quel que soit le nombre de GPU interrogés
/// (chaque `usage()` ne doit pas remettre à zéro les compteurs des autres).
struct Shared {
    sampler: Sampler,
    result: HashMap<String, u32>,
    at: Option<Instant>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// Intervalle minimal entre deux lectures de `/proc`.
const MIN_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// Charge (%) du GPU dont le périphérique PCI est `pdev` (« 0000:00:02.0 »).
/// `None` au premier appel (il faut deux échantillons) ou si aucun client n'est visible.
pub fn usage(pdev: &str) -> Option<u32> {
    let mut g = SHARED.lock().ok()?;
    let sh = g.get_or_insert_with(|| Shared {
        sampler: Sampler::default(),
        result: HashMap::new(),
        at: None,
    });
    let now = Instant::now();
    if sh.at.is_none_or(|t| now.duration_since(t) >= MIN_INTERVAL) {
        sh.result = sh.sampler.update(&scan(), now);
        sh.at = Some(now);
    }
    sh.result.get(pdev).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const I915: &str = "pos:\t0\ndrm-driver:\ti915\ndrm-client-id:\t42\ndrm-pdev:\t0000:00:02.0\n\
drm-engine-render:\t1000000000 ns\ndrm-engine-capacity-render:\t1\ndrm-engine-copy:\t0 ns\n";

    #[test]
    fn parses_i915_fdinfo() {
        let c = parse(I915).unwrap();
        assert_eq!(c.pdev, "0000:00:02.0");
        assert_eq!(c.id, 42);
        assert_eq!(
            c.engines,
            vec![("render".into(), 1_000_000_000), ("copy".into(), 0)]
        );
        assert!(parse("pos:\t0\nflags:\t02\n").is_none());
    }

    fn client(id: u64, render: u64, video: u64) -> Client {
        Client {
            pdev: "0000:00:02.0".into(),
            id,
            engines: vec![("render".into(), render), ("video".into(), video)],
        }
    }

    #[test]
    fn busiest_engine_over_the_interval() {
        let t0 = Instant::now();
        let mut s = Sampler::default();
        assert!(s.update(&[client(1, 0, 0), client(2, 0, 0)], t0).is_empty());
        // 1 s plus tard : deux clients utilisent 0,2 s et 0,1 s de moteur « render », 0,05 s de vidéo
        let r = s.update(
            &[
                client(1, 200_000_000, 50_000_000),
                client(2, 100_000_000, 0),
            ],
            t0 + Duration::from_secs(1),
        );
        assert_eq!(r["0000:00:02.0"], 30);
        // un client qui disparaît ne fausse pas le calcul suivant
        let r = s.update(
            &[client(1, 200_000_000, 50_000_000)],
            t0 + Duration::from_secs(2),
        );
        assert_eq!(r["0000:00:02.0"], 0);
    }
}
