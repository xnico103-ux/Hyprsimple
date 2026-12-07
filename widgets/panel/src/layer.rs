//! Fenêtre Slint posée par le protocole layer-shell (rendu logiciel, mémoire partagée).
//!
//! Pourquoi : sur Wayland, un programme ne choisit pas la position d'une fenêtre normale ; seul le
//! compositeur le fait. Les barres et popups (waybar, eww, ags…) utilisent donc `wlr-layer-shell` :
//! on demande un bord de l'écran et des marges, et le compositeur s'occupe du reste (écran actif,
//! zone laissée libre par la barre, échelle). Pas de winit ni de GL non plus : un tampon `wl_shm`
//! de quelques centaines de ko, et la boucle dort tant que rien ne bouge.
//!
//! Une seconde surface, transparente et plein écran (un seul pixel étiré par `wp_viewport`, donc
//! sans mémoire), attrape le clic « à côté » pour fermer le panneau comme un menu.
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{
    EventLoopProxy, Platform, PlatformError, PointerEventButton, WindowAdapter, WindowEvent,
};
use slint::{LogicalPosition, PhysicalSize};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            channel::{self, Event as ChannelEvent},
            EventLoop, LoopHandle,
        },
        calloop_wayland_source::WaylandSource,
        client::{
            delegate_noop,
            globals::registry_queue_init,
            protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
            Connection, Dispatch, QueueHandle,
        },
        protocols::wp::{
            cursor_shape::v1::client::{
                wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
                wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
            },
            fractional_scale::v1::client::{
                wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                wp_fractional_scale_v1::{self, WpFractionalScaleV1},
            },
            viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{
            Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
            LayerSurfaceConfigure,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use hyprsimple_panel::{HAlign, Placement};

enum Msg {
    Quit,
    Run(Box<dyn FnOnce() + Send>),
}

struct Proxy_(Mutex<channel::Sender<Msg>>);

impl EventLoopProxy for Proxy_ {
    fn quit_event_loop(&self) -> Result<(), slint::EventLoopError> {
        self.0
            .lock()
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)?
            .send(Msg::Quit)
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
    fn invoke_from_event_loop(
        &self,
        event: Box<dyn FnOnce() + Send>,
    ) -> Result<(), slint::EventLoopError> {
        self.0
            .lock()
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)?
            .send(Msg::Run(event))
            .map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

type SizeFn = Box<dyn Fn() -> (f32, f32)>;

/// Ce que la plate-forme partage avec le programme principal.
pub struct Shared {
    window: Rc<MinimalSoftwareWindow>,
    place: Placement,
    size_fn: RefCell<Option<SizeFn>>,
    rx: RefCell<Option<channel::Channel<Msg>>>,
    tx: channel::Sender<Msg>,
}

impl Shared {
    /// Taille voulue par l'interface, en pixels logiques (relue avant chaque dessin).
    pub fn set_size_fn(&self, f: impl Fn() -> (f32, f32) + 'static) {
        *self.size_fn.borrow_mut() = Some(Box::new(f));
    }
}

struct LayerPlatform(Rc<Shared>);

/// À appeler avant de créer l'interface Slint.
pub fn install(place: Placement) -> Result<Rc<Shared>, String> {
    let (tx, rx) = channel::channel::<Msg>();
    let shared = Rc::new(Shared {
        window: MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer),
        place,
        size_fn: RefCell::new(None),
        rx: RefCell::new(Some(rx)),
        tx,
    });
    slint::platform::set_platform(Box::new(LayerPlatform(shared.clone())))
        .map_err(|e| e.to_string())?;
    Ok(shared)
}

impl Platform for LayerPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.window.clone())
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy_(Mutex::new(self.0.tx.clone()))))
    }

    fn run_event_loop(&self) -> Result<(), PlatformError> {
        run(&self.0).map_err(PlatformError::Other)
    }
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    shm: Shm,
    pool: SlotPool,
    window: Rc<MinimalSoftwareWindow>,
    size_fn: Option<SizeFn>,

    layer: LayerSurface,
    viewport: Option<WpViewport>,
    catcher: LayerSurface,
    catcher_viewport: Option<WpViewport>,
    catcher_pending: bool,
    fractional: Option<WpFractionalScaleV1>,
    cursor_mgr: Option<WpCursorShapeManagerV1>,
    cursor: Option<WpCursorShapeDeviceV1>,

    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    /// Taille logique demandée au compositeur.
    logical: (u32, u32),
    /// Dimensions en pixels de la fenêtre Slint (taille logique × échelle).
    physical: (u32, u32),
    scale: f64,
    configured: bool,
    exit: bool,
    qh: QueueHandle<App>,
    /// Pour la répétition des touches (le compositeur ne la fait pas à notre place).
    loop_handle: LoopHandle<'static, App>,
    /// Image envoyée, rappel `frame` pas encore reçu : on ne redessine pas plus vite que l'écran.
    frame_pending: Option<std::time::Instant>,
}

fn run(sh: &Shared) -> Result<(), String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("pas de session Wayland: {e}"))?;
    let (globals, queue) =
        registry_queue_init::<App>(&conn).map_err(|e| format!("registre Wayland: {e}"))?;
    let qh = queue.handle();

    let compositor =
        CompositorState::bind(&globals, &qh).map_err(|_| "wl_compositor absent".to_string())?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|_| "ce compositeur n'a pas layer-shell".to_string())?;
    let shm = Shm::bind(&globals, &qh).map_err(|_| "wl_shm absent".to_string())?;
    let viewporter: Option<WpViewporter> = globals.bind(&qh, 1..=1, ()).ok();
    let frac_mgr: Option<WpFractionalScaleManagerV1> = globals.bind(&qh, 1..=1, ()).ok();
    let cursor_mgr: Option<WpCursorShapeManagerV1> = globals.bind(&qh, 1..=1, ()).ok();

    let (lw, lh) = sh.size_fn.borrow().as_ref().map_or((400.0, 300.0), |f| f());
    let logical = (lw.ceil().max(1.0) as u32, lh.ceil().max(1.0) as u32);

    // Surface qui attrape le clic hors du panneau : sous lui, plein écran, transparente.
    let catcher_surface = compositor.create_surface(&qh);
    let catcher = layer_shell.create_layer_surface(
        &qh,
        catcher_surface,
        Layer::Top,
        Some("hyprsimple-panel-dismiss"),
        None,
    );
    catcher.set_anchor(Anchor::all());
    catcher.set_exclusive_zone(-1);
    catcher.set_keyboard_interactivity(KeyboardInteractivity::None);
    catcher.set_size(0, 0);
    let catcher_viewport = viewporter
        .as_ref()
        .map(|v| v.get_viewport(catcher.wl_surface(), &qh, ()));
    catcher.commit();

    // Le panneau : un bord, un alignement, des marges.
    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("hyprsimple-panel"),
        None,
    );
    let p = sh.place;
    let mut anchor = if p.top { Anchor::TOP } else { Anchor::BOTTOM };
    match p.h {
        HAlign::Left => anchor |= Anchor::LEFT,
        HAlign::Right => anchor |= Anchor::RIGHT,
        HAlign::Center => {}
    }
    layer.set_anchor(anchor);
    layer.set_margin(
        if p.top { p.margin_v } else { 0 },
        if p.h == HAlign::Right { p.margin_h } else { 0 },
        if p.top { 0 } else { p.margin_v },
        if p.h == HAlign::Left { p.margin_h } else { 0 },
    );
    layer.set_exclusive_zone(0);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.set_size(logical.0, logical.1);
    let viewport = viewporter
        .as_ref()
        .map(|v| v.get_viewport(layer.wl_surface(), &qh, ()));
    let fractional = match (&frac_mgr, &viewport) {
        (Some(m), Some(_)) => Some(m.get_fractional_scale(layer.wl_surface(), &qh, ())),
        _ => None,
    };
    layer.commit();

    let mut event_loop: EventLoop<App> =
        EventLoop::try_new().map_err(|e| format!("boucle d'événements: {e}"))?;
    let handle = event_loop.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(handle.clone())
        .map_err(|e| format!("source Wayland: {e}"))?;
    if let Some(rx) = sh.rx.borrow_mut().take() {
        handle
            .insert_source(rx, |ev, _, app: &mut App| match ev {
                ChannelEvent::Msg(Msg::Run(f)) => f(),
                ChannelEvent::Msg(Msg::Quit) | ChannelEvent::Closed => app.exit = true,
            })
            .map_err(|e| format!("canal interne: {}", e.error))?;
    }

    let pool = SlotPool::new(512 * 1024, &shm).map_err(|e| format!("mémoire partagée: {e}"))?;
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        shm,
        pool,
        window: sh.window.clone(),
        size_fn: sh.size_fn.borrow_mut().take(),
        layer,
        viewport,
        catcher,
        catcher_viewport,
        catcher_pending: true,
        fractional,
        cursor_mgr,
        cursor: None,
        pointer: None,
        keyboard: None,
        logical,
        physical: (0, 0),
        scale: 1.0,
        configured: false,
        exit: false,
        qh: qh.clone(),
        loop_handle: handle.clone(),
        frame_pending: None,
    };

    // Dort jusqu'au prochain événement (Wayland, minuteur Slint, animation) : 0 % CPU au repos.
    while !app.exit {
        slint::platform::update_timers_and_animations();
        app.draw();
        if app.exit {
            break;
        }
        let mut timeout = slint::platform::duration_until_next_timer_update();
        if app.window.has_active_animations() {
            let frame = Duration::from_millis(16);
            timeout = Some(timeout.map_or(frame, |t| t.min(frame)));
        }
        event_loop
            .dispatch(timeout, &mut app)
            .map_err(|e| format!("boucle d'événements: {e}"))?;
    }
    Ok(())
}

impl App {
    fn draw(&mut self) {
        if !self.configured {
            return;
        }
        // Un seul dessin par rafraîchissement d'écran (une souris à 1000 Hz ne doit pas
        // déclencher 1000 rendus) ; garde-fou si le compositeur ne répond jamais.
        if self
            .frame_pending
            .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        // L'interface peut avoir changé de hauteur (un message d'erreur apparaît, par exemple).
        if let Some(f) = &self.size_fn {
            let (w, h) = f();
            let want = (w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32);
            if want != self.logical {
                self.logical = want;
                self.layer.set_size(want.0, want.1);
            }
        }
        if self.catcher_pending {
            // Le clic « à côté » : un pixel transparent étiré sur tout l'écran.
            if let Ok((buf, canvas)) = self.pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888) {
                canvas.fill(0);
                let _ = buf.attach_to(self.catcher.wl_surface());
                self.catcher.wl_surface().damage_buffer(0, 0, 1, 1);
                self.catcher.commit();
            }
            self.catcher_pending = false;
        }
        let (lw, lh) = self.logical;
        let phys = (
            (f64::from(lw) * self.scale).round().max(1.0) as u32,
            (f64::from(lh) * self.scale).round().max(1.0) as u32,
        );
        if phys != self.physical {
            self.physical = phys;
            self.window
                .window()
                .dispatch_event(WindowEvent::ScaleFactorChanged {
                    scale_factor: self.scale as f32,
                });
            self.window.set_size(PhysicalSize::new(phys.0, phys.1));
        }
        let (pw, ph) = phys;
        let pool = &mut self.pool;
        let surface = self.layer.wl_surface().clone();
        let viewport = self.viewport.clone();
        let integer_scale = self.fractional.is_none() && viewport.is_none();
        let scale = self.scale;
        let qh = self.qh.clone();
        let drew = self.window.draw_if_needed(|renderer| {
            let Ok((buffer, canvas)) = pool.create_buffer(
                pw as i32,
                ph as i32,
                (pw * 4) as i32,
                wl_shm::Format::Abgr8888,
            ) else {
                return;
            };
            // Octets R, G, B, A prémultipliés : c'est l'ordre de PremultipliedRgbaColor.
            let px: &mut [slint::platform::software_renderer::PremultipliedRgbaColor] =
                bytemuck_cast(canvas);
            px.fill(Default::default());
            renderer.render(px, pw as usize);
            if let Some(v) = &viewport {
                v.set_destination(lw as i32, lh as i32);
            } else if integer_scale {
                surface.set_buffer_scale(scale.round().max(1.0) as i32);
            }
            let _ = buffer.attach_to(&surface);
            surface.damage_buffer(0, 0, pw as i32, ph as i32);
            surface.frame(
                &qh,
                smithay_client_toolkit::compositor::FrameCallbackData(surface.clone()),
            );
            surface.commit();
        });
        if drew {
            self.frame_pending = Some(std::time::Instant::now());
        }
    }
}

/// Réinterprète le tampon (octets) en pixels RGBA de 4 octets.
fn bytemuck_cast(
    b: &mut [u8],
) -> &mut [slint::platform::software_renderer::PremultipliedRgbaColor] {
    use slint::platform::software_renderer::PremultipliedRgbaColor as P;
    debug_assert_eq!(std::mem::size_of::<P>(), 4);
    debug_assert_eq!(std::mem::align_of::<P>(), 1);
    // SAFETY : `P` est `repr(C)`, 4 octets, alignement 1, valide pour toute valeur d'octets.
    unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<P>(), b.len() / 4) }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        new_factor: i32,
    ) {
        // Échelle entière : seulement si le compositeur ne propose pas l'échelle fractionnaire.
        if self.fractional.is_none() && surface == self.layer.wl_surface() {
            self.set_scale(f64::from(new_factor.max(1)));
        }
    }
    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if s == self.layer.wl_surface() {
            self.frame_pending = None;
        }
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

impl App {
    fn set_scale(&mut self, s: f64) {
        if (s - self.scale).abs() > f64::EPSILON {
            self.scale = s;
            self.physical = (0, 0); // force la remise à la taille et le redessin
        }
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        if layer.wl_surface() == self.catcher.wl_surface() {
            let (w, h) = configure.new_size;
            if let Some(v) = &self.catcher_viewport {
                v.set_destination(w.max(1) as i32, h.max(1) as i32);
            }
            self.catcher.commit();
            return;
        }
        self.configured = true;
        // Redessine même si la taille ne change pas : le premier tampon rend la surface visible.
        self.physical = (0, 0);
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            // Avec répétition : maintenir une touche (effacer, flèches) la répète, au rythme
            // et après le délai annoncés par le compositeur.
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(|app: &mut App, _, event| app.key_down(&event)),
                )
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
            if let (Some(m), Some(p)) = (&self.cursor_mgr, &self.pointer) {
                self.cursor = Some(m.get_pointer(p, qh, ()));
            }
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            self.cursor = None;
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl App {
    /// Touche enfoncée (ou répétée) : Échap ferme, le reste va à l'interface.
    fn key_down(&mut self, event: &KeyEvent) {
        if event.keysym == Keysym::Escape {
            self.exit = true;
            return;
        }
        if let Some(text) = slint_text(event) {
            self.window
                .window()
                .dispatch_event(WindowEvent::KeyPressed { text });
        }
    }
}

impl KeyboardHandler for App {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }
    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
    }
    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key_down(&event);
    }
    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }
    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if let Some(text) = slint_text(&event) {
            self.window
                .window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    }
    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        _: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
    }
}

/// Touche Wayland → texte Slint : caractère saisi, ou caractère spécial pour les touches d'édition.
fn slint_text(e: &KeyEvent) -> Option<slint::SharedString> {
    use slint::platform::Key;
    let k = match e.keysym {
        Keysym::BackSpace => Key::Backspace,
        Keysym::Return | Keysym::KP_Enter => Key::Return,
        Keysym::Tab => Key::Tab,
        Keysym::Delete => Key::Delete,
        Keysym::Left => Key::LeftArrow,
        Keysym::Right => Key::RightArrow,
        Keysym::Home => Key::Home,
        Keysym::End => Key::End,
        _ => {
            return e
                .utf8
                .as_deref()
                .filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                .map(Into::into);
        }
    };
    Some(k.into())
}

fn button(code: u32) -> PointerEventButton {
    match code {
        0x110 => PointerEventButton::Left,
        0x111 => PointerEventButton::Right,
        0x112 => PointerEventButton::Middle,
        _ => PointerEventButton::Other,
    }
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let win = self.window.window();
        for ev in events {
            if &ev.surface == self.catcher.wl_surface() {
                // Clic en dehors du panneau : on le ferme.
                if let PointerEventKind::Press { .. } = ev.kind {
                    self.exit = true;
                }
                if let (PointerEventKind::Enter { serial }, Some(c)) = (&ev.kind, &self.cursor) {
                    c.set_shape(*serial, Shape::Default);
                }
                continue;
            }
            if &ev.surface != self.layer.wl_surface() {
                continue;
            }
            let position = LogicalPosition::new(ev.position.0 as f32, ev.position.1 as f32);
            match ev.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some(c) = &self.cursor {
                        c.set_shape(serial, Shape::Default);
                    }
                    win.dispatch_event(WindowEvent::PointerMoved { position });
                }
                PointerEventKind::Leave { .. } => win.dispatch_event(WindowEvent::PointerExited),
                PointerEventKind::Motion { .. } => {
                    win.dispatch_event(WindowEvent::PointerMoved { position })
                }
                PointerEventKind::Press { button: b, .. } => {
                    win.dispatch_event(WindowEvent::PointerPressed {
                        position,
                        button: button(b),
                    })
                }
                PointerEventKind::Release { button: b, .. } => {
                    win.dispatch_event(WindowEvent::PointerReleased {
                        position,
                        button: button(b),
                    })
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    ..
                } => win.dispatch_event(WindowEvent::PointerScrolled {
                    position,
                    delta_x: -(horizontal.absolute as f32),
                    delta_y: -(vertical.absolute as f32),
                }),
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_noop!(App: WpViewporter);
delegate_noop!(App: ignore WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_noop!(App: WpCursorShapeManagerV1);
delegate_noop!(App: ignore WpCursorShapeDeviceV1);

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        app: &mut App,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            app.set_scale(f64::from(scale) / 120.0);
        }
    }
}

smithay_client_toolkit::delegate_dispatch2!(App);
