//! Commandes reçues du cœur ou des signaux : pause, reprise, rechargement, arrêt.
use super::{load_cfg, App};
use crate::players::User;
use protocols::WallpaperCmd;
use std::time::Instant;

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
