//! Sélection d'une zone à la souris : l'image figée de l'écran, assombrie, avec la zone
//! choisie en clair. Une surface `layer-shell` plein écran, fermée dès le choix (pas de service).
use crate::capture::Image;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::client::{
        globals::registry_queue_init,
        protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
        Connection, QueueHandle,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer,
        },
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

/// Rectangle en pixels logiques de l'écran : x, y, largeur, hauteur.
pub type Rect = (u32, u32, u32, u32);

struct App {
    registry_state: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    compositor: CompositorState,
    shm: Shm,
    pool: SlotPool,
    layer: LayerSurface,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    img: Image,
    size: (u32, u32),
    /// Image à la taille logique de l'écran, clair puis assombri (0xAARRGGBB).
    bg: Vec<u32>,
    dim: Vec<u32>,
    /// Couleur (0xAARRGGBB) et épaisseur du contour de sélection : accent du thème actif.
    accent: u32,
    border: u32,
    start: Option<(f64, f64)>,
    cur: (f64, f64),
    configured: bool,
    done: bool,
    result: Option<Rect>,
}

/// Demande une zone sur l'écran `output` (taille logique `logical`) ; `None` si annulé.
pub fn select_region(
    output: &str,
    img: Image,
    logical: (u32, u32),
) -> Result<Option<Rect>, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("pas de session Wayland: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<App>(&conn).map_err(|e| format!("registre Wayland: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|_| "wl_compositor absent")?;
    let layer_shell = LayerShell::bind(&globals, &qh)
        .map_err(|_| "ce compositeur n'a pas layer-shell".to_string())?;
    let shm = Shm::bind(&globals, &qh).map_err(|_| "wl_shm absent")?;
    let output_state = OutputState::new(&globals, &qh);
    // Écran portant ce nom : la sélection se fait là où est la capture.
    let wl_out = output_state.outputs().find(|o| {
        output_state
            .info(o)
            .is_some_and(|i| i.name.as_deref() == Some(output))
    });
    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(
        &qh,
        surface,
        Layer::Overlay,
        Some("hyprshot"),
        wl_out.as_ref(),
    );
    layer.set_anchor(Anchor::all());
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.set_size(0, 0);
    layer.commit();

    let pool = SlotPool::new((logical.0 * logical.1 * 4) as usize, &shm)
        .map_err(|e| format!("mémoire partagée: {e}"))?;
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        output_state,
        seat_state: SeatState::new(&globals, &qh),
        compositor,
        shm,
        pool,
        layer,
        keyboard: None,
        pointer: None,
        img,
        size: logical,
        bg: vec![],
        dim: vec![],
        accent: theme_accent().0,
        border: theme_accent().1,
        start: None,
        cur: (0.0, 0.0),
        configured: false,
        done: false,
        result: None,
    };
    while !app.done {
        queue
            .blocking_dispatch(&mut app)
            .map_err(|e| format!("Wayland: {e}"))?;
    }
    Ok(app.result)
}

/// Zone entre deux points, bornée à l'écran.
pub fn rect_of(a: (f64, f64), b: (f64, f64), size: (u32, u32)) -> Rect {
    let clamp = |v: f64, max: u32| v.max(0.0).min(f64::from(max)) as u32;
    let (x0, x1) = (clamp(a.0.min(b.0), size.0), clamp(a.0.max(b.0), size.0));
    let (y0, y1) = (clamp(a.1.min(b.1), size.1), clamp(a.1.max(b.1), size.1));
    (x0, y0, x1 - x0, y1 - y0)
}

impl App {
    /// Réduit l'image capturée à la taille logique (au plus proche : suffisant pour viser).
    fn prepare(&mut self) {
        let (lw, lh) = (self.size.0 as usize, self.size.1 as usize);
        let (iw, ih) = (self.img.w as usize, self.img.h as usize);
        self.bg = Vec::with_capacity(lw * lh);
        for y in 0..lh {
            let sy = (y * ih / lh).min(ih - 1);
            for x in 0..lw {
                let sx = (x * iw / lw).min(iw - 1);
                let p = &self.img.rgba[(sy * iw + sx) * 4..];
                self.bg.push(
                    0xFF00_0000 | u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]),
                );
            }
        }
        self.dim = self
            .bg
            .iter()
            .map(|&c| {
                0xFF00_0000
                    | ((((c >> 16) & 0xFF) * 45 / 100) << 16)
                    | ((((c >> 8) & 0xFF) * 45 / 100) << 8)
                    | ((c & 0xFF) * 45 / 100)
            })
            .collect();
    }

    fn draw(&mut self) {
        if !self.configured {
            return;
        }
        let (w, h) = self.size;
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Argb8888)
        else {
            return;
        };
        let px: &mut [u32] = unsafe {
            std::slice::from_raw_parts_mut(canvas.as_mut_ptr().cast::<u32>(), canvas.len() / 4)
        };
        px.copy_from_slice(&self.dim);
        if let Some(start) = self.start {
            let (rx, ry, rw, rh) = rect_of(start, self.cur, self.size);
            for y in ry..ry + rh {
                let row = (y * w + rx) as usize;
                let n = rw as usize;
                px[row..row + n].copy_from_slice(&self.bg[row..row + n]);
            }
            // Contour aux couleurs du thème.
            for t in 0..self.border {
                for x in rx.saturating_sub(t)..(rx + rw + t).min(w) {
                    for y in [ry.saturating_sub(t + 1), (ry + rh + t).min(h - 1)] {
                        px[(y * w + x) as usize] = self.accent;
                    }
                }
                for y in ry.saturating_sub(t)..(ry + rh + t).min(h) {
                    for x in [rx.saturating_sub(t + 1), (rx + rw + t).min(w - 1)] {
                        px[(y * w + x) as usize] = self.accent;
                    }
                }
            }
        }
        let surface = self.layer.wl_surface();
        let _ = buffer.attach_to(surface);
        surface.damage_buffer(0, 0, w as i32, h as i32);
        surface.commit();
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
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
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
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.done = true;
    }
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let (w, h) = configure.new_size;
        if w > 0 && h > 0 && (w, h) != self.size {
            self.size = (w, h);
            self.bg.clear();
        }
        if self.bg.is_empty() {
            self.prepare();
        }
        self.configured = true;
        self.draw();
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
        cap: Capability,
    ) {
        if cap == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if cap == Capability::Pointer && self.pointer.is_none() {
            let cursor = self.compositor.create_surface(qh);
            self.pointer = self
                .seat_state
                .get_pointer_with_theme::<Self, ()>(
                    qh,
                    &seat,
                    self.shm.wl_shm(),
                    cursor,
                    ThemeSpec::default(),
                )
                .ok();
        }
    }
    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        _: Capability,
    ) {
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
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
        if event.keysym == Keysym::Escape {
            self.done = true;
        }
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
        _: KeyEvent,
    ) {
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

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        conn: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        let mut redraw = false;
        for ev in events {
            self.cur = ev.position;
            match ev.kind {
                // Sans image demandée par la surface, le curseur reste invisible : on met une croix.
                PointerEventKind::Enter { .. } => {
                    if let Some(p) = &self.pointer {
                        if let Err(e) = p.set_cursor(conn, CursorIcon::Crosshair) {
                            eprintln!("curseur : {e}");
                        }
                    }
                }
                PointerEventKind::Press { button: 272, .. } => {
                    self.start = Some(ev.position);
                    redraw = true;
                }
                // Clic droit : annule.
                PointerEventKind::Press { button: 273, .. } => self.done = true,
                PointerEventKind::Motion { .. } if self.start.is_some() => redraw = true,
                PointerEventKind::Release { button: 272, .. } => {
                    if let Some(s) = self.start {
                        let r = rect_of(s, ev.position, self.size);
                        // Moins de 3 pixels : simple clic, pas une zone.
                        self.result = (r.2 >= 3 && r.3 >= 3).then_some(r);
                        self.done = true;
                    }
                }
                _ => {}
            }
        }
        if redraw && !self.done {
            self.draw();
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

smithay_client_toolkit::delegate_dispatch2!(App);

/// Couleur d'accent du thème actif (0xFFRRGGBB) et épaisseur de bordure (2 à 6 px). Thème illisible :
/// blanc, 2 px (comportement d'origine).
fn theme_accent() -> (u32, u32) {
    use protocols::config::{Component, ThemeCfg};
    let Ok(t) = ThemeCfg::load() else {
        return (0xFFFF_FFFF, 2);
    };
    let h = t.accent.trim_start_matches('#');
    match u32::from_str_radix(h, 16) {
        Ok(v) if h.len() == 6 => (0xFF00_0000 | v, t.border_size.clamp(2, 6)),
        _ => (0xFFFF_FFFF, 2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_is_ordered_and_clamped() {
        assert_eq!(
            rect_of((50.0, 40.0), (10.0, 5.0), (100, 100)),
            (10, 5, 40, 35)
        );
        assert_eq!(
            rect_of((-20.0, 90.0), (150.0, 200.0), (100, 100)),
            (0, 90, 100, 10)
        );
    }
}
