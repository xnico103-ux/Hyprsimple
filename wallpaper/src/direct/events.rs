//! Réponses du compositeur aux protocoles de l'affichage direct.
use super::Direct;
use crate::app::App;
use crate::frame::{Color, Keep, Matrix};
use smithay_client_toolkit::{
    reexports::{
        client::{
            event_created_child,
            protocol::{wl_buffer, wl_surface},
            Connection, Dispatch, Proxy, QueueHandle, WEnum,
        },
        protocols::wp::{
            color_representation::v1::client::{
                wp_color_representation_manager_v1::{self, WpColorRepresentationManagerV1},
                wp_color_representation_surface_v1::{
                    Coefficients, Range, WpColorRepresentationSurfaceV1,
                },
            },
            linux_dmabuf::zv1::client::{
                zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
                zwp_linux_dmabuf_v1::{self, ZwpLinuxDmabufV1},
            },
        },
    },
    shm::{Shm, ShmHandler},
};
use std::sync::Mutex;

/// Demande de tampon en cours : où l'afficher une fois créé.
pub struct Pending {
    pub surface: wl_surface::WlSurface,
    pub size: (u32, u32),
    pub color: Option<Color>,
    pub keep: Keep,
}

/// Le tampon d'origine reste en vie jusqu'à ce que le compositeur rende le `wl_buffer`.
#[derive(Default)]
pub struct Held(Mutex<Option<Keep>>);

impl Dispatch<ZwpLinuxDmabufV1, ()> for App {
    fn event(
        app: &mut App,
        _: &ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let zwp_linux_dmabuf_v1::Event::Modifier {
            format,
            modifier_hi,
            modifier_lo,
        } = event
        {
            let modifier = (u64::from(modifier_hi) << 32) | u64::from(modifier_lo);
            app.direct.formats.insert((format, modifier));
        }
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, Pending> for App {
    fn event(
        app: &mut App,
        params: &ZwpLinuxBufferParamsV1,
        event: zwp_linux_buffer_params_v1::Event,
        pending: &Pending,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        match event {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => {
                if let Some(held) = buffer.data::<Held>() {
                    *held.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(pending.keep.clone());
                }
                app.buffer_ready(pending, buffer);
            }
            zwp_linux_buffer_params_v1::Event::Failed => app.direct_refused(&pending.surface),
            _ => {}
        }
        params.destroy();
    }

    event_created_child!(App, ZwpLinuxBufferParamsV1, [
        zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE => (wl_buffer::WlBuffer, Held::default()),
    ]);
}

impl Dispatch<wl_buffer::WlBuffer, Held> for App {
    fn event(
        _: &mut App,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        held: &Held,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        if let wl_buffer::Event::Release = event {
            held.0.lock().unwrap_or_else(|e| e.into_inner()).take();
            buffer.destroy();
        }
    }
}

impl Dispatch<WpColorRepresentationManagerV1, ()> for App {
    fn event(
        app: &mut App,
        _: &WpColorRepresentationManagerV1,
        event: wp_color_representation_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        let wp_color_representation_manager_v1::Event::SupportedCoefficientsAndRanges {
            coefficients: WEnum::Value(c),
            range: WEnum::Value(r),
        } = event
        else {
            return;
        };
        let matrix = match c {
            Coefficients::Bt601 => Matrix::Bt601,
            Coefficients::Bt709 => Matrix::Bt709,
            Coefficients::Bt2020 => Matrix::Bt2020,
            _ => return,
        };
        app.direct.colors.insert((matrix, r == Range::Full));
    }
}

smithay_client_toolkit::reexports::client::delegate_noop!(App: WpColorRepresentationSurfaceV1);

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        let Direct { shm, .. } = &mut self.direct;
        shm
    }
}
