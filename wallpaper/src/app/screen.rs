//! Un écran : sa surface de fond (layer-shell + EGL), sa géométrie, son cycle de vie.
use super::{surface::Surface, App};
use crate::players;
use protocols::config::{Fit, Source};
use smithay_client_toolkit::{
    compositor::Region,
    output::OutputInfo,
    reexports::{
        client::{protocol::wl_output, QueueHandle},
        protocols::wp::viewporter::client::wp_viewport::WpViewport,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
        WaylandSurface,
    },
};
use std::time::Instant;

pub(super) struct Screen {
    pub output: wl_output::WlOutput,
    pub layer: LayerSurface,
    pub viewport: WpViewport,
    pub surface: Surface,
    /// L'affichage direct a échoué sur cet écran : OpenGL jusqu'au prochain rechargement.
    pub no_direct: bool,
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
            surface: Surface::None,
            no_direct: false,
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

    /// Ajuste la surface et le viewport à l'état courant de l'écran.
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
        let resized = s.native != native;
        if let Surface::Gl { window, .. } = &s.surface {
            if resized {
                window.resize(native.0 as i32, native.1 as i32, 0, 0);
            }
            s.viewport.set_destination(lw as i32, lh as i32);
        }
        s.native = native;
        s.dirty = true;
        if resized {
            self.sync_players();
        }
    }

    /// Libère les écrans désignés : les contenus devenus inutiles (tant qu'une surface permet
    /// encore d'activer GL), puis leurs surfaces.
    pub(super) fn remove_screens(&mut self, pred: impl Fn(&Screen) -> bool) {
        let (mut gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.screens)
            .into_iter()
            .partition(pred);
        self.screens = keep;
        // Plus aucune autre surface OpenGL : on active celle d'un écran qui part.
        let leaving = gone.iter().find_map(|s| match s.surface {
            Surface::Gl { egl, .. } => Some(egl),
            _ => None,
        });
        if let (Some(g), Some(egl)) = (self.graphics.as_mut(), leaving) {
            let _ = g.egl.make_current(egl);
            let remaining = &self.screens;
            self.players.retain(g.gl.as_ref(), |id| {
                remaining.iter().any(|s| s.player == Some(id))
            });
        }
        self.release_unused();
        for s in &mut gone {
            let surface = std::mem::replace(&mut s.surface, Surface::None);
            self.drop_surface(surface);
            s.viewport.destroy();
        }
        self.sync_players();
    }
}
