//! Comment un écran affiche son contenu : surface OpenGL, ou affichage direct.
use super::App;
use crate::content::Gfx;
use crate::direct::{self, Pending, Target};
use crate::egl::Egl;
use crate::frame::Data;
use crate::render::Renderer;
use smithay_client_toolkit::{
    reexports::{
        client::{protocol::wl_buffer, protocol::wl_surface, Proxy},
        protocols::wp::color_representation::v1::client::wp_color_representation_surface_v1::WpColorRepresentationSurfaceV1,
    },
    shell::WaylandSurface,
};
use std::time::Instant;
use wayland_egl::WlEglSurface;

pub(super) enum Surface {
    /// Pas encore de contenu à afficher.
    None,
    Gl {
        egl: khronos_egl::Surface,
        /// Doit être détruite après la surface EGL.
        window: WlEglSurface,
    },
    Direct {
        color: Option<WpColorRepresentationSurfaceV1>,
    },
}

/// EGL, OpenGL et ce qui en dépend : chargés seulement si un écran en a besoin.
pub(super) struct Graphics {
    pub egl: Egl,
    pub gl: Option<glow::Context>,
    pub renderer: Option<Renderer>,
}

impl App {
    pub(super) fn gl_surface(&self, i: usize) -> Option<khronos_egl::Surface> {
        match self.screens[i].surface {
            Surface::Gl { egl, .. } => Some(egl),
            _ => None,
        }
    }

    /// Active le contexte OpenGL sur une surface quelconque ; `false` s'il n'y en a aucune.
    pub(super) fn any_current(&mut self) -> bool {
        let surface = (0..self.screens.len()).find_map(|i| self.gl_surface(i));
        match (self.graphics.as_mut(), surface) {
            (Some(g), Some(s)) => g.egl.make_current(s).is_ok(),
            _ => false,
        }
    }

    /// Donne à l'écran une surface OpenGL, avec le contexte actif.
    pub(super) fn use_gl(&mut self, i: usize) -> Result<(), String> {
        if self.graphics.is_none() {
            self.graphics = Some(Graphics {
                egl: Egl::new(self.wl_display)?,
                gl: None,
                renderer: None,
            });
        }
        let Some(g) = self.graphics.as_mut() else {
            return Err("EGL indisponible".into());
        };
        let s = &mut self.screens[i];
        let egl = match s.surface {
            Surface::Gl { egl, .. } => egl,
            _ => {
                if let Surface::Direct { color: Some(c) } = &s.surface {
                    c.destroy();
                }
                // La découpe de l'affichage direct ne doit pas s'appliquer à nos tampons.
                s.viewport.set_source(-1.0, -1.0, -1.0, -1.0);
                let window = WlEglSurface::new(
                    s.layer.wl_surface().id(),
                    s.native.0 as i32,
                    s.native.1 as i32,
                )
                .map_err(|e| format!("wl_egl_window: {e}"))?;
                let egl = g.egl.create_surface(window.ptr() as *mut _)?;
                s.surface = Surface::Gl { egl, window };
                // Un tampon demandé en affichage direct ne donnera plus de frame callback.
                s.frame_pending = false;
                s.viewport
                    .set_destination(s.logical.0 as i32, s.logical.1 as i32);
                egl
            }
        };
        g.egl.make_current(egl)?;
        g.ensure_gl();
        Ok(())
    }

    /// Détruit la surface OpenGL ou les objets de l'affichage direct.
    pub(super) fn drop_surface(&mut self, s: Surface) {
        match s {
            Surface::None => {}
            Surface::Gl { egl, window } => {
                if let Some(g) = self.graphics.as_mut() {
                    g.egl.destroy_surface(egl);
                }
                drop(window);
            }
            Surface::Direct { color } => {
                if let Some(c) = color {
                    c.destroy();
                }
            }
        }
    }

    pub(super) fn use_direct(&mut self, i: usize) {
        if !matches!(self.screens[i].surface, Surface::Direct { .. }) {
            let old = std::mem::replace(
                &mut self.screens[i].surface,
                Surface::Direct { color: None },
            );
            self.drop_surface(old);
            eprintln!("affichage direct (sans OpenGL) sur cet écran");
        }
    }

    /// Affiche l'image courante sans OpenGL.
    pub(super) fn draw_direct(&mut self, i: usize, now: Instant) {
        let s = &mut self.screens[i];
        let Some(player) = s.player.and_then(|id| self.players.get_mut(id)) else {
            return;
        };
        player.content.update(None, now);
        let frame = player.content.frame();
        s.drawn = player.content.version();
        s.dirty = false;
        // Pas encore d'image décodée : le décodeur préviendra.
        let Some(frame) = frame else { return };
        s.last_draw = Some(now);
        let surface = s.layer.wl_surface().clone();
        match frame.data {
            Data::Dmabuf(d) if self.direct.takes(&d) => {
                s.frame_pending = true;
                self.direct.request(&self.qh, &surface, frame.size, d);
            }
            Data::Dmabuf(d) => {
                eprintln!(
                    "le compositeur ne sait pas afficher ce tampon : format {:#x}, modificateur {:#x}, {:?}",
                    d.fourcc, d.modifier, d.color
                );
                self.direct_refused(&surface);
            }
            Data::Pixels { .. } if !self.direct.takes_pixels() => self.direct_refused(&surface),
            Data::Pixels { .. } => {
                let Surface::Direct { color } = &mut s.surface else {
                    return;
                };
                let target = Target {
                    surface: &surface,
                    viewport: &s.viewport,
                    color,
                    logical: s.logical,
                    native: s.native,
                    fit: s.fit,
                };
                match self.direct.show_pixels(target, &self.qh, &frame) {
                    Ok(()) => s.frame_pending = true,
                    Err(e) => {
                        eprintln!("affichage direct: {e}");
                        self.direct_refused(&surface);
                    }
                }
            }
        }
    }

    /// Le `wl_buffer` demandé est prêt.
    pub(crate) fn buffer_ready(&mut self, pending: &Pending, buffer: wl_buffer::WlBuffer) {
        let screen = self
            .screens
            .iter_mut()
            .find(|s| *s.layer.wl_surface() == pending.surface);
        if let Some(s) = screen {
            if let Surface::Direct { color } = &mut s.surface {
                let target = Target {
                    surface: &pending.surface,
                    viewport: &s.viewport,
                    color,
                    logical: s.logical,
                    native: s.native,
                    fit: s.fit,
                };
                direct::present(
                    target,
                    &self.direct,
                    &self.qh,
                    &buffer,
                    pending.size,
                    pending.color,
                );
                return;
            }
        }
        // Écran disparu ou repassé en OpenGL entre-temps.
        buffer.destroy();
    }

    /// Cet écran repasse par OpenGL.
    pub(crate) fn direct_refused(&mut self, surface: &wl_surface::WlSurface) {
        if let Some(s) = self
            .screens
            .iter_mut()
            .find(|s| s.layer.wl_surface() == surface)
        {
            eprintln!("affichage direct refusé : retour à OpenGL");
            s.no_direct = true;
            s.reassign = true;
            s.frame_pending = false;
            self.wake.ping();
        }
    }
}

impl Graphics {
    /// OpenGL, s'il est chargé.
    pub(super) fn gfx(&self) -> Option<Gfx<'_>> {
        Some(Gfx {
            gl: self.gl.as_ref()?,
            r: self.renderer.as_ref()?,
        })
    }

    /// Initialise OpenGL au premier écran qui en a besoin (une surface doit être active).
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
            Ok(mut r) => {
                r.importer = self.egl.dmabuf_importer().filter(|_| r.has_external());
                eprintln!(
                    "OpenGL chargé, import DMA-BUF {}",
                    if r.importer.is_some() {
                        "disponible"
                    } else {
                        "indisponible"
                    }
                );
                self.renderer = Some(r);
            }
            Err(e) => {
                eprintln!("initialisation OpenGL ES impossible: {e}");
                std::process::exit(1);
            }
        }
        self.gl = Some(gl);
    }
}
