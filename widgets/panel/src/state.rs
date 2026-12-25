//! L'état du système : tuiles, curseurs, liste des réseaux et des appareils.
use crate::touch::recently_touched;
use crate::{Dev, Panel, Tile};
use hyprsimple_panel::devices;
use hyprsimple_panel::*;
use slint::{ModelRc, VecModel};
use std::sync::atomic::{AtomicU64, Ordering};

fn tile(id: &str, title: &str, on: Option<bool>, on_text: &str, off_text: &str) -> Option<Tile> {
    let on = on?;
    Some(Tile {
        id: id.into(),
        title: title.into(),
        sub: (if on { on_text } else { off_text }).into(),
        on,
        list: on && matches!(id, "wifi" | "bluetooth"),
    })
}

/// Lit l'état courant ; un outil absent fait simplement disparaître sa tuile.
/// Chaque outil système met plusieurs dizaines de ms : tous partent en même temps (le panneau
/// attend le plus lent, pas la somme), et le nom du réseau est lu avec le reste.
fn read_state() -> Vec<Tile> {
    std::thread::scope(|s| {
        let radios = s.spawn(|| out("rfkill", &["-n", "-r"]).unwrap_or_default());
        let wifi = s.spawn(|| out("nmcli", &["radio", "wifi"]).and_then(|o| parse_wifi(&o)));
        let ssid = s.spawn(|| {
            out(
                "nmcli",
                &[
                    "-t",
                    "-f",
                    "ACTIVE,SSID",
                    "device",
                    "wifi",
                    "list",
                    "--rescan",
                    "no",
                ],
            )
            .and_then(|o| devices::active_ssid(&o))
        });
        let mute = s.spawn(|| {
            out("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).and_then(|o| parse_mute(&o))
        });
        let btc = s.spawn(|| out("bluetoothctl", &["show"]));
        let eth = s.spawn(devices::ethernet);
        let radios = radios.join().unwrap_or_default();
        let wifi = wifi
            .join()
            .ok()
            .flatten()
            .or_else(|| parse_radio(&radios, "wlan"));
        // Radio débloquée ET adaptateur allumé côté BlueZ.
        // Une erreur de `bluetoothctl` (« No default controller ») veut dire éteint, pas allumé ;
        // seul l'outil absent laisse la radio décider.
        let btc = btc.join().ok().flatten();
        let bluetooth = parse_radio(&radios, "bluetooth").map(|unblocked| {
            unblocked && btc.is_none_or(|o| devices::parse_bt_powered(&o).unwrap_or(false))
        });
        let mut wifi_tile = tile("wifi", "Wi-Fi", wifi, "Activé", "Désactivé");
        // Allumé et déjà connecté : on montre le nom du réseau à la place de « Activé ».
        if let (Some(t), Some(ssid)) = (
            wifi_tile.as_mut().filter(|t| t.on),
            ssid.join().ok().flatten(),
        ) {
            t.sub = ssid.into();
        }
        let mute = mute.join().ok().flatten();
        // Ethernet et Wi-Fi forment une seule tuile « réseau » : avec un Wi-Fi, le câble s'ajoute au
        // texte seulement s'il est connecté. Sans Wi-Fi (PC fixe), une tuile Ethernet prend la
        // place, avec son interrupteur, tant qu'une interface filaire existe.
        let eth = eth.join().unwrap_or_default();
        if let Some(t) = wifi_tile.as_mut() {
            t.sub = devices::with_ethernet(t.sub.as_str(), &eth).into();
        }
        let eth_tile = devices::ethernet_summary(&eth)
            .filter(|_| wifi_tile.is_none())
            .map(|(on, sub)| Tile {
                id: "ethernet".into(),
                title: "Ethernet".into(),
                sub: sub.into(),
                on,
                list: false,
            });
        [
            wifi_tile,
            eth_tile,
            tile("bluetooth", "Bluetooth", bluetooth, "Activé", "Désactivé"),
            tile(
                "airplane",
                "Mode avion",
                parse_airplane(&radios),
                "Activé",
                "Désactivé",
            ),
            tile("mute", "Son coupé", mute, "Oui", "Non"),
        ]
        .into_iter()
        .flatten()
        .collect()
    })
}

/// Lit tout l'état dans un fil à part et le montre ensuite : le panneau s'affiche tout de suite.
pub(crate) fn refresh(w: slint::Weak<Panel>) {
    let w2 = w.clone();
    let gen = next_generation(&REFRESH_GEN);
    std::thread::spawn(move || {
        let tiles = read_state();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            // Une lecture lancée plus tard a déjà (ou va) tout remplacer : celle-ci est périmée.
            if gen != REFRESH_GEN.load(Ordering::SeqCst) {
                return;
            }
            ui.set_tiles(ModelRc::new(VecModel::from(tiles)));
        });
    });
    // Le volume part à part : il ne doit pas attendre le Wi-Fi ou le Bluetooth, plus lents.
    let w3 = w2.clone();
    std::thread::spawn(move || {
        let vol = read_volume();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w3.upgrade() else { return };
            if gen == REFRESH_GEN.load(Ordering::SeqCst) && !recently_touched() {
                ui.set_volume(vol.map_or(-1.0, |v| v as f32));
            }
        });
    });
    // La luminosité peut passer par `ddcutil` (plusieurs secondes sur un écran externe) : elle
    // arrive à part pour ne pas retarder le reste du panneau.
    // Écran externe : la dernière valeur connue s'affiche tout de suite, la vraie la corrige.
    if let (None, Some(v), Some(ui)) = (backlight_percent(), ddc::last(), w2.upgrade()) {
        if !recently_touched() {
            ui.set_brightness(v as f32);
        }
    }
    std::thread::spawn(move || {
        let br = read_brightness();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w2.upgrade() else { return };
            if gen == REFRESH_GEN.load(Ordering::SeqCst) && !recently_touched() {
                ui.set_brightness(br.map_or(-1.0, |v| v as f32));
            }
        });
    });
}

/// Numéro de la dernière lecture lancée : plusieurs lectures peuvent tourner en même temps et
/// finir dans un autre ordre que celui de leur lancement ; seule la dernière a le droit d'écrire.
pub(crate) static REFRESH_GEN: AtomicU64 = AtomicU64::new(0);
pub(crate) static LIST_GEN: AtomicU64 = AtomicU64::new(0);

pub(crate) fn next_generation(g: &AtomicU64) -> u64 {
    g.fetch_add(1, Ordering::SeqCst) + 1
}

/// Bascule une radio ; l'erreur dit pourquoi la commande a échoué.
pub(crate) fn toggle(id: &str, tiles: &[Tile]) -> Result<(), String> {
    let refused = |ok: bool| {
        ok.then_some(())
            .ok_or_else(|| "commande refusée par le système".to_string())
    };
    let on = tiles.iter().find(|t| t.id == id).is_some_and(|t| t.on);
    match id {
        "wifi" => {
            let v = if on { "off" } else { "on" };
            refused(
                run("nmcli", &["radio", "wifi", v])
                    || run("rfkill", &[if on { "block" } else { "unblock" }, "wlan"]),
            )
        }
        "bluetooth" => devices::set_bluetooth(!on),
        "ethernet" => devices::set_ethernet(!on),
        "airplane" => refused(run(
            "rfkill",
            &[if on { "unblock" } else { "block" }, "all"],
        )),
        "mute" => refused(run("pactl", &["set-sink-mute", "@DEFAULT_SINK@", "toggle"])),
        _ => Ok(()),
    }
}

/// Relit la liste en arrière-plan puis la montre si elle est toujours affichée.
pub(crate) fn load_devices(w: slint::Weak<Panel>, kind: String) {
    let gen = next_generation(&LIST_GEN);
    std::thread::spawn(move || {
        let rows = devices::scan(&kind);
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            if ui.get_list_kind().as_str() != kind || gen != LIST_GEN.load(Ordering::SeqCst) {
                return;
            }
            ui.set_list_note(if rows.is_empty() { "aucun" } else { "" }.into());
            let model: Vec<Dev> = rows
                .into_iter()
                .map(|r| Dev {
                    id: r.id.into(),
                    name: r.name.into(),
                    sub: r.sub.into(),
                    active: r.active,
                })
                .collect();
            ui.set_devices(ModelRc::new(VecModel::from(model)));
        });
    });
}
