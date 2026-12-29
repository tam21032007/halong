//! A small window that is one sheet of glass with a page on it: the setup's, and
//! the one of the first start. It springs up in the middle of the screen, its
//! pages take each other's place, and the light under the pointer, switches and
//! the frame around what is chosen are the compositor's. Whoever owns it draws
//! the page and says what can be pressed.

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};

use crate::config::Theme;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::render::play::light_on;
use crate::ui::hover::{self, Shape};
use crate::ui::painter::{Painter, TextCache, draw_on, mirror_x};
use windows::core::Result;

pub const RADIUS: f32 = 28.0;
/// It goes a little quicker than other things that spring up (112 ms of 120).
const GOES: f32 = 112.0 / 120.0;
const GOES_MS: i64 = 120;

pub struct Sheet {
    hwnd: HWND,
    dev: RenderDevice,
    visual: IslandVisual,
    text: TextCache,
    pub theme: Theme,
    /// Pixels in a DIP, and how large it is in those.
    scale: f32,
    size: (f32, f32),
    shapes: Vec<Shape>,
    lit: Option<(RectF, f32)>,
    /// Windows will say when the mouse leaves.
    tracking: bool,
}

fn ok(r: Result<()>) {
    if let Err(e) = r {
        log::debug(&format!("a sheet of glass: {e}"));
    }
}

/// In the middle of the screen `screen` (px), `size` DIP large.
pub fn middle_of(screen: RectI, scale: f32, size: (f32, f32)) -> RectI {
    let (w, h) = ((size.0 * scale).round() as i32, (size.1 * scale).round() as i32);
    let (left, top) = (screen.left + (screen.width() - w) / 2, screen.top + (screen.height() - h) / 2);
    RectI { left, top, right: left + w, bottom: top + h }
}

impl Sheet {
    /// For the window `hwnd`, which is as large as the sheet.
    pub fn new(hwnd: HWND, dev: &RenderDevice, theme: Theme, scale: f32, size: (f32, f32)) -> Result<Sheet> {
        let visual = IslandVisual::new(dev, hwnd)?;
        let mut s = Sheet { hwnd, dev: dev.clone(), visual, text: TextCache::default(), theme, scale, size, shapes: Vec::new(), lit: None, tracking: false };
        s.visual.set_theme(&s.theme)?;
        s.visual.opens_from(0.5, 0.5);
        s.lay()?;
        Ok(s)
    }

    fn px(&self) -> Vector2 {
        Vector2 { x: (self.size.0 * self.scale).round(), y: (self.size.1 * self.scale).round() }
    }

    fn lay(&mut self) -> Result<()> {
        let size = self.px();
        self.visual.resize_content(&self.dev, size.x, size.y)?;
        self.visual.set_shape(size, Vector2 { x: 0.0, y: 0.0 }, RADIUS * self.scale, None, 0.0, false)
    }

    /// The window has another scale now. Draw it anew.
    pub fn rescale(&mut self, scale: f32) {
        self.scale = scale;
        ok(self.lay());
    }

    pub fn wear(&mut self, theme: &Theme) {
        if *theme != self.theme {
            self.theme = theme.clone();
            ok(self.visual.set_theme(theme));
        }
    }

    /// It springs up. The window has to be on the screen already.
    pub fn come(&self) {
        let s = self.px();
        ok(self.visual.pop(Vector2 { x: s.x / 2.0, y: s.y / 2.0 }, true));
    }

    /// It fades out: for so long (ms).
    pub fn go(&mut self) -> u32 {
        let s = self.px();
        self.visual.set_pace(GOES);
        ok(self.visual.pop(Vector2 { x: s.x / 2.0, y: s.y / 2.0 }, false));
        let ms = self.visual.takes(GOES_MS);
        self.visual.set_pace(1.0);
        ms.max(1)
    }

    /// What is drawn next takes the place of what is there.
    pub fn turn(&mut self) {
        let s = self.px();
        ok(self.visual.turn_page(&self.dev, s.x, s.y));
    }

    /// Draws the page with `f`, in DIP.
    pub fn draw(&mut self, f: impl FnOnce(&mut Painter)) {
        let (mut switches, mut ring, mut shapes) = (Vec::new(), None, Vec::new());
        let width = self.size.0;
        ok(draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &self.theme, self.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(width);
            }
            p.keep_shapes();
            p.keep_switches();
            f(p);
            (switches, ring, shapes) = (p.take_switches(), p.take_ring(), p.take_shapes());
        }));
        self.shapes = shapes;
        let k = self.scale;
        let switches: Vec<(RectF, bool)> = switches.into_iter().map(|(r, on)| (in_px(r, k), on)).collect();
        ok(self.visual.set_switches(&switches, &self.theme));
        ok(self.visual.set_ring(ring.map(|(r, q)| (in_px(r, k), q * k)), self.theme.accent));
    }

    /// A point of the window as it was drawn (DIP).
    pub fn point(&self, lp: LPARAM) -> (f32, f32) {
        let x = f32::from((lp.0 & 0xFFFF) as i16) / self.scale;
        (if crate::i18n::rtl() { self.size.0 - x } else { x }, f32::from(((lp.0 >> 16) & 0xFFFF) as i16) / self.scale)
    }

    /// The light goes to what can be pressed under the pointer, at `r`.
    pub fn light(&mut self, r: Option<RectF>) {
        let want = r.map(|r| hover::look(r, &self.shapes));
        let was = std::mem::replace(&mut self.lit, want);
        if was != want {
            let glide = was.zip(want).is_some_and(|(a, b)| hover::neighbours(a.0, b.0));
            let shown = want.map(|(r, _)| in_px(if crate::i18n::rtl() { mirror_x(r, self.size.0) } else { r }, self.scale));
            ok(self.visual.set_hover(shown, want.map_or(0.0, |(_, q)| q * self.scale), self.theme.glow(), glide, hover::animations_on()));
        }
        if want.is_some() && !self.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
        }
    }

    /// The pointer has left the window.
    pub fn left(&mut self) {
        self.tracking = false;
        self.light(None);
    }

    /// The button is down at a point as drawn (DIP), or up again.
    pub fn press(&mut self, at: Option<(f32, f32)>) {
        match at {
            Some((x, y)) => {
                let x = if crate::i18n::rtl() { self.size.0 - x } else { x };
                ok(self.visual.press((x * self.scale, y * self.scale), self.scale, light_on(&self.theme)));
            }
            None => ok(self.visual.release()),
        }
    }
}

/// `r` (DIP) in whole pixels.
fn in_px(r: RectF, k: f32) -> RectF {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    RectF { x, y, w: ((r.x + r.w) * k).round() - x, h: ((r.y + r.h) * k).round() - y }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_stands_in_the_middle_of_its_screen() {
        let screen = RectI { left: 1920, top: 0, right: 4480, bottom: 1440 };
        let r = middle_of(screen, 1.5, (520.0, 400.0));
        assert_eq!((r.width(), r.height()), (780, 600));
        assert_eq!((r.left - screen.left, r.top), (screen.right - r.right, 420));
    }
}
