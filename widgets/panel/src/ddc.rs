//! Luminosité d'un écran externe (DDC/CI) avec `ddcutil`.
//!
//! Sans précision, `ddcutil` réexamine tous les bus I²C à chaque appel (souvent plus d'une
//! seconde) : le bus de l'écran est cherché une fois, puis gardé dans `$XDG_RUNTIME_DIR`. La
//! dernière valeur connue y est aussi, pour afficher le curseur dès l'ouverture du panneau.
use crate::{out, parse_ddc_brightness, run};
use std::path::PathBuf;
use std::sync::Mutex;

/// Le bus I²C ne supporte pas deux dialogues à la fois (lecture périodique pendant un réglage).
static BUS: Mutex<()> = Mutex::new(());

fn cache(name: &str) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join(format!("hyprsimple-ddc-{name}")))
}

fn load(name: &str) -> Option<u32> {
    std::fs::read_to_string(cache(name)?)
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn store(name: &str, value: u32) {
    if let Some(p) = cache(name) {
        let _ = std::fs::write(p, value.to_string());
    }
}

/// Numéro du bus du premier écran utilisable dans la sortie de `ddcutil detect --brief`
/// (les blocs « Invalid display » sont ignorés).
pub fn parse_bus(detect: &str) -> Option<u32> {
    let mut usable = false;
    for l in detect.lines() {
        if !l.starts_with(' ') {
            usable = l.starts_with("Display ");
        } else if usable {
            if let Some((_, n)) = l.split_once("/dev/i2c-") {
                return n.trim().parse().ok();
            }
        }
    }
    None
}

/// Lance `f` avec le bus connu ; s'il ne répond plus (écran rebranché ailleurs), le cherche à
/// nouveau et réessaie une fois.
fn with_bus<T>(f: impl Fn(&str) -> Option<T>) -> Option<T> {
    let _turn = BUS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = load("bus").and_then(|b| f(&b.to_string())) {
        return Some(v);
    }
    let bus = parse_bus(&out("ddcutil", &["detect", "--brief"])?)?;
    store("bus", bus);
    f(&bus.to_string())
}

/// Dernière valeur lue ou réglée (immédiat, sans interroger l'écran).
pub fn last() -> Option<u32> {
    load("value")
}

pub fn read() -> Option<u32> {
    let v = with_bus(|bus| {
        out("ddcutil", &["--bus", bus, "getvcp", "10", "--brief"])
            .and_then(|o| parse_ddc_brightness(&o))
    })?;
    store("value", v);
    Some(v)
}

/// Le maximum DDC/CI est 100 sur la quasi-totalité des écrans ; sans vérification : plus rapide.
pub fn write(percent: u32) -> bool {
    let v = percent.to_string();
    let done = with_bus(|bus| {
        run("ddcutil", &["--bus", bus, "setvcp", "10", &v, "--noverify"]).then_some(())
    });
    if done.is_some() {
        store("value", percent);
    }
    done.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bus_of_the_first_working_display() {
        let d = "Invalid display\n   I2C bus:  /dev/i2c-2\n   DRM connector:  card1-eDP-1\n\n\
Display 1\n   I2C bus:  /dev/i2c-5\n   Monitor:  XXX\n\nDisplay 2\n   I2C bus:  /dev/i2c-6\n";
        assert_eq!(parse_bus(d), Some(5));
        assert_eq!(
            parse_bus("Invalid display\n   I2C bus:  /dev/i2c-2\n"),
            None
        );
        assert_eq!(parse_bus(""), None);
    }
}
