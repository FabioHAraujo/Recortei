//! Gravação da área selecionada em GIF ou vídeo.
//!
//! O app só guarda um [`Recording`]: a captura e a codificação rodam numa
//! thread, e o arquivo pronto volta como `UserEvent::Recorded`. O vídeo usa o
//! codificador do próprio sistema (Media Foundation no Windows, GStreamer no
//! Linux); o GIF é gerado aqui (ver [`gif`]).

#[cfg(windows)]
pub mod bar;
mod gif;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use self::linux as sys;
#[cfg(windows)]
use self::windows as sys;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tiny_skia::IntRect;
use winit::event_loop::EventLoopProxy;

use crate::app::UserEvent;
use crate::overlay::R;

/// Quadros por segundo de cada formato.
const GIF_FPS: u32 = 12;
const VIDEO_FPS: u32 = 30;
/// Um GIF longo fica enorme; depois disso a gravação para e é salva.
pub const GIF_LIMIT: Duration = Duration::from_secs(60);
/// Menor lado gravável (os codificadores H.264 recusam áreas minúsculas).
pub const MIN_SIDE: u32 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Gif,
    Video,
}

impl Format {
    fn fps(self) -> u32 {
        match self {
            Format::Gif => GIF_FPS,
            Format::Video => VIDEO_FPS,
        }
    }

    pub fn limit(self) -> Option<Duration> {
        (self == Format::Gif).then_some(GIF_LIMIT)
    }
}

/// O que gravar: a área e o monitor onde ela está.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    /// Área em px do screenshot.
    pub rect: IntRect,
    /// Região do screenshot que o monitor mostra.
    pub mon: R,
    /// Tamanho real do monitor em px (a transmissão do Linux vem nele).
    #[cfg_attr(windows, allow(dead_code))]
    pub mon_px: (u32, u32),
    /// Posição do monitor na área de trabalho, quando há mais de um.
    #[cfg_attr(windows, allow(dead_code))]
    pub mon_pos: Option<(i32, i32)>,
}

const RUN: u8 = 0;
const SAVE: u8 = 1;
const DISCARD: u8 = 2;

/// Pedido de parada, compartilhado com a thread da gravação.
#[derive(Clone, Default)]
struct Control(Arc<AtomicU8>);

impl Control {
    fn stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst) != RUN
    }

    fn discarded(&self) -> bool {
        self.0.load(Ordering::SeqCst) == DISCARD
    }

    /// Só o primeiro pedido vale (parar e depois descartar não perde o arquivo).
    fn request(&self, what: u8) {
        let _ = self
            .0
            .compare_exchange(RUN, what, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// Gravação em andamento.
pub struct Recording {
    ctl: Control,
    thread: Option<JoinHandle<()>>,
}

impl Recording {
    /// Começa a gravar; o fim chega como `UserEvent::Recorded` (`None` se a
    /// gravação foi descartada).
    pub fn start(area: Area, format: Format, proxy: EventLoopProxy<UserEvent>) -> Self {
        let ctl = Control::default();
        let c = ctl.clone();
        let thread = std::thread::spawn(move || {
            let result = record(area, format, &c);
            let _ = proxy.send_event(UserEvent::Recorded(result));
        });
        Recording {
            ctl,
            thread: Some(thread),
        }
    }

    /// Para e salva.
    pub fn stop(&self) {
        self.ctl.request(SAVE);
    }

    /// Para e joga fora.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    pub fn discard(&self) {
        self.ctl.request(DISCARD);
    }
}

impl Drop for Recording {
    /// Ao sair do app, dá tempo de fechar o arquivo (um MP4 sem o final não abre).
    fn drop(&mut self) {
        self.stop();
        let Some(t) = self.thread.take() else { return };
        let deadline = Instant::now() + Duration::from_secs(10);
        while !t.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Grava até o pedido de parada (ou o limite do formato).
fn record(area: Area, format: Format, ctl: &Control) -> Result<Option<PathBuf>, String> {
    let mut path = None;
    let result = sys::record(&area, format, ctl, &mut path);
    if result.is_err() || ctl.discarded() {
        if let Some(p) = &path {
            let _ = std::fs::remove_file(p); // arquivo pela metade
        }
    }
    result?;
    Ok(path.filter(|_| !ctl.discarded()))
}

/// Taxa de bits do vídeo, em bits por segundo: tela tem texto fino, então
/// fica um pouco acima do comum para vídeo de câmera.
fn bitrate(w: u32, h: u32) -> u32 {
    let bps = w as u64 * h as u64 * VIDEO_FPS as u64 * 12 / 100;
    bps.clamp(1_500_000, 24_000_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_stop_request_wins() {
        let c = Control::default();
        assert!(!c.stopped());
        c.request(SAVE);
        c.request(DISCARD);
        assert!(c.stopped() && !c.discarded());
        let c = Control::default();
        c.request(DISCARD);
        c.request(SAVE);
        assert!(c.discarded());
    }

    #[test]
    fn bitrate_has_limits() {
        assert_eq!(bitrate(64, 64), 1_500_000);
        assert_eq!(bitrate(1920, 1080), 7_464_960);
        assert_eq!(bitrate(7680, 4320), 24_000_000);
    }
}
