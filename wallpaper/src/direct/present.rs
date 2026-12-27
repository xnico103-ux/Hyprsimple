//! Mise à l'écran d'une image sur une surface sans OpenGL.
use super::{Direct, Pending, RGB_FORMATS};
use crate::app::App;
use crate::frame::{Color, Data, Dmabuf, Frame, Matrix};
use crate::render::fit_geometry;
use protocols::config::Fit;
use smithay_client_toolkit::{
    compositor::FrameCallbackData,
    reexports::{
        client::{
            protocol::{wl_buffer, wl_shm, wl_surface},
            QueueHandle,
        },
        protocols::wp::{
            color_representation::v1::client::wp_color_representation_surface_v1::{
                Coefficients, Range, WpColorRepresentationSurfaceV1,
            },
            linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::Flags,
            viewporter::client::wp_viewport::WpViewport,
        },
    },
    shm::slot::SlotPool,
};
use std::os::fd::BorrowedFd;

/// La surface d'un écran en affichage direct.
pub struct Target<'a> {
    pub surface: &'a wl_surface::WlSurface,
    pub viewport: &'a WpViewport,
    /// Créé au premier tampon YUV ; retiré avant un tampon RGB (exigé par le protocole).
    pub color: &'a mut Option<WpColorRepresentationSurfaceV1>,
    /// Taille logique de la surface et taille native de l'écran.
    pub logical: (u32, u32),
    pub native: (u32, u32),
    pub fit: Fit,
}

/// Découpe de l'image (x, y, largeur, hauteur) selon `fit`, arrondie vers le bas au 1/256 : le
/// protocole coupe la connexion si elle dépasse le tampon d'un cheveu.
fn source_rect(image: (u32, u32), screen: (u32, u32), fit: Fit) -> [f64; 4] {
    let g = fit_geometry(image.0, image.1, screen.0, screen.1, fit);
    let [u0, v0, u1, v1] = g.uv.map(f64::from);
    let floor = |v: f64| (v * 256.0).floor() / 256.0;
    let (w, h) = (f64::from(image.0), f64::from(image.1));
    [
        floor(u0 * w),
        floor(v0 * h),
        floor((u1 - u0) * w),
        floor((v1 - v0) * h),
    ]
}

/// Attache `buffer` et le valide, avec un frame callback pour la suite.
pub fn present(
    t: Target,
    direct: &Direct,
    qh: &QueueHandle<App>,
    buffer: &wl_buffer::WlBuffer,
    size: (u32, u32),
    color: Option<Color>,
) {
    match (color, &direct.color) {
        (Some(c), Some(manager)) => {
            let tag = t
                .color
                .get_or_insert_with(|| manager.get_surface(t.surface, qh, ()));
            let matrix = match c.matrix {
                Matrix::Bt601 => Coefficients::Bt601,
                Matrix::Bt709 => Coefficients::Bt709,
                Matrix::Bt2020 => Coefficients::Bt2020,
            };
            let range = if c.full_range {
                Range::Full
            } else {
                Range::Limited
            };
            tag.set_coefficients_and_range(matrix, range);
        }
        _ => {
            if let Some(tag) = t.color.take() {
                tag.destroy();
            }
        }
    }
    let [x, y, w, h] = source_rect(size, t.native, t.fit);
    t.viewport.set_source(x, y, w, h);
    t.viewport
        .set_destination(t.logical.0 as i32, t.logical.1 as i32);
    t.surface.frame(qh, FrameCallbackData(t.surface.clone()));
    t.surface.attach(Some(buffer), 0, 0);
    t.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
    t.surface.commit();
}

impl Direct {
    /// Demande au compositeur un `wl_buffer` pour ce tampon GPU ; la réponse arrive en événement
    /// (un refus n'est ainsi pas une erreur de protocole).
    pub fn request(
        &self,
        qh: &QueueHandle<App>,
        surface: &wl_surface::WlSurface,
        size: (u32, u32),
        d: Dmabuf,
    ) {
        let Some(global) = &self.dmabuf else { return };
        let color = (!RGB_FORMATS.contains(&d.fourcc)).then_some(d.color);
        let params = global.create_params(
            qh,
            Pending {
                surface: surface.clone(),
                size,
                color,
                keep: d.keep,
            },
        );
        for (i, p) in d.planes.iter().enumerate() {
            // SAFETY: le descripteur appartient au tampon gardé en vie par `keep`.
            let fd = unsafe { BorrowedFd::borrow_raw(p.fd) };
            params.add(
                fd,
                i as u32,
                p.offset,
                p.pitch,
                (d.modifier >> 32) as u32,
                d.modifier as u32,
            );
        }
        params.create(size.0 as i32, size.1 as i32, d.fourcc, Flags::empty());
    }

    /// Copie les pixels d'une image dans un tampon partagé et l'affiche.
    pub fn show_pixels(
        &mut self,
        t: Target,
        qh: &QueueHandle<App>,
        frame: &Frame,
    ) -> Result<(), String> {
        let Data::Pixels { stride, rgba } = &frame.data else {
            return Err("pas de pixels".into());
        };
        let (w, h) = frame.size;
        let row = w as usize * 4;
        let pool = match &mut self.pool {
            Some(p) => p,
            None => self
                .pool
                .insert(SlotPool::new(row * h as usize, &self.shm).map_err(|e| e.to_string())?),
        };
        let (buffer, canvas) = pool
            .create_buffer(w as i32, h as i32, row as i32, wl_shm::Format::Xbgr8888)
            .map_err(|e| e.to_string())?;
        let src = (**rgba).as_ref();
        for (dst, line) in canvas.chunks_exact_mut(row).zip(src.chunks(*stride)) {
            dst.copy_from_slice(&line[..row]);
        }
        buffer.activate().map_err(|e| e.to_string())?;
        present(t, self, qh, buffer.wl_buffer(), frame.size, None);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crop_never_exceeds_the_picture() {
        for image in [(1920, 1080), (1280, 720), (641, 479), (3840, 1601)] {
            for screen in [(1920, 1080), (2560, 1440), (1080, 1920), (3440, 1440)] {
                let [x, y, w, h] = source_rect(image, screen, Fit::Fill);
                assert!(x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0);
                assert!(x + w <= f64::from(image.0) && y + h <= f64::from(image.1));
            }
        }
    }
}
