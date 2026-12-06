//! EGL minimal : un contexte OpenGL ES 2 partagé, une surface par écran.
use khronos_egl as egl;
use std::ffi::c_void;

/// Un plan d'un tampon DMA-BUF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub fd: i32,
    pub offset: u32,
    pub pitch: u32,
}

/// `DRM_FORMAT_MOD_INVALID` : le producteur n'a pas de modificateur explicite.
pub const MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

// Constantes EGL_EXT_image_dma_buf_import(+_modifiers).
const LINUX_DMA_BUF_EXT: u32 = 0x3270;
const WIDTH: i32 = 0x3057;
const HEIGHT: i32 = 0x3056;
const LINUX_DRM_FOURCC_EXT: i32 = 0x3271;
const YUV_COLOR_SPACE_HINT: i32 = 0x327B;
const SAMPLE_RANGE_HINT: i32 = 0x327C;
const ITU_REC601: i32 = 0x327F;
const ITU_REC709: i32 = 0x3280;
const ITU_REC2020: i32 = 0x3281;
const YUV_FULL_RANGE: i32 = 0x3282;
const YUV_NARROW_RANGE: i32 = 0x3283;
const PLANE_FD: [i32; 4] = [0x3272, 0x3275, 0x3278, 0x3440];
const PLANE_OFFSET: [i32; 4] = [0x3273, 0x3276, 0x3279, 0x3441];
const PLANE_PITCH: [i32; 4] = [0x3274, 0x3277, 0x327A, 0x3442];
const PLANE_MOD_LO: [i32; 4] = [0x3443, 0x3445, 0x3447, 0x3449];
const PLANE_MOD_HI: [i32; 4] = [0x3444, 0x3446, 0x3448, 0x344A];
pub const TEXTURE_EXTERNAL_OES: u32 = 0x8D65;

/// Matrice et plage YUV d'un flux vidéo (valeurs `EGL_ITU_REC*` et `EGL_YUV_*_RANGE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    space: i32,
    full_range: bool,
}

impl Default for Color {
    /// BT.709 « limited » : le cas des décodeurs VA quand le flux ne précise rien.
    fn default() -> Self {
        Color {
            space: ITU_REC709,
            full_range: false,
        }
    }
}

impl Color {
    /// Lit le champ `colorimetry` des caps GStreamer : nom (`bt709`, `bt601`, `bt2020`, `srgb`…)
    /// ou forme canonique `plage:matrice:transfert:primaires`.
    pub fn from_gst(s: &str) -> Color {
        let d = Color::default();
        match s {
            "bt709" => d,
            "bt601" => Color {
                space: ITU_REC601,
                ..d
            },
            "bt2020" | "bt2100-pq" => Color {
                space: ITU_REC2020,
                ..d
            },
            "srgb" => Color {
                full_range: true,
                ..d
            },
            _ => {
                let mut f = s.split(':').map(|x| x.parse::<u32>().ok());
                let range = f.next().flatten();
                let matrix = f.next().flatten();
                Color {
                    space: match matrix {
                        Some(4) => ITU_REC601,
                        Some(6) => ITU_REC2020,
                        _ => ITU_REC709,
                    },
                    full_range: range == Some(1),
                }
            }
        }
    }
}

/// Liste d'attributs `eglCreateImageKHR` pour un tampon DMA-BUF (fonction pure, testée).
pub fn dmabuf_attribs(
    fourcc: u32,
    size: (u32, u32),
    planes: &[Plane],
    modifier: u64,
    with_modifier: bool,
    color: Color,
) -> Vec<i32> {
    let mut a = vec![
        WIDTH,
        size.0 as i32,
        HEIGHT,
        size.1 as i32,
        LINUX_DRM_FOURCC_EXT,
        fourcc as i32,
    ];
    for (i, p) in planes.iter().take(4).enumerate() {
        a.extend([
            PLANE_FD[i],
            p.fd,
            PLANE_OFFSET[i],
            p.offset as i32,
            PLANE_PITCH[i],
            p.pitch as i32,
        ]);
        if with_modifier && modifier != MOD_INVALID {
            a.extend([
                PLANE_MOD_LO[i],
                (modifier & 0xffff_ffff) as u32 as i32,
                PLANE_MOD_HI[i],
                (modifier >> 32) as u32 as i32,
            ]);
        }
    }
    // Le pilote fait la conversion YUV→RGB avec la matrice et la plage annoncées par le flux.
    a.extend([
        YUV_COLOR_SPACE_HINT,
        color.space,
        SAMPLE_RANGE_HINT,
        if color.full_range {
            YUV_FULL_RANGE
        } else {
            YUV_NARROW_RANGE
        },
        egl::NONE,
    ]);
    a
}

type CreateImage =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, *mut c_void, *const i32) -> *mut c_void;
type DestroyImage = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
type TargetTexture = unsafe extern "C" fn(u32, *mut c_void);

/// Import zéro-copie DMA-BUF → texture GL externe. Les pointeurs de fonctions viennent de
/// `eglGetProcAddress` ; l'objet n'existe que si toutes les extensions nécessaires sont là.
#[derive(Clone, Copy)]
pub struct DmabufImporter {
    display: *mut c_void,
    create: CreateImage,
    destroy: DestroyImage,
    target: TargetTexture,
    with_modifier: bool,
}

impl DmabufImporter {
    /// Importe le tampon et l'attache à la texture `GL_TEXTURE_EXTERNAL_OES` **déjà liée**.
    /// L'EGLImage est détruite aussitôt : la texture garde sa référence, mais le tampon
    /// GStreamer doit rester vivant tant que l'image est affichée.
    pub fn bind_to_bound_texture(
        &self,
        fourcc: u32,
        size: (u32, u32),
        planes: &[Plane],
        modifier: u64,
        color: Color,
    ) -> Result<(), String> {
        let attribs = dmabuf_attribs(fourcc, size, planes, modifier, self.with_modifier, color);
        // SAFETY: pointeurs de fonctions EGL valides (extensions vérifiées) ; `attribs` est
        // terminé par EGL_NONE ; les fd sont ceux du tampon vivant.
        unsafe {
            let img = (self.create)(
                self.display,
                std::ptr::null_mut(),
                LINUX_DMA_BUF_EXT,
                std::ptr::null_mut(),
                attribs.as_ptr(),
            );
            if img.is_null() {
                return Err("eglCreateImageKHR a échoué (format/modificateur refusé)".into());
            }
            (self.target)(TEXTURE_EXTERNAL_OES, img);
            (self.destroy)(self.display, img);
        }
        Ok(())
    }
}

pub struct Egl {
    inst: egl::DynamicInstance<egl::EGL1_4>,
    display: egl::Display,
    config: egl::Config,
    ctx: egl::Context,
    /// Surfaces dont l'intervalle de swap est déjà à 0 (réglage propre à la surface courante).
    swap_interval_set: Vec<egl::Surface>,
}

impl Egl {
    /// `wl_display` : pointeur natif de la connexion Wayland.
    pub fn new(wl_display: *mut c_void) -> Result<Self, String> {
        // SAFETY: charge libEGL.so ; les symboles requis sont vérifiés par load_required.
        let inst = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
            .map_err(|e| format!("libEGL introuvable: {e}"))?;
        // SAFETY: `wl_display` est un pointeur valide tant que la connexion Wayland vit.
        let display = unsafe { inst.get_display(wl_display) }.ok_or("eglGetDisplay a échoué")?;
        inst.initialize(display)
            .map_err(|e| format!("eglInitialize: {e}"))?;
        inst.bind_api(egl::OPENGL_ES_API)
            .map_err(|e| e.to_string())?;
        let config = inst
            .choose_first_config(
                display,
                &[
                    egl::SURFACE_TYPE,
                    egl::WINDOW_BIT,
                    egl::RENDERABLE_TYPE,
                    egl::OPENGL_ES2_BIT,
                    egl::RED_SIZE,
                    8,
                    egl::GREEN_SIZE,
                    8,
                    egl::BLUE_SIZE,
                    8,
                    egl::NONE,
                ],
            )
            .map_err(|e| e.to_string())?
            .ok_or("aucune configuration EGL ES2")?;
        let ctx = inst
            .create_context(
                display,
                config,
                None,
                &[egl::CONTEXT_CLIENT_VERSION, 2, egl::NONE],
            )
            .map_err(|e| format!("eglCreateContext: {e}"))?;
        Ok(Self {
            inst,
            display,
            config,
            ctx,
            swap_interval_set: Vec::new(),
        })
    }

    pub fn create_surface(&self, wl_egl_window: *mut c_void) -> Result<egl::Surface, String> {
        // SAFETY: la fenêtre wl_egl vit au moins aussi longtemps que la surface (voir main).
        unsafe {
            self.inst
                .create_window_surface(self.display, self.config, wl_egl_window, None)
        }
        .map_err(|e| format!("eglCreateWindowSurface: {e}"))
    }

    pub fn make_current(&mut self, s: egl::Surface) -> Result<(), String> {
        self.inst
            .make_current(self.display, Some(s), Some(s), Some(self.ctx))
            .map_err(|e| format!("eglMakeCurrent: {e}"))?;
        if !self.swap_interval_set.contains(&s) {
            // Pas de blocage dans eglSwapBuffers : la cadence vient des frame callbacks.
            // eglSwapInterval agit sur la surface courante : à refaire pour chaque écran.
            let _ = self.inst.swap_interval(self.display, 0);
            self.swap_interval_set.push(s);
        }
        Ok(())
    }

    pub fn swap(&self, s: egl::Surface) -> Result<(), String> {
        self.inst
            .swap_buffers(self.display, s)
            .map_err(|e| format!("eglSwapBuffers: {e}"))
    }

    pub fn destroy_surface(&mut self, s: egl::Surface) {
        let _ = self.inst.make_current(self.display, None, None, None);
        let _ = self.inst.destroy_surface(self.display, s);
        self.swap_interval_set.retain(|x| *x != s);
    }

    /// Construit l'importeur DMA-BUF si le pilote expose les extensions requises.
    pub fn dmabuf_importer(&self) -> Option<DmabufImporter> {
        let exts = self
            .inst
            .query_string(Some(self.display), egl::EXTENSIONS)
            .ok()?
            .to_string_lossy()
            .into_owned();
        let has = |n: &str| exts.split_whitespace().any(|e| e == n);
        if !(has("EGL_EXT_image_dma_buf_import") && has("EGL_KHR_image_base")) {
            return None;
        }
        let load = |n: &str| self.proc_address(n);
        let (c, d, t) = (
            load("eglCreateImageKHR"),
            load("eglDestroyImageKHR"),
            load("glEGLImageTargetTexture2DOES"),
        );
        if c.is_null() || d.is_null() || t.is_null() {
            return None;
        }
        // SAFETY: signatures conformes aux spécifications des extensions correspondantes.
        unsafe {
            Some(DmabufImporter {
                display: self.display.as_ptr(),
                create: std::mem::transmute::<*const c_void, CreateImage>(c),
                destroy: std::mem::transmute::<*const c_void, DestroyImage>(d),
                target: std::mem::transmute::<*const c_void, TargetTexture>(t),
                with_modifier: has("EGL_EXT_image_dma_buf_import_modifiers"),
            })
        }
    }

    pub fn proc_address(&self, name: &str) -> *const c_void {
        self.inst
            .get_proc_address(name)
            .map_or(std::ptr::null(), |p| p as *const c_void)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_attribs_with_modifier() {
        let planes = [
            Plane {
                fd: 7,
                offset: 0,
                pitch: 1920,
            },
            Plane {
                fd: 7,
                offset: 2_088_960,
                pitch: 1920,
            },
        ];
        let a = dmabuf_attribs(
            0x3231_564e,
            (1920, 1080),
            &planes,
            0x0100_0000_0000_0001,
            true,
            Color::default(),
        );
        assert_eq!(
            &a[..6],
            &[WIDTH, 1920, HEIGHT, 1080, LINUX_DRM_FOURCC_EXT, 0x3231_564e]
        );
        assert_eq!(*a.last().unwrap(), egl::NONE);
        // plan 1 : fd, offset, pitch puis modificateur bas/haut
        let i = a.iter().position(|&x| x == PLANE_FD[1]).unwrap();
        assert_eq!(&a[i..i + 4], &[PLANE_FD[1], 7, PLANE_OFFSET[1], 2_088_960]);
        let m = a.iter().position(|&x| x == PLANE_MOD_HI[1]).unwrap();
        assert_eq!(a[m + 1], 0x0100_0000);
    }

    #[test]
    fn colorimetry_parsing() {
        assert_eq!(Color::from_gst("bt709"), Color::default());
        assert_eq!(Color::from_gst("bt601").space, ITU_REC601);
        assert_eq!(Color::from_gst("bt2020").space, ITU_REC2020);
        assert!(Color::from_gst("1:1:7:1").full_range);
        assert_eq!(Color::from_gst("2:4:2:4").space, ITU_REC601);
        assert_eq!(Color::from_gst("n'importe quoi"), Color::default());
    }

    #[test]
    fn modifier_omitted_when_invalid_or_unsupported() {
        let p = [Plane {
            fd: 3,
            offset: 0,
            pitch: 64,
        }];
        assert!(
            !dmabuf_attribs(1, (8, 8), &p, MOD_INVALID, true, Color::default())
                .contains(&PLANE_MOD_LO[0])
        );
        assert!(
            !dmabuf_attribs(1, (8, 8), &p, 5, false, Color::default()).contains(&PLANE_MOD_LO[0])
        );
    }
}
