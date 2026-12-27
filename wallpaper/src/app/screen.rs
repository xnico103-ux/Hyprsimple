//! Un écran : sa surface de fond (layer-shell + EGL), sa géométrie, son cycle de vie.
use super::App;
use crate::players;
use protocols::config::{Fit, Source};
use smithay_client_toolkit::{
    compositor::Region,
    output::OutputInfo,
    reexports::{
        client::{protocol::wl_output, Proxy, QueueHandle},
        protocols::wp::viewporter::client::wp_viewport::WpViewport,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
        WaylandSurface,
    },
};
use std::time::Instant;
use wayland_egl::WlEglSurface;

pub(super) struct Screen {
    pub output: wl_output::WlOutput,
    pub layer: LayerSurface,
    viewport: WpViewport,
    /// Fenêtre EGL ; doit être détruite après la surface EGL.
    wl_egl: Option<WlEglSurface>,
    pub egl_surface: Option<khronos_egl::Surface>,
    /// Taille logique (compositeur) et taille native en pixels (tampon).
    pub logical: (u32, u32),
    pub native: (u32, u32),
    /// Contenu affiché, peut-être partagé avec d'autres écrans.
    pub player: Option<players::Id>,
    /// La source configurée pour cet écran doit être relue.
    pub reassign: bool,
    pub fit: Fit,
    pub fps: u32,
    /// Il faut redessiner quoi qu'il arrive (taille, config, nouvelle source).
    pub dirty: bool,
    /// Version du contenu présente à l'écran.
    pub drawn: u64,
    /// Un frame callback est en vol : le compositeur n'a pas encore affiché notre dernier rendu.
    pub frame_pending: bool,
    pub last_draw: Option<Instant>,
    /// Pause demandée pour cet écran seul (en plus de la pause globale).
    pub hold: bool,
}

impl Screen {
    fn new(output: wl_output::WlOutput, layer: LayerSurface, viewport: WpViewport) -> Self {
        let default = Source::default();
        Self {
            output,
            layer,
            viewport,
            wl_egl: None,
            egl_surface: None,
            logical: (0, 0),
            native: (0, 0),
            player: None,
            reassign: true,
            fit: default.fit,
            fps: default.fps,
            dirty: true,
            drawn: 0,
            frame_pending: false,
            last_draw: None,
            hold: false,
        }
    }
}

fn native_size(info: &OutputInfo) -> Option<(u32, u32)> {
    let mode = info.modes.iter().find(|m| m.current)?;
    let (mut w, mut h) = (mode.dimensions.0 as u32, mode.dimensions.1 as u32);
    if matches!(
        info.transform,
        wl_output::Transform::_90
            | wl_output::Transform::_270
            | wl_output::Transform::Flipped90
            | wl_output::Transform::Flipped270
    ) {
        std::mem::swap(&mut w, &mut h);
    }
    (w > 0 && h > 0).then_some((w, h))
}

impl App {
    pub(super) fn output_name(&self, output: &wl_output::WlOutput) -> String {
        self.output_state
            .info(output)
            .and_then(|i| i.name)
            .unwrap_or_default()
    }

    /// Crée la surface de fond d'un écran qui apparaît.
    pub(super) fn add_screen(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(
            qh,
            surface,
            Layer::Background,
            Some("hyprsimple-wallpaper"),
            Some(&output),
        );
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        // Région d'entrée vide : le fond ne reçoit jamais le pointeur (pas de glisser sur la vidéo,
        // les clics et glissements vont au bureau / au compositeur).
        if let Ok(region) = Region::new(&self.compositor) {
            layer
                .wl_surface()
                .set_input_region(Some(region.wl_region()));
        }
        let viewport = self
            .viewporter
            .get()
            .expect("wp_viewporter absent")
            .get_viewport(layer.wl_surface(), qh, ());
        layer.commit();
        self.screens.push(Screen::new(output, layer, viewport));
    }

    /// Ajuste fenêtre EGL, viewport et taille native à l'état courant de l'écran.
    pub(super) fn sync_geometry(&mut self, i: usize) {
        let native_info = self
            .output_state
            .info(&self.screens[i].output)
            .as_ref()
            .and_then(native_size);
        let s = &mut self.screens[i];
        let (lw, lh) = s.logical;
        if lw == 0 || lh == 0 {
            return;
        }
        let native = native_info.unwrap_or((lw, lh));
        match &s.wl_egl {
            None => {
                match WlEglSurface::new(s.layer.wl_surface().id(), native.0 as i32, native.1 as i32)
                {
                    Ok(w) => match self.egl.create_surface(w.ptr() as *mut _) {
                        Ok(surf) => {
                            s.egl_surface = Some(surf);
                            s.wl_egl = Some(w);
                        }
                        Err(e) => return eprintln!("{e}"),
                    },
                    Err(e) => return eprintln!("wl_egl_window: {e}"),
                }
            }
            Some(w) if s.native != native => w.resize(native.0 as i32, native.1 as i32, 0, 0),
            Some(_) => {}
        }
        let resized = s.native != native;
        s.native = native;
        s.viewport.set_destination(lw as i32, lh as i32);
        s.dirty = true;
        if resized {
            self.sync_players();
        }
    }

    /// Libère les écrans désignés : les contenus devenus inutiles (tant qu'une surface permet
    /// encore d'activer GL), puis la surface EGL et enfin la fenêtre wl_egl.
    pub(super) fn remove_screens(&mut self, pred: impl Fn(&Screen) -> bool) {
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.screens)
            .into_iter()
            .partition(pred);
        self.screens = keep;
        let current = gone.iter().chain(&self.screens).find_map(|s| s.egl_surface);
        if current.is_some_and(|c| self.egl.make_current(c).is_ok()) {
            self.release_unused();
        }
        for mut s in gone {
            if let Some(surf) = s.egl_surface.take() {
                self.egl.destroy_surface(surf);
            }
            drop(s.wl_egl.take());
            s.viewport.destroy();
        }
        self.sync_players();
    }
}
