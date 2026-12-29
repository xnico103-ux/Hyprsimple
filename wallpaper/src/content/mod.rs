//! Sources de contenu : fond uni, image fixe, WebP animé, shader GLSL, vidéo.
//!
//! Un contenu peut être affiché par plusieurs écrans : `update` l'avance, `paint` le dessine.
//! Il dit *quand* il change (`next_change`) : une image fixe répond `None` pour toujours (0 % CPU).
mod anim;
mod image;
mod shader;

use crate::frame::Frame;
use crate::render::Renderer;
use ::image::codecs::webp::WebPDecoder;
use protocols::config::{Fit, Kind, Source};
use protocols::Media;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Instant;

pub trait Content {
    /// Avance au contenu le plus récent (frame d'animation, image vidéo décodée).
    fn update(&mut self, _gl: Option<&glow::Context>, _now: Instant) {}
    /// Change à chaque nouvelle image : un écran qui en affiche une ancienne doit se redessiner.
    fn version(&self) -> u64 {
        0
    }
    /// Le contenu produit des images que le compositeur peut recevoir tel quel (vidéo).
    fn has_frames(&self) -> bool {
        false
    }
    /// L'image courante, pour l'affichage direct.
    fn frame(&mut self) -> Option<Frame> {
        None
    }
    /// Dessine l'état courant sur la surface active.
    fn paint(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, now: Instant);
    /// Résolution et décodage, pour l'interface de réglages.
    fn info(&self) -> Media {
        Media::default()
    }
    /// Prochain instant où un nouveau rendu est utile ; `None` = rien à faire.
    fn next_change(&mut self, _now: Instant) -> Option<Instant> {
        None
    }
    fn set_paused(&mut self, _paused: bool, _now: Instant) {}
    /// Cadence la plus élevée demandée par les écrans qui l'affichent.
    fn set_max_fps(&mut self, _fps: u32) {}
    /// Étendue (largeur, hauteur maximales) des écrans qui l'affichent, en pixels natifs.
    fn set_screen_size(&mut self, _size: (u32, u32)) {}
    /// Libère les ressources GL.
    fn destroy(&mut self, _gl: Option<&glow::Context>) {}
}

/// Ce dont les sources ont besoin de l'extérieur.
#[derive(Clone)]
#[cfg_attr(not(feature = "video"), allow(dead_code))]
pub struct Env {
    /// Réveille la boucle d'événements (vidéo : nouvelle image prête).
    pub wake: Option<smithay_client_toolkit::reexports::calloop::ping::Ping>,
    pub hw_decode: bool,
    /// Le compositeur ou le pilote EGL sait recevoir un tampon DMA-BUF.
    pub zero_copy: bool,
}

/// OpenGL, quand il est chargé.
#[derive(Clone, Copy)]
pub struct Gfx<'a> {
    pub gl: &'a glow::Context,
    pub r: &'a Renderer,
}

/// Fond uni : couleur de repli quand il n'y a pas de source, ou qu'elle est illisible.
struct Solid;
impl Content for Solid {
    fn paint(&mut self, gl: &glow::Context, r: &Renderer, _: (u32, u32), _: Fit, _: Instant) {
        r.clear(gl);
    }
}

/// Construit la source ; toute erreur donne un fond uni (jamais de panique) et `false`.
/// Seule la vidéo se charge sans OpenGL.
pub fn load(gfx: Option<Gfx>, src: &Source, env: &Env) -> (Box<dyn Content>, bool) {
    let Some(kind) = src.resolved_kind() else {
        return (Box::new(Solid), true);
    };
    let path = src.path.as_deref().unwrap_or_default();
    let res: Result<Box<dyn Content>, String> = match (kind, gfx) {
        (Kind::Video, _) => load_video(path, env),
        (_, None) => Err("OpenGL indisponible".into()),
        (Kind::Shader, Some(g)) => shader::ShaderContent::new(g.gl, path).map(|c| Box::new(c) as _),
        (_, Some(g)) => load_picture(g, path),
    };
    match res {
        Ok(content) => (content, true),
        Err(e) => {
            eprintln!("source illisible ({path}): {e} — fond uni");
            (Box::new(Solid), false)
        }
    }
}

/// Image fixe ou WebP animé.
fn load_picture(g: Gfx, path: &str) -> Result<Box<dyn Content>, String> {
    if image::is_webp(path) {
        let bytes: Arc<[u8]> = std::fs::read(path).map_err(|e| e.to_string())?.into();
        let dec = WebPDecoder::new(Cursor::new(bytes.clone())).map_err(|e| e.to_string())?;
        if dec.has_animation() {
            return anim::AnimContent::new(g.gl, bytes, g.r.max_texture).map(|c| Box::new(c) as _);
        }
    }
    image::load(g.gl, g.r.max_texture, path).map(|c| Box::new(c) as _)
}

#[cfg(feature = "video")]
fn load_video(path: &str, env: &Env) -> Result<Box<dyn Content>, String> {
    crate::video::VideoContent::new(path, env).map(|c| Box::new(c) as _)
}
#[cfg(not(feature = "video"))]
fn load_video(_: &str, _: &Env) -> Result<Box<dyn Content>, String> {
    Err("compilé sans la feature « video »".into())
}
