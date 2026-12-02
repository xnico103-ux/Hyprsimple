//! Fond d'écran Wayland (Layer Shell, wl_shm).
//! Une surface par écran. Dessin uniquement quand la taille change :
//! aucun rendu, donc aucun CPU, tant que rien ne bouge.
use image::{imageops::FilterType, DynamicImage};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        client::{
            globals::registry_queue_init,
            protocol::{wl_output, wl_shm, wl_surface},
            Connection, Dispatch, QueueHandle,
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
    shm::{slot::SlotPool, Shm, ShmHandler},
};

struct Screen {
    output: wl_output::WlOutput,
    layer: LayerSurface,
    viewport: WpViewport,
    /// Taille logique donnée par le compositeur (tient compte de l'échelle).
    size: (u32, u32),
    /// Dernière config dessinée : logique + tampon, pour ne rien redessiner d'inutile.
    drawn: [u32; 4],
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

struct App {
    registry_state: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    shm: Shm,
    viewporter: SimpleGlobal<WpViewporter, 1>,
    pool: SlotPool,
    image: DynamicImage,
    screens: Vec<Screen>,
}

impl App {
    /// Résolution réelle (en pixels) de l'écran, rotation comprise.
    /// Le tampon est rendu à cette taille : net quelle que soit l'échelle
    /// (fractionnaire incluse), le compositeur l'ajuste via wp_viewport.
    fn native_size(&self, output: &wl_output::WlOutput) -> Option<(u32, u32)> {
        let info = self.output_state.info(output)?;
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

    fn draw(&mut self, i: usize) {
        let (lw, lh) = self.screens[i].size;
        if lw == 0 || lh == 0 {
            return;
        }
        let (w, h) = self
            .native_size(&self.screens[i].output)
            .unwrap_or((lw, lh));
        if self.screens[i].drawn == [lw, lh, w, h] {
            return;
        }
        let scaled = self
            .image
            .resize_to_fill(w, h, FilterType::Triangle)
            .to_rgba8();
        let Ok((buffer, canvas)) =
            self.pool
                .create_buffer(w as i32, h as i32, (w * 4) as i32, wl_shm::Format::Xrgb8888)
        else {
            eprintln!("impossible de créer le buffer");
            return;
        };
        // Xrgb8888 en little-endian : octets B, G, R, X.
        for (dst, src) in canvas
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(scaled.pixels())
        {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        }
        let screen = &self.screens[i];
        let layer = &screen.layer;
        screen.viewport.set_destination(lw as i32, lh as i32);
        layer.wl_surface().damage_buffer(0, 0, w as i32, h as i32);
        if buffer.attach_to(layer.wl_surface()).is_err() {
            eprintln!("impossible d'attacher le buffer");
            return;
        }
        layer.commit();
        self.screens[i].drawn = [lw, lh, w, h];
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
            size: (0, 0),
            drawn: [0; 4],
        });
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        // Changement de mode ou de rotation : le tampon doit suivre.
        if let Some(i) = self.screens.iter().position(|s| s.output == output) {
            self.draw(i);
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.screens.retain(|s| s.output != output);
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        self.screens
            .retain(|s| s.layer.wl_surface() != layer.wl_surface());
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
            self.screens[i].size = configure.new_size;
            self.draw(i);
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

fn main() {
    let Some(path) = std::env::args().nth(1) else {
        eprintln!("usage: hyprsimple-wallpaper <image>");
        std::process::exit(2);
    };
    let image = image::open(&path).unwrap_or_else(|e| {
        eprintln!("image illisible ({path}): {e}");
        std::process::exit(1);
    });

    let conn = Connection::connect_to_env().unwrap_or_else(|e| {
        eprintln!("pas de session Wayland: {e}");
        std::process::exit(1);
    });
    let (globals, mut queue) = registry_queue_init(&conn).expect("registre Wayland");
    let qh = queue.handle();

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor absent");
    let layer_shell = LayerShell::bind(&globals, &qh).expect("layer-shell absent");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm absent");
    let viewporter =
        SimpleGlobal::<WpViewporter, 1>::bind(&globals, &qh).expect("wp_viewporter absent");
    let pool = SlotPool::new(4096, &shm).expect("pool shm");

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        layer_shell,
        shm,
        viewporter,
        pool,
        image,
        screens: Vec::new(),
    };

    // Bloque jusqu'au prochain événement : 0 % CPU au repos.
    loop {
        if let Err(e) = queue.blocking_dispatch(&mut app) {
            eprintln!("connexion Wayland perdue: {e}");
            std::process::exit(1);
        }
    }
}
