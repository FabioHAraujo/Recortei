//! Codificador do GIF: cada quadro guarda só o retângulo que mudou, com os px
//! iguais ao quadro anterior transparentes. Quadros idênticos viram tempo a
//! mais no anterior. Assim uma gravação de tela parada quase não ocupa espaço.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{sync_channel, SyncSender};
use std::thread::JoinHandle;
use std::time::Duration;

use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use tiny_skia::{IntSize, Pixmap};

use crate::overlay::resample_area;

/// Lado maior do GIF; áreas maiores são reduzidas.
const MAX_SIDE: u32 = 1280;
/// O NeuQuant olha 1 a cada N px. Regiões pequenas usam todos (senão faltam
/// amostras para a paleta); a partir daqui o N sobe até 10, o equilíbrio
/// sugerido por ele.
const PX_PER_STEP: usize = 20_000;
/// Cores por quadro: a que sobra das 256 é a transparente.
const COLORS: usize = 255;

/// Tamanho final do GIF de uma área `w×h`.
fn fit(w: u32, h: u32) -> (u32, u32) {
    let k = MAX_SIDE as f32 / w.max(h) as f32;
    if k >= 1.0 {
        return (w, h);
    }
    let f = |v: u32| ((v as f32 * k).round() as u32).max(1);
    (f(w), f(h))
}

/// Instante em centésimos de segundo, a unidade do GIF.
fn centis(t: Duration) -> u64 {
    t.as_millis() as u64 / 10
}

struct Pending {
    frame: Frame<'static>,
    start: u64,
}

struct Writer<W: Write> {
    enc: Encoder<W>,
    size: (u32, u32),
    /// Último quadro (RGBA) e o que falta gravar: a duração de um quadro só
    /// é conhecida quando chega o seguinte.
    prev: Vec<u8>,
    pending: Option<Pending>,
}

impl<W: Write> Writer<W> {
    fn new(out: W, w: u32, h: u32) -> Result<Self, String> {
        let (gw, gh) = (dim(w)?, dim(h)?);
        let mut enc = Encoder::new(out, gw, gh, &[]).map_err(|e| e.to_string())?;
        enc.set_repeat(Repeat::Infinite)
            .map_err(|e| e.to_string())?;
        Ok(Writer {
            enc,
            size: (w, h),
            prev: Vec::new(),
            pending: None,
        })
    }

    /// Acrescenta um quadro RGBA que aparece no instante `t`.
    fn push(&mut self, rgba: Vec<u8>, t: Duration) -> Result<(), String> {
        let (w, h) = self.size;
        let frame = if self.prev.is_empty() {
            encode(&rgba, None, w, (0, 0, w, h))?
        } else {
            let Some(b) = changed(&self.prev, &rgba, w) else {
                return Ok(());
            };
            encode(&rgba, Some(&self.prev), w, b)?
        };
        self.flush(t)?;
        self.pending = Some(Pending {
            frame,
            start: centis(t),
        });
        self.prev = rgba;
        Ok(())
    }

    /// Grava o quadro pendente, que fica na tela até `end`.
    fn flush(&mut self, end: Duration) -> Result<(), String> {
        let Some(mut p) = self.pending.take() else {
            return Ok(());
        };
        // abaixo de 2 os navegadores trocam por 10
        let delay = centis(end).saturating_sub(p.start).max(2);
        p.frame.delay = delay.min(u16::MAX as u64) as u16;
        self.enc.write_frame(&p.frame).map_err(|e| e.to_string())
    }
}

fn dim(v: u32) -> Result<u16, String> {
    u16::try_from(v).map_err(|_| "área grande demais para um GIF".into())
}

/// Menor retângulo (x, y, largura, altura) que contém todos os px diferentes.
fn changed(a: &[u8], b: &[u8], w: u32) -> Option<(u32, u32, u32, u32)> {
    let row = w as usize * 4;
    let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, None, 0);
    for (y, (ra, rb)) in a.chunks_exact(row).zip(b.chunks_exact(row)).enumerate() {
        if ra == rb {
            continue;
        }
        let differs = |x: &usize| ra[x * 4..x * 4 + 4] != rb[x * 4..x * 4 + 4];
        let first = (0..w as usize).find(differs)?;
        let last = (0..w as usize).rev().find(differs)?;
        x0 = x0.min(first);
        x1 = x1.max(last);
        y0.get_or_insert(y);
        y1 = y;
    }
    let y0 = y0?;
    Some((
        x0 as u32,
        y0 as u32,
        (x1 - x0 + 1) as u32,
        (y1 - y0 + 1) as u32,
    ))
}

/// Quadro com a região `(x, y, bw, bh)` de `cur`; px iguais aos de `prev`
/// ficam transparentes. A paleta sai só dos px visíveis: exata até 255 cores,
/// senão pelo NeuQuant.
fn encode(
    cur: &[u8],
    prev: Option<&[u8]>,
    w: u32,
    (x, y, bw, bh): (u32, u32, u32, u32),
) -> Result<Frame<'static>, String> {
    let offsets =
        || (y..y + bh).flat_map(move |yy| (x..x + bw).map(move |xx| (yy * w + xx) as usize * 4));
    let visible = |i: usize| prev.is_none_or(|p| p[i..i + 4] != cur[i..i + 4]);

    let mut exact: HashMap<[u8; 3], u8> = HashMap::new();
    let mut palette: Vec<u8> = Vec::new();
    let mut fits = true;
    for i in offsets().filter(|&i| visible(i)) {
        let c = [cur[i], cur[i + 1], cur[i + 2]];
        if exact.contains_key(&c) {
            continue;
        }
        if exact.len() == COLORS {
            fits = false;
            break;
        }
        exact.insert(c, exact.len() as u8);
        palette.extend_from_slice(&c);
    }

    let clear;
    let buffer: Vec<u8> = if fits {
        clear = exact.len() as u8;
        offsets()
            .map(|i| {
                if visible(i) {
                    exact[&[cur[i], cur[i + 1], cur[i + 2]]]
                } else {
                    clear
                }
            })
            .collect()
    } else {
        let px: Vec<u8> = offsets()
            .filter(|&i| visible(i))
            .flat_map(|i| [cur[i], cur[i + 1], cur[i + 2], 255])
            .collect();
        let nq = NeuQuant::new(
            (px.len() / 4 / PX_PER_STEP).clamp(1, 10) as i32,
            COLORS,
            &px,
        );
        palette = nq.color_map_rgb();
        clear = COLORS as u8;
        // a tela repete muito as cores: guarda as já procuradas
        let mut seen: HashMap<[u8; 3], u8> = HashMap::new();
        offsets()
            .map(|i| {
                if !visible(i) {
                    return clear;
                }
                let c = [cur[i], cur[i + 1], cur[i + 2]];
                *seen
                    .entry(c)
                    .or_insert_with(|| nq.index_of(&[c[0], c[1], c[2], 255]) as u8)
            })
            .collect()
    };
    palette.resize((clear as usize + 1) * 3, 0);
    Ok(Frame {
        left: dim(x)?,
        top: dim(y)?,
        width: dim(bw)?,
        height: dim(bh)?,
        dispose: DisposalMethod::Keep,
        transparent: prev.map(|_| clear),
        palette: Some(palette),
        buffer: Cow::Owned(buffer),
        ..Frame::default()
    })
}

/// Codifica numa thread própria. Se ela não acompanhar a captura, quadros são
/// pulados (a duração continua certa) em vez de a fila crescer.
pub struct Sink {
    tx: SyncSender<(Vec<u8>, Duration)>,
    thread: JoinHandle<Result<(), String>>,
    /// Fim da gravação, para a duração do último quadro.
    end: SyncSender<Duration>,
}

impl Sink {
    /// Grava em `path` quadros RGBA opacos de `w×h`.
    pub fn new(path: &Path, w: u32, h: u32) -> Result<Self, String> {
        let file = std::fs::File::create(path)
            .map_err(|e| format!("Erro criando {}: {e}", path.display()))?;
        let (gw, gh) = fit(w, h);
        let mut out = Writer::new(std::io::BufWriter::new(file), gw, gh)?;
        let (tx, rx) = sync_channel::<(Vec<u8>, Duration)>(2);
        let (end, end_rx) = sync_channel(1);
        let thread = std::thread::spawn(move || {
            for (mut rgba, t) in rx {
                if (gw, gh) != (w, h) {
                    let pm = IntSize::from_wh(w, h)
                        .and_then(|s| Pixmap::from_vec(rgba, s))
                        .ok_or("quadro com tamanho inválido")?;
                    rgba = resample_area(&pm, gw, gh).take();
                }
                out.push(rgba, t)?;
            }
            if out.prev.is_empty() {
                return Err("nenhum quadro chegou da tela".into());
            }
            out.flush(end_rx.recv().unwrap_or_default())?;
            // o Drop do codificador engoliria um erro de disco cheio
            let mut file = out.enc.into_inner().map_err(|e| e.to_string())?;
            file.flush().map_err(|e| e.to_string())
        });
        Ok(Sink { tx, thread, end })
    }

    /// Entrega um quadro sem esperar. `false` se a codificação já falhou (o
    /// erro sai no [`Sink::finish`]).
    pub fn push(&self, rgba: Vec<u8>, t: Duration) -> bool {
        use std::sync::mpsc::TrySendError;
        !matches!(
            self.tx.try_send((rgba, t)),
            Err(TrySendError::Disconnected(_))
        )
    }

    pub fn finish(self, end: Duration) -> Result<(), String> {
        let _ = self.end.try_send(end);
        drop(self.tx);
        self.thread
            .join()
            .map_err(|_| "a codificação do GIF falhou".to_string())?
            .map_err(|e| format!("Erro gravando o GIF: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 3]) -> Vec<u8> {
        [c[0], c[1], c[2], 255].repeat((w * h) as usize)
    }

    fn set(px: &mut [u8], w: u32, x: u32, y: u32, c: [u8; 3]) {
        let i = (y * w + x) as usize * 4;
        px[i..i + 3].copy_from_slice(&c);
    }

    /// Reproduz o GIF como um navegador: devolve (duração, imagem) de cada quadro.
    fn play(data: &[u8]) -> Vec<(u16, Vec<u8>)> {
        let mut o = gif::DecodeOptions::new();
        o.set_color_output(gif::ColorOutput::RGBA);
        let mut d = o.read_info(data).unwrap();
        let (w, h) = (d.width() as usize, d.height() as usize);
        let mut screen = vec![0u8; w * h * 4];
        let mut out = Vec::new();
        while let Some(f) = d.read_next_frame().unwrap() {
            for (n, px) in f.buffer.as_chunks::<4>().0.iter().enumerate() {
                let (fw, x, y) = (f.width as usize, f.left as usize, f.top as usize);
                let i = ((y + n / fw) * w + x + n % fw) * 4;
                if px[3] != 0 {
                    screen[i..i + 4].copy_from_slice(px);
                }
            }
            out.push((f.delay, screen.clone()));
        }
        out
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn repeated_frames_become_time_and_changes_are_exact() {
        let (w, h) = (40, 30);
        let a = solid(w, h, [10, 20, 30]);
        let mut b = a.clone();
        set(&mut b, w, 5, 6, [255, 0, 0]);
        set(&mut b, w, 9, 8, [0, 255, 0]);
        let mut data = Vec::new();
        let mut g = Writer::new(&mut data, w, h).unwrap();
        g.push(a.clone(), ms(0)).unwrap();
        g.push(a.clone(), ms(80)).unwrap(); // igual: só estende o primeiro
        g.push(b.clone(), ms(250)).unwrap();
        let f = &g.pending.as_ref().unwrap().frame;
        assert_eq!((f.left, f.top, f.width, f.height), (5, 6, 5, 3));
        g.push(a.clone(), ms(300)).unwrap(); // volta ao fundo
        g.flush(ms(1000)).unwrap();
        drop(g);
        assert_eq!(play(&data), vec![(25, a.clone()), (5, b), (70, a)]);
    }

    /// Com mais de 255 cores a paleta é aproximada, mas nenhum px novo pode
    /// ficar transparente (deixaria um rastro do quadro anterior).
    #[test]
    fn many_colors_leave_no_trail() {
        let (w, h) = (64, 64);
        let old = solid(w, h, [255, 0, 255]);
        let mut new = old.clone();
        for y in 0..h {
            for x in 0..w - 8 {
                set(&mut new, w, x, y, [(x * 4) as u8, (y * 4) as u8, 60]);
            }
        }
        let mut data = Vec::new();
        let mut g = Writer::new(&mut data, w, h).unwrap();
        g.push(old, ms(0)).unwrap();
        g.push(new.clone(), ms(100)).unwrap();
        g.flush(ms(200)).unwrap();
        drop(g);
        let shown = &play(&data)[1].1;
        for (got, want) in shown.as_chunks::<4>().0.iter().zip(new.as_chunks::<4>().0) {
            for c in 0..3 {
                assert!(
                    got[c].abs_diff(want[c]) < 40,
                    "{got:?} no lugar de {want:?}"
                );
            }
        }
    }

    #[test]
    fn sink_writes_a_reduced_file() {
        assert_eq!(fit(800, 600), (800, 600));
        assert_eq!(fit(2560, 1440), (1280, 720));
        let p = std::env::temp_dir().join(format!("recortei-gif-{}.gif", std::process::id()));
        let s = Sink::new(&p, 1600, 100).unwrap();
        assert!(s.push(solid(1600, 100, [1, 2, 3]), ms(0)));
        s.finish(ms(500)).unwrap();
        let frames = play(&std::fs::read(&p).unwrap());
        std::fs::remove_file(&p).unwrap();
        assert_eq!(frames, vec![(50, solid(1280, 80, [1, 2, 3]))]);
    }

    #[test]
    fn recording_without_frames_is_an_error() {
        let p = std::env::temp_dir().join(format!("recortei-vazio-{}.gif", std::process::id()));
        let s = Sink::new(&p, 64, 64).unwrap();
        assert!(s.finish(ms(500)).is_err());
        std::fs::remove_file(&p).unwrap();
    }
}
