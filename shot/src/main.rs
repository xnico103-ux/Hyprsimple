//! hyprshot : capture d'écran (équivalent de Spectacle). Un programme qui s'exécute puis
//! se termine : aucun service. Image PNG dans le dossier de Spectacle, copiée dans le presse-papiers
//! (si `wl-copy` est installé) et notification (si `notify-send` est installé).
mod capture;
mod select;

use capture::Image;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const USAGE: &str = "hyprshot — capture d'écran

  hyprshot region    choisir une zone à la souris (Échap ou clic droit : annuler)
  hyprshot screen    l'écran actif en entier
  hyprshot window    la fenêtre active

options : --delay <secondes>   attendre avant de capturer (menus, infobulles)
          --dir <dossier>      où enregistrer (défaut : dossier de Spectacle, sinon Images/Screenshots)
          --no-copy            ne pas copier dans le presse-papiers";

struct Monitor {
    id: i64,
    name: String,
    x: f64,
    y: f64,
    scale: f64,
    focused: bool,
}

fn hyprctl(args: &[&str]) -> Option<serde_json::Value> {
    let o = protocols::proc::output(
        Command::new("hyprctl").args(args).arg("-j"),
        std::time::Duration::from_secs(3),
    )
    .ok()?;
    o.status
        .success()
        .then(|| serde_json::from_slice(&o.stdout).ok())?
}

fn monitors() -> Vec<Monitor> {
    parse_monitors(&hyprctl(&["monitors"]).unwrap_or_default())
}

fn parse_monitors(v: &serde_json::Value) -> Vec<Monitor> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|m| {
                    Some(Monitor {
                        id: m.get("id")?.as_i64()?,
                        name: m.get("name")?.as_str()?.to_string(),
                        x: m.get("x")?.as_f64()?,
                        y: m.get("y")?.as_f64()?,
                        scale: m
                            .get("scale")
                            .and_then(|s| s.as_f64())
                            .unwrap_or(1.0)
                            .max(0.1),
                        focused: m.get("focused").and_then(|f| f.as_bool()).unwrap_or(false),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Rogne l'image : zone en pixels logiques de l'écran, converti en pixels de l'image.
fn crop(img: &Image, (x, y, w, h): (f64, f64, f64, f64), scale: f64) -> Result<Image, String> {
    let clamp = |v: f64, max: u32| (v.round().max(0.0) as u32).min(max);
    let (x0, y0) = (clamp(x * scale, img.w), clamp(y * scale, img.h));
    let (x1, y1) = (clamp((x + w) * scale, img.w), clamp((y + h) * scale, img.h));
    if x1 <= x0 || y1 <= y0 {
        return Err("zone vide (hors de l'écran ?)".into());
    }
    let mut rgba = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
    for row in y0..y1 {
        let s = ((row * img.w + x0) * 4) as usize;
        rgba.extend_from_slice(&img.rgba[s..s + ((x1 - x0) * 4) as usize]);
    }
    Ok(Image {
        w: x1 - x0,
        h: y1 - y0,
        rgba,
    })
}

/// Dossier de destination, dans l'ordre : celui choisi dans Spectacle (`~/.config/spectaclerc`,
/// clé `defaultSaveLocation`) ; à défaut, `Screenshots` dans le dossier Images de l'utilisateur
/// (`user-dirs.dirs`, puis `~/Images` ou `~/Pictures`), qui est le défaut de Spectacle depuis la
/// 24.02 (KDE bug 474594).
fn pictures_dir() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    if let Some(d) = std::fs::read_to_string(cfg.join("spectaclerc"))
        .ok()
        .and_then(|t| parse_spectacle_dir(&t, &home))
    {
        return d;
    }
    let base = std::fs::read_to_string(cfg.join("user-dirs.dirs"))
        .ok()
        .and_then(|t| parse_user_pictures(&t, &home))
        .or_else(|| {
            ["Images", "Pictures"]
                .iter()
                .map(|d| home.join(d))
                .find(|p| p.is_dir())
        })
        .unwrap_or_else(|| home.join("Pictures"));
    base.join("Screenshots")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `defaultSaveLocation=file:///home/x/Images` (ou chemin simple, ou `~/…`).
fn parse_spectacle_dir(text: &str, home: &std::path::Path) -> Option<PathBuf> {
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("defaultSaveLocation="))?
        .trim();
    let v = percent_decode(v.strip_prefix("file://").unwrap_or(v));
    let p = match v.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(&v),
    };
    (!v.is_empty() && p.is_absolute()).then_some(p)
}

/// `XDG_PICTURES_DIR="$HOME/Images"`.
fn parse_user_pictures(text: &str, home: &std::path::Path) -> Option<PathBuf> {
    let v = text
        .lines()
        .find_map(|l| l.trim().strip_prefix("XDG_PICTURES_DIR="))?
        .trim()
        .trim_matches('"');
    let p = match v.strip_prefix("$HOME/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(v),
    };
    (p.is_absolute() && p != home).then_some(p)
}

#[cfg(test)]
mod dir_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn spectacle_location_forms() {
        let h = Path::new("/home/n");
        assert_eq!(
            parse_spectacle_dir(
                "[General]\ndefaultSaveLocation=file:///home/n/Mes%20Images\n",
                h
            ),
            Some(PathBuf::from("/home/n/Mes Images"))
        );
        assert_eq!(
            parse_spectacle_dir("defaultSaveLocation=~/Images", h),
            Some(PathBuf::from("/home/n/Images"))
        );
        assert_eq!(parse_spectacle_dir("defaultSaveLocation=relatif", h), None);
        assert_eq!(parse_spectacle_dir("rien=1", h), None);
    }

    #[test]
    fn xdg_pictures_forms() {
        let h = Path::new("/home/n");
        assert_eq!(
            parse_user_pictures("XDG_PICTURES_DIR=\"$HOME/Images\"", h),
            Some(PathBuf::from("/home/n/Images"))
        );
        assert_eq!(parse_user_pictures("XDG_PICTURES_DIR=\"$HOME/\"", h), None);
        assert_eq!(parse_user_pictures("# x", h), None);
    }
}

/// « 2026-12-08_14-30-05 » en heure locale.
fn timestamp() -> String {
    // SAFETY: time/localtime_r avec des tampons locaux valides.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!(
            "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec
        )
    }
}

fn notify(text: &str) {
    let _ = Command::new("notify-send")
        .args(["-a", "Hyprsimple", "--", "Capture d'écran", text])
        .status();
}

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut mode = None;
    let (mut delay, mut dir, mut copy) = (0u64, pictures_dir(), true);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--delay" => {
                delay = args
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--delay <secondes>")?
            }
            "--dir" => dir = args.next().map(PathBuf::from).ok_or("--dir <dossier>")?,
            "--no-copy" => copy = false,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            m @ ("region" | "screen" | "window") => mode = Some(m.to_string()),
            other => return Err(format!("argument inconnu : {other}\n\n{USAGE}")),
        }
    }
    let mode = mode.ok_or(USAGE)?;
    // Une seule capture à la fois : appuyer encore pendant la sélection ne fait rien.
    let Some(_lock) =
        protocols::single_instance("hyprshot").map_err(|e| format!("verrou : {e}"))?
    else {
        return Ok(());
    };
    if delay > 0 {
        std::thread::sleep(std::time::Duration::from_secs(delay));
    }

    let mut mons = monitors();
    if mons.is_empty() {
        // Pas de hyprctl (autre compositeur) : le premier écran, échelle 1.
        mons.push(Monitor {
            id: 0,
            name: String::new(),
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            focused: true,
        });
    }
    let mon = mons
        .iter()
        .find(|m| m.focused)
        .or_else(|| mons.first())
        .ok_or("Hyprland ne répond pas (hyprctl monitors)")?;
    let full = capture::capture_output(&mon.name)?;
    // Échelle réelle d'après l'image (plus fiable que l'échelle annoncée).
    let scale = mon.scale;
    let img = match mode.as_str() {
        "screen" => full,
        "window" => {
            let w = hyprctl(&["activewindow"]).ok_or("aucune fenêtre active")?;
            let at = w
                .get("at")
                .and_then(|v| v.as_array())
                .ok_or("aucune fenêtre active")?;
            let sz = w
                .get("size")
                .and_then(|v| v.as_array())
                .ok_or("aucune fenêtre active")?;
            let f =
                |v: &serde_json::Value, i: usize| v.get(i).and_then(|n| n.as_f64()).unwrap_or(0.0);
            let wm = mons
                .iter()
                .find(|m| Some(m.id) == w.get("monitor").and_then(|v| v.as_i64()))
                .unwrap_or(mon);
            if wm.id != mon.id {
                return Err("la fenêtre active est sur un autre écran que le curseur".into());
            }
            let (x, y) = (
                f(&serde_json::Value::Array(at.to_vec()), 0) - mon.x,
                f(&serde_json::Value::Array(at.to_vec()), 1) - mon.y,
            );
            let sz = serde_json::Value::Array(sz.to_vec());
            crop(&full, (x, y, f(&sz, 0), f(&sz, 1)), scale)?
        }
        _ => {
            let logical = (
                (f64::from(full.w) / scale).round() as u32,
                (f64::from(full.h) / scale).round() as u32,
            );
            let Some((x, y, w, h)) = select::select_region(
                &mon.name,
                Image {
                    w: full.w,
                    h: full.h,
                    rgba: full.rgba.clone(),
                },
                logical,
            )?
            else {
                return Ok(());
            };
            // Rapport exact entre l'image et la taille logique de la surface.
            let sx = f64::from(full.w) / f64::from(logical.0);
            crop(
                &full,
                (f64::from(x), f64::from(y), f64::from(w), f64::from(h)),
                sx,
            )?
        }
    };

    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // Nom jamais écrasé (deux captures dans la même seconde), écriture dans un fichier temporaire
    // puis renommage : une interruption ne laisse pas de PNG tronqué.
    let stamp = timestamp();
    let mut path = dir.join(format!("Capture_{stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Capture_{stamp}_{n}.png"));
        n += 1;
    }
    let tmp = dir.join(format!(".capture-{}.tmp.png", std::process::id()));
    image::save_buffer(&tmp, &img.rgba, img.w, img.h, image::ColorType::Rgba8)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());

    let mut copied = false;
    if copy {
        if let Ok(mut c) = Command::new("wl-copy")
            .args(["--type", "image/png"])
            .stdin(Stdio::piped())
            .spawn()
        {
            if let (Some(mut si), Ok(png)) = (c.stdin.take(), std::fs::read(&path)) {
                copied = si.write_all(&png).is_ok();
            }
        }
    }
    notify(&format!(
        "{}{}",
        path.display(),
        if copied {
            " (copiée dans le presse-papiers)"
        } else {
            ""
        }
    ));
    Ok(())
}

fn main() {
    // Lancé par un raccourci, personne ne lit le terminal : une panique doit au moins se voir.
    std::panic::set_hook(Box::new(|info| {
        eprintln!("{info}");
        notify(&format!("plantage : {info}"));
    }));
    if let Err(e) = run() {
        eprintln!("{e}");
        notify(e.lines().next().unwrap_or("erreur"));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_scales_and_clamps() {
        let img = Image {
            w: 4,
            h: 2,
            rgba: (0..8u8).flat_map(|i| [i, 0, 0, 255]).collect(),
        };
        // Échelle 2 : zone logique (1,0)-(2,1) = pixels 2..4 × 0..2.
        let c = crop(&img, (1.0, 0.0, 1.0, 1.0), 2.0).unwrap();
        assert_eq!((c.w, c.h), (2, 2));
        assert_eq!(c.rgba[0], 2);
        assert!(crop(&img, (10.0, 10.0, 1.0, 1.0), 1.0).is_err());
    }

    #[test]
    fn monitors_are_parsed() {
        let v: serde_json::Value = serde_json::from_str(
            r#"[{"id":0,"name":"DP-1","x":0,"y":0,"scale":1.5,"focused":true}]"#,
        )
        .unwrap();
        let m = parse_monitors(&v);
        assert_eq!(m.len(), 1);
        assert!(m[0].focused && (m[0].scale - 1.5).abs() < 1e-9);
    }
}
