//! Dados da Galeria (aba das Configurações): os recortes salvos em
//! `Imagens/Recortei` e os envios registrados em `uploads.jsonl`.
//!
//! Cada envio novo grava o caminho da cópia local (`path`). Os registros de
//! versões antigas não têm esse campo e são ligados ao arquivo pelo horário
//! (o PNG é salvo logo antes do envio). Envios apagados do servidor ganham
//! uma linha `{"deleted_url": …}`, para o arquivo continuar só recebendo
//! acréscimos (ver `app::write_record`).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use chrono::{Local, NaiveDateTime, TimeZone};
use serde_json::Value;
use tiny_skia::Pixmap;

use crate::config::{save_dir, uploads_file};
use crate::upload::Uploaded;

/// Um item da galeria: arquivo local, envio, ou os dois.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: Option<PathBuf>,
    pub upload: Option<Uploaded>,
    /// Segundos desde 1970 (ordem e rótulo).
    pub time: i64,
}

impl Entry {
    /// Identificador estável entre releituras da pasta.
    pub fn key(&self) -> String {
        match (&self.path, &self.upload) {
            (Some(p), _) => p.to_string_lossy().into_owned(),
            (None, Some(u)) => u.url.clone(),
            (None, None) => String::new(),
        }
    }

    /// "30/11/26 14:03"
    pub fn label(&self) -> String {
        Local
            .timestamp_opt(self.time, 0)
            .single()
            .map(|t| t.format("%d/%m/%y %H:%M").to_string())
            .unwrap_or_default()
    }
}

/// Envio registrado e ainda não apagado.
#[derive(Clone, Debug, PartialEq)]
struct Record {
    up: Uploaded,
    path: Option<PathBuf>,
    created: Option<i64>,
}

fn read_records(file: &Path) -> Vec<Record> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut deleted = HashSet::new();
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if let Some(u) = v.get("deleted_url").and_then(Value::as_str) {
            deleted.insert(u.to_owned());
            continue;
        }
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let url = s("url");
        if url.is_empty() {
            continue;
        }
        out.push(Record {
            up: Uploaded {
                url,
                delete_url: s("delete_url"),
                delete_token: s("delete_token"),
            },
            path: v
                .get("path")
                .and_then(Value::as_str)
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
            created: chrono::DateTime::parse_from_rfc3339(&s("created_at"))
                .ok()
                .map(|t| t.timestamp()),
        });
    }
    out.retain(|r| !deleted.contains(&r.up.url));
    out
}

/// Horário do nome `Recorte_AAAA-MM-DD_HH-MM-SS[_N].png`.
fn stamp_time(path: &Path) -> Option<i64> {
    let stem = path.file_stem()?.to_str()?;
    let rest = stem.strip_prefix("Recorte_")?;
    let stamp = rest.get(..19)?;
    let t = NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H-%M-%S").ok()?;
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|t| t.timestamp())
}

fn file_time(path: &Path) -> i64 {
    stamp_time(path).unwrap_or_else(|| {
        std::fs::metadata(path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64)
    })
}

/// Lê a pasta dos recortes e o registro de envios.
pub fn scan() -> Vec<Entry> {
    scan_in(&save_dir(), &uploads_file())
}

pub fn scan_in(dir: &Path, uploads: &Path) -> Vec<Entry> {
    let mut entries: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        })
        .map(|p| Entry {
            time: file_time(&p),
            path: Some(p),
            upload: None,
        })
        .collect();
    let same = |a: &Path, b: &Path| {
        a == b
            || std::fs::canonicalize(a)
                .ok()
                .is_some_and(|a| std::fs::canonicalize(b).ok() == Some(a))
    };
    let mut cloud = Vec::new();
    let mut legacy = Vec::new();
    for r in read_records(uploads) {
        match &r.path {
            Some(p) => match entries
                .iter_mut()
                .find(|e| e.upload.is_none() && e.path.as_deref().is_some_and(|q| same(p, q)))
            {
                Some(e) => e.upload = Some(r.up),
                None => cloud.push(r),
            },
            None => legacy.push(r),
        }
    }
    // registros antigos: o arquivo salvo até 3 min antes do fim do envio
    for r in legacy {
        let found = r.created.and_then(|c| {
            entries
                .iter_mut()
                .filter(|e| e.upload.is_none() && (c - 180..=c + 5).contains(&e.time))
                .min_by_key(|e| (c - e.time).abs())
        });
        match found {
            Some(e) => e.upload = Some(r.up),
            None => cloud.push(r),
        }
    }
    entries.extend(cloud.into_iter().map(|r| Entry {
        time: r.created.unwrap_or(0),
        path: None,
        upload: Some(r.up),
    }));
    entries.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.key().cmp(&a.key())));
    entries
}

/// Marca um envio como apagado do servidor.
pub fn log_deleted(url: &str) -> std::io::Result<()> {
    append_line(
        &uploads_file(),
        &serde_json::json!({
            "deleted_url": url,
            "deleted_at": Local::now().to_rfc3339(),
        }),
    )
}

/// Acrescenta uma linha JSON com uma única `write` (ver `app::write_record`).
pub fn append_line(path: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600); // tem os tokens de apagar
    let mut f = opts.open(path)?;
    let mut buf = serde_json::to_vec(v)?;
    buf.push(b'\n');
    f.write_all(&buf)
}

/// Miniatura que cabe em `max_w × max_h` (média de blocos, sem serrilhado).
pub fn thumbnail(path: &Path, max_w: u32, max_h: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    let src = Pixmap::decode_png(&data).ok()?;
    Some(shrink(&src, max_w, max_h))
}

pub fn shrink(src: &Pixmap, max_w: u32, max_h: u32) -> Pixmap {
    let (sw, sh) = (src.width(), src.height());
    let k = (max_w as f32 / sw as f32)
        .min(max_h as f32 / sh as f32)
        .min(1.0);
    let (w, h) = (
        ((sw as f32 * k).round() as u32).max(1),
        ((sh as f32 * k).round() as u32).max(1),
    );
    let mut out = Pixmap::new(w, h).expect("tamanho válido");
    let s = src.data();
    let d = out.data_mut();
    for y in 0..h {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1));
        for x in 0..w {
            let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1));
            let mut acc = [0u32; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = ((yy * sw + xx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += s[i + c] as u32;
                    }
                }
            }
            let n = (y1 - y0) * (x1 - x0);
            let i = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                d[i + c] = (acc[c] / n) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("recortei-gal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn png(path: &Path) {
        let mut pm = Pixmap::new(40, 20).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(200, 30, 30, 255));
        pm.save_png(path).unwrap();
    }

    fn rfc(path: &Path, plus: i64) -> String {
        Local
            .timestamp_opt(stamp_time(path).unwrap() + plus, 0)
            .unwrap()
            .to_rfc3339()
    }

    #[test]
    fn links_files_and_uploads() {
        let dir = tmp("scan");
        let a = dir.join("Recorte_2026-11-01_10-00-00.png");
        let b = dir.join("Recorte_2026-11-02_10-00-00.png");
        let c = dir.join("Recorte_2026-11-03_10-00-00.png");
        for p in [&a, &b, &c] {
            png(p);
        }
        let log = dir.join("uploads.jsonl");
        let lines = [
            // novo: com o caminho
            serde_json::json!({"url": "https://vkdl.link/b.png", "delete_url": "https://vkdl.link/v1/files/b", "delete_token": "tb", "created_at": rfc(&b, 2), "path": b}),
            // antigo: sem caminho, 4 s depois de salvar o arquivo c
            serde_json::json!({"url": "https://vkdl.link/c.png", "delete_url": "d", "delete_token": "t", "created_at": rfc(&c, 4)}),
            // só na nuvem (o arquivo foi apagado)
            serde_json::json!({"url": "https://vkdl.link/x.png", "delete_url": "d", "delete_token": "t", "created_at": rfc(&a, 3600), "path": dir.join("sumiu.png")}),
            // apagado do servidor
            serde_json::json!({"url": "https://vkdl.link/a.png", "delete_url": "d", "delete_token": "t", "created_at": rfc(&a, 1), "path": a}),
        ];
        for l in &lines {
            append_line(&log, l).unwrap();
        }
        append_line(
            &log,
            &serde_json::json!({"deleted_url": "https://vkdl.link/a.png"}),
        )
        .unwrap();
        std::fs::write(dir.join("notas.txt"), "x").unwrap();

        let e = scan_in(&dir, &log);
        let summary: Vec<(Option<&str>, Option<&str>)> = e
            .iter()
            .map(|e| {
                (
                    e.path.as_ref().and_then(|p| p.file_name()?.to_str()),
                    e.upload.as_ref().map(|u| u.url.as_str()),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                (
                    Some("Recorte_2026-11-03_10-00-00.png"),
                    Some("https://vkdl.link/c.png")
                ),
                (
                    Some("Recorte_2026-11-02_10-00-00.png"),
                    Some("https://vkdl.link/b.png")
                ),
                (None, Some("https://vkdl.link/x.png")),
                (Some("Recorte_2026-11-01_10-00-00.png"), None),
            ]
        );
        assert_eq!(e[0].label(), "03/11/26 10:00");
        assert_eq!(e[1].upload.as_ref().unwrap().delete_token, "tb");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thumbnails_fit() {
        let dir = tmp("thumb");
        let p = dir.join("x.png");
        png(&p);
        let t = thumbnail(&p, 10, 10).unwrap();
        assert_eq!((t.width(), t.height()), (10, 5));
        assert_eq!(t.pixel(3, 3).unwrap().red(), 200);
        let t = thumbnail(&p, 100, 100).unwrap();
        assert_eq!((t.width(), t.height()), (40, 20), "não amplia");
        assert!(thumbnail(&dir.join("nada.png"), 10, 10).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
