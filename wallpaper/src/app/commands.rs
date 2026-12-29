//! Commandes reçues du cœur ou des signaux : pause, reprise, rechargement, arrêt.
use super::{load_cfg, App};
use crate::players::User;
use protocols::{ScreenMedia, WallpaperCmd, WallpaperStatus};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

impl App {
    pub(crate) fn command(&mut self, cmd: WallpaperCmd) {
        match cmd {
            WallpaperCmd::Pause => self.set_paused(true),
            WallpaperCmd::Resume => self.set_paused(false),
            WallpaperCmd::PauseOutput { output } => self.set_output_paused(&output, true),
            WallpaperCmd::ResumeOutput { output } => self.set_output_paused(&output, false),
            WallpaperCmd::Quit => {
                eprintln!("arrêt demandé");
                self.stop.stop();
            }
            WallpaperCmd::Reload => self.reload(),
            // Demande une réponse : `control` la remet avec sa connexion (voir `report`).
            WallpaperCmd::Status => {}
        }
    }

    /// Répond à `WallpaperCmd::Status` : ce que chaque écran affiche.
    pub(crate) fn report(&self, mut to: UnixStream) {
        let screens = self
            .screens
            .iter()
            .filter_map(|s| {
                let (path, readable, media) = self.players.describe(s.player?)?;
                Some(ScreenMedia {
                    output: self.output_name(&s.output),
                    path: path.into(),
                    readable,
                    media,
                })
            })
            .collect();
        let sent = serde_json::to_string(&WallpaperStatus { screens })
            .map_err(std::io::Error::from)
            .and_then(|line| {
                // Un demandeur qui ne lit pas ne doit pas bloquer le rendu.
                to.set_write_timeout(Some(Duration::from_millis(100)))?;
                writeln!(to, "{line}")
            });
        if let Err(e) = sent {
            eprintln!("état non transmis: {e}");
        }
    }

    fn reload(&mut self) {
        if self.cli_path.is_some() {
            return eprintln!("reload ignoré : chemin imposé en argument");
        }
        self.cfg = load_cfg(&self.cli_path);
        self.players.retire_failed();
        for s in &mut self.screens {
            s.reassign = true;
            s.dirty = true;
            s.no_direct = false;
        }
        eprintln!("configuration rechargée");
        self.tick();
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        eprintln!("{}", if paused { "pause" } else { "reprise" });
        self.sync_players();
        self.tick();
    }

    fn set_output_paused(&mut self, output: &str, paused: bool) {
        let names: Vec<String> = self
            .screens
            .iter()
            .map(|s| self.output_name(&s.output))
            .collect();
        let mut found = false;
        for (s, n) in self.screens.iter_mut().zip(names) {
            if n == output {
                s.hold = paused;
                found = true;
            }
        }
        if !found {
            return eprintln!("écran inconnu : {output}");
        }
        eprintln!("{} ({output})", if paused { "pause" } else { "reprise" });
        self.sync_players();
        self.tick();
    }

    /// Répercute pauses (globale ou par écran), cadences et tailles d'écran sur les contenus.
    pub(super) fn sync_players(&mut self) {
        let (global, screens) = (self.paused, &self.screens);
        self.players.sync(Instant::now(), |id| {
            screens
                .iter()
                .filter(move |s| s.player == Some(id))
                .map(move |s| User {
                    paused: global || s.hold,
                    fps: s.fps,
                    size: s.native,
                })
        });
    }
}
