//! Quand redessiner : un seul timer armé sur la prochaine échéance, jamais de boucle à vide.
use super::{surface::Surface, App};
use glow::HasContext;
use smithay_client_toolkit::{
    compositor::FrameCallbackData,
    reexports::calloop::timer::{TimeoutAction, Timer},
    shell::WaylandSurface,
};
use std::time::{Duration, Instant};

impl App {
    fn draw(&mut self, i: usize, now: Instant) {
        match self.screens[i].surface {
            Surface::None => {}
            Surface::Gl { egl, .. } => self.draw_gl(i, egl, now),
            Surface::Direct { .. } => self.draw_direct(i, now),
        }
    }

    fn draw_gl(&mut self, i: usize, surface: khronos_egl::Surface, now: Instant) {
        let Some(g) = self.graphics.as_mut() else {
            return;
        };
        if let Err(e) = g.egl.make_current(surface) {
            // Sans ceci l'écran resterait « à redessiner » et le timer se réarmerait sans fin.
            // Nouvel essai au prochain événement, au plus à la cadence `fps`.
            let s = &mut self.screens[i];
            s.dirty = false;
            s.last_draw = Some(now);
            return eprintln!("{e}");
        }
        let s = &mut self.screens[i];
        let (Some(gl), Some(r)) = (g.gl.as_ref(), g.renderer.as_ref()) else {
            return;
        };
        let Some(player) = s.player.and_then(|id| self.players.get_mut(id)) else {
            return;
        };
        let content = &mut player.content;
        content.update(Some(gl), now);
        unsafe { gl.viewport(0, 0, s.native.0 as i32, s.native.1 as i32) };
        content.paint(gl, r, s.native, s.fit, now);
        s.drawn = content.version();
        // Le frame callback doit être demandé AVANT le commit fait par eglSwapBuffers.
        let wl = s.layer.wl_surface();
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        s.frame_pending = true;
        if let Err(e) = g.egl.swap(surface) {
            eprintln!("{e}");
            s.frame_pending = false;
        }
        s.dirty = false;
        s.last_draw = Some(now);
    }

    /// Quand cet écran doit-il être redessiné ? `None` = pas avant un nouvel événement.
    fn due_at(&mut self, i: usize, now: Instant) -> Option<Instant> {
        let paused = self.paused;
        let s = &mut self.screens[i];
        if matches!(s.surface, Surface::None) || s.frame_pending || s.player.is_none() {
            return None;
        }
        if s.dirty {
            return Some(now);
        }
        if paused || s.hold {
            return None;
        }
        let content = &mut s.player.and_then(|id| self.players.get_mut(id))?.content;
        // Contenu avancé par un autre écran : celui-ci est en retard d'une image.
        let due = if content.version() != s.drawn {
            now
        } else {
            content.next_change(now)?
        };
        let interval = Duration::from_secs_f64(1.0 / f64::from(s.fps.max(1)));
        Some(s.last_draw.map_or(due, |l| due.max(l + interval)))
    }

    /// Dessine ce qui est dû, puis arme le timer pour la prochaine échéance.
    pub(crate) fn tick(&mut self) {
        self.assign_players();
        let now = Instant::now();
        for i in 0..self.screens.len() {
            if self.due_at(i, now).is_some_and(|d| d <= now) {
                self.draw(i, now);
            }
        }
        self.arm_timer();
    }

    fn arm_timer(&mut self) {
        let now = Instant::now();
        let next = (0..self.screens.len())
            .filter_map(|i| self.due_at(i, now))
            .min();
        if let Some(t) = self.timer.take() {
            self.handle.remove(t);
        }
        if let Some(at) = next {
            self.timer = self
                .handle
                .insert_source(Timer::from_deadline(at), |_, _, app: &mut App| {
                    app.timer = None;
                    app.tick();
                    TimeoutAction::Drop
                })
                .ok();
        }
    }
}
