//! Start on its glass: draws what has changed, and tells the compositor where
//! the light, the frames, the caret and a dragged pin are. Going from Start to
//! the results is a new page on the same glass, which springs to its new size
//! meanwhile.

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Foundation::HWND;
use windows::core::Result;

use super::layout;
use super::{Launcher, Scroll, Spot, Touch};
use crate::access::{self, Act, Node, Role};
use crate::config::Theme;
use crate::i18n::{rtl, tr};
use crate::layout::RectF;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::render::list::{Ink, List};
use crate::render::play::light_on;
use crate::search::panel::SearchAction;
use crate::ui::hit::Action;
use crate::ui::hover::neighbours;
use crate::ui::painter::{TextCache, draw_on, mirror_x};

/// The dragged pin among the icons over the glass.
const HELD: &str = "held";

/// What it is drawn with.
pub struct On<'a> {
    pub dev: &'a RenderDevice,
    pub text: &'a TextCache,
    pub theme: &'a Theme,
    /// Pixels in a DIP.
    pub scale: f32,
}

/// What the glass shows now.
#[derive(Default)]
pub struct Sheet {
    list: Option<List>,
    /// Which page it is, and where the glass is (px in the window).
    typed: bool,
    at: Option<RectF>,
    /// It is a drop of glass, out of which the first page is to grow.
    is_drop: bool,
    lit: Option<Spot>,
    ring: Option<usize>,
    focus: Option<Spot>,
    held: Option<CompositionDrawingSurface>,
}

fn px(r: RectF, s: f32) -> RectF {
    RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }
}

/// `r` in whole pixels.
fn whole(r: RectF, s: f32) -> RectF {
    let (x, y) = ((r.x * s).round(), (r.y * s).round());
    RectF { x, y, w: ((r.x + r.w) * s).round() - x, h: ((r.y + r.h) * s).round() - y }
}

impl Launcher {
    /// Brings the glass in step with what there is to show. `at`: where it is to
    /// be (px in the window). Where the caret is then (DIP from the corner of the
    /// glass, as it shows), if somebody types.
    pub(super) fn show_on(&mut self, v: &mut IslandVisual, on: &On, at: RectF) -> Result<Option<RectF>> {
        let mut sheet = std::mem::take(&mut self.sheet);
        let done = sheet.show(self, v, on, at);
        self.sheet = sheet;
        done
    }

    /// Tells a screen reader what there is. `corner`: of the glass in the window
    /// (px).
    pub(super) fn tell_readers(&self, hwnd: HWND, corner: (f32, f32), scale: f32) {
        if !access::wanted(hwnd) {
            return;
        }
        let view = self.chrome().list;
        let place = |s: &Spot| {
            let mut r = self.shown(s);
            if s.listed {
                let end = (r.y + r.h).min(view.y + view.h);
                r.y = r.y.max(view.y);
                r.h = end - r.y;
            }
            let r = if rtl() { mirror_x(r, self.size.0) } else { r };
            RectF { x: r.x * scale + corner.0, y: r.y * scale + corner.1, w: r.w * scale, h: r.h * scale }
        };
        let node = |s: &Spot| {
            let rect = place(s);
            if rect.h < 4.0 {
                return None;
            }
            let (name, role) = match &s.action {
                Action::Search(SearchAction::Focus) => (tr("Search").to_string(), Role::Edit { password: false }),
                a @ Action::Search(SearchAction::Open(i)) if self.typed => (self.called(a), Role::Choice(*i == self.search.chosen_at())),
                a => (self.called(a), Role::Button),
            };
            (!name.is_empty()).then_some(Node { name, known: None, role, rect, act: Act::Click(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0) })
        };
        let on = self.focus.as_ref().or_else(|| {
            let is = |s: &&Spot| if self.typed { s.action == Action::Search(SearchAction::Open(self.search.chosen_at())) } else { s.action == Action::Search(SearchAction::Focus) };
            self.spots.iter().find(is)
        });
        access::publish(hwnd, tr("Start"), self.spots.iter().filter_map(node).collect(), on.map(place));
    }
}

impl Sheet {
    /// The glass lies as a drop at `at` (px in the window).
    pub(super) fn from_drop(at: RectF) -> Sheet {
        Sheet { at: Some(at), is_drop: true, ..Sheet::default() }
    }

    fn show(&mut self, l: &mut Launcher, v: &mut IslandVisual, on: &On, at: RectF) -> Result<Option<RectF>> {
        let s = on.scale;
        self.put(l, v, on, at)?;
        let chrome = l.chrome();
        let view = if rtl() { mirror_x(chrome.list, l.size.0) } else { chrome.list };
        if self.list.is_none() {
            self.list = Some(v.list(on.dev, s)?);
            l.rows_old = true;
        }
        let Some(list) = &mut self.list else { return Ok(None) };
        let again = list.lay(view, l.total())? | std::mem::take(&mut l.rows_old);
        let moved = match l.scroll.take() {
            Some(Scroll::By(by)) => list.scroll_by(by)?,
            Some(Scroll::Show(r)) => list.reveal(r)?,
            None => false,
        };
        l.at = list.at();
        if again || moved {
            let ink = Ink { dwrite: &on.dev.dwrite, text: on.text, theme: on.theme };
            list.draw(&ink, again, &mut |p, range| l.draw_rows(p, &range))?;
        }
        if moved {
            // Something else is under the pointer now.
            l.find_hover();
        }
        let mut caret = None;
        let chrome_old = std::mem::take(&mut l.chrome_old);
        if chrome_old {
            draw_on(v.content_surface(), &on.dev.dwrite, on.text, on.theme, s, |p| {
                if rtl() {
                    p.mirror(l.size.0);
                }
                l.draw_chrome(p);
                caret = p.take_caret();
            })?;
            v.set_caret(caret.map(|c| px(c, s)), on.theme.accent)?;
        }
        self.frames(l, v, on)?;
        self.light(l, v, on)?;
        self.hold(l, v, on)?;
        Ok(caret)
    }

    /// The glass as large as it is to be, with the page on it that is wanted.
    fn put(&mut self, l: &mut Launcher, v: &mut IslandVisual, on: &On, at: RectF) -> Result<()> {
        let turns = self.at.is_some() && (self.typed != l.typed || std::mem::take(&mut self.is_drop));
        if self.at == Some(at) && !turns {
            return Ok(());
        }
        if turns {
            // The old list leaves with its page.
            v.turn_page(on.dev, at.w, at.h)?;
            self.list = None;
            (self.ring, self.focus) = (None, None);
        } else {
            v.snap_content_next_shape();
            v.resize_content(on.dev, at.w, at.h)?;
        }
        // What was lit is elsewhere.
        if self.lit.take().is_some() {
            v.set_hover(None, 0.0, on.theme.glow(), false, true)?;
        }
        let (size, corner) = (Vector2 { x: at.w, y: at.h }, Vector2 { x: at.x, y: at.y });
        v.set_shape(size, corner, layout::RADIUS * on.scale, None, 0.0, self.at.is_some())?;
        (self.at, self.typed) = (Some(at), l.typed);
        l.stale();
        Ok(())
    }

    /// The frame around the chosen result, and that around where the keyboard is.
    fn frames(&mut self, l: &Launcher, v: &mut IslandVisual, on: &On) -> Result<()> {
        let Some(list) = &mut self.list else { return Ok(()) };
        let ring = (l.typed && !l.search.found().is_empty()).then(|| l.search.chosen_at());
        // Drawing the rows says it too; this is for when nothing is drawn.
        if ring != self.ring {
            let w = l.chrome().list.w;
            list.set_ring(ring.map(|i| (layout::found(i, w), 13.0)))?;
            self.ring = ring;
        }
        if l.focus != self.focus {
            let around = |listed: bool| l.focus.as_ref().filter(|f| f.listed == listed).map(|f| (f.rect, f.radius));
            list.set_focus(around(true))?;
            let fixed = around(false).map(|(r, q)| (whole(if rtl() { mirror_x(r, l.size.0) } else { r }, on.scale), q * on.scale));
            v.set_focus(fixed, on.theme.text)?;
            self.focus.clone_from(&l.focus);
        }
        Ok(())
    }

    /// The light under the pointer, and that of a click.
    fn light(&mut self, l: &mut Launcher, v: &mut IslandVisual, on: &On) -> Result<()> {
        let Some(list) = &mut self.list else { return Ok(()) };
        let s = on.scale;
        // The field shows by itself that it is typed in.
        let now = l.hover.as_ref().filter(|h| h.action != Action::Search(SearchAction::Focus));
        if now != self.lit.as_ref() {
            let glides = self.lit.as_ref().zip(now).is_some_and(|(a, b)| a.listed == b.listed && neighbours(a.rect, b.rect));
            let on_list = now.filter(|n| n.listed).map(|n| (n.rect, n.radius));
            list.set_hover(on_list, glides)?;
            let fixed = now.filter(|n| !n.listed);
            let r = fixed.map(|n| px(if rtl() { mirror_x(n.rect, l.size.0) } else { n.rect }, s));
            v.set_hover(r, fixed.map_or(0.0, |n| n.radius * s), on.theme.glow(), glides, true)?;
            self.lit = now.cloned();
        }
        match l.touch.take() {
            Some(Touch::Down(x, y)) => match (l.in_list(x, y), self.lit.as_ref().is_some_and(|n| n.listed)) {
                (Some((x, y)), true) => list.press(x, y),
                _ => {
                    let x = if rtl() { l.size.0 - x } else { x };
                    v.press((x * s, y * s), s, light_on(on.theme))
                }
            },
            Some(Touch::Up) => {
                list.release()?;
                v.release()
            }
            None => Ok(()),
        }
    }

    /// The pin that is dragged hangs on the pointer, over the glass. It is drawn
    /// once, as it is picked up.
    fn hold(&mut self, l: &mut Launcher, v: &mut IslandVisual, on: &On) -> Result<()> {
        let Some((entry, from, at)) = l.drag.as_ref().filter(|d| d.moving).map(|d| (d.entry.clone(), d.from, d.at)) else {
            return if self.held.take().is_some() { v.hopper()?.clear(HELD) } else { Ok(()) };
        };
        let (s, view) = (on.scale, l.chrome().list);
        let corner = self.at.map_or((0.0, 0.0), |a| (a.x, a.y));
        let cell = l.home().pin(0);
        if self.held.is_none() {
            let surface = on.dev.create_surface((cell.w * s).ceil(), (cell.h * s).ceil())?;
            draw_on(&surface, &on.dev.dwrite, on.text, on.theme, s, |p| l.draw_tile(p, RectF { x: 0.0, y: 0.0, ..cell }, &entry))?;
            // The place it was taken from, in the window.
            let i = l.drag.as_ref().and_then(|d| d.place).unwrap_or(0);
            let r = l.home().pin(i);
            let mut r = RectF { x: r.x + view.x, y: r.y + view.y - l.at, ..r };
            if rtl() {
                r = mirror_x(r, l.size.0);
            }
            let r = whole(r, s);
            v.hopper()?.show(HELD, &surface, RectF { x: r.x + corner.0, y: r.y + corner.1, ..r }, None)?;
            self.held = Some(surface);
        }
        let along = if rtl() { from.0 - at.0 } else { at.0 - from.0 };
        v.hopper()?.hang(HELD, Vector2 { x: along * s, y: (at.1 - from.1) * s })
    }

    /// How long until the list lies still.
    #[cfg(test)]
    pub fn settles_in(&self) -> std::time::Duration {
        self.list.as_ref().map_or(std::time::Duration::ZERO, List::settles_in)
    }
}
