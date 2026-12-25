//! Widget d'exemple : envoie l'heure locale au cœur, une fois par minute.
//! Il dort jusqu'à la prochaine minute (aucun rafraîchissement inutile) et se
//! reconnecte tout seul si le cœur redémarre.
use chrono::{Local, Timelike};
use protocols::widget::{self, Link};
use std::time::Duration;

const NAME: &str = "clock";

fn session(link: &mut Link) -> std::io::Result<()> {
    loop {
        let now = Local::now();
        link.update(now.format("%H:%M").to_string(), None)?;
        std::thread::sleep(Duration::from_secs(60 - u64::from(now.second())));
    }
}

fn main() {
    widget::run(NAME, session);
}
