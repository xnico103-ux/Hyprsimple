//! Vidéo via GStreamer : `uridecodebin ! videoconvert ! RGBA ! appsink`.
//!
//! Décodage matériel : `uridecodebin` choisit lui-même un décodeur VA-API (plugin `va`,
//! éléments `va*dec`) s'il existe et que `hw_decode` est vrai ; sinon on baisse leur rang à
//! « aucun » et c'est le décodage logiciel (libav) qui sert.
//!
//! ⚠ Limite connue : les images décodées sont **copiées** en mémoire système puis envoyées en
//! texture GL. Le zéro-copie DMA-BUF (`EGL_EXT_image_dma_buf_import` + `GL_OES_EGL_image`)
//! n'est PAS implémenté : c'est l'étape suivante.
use crate::render::{self, Renderer};
use crate::source::{Content, Env};
use glow::HasContext;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use protocols::config::Fit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
struct Shared {
    sample: Mutex<Option<gst::Sample>>,
    new_frame: AtomicBool,
    eos: AtomicBool,
}

pub struct VideoContent {
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    tex: glow::Texture,
    size: (u32, u32),
    has_frame: bool,
    paused: bool,
}

fn apply_hw_policy(hw: bool) {
    let reg = gst::Registry::get();
    let va_features: Vec<_> = ["va", "vaapi"]
        .iter()
        .flat_map(|p| reg.features_by_plugin(p))
        .collect();
    if hw {
        let names: Vec<_> = va_features.iter().map(|f| f.name().to_string()).collect();
        if names.is_empty() {
            eprintln!("vidéo: aucun plugin VA-API, décodage logiciel");
        } else {
            eprintln!("vidéo: éléments VA-API disponibles: {}", names.join(", "));
        }
    } else {
        for f in &va_features {
            f.set_rank(gst::Rank::NONE);
        }
    }
}

impl VideoContent {
    pub fn new(gl: &glow::Context, path: &str, env: &Env) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        apply_hw_policy(env.hw_decode);
        let abs = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let uri = gst::glib::filename_to_uri(&abs, None).map_err(|e| e.to_string())?;

        let pipeline = gst::parse::launch(
            "uridecodebin name=src caps=video/x-raw ! videoconvert ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 sync=true",
        )
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "pipeline inattendu".to_string())?;
        pipeline
            .by_name("src")
            .ok_or("uridecodebin absent")?
            .set_property("uri", uri.as_str());
        let sink = pipeline
            .by_name("sink")
            .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
            .ok_or("appsink absent")?;

        let shared = Arc::new(Shared::default());
        let (s2, wake) = (shared.clone(), env.wake.clone());
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    if let Ok(sample) = sink.pull_sample() {
                        *s2.sample.lock().unwrap() = Some(sample);
                        s2.new_frame.store(true, Ordering::Release);
                        if let Some(w) = &wake {
                            w.ping();
                        }
                    }
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let (s3, wake) = (shared.clone(), env.wake.clone());
        pipeline
            .bus()
            .ok_or("pas de bus")?
            .set_sync_handler(move |_, msg| {
                match msg.view() {
                    gst::MessageView::Eos(_) => {
                        s3.eos.store(true, Ordering::Release);
                        if let Some(w) = &wake {
                            w.ping();
                        }
                    }
                    gst::MessageView::Error(e) => {
                        eprintln!("vidéo: {} ({:?})", e.error(), e.debug())
                    }
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        Ok(Self {
            pipeline,
            shared,
            tex: render::new_texture(gl)?,
            size: (0, 0),
            has_frame: false,
            paused: false,
        })
    }

    /// Envoie la dernière image décodée à la texture.
    fn upload_latest(&mut self, gl: &glow::Context) {
        if !self.shared.new_frame.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(sample) = self.shared.sample.lock().unwrap().take() else {
            return;
        };
        let (Some(buf), Some(caps)) = (sample.buffer(), sample.caps()) else {
            return;
        };
        let Ok(info) = gst_video::VideoInfo::from_caps(caps) else {
            return;
        };
        let Ok(frame) = gst_video::VideoFrameRef::from_buffer_ref_readable(buf, &info) else {
            return;
        };
        let (w, h) = (frame.width(), frame.height());
        let stride = frame.plane_stride()[0] as usize;
        let Ok(data) = frame.plane_data(0) else {
            return;
        };
        let row = w as usize * 4;
        if stride == row {
            render::upload(gl, self.tex, self.size, (w, h), &data[..row * h as usize]);
        } else {
            let mut packed = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                packed.extend_from_slice(&data[y * stride..y * stride + row]);
            }
            render::upload(gl, self.tex, self.size, (w, h), &packed);
        }
        self.size = (w, h);
        self.has_frame = true;
    }
}

impl Content for VideoContent {
    fn draw(&mut self, gl: &glow::Context, r: &Renderer, view: (u32, u32), fit: Fit, _: Instant) {
        self.upload_latest(gl);
        if self.has_frame {
            r.draw_texture(gl, self.tex, self.size, view, fit);
        } else {
            r.clear(gl);
        }
    }

    fn next_due(&mut self, now: Instant) -> Option<Instant> {
        if self.paused {
            return None;
        }
        if self.shared.eos.swap(false, Ordering::AcqRel) {
            // Boucle : retour au début.
            let _ = self.pipeline.seek_simple(
                gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
                gst::ClockTime::ZERO,
            );
        }
        self.shared.new_frame.load(Ordering::Acquire).then_some(now)
    }

    fn set_paused(&mut self, paused: bool, _: Instant) {
        self.paused = paused;
        let _ = self.pipeline.set_state(if paused {
            gst::State::Paused
        } else {
            gst::State::Playing
        });
    }

    fn destroy(&mut self, gl: &glow::Context) {
        let _ = self.pipeline.set_state(gst::State::Null);
        unsafe { gl.delete_texture(self.tex) };
    }
}
