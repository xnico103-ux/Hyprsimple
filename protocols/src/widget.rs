//! Ce que tout widget de la barre fait pareil : instance unique, connexion au cœur,
//! présentation, reconnexion. Un widget n'écrit plus que sa mesure.
use crate::{socket_path, Message, API_VERSION};
use std::io::{self, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Connexion au cœur, au nom d'un widget.
pub struct Link {
    name: String,
    socket: UnixStream,
}

impl Link {
    fn open(name: &str) -> io::Result<Link> {
        let mut link = Link {
            name: name.into(),
            socket: UnixStream::connect(socket_path())?,
        };
        link.send(&Message::Hello {
            widget: name.into(),
            api: API_VERSION,
        })?;
        Ok(link)
    }

    fn send(&mut self, m: &Message) -> io::Result<()> {
        let mut line = serde_json::to_string(m).map_err(io::Error::other)?;
        line.push('\n');
        self.socket.write_all(line.as_bytes())
    }

    /// Nouveau texte à afficher, avec sa classe CSS éventuelle (`urgent`, `muted`).
    pub fn update(&mut self, text: String, class: Option<String>) -> io::Result<()> {
        let widget = self.name.clone();
        self.send(&Message::Update {
            widget,
            text,
            class,
        })
    }
}

/// Boucle d'un widget : `session` tourne tant que le cœur répond, puis on se reconnecte.
/// Un seul exemplaire par nom (un cœur qui redémarre ne doit pas créer de doublon).
pub fn run(name: &str, mut session: impl FnMut(&mut Link) -> io::Result<()>) {
    let _lock = match crate::single_instance(&format!("widget-{name}")) {
        Ok(Some(l)) => Some(l),
        Ok(None) => {
            eprintln!("{name}: déjà lancé, je quitte");
            return;
        }
        Err(e) => {
            eprintln!("{name}: verrou impossible ({e}), je continue sans");
            None
        }
    };
    loop {
        if let Err(e) = Link::open(name).and_then(|mut l| session(&mut l)) {
            eprintln!("{name}: {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}
