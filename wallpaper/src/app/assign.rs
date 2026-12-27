//! Attribution des contenus aux écrans, selon la configuration.
use super::App;
use crate::content::Env;
use crate::render::Renderer;

impl App {
    /// Donne à chaque écran prêt le contenu de sa source configurée, puis libère les anciens.
    pub(super) fn assign_players(&mut self) {
        let pending = |s: &super::Screen| s.reassign && s.egl_surface.is_some();
        let Some(surface) = self
            .screens
            .iter()
            .find(|s| pending(s))
            .and_then(|s| s.egl_surface)
        else {
            return;
        };
        if let Err(e) = self.egl.make_current(surface) {
            return eprintln!("{e}");
        }
        self.ensure_gl();
        let env = Env {
            wake: Some(self.wake.clone()),
            hw_decode: self.cfg.hw_decode,
            dmabuf: self.dmabuf,
        };
        for i in 0..self.screens.len() {
            if !pending(&self.screens[i]) {
                continue;
            }
            let name = self.output_name(&self.screens[i].output);
            let src = self.cfg.for_output(&name);
            let (Some(gl), Some(r)) = (self.gl.as_ref(), self.renderer.as_ref()) else {
                return;
            };
            let id = self.players.acquire(gl, r, src, &env);
            let s = &mut self.screens[i];
            s.player = Some(id);
            s.fit = src.fit;
            s.fps = src.max_fps();
            s.reassign = false;
            s.dirty = true;
        }
        self.release_unused();
        self.sync_players();
    }

    /// Libère les contenus qui ne sont plus affichés. Un contexte GL doit être actif.
    pub(super) fn release_unused(&mut self) {
        if let Some(gl) = self.gl.as_ref() {
            let screens = &self.screens;
            self.players
                .retain(gl, |id| screens.iter().any(|s| s.player == Some(id)));
        }
    }

    /// Initialise OpenGL au premier écran prêt (une surface doit être active).
    fn ensure_gl(&mut self) {
        if self.gl.is_some() {
            return;
        }
        let egl = &self.egl;
        // SAFETY: le contexte EGL est courant (make_current vient de réussir).
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| {
                egl.proc_address(&name.to_string_lossy())
            })
        };
        match Renderer::new(&gl) {
            Ok(r) => self.renderer = Some(r),
            Err(e) => {
                eprintln!("initialisation OpenGL ES impossible: {e}");
                std::process::exit(1);
            }
        }
        self.gl = Some(gl);
        self.dmabuf = self
            .egl
            .dmabuf_importer()
            .filter(|_| self.renderer.as_ref().is_some_and(|r| r.has_external()));
        eprintln!(
            "DMA-BUF zéro-copie: {}",
            if self.dmabuf.is_some() {
                "disponible"
            } else {
                "indisponible"
            }
        );
    }
}
