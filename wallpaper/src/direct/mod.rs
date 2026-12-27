//! Affichage direct : l'image vidéo est remise telle quelle au compositeur, qui la met à l'échelle
//! (`wp_viewporter`). Ni OpenGL, ni contexte graphique, ni tampons d'affichage dans ce processus.
//!
//! * DMA-BUF (`zwp_linux_dmabuf_v1`) : le tampon du décodeur, sans copie. La matrice YUV est
//!   annoncée par `wp_color_representation` ; sans elle, seul le BT.601 « limited » est sûr.
//! * Pixels en mémoire (`wl_shm`) : une copie, pour le décodage logiciel.
//!
//! Tout ce que le compositeur ne sait pas afficher repasse par OpenGL (voir `app::surface`).
mod events;
mod present;

use crate::frame::{Color, Dmabuf, Matrix};
use smithay_client_toolkit::{
    reexports::{
        client::{globals::GlobalList, protocol::wl_shm, QueueHandle},
        protocols::wp::{
            color_representation::v1::client::wp_color_representation_manager_v1::WpColorRepresentationManagerV1,
            linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        },
    },
    shm::{slot::SlotPool, Shm},
};
use std::collections::HashSet;

pub use events::Pending;
pub use present::{present, Target};

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

/// Formats DRM sans conversion YUV (les autres passent par une matrice).
const RGB_FORMATS: [u32; 6] = [
    fourcc(b"XR24"),
    fourcc(b"AR24"),
    fourcc(b"XB24"),
    fourcc(b"AB24"),
    fourcc(b"XR30"),
    fourcc(b"XB30"),
];

/// Ce que le compositeur sait recevoir.
pub struct Direct {
    dmabuf: Option<ZwpLinuxDmabufV1>,
    /// Couples (format, modificateur) acceptés.
    formats: HashSet<(u32, u64)>,
    color: Option<WpColorRepresentationManagerV1>,
    /// Matrices et plages YUV que le compositeur sait appliquer.
    colors: HashSet<(Matrix, bool)>,
    pub shm: Shm,
    pool: Option<SlotPool>,
}

impl Direct {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<crate::app::App>) -> Result<Self, String> {
        Ok(Self {
            // Version 3 : la liste des formats arrive en événements, sans table à projeter.
            dmabuf: globals.bind(qh, 3..=3, ()).ok(),
            formats: HashSet::new(),
            color: globals.bind(qh, 1..=1, ()).ok(),
            colors: HashSet::new(),
            shm: Shm::bind(globals, qh).map_err(|_| "wl_shm absent")?,
            pool: None,
        })
    }

    pub fn has_dmabuf(&self) -> bool {
        self.dmabuf.is_some()
    }

    /// Le compositeur sait-il afficher des pixels RGBA en mémoire ?
    pub fn takes_pixels(&self) -> bool {
        self.shm.formats().contains(&wl_shm::Format::Xbgr8888)
    }

    /// Ce tampon peut-il être affiché avec les bonnes couleurs ?
    pub fn takes(&self, d: &Dmabuf) -> bool {
        self.dmabuf.is_some()
            && self.formats.contains(&(d.fourcc, d.modifier))
            && (RGB_FORMATS.contains(&d.fourcc) || self.takes_color(d.color))
    }

    fn takes_color(&self, c: Color) -> bool {
        match self.color {
            Some(_) => self.colors.contains(&(c.matrix, c.full_range)),
            // Sans le protocole, le compositeur suppose du BT.601 « limited ».
            None => c.matrix == Matrix::Bt601 && !c.full_range,
        }
    }
}
