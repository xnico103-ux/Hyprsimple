//! Réseaux Wi-Fi et appareils Bluetooth : lecture de `nmcli` / `bluetoothctl` et connexion.
//! Les analyseurs ne touchent pas à la machine, donc se testent ; seules `scan` et `connect`
//! lancent des commandes.
use crate::{command, out, run, run_for};
use std::time::Duration;

/// Une ligne de la liste : identifiant (SSID ou adresse), nom affiché, détail, état connecté.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub sub: String,
    pub active: bool,
}

/// Nom du réseau Wi-Fi auquel on est connecté, d'après `nmcli -t -f ACTIVE,SSID device wifi`.
pub fn active_ssid(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let f = split_terse(l);
        (f.len() >= 2 && f[0] == "yes" && !f[1].is_empty()).then(|| f[1].clone())
    })
}

/// État d'une interface filaire d'après `nmcli`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EthState {
    Connected,
    Connecting,
    Disconnected,
    /// « unavailable » : pas de câble (ou lien coupé).
    Unplugged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Eth {
    pub device: String,
    pub state: EthState,
    pub connection: String,
}

/// `nmcli -t -f DEVICE,TYPE,STATE,CONNECTION device status` → interfaces Ethernet gérées par
/// NetworkManager. Les interfaces « unmanaged » (docker, veth…) et les autres types sont ignorés.
pub fn parse_ethernet(text: &str) -> Vec<Eth> {
    text.lines()
        .filter_map(|l| {
            let f = split_terse(l);
            if f.len() < 3 || f[1] != "ethernet" || f[0].is_empty() {
                return None;
            }
            let st = f[2].as_str();
            let state = if st.starts_with("connected") {
                EthState::Connected
            } else if st.starts_with("connecting") || st.starts_with("deactivating") {
                EthState::Connecting
            } else if st == "disconnected" {
                EthState::Disconnected
            } else if st == "unavailable" {
                EthState::Unplugged
            } else {
                return None;
            };
            Some(Eth {
                device: f[0].clone(),
                state,
                connection: f.get(3).cloned().unwrap_or_default(),
            })
        })
        .collect()
}

/// Interfaces Ethernet connues de NetworkManager ; vide si l'outil manque ou s'il n'y en a pas.
pub fn ethernet() -> Vec<Eth> {
    out(
        "nmcli",
        &[
            "-t",
            "-f",
            "DEVICE,TYPE,STATE,CONNECTION",
            "device",
            "status",
        ],
    )
    .map(|o| parse_ethernet(&o))
    .unwrap_or_default()
}

/// Ce que la tuile montre : (allumée, texte).
pub fn ethernet_summary(eth: &[Eth]) -> Option<(bool, String)> {
    if eth.is_empty() {
        return None;
    }
    if let Some(e) = eth.iter().find(|e| e.state == EthState::Connected) {
        let name = if e.connection.is_empty() {
            "Connecté"
        } else {
            e.connection.as_str()
        };
        return Some((true, name.to_string()));
    }
    if eth.iter().any(|e| e.state == EthState::Connecting) {
        return Some((true, "Connexion…".into()));
    }
    if eth.iter().any(|e| e.state == EthState::Disconnected) {
        return Some((false, "Déconnecté".into()));
    }
    Some((false, "Câble débranché".into()))
}

/// Texte de la tuile Wi-Fi : le câble est mentionné seulement s'il est réellement connecté
/// (« Maison · Ethernet »), sinon le texte reste celui du Wi-Fi.
pub fn with_ethernet(sub: &str, eth: &[Eth]) -> String {
    if eth.iter().any(|e| e.state == EthState::Connected) {
        format!("{sub} · Ethernet")
    } else {
        sub.to_string()
    }
}

/// Interfaces à toucher pour connecter ou déconnecter ; erreur lisible s'il n'y en a aucune.
pub fn ethernet_targets(eth: &[Eth], connect: bool) -> Result<Vec<String>, String> {
    let want = |e: &&Eth| {
        if connect {
            e.state == EthState::Disconnected
        } else {
            matches!(e.state, EthState::Connected | EthState::Connecting)
        }
    };
    let v: Vec<String> = eth.iter().filter(want).map(|e| e.device.clone()).collect();
    if !v.is_empty() {
        Ok(v)
    } else if connect && eth.iter().any(|e| e.state == EthState::Unplugged) {
        Err("câble Ethernet débranché".into())
    } else {
        Err("aucune interface Ethernet à modifier".into())
    }
}

/// Connecte ou déconnecte l'Ethernet via NetworkManager.
pub fn set_ethernet(connect: bool) -> Result<(), String> {
    let targets = ethernet_targets(&ethernet(), connect)?;
    let mut failed = false;
    for d in &targets {
        let ok = if connect {
            run_for("nmcli", &["device", "connect", d], Duration::from_secs(20))
        } else {
            run_for(
                "nmcli",
                &["device", "disconnect", d],
                Duration::from_secs(10),
            )
        };
        failed |= !ok;
    }
    if failed {
        Err("commande refusée par le système".into())
    } else {
        Ok(())
    }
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

/// Plafond de lignes lues (la liste du panneau défile au-delà de quelques lignes).
const MAX_ROWS: usize = 40;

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
    rows.truncate(MAX_ROWS);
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

/// Sortie (stdout + stderr) d'une commande Bluetooth, quel que soit son code de sortie :
/// `bluetoothctl` répond `0` même quand l'opération échoue, seul le texte dit la vérité.
fn bt(args: &[&str], limit: Duration) -> Option<String> {
    let o = protocols::proc::output(command("bluetoothctl").args(args), limit).ok()?;
    Some(format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    ))
}

/// `(associé, connecté)` d'après `bluetoothctl info`.
pub fn parse_bt_info(text: &str) -> (bool, bool) {
    let yes = |key: &str| {
        text.lines()
            .find_map(|l| l.trim().strip_prefix(key))
            .is_some_and(|v| v.trim() == "yes")
    };
    (yes("Paired:"), yes("Connected:"))
}

fn bt_info(mac: &str) -> (bool, bool) {
    bt(&["info", mac], Duration::from_secs(5))
        .map(|o| parse_bt_info(&o))
        .unwrap_or_default()
}

/// Dernière ligne d'erreur utile (`Failed to …`) d'une sortie `bluetoothctl`.
fn bt_failure(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .map(str::trim)
        .find(|l| l.contains("Failed") || l.contains("not available") || l.contains("Error"))
        .map(|l| l.split(']').next_back().unwrap_or(l).trim().to_string())
}

fn bt_powered() -> Option<bool> {
    bt(&["show"], Duration::from_secs(5)).and_then(|o| parse_bt_powered(&o))
}

/// Pas de contrôleur : le service `bluetooth` ne tourne pas (ou aucun adaptateur n'est vu).
pub fn no_controller(text: &str) -> bool {
    text.contains("No default controller")
}

/// Allume ou éteint l'adaptateur Bluetooth : débloquer la radio (rfkill) ne suffit pas, BlueZ
/// garde l'adaptateur « éteint » tant qu'on ne le lui demande pas. Le résultat est vérifié dans
/// l'état réel de l'adaptateur, pas dans le code de sortie ; sinon la raison est rendue.
///
/// Après un déblocage, beaucoup d'adaptateurs (Intel, Realtek, MediaTek) disparaissent puis
/// reviennent le temps de recharger leur micrologiciel : « No default controller » pendant
/// plusieurs secondes n'est donc pas une absence. On attend jusqu'à 15 s avant de conclure.
/// Éteindre n'utilise que BlueZ (`power off`), sans bloquer la radio : un adaptateur bloqué
/// par rfkill peut ne plus réapparaître aussitôt.
pub fn set_bluetooth(on: bool) -> Result<(), String> {
    if on {
        run("rfkill", &["unblock", "bluetooth"]);
    }
    let sub = if on { "on" } else { "off" };
    let mut last: String;
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        last = bt(&["power", sub], Duration::from_secs(10)).unwrap_or_default();
        if bt_powered() == Some(on) {
            return Ok(());
        }
        if (no_controller(&last) && !on) || std::time::Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    if !on && no_controller(&last) {
        return Ok(());
    }
    Err(bt_error(&last, on))
}

/// Pourquoi l'adaptateur n'a pas changé d'état, en une phrase qui dit quoi faire.
fn bt_error(last: &str, on: bool) -> String {
    let tool = bt(&["--version"], Duration::from_secs(3)).is_some();
    let service = out("systemctl", &["is-active", "bluetooth"]).map(|s| s.trim().to_string());
    bt_hint(tool, service.as_deref(), last, on)
}

/// `service` : sortie de `systemctl is-active bluetooth` (`None` : systemctl indisponible).
pub fn bt_hint(tool: bool, service: Option<&str>, last: &str, on: bool) -> String {
    if !tool {
        "Bluetooth : bluetoothctl absent (installer le paquet bluez-utils)".into()
    } else if service.is_some_and(|s| s != "active") {
        "Bluetooth : service arrêté (sudo systemctl enable --now bluetooth)".into()
    } else if no_controller(last) {
        if on {
            "Bluetooth : aucun adaptateur détecté (clé ou carte absente, pilote non chargé ?)"
                .into()
        } else {
            "Bluetooth : aucun adaptateur".into()
        }
    } else {
        bt_failure(last).unwrap_or_else(|| "Bluetooth : l'adaptateur ne répond pas".into())
    }
}

/// Texte reçu de `bluetoothctl` sans les séquences de couleur (`ESC [ … lettre`) ni `\r`.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for n in chars.by_ref() {
                        if n.is_ascii_alphabetic() {
                            break;
                        }
                    }
                }
            }
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Réponse à une demande de l'agent d'association, ou `None` si rien à répondre.
/// Confirmation du code et autorisation : oui (l'utilisateur vient de choisir cet appareil).
/// Anciens appareils à code PIN : `0000`, la valeur d'usine la plus courante.
pub fn pair_reply(text: &str) -> Option<&'static str> {
    let yes = [
        "Confirm passkey",
        "Request confirmation",
        "Authorize service",
        "Request authorization",
    ];
    if yes.iter().any(|k| text.contains(k)) {
        Some("yes")
    } else if text.contains("Enter PIN code") || text.contains("Request PIN code") {
        Some("0000")
    } else {
        None
    }
}

/// Issue de l'association d'après la sortie de `bluetoothctl pair`.
pub fn pair_outcome(text: &str) -> Option<Result<(), String>> {
    if text.contains("Pairing successful") || text.contains("AlreadyExists") {
        return Some(Ok(()));
    }
    if text.contains("Enter passkey") || text.contains("Request passkey") {
        return Some(Err(
            "cet appareil demande un code à saisir : l'associer avec bluetoothctl".into(),
        ));
    }
    text.contains("Failed to pair")
        .then(|| Err(bt_failure(text).unwrap_or_else(|| "association refusée".into())))
}

/// Association avec un agent : `bluetoothctl pair` seul ne sait pas répondre aux demandes de
/// confirmation ou de code PIN, qui font alors échouer l'association.
fn pair_session(mac: &str, limit: Duration) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Instant;
    let mut child = command("bluetoothctl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "bluetoothctl introuvable".to_string())?;
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err("bluetoothctl inutilisable".into());
    };
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut b = [0u8; 1024];
        while let Ok(n) = stdout.read(&mut b) {
            if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let _ = writeln!(stdin, "agent KeyboardDisplay\ndefault-agent\npair {mac}");
    let deadline = Instant::now() + limit;
    let (mut all, mut seen) = (String::new(), 0);
    let result = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break Err("association trop longue (appareil en mode appairage ?)".to_string());
        }
        match rx.recv_timeout(left.min(Duration::from_millis(200))) {
            Ok(chunk) => {
                all.push_str(&strip_ansi(&String::from_utf8_lossy(&chunk)));
                if let Some(r) = pair_outcome(&all) {
                    break r;
                }
                if let Some(reply) = pair_reply(&all[seen..]) {
                    let _ = writeln!(stdin, "{reply}");
                    seen = all.len();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err("bluetoothctl s'est arrêté".to_string());
            }
        }
    };
    let _ = writeln!(stdin, "quit");
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Pourquoi une connexion a échoué.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// Réseau protégé inconnu : il faut un mot de passe.
    Password,
    Other(String),
}

/// UUID des profils Wi-Fi (type `802-11-wireless`) d'après `nmcli -t -f UUID,TYPE`.
pub fn wifi_uuids(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| {
            let f = split_terse(l);
            (f.get(1).map(String::as_str) == Some("802-11-wireless")).then(|| f[0].clone())
        })
        .collect()
}

/// Profils Wi-Fi enregistrés pour ce SSID. Le nom d'un profil NetworkManager peut différer du
/// SSID (« Maison 1 », nom choisi à la main…) : seul le SSID qu'il contient fait foi.
fn profiles_for(ssid: &str) -> Vec<String> {
    let Some(list) = out("nmcli", &["-t", "-f", "UUID,TYPE", "connection", "show"]) else {
        return Vec::new();
    };
    wifi_uuids(&list)
        .into_iter()
        .filter(|u| {
            out(
                "nmcli",
                &[
                    "-g",
                    "802-11-wireless.ssid",
                    "connection",
                    "show",
                    "uuid",
                    u,
                ],
            )
            .is_some_and(|o| o.trim_end_matches('\n') == ssid)
        })
        .collect()
}

/// Profils Wi-Fi actuellement actifs (UUID).
fn active_wifi_uuids() -> Vec<String> {
    out(
        "nmcli",
        &["-t", "-f", "UUID,TYPE", "connection", "show", "--active"],
    )
    .map(|o| wifi_uuids(&o))
    .unwrap_or_default()
}

/// Se connecte (ou se déconnecte si déjà actif).
pub fn connect(kind: &str, id: &str, active: bool) -> Result<(), Failure> {
    let other = |m: &str| Failure::Other(m.into());
    match kind {
        "wifi" => {
            let known = profiles_for(id);
            if active {
                let on = active_wifi_uuids();
                let mut ok = false;
                for u in known.iter().filter(|u| on.contains(u)) {
                    ok |= run("nmcli", &["connection", "down", "uuid", u]);
                }
                return ok
                    .then_some(())
                    .ok_or_else(|| other("déconnexion impossible"));
            }
            let long = Duration::from_secs(30);
            // Profil déjà enregistré d'abord, sinon connexion directe (réseaux ouverts).
            let up = known
                .iter()
                .any(|u| run_for("nmcli", &["connection", "up", "uuid", u], long));
            if up
                || (known.is_empty() && run_for("nmcli", &["device", "wifi", "connect", id], long))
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
            let (paired, connected) = bt_info(id);
            if active {
                let r = bt(&["disconnect", id], long);
                return (!bt_info(id).1).then_some(()).ok_or_else(|| {
                    Failure::Other(
                        r.and_then(|t| bt_failure(&t))
                            .unwrap_or_else(|| "déconnexion impossible".into()),
                    )
                });
            }
            if connected {
                return Ok(());
            }
            if !paired {
                // Nouvel appareil : on l'associe et on lui fait confiance pour la prochaine fois.
                pair_session(id, long).map_err(Failure::Other)?;
                bt(&["trust", id], long);
            }
            let r = bt(&["connect", id], long);
            if bt_info(id).1 {
                Ok(())
            } else {
                Err(Failure::Other(
                    r.and_then(|t| bt_failure(&t))
                        .unwrap_or_else(|| "appareil injoignable (allumé et à portée ?)".into()),
                ))
            }
        }
        _ => Err(other("type d'appareil inconnu")),
    }
}

/// Connexion à un réseau protégé avec son mot de passe, donné par l'entrée standard de `nmcli
/// --ask` (jamais dans les arguments, que n'importe quel processus peut lire). Les profils créés
/// pour l'occasion sont supprimés si la connexion échoue : un mauvais mot de passe ne doit rien
/// laisser derrière.
pub fn connect_wifi_password(ssid: &str, password: &str) -> Result<(), String> {
    let before = profiles_for(ssid);
    let mut cmd = command("nmcli");
    cmd.args(["--ask", "device", "wifi", "connect", ssid]);
    let input = format!("{password}\n");
    let ok =
        protocols::proc::output_with_input(&mut cmd, input.as_bytes(), Duration::from_secs(40))
            .is_ok_and(|o| o.status.success());
    if ok {
        return Ok(());
    }
    for u in profiles_for(ssid).iter().filter(|u| !before.contains(u)) {
        run("nmcli", &["connection", "delete", "uuid", u]);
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
    fn active_ssid_is_found() {
        assert_eq!(
            active_ssid("no:Autre\nyes:Maison\\:5G\n").as_deref(),
            Some("Maison:5G")
        );
        assert_eq!(active_ssid("no:Autre\n"), None);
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

    #[test]
    fn bluetooth_info_state() {
        let t = "Device AA\n\tPaired: yes\n\tConnected: no\n";
        assert_eq!(parse_bt_info(t), (true, false));
        assert_eq!(parse_bt_info("Device AA not available"), (false, false));
    }

    #[test]
    fn bluetooth_failures_are_read_from_text() {
        let t = "Attempting to connect to AA\nFailed to connect: org.bluez.Error.Failed\n";
        assert_eq!(
            bt_failure(t).as_deref(),
            Some("Failed to connect: org.bluez.Error.Failed")
        );
        assert_eq!(bt_failure("Connection successful"), None);
    }

    #[test]
    fn pairing_prompts_are_answered() {
        assert_eq!(
            pair_reply("[agent] Confirm passkey 123456 (yes/no): "),
            Some("yes")
        );
        assert_eq!(pair_reply("[agent] Enter PIN code: "), Some("0000"));
        assert_eq!(pair_reply("Attempting to pair"), None);
        assert_eq!(pair_outcome("Pairing successful"), Some(Ok(())));
        assert!(matches!(
            pair_outcome("Failed to pair: org.bluez.Error.AuthenticationFailed"),
            Some(Err(_))
        ));
        assert!(matches!(
            pair_outcome("[agent] Enter passkey (number in 0-999999): "),
            Some(Err(_))
        ));
        assert_eq!(pair_outcome("Attempting to pair with AA"), None);
    }

    #[test]
    fn ansi_is_stripped() {
        assert_eq!(
            strip_ansi("\x1b[0;94m[bluetooth]\x1b[0m# ok\r\n"),
            "[bluetooth]# ok\n"
        );
    }

    #[test]
    fn wifi_profiles_are_found_by_type() {
        let t = "u-1:802-11-wireless\nu-2:802-3-ethernet\nu-3:802-11-wireless\n";
        assert_eq!(wifi_uuids(t), ["u-1", "u-3"]);
    }

    #[test]
    fn bluetooth_hints_name_the_cause() {
        assert!(bt_hint(false, Some("active"), "", true).contains("bluez-utils"));
        assert!(bt_hint(
            true,
            Some("inactive"),
            "No default controller available",
            true
        )
        .contains("systemctl enable --now bluetooth"));
        assert!(bt_hint(
            true,
            Some("active"),
            "No default controller available",
            true
        )
        .contains("aucun adaptateur"));
        assert!(bt_hint(
            true,
            Some("active"),
            "Failed to set power on: org.bluez.Error.Blocked",
            true
        )
        .contains("Blocked"));
        assert!(bt_hint(true, None, "", true).contains("ne répond pas"));
    }

    #[test]
    fn missing_controller_is_recognised() {
        assert!(no_controller("No default controller available\n"));
        assert!(!no_controller("Changing power on succeeded"));
    }

    #[test]
    fn ethernet_states_and_tile_text() {
        let t = "enp5s0:ethernet:connected:Wired connection 1\nwlan0:wifi:connected:Maison\nlo:loopback:unmanaged:\ndocker0:bridge:connected (externally):docker0\n";
        let e = parse_ethernet(t);
        assert_eq!(e.len(), 1);
        assert_eq!(
            ethernet_summary(&e),
            Some((true, "Wired connection 1".into()))
        );
        let t = "eno1:ethernet:unavailable:\n";
        assert_eq!(
            ethernet_summary(&parse_ethernet(t)),
            Some((false, "Câble débranché".into()))
        );
        let t = "eno1:ethernet:disconnected:\n";
        assert_eq!(
            ethernet_summary(&parse_ethernet(t)),
            Some((false, "Déconnecté".into()))
        );
        let t = "eno1:ethernet:connecting (getting IP configuration):Câble\\: 1\n";
        let e = parse_ethernet(t);
        assert_eq!(e[0].state, EthState::Connecting);
        assert_eq!(e[0].connection, "Câble: 1");
        assert_eq!(ethernet_summary(&e), Some((true, "Connexion…".into())));
        // Pas d'Ethernet (portable), ou interface non gérée : pas de tuile.
        assert_eq!(
            ethernet_summary(&parse_ethernet(
                "wlan0:wifi:connected:x\nlo:loopback:unmanaged:\n"
            )),
            None
        );
        assert_eq!(
            ethernet_summary(&parse_ethernet("eth0:ethernet:unmanaged:\n")),
            None
        );
    }

    #[test]
    fn ethernet_targets_pick_the_right_devices() {
        let e = parse_ethernet(
            "a:ethernet:connected:x\nb:ethernet:disconnected:\nc:ethernet:unavailable:\n",
        );
        assert_eq!(ethernet_targets(&e, false), Ok(vec!["a".to_string()]));
        assert_eq!(ethernet_targets(&e, true), Ok(vec!["b".to_string()]));
        let u = parse_ethernet("c:ethernet:unavailable:\n");
        assert_eq!(
            ethernet_targets(&u, true),
            Err("câble Ethernet débranché".into())
        );
        assert!(ethernet_targets(&u, false).is_err());
    }

    #[test]
    fn ethernet_is_merged_into_wifi_text_only_when_connected() {
        let on = parse_ethernet("eno1:ethernet:connected:Filaire\n");
        let off = parse_ethernet("eno1:ethernet:unavailable:\n");
        assert_eq!(with_ethernet("Maison", &on), "Maison · Ethernet");
        assert_eq!(with_ethernet("Désactivé", &on), "Désactivé · Ethernet");
        assert_eq!(with_ethernet("Maison", &off), "Maison");
        assert_eq!(with_ethernet("Maison", &[]), "Maison");
    }
}
