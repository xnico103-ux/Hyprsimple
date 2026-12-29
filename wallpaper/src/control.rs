//! Socket de commande : le gestionnaire central envoie des `WallpaperCmd` (JSON, une par ligne).
//! Un thread bloqué dans `accept` : zéro CPU au repos, ne touche jamais au rendu.
use protocols::{WallpaperCmd, MAX_LINE};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

/// Ce que la boucle principale reçoit : une commande, ou une question avec où répondre.
pub enum Msg {
    Cmd(WallpaperCmd),
    Status(UnixStream),
}

pub fn parse_cmd(line: &str) -> Result<WallpaperCmd, String> {
    serde_json::from_str(line.trim()).map_err(|e| e.to_string())
}

/// Lit une ligne d'au plus `MAX_LINE` octets ; `Ok(None)` en fin de flux.
fn read_line_limited<R: BufRead>(r: &mut R, buf: &mut String) -> Result<Option<()>, String> {
    buf.clear();
    let n = r
        .by_ref()
        .take(MAX_LINE as u64 + 1)
        .read_line(buf)
        .map_err(|e| e.to_string())?;
    if n == 0 {
        return Ok(None);
    }
    if n > MAX_LINE {
        return Err("ligne trop longue".into());
    }
    Ok(Some(()))
}

fn serve(stream: UnixStream, tx: &Sender<Msg>) {
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    loop {
        match read_line_limited(&mut r, &mut line) {
            Ok(Some(())) => match parse_cmd(&line) {
                Ok(cmd) => {
                    let msg = match cmd {
                        WallpaperCmd::Status => match r.get_ref().try_clone() {
                            Ok(reply) => Msg::Status(reply),
                            Err(e) => {
                                eprintln!("état non transmis: {e}");
                                continue;
                            }
                        },
                        cmd => Msg::Cmd(cmd),
                    };
                    if tx.send(msg).is_err() {
                        return;
                    }
                }
                Err(e) => eprintln!("commande ignorée: {e}"),
            },
            Ok(None) => return,
            Err(e) => {
                eprintln!("connexion de contrôle fermée: {e}");
                return;
            }
        }
    }
}

/// Démarre l'écoute. Échoue si un autre moteur répond déjà sur ce socket.
pub fn spawn(path: &Path, tx: Sender<Msg>) -> Result<(), String> {
    protocols::ensure_runtime_dir().map_err(|e| e.to_string())?;
    if UnixStream::connect(path).is_ok() {
        return Err(format!(
            "un moteur de fond d'écran tourne déjà ({})",
            path.display()
        ));
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path).map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || serve(stream, &tx));
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_known_commands() {
        assert_eq!(parse_cmd(r#"{"type":"pause"}"#), Ok(WallpaperCmd::Pause));
        assert_eq!(
            parse_cmd("{\"type\":\"resume\"}\n"),
            Ok(WallpaperCmd::Resume)
        );
        assert_eq!(parse_cmd(r#"{"type":"reload"}"#), Ok(WallpaperCmd::Reload));
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_cmd("pause").is_err());
        assert!(parse_cmd(r#"{"type":"explode"}"#).is_err());
    }

    #[test]
    fn oversized_line_is_refused() {
        let big = "x".repeat(MAX_LINE + 10);
        let mut r = Cursor::new(big.into_bytes());
        assert!(read_line_limited(&mut r, &mut String::new()).is_err());
    }

    #[test]
    fn reads_lines_then_eof() {
        let mut r = Cursor::new(b"a\nb\n".to_vec());
        let mut s = String::new();
        assert_eq!(read_line_limited(&mut r, &mut s), Ok(Some(())));
        assert_eq!(s, "a\n");
        assert_eq!(read_line_limited(&mut r, &mut s), Ok(Some(())));
        assert_eq!(read_line_limited(&mut r, &mut s), Ok(None));
    }
}
