//! Capture d'un écran par `wlr-screencopy` (Hyprland, Sway…) : une image RGBA en mémoire.
//! Une connexion Wayland courte, fermée dès que l'image est copiée : aucun service en arrière-plan.
use memmap2::MmapMut;
use std::os::fd::{AsFd, FromRawFd, OwnedFd};
use wayland_client::Proxy as _;
use wayland_client::{
    globals::{registry_queue_init, GlobalListContents},
    protocol::{wl_buffer, wl_output, wl_registry, wl_shm, wl_shm_pool},
    Connection, Dispatch, QueueHandle, WEnum,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

/// Image d'un écran, en pixels physiques, octets R, G, B, A.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
struct St {
    names: Vec<(wl_output::WlOutput, String)>,
    /// Format demandé par le compositeur : (format, largeur, hauteur, pas).
    buf: Option<(wl_shm::Format, u32, u32, u32)>,
    buffer_done: bool,
    ready: bool,
    failed: bool,
    y_invert: bool,
}

/// Capture l'écran nommé (le premier si le nom est vide ou inconnu).
pub fn capture_output(name: &str) -> Result<Image, String> {
    let conn = Connection::connect_to_env().map_err(|e| format!("pas de session Wayland: {e}"))?;
    let (globals, mut queue) =
        registry_queue_init::<St>(&conn).map_err(|e| format!("registre Wayland: {e}"))?;
    let qh = queue.handle();
    let mut st = St::default();

    let outputs: Vec<(u32, u32)> = globals.contents().with_list(|l| {
        l.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version))
            .collect()
    });
    for (n, v) in outputs {
        // Version 4 : donne le nom (« DP-1 »), qui sert à retrouver l'écran dans hyprctl.
        let o = globals
            .registry()
            .bind::<wl_output::WlOutput, _, _>(n, v.min(4), &qh, ());
        st.names.push((o, String::new()));
    }
    queue
        .roundtrip(&mut st)
        .map_err(|e| format!("Wayland: {e}"))?;

    let manager: ZwlrScreencopyManagerV1 = globals.bind(&qh, 1..=3, ()).map_err(|_| {
        "ce compositeur n'offre pas wlr-screencopy (la capture n'est pas possible ici)".to_string()
    })?;
    let shm: wl_shm::WlShm = globals
        .bind(&qh, 1..=1, ())
        .map_err(|_| "wl_shm absent".to_string())?;

    let output = st
        .names
        .iter()
        .find(|(_, n)| n == name)
        .or_else(|| st.names.first())
        .map(|(o, _)| o.clone())
        .ok_or("aucun écran")?;

    let frame = manager.capture_output(0, &output, &qh, ());
    // `buffer_done` n'existe qu'à partir de la v3 ; avant, le tampon annoncé suffit.
    while !st.buffer_done && !st.failed && !(manager.version() < 3 && st.buf.is_some()) {
        queue
            .blocking_dispatch(&mut st)
            .map_err(|e| format!("Wayland: {e}"))?;
    }
    let (format, w, h, stride) = st.buf.ok_or("le compositeur n'a pas donné de tampon")?;
    if st.failed {
        return Err("capture refusée par le compositeur".into());
    }

    let size = (stride * h) as usize;
    let fd = memfd(size)?;
    let map = unsafe { MmapMut::map_mut(&fd) }.map_err(|e| format!("mmap: {e}"))?;
    let pool = shm.create_pool(fd.as_fd(), size as i32, &qh, ());
    let buffer = pool.create_buffer(0, w as i32, h as i32, stride as i32, format, &qh, ());
    frame.copy(&buffer);
    while !st.ready && !st.failed {
        queue
            .blocking_dispatch(&mut st)
            .map_err(|e| format!("Wayland: {e}"))?;
    }
    if st.failed {
        return Err("la capture a échoué (écran éteint ou verrouillé ?)".into());
    }
    let img = convert(&map[..], format, w, h, stride, st.y_invert)?;
    buffer.destroy();
    pool.destroy();
    frame.destroy();
    Ok(img)
}

fn memfd(size: usize) -> Result<OwnedFd, String> {
    // SAFETY: appels système simples ; le descripteur est aussitôt confié à OwnedFd.
    unsafe {
        let fd = libc::memfd_create(c"hyprsimple-shot".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err("memfd_create impossible".into());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        if libc::ftruncate(std::os::fd::AsRawFd::as_raw_fd(&fd), size as libc::off_t) != 0 {
            return Err("ftruncate impossible".into());
        }
        Ok(fd)
    }
}

/// Octets du compositeur → RGBA. Les formats 8 bits habituels sont gérés ; les autres (10 bits…)
/// font une erreur claire plutôt qu'une image aux couleurs fausses.
pub fn convert(
    src: &[u8],
    format: wl_shm::Format,
    w: u32,
    h: u32,
    stride: u32,
    y_invert: bool,
) -> Result<Image, String> {
    if w == 0 || h == 0 || u64::from(stride) < u64::from(w) * 4 {
        return Err(format!(
            "tampon de capture invalide ({w}×{h}, pas {stride})"
        ));
    }
    if (src.len() as u64) < u64::from(stride) * u64::from(h) {
        return Err("tampon de capture trop court".into());
    }
    // Ordre des octets en mémoire (little-endian) : Argb8888 = B,G,R,A ; Abgr8888 = R,G,B,A.
    let bgr = match format {
        wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888 => true,
        wl_shm::Format::Abgr8888 | wl_shm::Format::Xbgr8888 => false,
        other => return Err(format!("format de pixels non géré : {other:?}")),
    };
    let (w, h, stride) = (w as usize, h as usize, stride as usize);
    if src.len() < stride * h {
        return Err("tampon trop court".into());
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = if y_invert { h - 1 - y } else { y };
        for px in src[row * stride..row * stride + w * 4].as_chunks::<4>().0 {
            let (r, b) = if bgr { (px[2], px[0]) } else { (px[0], px[2]) };
            rgba.extend_from_slice(&[r, px[1], b, 255]);
        }
    }
    Ok(Image {
        w: w as u32,
        h: h as u32,
        rgba,
    })
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for St {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, ()> for St {
    fn event(
        st: &mut Self,
        o: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            if let Some(e) = st.names.iter_mut().find(|(x, _)| x == o) {
                e.1 = name;
            }
        }
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for St {
    fn event(
        st: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event as E;
        match event {
            E::Buffer {
                format: WEnum::Value(f),
                width,
                height,
                stride,
            } => st.buf = Some((f, width, height, stride)),
            E::BufferDone => st.buffer_done = true,
            E::Flags { flags } => {
                st.y_invert = matches!(flags, WEnum::Value(f) if f.contains(zwlr_screencopy_frame_v1::Flags::YInvert));
            }
            E::Ready { .. } => st.ready = true,
            E::Failed => st.failed = true,
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(St: ZwlrScreencopyManagerV1);
wayland_client::delegate_noop!(St: ignore wl_shm::WlShm);
wayland_client::delegate_noop!(St: wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(St: ignore wl_buffer::WlBuffer);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xrgb_becomes_rgba() {
        // Un pixel B=1, G=2, R=3 : rouge 3, vert 2, bleu 1, opaque.
        let img = convert(&[1, 2, 3, 0], wl_shm::Format::Xrgb8888, 1, 1, 4, false).unwrap();
        assert_eq!(img.rgba, vec![3, 2, 1, 255]);
    }

    #[test]
    fn xbgr_keeps_order_and_flip_reverses_rows() {
        let src = [1, 2, 3, 0, 4, 5, 6, 0];
        let img = convert(&src, wl_shm::Format::Xbgr8888, 1, 2, 4, true).unwrap();
        assert_eq!(img.rgba, vec![4, 5, 6, 255, 1, 2, 3, 255]);
    }

    #[test]
    fn unknown_format_is_an_error() {
        assert!(convert(&[0; 4], wl_shm::Format::Xrgb2101010, 1, 1, 4, false).is_err());
    }
}
