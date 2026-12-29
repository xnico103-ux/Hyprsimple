//! Image fixe : un seul envoi à la carte graphique, puis plus aucun travail.
use super::Content;
use crate::render::{self, Renderer};
use glow::HasContext;
use protocols::config::Fit;
use protocols::Media;
use std::time::Instant;

pub struct ImageContent {
    tex: glow::Texture,
    size: (u32, u32),
    /// Résolution du fichier, avant une éventuelle réduction à la limite du GPU.
    source: (u32, u32),
}

impl ImageContent {
    fn from_rgba(gl: &glow::Context, w: u32, h: u32, rgba: &[u8]) -> Result<Self, String> {
        let tex = render::new_texture(gl)?;
        render::upload(gl, tex, (0, 0), (w, h), rgba);
        Ok(Self {
            tex,
            size: (w, h),
            source: (w, h),
        })
    }
}

impl Content for ImageContent {
    fn paint(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, _: Instant) {
        r.draw_texture(gl, self.tex, self.size, view, fit);
    }
    fn info(&self) -> Media {
        Media {
            size: Some(self.source),
            ..Media::default()
        }
    }
    fn next_change(&mut self, _: Instant) -> Option<Instant> {
        None
    }
    fn destroy(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            unsafe { gl.delete_texture(self.tex) };
        }
    }
}

pub(super) fn is_webp(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".webp")
}

/// Réduit une image trop grande pour la limite de texture du GPU.
pub(super) fn clamp_size(img: image::RgbaImage, max: u32) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    if w <= max && h <= max {
        return img;
    }
    let k = max as f32 / w.max(h) as f32;
    image::imageops::resize(
        &img,
        ((w as f32 * k) as u32).max(1),
        ((h as f32 * k) as u32).max(1),
        image::imageops::FilterType::Triangle,
    )
}

/// Ouvre une image en appliquant son orientation EXIF (photos de téléphone : sinon elles s'affichent couchées).
fn open_oriented(path: &str) -> Result<image::DynamicImage, String> {
    use image::ImageDecoder;
    let mut dec = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_decoder()
        .map_err(|e| e.to_string())?;
    // Une orientation illisible n'empêche pas d'afficher l'image.
    let orientation = dec.orientation().ok();
    let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img)
}

pub fn load(gl: &glow::Context, max_texture: u32, path: &str) -> Result<ImageContent, String> {
    let full = open_oriented(path)?.into_rgba8();
    let source = full.dimensions();
    let img = clamp_size(full, max_texture);
    let (w, h) = img.dimensions();
    // Les pixels CPU sont libérés dès l'envoi à la carte graphique.
    let content = ImageContent::from_rgba(gl, w, h, img.as_raw())?;
    Ok(ImageContent { source, ..content })
}
