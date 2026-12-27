//! Attribution des contenus aux écrans, selon la configuration.
use super::{surface::Graphics, App};
use crate::content::Env;
use protocols::config::{Fit, Kind};

impl App {
    /// Donne à chaque écran prêt le contenu de sa source configurée, puis libère les anciens.
    pub(super) fn assign_players(&mut self) {
        let pending = |s: &super::Screen| s.reassign && s.logical.0 > 0 && s.logical.1 > 0;
        if !self.screens.iter().any(pending) {
            return;
        }
        let mut direct = Vec::new();
        for i in 0..self.screens.len() {
            if !pending(&self.screens[i]) {
                continue;
            }
            let name = self.output_name(&self.screens[i].output);
            let src = self.cfg.for_output(&name).clone();
            // « contain » a besoin de bandes de fond autour de l'image : OpenGL.
            let wants_direct = self.cfg.direct_video
                && !self.screens[i].no_direct
                && src.fit != Fit::Contain
                && src.resolved_kind() == Some(Kind::Video);
            if !wants_direct {
                if let Err(e) = self.use_gl(i) {
                    eprintln!("{e}");
                    continue;
                }
            }
            let env = Env {
                wake: Some(self.wake.clone()),
                hw_decode: self.cfg.hw_decode,
                zero_copy: self.direct.has_dmabuf()
                    || self
                        .graphics
                        .as_ref()
                        .and_then(Graphics::gfx)
                        .is_some_and(|g| g.r.importer.is_some()),
            };
            // Champ par champ : `players` est modifié pendant qu'OpenGL est emprunté.
            let gfx = self
                .graphics
                .as_ref()
                .filter(|_| !wants_direct)
                .and_then(Graphics::gfx);
            let id = self.players.acquire(gfx, &src, &env);
            // Vidéo illisible : le fond uni de remplacement se dessine avec OpenGL.
            if wants_direct
                && !self
                    .players
                    .get_mut(id)
                    .is_some_and(|p| p.content.has_frames())
            {
                if let Err(e) = self.use_gl(i) {
                    eprintln!("{e}");
                }
            } else if wants_direct {
                direct.push(i);
            }
            let s = &mut self.screens[i];
            s.player = Some(id);
            s.fit = src.fit;
            s.fps = src.max_fps();
            s.reassign = false;
            s.dirty = true;
        }
        // Les anciens contenus sont libérés tant qu'une surface permet d'activer OpenGL.
        self.release_unused();
        for i in direct {
            self.use_direct(i);
        }
        self.sync_players();
    }

    /// Libère les contenus qui ne sont plus affichés.
    pub(super) fn release_unused(&mut self) {
        let current = self.any_current();
        let gl = self
            .graphics
            .as_ref()
            .and_then(|g| g.gl.as_ref())
            .filter(|_| current);
        let screens = &self.screens;
        self.players
            .retain(gl, |id| screens.iter().any(|s| s.player == Some(id)));
    }
}
