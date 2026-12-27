//! EGL minimal : un contexte OpenGL ES 2 partagé, une surface par écran.
mod dmabuf;

pub use dmabuf::{Color, DmabufImporter, Plane, TEXTURE_EXTERNAL_OES};
use khronos_egl as egl;
use std::ffi::c_void;

pub struct Egl {
    inst: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    ctx: egl::Context,
    /// Surfaces dont l'intervalle de swap est déjà à 0 (réglage propre à la surface courante).
    swap_interval_set: Vec<egl::Surface>,
}

impl Egl {
    /// `wl_display` : pointeur natif de la connexion Wayland.
    pub fn new(wl_display: *mut c_void) -> Result<Self, String> {
        // SAFETY: charge libEGL.so ; les symboles requis sont vérifiés par load_required.
        let inst = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
            .map_err(|e| format!("libEGL introuvable: {e}"))?;
        // SAFETY: `wl_display` est un pointeur valide tant que la connexion Wayland vit.
        let display = unsafe { inst.get_display(wl_display) }.ok_or("eglGetDisplay a échoué")?;
        inst.initialize(display)
            .map_err(|e| format!("eglInitialize: {e}"))?;
        inst.bind_api(egl::OPENGL_ES_API)
            .map_err(|e| e.to_string())?;
        let config = inst
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE,
                    egl::WINDOW_BIT,
                    egl::RENDERABLE_TYPE,
                    egl::OPENGL_ES2_BIT,
                    egl::RED_SIZE,
                    8,
                    egl::GREEN_SIZE,
                    8,
                    egl::BLUE_SIZE,
                    8,
                    egl::NONE,
                ],
            )
            .map_err(|e| e.to_string())?
            .ok_or("aucune configuration EGL ES2")?;
        let ctx = inst
            .create_context(
                display,
                config,
                None,
                &[egl::CONTEXT_CLIENT_VERSION, 2, egl::NONE],
            )
            .map_err(|e| format!("eglCreateContext: {e}"))?;
        Ok(Self {
            inst,
            display,
            config,
            ctx,
            swap_interval_set: Vec::new(),
        })
    }

    pub fn create_surface(&self, wl_egl_window: *mut c_void) -> Result<egl::Surface, String> {
        // SAFETY: la fenêtre wl_egl vit au moins aussi longtemps que la surface (voir main).
        unsafe {
            self.inst
                .create_window_surface(self.display, self.config, wl_egl_window, None)
        }
        .map_err(|e| format!("eglCreateWindowSurface: {e}"))
    }

    pub fn make_current(&mut self, s: egl::Surface) -> Result<(), String> {
        self.inst
            .make_current(self.display, Some(s), Some(s), Some(self.ctx))
            .map_err(|e| format!("eglMakeCurrent: {e}"))?;
        if !self.swap_interval_set.contains(&s) {
            // Pas de blocage dans eglSwapBuffers : la cadence vient des frame callbacks.
            // eglSwapInterval agit sur la surface courante : à refaire pour chaque écran.
            let _ = self.inst.swap_interval(self.display, 0);
            self.swap_interval_set.push(s);
        }
        Ok(())
    }

    pub fn swap(&self, s: egl::Surface) -> Result<(), String> {
        self.inst
            .swap_buffers(self.display, s)
            .map_err(|e| format!("eglSwapBuffers: {e}"))
    }

    pub fn destroy_surface(&mut self, s: egl::Surface) {
        let _ = self.inst.make_current(self.display, None, None, None);
        let _ = self.inst.destroy_surface(self.display, s);
        self.swap_interval_set.retain(|x| *x != s);
    }

    /// Construit l'importeur DMA-BUF si le pilote expose les extensions requises.
    pub fn dmabuf_importer(&self) -> Option<DmabufImporter> {
        let exts = self
            .inst
            .query_string(Some(self.display), egl::EXTENSIONS)
            .ok()?
            .to_string_lossy()
            .into_owned();
        DmabufImporter::new(self.display.as_ptr(), &exts, |n| self.proc_address(n))
    }

    pub fn proc_address(&self, name: &str) -> *const c_void {
        self.inst
            .get_proc_address(name)
            .map_or(std::ptr::null(), |p| p as *const c_void)
    }
}
