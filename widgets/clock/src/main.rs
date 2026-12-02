//! Widget d'exemple : envoie l'heure (UTC) au cœur chaque minute.
use protocols::{socket_path, Message};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn send(s: &mut UnixStream, m: &Message) -> std::io::Result<()> {
    writeln!(s, "{}", serde_json::to_string(m).unwrap())
}

fn main() -> std::io::Result<()> {
    let mut s = UnixStream::connect(socket_path())?;
    send(
        &mut s,
        &Message::Hello {
            widget: "clock".into(),
        },
    )?;
    loop {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let text = format!("{:02}:{:02} UTC", secs / 3600 % 24, secs / 60 % 60);
        send(
            &mut s,
            &Message::Update {
                widget: "clock".into(),
                text,
            },
        )?;
        // Dort jusqu'à la minute suivante.
        std::thread::sleep(Duration::from_secs(60 - secs % 60));
    }
}
