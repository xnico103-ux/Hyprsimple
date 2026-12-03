//! Widget d'exemple : envoie l'heure locale au cœur, une fois par minute.
//! Il dort jusqu'à la prochaine minute (aucun rafraîchissement inutile) et se
//! reconnecte tout seul si le cœur redémarre.
use chrono::{Local, Timelike};
use protocols::{socket_path, Message, API_VERSION};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

const NAME: &str = "clock";

fn send(s: &mut UnixStream, m: &Message) -> std::io::Result<()> {
    let mut line = serde_json::to_string(m).map_err(std::io::Error::other)?;
    line.push('\n');
    s.write_all(line.as_bytes())
}

fn session() -> std::io::Result<()> {
    let mut s = UnixStream::connect(socket_path())?;
    send(
        &mut s,
        &Message::Hello {
            widget: NAME.into(),
            api: API_VERSION,
        },
    )?;
    loop {
        let now = Local::now();
        send(
            &mut s,
            &Message::Update {
                widget: NAME.into(),
                text: now.format("%H:%M").to_string(),
                class: None,
            },
        )?;
        std::thread::sleep(Duration::from_secs(60 - u64::from(now.second())));
    }
}

fn main() {
    // Un seul exemplaire : si le cœur redémarre, il ne doit pas créer de doublon.
    let _lock = match protocols::single_instance("widget-clock") {
        Ok(Some(l)) => Some(l),
        Ok(None) => {
            eprintln!("clock: déjà lancé, je quitte");
            return;
        }
        Err(e) => {
            eprintln!("clock: verrou impossible ({e}), je continue sans");
            None
        }
    };
    loop {
        if let Err(e) = session() {
            eprintln!("clock: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
