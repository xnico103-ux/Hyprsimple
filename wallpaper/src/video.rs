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
//! Le repli est automatique : plugin `va`/`vapostproc` absent, `hw_decode = false`, extensions EGL
//! manquantes, preroll en échec, ou import refusé par le pilote (format/modificateur).
use crate::egl::{DmabufImporter, Plane, TEXTURE_EXTERNAL_OES};
use crate::render::{self, Renderer};
use crate::source::{Content, Env};
use glow::HasContext;
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_allocators::DmaBufMemory;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use protocols::config::Fit;
use smithay_client_toolkit::reexports::calloop::ping::Ping;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
struct Shared {
    sample: Mutex<Option<gst::Sample>>,
    new_frame: AtomicBool,
    eos: AtomicBool,
    /// Lecture par segment (boucle sans coupure) : sinon, repli sur EOS + retour avec vidage.
    segment: AtomicBool,
    /// Instant de la dernière image reçue, pour repérer les à-coups du décodage (diagnostic).
    last_sample: Mutex<Option<Instant>>,
    /// Pause en cours : une attente longue entre deux images est alors normale.
    paused: AtomicBool,
    /// Erreur GStreamer sur le bus (déclenche le repli logiciel en mode DMA-BUF).
    failed: AtomicBool,
}

/// Chemin de décodage actif, du plus au moins économe.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Path {
    DmaBuf,
    GpuConvert,
    Software,
}

impl Path {
    fn label(self) -> &'static str {
        match self {
            Path::DmaBuf => "DMA-BUF zéro-copie",
            Path::GpuConvert => "conversion GPU (vapostproc)",
            Path::Software => "logiciel",
        }
    }
}

pub struct VideoContent {
    path: Path,
    pipeline: gst::Pipeline,
    shared: Arc<Shared>,
    /// Texture 2D (chemin logiciel).
    tex: glow::Texture,
    /// Texture externe (chemin DMA-BUF) ; `Some` seulement tant que ce chemin est actif.
    ext_tex: Option<glow::Texture>,
    importer: Option<DmabufImporter>,
    /// Image DMA-BUF affichée : le tampon doit vivre tant que la texture l'utilise.
    held: Option<gst::Sample>,
    uri: String,
    wake: Option<Ping>,
    size: (u32, u32),
    has_frame: bool,
    paused: bool,
}

/// Rangs d'origine des éléments VA-API, mémorisés avant la première modification.
static ORIGINAL_RANKS: std::sync::Mutex<Vec<(String, gst::Rank)>> =
    std::sync::Mutex::new(Vec::new());

fn apply_hw_policy(hw: bool) {
    let reg = gst::Registry::get();
    let va_features: Vec<_> = ["va", "vaapi"]
        .iter()
        .flat_map(|p| reg.features_by_plugin(p))
        .collect();
    let mut saved = ORIGINAL_RANKS.lock().unwrap_or_else(|e| e.into_inner());
    if hw {
        // Réactivation : on remet les rangs d'origine (désactivés plus tôt par `hw_decode = false`).
        for f in &va_features {
            let name = f.name().to_string();
            if let Some((_, rank)) = saved.iter().find(|(n, _)| *n == name) {
                f.set_rank(*rank);
            }
        }
        saved.clear();
        let names: Vec<_> = va_features.iter().map(|f| f.name().to_string()).collect();
        if names.is_empty() {
            eprintln!("vidéo: aucun plugin VA-API, décodage logiciel");
        } else {
            eprintln!("vidéo: éléments VA-API disponibles: {}", names.join(", "));
        }
    } else {
        for f in &va_features {
            let name = f.name().to_string();
            if !saved.iter().any(|(n, _)| *n == name) {
                saved.push((name, f.rank()));
            }
            f.set_rank(gst::Rank::NONE);
        }
    }
}

/// Boucle sans coupure : une lecture « par segment » prévient à la fin (SegmentDone) sans arrêter le
/// flux ; on relance alors sans vider les tampons. Avec un vidage (FLUSH), chaque tour de boucle
/// figeait l'image le temps de tout réinitialiser — gênant surtout sur une vidéo courte.
fn start_segment_loop(p: &gst::Pipeline, shared: &Arc<Shared>) {
    // Le pipeline doit avoir fini son préroll (état Paused) pour accepter le déplacement.
    let _ = p.state(gst::ClockTime::from_seconds(4));
    let ok = p
        .seek(
            1.0,
            gst::SeekFlags::FLUSH | gst::SeekFlags::SEGMENT,
            gst::SeekType::Set,
            gst::ClockTime::ZERO,
            gst::SeekType::None,
            gst::ClockTime::NONE,
        )
        .is_ok();
    shared.segment.store(ok, Ordering::Release);
}

/// Construit le pipeline du chemin demandé.
fn build_pipeline(
    uri: &str,
    path: Path,
    shared: &Arc<Shared>,
    wake: &Option<Ping>,
) -> Result<gst::Pipeline, String> {
    let desc = match path {
        Path::DmaBuf => {
            "uridecodebin name=src caps=video/x-raw(ANY) ! vapostproc ! \
             video/x-raw(memory:DMABuf) ! appsink name=sink drop=true max-buffers=2 sync=true"
        }
        Path::GpuConvert => {
            "uridecodebin name=src caps=video/x-raw(ANY) ! vapostproc ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 sync=true"
        }
        Path::Software => {
            "uridecodebin name=src caps=video/x-raw ! videoconvert ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 sync=true"
        }
    };
    let pipeline = gst::parse::launch(desc)
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "pipeline inattendu".to_string())?;
    pipeline
        .by_name("src")
        .ok_or("uridecodebin absent")?
        .set_property("uri", uri);
    let sink = pipeline
        .by_name("sink")
        .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
        .ok_or("appsink absent")?;

    let (s2, w2) = (shared.clone(), wake.clone());
    sink.set_callbacks(
        gst_app::AppSinkCallbacks::builder()
            .new_sample(move |sink| {
                if let Ok(sample) = sink.pull_sample() {
                    // Plus de 150 ms entre deux images d'une vidéo en lecture = à-coup visible :
                    // on l'écrit dans le journal (la boucle, le décodage ou la copie en sont la cause).
                    let now = Instant::now();
                    let prev = s2.last_sample.lock().unwrap().replace(now);
                    if let Some(p) = prev {
                        let gap = now.duration_since(p);
                        if gap.as_millis() > 150 && !s2.paused.load(Ordering::Relaxed) {
                            eprintln!("vidéo: à-coup, {} ms sans image décodée", gap.as_millis());
                        }
                    }
                    *s2.sample.lock().unwrap() = Some(sample);
                    s2.new_frame.store(true, Ordering::Release);
                    if let Some(w) = &w2 {
                        w.ping();
                    }
                }
                Ok(gst::FlowSuccess::Ok)
            })
            .build(),
    );

    let (s3, w3) = (shared.clone(), wake.clone());
    pipeline
        .bus()
        .ok_or("pas de bus")?
        .set_sync_handler(move |_, msg| {
            match msg.view() {
                gst::MessageView::SegmentDone(_) | gst::MessageView::Eos(_) => {
                    s3.eos.store(true, Ordering::Release);
                    if let Some(w) = &w3 {
                        w.ping();
                    }
                }
                gst::MessageView::Error(e) => {
                    s3.failed.store(true, Ordering::Release);
                    let detail = e.debug().map(|d| d.replace('\n', " ")).unwrap_or_default();
                    eprintln!("vidéo: {} [{}]", e.error(), detail);
                    if let Some(w) = &w3 {
                        w.ping();
                    }
                }
                _ => {}
            }
            gst::BusSyncReply::Drop
        });
    Ok(pipeline)
}

/// Texture externe : mêmes paramètres que la 2D, cible `GL_TEXTURE_EXTERNAL_OES`.
fn new_external_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    unsafe {
        let t = gl.create_texture()?;
        gl.bind_texture(TEXTURE_EXTERNAL_OES, Some(t));
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(TEXTURE_EXTERNAL_OES, p, v as i32);
        }
        Ok(t)
    }
}

/// Le chemin DMA-BUF est-il envisageable sur cette machine ?
fn dmabuf_possible(env: &Env) -> bool {
    env.hw_decode && env.dmabuf.is_some() && gst::ElementFactory::find("vapostproc").is_some()
}

impl VideoContent {
    pub fn new(gl: &glow::Context, path: &str, env: &Env) -> Result<Self, String> {
        gst::init().map_err(|e| e.to_string())?;
        apply_hw_policy(env.hw_decode);
        let abs = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
        let uri = gst::glib::filename_to_uri(&abs, None)
            .map_err(|e| e.to_string())?
            .to_string();

        let mut shared = Arc::new(Shared::default());
        let mut pipeline = None;
        let mut importer = None;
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
                    if t == Path::DmaBuf {
                        importer = env.dmabuf;
                    }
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
            tex: render::new_texture(gl)?,
            ext_tex: if importer.is_some() {
                Some(new_external_texture(gl)?)
            } else {
                None
            },
            importer,
            held: None,
            uri,
            wake: env.wake.clone(),
            size: (0, 0),
            has_frame: false,
            paused: false,
        })
    }

    /// Abandonne le chemin DMA-BUF : nouveau pipeline logiciel (reprise au début).
    fn fall_back_to_software(&mut self, gl: &glow::Context, why: &str) {
        eprintln!("vidéo: {why} — repli sur le décodage logiciel");
        let _ = self.pipeline.set_state(gst::State::Null);
        if let Some(t) = self.ext_tex.take() {
            unsafe { gl.delete_texture(t) };
        }
        self.importer = None;
        self.path = Path::Software;
        self.held = None;
        self.has_frame = false;
        // La texture externe disparaît : la taille mémorisée de l'ancien chemin ne vaut plus rien.
        // Sinon la première image logicielle de même taille serait envoyée à une texture jamais allouée.
        self.size = (0, 0);
        self.shared = Arc::new(Shared::default());
        match build_pipeline(&self.uri, Path::Software, &self.shared, &self.wake) {
            Ok(p) => {
                // Préroll, puis boucle sans coupure (sinon un seek avec vidage à chaque tour).
                let _ = p.set_state(gst::State::Paused);
                start_segment_loop(&p, &self.shared);
                if !self.paused {
                    let _ = p.set_state(gst::State::Playing);
                }
                self.pipeline = p;
            }
            Err(e) => eprintln!("vidéo: repli impossible: {e}"),
        }
    }

    /// Import zéro-copie de la dernière image ; garde l'échantillon vivant tant qu'il s'affiche.
    fn import_dmabuf(&mut self, gl: &glow::Context, sample: gst::Sample) -> Result<(), String> {
        let (Some(imp), Some(tex)) = (self.importer, self.ext_tex) else {
            return Err("import indisponible".into());
        };
        let (buf, caps) = (
            sample.buffer().ok_or("tampon absent")?,
            sample.caps().ok_or("caps absentes")?,
        );
        let info = gst_video::VideoInfoDmaDrm::from_caps(caps)
            .map_err(|e| format!("caps DMA_DRM invalides: {e}"))?;
        let meta = buf
            .meta::<gst_video::VideoMeta>()
            .ok_or("VideoMeta absente")?;
        let (offsets, strides) = (meta.offset(), meta.stride());
        let mut planes = Vec::new();
        for i in 0..meta.n_planes() as usize {
            let (range, skip) = buf
                .find_memory(offsets[i]..offsets[i] + 1)
                .ok_or("plan introuvable dans le tampon")?;
            let mem = buf.peek_memory(range.start);
            let dm = mem
                .downcast_memory_ref::<DmaBufMemory>()
                .ok_or("mémoire non DMA-BUF")?;
            planes.push(Plane {
                fd: dm.fd(),
                offset: skip as u32,
                pitch: strides[i] as u32,
            });
        }
        let size = (info.width(), info.height());
        unsafe { gl.bind_texture(TEXTURE_EXTERNAL_OES, Some(tex)) };
        let color = caps
            .structure(0)
            .and_then(|s| s.get::<&str>("colorimetry").ok())
            .map(crate::egl::Color::from_gst)
            .unwrap_or_default();
        imp.bind_to_bound_texture(info.fourcc(), size, &planes, info.modifier(), color)?;
        self.size = size;
        self.held = Some(sample);
        self.has_frame = true;
        Ok(())
    }

    /// Envoie la dernière image décodée à la texture.
    fn upload_latest(&mut self, gl: &glow::Context) {
        if self.shared.failed.load(Ordering::Acquire) && self.path != Path::Software {
            self.fall_back_to_software(gl, "erreur du pipeline matériel");
            return;
        }
        if !self.shared.new_frame.swap(false, Ordering::AcqRel) {
            return;
        }
        let Some(sample) = self.shared.sample.lock().unwrap().take() else {
            return;
        };
        if self.importer.is_some() {
            if let Err(e) = self.import_dmabuf(gl, sample) {
                self.fall_back_to_software(gl, &e);
            }
            return;
        }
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
            match self.ext_tex {
                Some(t) => r.draw_external(gl, t, self.size, view, fit),
                None => r.draw_texture(gl, self.tex, self.size, view, fit),
            }
        } else {
            r.clear(gl);
        }
    }

    fn next_due(&mut self, now: Instant) -> Option<Instant> {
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
        self.shared.new_frame.load(Ordering::Acquire).then_some(now)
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

    fn destroy(&mut self, gl: &glow::Context) {
        let _ = self.pipeline.set_state(gst::State::Null);
        unsafe {
            gl.delete_texture(self.tex);
            if let Some(t) = self.ext_tex.take() {
                gl.delete_texture(t);
            }
        }
        self.held = None;
    }
}
