//! Accès au socket de commandes de Hyprland.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

fn connect() -> Option<UnixStream> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let signature = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    if signature.is_empty() || signature.contains('/') {
        return None;
    }
    let s = UnixStream::connect(runtime.join("hypr").join(signature).join(".socket.sock")).ok()?;
    let timeout = Some(Duration::from_secs(1));
    s.set_read_timeout(timeout).ok()?;
    s.set_write_timeout(timeout).ok()?;
    Some(s)
}

pub fn running() -> bool {
    connect().is_some()
}

/// Commande `notify <icône> <durée ms> <couleur> <texte>` ; couleur 0 = celle de l'icône.
pub fn show(message: &str, shown: Duration, critical: bool) {
    let icon = if critical { 0 } else { 1 }; // avertissement ou information
    let command = format!("notify {icon} {} 0 {message}", shown.as_millis());
    if let Some(mut s) = connect() {
        if s.write_all(command.as_bytes()).is_ok() {
            let _ = s.read_to_end(&mut Vec::new());
        }
    }
}
