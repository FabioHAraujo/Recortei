//! Destino do recorte: área de transferência, arquivo PNG e notificação.

use std::borrow::Cow;
use std::path::PathBuf;

use tiny_skia::Pixmap;

use crate::config::save_dir;

/// Caminho livre em `dir` para `Recorte_<data>.<ext>` (acrescenta _2, _3… se já existir).
pub fn unique_path(dir: &std::path::Path, stamp: &str, ext: &str) -> PathBuf {
    let mut path = dir.join(format!("Recorte_{stamp}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Recorte_{stamp}_{n}.{ext}"));
        n += 1;
    }
    path
}

/// Arquivo novo em `~/Imagens/Recortei`: `Recorte_AAAA-MM-DD_HH-MM-SS.<ext>`.
pub fn new_path(ext: &str) -> Result<PathBuf, String> {
    let dir = save_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("Erro criando {}: {e}", dir.display()))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    Ok(unique_path(&dir, &stamp, ext))
}

/// Salva o recorte em PNG.
pub fn save_png(pm: &Pixmap) -> Result<PathBuf, String> {
    let path = new_path("png")?;
    pm.save_png(&path)
        .map_err(|e| format!("Erro salvando {}: {e}", path.display()))?;
    Ok(path)
}

/// Mantém o objeto do clipboard vivo: no X11 é ele quem entrega os dados
/// para quem colar, então não pode ser destruído logo após copiar.
#[derive(Default)]
pub struct Clipboard {
    inner: Option<arboard::Clipboard>,
    /// Dono do texto quando o compositor não tem data-control (GNOME, X11).
    #[cfg(target_os = "linux")]
    x11_text: Option<crate::x11clip::TextOwner>,
}

impl Clipboard {
    pub fn set_image(&mut self, pm: &Pixmap) -> Result<(), String> {
        let image = arboard::ImageData {
            width: pm.width() as usize,
            height: pm.height() as usize,
            // a imagem é opaca, então pré-multiplicado == RGBA comum
            bytes: Cow::Borrowed(pm.data()),
        };
        let first = (|| -> Result<(), arboard::Error> {
            if self.inner.is_none() {
                self.inner = Some(arboard::Clipboard::new()?);
            }
            self.inner.as_mut().expect("criado acima").set_image(image)
        })();
        match first {
            Ok(()) => Ok(()),
            Err(e) => {
                self.inner = None;
                #[cfg(target_os = "linux")]
                if linux_fallback(pm).is_ok() {
                    return Ok(());
                }
                Err(e.to_string())
            }
        }
    }

    /// Copia um arquivo (a gravação), para colar em conversas e pastas.
    pub fn set_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        if self.inner.is_none() {
            self.inner = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
        }
        let c = self.inner.as_mut().expect("criado acima");
        c.set().file_list(&[path]).map_err(|e| {
            self.inner = None;
            e.to_string()
        })
    }

    /// Copia texto (o link do envio para a nuvem).
    pub fn set_text(&mut self, text: &str) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        if !wayland_data_control() {
            match self.set_text_x11(text) {
                Ok(()) => return Ok(()),
                Err(e) => {
                    self.x11_text = None;
                    eprintln!("Erro copiando pelo X11: {e}");
                }
            }
        }
        let first = (|| -> Result<(), arboard::Error> {
            if self.inner.is_none() {
                self.inner = Some(arboard::Clipboard::new()?);
            }
            self.inner.as_mut().expect("criado acima").set_text(text)
        })();
        match first {
            Ok(()) => Ok(()),
            Err(e) => {
                self.inner = None;
                #[cfg(target_os = "linux")]
                if linux_pipe(
                    text.as_bytes(),
                    &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])],
                )
                .is_ok()
                {
                    return Ok(());
                }
                Err(e.to_string())
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn set_text_x11(&mut self, text: &str) -> Result<(), Box<dyn std::error::Error>> {
        if self.x11_text.is_none() {
            self.x11_text = Some(crate::x11clip::TextOwner::new()?);
        }
        self.x11_text.as_ref().expect("criado acima").set(text)
    }
}

/// O compositor deixa copiar direto pelo Wayland (KDE, Sway, Hyprland…)? É a
/// mesma verificação do arboard, que sem isso usa o X11.
#[cfg(target_os = "linux")]
fn wayland_data_control() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        && wl_clipboard_rs::utils::is_primary_selection_supported().is_ok()
}

/// Se o arboard falhar, tenta `wl-copy` (Wayland) ou `xclip` (X11).
#[cfg(target_os = "linux")]
fn linux_fallback(pm: &Pixmap) -> Result<(), String> {
    let png = pm.encode_png().map_err(|e| e.to_string())?;
    linux_pipe(
        &png,
        &[
            ("wl-copy", &["--type", "image/png"]),
            ("xclip", &["-selection", "clipboard", "-t", "image/png"]),
        ],
    )
}

/// Entrega `data` ao primeiro utilitário de clipboard que existir.
#[cfg(target_os = "linux")]
fn linux_pipe(data: &[u8], cmds: &[(&str, &[&str])]) -> Result<(), String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    for &(cmd, args) in cmds {
        let Ok(mut child) = Command::new(cmd).args(args).stdin(Stdio::piped()).spawn() else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            if stdin.write_all(data).is_ok() {
                drop(stdin);
                // wl-copy/xclip ficam em segundo plano servindo os dados
                std::thread::spawn(move || child.wait());
                return Ok(());
            }
        }
    }
    Err("nenhum utilitário de clipboard encontrado".into())
}

/// Notificação do sistema, enviada numa thread para não travar a interface.
pub fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_owned(), body.to_owned());
    std::thread::spawn(move || {
        if let Err(e) = show_notification(&title, &body) {
            eprintln!("{title}: {body} (notificação falhou: {e})");
        }
    });
}

#[cfg(windows)]
fn show_notification(title: &str, body: &str) -> Result<(), String> {
    notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .appname("Recortei")
        .show()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// `org.freedesktop.Notifications.Notify` direto pelo D-Bus.
#[cfg(target_os = "linux")]
fn show_notification(title: &str, body: &str) -> Result<(), String> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let conn = zbus::blocking::Connection::session().map_err(|e| e.to_string())?;
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("desktop-entry", Value::from(crate::app::APP_ID));
    conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Recortei",
            0u32,
            "applets-screenshooter",
            title,
            body,
            Vec::<&str>::new(),
            hints,
            5000i32,
        ),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_path_avoids_overwriting() {
        let dir = std::env::temp_dir().join(format!("recortei-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = unique_path(&dir, "x", "png");
        assert!(a.ends_with("Recorte_x.png"));
        std::fs::write(&a, b"").unwrap();
        let b = unique_path(&dir, "x", "png");
        assert!(b.ends_with("Recorte_x_2.png"));
        assert!(unique_path(&dir, "x", "gif").ends_with("Recorte_x.gif"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
