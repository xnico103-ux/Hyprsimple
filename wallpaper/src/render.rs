//! Helpers OpenGL ES : programme de quad texturé, textures, géométrie de « fit ».
use glow::HasContext;
use protocols::config::Fit;

/// Couleur de repli (fond uni) : même teinte que le thème par défaut.
pub const SOLID: [f32; 3] = [0.067, 0.067, 0.106];

/// Où dessiner l'image et quelle portion de la texture afficher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    /// Demi-étendue du quad en coordonnées normalisées (1.0 = écran entier).
    pub quad: [f32; 2],
    /// Rectangle de texture visible : u0, v0, u1, v1.
    pub uv: [f32; 4],
}

/// Calcule la géométrie pour une image `iw×ih` sur un écran `sw×sh`.
pub fn fit_geometry(iw: u32, ih: u32, sw: u32, sh: u32, fit: Fit) -> Geometry {
    let (iw, ih, sw, sh) = (
        iw.max(1) as f32,
        ih.max(1) as f32,
        sw.max(1) as f32,
        sh.max(1) as f32,
    );
    match fit {
        Fit::Stretch => Geometry {
            quad: [1.0, 1.0],
            uv: [0.0, 0.0, 1.0, 1.0],
        },
        Fit::Fill => {
            let scale = (sw / iw).max(sh / ih);
            let (fx, fy) = (sw / (iw * scale), sh / (ih * scale));
            Geometry {
                quad: [1.0, 1.0],
                uv: [
                    (1.0 - fx) / 2.0,
                    (1.0 - fy) / 2.0,
                    (1.0 + fx) / 2.0,
                    (1.0 + fy) / 2.0,
                ],
            }
        }
        Fit::Contain => {
            let scale = (sw / iw).min(sh / ih);
            Geometry {
                quad: [iw * scale / sw, ih * scale / sh],
                uv: [0.0, 0.0, 1.0, 1.0],
            }
        }
    }
}

const VERT_TEX: &str = "attribute vec2 pos;
uniform vec2 scale;
uniform vec4 uvr;
varying vec2 uv;
void main() {
    vec2 t = vec2(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    uv = mix(uvr.xy, uvr.zw, t);
    gl_Position = vec4(pos * scale, 0.0, 1.0);
}";
const FRAG_TEX: &str = "precision mediump float;
uniform sampler2D tex;
varying vec2 uv;
void main() {
    // PNG/WebP transparents : on les pose sur la couleur de fond (SOLID) au lieu d'afficher
    // les pixels cachés (souvent noirs).
    vec4 c = texture2D(tex, uv);
    gl_FragColor = vec4(mix(vec3(0.067, 0.067, 0.106), c.rgb, c.a), 1.0);
}";
/// Variante « texture externe » : le pilote convertit lui-même le YUV d'un EGLImage DMA-BUF.
const FRAG_EXT: &str = "#extension GL_OES_EGL_image_external : require
precision mediump float;
uniform samplerExternalOES tex;
varying vec2 uv;
void main() { gl_FragColor = vec4(texture2D(tex, uv).rgb, 1.0); }";
pub const VERT_FULL: &str = "attribute vec2 pos;
void main() { gl_Position = vec4(pos, 0.0, 1.0); }";

pub fn compile(gl: &glow::Context, vert: &str, frag: &str) -> Result<glow::Program, String> {
    unsafe {
        let prog = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, vert), (glow::FRAGMENT_SHADER, frag)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                let log = gl.get_shader_info_log(s);
                gl.delete_shader(s);
                for s in shaders {
                    gl.delete_shader(s);
                }
                gl.delete_program(prog);
                return Err(log);
            }
            gl.attach_shader(prog, s);
            shaders.push(s);
        }
        gl.bind_attrib_location(prog, 0, "pos");
        gl.link_program(prog);
        let ok = gl.get_program_link_status(prog);
        for s in shaders {
            gl.detach_shader(prog, s);
            gl.delete_shader(s);
        }
        if !ok {
            let log = gl.get_program_info_log(prog);
            gl.delete_program(prog);
            return Err(log);
        }
        Ok(prog)
    }
}

/// Programme et tampon partagés par toutes les sources.
pub struct Renderer {
    prog: glow::Program,
    vbo: glow::Buffer,
    scale: Option<glow::UniformLocation>,
    uvr: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
    /// Programme `samplerExternalOES` (None si GL_OES_EGL_image_external manque).
    ext: Option<ExtProgram>,
    pub max_texture: u32,
    /// Import zéro-copie DMA-BUF, si le pilote EGL le permet.
    pub importer: Option<crate::egl::DmabufImporter>,
}

struct ExtProgram {
    prog: glow::Program,
    scale: Option<glow::UniformLocation>,
    uvr: Option<glow::UniformLocation>,
    tex: Option<glow::UniformLocation>,
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Self, String> {
        let prog = compile(gl, VERT_TEX, FRAG_TEX)?;
        let has_ext = {
            let e = gl.supported_extensions();
            e.contains("GL_OES_EGL_image_external") && e.contains("GL_OES_EGL_image")
        };
        let ext = if has_ext {
            match compile(gl, VERT_TEX, FRAG_EXT) {
                Ok(p) => unsafe {
                    Some(ExtProgram {
                        scale: gl.get_uniform_location(p, "scale"),
                        uvr: gl.get_uniform_location(p, "uvr"),
                        tex: gl.get_uniform_location(p, "tex"),
                        prog: p,
                    })
                },
                Err(e) => {
                    eprintln!("shader texture externe refusé ({e}) : pas de DMA-BUF");
                    None
                }
            }
        } else {
            None
        };
        unsafe {
            let vbo = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let verts: [f32; 8] = [-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, as_bytes(&verts), glow::STATIC_DRAW);
            Ok(Self {
                scale: gl.get_uniform_location(prog, "scale"),
                uvr: gl.get_uniform_location(prog, "uvr"),
                tex: gl.get_uniform_location(prog, "tex"),
                max_texture: gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE).max(64) as u32,
                prog,
                vbo,
                ext,
                importer: None,
            })
        }
    }

    pub fn clear(&self, gl: &glow::Context) {
        unsafe {
            gl.clear_color(SOLID[0], SOLID[1], SOLID[2], 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    fn bind_quad(&self, gl: &glow::Context) {
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 0, 0);
        }
    }

    /// Dessine une texture `iw×ih` dans une vue `view` selon `fit`.
    pub fn draw_texture(
        &self,
        gl: &glow::Context,
        tex: glow::Texture,
        size: (u32, u32),
        view: (u32, u32),
        fit: Fit,
    ) {
        let g = fit_geometry(size.0, size.1, view.0, view.1, fit);
        self.clear(gl);
        unsafe {
            gl.use_program(Some(self.prog));
            self.bind_quad(gl);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.uniform_1_i32(self.tex.as_ref(), 0);
            gl.uniform_2_f32(self.scale.as_ref(), g.quad[0], g.quad[1]);
            gl.uniform_4_f32(self.uvr.as_ref(), g.uv[0], g.uv[1], g.uv[2], g.uv[3]);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Vrai si l'on peut afficher une texture `GL_TEXTURE_EXTERNAL_OES`.
    pub fn has_external(&self) -> bool {
        self.ext.is_some()
    }

    /// Comme `draw_texture`, pour une texture externe (image DMA-BUF importée).
    pub fn draw_external(
        &self,
        gl: &glow::Context,
        tex: glow::Texture,
        size: (u32, u32),
        view: (u32, u32),
        fit: Fit,
    ) {
        let Some(e) = &self.ext else { return };
        let g = fit_geometry(size.0, size.1, view.0, view.1, fit);
        self.clear(gl);
        unsafe {
            gl.use_program(Some(e.prog));
            self.bind_quad(gl);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(crate::egl::TEXTURE_EXTERNAL_OES, Some(tex));
            gl.uniform_1_i32(e.tex.as_ref(), 0);
            gl.uniform_2_f32(e.scale.as_ref(), g.quad[0], g.quad[1]);
            gl.uniform_4_f32(e.uvr.as_ref(), g.uv[0], g.uv[1], g.uv[2], g.uv[3]);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Dessine un quad plein écran avec un programme externe (shader utilisateur).
    pub fn draw_full(&self, gl: &glow::Context, prog: glow::Program) {
        unsafe {
            gl.use_program(Some(prog));
            self.bind_quad(gl);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }
}

fn as_bytes(v: &[f32]) -> &[u8] {
    // SAFETY: f32 n'a ni padding ni invariant ; la longueur est celle de la tranche en octets.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), std::mem::size_of_val(v)) }
}

/// Crée une texture RGBA vide (filtrage linéaire, bords étirés : valide en ES 2 pour toute taille).
pub fn new_texture(gl: &glow::Context) -> Result<glow::Texture, String> {
    unsafe {
        let t = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        for (p, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, p, v as i32);
        }
        Ok(t)
    }
}

/// Envoie des pixels RGBA ; réalloue si la taille change.
pub fn upload(
    gl: &glow::Context,
    tex: glow::Texture,
    old: (u32, u32),
    new: (u32, u32),
    rgba: &[u8],
) {
    debug_assert_eq!(rgba.len(), new.0 as usize * new.1 as usize * 4);
    unsafe {
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.bind_texture(glow::TEXTURE_2D, Some(tex));
        if old == new {
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                new.0 as i32,
                new.1 as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rgba)),
            );
        } else {
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                new.0 as i32,
                new.1 as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rgba)),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stretch_covers_everything() {
        let g = fit_geometry(100, 50, 400, 400, Fit::Stretch);
        assert_eq!(
            g,
            Geometry {
                quad: [1.0, 1.0],
                uv: [0.0, 0.0, 1.0, 1.0]
            }
        );
    }

    #[test]
    fn fill_crops_the_long_axis() {
        // Image 2:1 sur écran 1:1 → on voit la moitié centrale en largeur.
        let g = fit_geometry(200, 100, 100, 100, Fit::Fill);
        assert_eq!(g.quad, [1.0, 1.0]);
        assert!((g.uv[0] - 0.25).abs() < 1e-6 && (g.uv[2] - 0.75).abs() < 1e-6);
        assert!(g.uv[1].abs() < 1e-6 && (g.uv[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn contain_letterboxes() {
        // Image 2:1 sur écran 1:1 → bandes en haut et en bas.
        let g = fit_geometry(200, 100, 100, 100, Fit::Contain);
        assert!((g.quad[0] - 1.0).abs() < 1e-6 && (g.quad[1] - 0.5).abs() < 1e-6);
        assert_eq!(g.uv, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn same_aspect_is_identity() {
        let g = fit_geometry(1920, 1080, 1280, 720, Fit::Fill);
        assert!(g.uv[0].abs() < 1e-6 && (g.uv[2] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn zero_sizes_do_not_panic() {
        let _ = fit_geometry(0, 0, 0, 0, Fit::Fill);
    }
}
