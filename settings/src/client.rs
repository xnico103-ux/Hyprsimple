//! Client du gestionnaire central : une requête JSON par connexion. Une consultation abandonne
//! après 2 s ; une modification attend que le cœur ait fini (rechargement, redémarrage de la barre).
use protocols::{Request, Response, WallpaperCmd, WallpaperStatus, MAX_LINE};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, PartialEq)]
pub enum ClientError {
    /// Connexion impossible : le cœur n'est pas lancé (le repli disque est permis).
    Unreachable(String),
    /// Connecté mais l'échange a échoué : on ne sait pas si la requête a été prise en compte.
    Failed(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Unreachable(e) | ClientError::Failed(e) => f.write_str(e),
        }
    }
}

const QUICK: Duration = Duration::from_secs(2);

/// Appliquer un réglage redémarre des services (jusqu'à 15 s chacun) : abandonner plus tôt
/// afficherait « non appliqué » alors que le cœur est en train de l'appliquer.
fn reply_timeout(req: &Request) -> Duration {
    match req {
        Request::Status | Request::ListWidgets | Request::Watch { .. } => QUICK,
        Request::Reload
        | Request::SetProfile { .. }
        | Request::Apply { .. }
        | Request::Rollback { .. } => Duration::from_secs(60),
    }
}

pub fn request_at(sock: &Path, req: &Request) -> Result<Response, ClientError> {
    let mut s = UnixStream::connect(sock).map_err(|e| ClientError::Unreachable(e.to_string()))?;
    let failed = |e: std::io::Error| ClientError::Failed(e.to_string());
    s.set_read_timeout(Some(reply_timeout(req)))
        .map_err(failed)?;
    s.set_write_timeout(Some(QUICK)).map_err(failed)?;
    let mut line = serde_json::to_string(req).map_err(|e| ClientError::Failed(e.to_string()))?;
    line.push('\n');
    s.write_all(line.as_bytes()).map_err(failed)?;
    let mut answer = String::new();
    // Réponse bornée : un cœur fou ne doit pas remplir la mémoire.
    BufReader::new(s.take(MAX_LINE as u64 * 4))
        .read_line(&mut answer)
        .map_err(failed)?;
    serde_json::from_str(answer.trim())
        .map_err(|e| ClientError::Failed(format!("réponse illisible: {e}")))
}

/// Ce que le moteur de fond d'écran affiche ; `None` s'il n'est pas lancé ou ne répond pas.
pub fn wallpaper_status_at(sock: &Path) -> Option<WallpaperStatus> {
    let mut s = UnixStream::connect(sock).ok()?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    s.set_write_timeout(Some(QUICK)).ok()?;
    let mut line = serde_json::to_string(&WallpaperCmd::Status).ok()?;
    line.push('\n');
    s.write_all(line.as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(s.take(MAX_LINE as u64 * 4))
        .read_line(&mut answer)
        .ok()?;
    serde_json::from_str(answer.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocols::Status;
    use std::os::unix::net::UnixListener;

    #[test]
    fn changes_wait_longer_than_queries() {
        let apply = Request::Apply {
            component: "bar".into(),
            toml: String::new(),
        };
        assert!(reply_timeout(&apply) > Duration::from_secs(30));
        assert_eq!(reply_timeout(&Request::Status), QUICK);
    }

    fn sock(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("hs-cl-{tag}-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    fn serve(p: &Path, answer: &'static str) -> std::thread::JoinHandle<String> {
        let l = UnixListener::bind(p).unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut got = String::new();
            BufReader::new(s.try_clone().unwrap())
                .read_line(&mut got)
                .unwrap();
            s.write_all(answer.as_bytes()).unwrap();
            got
        })
    }

    #[test]
    fn roundtrip() {
        let p = sock("ok");
        let t = serve(&p, "{\"type\":\"status\",\"api\":1,\"profile\":\"x\",\"hyprland\":true,\"wallpaper_running\":false,\"fullscreen\":false,\"widgets\":[]}\n");
        let r = request_at(&p, &Request::Status).unwrap();
        assert!(matches!(
            r,
            Response::Status(Status {
                api: 1,
                hyprland: true,
                ..
            })
        ));
        assert_eq!(t.join().unwrap().trim(), r#"{"type":"status"}"#);
    }

    #[test]
    fn missing_socket_is_unreachable() {
        let e = request_at(&sock("none"), &Request::Reload).unwrap_err();
        assert!(matches!(e, ClientError::Unreachable(_)));
    }

    #[test]
    fn garbage_answer_is_failed_not_unreachable() {
        let p = sock("bad");
        let t = serve(&p, "pas du json\n");
        assert!(matches!(
            request_at(&p, &Request::Reload),
            Err(ClientError::Failed(_))
        ));
        t.join().unwrap();
    }

    #[test]
    fn silent_core_times_out() {
        let p = sock("slow");
        let l = UnixListener::bind(&p).unwrap();
        let t = std::thread::spawn(move || {
            let (_s, _) = l.accept().unwrap();
            std::thread::sleep(Duration::from_millis(2500));
        });
        let start = std::time::Instant::now();
        assert!(matches!(
            request_at(&p, &Request::Status),
            Err(ClientError::Failed(_))
        ));
        assert!(start.elapsed() < Duration::from_millis(2400));
        t.join().unwrap();
    }
}
