//! Sources de contenu : fond uni, image fixe, WebP animé, shader GLSL, vidéo.
//!
//! Chaque source dit *quand* elle a besoin d'être redessinée (`next_due`) :
//! une image fixe ne demande qu'un rendu, puis `None` pour toujours (0 % CPU).
use crate::render::{self, Renderer};
use glow::HasContext;
use image::{codecs::webp::WebPDecoder, AnimationDecoder};
use protocols::config::{Fit, Kind, Source};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub trait Content {
    /// Dessine l'état courant. `now` sert aux animations.
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, now: Instant);
    /// Prochain instant où un nouveau rendu est utile ; `None` = rien à faire.
    fn next_due(&mut self, now: Instant) -> Option<Instant>;
    fn set_paused(&mut self, _paused: bool, _now: Instant) {}
    /// Libère les ressources GL.
    fn destroy(&mut self, gl: &glow::Context);
}

/// Ce dont les sources ont besoin de l'extérieur.
#[derive(Clone)]
#[cfg_attr(not(feature = "video"), allow(dead_code))]
pub struct Env {
    /// Réveille la boucle d'événements (vidéo : nouvelle image prête).
    pub wake: Option<smithay_client_toolkit::reexports::calloop::ping::Ping>,
    pub hw_decode: bool,
    /// Import DMA-BUF zéro-copie, si le pilote EGL le permet.
    pub dmabuf: Option<crate::egl::DmabufImporter>,
}

/// Construit la source ; toute erreur donne un fond uni (jamais de panique).
pub fn load(gl: &glow::Context, r: &Renderer, src: &Source, env: &Env) -> Box<dyn Content> {
    let Some(kind) = src.resolved_kind() else {
        return Box::new(Solid);
    };
    let path = src.path.as_deref().unwrap_or_default();
    let res: Result<Box<dyn Content>, String> = match kind {
        Kind::Shader => ShaderContent::new(gl, path).map(|c| Box::new(c) as _),
        Kind::Video => load_video(gl, path, env),
        _ => load_image(gl, r, path),
    };
    res.unwrap_or_else(|e| {
        eprintln!("source illisible ({path}): {e} — fond uni");
        Box::new(Solid)
    })
}

#[cfg(feature = "video")]
fn load_video(gl: &glow::Context, path: &str, env: &Env) -> Result<Box<dyn Content>, String> {
    crate::video::VideoContent::new(gl, path, env).map(|c| Box::new(c) as _)
}
#[cfg(not(feature = "video"))]
fn load_video(_: &glow::Context, _: &str, _: &Env) -> Result<Box<dyn Content>, String> {
    Err("compilé sans la feature « video »".into())
}

// ───────────────────────── fond uni ─────────────────────────

pub struct Solid;
impl Content for Solid {
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, _: (u32, u32), _: Fit, _: Instant) {
        r.clear(gl);
    }
    fn next_due(&mut self, _: Instant) -> Option<Instant> {
        None
    }
    fn destroy(&mut self, _: &glow::Context) {}
}

// ───────────────────────── image fixe ─────────────────────────

pub struct ImageContent {
    tex: glow::Texture,
    size: (u32, u32),
}

impl ImageContent {
    fn from_rgba(gl: &glow::Context, w: u32, h: u32, rgba: &[u8]) -> Result<Self, String> {
        let tex = render::new_texture(gl)?;
        render::upload(gl, tex, (0, 0), (w, h), rgba);
        Ok(Self { tex, size: (w, h) })
    }
}

impl Content for ImageContent {
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, _: Instant) {
        r.draw_texture(gl, self.tex, self.size, view, fit);
    }
    fn next_due(&mut self, _: Instant) -> Option<Instant> {
        None
    }
    fn destroy(&mut self, gl: &glow::Context) {
        unsafe { gl.delete_texture(self.tex) };
    }
}

fn is_webp(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".webp")
}

/// Réduit une image trop grande pour la limite de texture du GPU.
fn clamp_size(img: image::RgbaImage, max: u32) -> image::RgbaImage {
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

fn load_image(gl: &glow::Context, r: &Renderer, path: &str) -> Result<Box<dyn Content>, String> {
    if is_webp(path) {
        let bytes: Arc<[u8]> = std::fs::read(path).map_err(|e| e.to_string())?.into();
        let dec = WebPDecoder::new(Cursor::new(bytes.clone())).map_err(|e| e.to_string())?;
        if dec.has_animation() {
            return AnimContent::new(gl, bytes, r.max_texture).map(|c| Box::new(c) as _);
        }
    }
    let img = clamp_size(open_oriented(path)?.into_rgba8(), r.max_texture);
    let (w, h) = img.dimensions();
    // Les pixels CPU sont libérés dès l'envoi à la carte graphique.
    Ok(Box::new(ImageContent::from_rgba(gl, w, h, img.as_raw())?))
}

// ───────────────────────── WebP animé ─────────────────────────

/// Délai d'une frame. Les valeurs < 10 ms (fréquentes, « 0 ») deviennent 100 ms,
/// comme dans les navigateurs, pour ne jamais tourner à plein régime.
pub fn frame_delay(numer_ms: u32, denom: u32) -> Duration {
    let ms = numer_ms.checked_div(denom).unwrap_or(0);
    Duration::from_millis(if ms < 10 { 100 } else { u64::from(ms) })
}

type FrameIter = Box<dyn Iterator<Item = image::ImageResult<image::Frame>>>;

pub struct AnimContent {
    bytes: Arc<[u8]>,
    frames: FrameIter,
    tex: glow::Texture,
    size: (u32, u32),
    max_texture: u32,
    deadline: Option<Instant>,
    paused: bool,
    /// Le premier rendu n'a pas encore eu lieu.
    fresh: bool,
}

fn open_frames(bytes: &Arc<[u8]>) -> Result<FrameIter, String> {
    let dec = WebPDecoder::new(Cursor::new(bytes.clone())).map_err(|e| e.to_string())?;
    Ok(Box::new(dec.into_frames()))
}

impl AnimContent {
    fn new(gl: &glow::Context, bytes: Arc<[u8]>, max_texture: u32) -> Result<Self, String> {
        let frames = open_frames(&bytes)?;
        Ok(Self {
            bytes,
            frames,
            tex: render::new_texture(gl)?,
            size: (0, 0),
            max_texture,
            deadline: None,
            paused: false,
            fresh: true,
        })
    }

    /// Décode et envoie la frame suivante ; revient au début en fin d'animation.
    fn advance(&mut self, gl: &glow::Context, now: Instant) {
        let frame = match self.frames.next() {
            Some(Ok(f)) => f,
            Some(Err(e)) => {
                eprintln!("frame WebP illisible: {e}");
                self.deadline = Some(now + Duration::from_secs(1));
                return;
            }
            None => match open_frames(&self.bytes) {
                Ok(f) => {
                    self.frames = f;
                    return self.advance(gl, now);
                }
                Err(e) => {
                    eprintln!("WebP: {e}");
                    self.deadline = None;
                    return;
                }
            },
        };
        let (n, d) = frame.delay().numer_denom_ms();
        let img = clamp_size(frame.into_buffer(), self.max_texture);
        let dim = img.dimensions();
        render::upload(gl, self.tex, self.size, dim, img.as_raw());
        self.size = dim;
        self.deadline = Some(now + frame_delay(n, d));
    }
}

impl Content for AnimContent {
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, now: Instant) {
        if self.fresh || (!self.paused && self.deadline.is_some_and(|d| now >= d)) {
            self.fresh = false;
            self.advance(gl, now);
        }
        r.draw_texture(gl, self.tex, self.size, view, fit);
    }
    fn next_due(&mut self, now: Instant) -> Option<Instant> {
        if self.paused {
            None
        } else if self.fresh {
            Some(now)
        } else {
            self.deadline
        }
    }
    fn set_paused(&mut self, paused: bool, now: Instant) {
        self.paused = paused;
        if !paused {
            self.deadline = Some(now);
        }
    }
    fn destroy(&mut self, gl: &glow::Context) {
        unsafe { gl.delete_texture(self.tex) };
    }
}

// ───────────────────────── shader GLSL ─────────────────────────

/// Complète le source utilisateur (GLSL ES 1.00).
/// - style Shadertoy (`mainImage`) : on ajoute précision, `iResolution`, `iTime` et `main` ;
/// - sinon (`void main`) : le fichier est pris tel quel, avec seulement une précision par défaut
///   s'il n'en déclare aucune ; il peut déclarer lui-même `uniform vec3 iResolution; uniform float iTime;`.
pub fn wrap_fragment(user: &str) -> String {
    let precision = if user.contains("precision ") {
        ""
    } else {
        "precision highp float;\n"
    };
    if user.contains("mainImage") {
        format!(
            "{precision}uniform vec3 iResolution;\nuniform float iTime;\n#line 1\n{user}\n\
             void main() {{ vec4 c = vec4(0.0); mainImage(c, gl_FragCoord.xy); gl_FragColor = vec4(c.rgb, 1.0); }}\n"
        )
    } else {
        format!("{precision}#line 1\n{user}\n")
    }
}

pub struct ShaderContent {
    prog: glow::Program,
    time: Option<glow::UniformLocation>,
    res: Option<glow::UniformLocation>,
    /// Temps déjà écoulé hors pause, et début de la période en cours.
    acc: Duration,
    running_since: Option<Instant>,
    paused: bool,
}

impl ShaderContent {
    fn new(gl: &glow::Context, path: &str) -> Result<Self, String> {
        let user = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let prog = render::compile(gl, render::VERT_FULL, &wrap_fragment(&user))
            .map_err(|log| format!("compilation du shader:\n{log}"))?;
        unsafe {
            Ok(Self {
                time: gl.get_uniform_location(prog, "iTime"),
                res: gl.get_uniform_location(prog, "iResolution"),
                prog,
                acc: Duration::ZERO,
                running_since: None,
                paused: false,
            })
        }
    }
    fn elapsed(&self, now: Instant) -> f32 {
        let run = self
            .running_since
            .map_or(Duration::ZERO, |s| now.saturating_duration_since(s));
        (self.acc + run).as_secs_f32()
    }
}

impl Content for ShaderContent {
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), _: Fit, now: Instant) {
        if !self.paused {
            self.running_since.get_or_insert(now);
        }
        unsafe {
            gl.use_program(Some(self.prog));
            gl.uniform_1_f32(self.time.as_ref(), self.elapsed(now));
            gl.uniform_3_f32(self.res.as_ref(), view.0 as f32, view.1 as f32, 1.0);
        }
        r.draw_full(gl, self.prog);
    }
    fn next_due(&mut self, now: Instant) -> Option<Instant> {
        // Animation continue : la cadence est plafonnée par fps (voir main).
        (!self.paused).then_some(now)
    }
    fn set_paused(&mut self, paused: bool, now: Instant) {
        self.paused = paused;
        if paused {
            if let Some(s) = self.running_since.take() {
                self.acc += now.saturating_duration_since(s);
            }
        } else {
            self.running_since = Some(now);
        }
    }
    fn destroy(&mut self, gl: &glow::Context) {
        unsafe { gl.delete_program(self.prog) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiny_delays_become_100ms() {
        assert_eq!(frame_delay(0, 1), Duration::from_millis(100));
        assert_eq!(frame_delay(5, 1), Duration::from_millis(100));
        assert_eq!(frame_delay(40, 1), Duration::from_millis(40));
        assert_eq!(frame_delay(1000, 2), Duration::from_millis(500));
        assert_eq!(frame_delay(40, 0), Duration::from_millis(100));
    }

    #[test]
    fn shadertoy_shader_is_wrapped() {
        let s = wrap_fragment(
            "void mainImage(out vec4 c, in vec2 p){ c = vec4(p / iResolution.xy, 0., 1.); }",
        );
        assert!(s.contains("uniform float iTime;"));
        assert!(s.contains("void main()"));
        assert!(s.starts_with("precision highp float;"));
    }

    #[test]
    fn raw_shader_is_left_alone() {
        let src = "precision mediump float;\nvoid main(){ gl_FragColor = vec4(1.); }";
        let s = wrap_fragment(src);
        assert!(!s.contains("mainImage") && !s.contains("uniform float iTime"));
        assert_eq!(s.matches("precision").count(), 1);
    }
}
