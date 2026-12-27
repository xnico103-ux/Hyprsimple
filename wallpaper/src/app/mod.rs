//! État du moteur. Chaque responsabilité a son fichier :
//! `screen` (surfaces), `assign` (quel contenu où), `schedule` (quand dessiner),
//! `commands` (pause, rechargement), `handlers` (événements Wayland).
mod assign;
mod commands;
mod handlers;
mod schedule;
mod screen;

use crate::egl::{DmabufImporter, Egl};
use crate::players::Players;
use crate::render::Renderer;
use protocols::config::{Component, WallpaperCfg};
use screen::Screen;
use smithay_client_toolkit::{
    compositor::CompositorState,
    output::OutputState,
    reexports::{
        calloop::{ping::Ping, LoopHandle, LoopSignal, RegistrationToken},
        client::{globals::GlobalList, QueueHandle},
        protocols::wp::viewporter::client::wp_viewporter::WpViewporter,
    },
    registry::{RegistryState, SimpleGlobal},
    shell::wlr_layer::LayerShell,
};

pub struct App {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    viewporter: SimpleGlobal<WpViewporter, 1>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    egl: Egl,
    dmabuf: Option<DmabufImporter>,
    gl: Option<glow::Context>,
    renderer: Option<Renderer>,
    cfg: WallpaperCfg,
    /// Chemin passé en argument : prioritaire sur wallpaper.toml.
    cli_path: Option<String>,
    wake: Ping,
    screens: Vec<Screen>,
    players: Players,
    paused: bool,
    timer: Option<RegistrationToken>,
    stop: LoopSignal,
}

/// Ce que `main` a déjà ouvert et que `App` conserve.
pub struct Setup {
    pub handle: LoopHandle<'static, App>,
    pub egl: Egl,
    pub cli_path: Option<String>,
    pub wake: Ping,
    pub stop: LoopSignal,
}

fn load_cfg(cli_path: &Option<String>) -> WallpaperCfg {
    if let Some(p) = cli_path {
        let mut c = WallpaperCfg::default();
        c.default.path = Some(p.clone());
        return c;
    }
    WallpaperCfg::load().unwrap_or_else(|e| {
        eprintln!("config ignorée, valeurs par défaut: {e}");
        WallpaperCfg::default()
    })
}

impl App {
    /// Se lie aux protocoles Wayland indispensables.
    pub fn new(globals: &GlobalList, qh: QueueHandle<App>, setup: Setup) -> Result<Self, String> {
        let compositor = CompositorState::bind(globals, &qh).map_err(|_| "wl_compositor absent")?;
        let layer_shell = LayerShell::bind(globals, &qh).map_err(|_| "layer-shell absent")?;
        let viewporter = SimpleGlobal::<WpViewporter, 1>::bind(globals, &qh)
            .map_err(|_| "wp_viewporter absent")?;
        Ok(Self {
            registry_state: RegistryState::new(globals),
            output_state: OutputState::new(globals, &qh),
            compositor,
            layer_shell,
            viewporter,
            qh,
            handle: setup.handle,
            egl: setup.egl,
            dmabuf: None,
            gl: None,
            renderer: None,
            cfg: load_cfg(&setup.cli_path),
            cli_path: setup.cli_path,
            wake: setup.wake,
            screens: Vec::new(),
            players: Players::default(),
            paused: false,
            timer: None,
            stop: setup.stop,
        })
    }

    /// Libère tout avant de quitter : contenus GL, surfaces EGL, fenêtres.
    pub fn shutdown(&mut self) {
        self.remove_screens(|_| true);
    }
}
