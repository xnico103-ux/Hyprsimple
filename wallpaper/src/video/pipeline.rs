//! Construction du pipeline GStreamer : décodage, cadence, boucle, politique matérielle.
//!
//! La piste son n'est jamais jouée : `skip_audio` l'arrête avant son décodeur.
//! `videorate drop-only` : les images au-delà de la cadence affichée sont jetées avant d'être
//! converties. `limit_size` : sur les chemins qui copient les pixels, une vidéo plus grande que l'écran est réduite
//! avant la copie (en DMA-BUF il n'y a pas de copie : réduire ajouterait des tampons en VRAM).
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use protocols::Decoder;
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
             videorate name=rate drop-only=true ! vapostproc ! video/x-raw(memory:DMABuf) ! \
             appsink name=sink drop=true max-buffers=1 enable-last-sample=false sync=true"
        }
        Path::GpuConvert => {
            "uridecodebin name=src caps=video/x-raw(ANY) ! \
             videorate name=rate drop-only=true ! vapostproc name=scale ! \
             capsfilter name=size caps=video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 enable-last-sample=false sync=true"
        }
        Path::Software => {
            "uridecodebin name=src caps=video/x-raw ! \
             videorate name=rate drop-only=true ! videoscale name=scale ! \
             capsfilter name=size caps=video/x-raw ! videoconvert ! \
             video/x-raw,format=RGBA ! appsink name=sink drop=true max-buffers=1 enable-last-sample=false sync=true"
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
    let mut callbacks = gst_app::AppSinkCallbacks::builder();
    if path == Path::DmaBuf {
        callbacks = callbacks.propose_allocation(accept_video_meta);
    }
    sink.set_callbacks(
        callbacks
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

/// Annonce que le récepteur sait lire `VideoMeta` (positions et pas des plans) : sans cela les
/// éléments VA refusent de négocier un DMA-BUF. Les chemins qui lisent les pixels ne l'annoncent
/// pas : ils attendent des lignes sans remplissage particulier.
fn accept_video_meta(_: &gst_app::AppSink, query: &mut gst::query::Allocation) -> bool {
    query.add_allocation_meta::<gst_video::VideoMeta>(None);
    true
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

/// Réduit la vidéo à ce qu'il faut pour couvrir `screen` (pixels natifs), seulement si cela divise
/// au moins par deux le nombre de pixels : en dessous, la réduction coûte plus qu'elle ne rapporte
/// (mesuré en logiciel : 1440p sur un écran 1080p). Jamais d'agrandissement. Sans effet en DMA-BUF.
/// Le pipeline doit avoir fini son préroll.
pub(super) fn limit_size(pipeline: &gst::Pipeline, screen: (u32, u32)) {
    let (Some(scale), Some(filter)) = (pipeline.by_name("scale"), pipeline.by_name("size")) else {
        return;
    };
    let Some(source) = scale.static_pad("sink").and_then(|p| pad_size(&p)) else {
        return;
    };
    let target = scaled_size(source, screen);
    let mut caps = filter.property::<gst::Caps>("caps");
    for s in caps.make_mut().iter_mut() {
        if target == source {
            s.remove_field("width");
            s.remove_field("height");
        } else {
            s.set("width", target.0 as i32);
            s.set("height", target.1 as i32);
        }
    }
    filter.set_property("caps", &caps);
    if target != source {
        eprintln!(
            "vidéo: {}x{} réduite en {}x{} pour l'écran",
            source.0, source.1, target.0, target.1
        );
    }
}

/// Largeur et hauteur négociées sur un connecteur.
fn pad_size(pad: &gst::Pad) -> Option<(u32, u32)> {
    let caps = pad.current_caps()?;
    let s = caps.structure(0)?;
    let (w, h) = (s.get::<i32>("width").ok()?, s.get::<i32>("height").ok()?);
    Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))
}

/// Le décodeur vidéo que `uridecodebin` a choisi, et la résolution qu'il sort. Le chemin des images
/// ne suffit pas à le savoir : le décodeur peut être logiciel même quand le GPU convertit.
/// Le pipeline doit avoir fini son préroll.
pub(super) fn decoder(pipeline: &gst::Pipeline) -> Option<(Decoder, Option<(u32, u32)>)> {
    pipeline
        .iterate_recurse()
        .into_iter()
        .flatten()
        .find_map(|element| {
            let factory = element.factory()?;
            let hardware = video_decoder(factory.metadata(gst::ELEMENT_METADATA_KLASS)?)?;
            let name = factory.name().to_string();
            let size = element.static_pad("src").and_then(|p| pad_size(&p));
            Some((Decoder { name, hardware }, size))
        })
}

/// `klass` GStreamer d'un décodeur vidéo → est-il matériel ? `None` : ce n'est pas un décodeur.
fn video_decoder(klass: &str) -> Option<bool> {
    let has = |word| klass.split('/').any(|k| k == word);
    (has("Decoder") && has("Video")).then(|| has("Hardware"))
}

/// Plus petite taille, aux proportions de `source`, qui couvre `screen` ; `source` si le gain est
/// trop faible (voir `limit_size`). Dimensions paires (exigées par les formats YUV).
fn scaled_size(source: (u32, u32), screen: (u32, u32)) -> (u32, u32) {
    if screen.0 == 0 || screen.1 == 0 {
        return source;
    }
    let k =
        (f64::from(screen.0) / f64::from(source.0)).max(f64::from(screen.1) / f64::from(source.1));
    if k * k > 0.5 {
        return source;
    }
    // La marge évite qu'une erreur d'arrondi ajoute deux pixels (1920.0000001 → 1922).
    let even = |v: u32| (f64::from(v) * k / 2.0 - 1e-6).ceil() as u32 * 2;
    (even(source.0), even(source.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_video_is_reduced_to_cover_the_screen() {
        assert_eq!(scaled_size((3840, 2160), (1920, 1080)), (1920, 1080));
        assert_eq!(scaled_size((3840, 2160), (2560, 1440)), (2560, 1440));
        // Écran plus large que la vidéo : la largeur commande.
        assert_eq!(scaled_size((3840, 2160), (2560, 1080)), (2560, 1440));
        // Écran vertical : la hauteur commande.
        assert_eq!(scaled_size((3840, 2160), (720, 1280)), (2276, 1280));
    }

    #[test]
    fn a_video_close_to_the_screen_size_is_left_alone() {
        assert_eq!(scaled_size((1280, 720), (1920, 1080)), (1280, 720));
        assert_eq!(scaled_size((1920, 1080), (1920, 1080)), (1920, 1080));
        assert_eq!(scaled_size((2560, 1440), (1920, 1080)), (2560, 1440));
        assert_eq!(scaled_size((1920, 1080), (0, 0)), (1920, 1080));
    }

    #[test]
    fn decoders_are_told_apart_by_their_class() {
        assert_eq!(video_decoder("Codec/Decoder/Video/Hardware"), Some(true));
        assert_eq!(video_decoder("Codec/Decoder/Video"), Some(false));
        assert_eq!(video_decoder("Generic/Bin/Decoder"), None);
        assert_eq!(video_decoder("Filter/Converter/Video/Hardware"), None);
    }

    #[test]
    fn the_dmabuf_sink_accepts_video_meta() {
        gst::init().unwrap();
        let sink = gst_app::AppSink::builder().build();
        sink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .propose_allocation(accept_video_meta)
                .build(),
        );
        let caps = gst::Caps::builder("video/x-raw").build();
        let mut query = gst::query::Allocation::new(Some(&caps), true);
        sink.static_pad("sink").unwrap().query(&mut query);
        assert!(query
            .find_allocation_meta::<gst_video::VideoMeta>()
            .is_some());
    }
}
