//! Construction du pipeline GStreamer : décodage, cadence, boucle, politique matérielle.
//!
//! La piste son n'est jamais jouée : `skip_audio` l'arrête avant son décodeur.
//! `videorate drop-only` : les images au-delà de la cadence affichée sont jetées avant d'être
//! converties.
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use smithay_client_toolkit::reexports::calloop::ping::Ping;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Shared {
    pub(super) sample: Mutex<Option<gst::Sample>>,
    pub(super) new_frame: AtomicBool,
    pub(super) eos: AtomicBool,
    /// Lecture par segment (boucle sans coupure) : sinon, repli sur EOS + retour avec vidage.
    pub(super) segment: AtomicBool,
    /// Instant de la dernière image reçue, pour repérer les à-coups du décodage (diagnostic).
    pub(super) last_sample: Mutex<Option<Instant>>,
    /// Pause en cours : une attente longue entre deux images est alors normale.
    pub(super) paused: AtomicBool,
    /// Erreur GStreamer sur le bus (déclenche le repli logiciel en mode DMA-BUF).
    pub(super) failed: AtomicBool,
}

/// Chemin de décodage actif, du plus au moins économe.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Path {
    DmaBuf,
    GpuConvert,
    Software,
}

impl Path {
    pub(super) fn label(self) -> &'static str {
        match self {
            Path::DmaBuf => "DMA-BUF zéro-copie",
            Path::GpuConvert => "conversion GPU (vapostproc)",
            Path::Software => "logiciel",
        }
    }
}

/// Rangs d'origine des éléments VA-API, mémorisés avant la première modification.
static ORIGINAL_RANKS: std::sync::Mutex<Vec<(String, gst::Rank)>> =
    std::sync::Mutex::new(Vec::new());

pub(super) fn apply_hw_policy(hw: bool) {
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
pub(super) fn start_segment_loop(p: &gst::Pipeline, shared: &Arc<Shared>) {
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
pub(super) fn build_pipeline(
    uri: &str,
    path: Path,
    shared: &Arc<Shared>,
    wake: &Option<Ping>,
) -> Result<gst::Pipeline, String> {
    let desc = match path {
        Path::DmaBuf => {
            "uridecodebin name=src caps=video/x-raw(ANY) ! \
             videorate name=rate drop-only=true ! vapostproc ! \
             video/x-raw(memory:DMABuf) ! appsink name=sink drop=true max-buffers=2 sync=true"
        }
        Path::GpuConvert => {
            "uridecodebin name=src caps=video/x-raw(ANY) ! \
             videorate name=rate drop-only=true ! vapostproc ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 sync=true"
        }
        Path::Software => {
            "uridecodebin name=src caps=video/x-raw ! \
             videorate name=rate drop-only=true ! videoconvert ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 sync=true"
        }
    };
    let pipeline = gst::parse::launch(desc)
        .map_err(|e| e.to_string())?
        .downcast::<gst::Pipeline>()
        .map_err(|_| "pipeline inattendu".to_string())?;
    let src = pipeline.by_name("src").ok_or("uridecodebin absent")?;
    src.set_property("uri", uri);
    skip_audio(&src);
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

/// Arrête le décodage automatique sur les pistes son : le flux compressé est exposé tel quel,
/// n'est relié à rien, et aucun décodeur audio n'est créé.
///
/// (`expose-all-streams=false` ne convient pas : il écarte aussi des décodeurs vidéo.)
fn skip_audio(src: &gst::Element) {
    src.connect("autoplug-continue", false, |args| {
        let audio = args[2]
            .get::<gst::Caps>()
            .ok()
            .and_then(|c| c.structure(0).map(|s| s.name().starts_with("audio/")))
            .unwrap_or(false);
        Some((!audio).into())
    });
}

/// Plafonne la cadence des images qui sortent du décodeur.
pub(super) fn set_max_rate(pipeline: &gst::Pipeline, fps: u32) {
    if let Some(rate) = pipeline.by_name("rate") {
        rate.set_property("max-rate", i32::try_from(fps.max(1)).unwrap_or(i32::MAX));
    }
}
