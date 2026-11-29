//! Capture du moniteur par wlr-screencopy, dans le processus (pas de grim).

use crate::App;
use smithay_client_toolkit::shm::slot::Buffer;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    protocol::wl_shm,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, Flags, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

#[derive(Default)]
pub struct Capture {
    pub info: Option<(wl_shm::Format, u32, u32, u32)>,
    pub buffer: Option<Buffer>,
    pub y_invert: bool,
    pub done: bool,
    pub failed: bool,
}

impl App {
    fn start_copy(&mut self, frame: &ZwlrScreencopyFrameV1) {
        if self.capture.buffer.is_some() {
            return;
        }
        let Some((fmt, w, h, stride)) = self.capture.info else {
            self.capture.failed = true;
            return;
        };
        match self.pool.create_buffer(w as i32, h as i32, stride as i32, fmt) {
            Ok((buf, _)) => {
                frame.copy(buf.wl_buffer());
                self.capture.buffer = Some(buf);
            }
            Err(_) => self.capture.failed = true,
        }
    }

    /// Convertit le tampon capturé en RGBA opaque, plus sa version assombrie,
    /// en une passe répartie sur plusieurs cœurs.
    pub fn take_capture(&mut self) -> Option<(Vec<u8>, Vec<u8>, u32, u32)> {
        let (fmt, w, h, stride) = self.capture.info?;
        // Lecture directe du créneau : le tampon peut être attaché à l'écran
        // (affichage zéro copie) pendant qu'on le convertit.
        let slot = self.capture.buffer.as_ref()?.slot();
        let data: &[u8] = self.pool.raw_data_mut(&slot);
        let (w, h, stride) = (w as usize, h as usize, stride as usize);
        let swap = match fmt {
            wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => true,
            wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888 => false,
            _ => return None,
        };
        let y_invert = self.capture.y_invert;
        // Tampons déjà réservés et touchés pendant l'attente de la capture.
        let (mut src, mut dim) = match self.prealloc.take().and_then(|h| h.join().ok()) {
            Some((a, b)) if a.len() == w * h * 4 && b.len() == w * h * 4 => (a, b),
            _ => (vec![0u8; w * h * 4], vec![0u8; w * h * 4]),
        };
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
        let rows_per = h.div_ceil(threads);
        std::thread::scope(|sc| {
            for (k, (sc_chunk, dc_chunk)) in src
                .chunks_mut(rows_per * w * 4)
                .zip(dim.chunks_mut(rows_per * w * 4))
                .enumerate()
            {
                sc.spawn(move || {
                    let y0 = k * rows_per;
                    for (r, (srow, drow)) in sc_chunk
                        .chunks_exact_mut(w * 4)
                        .zip(dc_chunk.chunks_exact_mut(w * 4))
                        .enumerate()
                    {
                        let y = y0 + r;
                        let sy = if y_invert { h - 1 - y } else { y };
                        let inp = &data[sy * stride..sy * stride + w * 4];
                        for ((s, d), i) in srow
                            .chunks_exact_mut(4)
                            .zip(drow.chunks_exact_mut(4))
                            .zip(inp.chunks_exact(4))
                        {
                            let (r8, g8, b8) = if swap { (i[2], i[1], i[0]) } else { (i[0], i[1], i[2]) };
                            s[0] = r8;
                            s[1] = g8;
                            s[2] = b8;
                            s[3] = 255;
                            d[0] = ((r8 as u16 * 140) >> 8) as u8;
                            d[1] = ((g8 as u16 * 140) >> 8) as u8;
                            d[2] = ((b8 as u16 * 140) >> 8) as u8;
                            d[3] = 255;
                        }
                    }
                });
            }
        });
        Some((src, dim, w as u32, h as u32))
    }
}

impl Dispatch<ZwlrScreencopyManagerV1, ()> for App {
    fn event(
        _: &mut Self,
        _: &ZwlrScreencopyManagerV1,
        _: <ZwlrScreencopyManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for App {
    fn event(
        app: &mut Self,
        frame: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        match event {
            Event::Buffer { format, width, height, stride } => {
                app.log(&format!("capture : tampon proposé {format:?} {width}x{height}"));
                if let WEnum::Value(f) = format {
                    // On garde le premier format 8 bits proposé.
                    use wl_shm::Format as F;
                    let ok = matches!(f, F::Xrgb8888 | F::Argb8888 | F::Xbgr8888 | F::Abgr8888);
                    if ok && app.capture.info.is_none() {
                        app.capture.info = Some((f, width, height, stride));
                    }
                }
                if frame.version() < 3 {
                    app.start_copy(frame);
                }
            }
            Event::BufferDone => {
                app.log("capture : offres terminées, copie demandée");
                app.start_copy(frame)
            }
            Event::LinuxDmabuf { format, width, height } => {
                app.log(&format!("capture : dmabuf proposé {format:#x} {width}x{height}"));
            }
            Event::Flags { flags } => {
                if let WEnum::Value(f) = flags {
                    app.capture.y_invert = f.contains(Flags::YInvert);
                }
            }
            Event::Ready { .. } => {
                app.capture.done = true;
                frame.destroy();
                app.on_captured(qh);
            }
            Event::Failed => {
                app.capture.failed = true;
                frame.destroy();
                app.exit = true;
            }
            _ => {}
        }
    }
}
