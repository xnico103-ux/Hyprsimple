//! Réseaux Wi-Fi et appareils Bluetooth : lecture de `nmcli` / `bluetoothctl` et connexion.
//! Les analyseurs ne touchent pas à la machine, donc se testent ; seules `scan` et `connect`
//! lancent des commandes.
use crate::{out, run};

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

/// `bluetoothctl devices` → lignes « Device AA:BB:CC:DD:EE:FF Nom ».
pub fn parse_bt(all: &str, connected: &str) -> Vec<Row> {
    let parse = |t: &str| -> Vec<(String, String)> {
        t.lines()
            .filter_map(|l| {
                let rest = l.trim().strip_prefix("Device ")?;
                let (mac, name) = rest.split_once(' ')?;
                valid_mac(mac).then(|| (mac.to_string(), name.trim().to_string()))
            })
            .collect()
    };
    let on: Vec<String> = parse(connected).into_iter().map(|(m, _)| m).collect();
    let mut rows: Vec<Row> = parse(all)
        .into_iter()
        .map(|(mac, name)| {
            let active = on.contains(&mac);
            Row {
                sub: (if active { "Connecté" } else { "Associé" }).into(),
                id: mac,
                name,
                active,
            }
        })
        .collect();
    rows.sort_by(|a, b| b.active.cmp(&a.active).then(a.name.cmp(&b.name)));
    rows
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
            let all = out("bluetoothctl", &["devices", "Paired"])
                .or_else(|| out("bluetoothctl", &["devices"]))
                .unwrap_or_default();
            let on = out("bluetoothctl", &["devices", "Connected"]).unwrap_or_default();
            parse_bt(&all, &on)
        }
        _ => Vec::new(),
    };
    rows.truncate(8);
    rows
}

/// Se connecte (ou se déconnecte si déjà actif). `Err` = message à afficher.
pub fn connect(kind: &str, id: &str, active: bool) -> Result<(), String> {
    match kind {
        "wifi" => {
            if active {
                return run("nmcli", &["connection", "down", "id", id])
                    .then_some(())
                    .ok_or_else(|| "déconnexion impossible".into());
            }
            // Réseau déjà connu d'abord, sinon connexion directe (réseaux ouverts).
            if run("nmcli", &["connection", "up", "id", id])
                || run("nmcli", &["device", "wifi", "connect", id])
            {
                Ok(())
            } else {
                Err(format!(
                    "« {id} » : mot de passe requis ou réseau hors de portée (utilise nmtui une fois)"
                ))
            }
        }
        "bluetooth" if valid_mac(id) => {
            let verb = if active { "disconnect" } else { "connect" };
            run("bluetoothctl", &[verb, id])
                .then_some(())
                .ok_or_else(|| "appareil injoignable".into())
        }
        _ => Err("type d'appareil inconnu".into()),
    }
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
        let r = parse_bt(all, on);
        assert_eq!(r[0].name, "Clavier");
        assert!(r[0].active);
        assert!(!r[1].active);
        assert_eq!(r.len(), 2);
    }

    #[test]
    fn mac_is_validated() {
        assert!(valid_mac("AA:BB:CC:DD:EE:01"));
        assert!(!valid_mac("AA:BB:CC:DD:EE"));
        assert!(!valid_mac("--help-not-a-mac-x"));
    }
}
