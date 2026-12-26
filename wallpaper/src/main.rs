//! Moteur de fond d'écran Wayland : layer-shell + EGL/OpenGL ES, une surface par écran.
//!
//! Principe : *rien ne tourne sans raison*. La boucle (calloop) dort tant qu'aucun événement
//! n'arrive. Chaque source annonce quand elle veut être redessinée (`Content::next_due`) ;
//! un seul timer est armé pour le plus proche de ces instants, et la cadence est bornée par
//! `fps` ET par les frame callbacks du compositeur (surface cachée = pas de callback = pas de rendu).
mod control;
mod egl;
mod render;
mod source;
#[cfg(feature = "video")]
mod video;

use egl::Egl;
use protocols::config::{Component, Source, WallpaperCfg};
use protocols::WallpaperCmd;
use render::Renderer;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            channel::{self, Event as ChannelEvent},
            ping::make_ping,
            timer::{TimeoutAction, Timer},
            EventLoop, LoopHandle, RegistrationToken,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_surface},
            Connection, Dispatch, Proxy, QueueHandle,
        },
        protocols::wp::viewporter::client::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::WpViewporter,
        },
    },
    registry::{ProvidesRegistryState, RegistryState, SimpleGlobal},
    registry_handlers,
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
};
use source::{Content, Env};
use std::time::{Duration, Instant};
use wayland_egl::WlEglSurface;

struct Screen {
    output: wl_output::WlOutput,
    layer: LayerSurface,
    viewport: WpViewport,
    /// Fenêtre EGL ; doit être détruite après la surface EGL.
    wl_egl: Option<WlEglSurface>,
    egl_surface: Option<khronos_egl::Surface>,
    /// Taille logique (compositeur) et taille native en pixels (tampon).
    logical: (u32, u32),
    native: (u32, u32),
    content: Option<Box<dyn Content>>,
    /// Source et option matérielle avec lesquelles `content` a été construit.
    built_for: Option<(Source, bool)>,
    fps: u32,
    /// Il faut redessiner quoi qu'il arrive (taille, config, nouvelle source).
    dirty: bool,
    /// Un frame callback est en vol : le compositeur n'a pas encore affiché notre dernier rendu.
    frame_pending: bool,
    last_draw: Option<Instant>,
    /// Pause demandée pour cet écran seul (en plus de la pause globale).
    hold: bool,
    /// Dernier état de pause transmis au contenu.
    applied_pause: bool,
}

struct App {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    viewporter: SimpleGlobal<WpViewporter, 1>,
    qh: QueueHandle<App>,
    handle: LoopHandle<'static, App>,
    egl: Egl,
    dmabuf: Option<egl::DmabufImporter>,
    gl: Option<glow::Context>,
    renderer: Option<Renderer>,
    cfg: WallpaperCfg,
    /// Chemin passé en argument : prioritaire sur wallpaper.toml.
    cli_path: Option<String>,
    wake: smithay_client_toolkit::reexports::calloop::ping::Ping,
    screens: Vec<Screen>,
    paused: bool,
    timer: Option<RegistrationToken>,
    stop: smithay_client_toolkit::reexports::calloop::LoopSignal,
}

fn native_size(info: &smithay_client_toolkit::output::OutputInfo) -> Option<(u32, u32)> {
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
    fn output_name(&self, output: &wl_output::WlOutput) -> String {
        self.output_state
            .info(output)
            .and_then(|i| i.name)
            .unwrap_or_default()
    }

    /// Ajuste fenêtre EGL, viewport et taille native à l'état courant de l'écran.
    fn sync_geometry(&mut self, i: usize) {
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
        s.native = native;
        s.viewport.set_destination(lw as i32, lh as i32);
        s.dirty = true;
    }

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

    fn draw(&mut self, i: usize, now: Instant) {
        let Some(surface) = self.screens[i].egl_surface else {
            return;
        };
        if let Err(e) = self.egl.make_current(surface) {
            return eprintln!("{e}");
        }
        self.ensure_gl();
        let name = self.output_name(&self.screens[i].output);
        let src = self.cfg.for_output(&name);
        let hw = self.cfg.hw_decode;
        let env = Env {
            wake: Some(self.wake.clone()),
            hw_decode: hw,
            dmabuf: self.dmabuf,
        };
        let (gl, r) = (self.gl.as_ref().unwrap(), self.renderer.as_ref().unwrap());
        let s = &mut self.screens[i];
        let paused = self.paused || s.hold;

        let stale = s
            .built_for
            .as_ref()
            .is_none_or(|(b, h)| b != src || *h != hw);
        if s.content.is_none() || stale {
            if let Some(mut old) = s.content.take() {
                old.destroy(gl);
            }
            let mut c = source::load(gl, r, src, &env);
            if paused {
                c.set_paused(true, now);
            }
            s.applied_pause = paused;
            s.content = Some(c);
            s.built_for = Some((src.clone(), hw));
            s.fps = src.fps;
            // L'image décodée vient d'être libérée : on la rend au système plutôt que de la laisser
            // dans le tas de glibc (plusieurs dizaines de Mo pour un fond 4K).
            unsafe { libc::malloc_trim(0) };
        }
        unsafe {
            use glow::HasContext;
            gl.viewport(0, 0, s.native.0 as i32, s.native.1 as i32);
        }
        if let Some(c) = s.content.as_mut() {
            c.draw(gl, r, s.native, src.fit, now);
        }
        // Le frame callback doit être demandé AVANT le commit fait par eglSwapBuffers.
        let wl = s.layer.wl_surface();
        wl.frame(&self.qh, FrameCallbackData(wl.clone()));
        s.frame_pending = true;
        if let Err(e) = self.egl.swap(surface) {
            eprintln!("{e}");
            s.frame_pending = false;
        }
        s.dirty = false;
        s.last_draw = Some(now);
    }

    /// Quand cet écran doit-il être redessiné ? `None` = pas avant un nouvel événement.
    fn due_at(&mut self, i: usize, now: Instant) -> Option<Instant> {
        let s = &mut self.screens[i];
        if s.egl_surface.is_none() || s.frame_pending {
            return None;
        }
        if s.dirty {
            return Some(now);
        }
        let due = s.content.as_mut()?.next_due(now)?;
        let interval = Duration::from_secs_f64(1.0 / f64::from(s.fps.max(1)));
        Some(s.last_draw.map_or(due, |l| due.max(l + interval)))
    }

    /// Dessine ce qui est dû, puis arme le timer pour la prochaine échéance.
    fn tick(&mut self) {
        let now = Instant::now();
        for i in 0..self.screens.len() {
            if self.due_at(i, now).is_some_and(|d| d <= now) {
                self.draw(i, now);
            }
        }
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

    /// Répercute la pause effective (globale ou propre à l'écran) sur chaque contenu.
    fn sync_pause(&mut self) {
        let now = Instant::now();
        for s in &mut self.screens {
            let want = self.paused || s.hold;
            if want != s.applied_pause {
                if let Some(c) = s.content.as_mut() {
                    c.set_paused(want, now);
                }
                s.applied_pause = want;
            }
        }
        self.tick();
    }

    fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        eprintln!("{}", if paused { "pause" } else { "reprise" });
        self.sync_pause();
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
        self.sync_pause();
    }

    fn command(&mut self, cmd: WallpaperCmd) {
        match cmd {
            WallpaperCmd::Pause => self.set_paused(true),
            WallpaperCmd::Resume => self.set_paused(false),
            WallpaperCmd::PauseOutput { output } => self.set_output_paused(&output, true),
            WallpaperCmd::ResumeOutput { output } => self.set_output_paused(&output, false),
            WallpaperCmd::Quit => {
                eprintln!("arrêt demandé");
                self.stop.stop();
            }
            WallpaperCmd::Reload => {
                if self.cli_path.is_some() {
                    return eprintln!("reload ignoré : chemin imposé en argument");
                }
                self.cfg = load_cfg(&self.cli_path);
                for s in &mut self.screens {
                    s.dirty = true;
                }
                eprintln!("configuration rechargée");
                self.tick();
            }
        }
    }

    /// Libère proprement une surface (contenu GL, surface EGL, puis fenêtre wl_egl).
    fn drop_screen(&mut self, mut s: Screen) {
        if let Some(surf) = s.egl_surface.take() {
            if let (Some(gl), Some(c)) = (self.gl.as_ref(), s.content.as_mut()) {
                if self.egl.make_current(surf).is_ok() {
                    c.destroy(gl);
                }
            }
            self.egl.destroy_surface(surf);
        }
        drop(s.wl_egl.take());
        s.viewport.destroy();
    }

    fn remove_where(&mut self, pred: impl Fn(&Screen) -> bool) {
        let (gone, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.screens)
            .into_iter()
            .partition(pred);
        self.screens = keep;
        for s in gone {
            self.drop_screen(s);
        }
        self.tick();
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if let Some(s) = self
            .screens
            .iter_mut()
            .find(|s| s.layer.wl_surface() == surface)
        {
            s.frame_pending = false;
        }
        self.tick();
    }
    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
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
        self.screens.push(Screen {
            output,
            layer,
            viewport,
            wl_egl: None,
            egl_surface: None,
            logical: (0, 0),
            native: (0, 0),
            content: None,
            built_for: None,
            fps: 30,
            dirty: true,
            frame_pending: false,
            last_draw: None,
            hold: false,
            applied_pause: false,
        });
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // Mode, rotation ou nom changé : la géométrie et la source effective peuvent changer.
        if let Some(i) = self.screens.iter().position(|s| s.output == output) {
            self.sync_geometry(i);
            self.tick();
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.remove_where(|s| s.output == output);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let id = layer.wl_surface().clone();
        self.remove_where(|s| *s.layer.wl_surface() == id);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if let Some(i) = self
            .screens
            .iter()
            .position(|s| s.layer.wl_surface() == layer.wl_surface())
        {
            self.screens[i].logical = configure.new_size;
            self.sync_geometry(i);
            self.tick();
        }
    }
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState];
}

smithay_client_toolkit::reexports::client::delegate_noop!(App: WpViewporter);

impl AsMut<SimpleGlobal<WpViewporter, 1>> for App {
    fn as_mut(&mut self) -> &mut SimpleGlobal<WpViewporter, 1> {
        &mut self.viewporter
    }
}

impl Dispatch<WpViewport, ()> for App {
    fn event(
        _: &mut App,
        _: &WpViewport,
        _: wp_viewport::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
    }
}

smithay_client_toolkit::delegate_dispatch2!(App);

fn fail(msg: impl std::fmt::Display) -> ! {
    eprintln!("{msg}");
    std::process::exit(1)
}

fn main() {
    let cli_path = std::env::args().nth(1);
    let cfg = load_cfg(&cli_path);

    let conn = Connection::connect_to_env()
        .unwrap_or_else(|e| fail(format!("pas de session Wayland: {e}")));
    let (globals, queue) =
        registry_queue_init(&conn).unwrap_or_else(|e| fail(format!("registre Wayland: {e}")));
    let qh = queue.handle();

    let compositor =
        CompositorState::bind(&globals, &qh).unwrap_or_else(|_| fail("wl_compositor absent"));
    let layer_shell =
        LayerShell::bind(&globals, &qh).unwrap_or_else(|_| fail("layer-shell absent"));
    let viewporter = SimpleGlobal::<WpViewporter, 1>::bind(&globals, &qh)
        .unwrap_or_else(|_| fail("wp_viewporter absent"));
    let egl = Egl::new(conn.backend().display_ptr().cast()).unwrap_or_else(|e| fail(e));

    let mut event_loop: EventLoop<'static, App> = EventLoop::try_new().unwrap_or_else(|e| fail(e));
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(handle.clone())
        .unwrap_or_else(|e| fail(e));

    let (wake, wake_src) = make_ping().unwrap_or_else(|e| fail(e));
    handle
        .insert_source(wake_src, |_, _, app: &mut App| app.tick())
        .unwrap_or_else(|e| fail(e.error));

    let (tx, rx) = channel::channel::<WallpaperCmd>();
    handle
        .insert_source(rx, |ev, _, app: &mut App| {
            if let ChannelEvent::Msg(cmd) = ev {
                app.command(cmd);
            }
        })
        .unwrap_or_else(|e| fail(e.error));
    // SIGTERM/SIGINT → arrêt propre ; SIGHUP → rechargement de la configuration.
    match signal_hook::iterator::Signals::new([
        signal_hook::consts::SIGTERM,
        signal_hook::consts::SIGINT,
        signal_hook::consts::SIGHUP,
    ]) {
        Ok(mut sigs) => {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for sig in sigs.forever() {
                    let cmd = if sig == signal_hook::consts::SIGHUP {
                        WallpaperCmd::Reload
                    } else {
                        WallpaperCmd::Quit
                    };
                    if tx.send(cmd).is_err() {
                        break;
                    }
                }
            });
        }
        Err(e) => eprintln!("signaux non gérés: {e}"),
    }
    control::spawn(&protocols::wallpaper_socket_path(), tx).unwrap_or_else(|e| fail(e));

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        viewporter,
        qh,
        handle,
        egl,
        dmabuf: None,
        gl: None,
        renderer: None,
        cfg,
        cli_path,
        wake,
        screens: Vec::new(),
        paused: false,
        timer: None,
        stop: event_loop.get_signal(),
    };

    // Dort jusqu'au prochain événement (Wayland, timer, commande) : 0 % CPU au repos.
    if let Err(e) = event_loop.run(None, &mut app, |_| {}) {
        fail(format!("boucle d'événements: {e}"));
    }
    // Sortie propre : contenu GL, surfaces EGL puis fenêtres, enfin le socket de commande.
    for s in std::mem::take(&mut app.screens) {
        app.drop_screen(s);
    }
    let _ = std::fs::remove_file(protocols::wallpaper_socket_path());
    eprintln!("arrêté proprement");
}
