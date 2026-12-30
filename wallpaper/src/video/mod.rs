//! Vidéo via GStreamer, deux chemins :
//!
//! * **DMA-BUF zéro-copie** (préféré) : `uridecodebin ! vapostproc ! video/x-raw(memory:DMABuf)`.
//!   Le décodeur VA-API écrit dans un tampon GPU ; on l'importe tel quel en `EGLImage`
//!   (`EGL_EXT_image_dma_buf_import`) attachée à une texture `GL_TEXTURE_EXTERNAL_OES`.
//!   Aucune copie CPU, le pilote fait YUV→RGB.
//! * **Conversion GPU** (intermédiaire) : `vapostproc ! RGBA ! appsink` ; le pilote décode et convertit,
//!   seule la copie finale passe par le CPU. Utilisé quand le DMA-BUF ne se négocie pas.
//! * **Logiciel** (repli) : `videoconvert ! RGBA ! appsink`, copie CPU puis `glTexSubImage2D`.
//!
//! Les images sont ensuite remises soit au compositeur (`direct`), soit à OpenGL (`paint`).
//!
//! Le repli est automatique : plugin `va`/`vapostproc` absent, `hw_decode = false`, extensions EGL
//! manquantes, preroll en échec, ou import refusé par le pilote (format/modificateur).
mod frame;
mod pipeline;

use crate::content::{Content, Env};
use crate::frame::Frame;
use crate::render::Renderer;
use frame::{describe, Textures};
use gstreamer as gst;
use gstreamer::prelude::*;
use pipeline::{apply_hw_policy, build_pipeline, start_segment_loop, Path, Shared};
use protocols::config::Fit;
use protocols::{Health, Media};
use smithay_client_toolkit::reexports::calloop::ping::Ping;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

pub struct VideoContent {
    path: Path,
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    uri: String,
    wake: Option<Ping>,
    /// Dernière image décodée.
    latest: Option<gst::Sample>,
    version: u64,
    textures: Textures,
    paused: bool,
    max_fps: u32,
    /// Plus grande étendue des écrans qui l'affichent (pixels natifs).
    screen: (u32, u32),
}

/// Le chemin DMA-BUF est-il envisageable sur cette machine ?
fn dmabuf_possible(env: &Env) -> bool {
    env.hw_decode && env.zero_copy && gst::ElementFactory::find("vapostproc").is_some()
}

impl VideoContent {
    pub fn new(path: &str, env: &Env) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        apply_hw_policy(env.hw_decode);
        let abs = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let uri = gst::glib::filename_to_uri(&abs, None)
            .map_err(|e| e.to_string())?
            .to_string();

        let mut shared = Arc::new(Shared::default());
        let mut pipeline = None;
        let mut path = Path::Software;
        let has_vapostproc = gst::ElementFactory::find("vapostproc").is_some();
        let mut tries = Vec::new();
        if dmabuf_possible(env) {
            tries.push(Path::DmaBuf);
        }
        if env.hw_decode && has_vapostproc {
            tries.push(Path::GpuConvert);
        }
        for t in tries {
            // On préroule en pause : si le pipeline ne se négocie pas, on passe au chemin suivant.
            let attempt = build_pipeline(&uri, t, &shared, &env.wake).and_then(|p| {
                p.set_state(gst::State::Paused).map_err(|e| e.to_string())?;
                let (res, _, _) = p.state(gst::ClockTime::from_seconds(4));
                if res.is_err() || shared.failed.load(Ordering::Acquire) {
                    let _ = p.set_state(gst::State::Null);
                    return Err("préroll impossible".to_string());
                }
                Ok(p)
            });
            match attempt {
                Ok(p) => {
                    eprintln!("vidéo: chemin actif : {}", t.label());
                    pipeline = Some(p);
                    path = t;
                    break;
                }
                Err(e) => {
                    eprintln!("vidéo: chemin « {} » indisponible ({e})", t.label());
                    shared = Arc::new(Shared::default());
                }
            }
        }
        let pipeline = match pipeline {
            Some(p) => p,
            None => {
                eprintln!("vidéo: chemin actif : {}", Path::Software.label());
                let p = build_pipeline(&uri, Path::Software, &shared, &env.wake)?;
                p.set_state(gst::State::Paused).map_err(|e| e.to_string())?;
                p
            }
        };
        start_segment_loop(&pipeline, &shared);
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            path,
            pipeline,
            shared,
            uri,
            wake: env.wake.clone(),
            latest: None,
            version: 0,
            textures: Textures::default(),
            paused: false,
            max_fps: u32::MAX,
            screen: (0, 0),
        })
    }

    /// Passe au chemin suivant, moins économe (reprise au début) : DMA-BUF, puis conversion GPU,
    /// puis logiciel.
    fn fall_back(&mut self, why: &str) {
        let next = match self.path {
            Path::DmaBuf => Path::GpuConvert,
            _ => Path::Software,
        };
        eprintln!("vidéo: {why} — repli : {}", next.label());
        let _ = self.pipeline.set_state(gst::State::Null);
        self.path = next;
        self.latest = None;
        self.shared = Arc::new(Shared::default());
        match build_pipeline(&self.uri, next, &self.shared, &self.wake) {
            Ok(p) => {
                // Préroll, puis boucle sans coupure (sinon un seek avec vidage à chaque tour).
                let _ = p.set_state(gst::State::Paused);
                start_segment_loop(&p, &self.shared);
                if !self.paused {
                    let _ = p.set_state(gst::State::Playing);
                }
                pipeline::set_max_rate(&p, self.max_fps);
                pipeline::limit_size(&p, self.screen);
                self.pipeline = p;
            }
            Err(e) => eprintln!("vidéo: repli impossible: {e}"),
        }
    }
}

impl Content for VideoContent {
    fn update(&mut self, _: Option<&glow::Context>, _: Instant) {
        if self.shared.failed.load(Ordering::Acquire) && self.path != Path::Software {
            return self.fall_back("erreur du pipeline matériel");
        }
        if !self.shared.new_frame.swap(false, Ordering::AcqRel) {
            return;
        }
        if let Some(sample) = self.shared.sample.lock().unwrap().take() {
            self.latest = Some(sample);
            self.version += 1;
        }
    }

    fn info(&self) -> Media {
        let (decoder, size) = pipeline::decoder(&self.pipeline).unzip();
        // Erreur sans chemin de repli restant, ou aucun décodeur pour ce fichier.
        let broken = self.path == Path::Software && self.shared.failed.load(Ordering::Acquire);
        let health = match &decoder {
            _ if broken => Health::Broken,
            None => Health::Broken,
            Some(d) if d.hardware && self.path != Path::Software => Health::Hardware,
            Some(_) => Health::Software,
        };
        Media {
            size: size.flatten(),
            decoder,
            route: Some(self.path.label().into()),
            health: Some(health),
        }
    }

    fn version(&self) -> u64 {
        self.version
    }

    fn has_frames(&self) -> bool {
        true
    }

    fn frame(&mut self) -> Option<Frame> {
        match describe(self.latest.as_ref()?, self.path) {
            Ok(frame) => Some(frame),
            Err(e) => {
                if self.path != Path::Software {
                    self.fall_back(&e);
                }
                None
            }
        }
    }

    fn paint(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, _: Instant) {
        if self.textures.version != self.version {
            if let Some(frame) = self.frame() {
                if let Err(e) = self.textures.load(gl, r.importer, frame) {
                    if self.path != Path::Software {
                        self.fall_back(&e);
                    }
                }
                self.textures.version = self.version;
            }
        }
        match self.textures.current() {
            Some((t, true)) => r.draw_external(gl, t, self.textures.size, view, fit),
            Some((t, false)) => r.draw_texture(gl, t, self.textures.size, view, fit),
            None => r.clear(gl),
        }
    }

    fn next_change(&mut self, now: Instant) -> Option<Instant> {
        if self.paused {
            return None;
        }
        if self.shared.eos.swap(false, Ordering::AcqRel) {
            // Boucle : retour au début, sans vidage si la lecture est par segment.
            if self.shared.segment.load(Ordering::Acquire) {
                let _ = self.pipeline.seek(
                    1.0,
                    gst::SeekFlags::SEGMENT,
                    gst::SeekType::Set,
                    gst::ClockTime::ZERO,
                    gst::SeekType::None,
                    gst::ClockTime::NONE,
                );
            } else {
                let _ = self.pipeline.seek_simple(
                    gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                    gst::ClockTime::ZERO,
                );
            }
        }
        // Un pipeline matériel en erreur ne produit plus d'image : il faut quand même repasser
        // par `update` pour passer au chemin suivant.
        let broken = self.path != Path::Software && self.shared.failed.load(Ordering::Acquire);
        (broken || self.shared.new_frame.load(Ordering::Acquire)).then_some(now)
    }

    fn set_paused(&mut self, paused: bool, _: Instant) {
        self.paused = paused;
        self.shared.paused.store(paused, Ordering::Relaxed);
        if !paused {
            *self.shared.last_sample.lock().unwrap() = None;
        }
        let _ = self.pipeline.set_state(if paused {
            gst::State::Paused
        } else {
            gst::State::Playing
        });
    }

    fn set_max_fps(&mut self, fps: u32) {
        self.max_fps = fps;
        pipeline::set_max_rate(&self.pipeline, fps);
    }

    fn set_screen_size(&mut self, screen: (u32, u32)) {
        if self.screen != screen {
            self.screen = screen;
            pipeline::limit_size(&self.pipeline, screen);
        }
    }

    fn destroy(&mut self, gl: Option<&glow::Context>) {
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(gl) = gl {
            self.textures.destroy(gl);
        }
        self.latest = None;
    }
}
