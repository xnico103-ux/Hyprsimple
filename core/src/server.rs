//! Socket du gestionnaire central : widgets (Hello/Update/Bye) et requêtes de contrôle.
//! Un thread par connexion : un widget fautif ne bloque ni ne fait tomber les autres.
use crate::engine::Engine;
use protocols::config::is_name;
use protocols::{Message, Request, Response, Status, WidgetInfo, API_VERSION, MAX_LINE};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_WIDGETS: usize = 64;
/// Connexions simultanées au plus (widgets, réglages, abonnements) : au-delà, on refuse.
const MAX_CONNECTIONS: usize = 128;
/// Un client qui n'est pas un widget et se tait plus longtemps est déconnecté.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

/// Compte une connexion tant qu'elle est ouverte (décrémenté à la fermeture, même en cas de panique).
struct Slot;
impl Slot {
    fn take() -> Option<Slot> {
        let n = CONNECTIONS.fetch_add(1, Ordering::AcqRel);
        if n >= MAX_CONNECTIONS {
            CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
            None
        } else {
            Some(Slot)
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        CONNECTIONS.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Default)]
pub struct State {
    pub widgets: BTreeMap<String, WidgetInfo>,
    subs: BTreeMap<String, Vec<Subscriber>>,
    pub fullscreen: bool,
}

impl State {
    fn publish(&mut self, info: &WidgetInfo) {
        if let Some(v) = self.subs.get_mut(&info.name) {
            v.retain(|sub| sub.tx.send(info.clone()).is_ok());
        }
    }

    /// Retire les abonnés dont la connexion est fermée. Un widget qui change rarement (volume,
    /// batterie) n'écrit jamais : sans ce ménage, chaque redémarrage de la barre laisserait un
    /// fil bloqué et une connexion comptée, jusqu'à ce que le cœur refuse tout le monde.
    fn drop_closed(&mut self) {
        for v in self.subs.values_mut() {
            v.retain(|sub| !hung_up(&sub.peer));
        }
    }
}

/// Un abonnement `watch` : le canal vers son fil, et sa connexion pour savoir s'il est parti.
struct Subscriber {
    tx: Sender<WidgetInfo>,
    peer: UnixStream,
}

/// L'autre bout a-t-il fermé la connexion ? Ne lit rien et ne bloque pas.
fn hung_up(s: &UnixStream) -> bool {
    let mut p = libc::pollfd {
        fd: s.as_raw_fd(),
        events: 0,
        revents: 0,
    };
    // SAFETY: un seul descripteur, ouvert tant que `s` existe, et un délai nul.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    n > 0 && p.revents & (libc::POLLHUP | libc::POLLERR) != 0
}

pub type Shared = Arc<Mutex<State>>;

/// Lit une ligne d'au plus `MAX_LINE` octets. `Ok(None)` = fin de flux.
pub fn read_line(r: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut buf = Vec::new();
    let n = r
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_until(b'\n', &mut buf)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > MAX_LINE {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "ligne trop longue",
        ));
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "UTF-8 invalide"))
}

fn reply(s: &mut UnixStream, r: &Response) -> std::io::Result<()> {
    let mut line = serde_json::to_string(r).map_err(std::io::Error::other)?;
    line.push('\n');
    s.write_all(line.as_bytes())
}

fn status(engine: &Engine, st: &Shared) -> Status {
    let l = engine.load();
    let g = st.lock().unwrap_or_else(|e| e.into_inner());
    Status {
        api: API_VERSION,
        profile: l.core.profile,
        hyprland: engine.hypr_dir.is_some(),
        wallpaper_running: engine.wallpaper_running(),
        fullscreen: g.fullscreen,
        widgets: g.widgets.values().cloned().collect(),
    }
}

fn result(r: Result<(), String>) -> Response {
    match r {
        Ok(()) => Response::Ok,
        Err(message) => Response::Error { message },
    }
}

fn handle_request(
    req: Request,
    engine: &Engine,
    st: &Shared,
    s: &mut UnixStream,
) -> std::io::Result<()> {
    match req {
        Request::Status => reply(s, &Response::Status(status(engine, st))),
        Request::Reload => reply(s, &result(engine.reload_all().map(drop))),
        Request::SetProfile { name } => reply(s, &result(engine.set_profile(&name))),
        Request::Apply { component, toml } => reply(s, &result(engine.apply(&component, &toml))),
        Request::Rollback { component } => reply(s, &result(engine.rollback(&component))),
        Request::ListWidgets => {
            let widgets = st
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .widgets
                .values()
                .cloned()
                .collect();
            reply(s, &Response::Widgets { widgets })
        }
        Request::Watch { widget } => {
            if !is_name(&widget) {
                return reply(
                    s,
                    &Response::Error {
                        message: "nom de widget invalide".into(),
                    },
                );
            }
            let (tx, rx) = channel();
            let peer = s.try_clone()?;
            let current = {
                let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                // Les nouveaux abonnés arrivent quand la barre redémarre : moment du ménage.
                g.drop_closed();
                g.subs
                    .entry(widget.clone())
                    .or_default()
                    .push(Subscriber { tx, peer });
                g.widgets.get(&widget).cloned()
            };
            reply(
                s,
                &Response::Widget(current.unwrap_or(WidgetInfo {
                    name: widget,
                    ..Default::default()
                })),
            )?;
            // Bloque jusqu'à une mise à jour : zéro CPU entre deux changements.
            for info in rx {
                reply(s, &Response::Widget(info))?;
            }
            Ok(())
        }
    }
}

fn handle_conn(mut stream: UnixStream, engine: Arc<Engine>, st: Shared) {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let mut mine: Vec<String> = Vec::new();
    loop {
        // Les widgets peuvent se taire longtemps (rien à afficher) ; les autres clients non.
        let _ = stream.set_read_timeout(mine.is_empty().then_some(IDLE_TIMEOUT));
        let line = match read_line(&mut reader) {
            Ok(Some(l)) => l,
            Ok(None) => break,
            // Client muet : on libère le thread.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break
            }
            Err(e) => {
                eprintln!("connexion fermée: {e}");
                break;
            }
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Ok(msg) = serde_json::from_str::<Message>(&line) {
            let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
            match msg {
                Message::Hello { widget, api } => {
                    if !is_name(&widget)
                        || (g.widgets.len() >= MAX_WIDGETS && !g.widgets.contains_key(&widget))
                    {
                        eprintln!("widget refusé: {widget}");
                        break;
                    }
                    if api != 0 && api != API_VERSION {
                        eprintln!(
                            "widget {widget}: API {api} ≠ {API_VERSION}, tentative quand même"
                        );
                    }
                    let info = WidgetInfo {
                        name: widget.clone(),
                        ..Default::default()
                    };
                    g.widgets.insert(widget.clone(), info);
                    mine.push(widget);
                }
                Message::Update {
                    widget,
                    text,
                    class,
                } => {
                    // Un widget ne peut modifier que ceux qu'il a déclarés sur cette connexion.
                    if !mine.contains(&widget) {
                        eprintln!("update ignoré (pas de hello): {widget}");
                        continue;
                    }
                    let info = WidgetInfo {
                        name: widget.clone(),
                        text,
                        class,
                    };
                    g.widgets.insert(widget, info.clone());
                    g.publish(&info);
                }
                Message::Bye { widget } => {
                    if mine.contains(&widget) {
                        mine.retain(|w| *w != widget);
                        remove(&mut g, &widget);
                    }
                }
            }
            continue;
        }
        match serde_json::from_str::<Request>(&line) {
            Ok(req) => {
                if handle_request(req, &engine, &st, &mut stream).is_err() {
                    break;
                }
            }
            Err(e) => {
                if reply(
                    &mut stream,
                    &Response::Error {
                        message: format!("message invalide: {e}"),
                    },
                )
                .is_err()
                {
                    break;
                }
            }
        }
    }
    // Déconnexion = le widget disparaît, sans effet sur le reste.
    let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
    for w in mine {
        remove(&mut g, &w);
    }
}

fn remove(g: &mut State, name: &str) {
    if g.widgets.remove(name).is_some() {
        g.publish(&WidgetInfo {
            name: name.to_string(),
            ..Default::default()
        });
    }
}

/// Écoute sur `path`. Refuse de démarrer si un autre cœur répond déjà.
pub fn serve(path: &std::path::Path, engine: Arc<Engine>, st: Shared) -> std::io::Result<()> {
    if UnixStream::connect(path).is_ok() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AddrInUse,
            "un cœur tourne déjà",
        ));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    for stream in listener.incoming().flatten() {
        let Some(slot) = Slot::take() else {
            eprintln!("trop de connexions ({MAX_CONNECTIONS}), refusée");
            continue; // `stream` est fermé ici
        };
        let (e, s) = (engine.clone(), st.clone());
        std::thread::spawn(move || {
            let _slot = slot;
            handle_conn(stream, e, s);
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::Paths;
    use std::io::Cursor;

    #[test]
    fn long_lines_are_refused() {
        let big = vec![b'a'; MAX_LINE + 10];
        assert!(read_line(&mut Cursor::new(big)).is_err());
        assert_eq!(
            read_line(&mut Cursor::new(b"ok\n".to_vec()))
                .unwrap()
                .as_deref(),
            Some("ok\n")
        );
        assert_eq!(read_line(&mut Cursor::new(Vec::new())).unwrap(), None);
    }

    fn start(tag: &str) -> (std::path::PathBuf, Shared) {
        let d = std::env::temp_dir().join(format!("hs-srv-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let engine = Arc::new(Engine {
            paths: Paths::under(&d),
            hypr_dir: None,
            wallpaper_sock: d.join("w.sock"),
            restart_bar: false,
        });
        let st: Shared = Arc::default();
        let path = d.join("core.sock");
        let (p, s2) = (path.clone(), st.clone());
        std::thread::spawn(move || serve(&p, engine, s2).unwrap());
        for _ in 0..100 {
            if path.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        (path, st)
    }

    fn ask(path: &std::path::Path, line: &str) -> Response {
        let mut s = UnixStream::connect(path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(s, "{line}").unwrap();
        let l = read_line(&mut BufReader::new(s)).unwrap().unwrap();
        serde_json::from_str(&l).unwrap()
    }

    #[test]
    fn widget_lifecycle_and_watch() {
        let (path, st) = start("life");
        // Un observateur s'abonne avant que le widget existe.
        let mut w = UnixStream::connect(&path).unwrap();
        w.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        writeln!(w, r#"{{"type":"watch","widget":"clock"}}"#).unwrap();
        let mut wr = BufReader::new(w.try_clone().unwrap());
        let first: Response = serde_json::from_str(&read_line(&mut wr).unwrap().unwrap()).unwrap();
        assert_eq!(
            first,
            Response::Widget(WidgetInfo {
                name: "clock".into(),
                ..Default::default()
            })
        );

        let mut c = UnixStream::connect(&path).unwrap();
        writeln!(c, r#"{{"type":"hello","widget":"clock","api":1}}"#).unwrap();
        writeln!(c, r#"{{"type":"update","widget":"clock","text":"12:00"}}"#).unwrap();
        let got: Response = serde_json::from_str(&read_line(&mut wr).unwrap().unwrap()).unwrap();
        assert!(matches!(got, Response::Widget(i) if i.text == "12:00"));
        assert_eq!(st.lock().unwrap().widgets.len(), 1);

        // Usurpation : un autre client ne peut pas modifier le widget.
        let mut evil = UnixStream::connect(&path).unwrap();
        writeln!(
            evil,
            r#"{{"type":"update","widget":"clock","text":"pwned"}}"#
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(st.lock().unwrap().widgets["clock"].text, "12:00");

        // Déconnexion : le widget disparaît et l'observateur est prévenu.
        drop(c);
        let gone: Response = serde_json::from_str(&read_line(&mut wr).unwrap().unwrap()).unwrap();
        assert!(matches!(gone, Response::Widget(i) if i.text.is_empty()));
        assert!(st.lock().unwrap().widgets.is_empty());
    }

    #[test]
    fn closed_watchers_are_forgotten_even_if_the_widget_stays_quiet() {
        let (path, st) = start("gone");
        let watch = || {
            let mut w = UnixStream::connect(&path).unwrap();
            w.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            writeln!(w, r#"{{"type":"watch","widget":"volume"}}"#).unwrap();
            read_line(&mut BufReader::new(w.try_clone().unwrap())).unwrap();
            w
        };
        // Cinq barres successives : aucune mise à jour du widget entre-temps.
        for _ in 0..5 {
            drop(watch());
        }
        let _last = watch();
        assert_eq!(st.lock().unwrap().subs["volume"].len(), 1);
    }

    #[test]
    fn rollback_goes_back_and_forth() {
        let (path, _) = start("undo");
        let apply = |n: u32| {
            let req = format!(r#"{{"type":"apply","component":"theme","toml":"rounding = {n}"}}"#);
            assert_eq!(ask(&path, &req), Response::Ok);
        };
        let undo = || ask(&path, r#"{"type":"rollback","component":"theme"}"#);
        let file = path.with_file_name("hyprsimple").join("theme.toml");
        let read = || std::fs::read_to_string(&file).unwrap();
        apply(5);
        assert!(matches!(undo(), Response::Error { .. }));
        apply(7);
        assert_eq!(undo(), Response::Ok);
        assert_eq!(read(), "rounding = 5");
        assert_eq!(undo(), Response::Ok);
        assert_eq!(read(), "rounding = 7");
    }

    #[test]
    fn requests_and_garbage() {
        let (path, _) = start("req");
        assert!(
            matches!(ask(&path, r#"{"type":"status"}"#), Response::Status(s) if s.api == API_VERSION)
        );
        assert!(matches!(
            ask(&path, "n'importe quoi"),
            Response::Error { .. }
        ));
        assert_eq!(
            ask(
                &path,
                r#"{"type":"apply","component":"theme","toml":"rounding = 5"}"#
            ),
            Response::Ok
        );
        assert!(matches!(
            ask(&path, r#"{"type":"apply","component":"theme","toml":"rounding = 500"}"#),
            Response::Error { message } if message.starts_with("invalide")
        ));
    }

    #[test]
    fn connection_slots_are_capped_and_released() {
        let before = CONNECTIONS.load(Ordering::Acquire);
        let mut held = Vec::new();
        while let Some(s) = Slot::take() {
            held.push(s);
        }
        assert_eq!(CONNECTIONS.load(Ordering::Acquire), before + held.len());
        assert!(Slot::take().is_none());
        drop(held);
        assert_eq!(CONNECTIONS.load(Ordering::Acquire), before);
    }
}
