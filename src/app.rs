//! Aplicativo: fica na bandeja, recebe pedidos de captura e gerencia as
//! janelas de sobreposição (uma por monitor) sobre o screenshot congelado.

use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use tiny_skia::Pixmap;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{
    ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle,
};
use winit::keyboard::Key;
use winit::monitor::MonitorHandle;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Fullscreen, Window, WindowId, WindowLevel};

use crate::config::{save_dir, uploads_file, Config};
use crate::detect::{Detector, WinRect};
use crate::gallery::{self, Entry};
use crate::hotkey::{self, Hotkey, Recorded, Status};
use crate::output::{self, Clipboard};
use crate::overlay::{
    make_dim_background, resample_area, to_xrgb, view_scale, Exit, KeyInput, Mon, Overlay, R,
};
use crate::platform;
use crate::record::{self, Area, Format, Recording};
use crate::settings::{self, Action, SettingsWindow, Tone};
use crate::upload;

#[cfg_attr(windows, allow(dead_code))]
pub const APP_ID: &str = "io.github.recortei";

/// `RECORTEI_DEBUG=1` mostra os eventos de entrada no terminal.
fn debug() -> bool {
    static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var_os("RECORTEI_DEBUG").is_some_and(|v| v != "0"))
}

pub enum UserEvent {
    /// Atalho global / `recortei --capture`.
    Capture,
    /// Captura pelo menu da bandeja (espera o menu sumir).
    CaptureDelayed,
    Quit,
    OpenFolder,
    /// Menu da bandeja "Configurações…" / `recortei --settings`.
    OpenSettings,
    /// Situação do atalho global depois de registrar ou conferir.
    Hotkey(Status),
    /// Tema do sistema (`true` = claro), detectado numa thread.
    Theme(bool),
    /// Outra instância foi aberta sem argumentos.
    Hello,
    Warn(String, String),
    Shot(Result<Shot, String>),
    /// Bordas do screenshot calculadas (número da captura, detector).
    Detected(u64, Detector),
    /// Galeria: lista lida (geração da leitura, itens).
    GalleryList(u64, Vec<Entry>),
    /// Galeria: miniatura pronta (geração, chave do item, imagem).
    GalleryThumb(u64, String, Pixmap),
    /// Galeria: fim do envio de um recorte (chave, link ou erro).
    GalleryUploaded(String, Result<String, String>),
    /// Galeria: fim de uma exclusão (chave, mensagem ou erro).
    GalleryDeleted(String, Result<String, String>),
    /// Fim da gravação: o arquivo, `None` se foi descartada, ou o erro.
    Recorded(Result<Option<PathBuf>, String>),
    /// Fim do envio para a nuvem: link (ou erro) e onde a cópia local foi salva.
    Uploaded(Result<String, String>, Result<std::path::PathBuf, String>),
    /// Versão nova já baixada, conferida e trocada no disco (versão, executável).
    UpdateReady(String, std::path::PathBuf),
    /// Pacote `.deb`/`.rpm` novo baixado e conferido (versão, arquivo).
    UpdatePackageReady(String, std::path::PathBuf),
    /// Versão nova que esta instalação não aplica sozinha.
    UpdateAvailable(String),
    /// Resultado do pedido de senha e da instalação do pacote (erro, se houve).
    #[cfg_attr(windows, allow(dead_code))]
    UpdateInstall(Result<(), String>),
    /// Menu da bandeja "Reiniciar para atualizar" / "Atualizar para x.y.z".
    Restart,
}

/// Resultado de uma captura: a imagem de todos os monitores e, quando o
/// sistema informa, onde estavam as janelas (px da imagem).
pub struct Shot {
    pub image: Pixmap,
    pub windows: Vec<WinRect>,
}

/// Uma janela de sobreposição, cobrindo um monitor.
struct Win {
    window: Rc<Window>,
    surface: Surface<OwnedDisplayHandle, Rc<Window>>,
    /// Retângulo do monitor no layout da área de trabalho (px lógicos no
    /// Wayland, px físicos no X11/Windows).
    layout: R,
    frame: Option<Pixmap>,
    dim: Option<(Pixmap, R)>,
    shown: bool,
}

struct Session {
    /// Número da captura, para descartar resultados de capturas antigas.
    id: u64,
    ov: Overlay,
    wins: Vec<Win>,
    cursor: CursorIcon,
}

/// O que fazer assim que o app sobe.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Startup {
    Idle,
    Capture,
    Settings,
}

pub struct App {
    proxy: EventLoopProxy<UserEvent>,
    cfg: Config,
    capturer: platform::Capturer,
    tray: Option<platform::Tray>,
    hotkeys: Option<platform::Hotkeys>,
    hotkey_status: Status,
    /// Já avisou (notificação) que o atalho está ocupado.
    taken_notified: bool,
    /// O usuário desativou a Ferramenta de Captura na tecla Print Screen nesta sessão.
    snipping_fixed: bool,
    /// Tema do sistema, quando já conhecido (`true` = claro).
    light: Option<bool>,
    context: Option<Context<OwnedDisplayHandle>>,
    session: Option<Session>,
    settings: Option<SettingsWindow>,
    recording: Option<Recording>,
    /// Moldura e botões da gravação (no Linux, para-se pelo atalho ou bandeja).
    #[cfg(windows)]
    rec_bar: Option<record::bar::Bar>,
    /// Última atualização do relógio da barra.
    #[cfg(windows)]
    bar_tick: Instant,
    busy_since: Option<Instant>,
    startup: Startup,
    clipboard: Clipboard,
    wayland: bool,
    started: bool,
    /// Executável já atualizado, aberto pelo "Reiniciar para atualizar".
    update_exe: Option<std::path::PathBuf>,
    /// Pacote novo esperando o clique em "Atualizar para x.y.z" (versão, arquivo).
    update_pkg: Option<(String, std::path::PathBuf)>,
    /// Pedido de senha/instalação do pacote em andamento (ignora cliques repetidos).
    installing: bool,
    /// Contador de capturas (ver [`Session::id`]).
    shots: u64,
    /// Geração da leitura da Galeria; muda para cancelar a anterior.
    gallery_gen: Arc<AtomicU64>,
    /// Até qual item da Galeria gerar miniaturas (os visíveis + folga).
    gallery_want: Arc<AtomicUsize>,
}

pub fn run(server: platform::Server, startup: Startup) -> Result<(), String> {
    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| e.to_string())?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let p = std::sync::Mutex::new(proxy.clone());
    server.serve(move |cmd| {
        let ev = match cmd {
            "capture" => UserEvent::Capture,
            "settings" => UserEvent::OpenSettings,
            "quit" => UserEvent::Quit,
            "" => return,
            _ => UserEvent::Hello,
        };
        if let Ok(p) = p.lock() {
            let _ = p.send_event(ev);
        }
    });
    let mut app = App {
        capturer: platform::Capturer::new(proxy.clone()),
        proxy,
        cfg: Config::load(),
        tray: None,
        hotkeys: None,
        hotkey_status: Status::Pending,
        taken_notified: false,
        snipping_fixed: false,
        light: None,
        context: None,
        session: None,
        settings: None,
        recording: None,
        #[cfg(windows)]
        rec_bar: None,
        #[cfg(windows)]
        bar_tick: Instant::now(),
        busy_since: None,
        startup,
        clipboard: Clipboard::default(),
        wayland: false,
        started: false,
        update_exe: None,
        update_pkg: None,
        installing: false,
        shots: 0,
        gallery_gen: Arc::new(AtomicU64::new(0)),
        gallery_want: Arc::new(AtomicUsize::new(0)),
    };
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

impl App {
    fn start(&mut self, el: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::ActiveEventLoopExtWayland;
            self.wayland = el.is_wayland();
        }
        match Context::new(el.owned_display_handle()) {
            Ok(c) => self.context = Some(c),
            Err(e) => eprintln!("Erro iniciando o desenho: {e}"),
        }
        let hk = self.cfg.hotkey();
        match platform::Tray::new(self.proxy.clone(), &hk.label()) {
            Ok(t) => self.tray = Some(t),
            Err(e) => {
                eprintln!("Aviso: sem ícone na bandeja ({e})");
                let hint = if cfg!(windows) {
                    format!("A captura continua funcionando pelo atalho {hk}.")
                } else {
                    format!(
                        "No GNOME, ative a extensão AppIndicator. A captura continua funcionando pelo atalho {hk}."
                    )
                };
                let _ = self.proxy.send_event(UserEvent::Warn(
                    "Ícone da bandeja indisponível".into(),
                    hint,
                ));
            }
        }
        // tema do sistema já na abertura, para a primeira janela de
        // Configurações não piscar no tema errado (no Linux é uma chamada D-Bus)
        self.query_theme();
        self.hotkeys = Some(platform::Hotkeys::start(self.proxy.clone(), hk));
        crate::update::start(self.proxy.clone());
        if hk == hotkey::DEFAULT && platform::snipping_tool_owns_print_screen() {
            output::notify(
                "A tecla Print Screen abre a Ferramenta de Captura",
                "Para o Recortei usar PrintScreen, abra Configurações no ícone da bandeja e clique em “Desativar no Windows”.",
            );
        }
        match self.startup {
            Startup::Idle => {}
            Startup::Capture => self.request_capture(),
            Startup::Settings => self.open_settings(el),
        }
    }

    // -- janela de Configurações
    fn open_settings(&mut self, el: &ActiveEventLoop) {
        if let Some(w) = &self.settings {
            return w.focus();
        }
        let Some(context) = &self.context else { return };
        let hk = self.cfg.hotkey();
        let mut model = settings::Model::new(hk, self.hotkey_status.clone());
        // no Windows o tema é uma leitura barata do registro
        let light = self
            .light
            .or_else(|| cfg!(windows).then(platform::prefers_light).flatten());
        model.light = light.unwrap_or(false);
        model.header = self.wayland;
        model.gnome = cfg!(target_os = "linux");
        model.snipping = platform::snipping_tool_owns_print_screen();
        model.snipping_fixed = self.snipping_fixed;
        model.auto_upload = self.cfg.auto_upload();
        match SettingsWindow::open(el, context, model) {
            Ok(w) => self.settings = Some(w),
            Err(e) => {
                eprintln!("Erro abrindo as Configurações: {e}");
                return;
            }
        }
        if let Some(h) = &self.hotkeys {
            h.refresh(hk);
        }
        // o tema pode ter mudado desde a última vez
        self.query_theme();
    }

    /// Lê o tema do sistema numa thread; o resultado chega como `UserEvent::Theme`.
    fn query_theme(&self) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            if let Some(light) = platform::prefers_light() {
                let _ = proxy.send_event(UserEvent::Theme(light));
            }
        });
    }

    fn settings_action(&mut self, action: Action) {
        let current = self.cfg.hotkey();
        match action {
            Action::Apply(hk) => {
                self.cfg.set_hotkey(hk);
                self.hotkey_status = Status::Pending;
                if let Some(h) = &self.hotkeys {
                    h.apply(hk);
                }
                if let Some(t) = &self.tray {
                    t.set_hotkey(&hk.label());
                }
            }
            Action::StartRecording => {
                if let Some(h) = &self.hotkeys {
                    h.pause();
                }
            }
            Action::StopRecording => {
                if let Some(h) = &self.hotkeys {
                    h.resume(current);
                }
            }
            Action::FixSnipping => {
                let result = platform::disable_snipping_tool_print_screen();
                if let Some(w) = &mut self.settings {
                    match result {
                        Ok(()) => {
                            self.snipping_fixed = true;
                            w.set_snipping(false, true);
                            // tenta pegar a tecla de novo (às vezes só depois de sair e entrar)
                            if let Some(h) = &self.hotkeys {
                                h.resume(current);
                            }
                        }
                        Err(e) => w.set_status(Status::Error(format!(
                            "Não foi possível mudar a opção do Windows: {e}."
                        ))),
                    }
                }
            }
            Action::SetAutoUpload(on) => self.cfg.set_auto_upload(on),
            Action::LoadGallery => self.reload_gallery(),
            Action::CopyLink(url) => {
                let r = self.clipboard.set_text(&url);
                self.gallery_msg(match r {
                    Ok(()) => (Tone::Ok, format!("Link copiado: {url}")),
                    Err(e) => (Tone::Error, format!("Link não copiado: {e}")),
                });
            }
            Action::CopyImage(path) => {
                let r = std::fs::read(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|d| Pixmap::decode_png(&d).map_err(|e| e.to_string()))
                    .and_then(|pm| self.clipboard.set_image(&pm));
                self.gallery_msg(match r {
                    Ok(()) => (Tone::Ok, "Imagem copiada.".to_string()),
                    Err(e) => (Tone::Error, format!("Imagem não copiada: {e}")),
                });
            }
            Action::Upload(path) => self.gallery_upload(path),
            Action::Delete { key, path, upload } => self.gallery_delete(key, path, upload),
            Action::Close => {
                self.gallery_gen.fetch_add(1, Ordering::SeqCst);
                if let Some(w) = self.settings.take() {
                    if w.recording() {
                        if let Some(h) = &self.hotkeys {
                            h.resume(current);
                        }
                    }
                }
            }
        }
    }

    // -- Galeria
    /// Lê a pasta e o registro de envios numa thread e depois gera as
    /// miniaturas que faltam (as de `have` já estão na janela).
    fn load_gallery(&mut self, have: HashSet<String>) {
        let gen = self.gallery_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let cur = self.gallery_gen.clone();
        let want = self.gallery_want.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let entries = gallery::scan();
            let todo: Vec<(usize, String, PathBuf)> = entries
                .iter()
                .enumerate()
                .filter(|(_, e)| !have.contains(&e.key()))
                .filter_map(|(i, e)| Some((i, e.key(), e.path.clone()?)))
                .collect();
            let _ = proxy.send_event(UserEvent::GalleryList(gen, entries));
            let (tw, th) = settings::thumb_size();
            for (i, key, path) in todo {
                // espera o item ficar perto da área visível
                while i >= want.load(Ordering::SeqCst) {
                    if cur.load(Ordering::SeqCst) != gen {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
                if cur.load(Ordering::SeqCst) != gen {
                    return; // janela fechada ou leitura mais nova
                }
                if let Some(pm) = gallery::thumbnail(&path, tw, th) {
                    let _ = proxy.send_event(UserEvent::GalleryThumb(gen, key, pm));
                }
            }
        });
    }

    /// Relê a lista mantendo as miniaturas já carregadas.
    fn reload_gallery(&mut self) {
        let Some(w) = &self.settings else { return };
        self.gallery_want
            .store(w.model.wanted_thumbs().max(16), Ordering::SeqCst);
        let have = w
            .model
            .gallery
            .items
            .iter()
            .filter(|i| i.thumb.is_some())
            .map(|i| i.entry.key())
            .collect();
        self.load_gallery(have);
    }

    fn gallery_msg(&mut self, (tone, msg): (Tone, String)) {
        if let Some(w) = &mut self.settings {
            w.update(|m| m.set_msg(tone, msg));
        }
    }

    fn gallery_upload(&mut self, path: PathBuf) {
        let key = path.to_string_lossy().into_owned();
        if let Some(w) = &mut self.settings {
            w.update(|m| m.set_busy(&key, Some("Enviando…")));
        }
        let proxy = self.proxy.clone();
        let base = self.cfg.upload_url();
        let api_key = self.cfg.upload_api_key();
        std::thread::spawn(move || {
            let name = path
                .file_name()
                .map_or("recorte.png".into(), |n| n.to_string_lossy().into_owned());
            let result = std::fs::read(&path)
                .map_err(|e| format!("erro lendo {}: {e}", path.display()))
                .and_then(|png| upload::vkdl(&png, &name, &base, api_key.as_deref()))
                .map(|up| {
                    if let Err(e) = log_upload(&up, Some(&path)) {
                        eprintln!("Erro registrando o envio: {e}");
                    }
                    up.url
                });
            let _ = proxy.send_event(UserEvent::GalleryUploaded(key, result));
        });
    }

    fn gallery_delete(&mut self, key: String, path: Option<PathBuf>, up: Option<upload::Uploaded>) {
        if let Some(w) = &mut self.settings {
            w.update(|m| m.set_busy(&key, Some("Excluindo…")));
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = (|| {
                if let Some(u) = &up {
                    // primeiro o servidor: se falhar, a cópia local continua
                    upload::delete(&u.delete_url, &u.delete_token)
                        .map_err(|e| format!("Não foi possível excluir do vkdl.link: {e}"))?;
                    if let Err(e) = gallery::log_deleted(&u.url) {
                        eprintln!("Erro registrando a exclusão: {e}");
                    }
                }
                if let Some(p) = &path {
                    std::fs::remove_file(p)
                        .map_err(|e| format!("Não foi possível excluir {}: {e}", p.display()))?;
                }
                Ok(match (&up, &path) {
                    (Some(_), Some(_)) => "Excluído do vkdl.link e do disco.",
                    (Some(_), None) => "Excluído do vkdl.link.",
                    _ => "Excluído do disco.",
                }
                .to_string())
            })();
            let _ = proxy.send_event(UserEvent::GalleryDeleted(key, result));
        });
    }

    fn on_hotkey_status(&mut self, status: Status) {
        self.hotkey_status = status.clone();
        if let Some(w) = &mut self.settings {
            if w.hotkey() == self.cfg.hotkey() {
                w.set_status(status);
            }
            return;
        }
        // a notificação da abertura já falou da Ferramenta de Captura
        let snipping =
            self.cfg.hotkey() == hotkey::DEFAULT && platform::snipping_tool_owns_print_screen();
        if status == Status::Taken && !self.taken_notified && !snipping {
            self.taken_notified = true;
            let hk = self.cfg.hotkey();
            output::notify(
                &format!("Atalho {hk} indisponível"),
                &format!(
                    "Outro programa já usa {hk}. Escolha outro em Configurações (ícone da bandeja)."
                ),
            );
        }
    }

    fn request_capture(&mut self) {
        if self.settings.as_ref().is_some_and(|w| w.recording()) {
            return; // a tecla era para a gravação de um atalho novo
        }
        if self.recording.is_some() {
            return self.stop_recording(false);
        }
        if let Some(s) = &mut self.session {
            // atalho com a sobreposição aberta: confirma (ou só traz para frente)
            s.ov.hotkey_pressed();
            if s.ov.exit.is_none() {
                if let Some(w) = s.wins.first() {
                    w.window.focus_window();
                }
            }
            return;
        }
        if self
            .busy_since
            .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
        {
            return;
        }
        self.busy_since = Some(Instant::now());
        self.capturer.request();
    }

    fn open_overlay(&mut self, el: &ActiveEventLoop, shot: Shot) {
        let Shot {
            image: shot,
            windows,
        } = shot;
        let Some(context) = &self.context else { return };
        let monitors: Vec<MonitorHandle> = el.available_monitors().collect();
        let mut wins = Vec::new();
        for m in &monitors {
            match create_window(el, context, m, self.wayland) {
                Ok(w) => wins.push(w),
                Err(e) => eprintln!("Erro criando janela: {e}"),
            }
        }
        if wins.is_empty() {
            output::notify(
                "Falha ao capturar a tela",
                "Não foi possível abrir a sobreposição.",
            );
            return;
        }
        let mons = compute_mons(&wins, shot.width(), self.wayland);
        let mut ov = Overlay::new(shot, mons, &self.cfg);
        ov.set_windows(windows);
        self.shots += 1;
        let id = self.shots;
        // bordas para o destaque sob o mouse, sem atrasar a abertura
        let base = ov.base.clone();
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = proxy.send_event(UserEvent::Detected(id, Detector::new(&base)));
        });
        self.session = Some(Session {
            id,
            ov,
            wins,
            cursor: CursorIcon::Crosshair,
        });
        let n = self.session.as_ref().map_or(0, |s| s.wins.len());
        for i in 0..n {
            if cfg!(windows) {
                // desenha antes de mostrar, para não piscar
                self.render(i);
            }
            if let Some(s) = &self.session {
                s.wins[i].window.request_redraw();
            }
        }
        if let Some(s) = &self.session {
            focus_main(&s.wins);
        }
    }

    fn render(&mut self, i: usize) {
        let Some(s) = &mut self.session else { return };
        let main = main_index(&s.wins);
        let Some(w) = s.wins.get_mut(i) else { return };
        let size = w.window.inner_size();
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if w.frame
            .as_ref()
            .is_none_or(|f| f.width() != size.width || f.height() != size.height)
        {
            w.frame = Pixmap::new(size.width, size.height);
        }
        let img = s.ov.mons[i].img;
        let stale = w
            .dim
            .as_ref()
            .is_none_or(|(d, r)| d.width() != size.width || d.height() != size.height || *r != img);
        if stale {
            w.dim = Some((
                make_dim_background(&s.ov.base, img, size.width, size.height),
                img,
            ));
        }
        let (Some(frame), Some((dim, _))) = (w.frame.as_mut(), w.dim.as_ref()) else {
            return;
        };
        s.ov.render_window(i, frame, dim);
        if let Err(e) = w.surface.resize(nw, nh) {
            eprintln!("Erro redimensionando superfície: {e}");
            return;
        }
        match w.surface.buffer_mut() {
            Ok(mut buf) => {
                to_xrgb(frame, &mut buf);
                if let Err(e) = buf.present() {
                    eprintln!("Erro apresentando quadro: {e}");
                }
            }
            Err(e) => eprintln!("Erro obtendo buffer: {e}"),
        }
        if !w.shown {
            w.shown = true;
            w.window.set_visible(true);
            if i == main {
                w.window.focus_window();
            }
        }
    }

    /// Depois de cada evento: fecha, redesenha e troca o cursor conforme o estado.
    fn after_input(&mut self, el: &ActiveEventLoop) {
        let Some(s) = &mut self.session else { return };
        match s.ov.exit.take() {
            Some(Exit::Record(format)) => return self.start_recording(el, format),
            Some(exit) => return self.finish(exit),
            None => {}
        }
        if s.ov.dirty {
            s.ov.dirty = false;
            for w in &s.wins {
                w.window.request_redraw();
            }
        }
        if s.ov.cursor != s.cursor {
            s.cursor = s.ov.cursor;
            for w in &s.wins {
                w.window.set_cursor(s.cursor);
            }
        }
    }

    // -- gravação
    fn start_recording(&mut self, el: &ActiveEventLoop, format: Format) {
        let Some(s) = self.session.take() else { return };
        self.cfg.remember(s.ov.tool.id(), s.ov.color, s.ov.width);
        let target = s.ov.output_rect().zip(s.ov.output_monitor());
        let Some((rect, i)) = target else { return };
        let (Some(win), Some(mon)) = (s.wins.get(i), s.ov.mons.get(i).copied()) else {
            return;
        };
        let size = win.window.inner_size();
        let area = Area {
            rect,
            mon: mon.img,
            mon_px: (size.width, size.height),
            mon_pos: (s.wins.len() > 1).then_some((win.layout.x as i32, win.layout.y as i32)),
        };
        drop(s); // fecha as janelas antes do primeiro quadro
        if rect.width().min(rect.height()) < record::MIN_SIDE {
            let min = record::MIN_SIDE;
            return output::notify(
                "Área pequena demais para gravar",
                &format!("Selecione pelo menos {min}×{min} pixels."),
            );
        }
        #[cfg(windows)]
        if let Some(context) = &self.context {
            match record::bar::Bar::open(el, context, &area, format, mon.ui) {
                Ok(b) => self.rec_bar = Some(b),
                // dá para parar pelo atalho e pela bandeja
                Err(e) => eprintln!("Erro abrindo a barra da gravação: {e}"),
            }
        }
        let _ = el;
        self.recording = Some(Recording::start(area, format, self.proxy.clone()));
        if let Some(t) = &self.tray {
            t.set_recording(true, &self.cfg.hotkey().label());
        }
    }

    /// Pede o fim da gravação; o arquivo chega como `UserEvent::Recorded`.
    fn stop_recording(&mut self, discard: bool) {
        if let Some(r) = &self.recording {
            if discard {
                r.discard();
            } else {
                r.stop();
            }
        }
        #[cfg(windows)]
        {
            self.rec_bar = None;
        }
    }

    fn recorded(&mut self, result: Result<Option<PathBuf>, String>) {
        self.stop_recording(false); // fecha a barra (limite de tempo ou erro)
        self.recording = None;
        if let Some(t) = &self.tray {
            t.set_recording(false, &self.cfg.hotkey().label());
        }
        match result {
            Ok(None) => {}
            Ok(Some(path)) => {
                let size = std::fs::metadata(&path).map_or(0, |m| m.len());
                let mb = format!("{:.1} MB", size as f64 / 1e6).replace('.', ",");
                let saved = format!("{mb} — salvo em {}", path.display());
                match self.clipboard.set_file(&path) {
                    Ok(()) => output::notify("Gravação salva e copiada", &saved),
                    Err(e) => output::notify(
                        "Gravação salva (não copiada)",
                        &format!("{saved}\nErro na área de transferência: {e}"),
                    ),
                }
            }
            Err(e) => output::notify("Falha ao gravar", &e),
        }
    }

    fn finish(&mut self, exit: Exit) {
        let Some(mut s) = self.session.take() else {
            return;
        };
        self.cfg.remember(s.ov.tool.id(), s.ov.color, s.ov.width);
        let exit = match exit {
            Exit::Cancel => return,
            Exit::Confirm if self.cfg.auto_upload() => Exit::Upload,
            e => e,
        };
        // Monitor com escala menor que a do screenshot (ex.: externo a 100% ao
        // lado do notebook a 200%): o compositor entregou essa região ampliada.
        // O recorte volta à resolução real do monitor em vez de sair esticado.
        let k =
            s.ov.output_monitor()
                .and_then(|i| Some((s.wins.get(i)?, s.ov.mons.get(i)?)))
                .map_or(1.0, |(w, m)| {
                    view_scale(w.window.inner_size().width, m.img.w)
                });
        let Some(mut pm) = s.ov.render_output() else {
            return;
        };
        if k < 1.0 {
            let (w, h) = (pm.width() as f32 * k, pm.height() as f32 * k);
            pm = resample_area(&pm, w.round() as u32, h.round() as u32);
        }
        if exit == Exit::Upload {
            drop(s); // fecha as janelas
            return self.start_upload(pm);
        }
        // o clipboard é definido enquanto a janela ainda tem o foco (Wayland)
        let copied = self.clipboard.set_image(&pm);
        drop(s); // fecha as janelas
        let (w, h) = (pm.width(), pm.height());
        std::thread::spawn(move || match (output::save_png(&pm), copied) {
            (Ok(path), Ok(())) => output::notify(
                "Recorte copiado",
                &format!("{w}×{h} — salvo em {}", path.display()),
            ),
            (Ok(path), Err(e)) => output::notify(
                "Recorte salvo (não copiado)",
                &format!(
                    "{w}×{h} — salvo em {}\nErro na área de transferência: {e}",
                    path.display()
                ),
            ),
            (Err(e), _) => output::notify("Erro ao salvar o recorte", &e),
        });
    }

    /// Salva a cópia local e envia ao vkdl.link numa thread; o resultado volta
    /// como `UserEvent::Uploaded` para o link ir ao clipboard no laço principal.
    fn start_upload(&mut self, pm: Pixmap) {
        let proxy = self.proxy.clone();
        let base = self.cfg.upload_url();
        let api_key = self.cfg.upload_api_key();
        output::notify(
            "Enviando recorte…",
            "Enviando para o vkdl.link — o link será copiado.",
        );
        std::thread::spawn(move || {
            let saved = output::save_png(&pm);
            let name = format!(
                "recortei-{}.png",
                chrono::Local::now().format("%Y%m%d-%H%M%S")
            );
            let result = pm
                .encode_png()
                .map_err(|e| format!("erro gerando o PNG: {e}"))
                .and_then(|png| upload::vkdl(&png, &name, &base, api_key.as_deref()))
                .map(|up| {
                    if let Err(e) = log_upload(&up, saved.as_deref().ok()) {
                        eprintln!(
                            "Erro registrando o envio em {}: {e}",
                            uploads_file().display()
                        );
                    }
                    up.url
                });
            let _ = proxy.send_event(UserEvent::Uploaded(result, saved));
        });
    }

    fn upload_done(
        &mut self,
        result: Result<String, String>,
        saved: Result<std::path::PathBuf, String>,
    ) {
        let local = match &saved {
            Ok(p) => format!("Cópia salva em {}", p.display()),
            Err(e) => format!("Cópia local não salva: {e}"),
        };
        match result {
            Ok(url) => match self.clipboard.set_text(&url) {
                Ok(()) => output::notify("Link copiado", &format!("{url}\n{local}")),
                Err(e) => output::notify(
                    "Recorte enviado (link não copiado)",
                    &format!("{url}\nErro na área de transferência: {e}\n{local}"),
                ),
            },
            Err(e) => output::notify("Falha ao enviar o recorte", &format!("{e}\n{local}")),
        }
    }

    fn window_index(&self, id: WindowId) -> Option<usize> {
        self.session
            .as_ref()?
            .wins
            .iter()
            .position(|w| w.window.id() == id)
    }

    /// Recalcula a geometria quando o tamanho/escala real das janelas é conhecido.
    fn relayout(&mut self, i: usize) {
        let wayland = self.wayland;
        let Some(s) = &mut self.session else { return };
        if wayland {
            // No Wayland a escala pode ser fracionária; o tamanho lógico real só
            // é conhecido depois que o compositor configura a janela.
            let w = &mut s.wins[i];
            let size = w.window.inner_size();
            let sf = w.window.scale_factor();
            if size.width > 0 && size.height > 0 {
                w.layout.w = (size.width as f64 / sf) as f32;
                w.layout.h = (size.height as f64 / sf) as f32;
            }
        }
        let mons = compute_mons(&s.wins, s.ov.base.width(), wayland);
        if debug() {
            let size = s.wins[i].window.inner_size();
            eprintln!(
                "[recortei] screenshot {}x{} | monitor {i}: janela {}x{} px, escala {}, região {:?}, zoom {}",
                s.ov.base.width(),
                s.ov.base.height(),
                size.width,
                size.height,
                s.wins[i].window.scale_factor(),
                mons[i].img,
                view_scale(size.width, mons[i].img.w),
            );
        }
        s.ov.set_mons(mons);
    }
}

fn create_window(
    el: &ActiveEventLoop,
    context: &Context<OwnedDisplayHandle>,
    m: &MonitorHandle,
    wayland: bool,
) -> Result<Win, String> {
    #[allow(unused_mut)]
    let mut attrs = Window::default_attributes()
        .with_title("Recortei")
        .with_decorations(false)
        .with_resizable(false)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_cursor(CursorIcon::Crosshair)
        .with_fullscreen(Some(Fullscreen::Borderless(Some(m.clone()))))
        .with_visible(!cfg!(windows));
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs = attrs
            .with_skip_taskbar(true)
            .with_position(m.position())
            .with_inner_size(m.size());
    }
    #[cfg(target_os = "linux")]
    {
        attrs = if wayland {
            winit::platform::wayland::WindowAttributesExtWayland::with_name(
                attrs, APP_ID, "recortei",
            )
        } else {
            winit::platform::x11::WindowAttributesExtX11::with_name(attrs, "recortei", "Recortei")
        };
    }
    let window = Rc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
    let surface = Surface::new(context, window.clone()).map_err(|e| e.to_string())?;
    Ok(Win {
        window,
        surface,
        layout: initial_layout(m, wayland),
        frame: None,
        dim: None,
        shown: false,
    })
}

fn initial_layout(m: &MonitorHandle, wayland: bool) -> R {
    let PhysicalPosition { x, y } = m.position();
    let PhysicalSize { width, height } = m.size();
    // no Wayland o winit informa posição lógica × escala inteira do monitor
    let sf = if wayland {
        m.scale_factor().max(1.0) as f32
    } else {
        1.0
    };
    R::new(
        x as f32 / sf,
        y as f32 / sf,
        width as f32 / sf,
        height as f32 / sf,
    )
}

/// Relaciona cada monitor à região correspondente do screenshot.
///
/// O screenshot cobre o retângulo que envolve todos os monitores; `s` converte
/// unidades do layout em px da imagem (1 no Windows/X11; a escala HiDPI no Wayland).
fn compute_mons(wins: &[Win], img_w: u32, wayland: bool) -> Vec<Mon> {
    let layouts: Vec<R> = wins.iter().map(|w| w.layout).collect();
    let scales: Vec<f32> = wins
        .iter()
        .map(|w| w.window.scale_factor() as f32)
        .collect();
    mons_from_layout(&layouts, &scales, img_w, wayland)
}

pub fn mons_from_layout(layouts: &[R], scales: &[f32], img_w: u32, wayland: bool) -> Vec<Mon> {
    let minx = layouts.iter().map(|l| l.x).fold(f32::MAX, f32::min);
    let miny = layouts.iter().map(|l| l.y).fold(f32::MAX, f32::min);
    let maxx = layouts.iter().map(|l| l.right()).fold(f32::MIN, f32::max);
    let s = if maxx > minx {
        img_w as f32 / (maxx - minx)
    } else {
        1.0
    };
    layouts
        .iter()
        .zip(scales)
        .map(|(l, &sf)| Mon {
            img: R::new((l.x - minx) * s, (l.y - miny) * s, l.w * s, l.h * s),
            ui: if wayland { s } else { sf * s },
        })
        .collect()
}

/// Janela que recebe o foco: a do monitor onde está o mouse (Windows) ou a primeira.
fn main_index(wins: &[Win]) -> usize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut p = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut p) } != 0 {
            if let Some(i) = wins
                .iter()
                .position(|w| w.layout.contains(p.x as f32, p.y as f32))
            {
                return i;
            }
        }
    }
    let _ = wins;
    0
}

fn focus_main(wins: &[Win]) {
    if let Some(w) = wins.get(main_index(wins)) {
        w.window.focus_window();
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.start(el);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        match ev {
            UserEvent::Capture => self.request_capture(),
            UserEvent::CaptureDelayed => {
                let p = self.proxy.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    let _ = p.send_event(UserEvent::Capture);
                });
            }
            UserEvent::Quit => el.exit(),
            UserEvent::OpenFolder => {
                let dir = save_dir();
                let _ = std::fs::create_dir_all(&dir);
                platform::open_folder(&dir);
            }
            UserEvent::OpenSettings => self.open_settings(el),
            UserEvent::Hotkey(status) => self.on_hotkey_status(status),
            UserEvent::Theme(light) => {
                self.light = Some(light);
                if let Some(w) = &mut self.settings {
                    w.set_light(light);
                }
            }
            UserEvent::Hello => output::notify(
                "O Recortei já está aberto",
                &format!(
                    "Aperte {} para capturar uma área da tela.",
                    self.cfg.hotkey()
                ),
            ),
            UserEvent::Warn(title, body) => output::notify(&title, &body),
            UserEvent::Recorded(result) => self.recorded(result),
            UserEvent::Uploaded(result, saved) => self.upload_done(result, saved),
            UserEvent::GalleryList(gen, entries) => {
                if gen == self.gallery_gen.load(Ordering::SeqCst) {
                    if let Some(w) = &mut self.settings {
                        w.update(|m| m.set_entries(entries));
                    }
                }
            }
            UserEvent::GalleryThumb(gen, key, pm) => {
                if gen == self.gallery_gen.load(Ordering::SeqCst) {
                    if let Some(w) = &mut self.settings {
                        w.update(|m| m.set_thumb(&key, pm));
                    }
                }
            }
            UserEvent::GalleryUploaded(key, result) => {
                if let Some(w) = &mut self.settings {
                    w.update(|m| m.set_busy(&key, None));
                }
                let msg = match result {
                    Ok(url) => match self.clipboard.set_text(&url) {
                        Ok(()) => (Tone::Ok, format!("Enviado e link copiado: {url}")),
                        Err(e) => (
                            Tone::Warn,
                            format!("Enviado ({url}), link não copiado: {e}"),
                        ),
                    },
                    Err(e) => (Tone::Error, format!("Falha ao enviar: {e}")),
                };
                if self.settings.is_some() {
                    self.gallery_msg(msg);
                    self.reload_gallery();
                } else {
                    output::notify("Recortei", &msg.1);
                }
            }
            UserEvent::GalleryDeleted(key, result) => {
                if let Some(w) = &mut self.settings {
                    w.update(|m| m.set_busy(&key, None));
                }
                let msg = match result {
                    Ok(m) => (Tone::Ok, m),
                    Err(e) => (Tone::Error, e),
                };
                if self.settings.is_some() {
                    self.gallery_msg(msg);
                    self.reload_gallery();
                } else if msg.0 == Tone::Error {
                    output::notify("Recortei", &msg.1);
                }
            }
            UserEvent::Detected(id, d) => {
                if let Some(s) = self.session.as_mut().filter(|s| s.id == id) {
                    s.ov.set_detector(d);
                }
            }
            UserEvent::UpdateReady(version, exe) => {
                self.update_exe = Some(exe);
                if let Some(t) = &mut self.tray {
                    t.set_update(&format!("Reiniciar para atualizar ({version})"));
                }
                output::notify(
                    "Atualização do Recortei pronta",
                    &format!(
                        "A versão {version} já foi baixada e entra quando o Recortei reiniciar.                          Para reiniciar agora, use “Reiniciar para atualizar” no ícone da bandeja."
                    ),
                );
            }
            UserEvent::UpdatePackageReady(version, file) => {
                if let Some(t) = &mut self.tray {
                    t.set_update(&format!("Atualizar para {version}"));
                }
                output::notify(
                    "Atualização do Recortei pronta",
                    &format!(
                        "A versão {version} já foi baixada e conferida. \
                         Clique em “Atualizar para {version}” no ícone da bandeja; \
                         o sistema pede a senha de administrador e o Recortei reabre atualizado."
                    ),
                );
                self.update_pkg = Some((version, file));
            }
            UserEvent::UpdateAvailable(version) => output::notify(
                &format!("Recortei {version} disponível"),
                &if cfg!(target_os = "linux") {
                    format!(
                        "Atualize pelo gerenciador de pacotes do sistema ou baixe em {}.",
                        crate::update::RELEASES_URL
                    )
                } else {
                    format!("Baixe a versão nova em {}.", crate::update::RELEASES_URL)
                },
            ),
            UserEvent::UpdateInstall(result) => match result {
                // o instalador (root) reabre o app na versão nova; este sai
                Ok(()) => el.exit(),
                Err(e) => {
                    self.installing = false;
                    // cancelar o pedido de senha é escolha do usuário, não falha
                    if !e.starts_with("atualização cancelada") {
                        output::notify("Falha ao atualizar o Recortei", &e);
                    }
                }
            },
            UserEvent::Restart => {
                if let Some(exe) = &self.update_exe {
                    match crate::update::relaunch(exe) {
                        Ok(()) => el.exit(),
                        Err(e) => output::notify("Falha ao reiniciar o Recortei", &e),
                    }
                }
                // pacotes .deb/.rpm só existem no Linux
                #[cfg(target_os = "linux")]
                if let (None, Some((_, file))) = (&self.update_exe, &self.update_pkg) {
                    if !self.installing {
                        self.installing = true;
                        let p = self.proxy.clone();
                        let file = file.clone();
                        std::thread::spawn(move || {
                            let r = crate::update::install_package(&file);
                            let _ = p.send_event(UserEvent::UpdateInstall(r));
                        });
                    }
                }
            }
            UserEvent::Shot(result) => {
                self.busy_since = None;
                match result {
                    Ok(shot) if self.session.is_none() => self.open_overlay(el, shot),
                    Ok(_) => {}
                    Err(e) => output::notify("Falha ao capturar a tela", &e),
                }
            }
        }
        self.after_input(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        #[cfg(windows)]
        if let Some(b) = self.rec_bar.as_mut().filter(|b| b.id() == id) {
            if let Some(button) = b.event(event) {
                self.stop_recording(button == record::bar::Button::Discard);
            }
            return;
        }
        if let Some(w) = self.settings.as_mut().filter(|w| w.id() == id) {
            let action = w.event(event);
            self.gallery_want
                .store(w.model.wanted_thumbs(), Ordering::SeqCst);
            if let Some(action) = action {
                self.settings_action(action);
            }
            return;
        }
        let Some(i) = self.window_index(id) else {
            return;
        };
        match event {
            WindowEvent::RedrawRequested => self.render(i),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.relayout(i);
            }
            WindowEvent::CloseRequested => {
                if let Some(s) = &mut self.session {
                    s.ov.close();
                }
            }
            WindowEvent::ModifiersChanged(m) => {
                if let Some(s) = &mut self.session {
                    s.ov.mods = m.state();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(s) = &mut self.session {
                    let m = s.ov.mons[i];
                    let k = view_scale(s.wins[i].window.inner_size().width, m.img.w);
                    s.ov.pointer_moved(
                        m.img.x + position.x as f32 / k,
                        m.img.y + position.y as f32 / k,
                    );
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if let Some(s) = &mut self.session {
                    if debug() {
                        eprintln!("[recortei] mouse {button:?} {state:?}");
                    }
                    match state {
                        ElementState::Pressed => s.ov.press(button),
                        ElementState::Released => s.ov.release(button),
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if let Some(s) = &mut self.session {
                    s.ov.wheel(match delta {
                        MouseScrollDelta::LineDelta(_, y) => y as f64,
                        MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                    });
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                let hk = self.cfg.hotkey();
                if let Some(s) = &mut self.session {
                    // o próprio atalho com a sobreposição em foco (sem atalho global)
                    if is_hotkey(&event, s.ov.mods, hk) {
                        s.ov.hotkey_pressed();
                        return self.after_input(el);
                    }
                    let ctrl = s.ov.mods.control_key();
                    // com Ctrl, usa a tecla "pura" (Ctrl+C → 'c' em qualquer layout/plataforma)
                    let logical = if ctrl {
                        event.key_without_modifiers()
                    } else {
                        event.logical_key.clone()
                    };
                    let k = KeyInput {
                        named: match &event.logical_key {
                            Key::Named(n) => Some(*n),
                            _ => None,
                        },
                        ch: match &logical {
                            Key::Character(c) => c
                                .chars()
                                .next()
                                .map(|c| c.to_lowercase().next().unwrap_or(c)),
                            _ => None,
                        },
                        text: event.text.as_ref().map(|t| t.to_string()),
                    };
                    if debug() {
                        eprintln!(
                            "[recortei] tecla {:?} texto={:?} mods={:?} -> {k:?}",
                            event.logical_key, event.text, s.ov.mods
                        );
                    }
                    s.ov.key(&k);
                }
            }
            _ => {}
        }
        self.after_input(el);
    }

    /// Atualiza o relógio da barra de gravação enquanto ela existir.
    #[cfg(windows)]
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        const TICK: Duration = Duration::from_millis(250);
        let Some(b) = &self.rec_bar else {
            return el.set_control_flow(ControlFlow::Wait);
        };
        if self.bar_tick.elapsed() >= TICK {
            self.bar_tick = Instant::now();
            b.redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.bar_tick + TICK));
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.recording = None; // espera o arquivo fechar
        self.session = None;
        self.settings = None;
        self.tray = None;
    }
}

fn is_hotkey(
    event: &winit::event::KeyEvent,
    mods: winit::keyboard::ModifiersState,
    hk: Hotkey,
) -> bool {
    hotkey::record(event.physical_key, &event.logical_key, mods) == Recorded::Hotkey(hk)
}

/// Acrescenta uma linha em `uploads.jsonl` com o link e os dados para apagar
/// o arquivo depois (`DELETE delete_url` com `X-Delete-Token`).
fn log_upload(up: &upload::Uploaded, local: Option<&Path>) -> std::io::Result<()> {
    let path = uploads_file();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600); // tem os tokens de apagar
    let mut f = opts.open(path)?;
    write_record(&mut f, up, local, &chrono::Local::now().to_rfc3339())
}

/// Escreve o registro inteiro (JSON + `\n`) com uma única chamada `write`.
/// Com `O_APPEND`, isso evita que uploads simultâneos (threads ou processos)
/// intercalem pedaços das linhas e corrompam o `uploads.jsonl`.
/// `local` é a cópia salva em `Imagens/Recortei` (liga o envio à Galeria).
fn write_record<W: std::io::Write>(
    w: &mut W,
    up: &upload::Uploaded,
    local: Option<&Path>,
    created_at: &str,
) -> std::io::Result<()> {
    let mut line = serde_json::json!({
        "url": up.url,
        "delete_url": up.delete_url,
        "delete_token": up.delete_token,
        "created_at": created_at,
    });
    if let Some(p) = local {
        line["path"] = serde_json::Value::from(p.to_string_lossy());
    }
    let mut buf = serde_json::to_vec(&line)?;
    buf.push(b'\n');
    w.write_all(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_single_monitor_hidpi_wayland() {
        // monitor 4K com escala 2: layout lógico 1920×1080, screenshot 3840×2160
        let m = mons_from_layout(&[R::new(0.0, 0.0, 1920.0, 1080.0)], &[2.0], 3840, true);
        assert_eq!(m[0].img, R::new(0.0, 0.0, 3840.0, 2160.0));
        assert_eq!(m[0].ui, 2.0);
    }

    #[test]
    fn layout_two_monitors_windows() {
        // monitor secundário à esquerda (coordenadas negativas) com 150%
        let layouts = [
            R::new(0.0, 0.0, 2560.0, 1440.0),
            R::new(-1920.0, 200.0, 1920.0, 1080.0),
        ];
        let m = mons_from_layout(&layouts, &[1.0, 1.5], 4480, false);
        assert_eq!(m[0].img, R::new(1920.0, 0.0, 2560.0, 1440.0));
        assert_eq!(m[1].img, R::new(0.0, 200.0, 1920.0, 1080.0));
        assert_eq!((m[0].ui, m[1].ui), (1.0, 1.5));
    }

    /// Conta as chamadas a `write`: o registro tem que sair numa só.
    struct CountingWriter {
        calls: usize,
        data: Vec<u8>,
    }

    impl std::io::Write for CountingWriter {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.calls += 1;
            self.data.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn sample_upload() -> upload::Uploaded {
        upload::Uploaded {
            url: "https://vkdl.link/abc123.png".into(),
            delete_url: "https://vkdl.link/api/v1/files/abc123".into(),
            delete_token: "tok\"en\\com-escape".into(),
        }
    }

    #[test]
    fn upload_record_is_written_in_one_call() {
        let mut w = CountingWriter {
            calls: 0,
            data: Vec::new(),
        };
        let local = Path::new("/tmp/Recorte_x.png");
        write_record(
            &mut w,
            &sample_upload(),
            Some(local),
            "2026-11-18T10:00:00-03:00",
        )
        .unwrap();
        assert_eq!(w.calls, 1, "o registro deve ir numa única write()");
        assert_eq!(w.data.last(), Some(&b'\n'));
        assert_eq!(w.data.iter().filter(|&&c| c == b'\n').count(), 1);
        let v: serde_json::Value = serde_json::from_slice(&w.data).unwrap();
        assert_eq!(v["url"], "https://vkdl.link/abc123.png");
        assert_eq!(v["delete_token"], "tok\"en\\com-escape");
        assert_eq!(v["created_at"], "2026-11-18T10:00:00-03:00");
        assert_eq!(v["path"], "/tmp/Recorte_x.png");
    }

    #[cfg(unix)]
    #[test]
    fn concurrent_upload_records_do_not_interleave() {
        let dir = std::env::temp_dir().join(format!("recortei-jsonl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("uploads.jsonl");
        let _ = std::fs::remove_file(&path);
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let path = path.clone();
                std::thread::spawn(move || {
                    let mut up = sample_upload();
                    up.delete_token = format!("token-{t}-{}", "x".repeat(200));
                    for i in 0..200 {
                        let mut f = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&path)
                            .unwrap();
                        write_record(&mut f, &up, None, &format!("{t}-{i}")).unwrap();
                    }
                })
            })
            .collect();
        for h in threads {
            h.join().unwrap();
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 8 * 200);
        for l in lines {
            let v: serde_json::Value = serde_json::from_str(l).expect("linha JSONL corrompida");
            assert!(v["delete_token"].as_str().unwrap().starts_with("token-"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
