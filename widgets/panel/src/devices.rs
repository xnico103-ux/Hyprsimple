//! Réseaux Wi-Fi et appareils Bluetooth : lecture de `nmcli` / `bluetoothctl` et connexion.
//! Les analyseurs ne touchent pas à la machine, donc se testent ; seules `scan` et `connect`
//! lancent des commandes.
use crate::{out, run, run_for};
use std::time::Duration;

/// Une ligne de la liste : identifiant (SSID ou adresse), nom affiché, détail, état connecté.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub sub: String,
    pub active: bool,
}

/// Découpe une ligne de `nmcli -t` : séparateur `:`, avec `\:` et `\\` échappés.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    fields.last_mut().unwrap().push(n);
                }
            }
            ':' => fields.push(String::new()),
            _ => fields.last_mut().unwrap().push(c),
        }
    }
    fields
}

/// `nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY device wifi list` → réseaux visibles, sans
/// doublons (le meilleur signal gagne), le réseau actuel d'abord puis par signal décroissant.
pub fn parse_wifi_list(text: &str) -> Vec<Row> {
    let mut rows: Vec<(Row, u32)> = Vec::new();
    for l in text.lines() {
        let f = split_terse(l);
        if f.len() < 4 || f[1].is_empty() {
            continue;
        }
        let signal: u32 = f[2].parse().unwrap_or(0);
        let secured = !f[3].is_empty() && f[3] != "--";
        let row = Row {
            id: f[1].clone(),
            name: f[1].clone(),
            sub: format!(
                "{signal} %{}",
                if secured {
                    " · protégé"
                } else {
                    " · ouvert"
                }
            ),
            active: f[0] == "*",
        };
        match rows.iter_mut().find(|(r, _)| r.id == row.id) {
            Some((r, s)) => {
                r.active |= row.active;
                if signal > *s {
                    *s = signal;
                    r.sub = row.sub;
                }
            }
            None => rows.push((row, signal)),
        }
    }
    rows.sort_by(|a, b| b.0.active.cmp(&a.0.active).then(b.1.cmp(&a.1)));
    rows.into_iter().map(|(r, _)| r).collect()
}

/// `bluetoothctl devices [Paired|Connected]` → lignes « Device AA:BB:CC:DD:EE:FF Nom ».
/// `all` : tout ce que BlueZ connaît (y compris les appareils vus pendant la recherche).
pub fn parse_bt(all: &str, paired: &str, connected: &str) -> Vec<Row> {
    let parse = |t: &str| -> Vec<(String, String)> {
        t.lines()
            .filter_map(|l| {
                let rest = l.trim().strip_prefix("Device ")?;
                let (mac, name) = rest.split_once(' ')?;
                valid_mac(mac).then(|| (mac.to_string(), name.trim().to_string()))
            })
            .collect()
    };
    let macs = |t: &str| -> Vec<String> { parse(t).into_iter().map(|(m, _)| m).collect() };
    let (on, known) = (macs(connected), macs(paired));
    let mut rows: Vec<Row> = parse(all)
        .into_iter()
        .map(|(mac, name)| {
            let active = on.contains(&mac);
            let sub = if active {
                "Connecté"
            } else if known.contains(&mac) {
                "Associé"
            } else {
                "Nouveau"
            };
            Row {
                sub: sub.into(),
                id: mac,
                name,
                active,
            }
        })
        .collect();
    // Connectés, puis associés, puis nouveaux ; par nom dans chaque groupe.
    let rank = |r: &Row| match r.sub.as_str() {
        "Connecté" => 0,
        "Associé" => 1,
        _ => 2,
    };
    rows.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.name.cmp(&b.name)));
    rows
}

/// `bluetoothctl show` → `Powered: yes`.
pub fn parse_bt_powered(text: &str) -> Option<bool> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("Powered:"))
        .map(|v| v.trim() == "yes")
}

pub fn valid_mac(s: &str) -> bool {
    s.len() == 17
        && s.split(':').count() == 6
        && s.split(':')
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Liste courante pour `kind` (`wifi` ou `bluetooth`) ; vide si l'outil manque.
pub fn scan(kind: &str) -> Vec<Row> {
    let mut rows = match kind {
        "wifi" => out(
            "nmcli",
            &[
                "-t",
                "-f",
                "IN-USE,SSID,SIGNAL,SECURITY",
                "device",
                "wifi",
                "list",
            ],
        )
        .map(|o| parse_wifi_list(&o))
        .unwrap_or_default(),
        "bluetooth" => {
            let all = out("bluetoothctl", &["devices"]).unwrap_or_default();
            let paired = out("bluetoothctl", &["devices", "Paired"]).unwrap_or_default();
            let on = out("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
            parse_bt(&all, &paired, &on)
        }
        _ => Vec::new(),
    };
    rows.truncate(8);
    rows
}

/// Recherche d'appareils Bluetooth à proximité (quelques secondes) ; les trouvés s'ajoutent à
/// la liste de BlueZ et apparaissent au `scan` suivant.
pub fn discover() {
    run_for(
        "bluetoothctl",
        &["--timeout", "8", "scan", "on"],
        Duration::from_secs(12),
    );
}

/// Allume ou éteint l'adaptateur Bluetooth : débloquer la radio (rfkill) ne suffit pas, BlueZ
/// garde l'adaptateur « éteint » tant qu'on ne le lui demande pas.
pub fn set_bluetooth(on: bool) {
    if on {
        run("rfkill", &["unblock", "bluetooth"]);
        run_for("bluetoothctl", &["power", "on"], Duration::from_secs(10));
    } else {
        run_for("bluetoothctl", &["power", "off"], Duration::from_secs(10));
        run("rfkill", &["block", "bluetooth"]);
    }
}

/// Pourquoi une connexion a échoué.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Réseau protégé inconnu : il faut un mot de passe.
    Password,
    Other(String),
}

fn has_profile(ssid: &str) -> bool {
    out("nmcli", &["-t", "-f", "NAME", "connection", "show"]).is_some_and(|o| {
        o.lines()
            .any(|l| split_terse(l).first().is_some_and(|n| n == ssid))
    })
}

/// Se connecte (ou se déconnecte si déjà actif).
pub fn connect(kind: &str, id: &str, active: bool) -> Result<(), Failure> {
    let other = |m: &str| Failure::Other(m.into());
    match kind {
        "wifi" => {
            if active {
                return run("nmcli", &["connection", "down", "id", id])
                    .then_some(())
                    .ok_or_else(|| other("déconnexion impossible"));
            }
            let long = Duration::from_secs(30);
            // Réseau déjà connu d'abord, sinon connexion directe (réseaux ouverts).
            if run_for("nmcli", &["connection", "up", "id", id], long)
                || run_for("nmcli", &["device", "wifi", "connect", id], long)
            {
                return Ok(());
            }
            let secured = scan("wifi")
                .iter()
                .any(|r| r.id == id && r.sub.contains("protégé"));
            Err(if secured {
                Failure::Password
            } else {
                other("réseau hors de portée")
            })
        }
        "bluetooth" if valid_mac(id) => {
            let long = Duration::from_secs(30);
            if active {
                return run_for("bluetoothctl", &["disconnect", id], long)
                    .then_some(())
                    .ok_or_else(|| other("déconnexion impossible"));
            }
            let paired =
                out("bluetoothctl", &["devices", "Paired"]).is_some_and(|o| o.contains(id));
            if !paired {
                // Nouvel appareil : on l'associe et on lui fait confiance pour la prochaine fois.
                if !run_for("bluetoothctl", &["pair", id], long) {
                    return Err(other("association refusée (appareil en mode appairage ?)"));
                }
                run_for("bluetoothctl", &["trust", id], long);
            }
            run_for("bluetoothctl", &["connect", id], long)
                .then_some(())
                .ok_or_else(|| other("appareil injoignable (allumé et à portée ?)"))
        }
        _ => Err(other("type d'appareil inconnu")),
    }
}

/// Connexion à un réseau protégé avec son mot de passe. Un profil créé pour l'occasion est
/// supprimé si la connexion échoue (un mauvais mot de passe ne doit rien laisser derrière).
pub fn connect_wifi_password(ssid: &str, password: &str) -> Result<(), String> {
    let existed = has_profile(ssid);
    let ok = run_for(
        "nmcli",
        &["device", "wifi", "connect", ssid, "password", password],
        Duration::from_secs(40),
    );
    if ok {
        return Ok(());
    }
    if !existed {
        run("nmcli", &["connection", "delete", "id", ssid]);
    }
    Err("mot de passe refusé ou réseau injoignable".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_fields_unescape() {
        assert_eq!(
            split_terse(r"*:Box\:5G:80:WPA2"),
            ["*", "Box:5G", "80", "WPA2"]
        );
    }

    #[test]
    fn wifi_list_is_deduped_and_sorted() {
        let t = ":Voisin:40:WPA2\n:Maison:55:WPA2\n*:Maison:70:WPA2\n:Café:90:--\n::30:WPA2\n";
        let r = parse_wifi_list(t);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0].id, "Maison");
        assert!(r[0].active);
        assert_eq!(r[0].sub, "70 % · protégé");
        assert_eq!(r[1].id, "Café");
        assert_eq!(r[1].sub, "90 % · ouvert");
    }

    #[test]
    fn bluetooth_marks_connected() {
        let all = "Device AA:BB:CC:DD:EE:01 Casque\nDevice AA:BB:CC:DD:EE:02 Clavier\nbruit\n";
        let on = "Device AA:BB:CC:DD:EE:02 Clavier\n";
        let paired = "Device AA:BB:CC:DD:EE:01 Casque\nDevice AA:BB:CC:DD:EE:02 Clavier\n";
        let r = parse_bt(all, paired, on);
        assert_eq!(r[0].name, "Clavier");
        assert!(r[0].active);
        assert_eq!(r[1].sub, "Associé");
        assert_eq!(r.len(), 2);
        // Un appareil vu pendant la recherche mais pas associé est « Nouveau », en dernier.
        let all2 = format!("{all}Device AA:BB:CC:DD:EE:03 Enceinte\n");
        let r = parse_bt(&all2, paired, on);
        assert_eq!(r[2].sub, "Nouveau");
    }

    #[test]
    fn bluetooth_power_state() {
        assert_eq!(
            parse_bt_powered("Controller X\n\tPowered: yes\n"),
            Some(true)
        );
        assert_eq!(parse_bt_powered("\tPowered: no"), Some(false));
        assert_eq!(parse_bt_powered("rien"), None);
    }

    #[test]
    fn mac_is_validated() {
        assert!(valid_mac("AA:BB:CC:DD:EE:01"));
        assert!(!valid_mac("AA:BB:CC:DD:EE"));
        assert!(!valid_mac("--help-not-a-mac-x"));
    }
}
