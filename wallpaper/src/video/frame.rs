//! Passage d'une image décodée à une texture GL : import DMA-BUF ou copie depuis le CPU.
use super::pipeline::Path;
use super::VideoContent;
use crate::egl::{Color, Plane, TEXTURE_EXTERNAL_OES};
use crate::render;
use glow::HasContext;
use gstreamer as gst;
use gstreamer_allocators::DmaBufMemory;
use gstreamer_video as gst_video;
use gstreamer_video::prelude::*;
use std::sync::atomic::Ordering;

/// Texture externe : mêmes paramètres que la 2D, cible `GL_TEXTURE_EXTERNAL_OES`.
pub(super) fn new_external_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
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

impl VideoContent {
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
            .map(Color::from_gst)
            .unwrap_or_default();
        imp.bind_to_bound_texture(info.fourcc(), size, &planes, info.modifier(), color)?;
        self.size = size;
        self.held = Some(sample);
        self.frame_ready();
        Ok(())
    }

    /// Envoie la dernière image décodée à la texture.
    pub(super) fn upload_latest(&mut self, gl: &glow::Context) {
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
        self.frame_ready();
    }

    /// Une nouvelle image est dans la texture.
    fn frame_ready(&mut self) {
        self.has_frame = true;
        self.version += 1;
    }
}
