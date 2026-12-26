//! Texto na área de transferência pelo X11 (ou XWayland, no GNOME).
//!
//! O arboard 3.7 anuncia o texto também como `text/plain;charset=utf-8` e
//! `text/plain;charset=UTF-8`, mas recusa quem pede por esses nomes. No GNOME,
//! que não tem o protocolo data-control, o texto passa pelo XWayland e o
//! Chromium pede justamente `charset=UTF-8`: o app dizia "Link copiado" e nada
//! era colado. Aqui, tudo o que é anunciado é entregue. Este módulo pode sair
//! quando sair um arboard com a correção:
//! <https://github.com/1Password/arboard/issues/260>

use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent,
    SelectionRequestEvent, Window, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, COPY_FROM_PARENT, CURRENT_TIME, NONE};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD,
        CLIPBOARD_MANAGER,
        SAVE_TARGETS,
        TARGETS,
        UTF8_STRING,
        TEXT_PLAIN_UTF8: b"text/plain;charset=utf-8",
        TEXT_PLAIN: b"text/plain",
    }
}

impl Atoms {
    /// Formatos anunciados; todos entregam o mesmo texto. `STRING` seria
    /// Latin-1, mas aqui só passam links, que são ASCII.
    fn text(&self) -> [Atom; 4] {
        [
            self.UTF8_STRING,
            self.TEXT_PLAIN_UTF8,
            self.TEXT_PLAIN,
            AtomEnum::STRING.into(),
        ]
    }
}

struct Shared {
    conn: RustConnection,
    win: Window,
    atoms: Atoms,
    text: Mutex<String>,
}

/// Janela invisível dona da seleção CLIPBOARD. Uma thread responde a quem cola,
/// então o objeto precisa continuar vivo depois de copiar.
pub struct TextOwner {
    shared: Arc<Shared>,
    /// O gerenciador de área de transferência respondeu (ver `drop`).
    saved: mpsc::Receiver<()>,
}

impl TextOwner {
    pub fn new() -> Res<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let win = conn.generate_id()?;
        conn.create_window(
            COPY_DEPTH_FROM_PARENT,
            win,
            conn.setup().roots[screen].root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?
        .check()?;
        let shared = Arc::new(Shared {
            conn,
            win,
            atoms,
            text: Mutex::default(),
        });
        let (tx, saved) = mpsc::channel();
        let s = shared.clone();
        std::thread::spawn(move || {
            while let Ok(ev) = s.conn.wait_for_event() {
                match ev {
                    Event::SelectionRequest(e) => {
                        if let Err(e) = s.answer(&e) {
                            eprintln!("Erro entregando o texto copiado: {e}");
                        }
                    }
                    Event::SelectionNotify(e) if e.selection == s.atoms.CLIPBOARD_MANAGER => {
                        let _ = tx.send(());
                    }
                    _ => {}
                }
            }
        });
        Ok(Self { shared, saved })
    }

    pub fn set(&self, text: &str) -> Res<()> {
        let s = &self.shared;
        *s.text.lock().unwrap_or_else(|e| e.into_inner()) = text.to_owned();
        s.conn
            .set_selection_owner(s.win, s.atoms.CLIPBOARD, CURRENT_TIME)?
            .check()?;
        if s.is_owner()? {
            Ok(())
        } else {
            Err("outro programa ficou com a área de transferência".into())
        }
    }
}

impl Shared {
    fn is_owner(&self) -> Res<bool> {
        let r = self.conn.get_selection_owner(self.atoms.CLIPBOARD)?;
        Ok(r.reply()?.owner == self.win)
    }

    fn answer(&self, e: &SelectionRequestEvent) -> Res<()> {
        // clientes antigos não informam a propriedade (ICCCM 2.2)
        let prop = if e.property == NONE {
            e.target
        } else {
            e.property
        };
        let formats = self.atoms.text();
        let mut sent = true;
        if e.target == self.atoms.TARGETS {
            let mut targets = vec![self.atoms.TARGETS, self.atoms.SAVE_TARGETS];
            targets.extend(formats);
            self.conn.change_property32(
                PropMode::REPLACE,
                e.requestor,
                prop,
                AtomEnum::ATOM,
                &targets,
            )?;
        } else if formats.contains(&e.target) {
            let text = self.text.lock().unwrap_or_else(|e| e.into_inner());
            self.conn.change_property8(
                PropMode::REPLACE,
                e.requestor,
                prop,
                e.target,
                text.as_bytes(),
            )?;
        } else {
            sent = false;
        }
        self.conn.send_event(
            false,
            e.requestor,
            EventMask::NO_EVENT,
            SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: e.time,
                requestor: e.requestor,
                selection: e.selection,
                target: e.target,
                property: if sent { prop } else { NONE },
            },
        )?;
        self.conn.flush()?;
        Ok(())
    }
}

impl Drop for TextOwner {
    /// Ao sair, pede ao gerenciador de área de transferência (se houver) que
    /// guarde o texto, como o arboard faz com as imagens.
    fn drop(&mut self) {
        let s = &self.shared;
        if !s.is_owner().unwrap_or(false) {
            return;
        }
        let a = &s.atoms;
        let asked = s.conn.convert_selection(
            s.win,
            a.CLIPBOARD_MANAGER,
            a.SAVE_TARGETS,
            a.SAVE_TARGETS,
            CURRENT_TIME,
        );
        // sem gerenciador, o servidor X responde na hora
        if asked.is_ok() && s.conn.flush().is_ok() {
            let _ = self.saved.recv_timeout(Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use x11rb::protocol::xproto::GetPropertyReply;

    /// Lê `target` da CLIPBOARD por outra conexão, como outro programa faria.
    fn paste(target: Atom) -> Option<GetPropertyReply> {
        let (conn, screen) = x11rb::connect(None).unwrap();
        let atoms = Atoms::new(&conn).unwrap().reply().unwrap();
        let win = conn.generate_id().unwrap();
        let root = conn.setup().roots[screen].root;
        let aux = CreateWindowAux::new();
        conn.create_window(
            0,
            win,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &aux,
        )
        .unwrap();
        conn.convert_selection(win, atoms.CLIPBOARD, target, atoms.CLIPBOARD, CURRENT_TIME)
            .unwrap();
        conn.flush().unwrap();
        loop {
            if let Event::SelectionNotify(e) = conn.wait_for_event().unwrap() {
                return (e.property != NONE).then(|| {
                    conn.get_property(false, win, e.property, AtomEnum::ANY, 0, 1024)
                        .unwrap()
                        .reply()
                        .unwrap()
                });
            }
        }
    }

    #[test]
    #[ignore = "troca a área de transferência e precisa de X11: xvfb-run cargo test -- --ignored"]
    fn every_announced_format_is_delivered() {
        let owner = TextOwner::new().unwrap();
        for link in ["https://vkdl.link/a", "https://vkdl.link/b"] {
            owner.set(link).unwrap();
            let a = &owner.shared.atoms;
            let targets: Vec<Atom> = paste(a.TARGETS)
                .unwrap()
                .value32()
                .unwrap()
                .filter(|t| ![a.TARGETS, a.SAVE_TARGETS].contains(t))
                .collect();
            assert!(targets.contains(&a.TEXT_PLAIN_UTF8));
            for t in targets {
                assert_eq!(paste(t).unwrap().value, link.as_bytes());
            }
            assert!(paste(AtomEnum::PIXMAP.into()).is_none());
        }
    }
}
