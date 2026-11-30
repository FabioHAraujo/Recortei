//! Janela "Configurações do Recortei": aba Geral (atalho de captura e envio
//! automático para o vkdl.link) e aba Galeria (recortes salvos e enviados).
//!
//! - `mod.rs` (este): estado e regras (teclado, botões, textos de situação),
//!   sem winit, testável;
//! - `view.rs`: layout e desenho puros num `Pixmap` (com imagens de referência);
//! - `window.rs`: a janela do winit que liga as duas coisas.

mod view;
mod window;

pub use self::window::SettingsWindow;

use std::path::PathBuf;
use std::rc::Rc;

use tiny_skia::Pixmap;

pub use self::view::{thumb_size, Tab, Tone};
use self::view::{Btn, GalleryCell, View};
use crate::gallery::Entry;
use crate::hotkey::{self, Hotkey, Recorded, Status};
use crate::upload::Uploaded;

/// O que a janela pede ao app.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    /// Salvar e aplicar já (Windows registra de novo; GNOME troca a tecla).
    Apply(Hotkey),
    /// Começou a gravar: no Windows o atalho global é solto enquanto isso.
    StartRecording,
    /// Gravação cancelada: volta o atalho atual.
    StopRecording,
    /// "Desativar no Windows" (Ferramenta de Captura na tecla Print Screen).
    FixSnipping,
    /// Liga/desliga o envio automático para o vkdl.link.
    SetAutoUpload(bool),
    /// Abriu a Galeria: ler a pasta e gerar as miniaturas.
    LoadGallery,
    CopyLink(String),
    CopyImage(PathBuf),
    Upload(PathBuf),
    /// Excluir do servidor (`upload`) e/ou do disco (`path`).
    Delete {
        key: String,
        path: Option<PathBuf>,
        upload: Option<Uploaded>,
    },
    Close,
}

/// Opções do menu do botão direito na Galeria.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuOpt {
    CopyLink,
    CopyImage,
    Upload,
    DeleteRemote,
    DeleteLocal,
    DeleteBoth,
}

impl MenuOpt {
    pub fn label(self) -> &'static str {
        match self {
            MenuOpt::CopyLink => "Copiar link",
            MenuOpt::CopyImage => "Copiar imagem",
            MenuOpt::Upload => "Enviar para o vkdl.link",
            MenuOpt::DeleteRemote => "Excluir do vkdl.link",
            MenuOpt::DeleteLocal => "Excluir do disco",
            MenuOpt::DeleteBoth => "Excluir do vkdl.link e do disco",
        }
    }

    pub fn danger(self) -> bool {
        matches!(
            self,
            MenuOpt::DeleteRemote | MenuOpt::DeleteLocal | MenuOpt::DeleteBoth
        )
    }

    /// Opções que fazem sentido para o item.
    pub fn for_entry(e: &Entry) -> Vec<MenuOpt> {
        let mut v = Vec::new();
        match (&e.path, &e.upload) {
            (Some(_), Some(_)) => v.extend([
                MenuOpt::CopyLink,
                MenuOpt::CopyImage,
                MenuOpt::DeleteRemote,
                MenuOpt::DeleteLocal,
                MenuOpt::DeleteBoth,
            ]),
            (Some(_), None) => {
                v.extend([MenuOpt::CopyImage, MenuOpt::Upload, MenuOpt::DeleteLocal])
            }
            (None, Some(_)) => v.extend([MenuOpt::CopyLink, MenuOpt::DeleteRemote]),
            (None, None) => {}
        }
        v
    }
}

/// Um recorte na Galeria.
#[derive(Clone, Debug)]
pub struct GalleryItem {
    pub entry: Entry,
    pub thumb: Option<Rc<Pixmap>>,
    /// Envio ou exclusão em andamento ("Enviando…").
    pub busy: Option<&'static str>,
}

/// Menu do botão direito aberto sobre um item.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub item: usize,
    pub x: f32,
    pub y: f32,
    pub opts: Vec<MenuOpt>,
}

#[derive(Clone, Debug, Default)]
pub struct Gallery {
    pub items: Vec<GalleryItem>,
    /// A pasta já foi lida.
    pub loaded: bool,
    pub scroll: f32,
    pub menu: Option<Menu>,
    /// Resultado da última ação, mostrado no rodapé.
    pub msg: Option<(Tone, String)>,
}

/// Teclas de navegação fora da gravação.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Nav {
    Tab { back: bool },
    Activate,
    Escape,
}

#[derive(Clone, Debug)]
pub struct Model {
    pub hotkey: Hotkey,
    pub status: Status,
    /// Windows: a Ferramenta de Captura está com a tecla Print Screen.
    pub snipping: bool,
    /// O usuário clicou em "Desativar no Windows" nesta sessão.
    pub snipping_fixed: bool,
    /// Linux: mostra a nota sobre teclas que o GNOME segura (some quando a
    /// situação é [`Status::Manual`], fora do GNOME).
    pub gnome: bool,
    pub recording: bool,
    /// Por que a última tecla gravada foi recusada.
    pub record_hint: Option<String>,
    pub light: bool,
    /// Barra de título desenhada pela própria janela (Wayland).
    pub header: bool,
    pub focus: Option<Btn>,
    /// O anel de foco só aparece depois de usar o teclado (como `:focus-visible`).
    pub focus_visible: bool,
    pub hover: Option<Btn>,
    pub pressed: Option<Btn>,
    pub tab: Tab,
    /// A ação padrão da captura envia para o vkdl.link.
    pub auto_upload: bool,
    pub gallery: Gallery,
}

impl Model {
    pub fn new(hotkey: Hotkey, status: Status) -> Self {
        Model {
            hotkey,
            status,
            snipping: false,
            snipping_fixed: false,
            gnome: false,
            recording: false,
            record_hint: None,
            light: false,
            header: false,
            focus: None,
            focus_visible: false,
            hover: None,
            pressed: None,
            tab: Tab::General,
            auto_upload: false,
            gallery: Gallery::default(),
        }
    }

    /// Botão "Desativar no Windows": aparece com o atalho ativo ou recusado
    /// (com a opção ligada, o Windows costuma recusar a tecla ao Recortei).
    fn show_fix(&self) -> bool {
        matches!(self.status, Status::Active | Status::Taken)
            && self.snipping
            && !self.snipping_fixed
            && self.hotkey.uses_print_screen()
    }

    /// Botões na ordem do Tab.
    fn focus_order(&self) -> Vec<Btn> {
        let mut v = vec![Btn::Tab(Tab::General), Btn::Tab(Tab::Gallery)];
        if self.tab == Tab::General {
            v.extend((0..hotkey::PRESETS.len()).map(Btn::Preset));
            v.push(Btn::Record);
            if self.show_fix() {
                v.push(Btn::FixSnipping);
            }
            v.push(Btn::AutoUpload);
        }
        v.push(Btn::Close);
        v
    }

    /// Linha de situação: tom e texto.
    pub fn status_line(&self) -> (Tone, String) {
        let label = self.hotkey.label();
        match &self.status {
            Status::Pending => (Tone::Busy, "Aplicando…".into()),
            Status::Taken if self.show_fix() => (
                Tone::Warn,
                "A Ferramenta de Captura do Windows está usando a tecla Print Screen.".into(),
            ),
            Status::Taken if self.snipping_fixed && self.hotkey.uses_print_screen() => (
                Tone::Warn,
                "A tecla Print Screen ainda está com a Ferramenta de Captura. Saia e entre de \
                 novo no Windows."
                    .into(),
            ),
            Status::Taken => (
                Tone::Error,
                format!("{label} já é usado por outro programa. Escolha outro atalho."),
            ),
            Status::Error(e) => (Tone::Error, e.clone()),
            Status::Manual => (
                Tone::Info,
                format!(
                    "Crie um atalho global no seu ambiente: {label} →\u{a0}recortei\u{a0}--capture"
                ),
            ),
            Status::Active if self.show_fix() => (
                Tone::Warn,
                "A Ferramenta de Captura do Windows está usando a tecla Print Screen.".into(),
            ),
            Status::Active if self.snipping_fixed && self.hotkey.uses_print_screen() => (
                Tone::Ok,
                "Ativo. Se a tecla ainda abrir a Ferramenta de Captura, saia e entre de novo \
                 no Windows."
                    .into(),
            ),
            Status::Active => (
                Tone::Ok,
                format!("Ativo: aperte {label} em qualquer lugar para capturar."),
            ),
        }
    }

    pub fn view(&self) -> View {
        let labels: Vec<String> = hotkey::PRESETS.iter().map(|p| p.to_string()).collect();
        let active_preset = labels.iter().position(|p| *p == self.hotkey.label());
        let (tone, text) = self.status_line();
        View {
            light: self.light,
            header: self.header,
            keys: self.hotkey.parts(),
            presets: labels,
            active_preset,
            recording: self.recording,
            record_hint: self.record_hint.clone(),
            status: (tone, text),
            fix_button: self.show_fix(),
            note: (self.gnome && self.status != Status::Manual).then(|| {
                "No GNOME, algumas teclas ficam com o sistema; prefira as sugestões.".into()
            }),
            focus: self.focus.filter(|_| self.focus_visible),
            hover: self.hover,
            pressed: self.pressed,
            tab: self.tab,
            auto_upload: self.auto_upload,
            cells: self
                .gallery
                .items
                .iter()
                .map(|it| GalleryCell {
                    label: it.entry.label(),
                    uploaded: it.entry.upload.is_some(),
                    local: it.entry.path.is_some(),
                    thumb: it.thumb.clone(),
                    busy: it.busy,
                })
                .collect(),
            gallery_loaded: self.gallery.loaded,
            scroll: self.gallery.scroll,
            menu: self.gallery.menu.clone(),
            msg: self.gallery.msg.clone(),
        }
    }

    fn switch_tab(&mut self, t: Tab) -> Option<Action> {
        let changed = self.tab != t;
        self.tab = t;
        self.gallery.menu = None;
        // relê a pasta a cada abertura da aba (recortes novos, apagados por fora)
        if t == Tab::Gallery && (changed || !self.gallery.loaded) {
            return Some(Action::LoadGallery);
        }
        None
    }

    /// Quantos itens do começo da lista precisam de miniatura: os visíveis
    /// mais duas linhas (as miniaturas são geradas sob demanda).
    pub fn wanted_thumbs(&self) -> usize {
        if self.tab != Tab::Gallery {
            return 0;
        }
        view::visible_until(self.gallery.scroll, self.header)
    }

    /// Clique comum num recorte: copia o link se foi enviado; senão, a imagem.
    fn click_item(&mut self, i: usize) -> Option<Action> {
        let it = self.gallery.items.get(i)?;
        if it.busy.is_some() {
            return None;
        }
        match (&it.entry.upload, &it.entry.path) {
            (Some(u), _) => Some(Action::CopyLink(u.url.clone())),
            (None, Some(p)) => Some(Action::CopyImage(p.clone())),
            (None, None) => None,
        }
    }

    fn run_menu(&mut self, opt: MenuOpt, i: usize) -> Option<Action> {
        let it = self.gallery.items.get(i)?;
        if it.busy.is_some() {
            return None;
        }
        let e = &it.entry;
        let key = e.key();
        match opt {
            MenuOpt::CopyLink => e.upload.as_ref().map(|u| Action::CopyLink(u.url.clone())),
            MenuOpt::CopyImage => e.path.clone().map(Action::CopyImage),
            MenuOpt::Upload => e.path.clone().map(Action::Upload),
            MenuOpt::DeleteRemote => Some(Action::Delete {
                key,
                path: None,
                upload: e.upload.clone(),
            }),
            MenuOpt::DeleteLocal => Some(Action::Delete {
                key,
                path: e.path.clone(),
                upload: None,
            }),
            MenuOpt::DeleteBoth => Some(Action::Delete {
                key,
                path: e.path.clone(),
                upload: e.upload.clone(),
            }),
        }
    }

    // -- Galeria: dados vindos do app
    /// Lista nova (depois de ler a pasta ou de uma exclusão): mantém as
    /// miniaturas e o "ocupado" dos itens que continuam.
    pub fn set_entries(&mut self, entries: Vec<Entry>) {
        let old = std::mem::take(&mut self.gallery.items);
        self.gallery.items = entries
            .into_iter()
            .map(|entry| {
                let prev = old.iter().find(|o| o.entry.key() == entry.key());
                GalleryItem {
                    thumb: prev.and_then(|p| p.thumb.clone()),
                    busy: prev.and_then(|p| p.busy),
                    entry,
                }
            })
            .collect();
        self.gallery.loaded = true;
        self.gallery.menu = None;
        self.clamp_scroll();
    }

    pub fn set_thumb(&mut self, key: &str, pm: Pixmap) {
        let pm = Rc::new(pm);
        for it in &mut self.gallery.items {
            if it.entry.key() == key {
                it.thumb = Some(pm.clone());
            }
        }
    }

    pub fn set_busy(&mut self, key: &str, busy: Option<&'static str>) {
        for it in &mut self.gallery.items {
            if it.entry.key() == key {
                it.busy = busy;
            }
        }
    }

    pub fn set_msg(&mut self, tone: Tone, msg: impl Into<String>) {
        self.gallery.msg = Some((tone, msg.into()));
    }

    fn clamp_scroll(&mut self) {
        let max = view::gallery_max_scroll(self.gallery.items.len(), self.header);
        self.gallery.scroll = self.gallery.scroll.clamp(0.0, max);
    }

    /// Roda do mouse (`lines` > 0 é para cima).
    pub fn wheel(&mut self, lines: f32) {
        if self.tab == Tab::Gallery {
            self.gallery.menu = None;
            self.gallery.scroll -= lines * 48.0;
            self.clamp_scroll();
        }
    }

    /// Botão do meio: envia o recorte que ainda não foi enviado.
    pub fn middle_click(&mut self, x: f32, y: f32) -> Option<Action> {
        self.gallery.menu = None;
        let Some(Btn::Thumb(i)) = view::hit(&self.view(), x, y) else {
            return None;
        };
        let it = self.gallery.items.get(i)?;
        match (&it.entry.upload, &it.entry.path, it.busy) {
            (None, Some(p), None) => Some(Action::Upload(p.clone())),
            (Some(_), _, None) => {
                self.set_msg(
                    Tone::Info,
                    "Este recorte já foi enviado; clique para copiar o link.",
                );
                None
            }
            _ => None,
        }
    }

    /// Botão direito: abre o menu do recorte sob o mouse.
    pub fn right_click(&mut self, x: f32, y: f32) {
        self.gallery.menu = None;
        self.pressed = None;
        if let Some(Btn::Thumb(i)) = view::hit(&self.view(), x, y) {
            let it = &self.gallery.items[i];
            if it.busy.is_none() {
                let opts = MenuOpt::for_entry(&it.entry);
                if !opts.is_empty() {
                    self.gallery.menu = Some(Menu {
                        item: i,
                        x,
                        y,
                        opts,
                    });
                }
            }
        }
        self.hover = view::hit(&self.view(), x, y);
    }

    /// Clique ou Enter/Espaço num botão.
    pub fn activate(&mut self, b: Btn) -> Option<Action> {
        match b {
            Btn::Preset(i) => {
                let hk = Hotkey::parse(hotkey::PRESETS.get(i)?).ok()?;
                self.recording = false;
                self.record_hint = None;
                Some(self.choose(hk))
            }
            Btn::Record if self.recording => {
                self.recording = false;
                self.record_hint = None;
                Some(Action::StopRecording)
            }
            Btn::Record => {
                self.recording = true;
                self.record_hint = None;
                Some(Action::StartRecording)
            }
            Btn::FixSnipping => Some(Action::FixSnipping),
            Btn::Tab(t) => self.switch_tab(t),
            Btn::AutoUpload => {
                self.auto_upload = !self.auto_upload;
                Some(Action::SetAutoUpload(self.auto_upload))
            }
            Btn::Thumb(i) => self.click_item(i),
            Btn::MenuItem(k) => {
                let menu = self.gallery.menu.take()?;
                let opt = *menu.opts.get(k)?;
                self.run_menu(opt, menu.item)
            }
            Btn::Close | Btn::HeaderClose => Some(Action::Close),
        }
    }

    fn choose(&mut self, hk: Hotkey) -> Action {
        self.hotkey = hk;
        self.status = Status::Pending;
        if !self
            .focus_order()
            .contains(&self.focus.unwrap_or(Btn::Close))
        {
            self.focus = Some(Btn::Record);
        }
        Action::Apply(hk)
    }

    /// Tecla durante a gravação (já interpretada por [`hotkey::record`]).
    pub fn recorded(&mut self, r: Recorded) -> Option<Action> {
        if !self.recording {
            return None;
        }
        match r {
            Recorded::Waiting => None,
            Recorded::Cancel => self.activate(Btn::Record),
            Recorded::Invalid(why) => {
                self.record_hint = Some(why);
                None
            }
            Recorded::Hotkey(hk) => {
                self.recording = false;
                self.record_hint = None;
                Some(self.choose(hk))
            }
        }
    }

    pub fn nav(&mut self, n: Nav) -> Option<Action> {
        match n {
            Nav::Escape if self.recording => self.activate(Btn::Record),
            Nav::Escape if self.gallery.menu.is_some() => {
                self.gallery.menu = None;
                None
            }
            Nav::Escape => Some(Action::Close),
            // um botão que sumiu (ex.: "Desativar no Windows" depois do clique) não fica com o foco
            Nav::Activate => self.visible_focus().and_then(|b| self.activate(b)),
            Nav::Tab { back } => {
                let order = self.focus_order();
                let i = self
                    .visible_focus()
                    .and_then(|f| order.iter().position(|&b| b == f));
                let n = order.len();
                let next = match (i, back) {
                    (None, false) => 0,
                    (None, true) => n - 1,
                    (Some(i), false) => (i + 1) % n,
                    (Some(i), true) => (i + n - 1) % n,
                };
                self.focus = Some(order[next]);
                self.focus_visible = true;
                None
            }
        }
    }

    /// Botão focado, se ainda está na tela.
    fn visible_focus(&self) -> Option<Btn> {
        self.focus.filter(|f| self.focus_order().contains(f))
    }

    /// A janela perdeu o foco: sem foco ela não recebe teclas, então a
    /// gravação é cancelada (e o atalho global volta).
    pub fn focus_lost(&mut self) -> Option<Action> {
        self.pressed = None;
        if self.recording {
            self.activate(Btn::Record)
        } else {
            None
        }
    }

    pub fn pointer_moved(&mut self, x: f32, y: f32) {
        self.hover = view::hit(&self.view(), x, y);
    }

    pub fn pointer_left(&mut self) {
        self.hover = None;
        self.pressed = None;
    }

    pub fn press(&mut self, x: f32, y: f32) {
        self.pressed = view::hit(&self.view(), x, y);
        // clique fora do menu só fecha o menu
        if self.gallery.menu.is_some() && !matches!(self.pressed, Some(Btn::MenuItem(_))) {
            self.gallery.menu = None;
            self.pressed = None;
        }
    }

    /// Solta o botão do mouse: ativa se ainda estiver sobre o mesmo botão.
    pub fn release(&mut self, x: f32, y: f32) -> Option<Action> {
        let pressed = self.pressed.take()?;
        if view::hit(&self.view(), x, y) != Some(pressed) {
            return None;
        }
        if !matches!(pressed, Btn::HeaderClose | Btn::Thumb(_) | Btn::MenuItem(_)) {
            self.focus = Some(pressed);
            self.focus_visible = false;
        }
        self.activate(pressed)
    }

    /// Está sobre a barra de título própria (fora do botão de fechar)?
    pub fn on_header(&self, x: f32, y: f32) -> bool {
        self.header && y < view::HEADER && view::hit(&self.view(), x, y).is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        Model::new(hotkey::DEFAULT, Status::Active)
    }

    #[test]
    fn presets_apply_immediately() {
        let mut m = model();
        let a = m.activate(Btn::Preset(2));
        let hk = Hotkey::parse("Ctrl+Shift+S").unwrap();
        assert_eq!(a, Some(Action::Apply(hk)));
        assert_eq!((m.hotkey, &m.status), (hk, &Status::Pending));
        assert_eq!(m.view().active_preset, Some(2));
        assert_eq!(m.status_line().0, Tone::Busy);
    }

    #[test]
    fn recording_flow() {
        let mut m = model();
        assert_eq!(m.activate(Btn::Record), Some(Action::StartRecording));
        assert!(m.recording);
        assert_eq!(m.recorded(Recorded::Waiting), None);
        assert_eq!(m.recorded(Recorded::Invalid("x".into())), None);
        assert_eq!(m.view().record_hint.as_deref(), Some("x"));
        assert_eq!(
            m.nav(Nav::Escape),
            Some(Action::StopRecording),
            "Esc cancela"
        );
        assert!(!m.recording);
        assert_eq!(m.nav(Nav::Escape), Some(Action::Close), "Esc fecha");
        m.activate(Btn::Record);
        let hk = Hotkey::parse("Alt+F9").unwrap();
        assert_eq!(m.recorded(Recorded::Hotkey(hk)), Some(Action::Apply(hk)));
        assert!(!m.recording && m.view().active_preset.is_none());
        assert_eq!(m.recorded(Recorded::Hotkey(hk)), None, "fora da gravação");
    }

    #[test]
    fn keyboard_focus_cycles() {
        let mut m = model();
        m.focus = None;
        m.nav(Nav::Tab { back: false });
        assert_eq!(m.focus, Some(Btn::Tab(Tab::General)));
        m.nav(Nav::Tab { back: false });
        m.nav(Nav::Tab { back: false });
        assert_eq!(m.focus, Some(Btn::Preset(0)));
        m.nav(Nav::Tab { back: true });
        m.nav(Nav::Tab { back: true });
        m.nav(Nav::Tab { back: true });
        assert_eq!(m.focus, Some(Btn::Close));
        m.nav(Nav::Tab { back: true });
        assert_eq!(m.focus, Some(Btn::AutoUpload));
        m.nav(Nav::Tab { back: true });
        assert_eq!(m.focus, Some(Btn::Record));
        assert_eq!(m.nav(Nav::Activate), Some(Action::StartRecording));
        // o botão do Windows entra na ordem só quando aparece
        let mut m = model();
        m.snipping = true;
        m.focus = Some(Btn::Record);
        m.nav(Nav::Tab { back: false });
        assert_eq!(m.focus, Some(Btn::FixSnipping));
        assert_eq!(m.nav(Nav::Activate), Some(Action::FixSnipping));
    }

    #[test]
    fn hidden_fix_button_loses_focus() {
        let mut m = model();
        m.snipping = true;
        m.focus = Some(Btn::FixSnipping);
        assert_eq!(m.nav(Nav::Activate), Some(Action::FixSnipping));
        // clicou: o botão some
        m.snipping_fixed = true;
        assert_eq!(
            m.nav(Nav::Activate),
            None,
            "Enter não ativa botão escondido"
        );
        m.nav(Nav::Tab { back: false });
        assert_eq!(m.focus, Some(Btn::Tab(Tab::General)));
        m.focus = Some(Btn::Record);
        m.nav(Nav::Tab { back: false });
        assert_eq!(m.focus, Some(Btn::AutoUpload), "pula o botão escondido");
        // mesmo com erro depois do clique
        let mut m = model();
        m.snipping = true;
        m.focus = Some(Btn::FixSnipping);
        m.status = Status::Error("x".into());
        assert_eq!(m.nav(Nav::Activate), None);
        m.nav(Nav::Tab { back: true });
        assert_eq!(m.focus, Some(Btn::Close));
    }

    #[test]
    fn focus_loss_cancels_recording() {
        let mut m = model();
        assert_eq!(m.focus_lost(), None);
        m.activate(Btn::Record);
        m.pressed = Some(Btn::Record);
        assert_eq!(m.focus_lost(), Some(Action::StopRecording));
        assert!(!m.recording && m.pressed.is_none());
        assert_eq!(m.focus_lost(), None);
    }

    #[test]
    fn status_texts() {
        let mut m = model();
        assert_eq!(
            m.status_line(),
            (
                Tone::Ok,
                "Ativo: aperte PrintScreen em qualquer lugar para capturar.".into()
            )
        );
        m.snipping = true;
        assert_eq!(m.status_line().0, Tone::Warn);
        assert!(m.view().fix_button);
        m.snipping_fixed = true;
        assert_eq!(m.status_line().0, Tone::Ok);
        assert!(!m.view().fix_button);
        // com a opção ligada o Windows costuma recusar a tecla ao Recortei
        m.snipping_fixed = false;
        m.status = Status::Taken;
        assert_eq!(
            m.status_line(),
            (
                Tone::Warn,
                "A Ferramenta de Captura do Windows está usando a tecla Print Screen.".into()
            )
        );
        assert!(m.view().fix_button);
        m.snipping_fixed = true;
        assert_eq!(m.status_line().0, Tone::Warn);
        assert!(m.status_line().1.contains("Saia e entre de novo"));
        assert!(!m.view().fix_button);
        m.status = Status::Active;
        m.snipping_fixed = false;
        m.hotkey = Hotkey::parse("Insert").unwrap();
        assert_eq!(
            m.status_line().0,
            Tone::Ok,
            "Insert não sofre com a Ferramenta de Captura"
        );
        m.status = Status::Taken;
        assert_eq!(
            m.status_line().1,
            "Insert já é usado por outro programa. Escolha outro atalho."
        );
        m.status = Status::Manual;
        assert_eq!(
            m.status_line().1,
            "Crie um atalho global no seu ambiente: Insert →\u{a0}recortei\u{a0}--capture"
        );
    }

    #[test]
    fn mouse_click_needs_press_and_release_on_same_button() {
        let mut m = model();
        let v = m.view();
        let r = view::layout(&v).rect(Btn::Preset(1)).unwrap();
        let (x, y) = (r.cx(), r.cy());
        m.pointer_moved(x, y);
        assert_eq!(m.hover, Some(Btn::Preset(1)));
        m.press(x, y);
        assert_eq!(m.release(x + 500.0, y), None, "soltou fora");
        m.press(x, y);
        assert!(matches!(m.release(x, y), Some(Action::Apply(_))));
        assert_eq!(m.focus, Some(Btn::Preset(1)));
    }
    fn entry(name: &str, uploaded: bool, local: bool) -> Entry {
        Entry {
            path: local.then(|| PathBuf::from(format!("/img/{name}.png"))),
            upload: uploaded.then(|| Uploaded {
                url: format!("https://vkdl.link/{name}.png"),
                delete_url: format!("https://vkdl.link/v1/files/{name}"),
                delete_token: "tok".into(),
            }),
            time: 1_780_000_000,
        }
    }

    fn gallery_model(entries: Vec<Entry>) -> Model {
        let mut m = model();
        assert_eq!(
            m.activate(Btn::Tab(Tab::Gallery)),
            Some(Action::LoadGallery)
        );
        m.set_entries(entries);
        assert_eq!(m.activate(Btn::Tab(Tab::Gallery)), None, "já lida");
        assert!(m.wanted_thumbs() >= 16);
        m
    }

    fn center(m: &Model, b: Btn) -> (f32, f32) {
        let r = view::layout(&m.view()).rect(b).unwrap();
        (r.cx(), r.cy())
    }

    #[test]
    fn auto_upload_toggle() {
        let mut m = model();
        assert_eq!(
            m.activate(Btn::AutoUpload),
            Some(Action::SetAutoUpload(true))
        );
        assert!(m.view().auto_upload);
        assert_eq!(
            m.activate(Btn::AutoUpload),
            Some(Action::SetAutoUpload(false))
        );
    }

    #[test]
    fn gallery_clicks() {
        let mut m = gallery_model(vec![
            entry("a", true, true),
            entry("b", false, true),
            entry("c", true, false),
        ]);
        // clique: link se enviado, senão a imagem
        let (x, y) = center(&m, Btn::Thumb(0));
        m.press(x, y);
        assert_eq!(
            m.release(x, y),
            Some(Action::CopyLink("https://vkdl.link/a.png".into()))
        );
        assert_eq!(
            m.activate(Btn::Thumb(1)),
            Some(Action::CopyImage("/img/b.png".into()))
        );
        // botão do meio: envia só o que não foi enviado
        let (x, y) = center(&m, Btn::Thumb(1));
        assert_eq!(
            m.middle_click(x, y),
            Some(Action::Upload("/img/b.png".into()))
        );
        let (x, y) = center(&m, Btn::Thumb(0));
        assert_eq!(m.middle_click(x, y), None);
        assert!(m.gallery.msg.is_some());
        // ocupado: nada acontece
        m.set_busy("/img/b.png", Some("Enviando…"));
        let (x, y) = center(&m, Btn::Thumb(1));
        assert_eq!(m.middle_click(x, y), None);
        assert_eq!(m.activate(Btn::Thumb(1)), None);
    }

    #[test]
    fn gallery_context_menu() {
        let mut m = gallery_model(vec![entry("a", true, true), entry("c", true, false)]);
        let (x, y) = center(&m, Btn::Thumb(0));
        m.right_click(x, y);
        let menu = m.gallery.menu.clone().expect("menu aberto");
        assert_eq!(
            menu.opts,
            vec![
                MenuOpt::CopyLink,
                MenuOpt::CopyImage,
                MenuOpt::DeleteRemote,
                MenuOpt::DeleteLocal,
                MenuOpt::DeleteBoth
            ]
        );
        // com o menu aberto, só as opções dele respondem
        assert!(matches!(
            view::hit(&m.view(), x, y),
            Some(Btn::MenuItem(_)) | None
        ));
        let (mx, my) = center(&m, Btn::MenuItem(4));
        m.press(mx, my);
        let a = m.release(mx, my);
        assert_eq!(
            a,
            Some(Action::Delete {
                key: "/img/a.png".into(),
                path: Some("/img/a.png".into()),
                upload: entry("a", true, true).upload,
            })
        );
        assert!(m.gallery.menu.is_none());
        // excluir só do vkdl.link
        m.right_click(x, y);
        let (mx, my) = center(&m, Btn::MenuItem(2));
        m.press(mx, my);
        assert!(matches!(
            m.release(mx, my),
            Some(Action::Delete {
                path: None,
                upload: Some(_),
                ..
            })
        ));
        // clique fora fecha o menu sem fazer nada; Esc também
        m.right_click(x, y);
        m.press(5.0, 5.0);
        assert!(m.gallery.menu.is_none());
        assert_eq!(m.release(5.0, 5.0), None);
        m.right_click(x, y);
        assert_eq!(m.nav(Nav::Escape), None);
        assert!(m.gallery.menu.is_none());
        // item só na nuvem
        let (x, y) = center(&m, Btn::Thumb(1));
        m.right_click(x, y);
        assert_eq!(
            m.gallery.menu.as_ref().unwrap().opts,
            vec![MenuOpt::CopyLink, MenuOpt::DeleteRemote]
        );
    }

    #[test]
    fn gallery_scroll_and_reload_keep_thumbs() {
        let entries: Vec<Entry> = (0..30)
            .map(|i| entry(&format!("{i}"), false, true))
            .collect();
        let mut m = gallery_model(entries.clone());
        m.set_thumb("/img/3.png", Pixmap::new(4, 4).unwrap());
        m.wheel(-100.0);
        let max = view::gallery_max_scroll(30, false);
        assert!(max > 0.0);
        assert_eq!(m.gallery.scroll, max);
        m.wheel(100.0);
        assert_eq!(m.gallery.scroll, 0.0);
        // só os recortes visíveis são clicáveis
        let v = m.view();
        let l = view::layout(&v);
        assert!(l.rect(Btn::Thumb(0)).is_some());
        assert!(l.rect(Btn::Thumb(29)).is_none());
        // releitura (depois de excluir o 0) mantém as miniaturas
        m.set_entries(entries[1..].to_vec());
        assert!(m.gallery.items[2].thumb.is_some());
        assert_eq!(m.gallery.items.len(), 29);
    }
}
