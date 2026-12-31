//! Windows: moldura em volta da área gravada e barrinha com o tempo, parar e
//! descartar. É uma janela só, recortada (`SetWindowRgn`) para deixar a área
//! livre, e que não aparece na gravação.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use tiny_skia::{Color, Pixmap, Transform};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, SetWindowRgn, RGN_AND, RGN_DIFF, RGN_OR,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, WDA_EXCLUDEFROMCAPTURE,
};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, OwnedDisplayHandle};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{CursorIcon, Window, WindowId, WindowLevel};

use super::{Area, Format};
use crate::draw::{self, Line, Pb};
use crate::overlay::{to_xrgb, R};
use crate::text::Weight;

/// Medidas em px lógicos.
const BORDER: f32 = 3.0;
const HEIGHT: f32 = 36.0;
const BTN: f32 = 32.0;
const GAP: f32 = 8.0;
const RED: draw::Rgb = [0.92, 0.20, 0.20];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Stop,
    Discard,
}

/// Retângulos da janela, em px da tela.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    window: R,
    area: R,
    bar: R,
}

/// Barra abaixo da área; sem espaço, acima; sem nenhum dos dois, dentro.
fn layout(area: R, mon: R, u: f32, bar_w: f32) -> Layout {
    let (b, h, gap) = (BORDER * u, HEIGHT * u, GAP * u);
    let y = if area.bottom() + gap + h <= mon.bottom() {
        area.bottom() + gap
    } else if area.y - gap - h >= mon.y {
        area.y - gap - h
    } else {
        area.bottom().min(mon.bottom()) - gap - h
    };
    let w = bar_w * u;
    let x = (area.cx() - w / 2.0).min(mon.right() - w).max(mon.x);
    let bar = R::new(x.round(), y.round(), w.round(), h.round());
    let (x0, y0) = ((area.x - b).min(bar.x), (area.y - b).min(bar.y));
    let (x1, y1) = (
        (area.right() + b).max(bar.right()),
        (area.bottom() + b).max(bar.bottom()),
    );
    let (x0, y0) = (x0.floor(), y0.floor());
    Layout {
        window: R::new(x0, y0, x1.ceil() - x0, y1.ceil() - y0),
        area,
        bar,
    }
}

fn clock(t: Duration) -> String {
    let s = t.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

pub struct Bar {
    window: Rc<Window>,
    surface: Surface<OwnedDisplayHandle, Rc<Window>>,
    layout: Layout,
    /// px por px lógico no monitor da área.
    u: f32,
    format: Format,
    started: Instant,
    pointer: (f32, f32),
    hover: Option<Button>,
}

impl Bar {
    pub fn open(
        el: &ActiveEventLoop,
        context: &Context<OwnedDisplayHandle>,
        area: &Area,
        format: Format,
        u: f32,
    ) -> Result<Self, String> {
        let (ox, oy) = super::windows::origin();
        let shift = |r: R| R::new(r.x + ox as f32, r.y + oy as f32, r.w, r.h);
        let r = area.rect;
        let rect = R::new(
            r.x() as f32,
            r.y() as f32,
            r.width() as f32,
            r.height() as f32,
        );
        let mon = shift(area.mon);
        // o GIF mostra também o limite de tempo
        let text_w = if format.limit().is_some() {
            116.0
        } else {
            74.0
        };
        let layout = layout(shift(rect), mon, u, text_w + BTN * 2.0 + 6.0);
        let win = layout.window;
        let size = PhysicalSize::new(win.w as u32, win.h as u32);
        let attrs = Window::default_attributes()
            .with_title("Recortei — gravando")
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_position(PhysicalPosition::new(win.x as i32, win.y as i32))
            .with_inner_size(size)
            .with_active(false)
            .with_visible(false)
            .with_skip_taskbar(true);
        let window = Rc::new(el.create_window(attrs).map_err(|e| e.to_string())?);
        let surface = Surface::new(context, window.clone()).map_err(|e| e.to_string())?;
        let mut bar = Bar {
            window,
            surface,
            layout,
            u,
            format,
            started: Instant::now(),
            pointer: (-1.0, -1.0),
            hover: None,
        };
        bar.shape(mon)?;
        bar.render();
        bar.window.set_visible(true);
        Ok(bar)
    }

    /// Recorta a janela, tira ela da gravação e fixa posição e tamanho (criar
    /// num monitor de outra escala pode ter mudado os dois).
    fn shape(&self, mon: R) -> Result<(), String> {
        let handle = self.window.window_handle().map_err(|e| e.to_string())?;
        let RawWindowHandle::Win32(h) = handle.as_raw() else {
            return Err("janela sem HWND".into());
        };
        let hwnd = h.hwnd.get() as HWND;
        let Layout { window, area, bar } = self.layout;
        let rgn = |r: R| unsafe {
            CreateRectRgn(
                (r.x - window.x) as i32,
                (r.y - window.y) as i32,
                (r.right() - window.x) as i32,
                (r.bottom() - window.y) as i32,
            )
        };
        let b = BORDER * self.u;
        let frame = R::new(area.x - b, area.y - b, area.w + 2.0 * b, area.h + 2.0 * b);
        unsafe {
            // moldura = (área + borda) − área, só neste monitor; mais a barra
            let shape = rgn(frame);
            for (r, op) in [(area, RGN_DIFF), (mon, RGN_AND), (bar, RGN_OR)] {
                let part = rgn(r);
                CombineRgn(shape, shape, part, op);
                DeleteObject(part as _);
            }
            SetWindowRgn(hwnd, shape, 1); // o sistema passa a ser dono da região
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                window.x as i32,
                window.y as i32,
                window.w as i32,
                window.h as i32,
                SWP_NOACTIVATE,
            );
        }
        Ok(())
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn redraw(&self) {
        self.window.request_redraw();
    }

    fn buttons(&self) -> [(Button, R); 2] {
        let (b, u) = (self.layout.bar, self.u);
        let y = b.y - self.layout.window.y + (b.h - BTN * u) / 2.0;
        let x = b.right() - self.layout.window.x - (BTN * 2.0 + 3.0) * u;
        [
            (Button::Stop, R::new(x, y, BTN * u, BTN * u)),
            (Button::Discard, R::new(x + BTN * u, y, BTN * u, BTN * u)),
        ]
    }

    fn hit(&self) -> Option<Button> {
        let (x, y) = self.pointer;
        let found = self.buttons().into_iter().find(|(_, r)| r.contains(x, y));
        found.map(|(b, _)| b)
    }

    /// Trata um evento da janela; devolve o botão clicado.
    pub fn event(&mut self, event: WindowEvent) -> Option<Button> {
        match event {
            WindowEvent::RedrawRequested => self.render(),
            WindowEvent::CloseRequested => return Some(Button::Stop),
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = (position.x as f32, position.y as f32);
            }
            WindowEvent::CursorLeft { .. } => self.pointer = (-1.0, -1.0),
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => return self.hit(),
            _ => return None,
        }
        let hover = self.hit();
        if hover != self.hover {
            self.hover = hover;
            self.window.set_cursor(match hover {
                Some(_) => CursorIcon::Pointer,
                None => CursorIcon::Default,
            });
            self.redraw();
        }
        None
    }

    fn paint(&self, pm: &mut Pixmap) {
        let u = self.u;
        let id = Transform::identity();
        // o recorte da janela deixa só a moldura e a barra visíveis
        pm.fill(Color::from_rgba(RED[0], RED[1], RED[2], 1.0).unwrap_or(Color::BLACK));
        let (win, b) = (self.layout.window, self.layout.bar);
        let (x, y) = (b.x - win.x, b.y - win.y);
        draw::fill(
            pm,
            draw::rect_path(x, y, b.w, b.h),
            [0.12, 0.12, 0.14],
            1.0,
            id,
        );
        let cy = y + b.h / 2.0;
        let mut dot = Pb::new();
        dot.circle(x + 15.0 * u, cy, 5.0 * u);
        draw::fill(pm, dot.finish(), RED, 1.0, id);
        let mut text = clock(self.started.elapsed());
        if let Some(l) = self.format.limit() {
            text = format!("{text} / {}", clock(l));
        }
        let (tx, ty) = (x + 27.0 * u, cy + 4.7 * u);
        draw::text(
            pm,
            Weight::Bold,
            13.0 * u,
            &text,
            tx,
            ty,
            draw::ICON_FG,
            1.0,
            id,
        );
        for (button, r) in self.buttons() {
            if self.hover == Some(button) {
                let bg =
                    draw::rounded_rect(r.x + u, r.y + u, r.w - 2.0 * u, r.h - 2.0 * u, 6.0 * u);
                draw::fill(pm, bg, [1.0, 1.0, 1.0], 0.14, id);
            }
            let (cx, cy) = (r.cx(), r.cy());
            match button {
                Button::Stop => {
                    let sq =
                        draw::rounded_rect(cx - 6.0 * u, cy - 6.0 * u, 12.0 * u, 12.0 * u, 2.0 * u);
                    draw::fill(pm, sq, draw::ICON_FG, 1.0, id);
                }
                Button::Discard => {
                    let d = 5.0 * u;
                    let mut p = Pb::new();
                    p.move_to(cx - d, cy - d).line_to(cx + d, cy + d);
                    p.move_to(cx + d, cy - d).line_to(cx - d, cy + d);
                    draw::stroke(pm, p.finish(), RED, 1.0, &Line::round(2.2 * u), id);
                }
            }
        }
    }

    fn render(&mut self) {
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        let Some(mut pm) = Pixmap::new(size.width, size.height) else {
            return;
        };
        self.paint(&mut pm);
        let shown = self.surface.resize(w, h).and_then(|()| {
            let mut buf = self.surface.buffer_mut()?;
            to_xrgb(&pm, &mut buf);
            buf.present()
        });
        if let Err(e) = shown {
            eprintln!("Erro desenhando a barra da gravação: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_stays_on_the_monitor() {
        let mon = R::new(-1920.0, 0.0, 1920.0, 1080.0);
        let at = |x, y, w, h| layout(R::new(x, y, w, h), mon, 1.0, 180.0).bar;
        // embaixo da área
        assert_eq!(at(-1000.0, 100.0, 400.0, 300.0).y, 408.0);
        // no pé da tela, vai para cima
        assert_eq!(at(-1000.0, 700.0, 400.0, 380.0).y, 656.0);
        // tela inteira: dentro
        let b = at(-1920.0, 0.0, 1920.0, 1080.0);
        assert!(b.y >= mon.y && b.bottom() <= mon.bottom());
        // encostada na lateral
        assert_eq!(at(-1920.0, 100.0, 64.0, 64.0).x, -1920.0);
        assert_eq!(at(-64.0, 100.0, 64.0, 64.0).right(), 0.0);
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(Duration::from_millis(5900)), "0:05");
        assert_eq!(clock(Duration::from_secs(754)), "12:34");
    }
}
