//! De l'échantillon GStreamer à une `Frame`, et son envoi à une texture OpenGL.
use super::pipeline::Path;
use crate::egl::{DmabufImporter, TEXTURE_EXTERNAL_OES};
use crate::frame::{Color, Data, Dmabuf, Frame, Plane};
use crate::render;
use glow::HasContext;
use gstreamer as gst;
use gstreamer_allocators::DmaBufMemory;
use gstreamer_video as gst_video;
use std::sync::Arc;

/// Décrit l'image d'un échantillon selon le chemin de décodage qui l'a produit.
pub(super) fn describe(sample: &gst::Sample, path: Path) -> Result<Frame, String> {
    let buf = sample.buffer().ok_or("tampon absent")?;
    let caps = sample.caps().ok_or("caps absentes")?;
    if path != Path::DmaBuf {
        let info = gst_video::VideoInfo::from_caps(caps).map_err(|e| e.to_string())?;
        let stride = info.stride()[0] as usize;
        let map = buf
            .copy()
            .into_mapped_buffer_readable()
            .map_err(|_| "tampon illisible")?;
        return Ok(Frame {
            size: (info.width(), info.height()),
            data: Data::Pixels {
                stride,
                rgba: Box::new(map),
            },
        });
    }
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
    let color = caps
        .structure(0)
        .and_then(|s| s.get::<&str>("colorimetry").ok())
        .map(Color::from_gst)
        .unwrap_or_default();
    Ok(Frame {
        size: (info.width(), info.height()),
        data: Data::Dmabuf(Dmabuf {
            fourcc: info.fourcc(),
            modifier: info.modifier(),
            planes,
            color,
            keep: Arc::new(sample.clone()),
        }),
    })
}

/// Les textures d'une vidéo affichée par OpenGL, créées au premier rendu.
#[derive(Default)]
pub(super) struct Textures {
    /// Texture 2D (pixels en mémoire).
    plain: Option<glow::Texture>,
    /// Texture externe (tampon DMA-BUF importé).
    external: Option<glow::Texture>,
    /// Tampon DMA-BUF affiché : il doit vivre tant que la texture l'utilise.
    held: Option<crate::frame::Keep>,
    pub(super) size: (u32, u32),
    /// Version de la vidéo présente dans la texture.
    pub(super) version: u64,
}

impl Textures {
    /// La texture à dessiner, et si elle est externe.
    pub(super) fn current(&self) -> Option<(glow::Texture, bool)> {
        match (&self.held, self.external, self.plain) {
            (Some(_), Some(t), _) => Some((t, true)),
            (None, _, Some(t)) if self.size != (0, 0) => Some((t, false)),
            _ => None,
        }
    }

    /// Envoie une image à la texture qui convient.
    pub(super) fn load(
        &mut self,
        gl: &glow::Context,
        importer: Option<DmabufImporter>,
        frame: Frame,
    ) -> Result<(), String> {
        match frame.data {
            Data::Dmabuf(d) => {
                let importer = importer.ok_or("import DMA-BUF indisponible")?;
                let tex = match self.external {
                    Some(t) => t,
                    None => *self.external.insert(new_external_texture(gl)?),
                };
                unsafe { gl.bind_texture(TEXTURE_EXTERNAL_OES, Some(tex)) };
                importer
                    .bind_to_bound_texture(d.fourcc, frame.size, &d.planes, d.modifier, d.color)?;
                self.held = Some(d.keep);
            }
            Data::Pixels { stride, rgba } => {
                let tex = match self.plain {
                    Some(t) => t,
                    None => *self.plain.insert(render::new_texture(gl)?),
                };
                // Après un repli, la texture 2D n'a jamais été allouée à la taille mémorisée.
                let old = if self.held.take().is_some() {
                    (0, 0)
                } else {
                    self.size
                };
                let (w, h) = frame.size;
                let row = w as usize * 4;
                let data = (*rgba).as_ref();
                if stride == row {
                    render::upload(gl, tex, old, frame.size, &data[..row * h as usize]);
                } else {
                    let packed: Vec<u8> = data
                        .chunks(stride)
                        .take(h as usize)
                        .flat_map(|line| &line[..row])
                        .copied()
                        .collect();
                    render::upload(gl, tex, old, frame.size, &packed);
                }
            }
        }
        self.size = frame.size;
        Ok(())
    }

    pub(super) fn destroy(&mut self, gl: &glow::Context) {
        for t in [self.plain.take(), self.external.take()]
            .into_iter()
            .flatten()
        {
            unsafe { gl.delete_texture(t) };
        }
        self.held = None;
    }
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
