//! WebP animé : les frames sont décodées une à une, au rythme de l'animation.
use super::image::clamp_size;
use super::Content;
use crate::render::{self, Renderer};
use glow::HasContext;
use image::{codecs::webp::WebPDecoder, AnimationDecoder};
use protocols::config::Fit;
use protocols::{Health, Media};
use std::io::Cursor;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    version: u64,
}

fn open_frames(bytes: &Arc<[u8]>) -> Result<FrameIter, String> {
    let dec = WebPDecoder::new(Cursor::new(bytes.clone())).map_err(|e| e.to_string())?;
    Ok(Box::new(dec.into_frames()))
}

impl AnimContent {
    pub fn new(gl: &glow::Context, bytes: Arc<[u8]>, max_texture: u32) -> Result<Self, String> {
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
            version: 0,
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
        self.version += 1;
        self.deadline = Some(now + frame_delay(n, d));
    }
}

impl Content for AnimContent {
    fn update(&mut self, gl: Option<&glow::Context>, now: Instant) {
        let Some(gl) = gl else { return };
        if self.fresh || (!self.paused && self.deadline.is_some_and(|d| now >= d)) {
            self.fresh = false;
            self.advance(gl, now);
        }
    }
    fn info(&self) -> Media {
        Media {
            size: (self.size != (0, 0)).then_some(self.size),
            // Les images WebP sont décodées par le processeur.
            health: Some(Health::Software),
            ..Media::default()
        }
    }
    fn version(&self) -> u64 {
        self.version
    }
    fn paint(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, _: Instant) {
        r.draw_texture(gl, self.tex, self.size, view, fit);
    }
    fn next_change(&mut self, now: Instant) -> Option<Instant> {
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
    fn destroy(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            unsafe { gl.delete_texture(self.tex) };
        }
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
}
