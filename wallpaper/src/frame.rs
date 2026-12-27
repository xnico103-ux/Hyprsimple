//! Une image vidéo décodée, telle qu'on la remet à l'affichage (OpenGL ou compositeur).
use std::any::Any;
use std::sync::Arc;

/// Garde le tampon d'origine en vie tant que quelqu'un le lit.
pub type Keep = Arc<dyn Any + Send + Sync>;

pub struct Frame {
    pub size: (u32, u32),
    pub data: Data,
}

pub enum Data {
    /// Tampon GPU, sans copie.
    Dmabuf(Dmabuf),
    /// Pixels RGBA en mémoire ; `stride` = octets par ligne.
    Pixels {
        stride: usize,
        rgba: Box<dyn AsRef<[u8]>>,
    },
}

pub struct Dmabuf {
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
    pub color: Color,
    pub keep: Keep,
}

/// Un plan d'un tampon DMA-BUF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plane {
    pub fd: i32,
    pub offset: u32,
    pub pitch: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Matrix {
    Bt601,
    Bt709,
    Bt2020,
}

/// Matrice et plage YUV d'un flux vidéo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub matrix: Matrix,
    pub full_range: bool,
}

impl Default for Color {
    /// BT.709 « limited » : le cas des décodeurs VA quand le flux ne précise rien.
    fn default() -> Self {
        Color {
            matrix: Matrix::Bt709,
            full_range: false,
        }
    }
}

impl Color {
    /// Lit le champ `colorimetry` des caps GStreamer : nom (`bt709`, `bt601`, `bt2020`, `srgb`…)
    /// ou forme canonique `plage:matrice:transfert:primaires`.
    pub fn from_gst(s: &str) -> Color {
        let d = Color::default();
        let with = |matrix| Color { matrix, ..d };
        match s {
            "bt709" => d,
            "bt601" => with(Matrix::Bt601),
            "bt2020" | "bt2100-pq" => with(Matrix::Bt2020),
            "srgb" => Color {
                full_range: true,
                ..d
            },
            _ => {
                let mut f = s.split(':').map(|x| x.parse::<u32>().ok());
                let range = f.next().flatten();
                let matrix = f.next().flatten();
                Color {
                    matrix: match matrix {
                        Some(4) => Matrix::Bt601,
                        Some(6) => Matrix::Bt2020,
                        _ => Matrix::Bt709,
                    },
                    full_range: range == Some(1),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorimetry_parsing() {
        assert_eq!(Color::from_gst("bt709"), Color::default());
        assert_eq!(Color::from_gst("bt601").matrix, Matrix::Bt601);
        assert_eq!(Color::from_gst("bt2020").matrix, Matrix::Bt2020);
        assert!(Color::from_gst("1:1:7:1").full_range);
        assert_eq!(Color::from_gst("2:4:2:4").matrix, Matrix::Bt601);
        assert_eq!(Color::from_gst("n'importe quoi"), Color::default());
    }
}
