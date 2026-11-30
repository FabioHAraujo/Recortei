//! Detecção do que está sob o mouse antes de selecionar a área: janelas
//! (quando o sistema informa onde estão) e regiões retangulares achadas pelas
//! bordas do próprio screenshot (painéis, campos, botões, imagens...).
//!
//! As bordas são calculadas uma vez por captura (numa thread) e guardadas em
//! mapas de bits: só ficam as bordas retas e compridas, o que descarta o texto
//! e o ruído de fotos. Depois, a cada movimento do mouse, raios saem do ponto
//! para os quatro lados e as combinações de bordas encontradas viram
//! retângulos candidatos, aceitos se os quatro lados tiverem borda de verdade.

use tiny_skia::Pixmap;

use crate::overlay::R;

/// Diferença mínima (0–255, maior canal) entre pixels vizinhos para ser borda.
const THRESHOLD: i32 = 14;
/// Comprimento mínimo de uma borda reta (px da imagem).
const MIN_RUN: usize = 20;
/// Bordas consideradas em cada direção a partir do ponto.
const PER_SIDE: usize = 8;
/// Fração de cada lado do retângulo que precisa ter borda.
const COVERAGE: f32 = 0.75;
/// Menor lado aceito para uma região (px da imagem).
const MIN_SIDE: f32 = 16.0;
/// Cada lado precisa ter borda a até esta distância dos dois cantos (aceita
/// cantos arredondados e evita "emendar" bordas de coisas diferentes).
const CORNER: usize = 16;
/// Maior buraco aceito no meio de um lado: separa cartões vizinhos cujas
/// bordas ficam alinhadas (senão viravam um retângulo só).
const MAX_GAP: usize = 8;

/// Janela de nível superior informada pelo sistema (px da imagem), com os
/// controles filhos que estão visíveis.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WinRect {
    pub rect: R,
    pub children: Vec<R>,
}

pub struct Detector {
    w: usize,
    h: usize,
    row_words: usize,
    /// Bit (x, y): borda horizontal entre as linhas y−1 e y (por linha).
    hb: Vec<u64>,
    col_words: usize,
    /// Bit (x, y): borda vertical entre as colunas x−1 e x (por coluna).
    vb: Vec<u64>,
}

fn set_range(words: &mut [u64], from: usize, to: usize) {
    for i in from..to {
        words[i / 64] |= 1u64 << (i % 64);
    }
}

fn count_range(words: &[u64], from: usize, to: usize) -> u32 {
    if from >= to {
        return 0;
    }
    let (fw, fb) = (from / 64, from % 64);
    let (tw, tb) = (to / 64, to % 64);
    if fw == tw {
        return ((words[fw] >> fb) & ((1u64 << (tb - fb)) - 1)).count_ones();
    }
    let mut n = (words[fw] >> fb).count_ones();
    for w in &words[fw + 1..tw] {
        n += w.count_ones();
    }
    if tb > 0 {
        n += (words[tw] & ((1u64 << tb) - 1)).count_ones();
    }
    n
}

/// Borda em boa parte do trecho e perto das duas pontas.
fn side_ok(words: &[u64], from: usize, to: usize) -> bool {
    let len = to.saturating_sub(from);
    if len == 0 || (count_range(words, from, to) as f32) < COVERAGE * len as f32 {
        return false;
    }
    let c = CORNER.min(len / 3).max(1);
    if count_range(words, from, from + c) == 0 || count_range(words, to - c, to) == 0 {
        return false;
    }
    // buracos perto das pontas são cantos arredondados; no meio, limite curto
    let (a, b) = (from + c, to - c);
    a >= b || max_gap(words, a, b) <= MAX_GAP
}

/// Maior sequência de bits zerados em [from, to).
fn max_gap(words: &[u64], from: usize, to: usize) -> usize {
    let (mut best, mut run) = (0, 0);
    let mut i = from;
    while i < to {
        let (w, b) = (i / 64, i % 64);
        if b == 0 && i + 64 <= to && (words[w] == 0 || words[w] == u64::MAX) {
            if words[w] == 0 {
                run += 64;
            } else {
                best = best.max(run);
                run = 0;
            }
            i += 64;
            continue;
        }
        if words[w] >> b & 1 == 0 {
            run += 1;
        } else {
            best = best.max(run);
            run = 0;
        }
        i += 1;
    }
    best.max(run)
}

fn get(words: &[u64], i: usize) -> bool {
    words[i / 64] >> (i % 64) & 1 == 1
}

impl Detector {
    #[allow(clippy::needless_range_loop)] // x indexa a imagem e `vrun` juntos
    pub fn new(img: &Pixmap) -> Detector {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let row_words = w.div_ceil(64);
        let col_words = h.div_ceil(64);
        let mut hb = vec![0u64; row_words * h];
        let mut vb = vec![0u64; col_words * w];
        let px = img.data();
        let differs = |a: usize, b: usize| {
            let (a, b) = (&px[a * 4..a * 4 + 3], &px[b * 4..b * 4 + 3]);
            (0..3).any(|i| (a[i] as i32 - b[i] as i32).abs() > THRESHOLD)
        };
        // corridas verticais em andamento, coluna a coluna, varrendo por linhas
        let mut vrun = vec![0usize; w];
        let flush_v = |vb: &mut Vec<u64>, x: usize, end: usize, len: usize| {
            if len >= MIN_RUN {
                set_range(&mut vb[x * col_words..(x + 1) * col_words], end - len, end);
            }
        };
        for y in 0..h {
            let row = y * w;
            let mut hrun = 0usize;
            for x in 0..w {
                // borda horizontal (com a linha de cima)
                if y > 0 && differs(row + x, row + x - w) {
                    hrun += 1;
                } else {
                    if hrun >= MIN_RUN {
                        set_range(&mut hb[y * row_words..(y + 1) * row_words], x - hrun, x);
                    }
                    hrun = 0;
                }
                // borda vertical (com a coluna da esquerda)
                if x > 0 && differs(row + x, row + x - 1) {
                    vrun[x] += 1;
                } else {
                    flush_v(&mut vb, x, y, vrun[x]);
                    vrun[x] = 0;
                }
            }
            if hrun >= MIN_RUN {
                set_range(&mut hb[y * row_words..(y + 1) * row_words], w - hrun, w);
            }
        }
        for (x, &len) in vrun.iter().enumerate() {
            flush_v(&mut vb, x, h, len);
        }
        Detector {
            w,
            h,
            row_words,
            hb,
            col_words,
            vb,
        }
    }

    fn hbit(&self, x: usize, y: usize) -> bool {
        get(&self.hb[y * self.row_words..], x)
    }

    fn vbit(&self, x: usize, y: usize) -> bool {
        get(&self.vb[x * self.col_words..], y)
    }

    /// A linha `y` entre `x0` e `x1` é o lado de um retângulo?
    fn hside(&self, y: usize, x0: usize, x1: usize) -> bool {
        let row = &self.hb[y * self.row_words..(y + 1) * self.row_words];
        side_ok(row, x0, x1)
    }

    /// A coluna `x` entre `y0` e `y1` é o lado de um retângulo?
    fn vside(&self, x: usize, y0: usize, y1: usize) -> bool {
        let col = &self.vb[x * self.col_words..(x + 1) * self.col_words];
        side_ok(col, y0, y1)
    }

    /// Regiões retangulares que contêm o ponto, dentro de `bounds` (o
    /// monitor), da menor para a maior. Os limites de `bounds` contam como
    /// borda.
    pub fn regions(&self, x: f32, y: f32, bounds: R) -> Vec<R> {
        let bx0 = bounds.x.max(0.0) as usize;
        let by0 = bounds.y.max(0.0) as usize;
        let bx1 = (bounds.right().max(0.0) as usize).min(self.w);
        let by1 = (bounds.bottom().max(0.0) as usize).min(self.h);
        let (cx, cy) = (x.floor() as i64, y.floor() as i64);
        if cx < bx0 as i64 || cy < by0 as i64 || cx >= bx1 as i64 || cy >= by1 as i64 {
            return Vec::new();
        }
        let (cx, cy) = (cx as usize, cy as usize);
        let rows = [cy.saturating_sub(1), cy, (cy + 1).min(self.h - 1)];
        let cols = [cx.saturating_sub(1), cx, (cx + 1).min(self.w - 1)];
        let vhit = |x: usize| rows.iter().any(|&y| self.vbit(x, y));
        let hhit = |y: usize| cols.iter().any(|&x| self.hbit(x, y));

        // (posição, é limite do monitor)
        let collect = |range: &mut dyn Iterator<Item = usize>,
                       hit: &dyn Fn(usize) -> bool,
                       bound: usize|
         -> Vec<(usize, bool)> {
            let mut v: Vec<(usize, bool)> = Vec::new();
            for p in range {
                if v.len() >= PER_SIDE {
                    break;
                }
                if hit(p) && v.last().is_none_or(|&(q, _)| q.abs_diff(p) > 2) {
                    v.push((p, false));
                }
            }
            v.retain(|&(p, _)| p.abs_diff(bound) > 2);
            v.push((bound, true));
            v
        };
        let ls = collect(&mut (bx0 + 1..=cx).rev(), &vhit, bx0);
        let rs = collect(&mut (cx + 1..bx1), &vhit, bx1);
        let ts = collect(&mut (by0 + 1..=cy).rev(), &hhit, by0);
        let bs = collect(&mut (cy + 1..by1), &hhit, by1);

        // cada lado só depende de três posições: calcula as tabelas antes
        let side = |list_a: &[(usize, bool)],
                    list_b: &[(usize, bool)],
                    list_c: &[(usize, bool)],
                    f: &dyn Fn(usize, usize, usize) -> bool| {
            let mut t = vec![false; list_a.len() * list_b.len() * list_c.len()];
            for (i, &(a, ab)) in list_a.iter().enumerate() {
                for (j, &(b, _)) in list_b.iter().enumerate() {
                    for (k, &(c, _)) in list_c.iter().enumerate() {
                        t[(i * list_b.len() + j) * list_c.len() + k] = ab || (c > b && f(a, b, c));
                    }
                }
            }
            t
        };
        let top = side(&ts, &ls, &rs, &|y, x0, x1| self.hside(y, x0, x1));
        let bottom = side(&bs, &ls, &rs, &|y, x0, x1| self.hside(y, x0, x1));
        let left = side(&ls, &ts, &bs, &|x, y0, y1| self.vside(x, y0, y1));
        let right = side(&rs, &ts, &bs, &|x, y0, y1| self.vside(x, y0, y1));

        let (nl, nr, nt, nb) = (ls.len(), rs.len(), ts.len(), bs.len());
        let mut out = Vec::new();
        for (li, &(l, _)) in ls.iter().enumerate() {
            for (ri, &(r, _)) in rs.iter().enumerate() {
                if ((r - l) as f32) < MIN_SIDE {
                    continue;
                }
                for (ti, &(t, _)) in ts.iter().enumerate() {
                    if !top[(ti * nl + li) * nr + ri] {
                        continue;
                    }
                    for (bi, &(b, _)) in bs.iter().enumerate() {
                        if ((b - t) as f32) < MIN_SIDE
                            || !bottom[(bi * nl + li) * nr + ri]
                            || !left[(li * nt + ti) * nb + bi]
                            || !right[(ri * nt + ti) * nb + bi]
                        {
                            continue;
                        }
                        out.push(R::new(l as f32, t as f32, (r - l) as f32, (b - t) as f32));
                    }
                }
            }
        }
        out.sort_by(|a, b| (a.w * a.h).total_cmp(&(b.w * b.h)));
        out
    }
}

fn near(a: R, b: R) -> bool {
    (a.x - b.x).abs() <= 3.0
        && (a.y - b.y).abs() <= 3.0
        && (a.right() - b.right()).abs() <= 3.0
        && (a.bottom() - b.bottom()).abs() <= 3.0
}

fn inside(inner: R, outer: R) -> bool {
    inner.x >= outer.x - 2.0
        && inner.y >= outer.y - 2.0
        && inner.right() <= outer.right() + 2.0
        && inner.bottom() <= outer.bottom() + 2.0
}

/// Intersecção de dois retângulos (vazio vira `None`).
pub fn intersect(a: R, b: R) -> Option<R> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| R::new(x0, y0, x1 - x0, y1 - y0))
}

/// Níveis de destaque para o ponto (x, y), do menor para o maior, cada um
/// contendo o anterior: controle → painel → janela → monitor.
///
/// `windows` vem na ordem de empilhamento (a de cima primeiro); só a janela
/// visível no ponto e os controles dela contam. Regiões achadas pelas bordas
/// que cruzam a janela (sem estar dentro nem conter) são descartadas.
pub fn hierarchy(monitor: R, windows: &[WinRect], regions: Vec<R>, x: f32, y: f32) -> Vec<R> {
    let mut cands: Vec<(R, bool)> = vec![(monitor, true)];
    let top = windows.iter().find(|w| w.rect.contains(x, y));
    if let Some(w) = top {
        if let Some(r) = intersect(w.rect, monitor) {
            cands.push((r, true));
            cands.extend(
                w.children
                    .iter()
                    .filter(|c| c.contains(x, y))
                    .filter_map(|c| intersect(*c, r))
                    .map(|c| (c, true)),
            );
        }
    }
    for r in regions {
        if let Some(w) = top {
            if !inside(r, w.rect) && !inside(w.rect, r) {
                continue;
            }
        }
        cands.push((r, false));
    }
    // menor primeiro; com a mesma área, o retângulo do sistema (exato) antes
    cands.sort_by(|a, b| {
        (a.0.w * a.0.h)
            .total_cmp(&(b.0.w * b.0.h))
            .then(b.1.cmp(&a.1))
    });
    let mut out: Vec<R> = Vec::new();
    for (r, _) in cands {
        if r.w < MIN_SIDE || r.h < MIN_SIDE || !r.contains(x, y) {
            continue;
        }
        match out.last() {
            Some(&last) if near(last, r) => {}
            Some(&last) if !inside(last, r) => {}
            _ => out.push(r),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tela cinza com uma "janela" branca de borda escura e um "botão" dentro,
    /// mais um texto (traços curtos) que não deve virar região.
    fn screen() -> Pixmap {
        let (w, h) = (400u32, 300u32);
        let mut pm = Pixmap::new(w, h).unwrap();
        let fill = |pm: &mut Pixmap, x0: u32, y0: u32, x1: u32, y1: u32, c: u8| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    pm.data_mut()[i..i + 4].copy_from_slice(&[c, c, c, 255]);
                }
            }
        };
        fill(&mut pm, 0, 0, w, h, 90);
        fill(&mut pm, 50, 40, 350, 260, 40); // borda da janela
        fill(&mut pm, 51, 41, 349, 259, 250); // interior
        fill(&mut pm, 100, 100, 200, 140, 200); // botão
        for i in 0..10 {
            fill(&mut pm, 220 + i * 8, 200, 224 + i * 8, 210, 0); // "texto"
        }
        pm
    }

    #[test]
    fn bit_ranges() {
        let mut w = vec![0u64; 3];
        set_range(&mut w, 60, 130);
        assert_eq!(count_range(&w, 0, 192), 70);
        assert_eq!(count_range(&w, 62, 64), 2);
        assert_eq!(count_range(&w, 64, 128), 64);
        assert_eq!(count_range(&w, 129, 192), 1);
        assert_eq!(count_range(&w, 10, 10), 0);
        assert_eq!(max_gap(&w, 0, 192), 62);
        assert_eq!(max_gap(&w, 60, 130), 0);
        assert_eq!(max_gap(&w, 100, 140), 10);
    }

    #[test]
    fn finds_nested_regions() {
        let d = Detector::new(&screen());
        let mon = R::new(0.0, 0.0, 400.0, 300.0);
        let levels = hierarchy(mon, &[], d.regions(150.0, 120.0, mon), 150.0, 120.0);
        assert_eq!(levels[0], R::new(100.0, 100.0, 100.0, 40.0), "{levels:?}");
        assert!(levels
            .iter()
            .any(|r| near(*r, R::new(51.0, 41.0, 298.0, 218.0))));
        assert_eq!(*levels.last().unwrap(), mon);
        // cada nível contém o anterior
        for p in levels.windows(2) {
            assert!(inside(p[0], p[1]));
        }
        // em cima do "texto", o menor nível é a janela, não as letras
        let levels = hierarchy(mon, &[], d.regions(230.0, 205.0, mon), 230.0, 205.0);
        assert!(
            near(levels[0], R::new(51.0, 41.0, 298.0, 218.0)),
            "{levels:?}"
        );
        // fora da janela, só o monitor
        let levels = hierarchy(mon, &[], d.regions(10.0, 10.0, mon), 10.0, 10.0);
        assert_eq!(levels, vec![mon]);
    }

    #[test]
    fn system_windows_take_part() {
        let mon = R::new(0.0, 0.0, 400.0, 300.0);
        let wins = vec![
            WinRect {
                rect: R::new(20.0, 20.0, 200.0, 150.0),
                children: vec![
                    R::new(30.0, 30.0, 50.0, 20.0),
                    R::new(300.0, 0.0, 30.0, 30.0),
                ],
            },
            // janela de baixo, coberta pela de cima no ponto
            WinRect {
                rect: R::new(0.0, 0.0, 400.0, 300.0),
                children: vec![],
            },
        ];
        let levels = hierarchy(
            mon,
            &wins,
            vec![R::new(10.0, 10.0, 100.0, 100.0)],
            40.0,
            35.0,
        );
        // a região que cruza a janela é descartada
        assert_eq!(
            levels,
            vec![
                R::new(30.0, 30.0, 50.0, 20.0),
                R::new(20.0, 20.0, 200.0, 150.0),
                mon
            ]
        );
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// `cargo test --release -- --ignored detect_perf --nocapture`
    #[test]
    #[ignore]
    fn detect_perf() {
        let (w, h) = (3840u32, 2160u32);
        let mut pm = Pixmap::new(w, h).unwrap();
        let mut seed = 1u32;
        for (i, px) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            // painéis em grade + ruído de "texto"
            let base = if (x / 300 + y / 200) % 2 == 0 {
                230
            } else {
                60
            };
            let noise = if seed >> 28 == 0 { 100 } else { 0 };
            let c = (base + noise) as u8;
            *px = [c, c, c, 255];
        }
        let t = std::time::Instant::now();
        let d = Detector::new(&pm);
        eprintln!("bordas: {:?}", t.elapsed());
        let mon = R::new(0.0, 0.0, w as f32, h as f32);
        let t = std::time::Instant::now();
        for i in 0..100 {
            let p = (37.0 * i as f32 % 3800.0, 23.0 * i as f32 % 2100.0);
            std::hint::black_box(d.regions(p.0, p.1, mon));
        }
        eprintln!("consulta: {:?}", t.elapsed() / 100);
    }
}

#[cfg(test)]
mod try_file {
    use super::*;

    /// Desenha os níveis detectados em vários pontos de um PNG:
    /// `RECORTEI_DETECT_PNG=tela.png cargo test -- --ignored detect_file`
    #[test]
    #[ignore]
    fn detect_file() {
        let Some(path) = std::env::var_os("RECORTEI_DETECT_PNG") else {
            return;
        };
        let img = Pixmap::load_png(&path).unwrap();
        let d = Detector::new(&img);
        let mon = R::new(0.0, 0.0, img.width() as f32, img.height() as f32);
        let pts: Vec<(f32, f32)> = std::env::var("RECORTEI_DETECT_PTS")
            .unwrap_or_default()
            .split(';')
            .filter_map(|p| {
                let (x, y) = p.split_once(',')?;
                Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
            })
            .collect();
        for (i, &(x, y)) in pts.iter().enumerate() {
            let levels = hierarchy(mon, &[], d.regions(x, y, mon), x, y);
            eprintln!("({x},{y}): {levels:?}");
            let mut out = img.clone();
            for (k, r) in levels.iter().take(3).enumerate() {
                let c = [[1.0, 0.2, 0.2], [0.2, 1.0, 0.2], [1.0, 0.9, 0.1]][k];
                crate::draw::stroke(
                    &mut out,
                    crate::draw::rect_path(r.x, r.y, r.w, r.h),
                    c,
                    1.0,
                    &crate::draw::Line::butt(3.0),
                    tiny_skia::Transform::identity(),
                );
            }
            out.save_png(format!("{}.{i}.png", path.to_string_lossy()))
                .unwrap();
        }
    }
}
