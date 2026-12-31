//! Linux: transmissão do monitor pelo portal ScreenCast (Wayland e X11) lida
//! pelo GStreamer do sistema (`gst-launch-1.0`), que corta a área e entrega os
//! quadros crus. No vídeo, um segundo `gst-launch-1.0` codifica o arquivo.
//!
//! O ritmo é o do relógio daqui: a transmissão só manda quadro quando a tela
//! muda, e o relógio dela pode saltar no começo.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use zbus::blocking::Connection;
use zbus::zvariant::{self, ObjectPath, OwnedValue, Value};

use super::{bitrate, gif, Area, Control, Format};
use crate::config::Config;
use crate::output::new_path;
use crate::platform::{self, PORTAL_DEST, PORTAL_PATH};

const SCREENCAST: &str = "org.freedesktop.portal.ScreenCast";
const NO_GST: &str =
    "Para gravar, instale o GStreamer com o plugin do PipeWire (no Debian/Ubuntu: \
                      gstreamer1.0-tools, gstreamer1.0-plugins-good e gstreamer1.0-pipewire).";
/// Tempo máximo para fechar o arquivo depois da parada.
const CLOSE: Duration = Duration::from_secs(10);

pub fn record(
    area: &Area,
    format: Format,
    ctl: &Control,
    path: &mut Option<PathBuf>,
) -> Result<(), String> {
    // antes de pedir a permissão ao usuário
    if !has("pipewiresrc") {
        return Err(NO_GST.into());
    }
    let conn = platform::connect().map_err(|e| format!("Sem conexão com o D-Bus: {e}"))?;
    let Some(cast) = open_cast(&conn, area)? else {
        ctl.request(super::DISCARD); // o usuário cancelou o pedido
        return Ok(());
    };
    if ctl.stopped() {
        return Ok(()); // desistiu com o pedido ainda aberto
    }
    let source = format!("pipewiresrc fd=0 path={} {}", cast.node, source_options());
    // a transmissão dura enquanto `conn` existir
    run(&source, Some(cast.remote), area, format, ctl, path)
}

/// Opções do `pipewiresrc` para ele entregar cada quadro assim que chega.
///
/// - `always-copy` devolve logo os poucos buffers do compositor, que sem eles
///   para de mandar quadros.
/// - O resto desliga a espera pelo relógio: se o primeiro quadro vem vazio (com
///   horário zero), o GStreamer acerta o relógio por ele e segura os seguintes
///   por minutos, com a imagem congelada.
fn source_options() -> String {
    let mut o = "always-copy=true stream-properties=p,stream.is-live=false".to_string();
    // só existe nas versões mais novas do PipeWire
    let info = Command::new("gst-inspect-1.0").arg("pipewiresrc").output();
    if info.is_ok_and(|i| String::from_utf8_lossy(&i.stdout).contains("provide-clock")) {
        o += " provide-clock=false";
    }
    o
}

/// Roda a gravação com `source` (elementos do GStreamer) como origem.
/// `remote` vira a entrada padrão do processo: assim o descritor do PipeWire
/// chega a ele como `fd=0`, sem precisar de código `unsafe`.
fn run(
    source: &str,
    remote: Option<OwnedFd>,
    area: &Area,
    format: Format,
    ctl: &Control,
    path: &mut Option<PathBuf>,
) -> Result<(), String> {
    let crop = Crop::new(area, format)?;
    let mut args: Vec<String> = vec!["-q".into()];
    args.extend(source.split(' ').map(Into::into));
    args.extend(crop.elements(area.mon_px, format));
    let stdin = remote.map_or_else(Stdio::null, Stdio::from);
    match format {
        Format::Gif => {
            let file = path.insert(new_path("gif")?);
            let sink = gif::Sink::new(file, crop.w, crop.h)?;
            let mut gst = Gst::spawn(&args, stdin)?;
            let frames = gst.frames(crop.w as usize * crop.h as usize * 4)?;
            let end = pace(&mut gst, &frames, format, ctl, |frame, new, t| {
                if !new {
                    return Ok(true);
                }
                let mut rgba = frame.to_vec();
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                Ok(sink.push(rgba, t))
            })?;
            sink.finish(end)
        }
        Format::Video => {
            let (ext, encoder) = video_encoder(&crop)?;
            let file = path.insert(new_path(ext)?);
            let mut enc = words(&format!(
                "-q fdsrc fd=0 ! rawvideoparse format=nv12 width={} height={} framerate={}/1 !",
                crop.w,
                crop.h,
                format.fps()
            ));
            enc.extend(encoder);
            enc.extend(["filesink".into(), format!("location={}", file.display())]);
            let mut gst = Gst::spawn(&args, stdin)?;
            let frames = gst.frames(crop.nv12_size())?;
            let mut out = Gst::spawn(&enc, Stdio::piped())?;
            let mut pipe = out.child.stdin.take().ok_or("GStreamer sem entrada")?;
            pace(&mut gst, &frames, format, ctl, |frame, _, _| {
                let sent = pipe.write_all(frame);
                sent.map(|()| true).map_err(|_| out.error())
            })?;
            drop(pipe); // fim da entrada: o GStreamer fecha o arquivo e sai
            out.finish()
        }
    }
}

/// Chama `f` no ritmo do formato com o quadro mais recente, se ele é novo e o
/// instante, até a parada ou `f` devolver `false`; devolve a duração. Enquanto
/// a tela não muda, o quadro se repete.
fn pace(
    gst: &mut Gst,
    frames: &Receiver<Vec<u8>>,
    format: Format,
    ctl: &Control,
    mut f: impl FnMut(&[u8], bool, Duration) -> Result<bool, String>,
) -> Result<Duration, String> {
    let mut latest: Option<(Instant, Vec<u8>)> = None;
    let (mut new, mut done) = (false, 0);
    let time =
        |l: &Option<(Instant, Vec<u8>)>| l.as_ref().map_or(Duration::ZERO, |l| l.0.elapsed());
    while !ctl.stopped() && format.limit().is_none_or(|l| time(&latest) < l) {
        match frames.recv_timeout(Duration::from_millis(10)) {
            Ok(frame) => {
                let start = latest.map_or_else(Instant::now, |(start, _)| start);
                latest = Some((start, frame));
                new = true;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        let Some((start, frame)) = &latest else {
            continue;
        };
        let t = start.elapsed();
        let due = t.as_millis() as u64 * format.fps() as u64 / 1000 + 1;
        while done < due && !ctl.stopped() {
            if !f(frame, new, t)? {
                return Ok(t);
            }
            new = false;
            done += 1;
        }
    }
    let end = time(&latest);
    match &latest {
        // caiu logo no começo: não há o que salvar
        Some(_) if !ctl.stopped() && end < Duration::from_secs(1) => return Err(gst.error()),
        // a última mudança pode ter chegado depois do último instante
        Some((_, frame)) if new => {
            f(frame, true, end)?;
        }
        Some(_) => {}
        None if ctl.stopped() => return Err("Nenhum quadro chegou da tela.".into()),
        None => return Err(gst.error()),
    }
    Ok(end)
}

// ---------------------------------------------------------------- GStreamer
fn words(s: &str) -> Vec<String> {
    s.split(' ').map(Into::into).collect()
}

/// O elemento existe neste sistema?
fn has(element: &str) -> bool {
    Command::new("gst-inspect-1.0")
        .args(["--exists", element])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// MP4 se houver um codificador H.264 (ele vem num pacote à parte em várias
/// distros); senão WebM.
fn video_encoder(crop: &Crop) -> Result<(&'static str, Vec<String>), String> {
    let bps = bitrate(crop.w, crop.h);
    let to_i420 = "videoconvert ! video/x-raw,format=I420 !";
    let h264 = "h264parse ! mp4mux !";
    if has("mp4mux") && has("h264parse") {
        if has("x264enc") {
            let k = bps / 1000;
            return Ok((
                "mp4",
                words(&format!(
                    "{to_i420} x264enc speed-preset=veryfast bitrate={k} key-int-max=60 ! {h264}"
                )),
            ));
        }
        if has("openh264enc") {
            return Ok((
                "mp4",
                words(&format!("{to_i420} openh264enc bitrate={bps} ! {h264}")),
            ));
        }
    }
    if has("vp8enc") && has("webmmux") {
        return Ok((
            "webm",
            words(&format!(
                "{to_i420} vp8enc deadline=1 cpu-used=8 threads=4 target-bitrate={bps} \
                 keyframe-max-dist=60 ! webmmux !"
            )),
        ));
    }
    Err(NO_GST.into())
}

/// Área a gravar em px da transmissão, que traz o monitor inteiro.
#[derive(Debug, PartialEq)]
struct Crop {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Crop {
    fn new(a: &Area, format: Format) -> Result<Self, String> {
        let (mw, mh) = a.mon_px;
        // o screenshot pode ter outra escala (monitores com escalas diferentes)
        let (kx, ky) = (mw as f32 / a.mon.w, mh as f32 / a.mon.h);
        let r = a.rect;
        let px = |v: f32, k: f32, max: u32| ((v * k).round().max(0.0) as u32).min(max);
        let x0 = px(r.x() as f32 - a.mon.x, kx, mw);
        let y0 = px(r.y() as f32 - a.mon.y, ky, mh);
        let x1 = px(r.right() as f32 - a.mon.x, kx, mw);
        let y1 = px(r.bottom() as f32 - a.mon.y, ky, mh);
        let (mut w, mut h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        if format == Format::Video {
            (w, h) = (w & !1, h & !1); // o H.264 exige lados pares
        }
        if w.min(h) < 16 {
            return Err("A área está fora do monitor.".into());
        }
        Ok(Crop { x: x0, y: y0, w, h })
    }

    /// Bytes de um quadro NV12 no GStreamer, que alinha as linhas em 4 bytes.
    fn nv12_size(&self) -> usize {
        self.w.next_multiple_of(4) as usize * self.h as usize * 3 / 2
    }

    /// Do monitor inteiro aos quadros crus da área, na saída padrão.
    fn elements(&self, (mw, mh): (u32, u32), format: Format) -> Vec<String> {
        let Crop { x, y, w, h } = *self;
        let (right, bottom) = (mw - x - w, mh - y - h);
        let pixels = match format {
            Format::Gif => "RGBA",
            Format::Video => "NV12",
        };
        // a fila descarta os quadros mais velhos se o resto não acompanhar; o
        // videoscale só age se a transmissão não vier no tamanho do monitor
        words(&format!(
            "! queue leaky=downstream max-size-buffers=2 ! videoconvert ! videoscale ! \
             video/x-raw,width={mw},height={mh},pixel-aspect-ratio=1/1 ! \
             videocrop left={x} top={y} right={right} bottom={bottom} ! \
             videoconvert ! video/x-raw,format={pixels} ! fdsink fd=1"
        ))
    }
}

struct Gst {
    child: Child,
    stderr: Option<std::thread::JoinHandle<String>>,
}

impl Gst {
    fn spawn(args: &[String], stdin: Stdio) -> Result<Self, String> {
        let mut child = Command::new("gst-launch-1.0")
            .args(args)
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{NO_GST} ({e})"))?;
        let stderr = child.stderr.take().map(|mut s| {
            std::thread::spawn(move || {
                let mut text = Vec::new();
                let _ = s.read_to_end(&mut text);
                String::from_utf8_lossy(&text).into_owned()
            })
        });
        Ok(Gst { child, stderr })
    }

    fn ended(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Quadros de `size` bytes lidos da saída. A leitura fica numa thread: com
    /// a tela parada não chega quadro, e a parada não pode depender disso.
    fn frames(&mut self, size: usize) -> Result<Receiver<Vec<u8>>, String> {
        let mut out = self.child.stdout.take().ok_or("GStreamer sem saída")?;
        let (tx, rx) = sync_channel(1);
        std::thread::spawn(move || loop {
            let mut frame = vec![0u8; size];
            // termina quando a transmissão acaba ou o processo é encerrado
            if out.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                break;
            }
        });
        Ok(rx)
    }

    /// Espera o processo terminar o arquivo e sair.
    fn finish(mut self) -> Result<(), String> {
        let deadline = Instant::now() + CLOSE;
        while !self.ended() {
            if Instant::now() > deadline {
                return Err("O GStreamer não terminou o vídeo.".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        match self.child.wait() {
            Ok(s) if s.success() => Ok(()),
            _ => Err(self.error()),
        }
    }

    /// O que o GStreamer reclamou (a primeira linha de erro).
    fn error(&mut self) -> String {
        let _ = self.child.kill();
        let text = self
            .stderr
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_default();
        let line = text
            .lines()
            .find(|l| l.contains("ERROR"))
            .or_else(|| text.lines().next())
            .unwrap_or("a transmissão da tela terminou");
        format!("O GStreamer parou: {line}")
    }
}

impl Drop for Gst {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------- portal
struct Cast {
    node: u32,
    remote: OwnedFd,
}

/// Abre a transmissão do monitor da área; `None` se o usuário cancelou.
///
/// O portal pergunta qual tela compartilhar só na primeira vez: ele devolve um
/// token que repete a escolha. Se ela for de outro monitor, pergunta de novo.
fn open_cast(c: &Connection, area: &Area) -> Result<Option<Cast>, String> {
    let saved = Config::load().screencast_token();
    let asked = saved.is_none();
    let Some((session, stream)) = start_cast(c, saved)? else {
        return Ok(None);
    };
    if stream.is_at(area.mon_pos) {
        return remote(c, &session, stream.node).map(Some);
    }
    let _ = c.call_method(
        Some(PORTAL_DEST),
        session.as_str(),
        Some("org.freedesktop.portal.Session"),
        "Close",
        &(),
    );
    if !asked {
        if let Some((session, stream)) = start_cast(c, None)? {
            if stream.is_at(area.mon_pos) {
                return remote(c, &session, stream.node).map(Some);
            }
        } else {
            return Ok(None);
        }
    }
    Err(
        "A tela escolhida não é a da área selecionada. Tente de novo e escolha o mesmo monitor."
            .into(),
    )
}

struct Stream {
    node: u32,
    /// Posição do monitor na área de trabalho, se o portal informou.
    pos: Option<(i32, i32)>,
}

impl Stream {
    fn is_at(&self, want: Option<(i32, i32)>) -> bool {
        match (self.pos, want) {
            (Some(a), Some(b)) => (a.0 - b.0).abs() <= 2 && (a.1 - b.1).abs() <= 2,
            _ => true,
        }
    }
}

fn start_cast(c: &Connection, token: Option<String>) -> Result<Option<(String, Stream)>, String> {
    // código 1: o usuário cancelou; os outros são erros do portal
    let request = |method: &str, (code, results): (u32, HashMap<String, OwnedValue>)| match code {
        0 => Ok(Some(results)),
        1 => Ok(None),
        n => Err(format!("O portal de gravação falhou ({method}: {n}).")),
    };
    let method = "CreateSession";
    let answer = platform::portal_request(c, SCREENCAST, method, |mut o| {
        o.insert("session_handle_token", Value::from("recortei"));
        (o,)
    })?;
    let Some(session) = request(method, answer)? else {
        return Ok(None);
    };
    let session = session
        .get("session_handle")
        .and_then(|v| match &**v {
            Value::Str(s) => Some(s.to_string()),
            Value::ObjectPath(p) => Some(p.to_string()),
            _ => None,
        })
        .ok_or("o portal não abriu a sessão de gravação")?;
    let handle = ObjectPath::try_from(session.clone()).map_err(|e| e.to_string())?;

    let cursor = cursor_mode(c);
    let method = "SelectSources";
    let answer = platform::portal_request(c, SCREENCAST, method, |mut o| {
        o.insert("types", Value::from(1u32)); // monitores
        o.insert("multiple", Value::from(false));
        o.insert("persist_mode", Value::from(2u32)); // até o usuário revogar
        if let Some(m) = cursor {
            o.insert("cursor_mode", Value::from(m));
        }
        if let Some(t) = token {
            o.insert("restore_token", Value::from(t));
        }
        (handle.clone(), o)
    })?;
    if request(method, answer)?.is_none() {
        return Ok(None);
    }

    let method = "Start";
    let answer = platform::portal_request(c, SCREENCAST, method, |o| (handle, "", o))?;
    let Some(results) = request(method, answer)? else {
        return Ok(None);
    };
    // o token vale uma vez só: cada gravação devolve o da próxima
    let next = results.get("restore_token").and_then(|v| match &**v {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    });
    Config::load().set_screencast_token(next);
    let stream = results
        .get("streams")
        .and_then(|v| parse_stream(v))
        .ok_or("o portal não informou a transmissão")?;
    Ok(Some((session, stream)))
}

/// Cursor desenhado na imagem (2), se o portal souber fazer isso.
fn cursor_mode(c: &Connection) -> Option<u32> {
    let reply = c
        .call_method(
            Some(PORTAL_DEST),
            PORTAL_PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(SCREENCAST, "AvailableCursorModes"),
        )
        .ok()?;
    let v: OwnedValue = reply.body().deserialize().ok()?;
    match &*v {
        Value::U32(modes) if modes & 2 != 0 => Some(2),
        _ => None,
    }
}

/// Primeira transmissão de `streams` (`a(ua{sv})`).
fn parse_stream(v: &Value) -> Option<Stream> {
    let Value::Array(list) = v else { return None };
    let Value::Structure(first) = list.iter().next()? else {
        return None;
    };
    let [Value::U32(node), Value::Dict(props)] = first.fields() else {
        return None;
    };
    let pos = props
        .iter()
        .find(|(k, _)| matches!(k, Value::Str(s) if s.as_str() == "position"))
        .and_then(|(_, v)| {
            let v = match v {
                Value::Value(inner) => inner,
                v => v,
            };
            match v {
                Value::Structure(s) => match s.fields() {
                    [Value::I32(x), Value::I32(y)] => Some((*x, *y)),
                    _ => None,
                },
                _ => None,
            }
        });
    Some(Stream { node: *node, pos })
}

fn remote(c: &Connection, session: &str, node: u32) -> Result<Cast, String> {
    let session = ObjectPath::try_from(session).map_err(|e| e.to_string())?;
    let msg = c
        .call_method(
            Some(PORTAL_DEST),
            PORTAL_PATH,
            Some(SCREENCAST),
            "OpenPipeWireRemote",
            &(session, HashMap::<&str, Value>::new()),
        )
        .map_err(|e| format!("O portal de gravação falhou: {e}"))?;
    let fd: zvariant::OwnedFd = msg.body().deserialize().map_err(|e| e.to_string())?;
    Ok(Cast {
        node,
        remote: fd.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::R;
    use tiny_skia::IntRect;

    fn area(rect: (i32, i32, u32, u32), mon: R, mon_px: (u32, u32)) -> Area {
        Area {
            rect: IntRect::from_xywh(rect.0, rect.1, rect.2, rect.3).unwrap(),
            mon,
            mon_px,
            mon_pos: None,
        }
    }

    #[test]
    fn crop_uses_monitor_pixels() {
        // segundo monitor a 100% ao lado de um a 200%: o screenshot vem ampliado
        let a = area(
            (3840 + 200, 100, 401, 300),
            R::new(3840.0, 0.0, 3840.0, 2160.0),
            (1920, 1080),
        );
        let c = Crop::new(&a, Format::Video).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (100, 50, 200, 150));
        // o que passa da borda do monitor é cortado
        let a = area(
            (1800, 1000, 400, 300),
            R::new(0.0, 0.0, 1920.0, 1080.0),
            (1920, 1080),
        );
        let c = Crop::new(&a, Format::Gif).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (1800, 1000, 120, 80));
    }

    #[test]
    fn stream_position() {
        let props: HashMap<&str, Value> =
            HashMap::from([("position", Value::from((1920i32, 0i32)))]);
        let s = parse_stream(&Value::from(vec![(42u32, props)])).unwrap();
        assert_eq!((s.node, s.pos), (42, Some((1920, 0))));
        assert!(s.is_at(Some((1920, 0))) && !s.is_at(Some((0, 0))));
        assert!(s.is_at(None));
    }

    /// O corte, a codificação e a parada com uma origem de teste no lugar da tela:
    /// `cargo test -- --ignored gstreamer`
    #[test]
    #[ignore = "precisa do GStreamer"]
    fn gstreamer_records_gif_and_video() {
        for format in [Format::Gif, Format::Video] {
            let a = area(
                (100, 50, 321, 241),
                R::new(0.0, 0.0, 640.0, 480.0),
                (640, 480),
            );
            let ctl = Control::default();
            let c = ctl.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                c.request(super::super::SAVE);
            });
            let mut path = None;
            run(
                "videotestsrc is-live=true",
                None,
                &a,
                format,
                &ctl,
                &mut path,
            )
            .unwrap();
            let path = path.unwrap();
            assert!(std::fs::metadata(&path).unwrap().len() > 1000);
            println!("{}", path.display());
        }
    }

    /// Gravação completa pelo portal da sessão atual (abre o pedido de tela):
    /// `cargo test -- --ignored portal_recording`
    #[test]
    #[ignore = "grava a tela pelo portal"]
    fn portal_recording() {
        for format in [Format::Gif, Format::Video] {
            let a = area(
                (10, 10, 400, 300),
                R::new(0.0, 0.0, 1280.0, 720.0),
                (1280, 720),
            );
            let ctl = Control::default();
            let c = ctl.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                c.request(super::super::SAVE);
            });
            let path = super::super::record(a, format, &ctl).unwrap().unwrap();
            assert!(std::fs::metadata(&path).unwrap().len() > 300);
            println!("{}", path.display());
        }
    }
}
