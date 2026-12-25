//! Panneau rapide (Wi-Fi, Bluetooth, volume, luminosité) et menu de session.
//! Fenêtre Slint habillée par le thème : la forme (tuiles rondes, contours, sobre) vient du style
//! de widgets du thème. Pas de processus de fond : elle lit l'état à l'ouverture et s'arrête à la
//! fermeture. `hyprsimple-panel lock|logout|suspend|reboot|poweroff` exécute directement l'action.
use hyprsimple_panel::devices;
use hyprsimple_panel::*;
mod layer;
use protocols::config::{Component, PanelStyle, ThemeCfg};
use slint::{Color, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Instant (en ms depuis le lancement) du dernier réglage fait par l'utilisateur dans le panneau :
/// pendant ce court délai, les relevés externes n'écrasent pas le curseur qu'il est en train de tenir.
static LAST_SET: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}
fn touched() {
    LAST_SET.store(now_ms(), Ordering::Relaxed);
}
fn recently_touched() -> bool {
    touched_within(600)
}
fn touched_within(ms: u64) -> bool {
    let t = LAST_SET.load(Ordering::Relaxed);
    t != 0 && now_ms().saturating_sub(t) < ms
}

slint::include_modules!();

fn color(s: &str) -> Color {
    let h = s.trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    Color::from_rgb_u8(p(0), p(2), p(4))
}

fn skin(t: &ThemeCfg) -> Skin {
    Skin {
        bg: color(&t.background),
        surface: color(&t.surface),
        text: color(&t.foreground),
        muted: color(&t.muted),
        accent: color(&t.accent),
        warn: color(&t.warn),
        danger: color(&t.danger),
        line: color(&t.border_inactive),
        radius: t.rounding.min(16) as f32,
        font: SharedString::from(t.font.as_str()),
        font_mono: SharedString::from(t.font_mono.as_str()),
        style: match t.panel_look() {
            PanelStyle::Pill => 0,
            PanelStyle::Outline => 1,
            PanelStyle::Plain | PanelStyle::Auto => 2,
            PanelStyle::Metro => 3,
            PanelStyle::Keys => 4,
            PanelStyle::Cassette => 5,
            PanelStyle::Glass => 6,
            PanelStyle::Hud => 7,
        },
    }
}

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

fn read_volume() -> Option<u32> {
    out("pactl", &["get-sink-volume", "@DEFAULT_SINK@"])
        .and_then(|o| parse_volume(&o))
        .map(|v| v.min(100))
}

/// Lit tout l'état dans un fil à part et le montre ensuite : le panneau s'affiche tout de suite.
fn refresh(w: slint::Weak<Panel>) {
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
static REFRESH_GEN: AtomicU64 = AtomicU64::new(0);
static LIST_GEN: AtomicU64 = AtomicU64::new(0);

fn next_generation(g: &AtomicU64) -> u64 {
    g.fetch_add(1, Ordering::SeqCst) + 1
}

/// Bascule une radio ; l'erreur dit pourquoi la commande a échoué.
fn toggle(id: &str, tiles: &[Tile]) -> Result<(), String> {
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
fn load_devices(w: slint::Weak<Panel>, kind: String) {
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

/// Fil qui exécute `f` avec la dernière valeur reçue (les valeurs intermédiaires sont ignorées).
fn latest_value_worker(f: impl Fn(u32) + Send + 'static) -> std::sync::mpsc::Sender<u32> {
    let (tx, rx) = std::sync::mpsc::channel::<u32>();
    std::thread::spawn(move || {
        while let Ok(mut v) = rx.recv() {
            while let Ok(n) = rx.try_recv() {
                v = n;
            }
            f(v);
        }
    });
    tx
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("usage: hyprsimple-panel [lock|suspend|logout|reboot|poweroff]");
        println!("  sans argument : ouvre le panneau rapide et le menu de session");
        return;
    }
    if let Some(a) = args.first() {
        if let Err(e) = run_session(a) {
            eprintln!("hyprsimple-panel: {e}");
            std::process::exit(1);
        }
        return;
    }
    let _lock = match protocols::single_instance("panel") {
        Ok(Some(l)) => Some(l),
        Ok(None) => return,
        Err(_) => None,
    };
    let theme = ThemeCfg::load().unwrap_or_default();
    let bar = protocols::config::BarCfg::load().unwrap_or_default();
    let shared = layer::install(placement(&bar, theme.bar_margin)).unwrap_or_else(|e| {
        eprintln!("hyprsimple-panel: {e}");
        std::process::exit(1);
    });
    let ui = Panel::new().unwrap_or_else(|e| {
        eprintln!("hyprsimple-panel: {e}");
        std::process::exit(1);
    });
    {
        let w = ui.as_weak();
        shared.set_size_fn(move || {
            w.upgrade()
                .map_or((400.0, 300.0), |u| (u.get_want_w(), u.get_want_h()))
        });
    }
    ui.set_skin(skin(&theme));
    // Raccourcis d'applications d'abord, puis actions de session (les destructrices en dernier).
    let acts = LAUNCH
        .iter()
        .map(|(id, title, _)| Act {
            id: (*id).into(),
            title: (*title).into(),
            danger: false,
        })
        .chain(SESSION.iter().map(|(id, title, danger)| Act {
            id: (*id).into(),
            title: (*title).into(),
            danger: *danger,
        }))
        .collect::<Vec<_>>();
    ui.set_acts(ModelRc::new(VecModel::from(acts)));
    refresh(ui.as_weak());

    let w = ui.as_weak();
    ui.on_toggle(move |id| {
        let Some(ui) = w.upgrade() else { return };
        let tiles: Vec<Tile> = ui.get_tiles().iter().collect();
        // Retour visuel immédiat ; l'état réel est relu une fois la commande terminée.
        let model = ui.get_tiles();
        for i in 0..model.row_count() {
            if let Some(mut t) = model.row_data(i).filter(|t| t.id == id) {
                t.on = !t.on;
                t.list = t.on && matches!(id.as_str(), "wifi" | "bluetooth");
                t.sub = match (id.as_str(), t.on) {
                    ("ethernet", true) => "Connexion…",
                    ("ethernet", false) => "Déconnexion…",
                    (_, true) => "Activé",
                    (_, false) => "Désactivé",
                }
                .into();
                model.set_row_data(i, t);
            }
        }
        // Une radio éteinte n'a plus de liste à montrer.
        if ui.get_list_kind() == id {
            ui.set_list_kind("".into());
            ui.set_pw_ssid("".into());
        }
        // Toute lecture déjà en cours date d'avant ce clic : son résultat annulerait l'effet.
        next_generation(&REFRESH_GEN);
        let w = ui.as_weak();
        let id = id.to_string();
        std::thread::spawn(move || {
            let r = toggle(&id, &tiles);
            let _ = slint::invoke_from_event_loop({
                let w = w.clone();
                move || {
                    if let (Err(e), Some(ui)) = (r, w.upgrade()) {
                        ui.set_message(e.into());
                    }
                }
            });
            refresh(w);
        });
    });
    // Le curseur suit la souris tout de suite (propriété mise à jour ici) ; la commande système
    // part dans un fil à part, sans bloquer l'interface, et seule la dernière valeur compte.
    let vol_tx = latest_value_worker(|v| {
        run(
            "pactl",
            &["set-sink-volume", "@DEFAULT_SINK@", &format!("{v}%")],
        );
    });
    let w = ui.as_weak();
    ui.on_set_volume(move |v| {
        touched();
        let v = v.round().clamp(0.0, 100.0);
        if let Some(ui) = w.upgrade() {
            ui.set_volume(v);
        }
        let _ = vol_tx.send(v as u32);
    });
    let br_tx = latest_value_worker(|v| {
        set_brightness(v);
    });
    let w = ui.as_weak();
    ui.on_set_brightness(move |v| {
        touched();
        let v = v.round().clamp(0.0, 100.0);
        if let Some(ui) = w.upgrade() {
            ui.set_brightness(v);
        }
        let _ = br_tx.send(v as u32);
    });
    // Liste des réseaux / appareils : lecture et connexion dans un fil à part (nmcli et
    // bluetoothctl peuvent mettre plusieurs secondes), résultat rapporté à l'interface.
    let w = ui.as_weak();
    ui.on_expand(move |kind| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_pw_ssid("".into());
        if ui.get_list_kind() == kind {
            ui.set_list_kind("".into());
            return;
        }
        ui.set_devices(ModelRc::new(VecModel::from(Vec::<Dev>::new())));
        ui.set_list_note("recherche…".into());
        ui.set_list_kind(kind.clone());
        load_devices(w.clone(), kind.to_string());
        if kind == "bluetooth" {
            // Recherche d'appareils proches pendant quelques secondes, puis liste complète.
            let (w, kind) = (w.clone(), kind.to_string());
            std::thread::spawn(move || {
                devices::discover();
                let _ = slint::invoke_from_event_loop(move || load_devices(w, kind));
            });
        }
    });
    let w = ui.as_weak();
    ui.on_connect(move |kind, id, active| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_message("".into());
        // Cliquer un autre réseau abandonne la demande de mot de passe du précédent.
        ui.set_pw_ssid("".into());
        ui.set_list_note(
            if active {
                "déconnexion…"
            } else {
                "connexion…"
            }
            .into(),
        );
        let (w, kind, id) = (w.clone(), kind.to_string(), id.to_string());
        std::thread::spawn(move || {
            let r = devices::connect(&kind, &id, active);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                match r {
                    Err(devices::Failure::Password) => {
                        ui.set_list_note("".into());
                        ui.set_pw_ssid(id.clone().into());
                    }
                    Err(devices::Failure::Other(e)) => ui.set_message(e.into()),
                    Ok(()) => {}
                }
                load_devices(ui.as_weak(), kind);
            });
        });
    });
    let w = ui.as_weak();
    ui.on_submit_password(move |ssid, password| {
        let Some(ui) = w.upgrade() else { return };
        ui.set_pw_ssid("".into());
        ui.set_list_note("connexion…".into());
        let (w, ssid, password) = (w.clone(), ssid.to_string(), password.to_string());
        std::thread::spawn(move || {
            let r = devices::connect_wifi_password(&ssid, &password);
            let _ = slint::invoke_from_event_loop(move || {
                let Some(ui) = w.upgrade() else { return };
                if let Err(e) = r {
                    ui.set_message(e.into());
                    ui.set_pw_ssid(ssid.into());
                }
                load_devices(ui.as_weak(), "wifi".into());
            });
        });
    });
    // Une action destructrice demande une seconde pression ; toute autre action l'annule.
    let armed = Rc::new(RefCell::new(String::new()));
    let w = ui.as_weak();
    ui.on_act(move |id| {
        let Some(ui) = w.upgrade() else { return };
        if LAUNCH.iter().any(|l| l.0 == id.as_str()) {
            armed.borrow_mut().clear();
            match launch(&id) {
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(e) => ui.set_message(e.into()),
            }
            return;
        }
        let danger = SESSION.iter().any(|s| s.0 == id.as_str() && s.2);
        let mut a = armed.borrow_mut();
        if danger && *a != id.as_str() {
            *a = id.to_string();
            ui.set_armed(id);
            return;
        }
        a.clear();
        ui.set_armed("".into());
        match run_session(&id) {
            Ok(()) => {
                let _ = slint::quit_event_loop();
            }
            Err(e) => ui.set_message(e.into()),
        }
    });
    // Suivi en direct (seulement tant que le panneau est ouvert) : la luminosité est relue dans
    // sysfs chaque seconde, sans processus ; le volume suit les événements de l'audio.
    let timer = slint::Timer::default();
    if backlight_percent().is_some() {
        let w = ui.as_weak();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                let (Some(ui), Some(b)) = (w.upgrade(), backlight_percent()) else {
                    return;
                };
                if !recently_touched() && (ui.get_brightness() - b as f32).abs() >= 1.0 {
                    ui.set_brightness(b as f32);
                }
            },
        );
    }
    // Filet de sécurité tant que le panneau est ouvert : relecture toutes les 2 s du volume (si
    // `pactl subscribe` rate un événement) et de la luminosité d'un écran externe (DDC/CI, pas de
    // sysfs à surveiller). Un fil léger, arrêté avec le panneau ; rien ne tourne une fois fermé.
    {
        let w = ui.as_weak();
        let hw_backlight = backlight_percent().is_some();
        std::thread::spawn(move || {
            let mut tick = 0u32;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                tick += 1;
                let vol = read_volume();
                // Écran externe : relu toutes les 4 s (réglage fait avec ses boutons), bus déjà connu.
                let br = if hw_backlight || !tick.is_multiple_of(2) {
                    None
                } else {
                    read_brightness()
                };
                let w = w.clone();
                if slint::invoke_from_event_loop(move || {
                    let Some(ui) = w.upgrade() else { return };
                    if recently_touched() {
                        return;
                    }
                    if let Some(v) = vol.map(|v| v as f32) {
                        if (ui.get_volume() - v).abs() >= 1.0 {
                            ui.set_volume(v);
                        }
                    }
                    // Un écran DDC/CI met ~1 s à appliquer un réglage : on lui laisse le temps.
                    if let Some(b) = br.map(|b| b as f32).filter(|_| !touched_within(2500)) {
                        if (ui.get_brightness() - b).abs() >= 1.0 {
                            ui.set_brightness(b);
                        }
                    }
                })
                .is_err()
                {
                    break;
                }
            }
        });
    }
    let w = ui.as_weak();
    watch_sink(move || {
        let vol = read_volume();
        let mute = out("pactl", &["get-sink-mute", "@DEFAULT_SINK@"]).and_then(|o| parse_mute(&o));
        let w = w.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = w.upgrade() else { return };
            if let Some(v) = vol {
                if !recently_touched() {
                    ui.set_volume(v as f32);
                }
            }
            if let Some(m) = mute {
                let tiles = ui.get_tiles();
                for i in 0..tiles.row_count() {
                    if let Some(mut t) = tiles.row_data(i).filter(|t| t.id == "mute") {
                        t.on = m;
                        t.sub = (if m { "Oui" } else { "Non" }).into();
                        tiles.set_row_data(i, t);
                    }
                }
            }
        });
    });
    ui.on_dismiss(|| {
        let _ = slint::quit_event_loop();
    });
    if let Err(e) = ui.run() {
        eprintln!("hyprsimple-panel: {e}");
    }
}
