//! Windows: captura da área com GDI e vídeo MP4 (H.264) pelo Media Foundation.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows::core::{Interface, GUID, HRESULT};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaBuffer, IMFMediaType, IMFSample, IMFSinkWriter, MFMediaType_Video,
    MFNominalRange_16_235, MFVideoFormat_H264, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709, MFSTARTUP_LITE,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, CURSORINFO, CURSOR_SHOWING,
    DI_NORMAL, ICONINFO, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use super::{bitrate, gif, Area, Control, Format};
use crate::output::new_path;

/// Tempo para a sobreposição sumir da tela antes do primeiro quadro.
const SETTLE: Duration = Duration::from_millis(200);

/// Canto da área de trabalho virtual, a origem do screenshot.
pub fn origin() -> (i32, i32) {
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
        )
    }
}

pub fn record(
    area: &Area,
    format: Format,
    ctl: &Control,
    path: &mut Option<PathBuf>,
) -> Result<(), String> {
    let (ox, oy) = origin();
    let (mut w, mut h) = (area.rect.width(), area.rect.height());
    if format == Format::Video {
        (w, h) = (w & !1, h & !1); // o H.264 exige lados pares
    }
    std::thread::sleep(SETTLE);
    let mut screen = Grabber::new(ox + area.rect.x(), oy + area.rect.y(), w, h)?;
    match format {
        Format::Gif => {
            let file = path.insert(new_path("gif")?);
            let sink = gif::Sink::new(file, w, h)?;
            let end = each_frame(format, ctl, |t| {
                screen.grab();
                Ok(sink.push(screen.rgba(), t))
            })?;
            sink.finish(end)
        }
        Format::Video => {
            let mf = Mf::start()?;
            let file = path.insert(new_path("mp4")?);
            let mp4 = Mp4::new(&mf, file, w, h)?;
            each_frame(format, ctl, |t| {
                screen.grab();
                mp4.write(screen.bgra(), t).map(|_| true)
            })?;
            mp4.finish()
        }
    }
}

/// Chama `f` com o instante de cada quadro até a parada, o limite do formato
/// ou `f` devolver `false`; devolve a duração. Se um quadro atrasa, os
/// seguintes pulam em vez de acumular.
fn each_frame(
    format: Format,
    ctl: &Control,
    mut f: impl FnMut(Duration) -> Result<bool, String>,
) -> Result<Duration, String> {
    let step = Duration::from_secs(1) / format.fps();
    let start = Instant::now();
    loop {
        let t = start.elapsed();
        if ctl.stopped() || format.limit().is_some_and(|l| t >= l) || !f(t)? {
            return Ok(start.elapsed());
        }
        let n = start.elapsed().as_nanos() / step.as_nanos() + 1;
        let next = start + step * n as u32;
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
}

// ---------------------------------------------------------------- captura
/// Copia sempre a mesma área da tela, com o cursor, para um buffer próprio.
struct Grabber {
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *const u8,
}

impl Grabber {
    fn new(x: i32, y: i32, w: u32, h: u32) -> Result<Self, String> {
        unsafe {
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w as i32;
            bi.bmiHeader.biHeight = -(h as i32); // de cima para baixo
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB;
            let screen = GetDC(null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bits: *mut c_void = null_mut();
            let bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(mem);
                ReleaseDC(null_mut(), screen);
                return Err("não foi possível preparar a captura da tela".into());
            }
            let old = SelectObject(mem, bmp as _);
            Ok(Grabber {
                x,
                y,
                w,
                h,
                screen,
                mem,
                bmp,
                old,
                bits: bits as *const u8,
            })
        }
    }

    /// Atualiza o buffer. Se a tela não puder ser lida (bloqueio, pedido de
    /// administrador), fica o quadro anterior.
    fn grab(&mut self) {
        unsafe {
            // sem CAPTUREBLT: ele faz o cursor piscar a cada quadro, e com o
            // DWM as janelas em camadas já aparecem
            let (w, h) = (self.w as i32, self.h as i32);
            if BitBlt(self.mem, 0, 0, w, h, self.screen, self.x, self.y, SRCCOPY) != 0 {
                self.draw_cursor();
            }
            GdiFlush();
        }
    }

    unsafe fn draw_cursor(&self) {
        let mut ci: CURSORINFO = std::mem::zeroed();
        ci.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut ci) == 0 || ci.flags != CURSOR_SHOWING {
            return;
        }
        let mut ii: ICONINFO = std::mem::zeroed();
        if GetIconInfo(ci.hCursor, &mut ii) == 0 {
            return;
        }
        DeleteObject(ii.hbmMask as _);
        DeleteObject(ii.hbmColor as _);
        let x = ci.ptScreenPos.x - ii.xHotspot as i32 - self.x;
        let y = ci.ptScreenPos.y - ii.yHotspot as i32 - self.y;
        DrawIconEx(self.mem, x, y, ci.hCursor, 0, 0, 0, null_mut(), DI_NORMAL);
    }

    fn bgra(&self) -> &[u8] {
        // o DIB tem w×h px de 4 bytes e vive enquanto o Grabber viver
        unsafe { std::slice::from_raw_parts(self.bits, self.w as usize * self.h as usize * 4) }
    }

    fn rgba(&self) -> Vec<u8> {
        let mut v = self.bgra().to_vec();
        for px in v.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        v
    }
}

impl Drop for Grabber {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            DeleteObject(self.bmp as _);
            DeleteDC(self.mem);
            ReleaseDC(null_mut(), self.screen);
        }
    }
}

// ---------------------------------------------------------------- vídeo
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;
type Create = unsafe extern "system" fn(*mut *mut c_void) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, *mut *mut c_void) -> HRESULT;
type CreateWriter =
    unsafe extern "system" fn(*const u16, *mut c_void, *mut c_void, *mut *mut c_void) -> HRESULT;

/// Funções do Media Foundation, carregadas só na hora de gravar: as edições N
/// do Windows vêm sem ele, e uma importação direta impediria o app de abrir.
struct Mf {
    shutdown: Shutdown,
    media_type: Create,
    sample: Create,
    buffer: CreateBuffer,
    sink_writer: CreateWriter,
}

impl Mf {
    fn start() -> Result<Self, String> {
        const MISSING: &str = "o Windows está sem os recursos de mídia. Nas edições N, instale o \
                               “Media Feature Pack” em Recursos opcionais";
        unsafe {
            let load = |dll: &str| {
                let name: Vec<u16> = dll.encode_utf16().chain([0]).collect();
                LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
            };
            let (plat, rw) = (load("mfplat.dll"), load("mfreadwrite.dll"));
            if plat.is_null() || rw.is_null() {
                return Err(MISSING.into());
            }
            // as assinaturas são as do mfapi.h e do mfreadwrite.h
            macro_rules! get {
                ($dll:expr, $name:literal, $ty:ty) => {{
                    let f = GetProcAddress($dll, $name.as_ptr().cast()).ok_or(MISSING)?;
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(f)
                }};
            }
            let startup = get!(plat, c"MFStartup", Startup);
            let mf = Mf {
                shutdown: get!(plat, c"MFShutdown", Shutdown),
                media_type: get!(plat, c"MFCreateMediaType", Create),
                sample: get!(plat, c"MFCreateSample", Create),
                buffer: get!(plat, c"MFCreateMemoryBuffer", CreateBuffer),
                sink_writer: get!(rw, c"MFCreateSinkWriterFromURL", CreateWriter),
            };
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let Err(e) = startup(MF_VERSION, MFSTARTUP_LITE).ok() {
                CoUninitialize();
                return Err(e.to_string());
            }
            Ok(mf)
        }
    }
}

impl Drop for Mf {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
            CoUninitialize();
        }
    }
}

/// Transforma o ponteiro devolvido por uma função `MFCreate…` no objeto COM.
unsafe fn com<T: Interface>(
    f: impl FnOnce(*mut *mut c_void) -> HRESULT,
) -> windows::core::Result<T> {
    let mut p = null_mut();
    f(&mut p).ok()?;
    Ok(T::from_raw(p))
}

struct Mp4<'a> {
    mf: &'a Mf,
    writer: IMFSinkWriter,
    stream: u32,
    w: usize,
    h: usize,
}

impl<'a> Mp4<'a> {
    fn new(mf: &'a Mf, path: &Path, w: u32, h: u32) -> Result<Self, String> {
        Self::open(mf, path, w, h).map_err(|e| format!("Erro iniciando o vídeo: {e}"))
    }

    fn open(mf: &'a Mf, path: &Path, w: u32, h: u32) -> windows::core::Result<Self> {
        let url: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let writer: IMFSinkWriter =
                com(|p| (mf.sink_writer)(url.as_ptr(), null_mut(), null_mut(), p))?;
            let video = |sub: &GUID| -> windows::core::Result<IMFMediaType> {
                let t: IMFMediaType = com(|p| (mf.media_type)(p))?;
                let pair = |a: u32, b: u32| (a as u64) << 32 | b as u64;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, pair(super::VIDEO_FPS, 1))?;
                t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
                t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
                t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
                Ok(t)
            };
            let out = video(&MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, bitrate(w, h))?;
            let stream = writer.AddStream(&out)?;
            let input = video(&MFVideoFormat_NV12)?;
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w)?;
            writer.SetInputMediaType(stream, &input, None)?;
            writer.BeginWriting()?;
            Ok(Mp4 {
                mf,
                writer,
                stream,
                w: w as usize,
                h: h as usize,
            })
        }
    }

    fn write(&self, bgra: &[u8], t: Duration) -> Result<(), String> {
        let size = self.w * self.h * 3 / 2;
        let run = || -> windows::core::Result<()> {
            unsafe {
                let buf: IMFMediaBuffer = com(|p| (self.mf.buffer)(size as u32, p))?;
                let mut data = null_mut();
                buf.Lock(&mut data, None, None)?;
                to_nv12(bgra, self.w, std::slice::from_raw_parts_mut(data, size));
                buf.Unlock()?;
                buf.SetCurrentLength(size as u32)?;
                let sample: IMFSample = com(|p| (self.mf.sample)(p))?;
                sample.AddBuffer(&buf)?;
                // em unidades de 100 ns
                sample.SetSampleTime((t.as_nanos() / 100) as i64)?;
                sample.SetSampleDuration(10_000_000 / super::VIDEO_FPS as i64)?;
                self.writer.WriteSample(self.stream, &sample)
            }
        };
        run().map_err(|e| format!("Erro gravando o vídeo: {e}"))
    }

    fn finish(self) -> Result<(), String> {
        unsafe { self.writer.Finalize() }.map_err(|e| format!("Erro finalizando o vídeo: {e}"))
    }
}

/// BGRA → NV12 em BT.709, a matriz declarada no arquivo (a conversão do
/// Media Foundation usa BT.601 e deixaria as cores trocadas). `w` é par.
fn to_nv12(bgra: &[u8], w: usize, out: &mut [u8]) {
    let (luma, chroma) = out.split_at_mut(bgra.len() / 4);
    for (y, p) in luma.iter_mut().zip(bgra.as_chunks::<4>().0) {
        let (b, g, r) = (p[0] as i32, p[1] as i32, p[2] as i32);
        *y = ((47 * r + 157 * g + 16 * b + 128) >> 8) as u8 + 16;
    }
    let rows = bgra.chunks_exact(w * 8); // duas linhas de px por linha de croma
    for (uv, two) in chroma.chunks_exact_mut(w).zip(rows) {
        let (top, bottom) = two.split_at(w * 4);
        for ((uv, a), b) in uv
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(top.as_chunks::<8>().0)
            .zip(bottom.as_chunks::<8>().0)
        {
            let sum = |c: usize| (a[c] as i32) + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32;
            let (b, g, r) = (sum(0), sum(1), sum(2));
            uv[0] = (((-26 * r - 86 * g + 112 * b + 512) >> 10) + 128) as u8;
            uv[1] = (((112 * r - 102 * g - 10 * b + 512) >> 10) + 128) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_reference_colors() {
        // (BGRA, Y, U, V) em BT.709 com faixa limitada
        for (px, want) in [
            ([0, 0, 0, 255], [16, 128, 128]),
            ([255, 255, 255, 255], [235, 128, 128]),
            ([0, 0, 255, 255], [63, 102, 240]),
            ([0, 255, 0, 255], [173, 42, 26]),
            ([255, 0, 0, 255], [32, 240, 118]),
        ] {
            let mut out = [0u8; 6];
            to_nv12(&px.repeat(4), 2, &mut out);
            for (got, want) in [out[0], out[4], out[5]].iter().zip(want) {
                assert!(got.abs_diff(want) <= 1, "{px:?}: {out:?}");
            }
        }
    }

    /// Grava 2 s da tela de verdade em `Imagens/Recortei`, para conferir à mão:
    /// `cargo test -- --ignored records_the_screen`
    #[test]
    #[ignore = "captura a tela"]
    fn records_the_screen() {
        for format in [Format::Gif, Format::Video] {
            let ctl = Control::default();
            let area = Area {
                rect: tiny_skia::IntRect::from_xywh(100, 100, 641, 361).unwrap(),
                mon: crate::overlay::R::new(0.0, 0.0, 1920.0, 1080.0),
                mon_px: (1920, 1080),
                mon_pos: None,
            };
            let c = ctl.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(2) + SETTLE);
                c.request(super::super::SAVE);
            });
            let p = super::super::record(area, format, &ctl).unwrap().unwrap();
            assert!(std::fs::metadata(&p).unwrap().len() > 500);
            println!("{}", p.display());
        }
    }
}
