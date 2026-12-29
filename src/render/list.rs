//! A list that scrolls on the compositor. It is drawn once, in strips, and moved
//! as a whole by a spring; only the strips near the view exist, and one that
//! leaves it becomes the next that comes. So scrolling draws a strip now and then
//! and nothing else, and a list of any length costs the same.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! ```text
//! clip (ContainerVisual, cut to the view)
//! ├── scroller (ContainerVisual: all of the list; its offset is what springs)
//! │   ├── strips (SpriteVisual each, soft at the ends of the view: marks.rs)
//! │   ├── switches
//! │   ├── the light under the pointer, and those of clicks
//! │   └── ring, focus, caret
//! └── mark (SpriteVisual: where in the list one is, for a moment)
//! ```
//!
//! What it is told is in DIP: `view` from the corner of what it lies on, all else
//! from the beginning of the list. How to use it:
//!
//! 1. `lay` whenever the view or the length may be others, then `draw` with
//!    `again`, after which all that can be seen is drawn.
//! 2. `scroll_by`, `scroll_to` and `reveal` say whether they moved it; `draw`
//!    without `again` then draws what comes near, and nothing if that is there.
//! 3. A point of the window is asked for with `inside`.

use std::collections::BTreeMap;
use std::ops::{Range, RangeInclusive};
use std::time::Instant;

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::TimeSpan;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionSurfaceBrush, Compositor, ContainerVisual, SpriteVisual, Visual};
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows::core::{HSTRING, Interface, Result};

use super::device::RenderDevice;
use super::marks::{self, Caret, Ends, Frame, Switches};
use super::page::{self, Framed, plain_brush};
use super::fades::{color, fade};
use super::play::{Blooms, light_on};
use super::spring::{self, Move, Track, at_once2, at_once3};
use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::painter::{Painter, TextCache, draw_on, mirror_x};

/// How far one notch of the wheel goes (DIP).
pub const NOTCH: f32 = 92.0;
/// How high a strip is (DIP), and how many of them there are at once.
const STRIP: f32 = 480.0;
const MOST: i32 = 3;
/// Something brought into view is this clear of the ends, where all fades; so
/// near the beginning, the heading above it comes along.
const CLEAR_OF: f32 = 24.0;
const NEAR_TOP: f32 = 60.0;
/// The mark: how thick and at least how long it is, and how far from the edge.
const MARK: f32 = 3.0;
const MARK_LEAST: f32 = 24.0;
const MARK_IN: f32 = 4.0;
/// How it comes and goes over its time.
const MARK_TIME: TimeSpan = TimeSpan { duration: 900 * 10_000 };
const MARK_SHOWS: [(f32, f32); 3] = [(0.1, 1.0), (0.6, 1.0), (1.0, 0.0)];
/// The light under a finger draws in by this much (DIP).
const SQUEEZE: f32 = 2.0;

/// Where strip `i` begins and how high it is (px), in a list `total` high.
fn strip(i: i32, total: i32, tile: i32) -> (i32, i32) {
    let y = i * tile;
    (y, tile.min(total - y).max(1))
}

/// Which strips there are to be: all that the view shows at `to`, where it is
/// going, and as many as there may be of those it comes past from `from` (px).
fn near(from: i32, to: i32, view: i32, total: i32, tile: i32) -> RangeInclusive<i32> {
    let last = ((total + tile - 1) / tile - 1).max(0);
    let of = |y: i32| (y / tile).clamp(0, last);
    let (mut a, mut b) = (of(to), of(to + view.max(1) - 1));
    while b - a + 1 < MOST && (a > 0 || b < last) {
        // Towards where it comes from. Lying still, the next one down.
        let up = if b == last { true } else if a == 0 { false } else { from < to };
        if up { a -= 1 } else { b += 1 }
    }
    a..=b
}

/// Where the view may set out from so that nothing is missing on its way: never
/// further from its end than there are strips.
fn sets_out(from: i32, strips: &RangeInclusive<i32>, view: i32, total: i32, tile: i32) -> i32 {
    let (top, bottom) = (strips.start() * tile, ((strips.end() + 1) * tile).min(total));
    from.clamp(top, (bottom - view).max(top))
}

/// How far to scroll from `at` to see all of `y..y + h` in a view `view` high.
fn to_see((y, h): (f32, f32), at: f32, view: f32) -> f32 {
    if y < NEAR_TOP {
        0.0
    } else if y - CLEAR_OF < at || h + 2.0 * CLEAR_OF > view {
        y - CLEAR_OF
    } else {
        at.max(y + h + CLEAR_OF - view)
    }
}

fn to_px(v: f32, scale: f32) -> i32 {
    (v * scale).round() as i32
}

/// `r` (DIP) in whole pixels.
fn in_px(r: RectF, scale: f32) -> RectF {
    let (x, y) = (to_px(r.x, scale), to_px(r.y, scale));
    RectF { x: x as f32, y: y as f32, w: (to_px(r.x + r.w, scale) - x) as f32, h: (to_px(r.y + r.h, scale) - y) as f32 }
}

/// What a list is drawn with.
pub struct Ink<'a> {
    pub dwrite: &'a IDWriteFactory,
    pub text: &'a TextCache,
    pub theme: &'a Theme,
}

struct Strip {
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
    brush: CompositionSurfaceBrush,
    /// px
    high: i32,
    /// Those drawn on it (px in the list), and whether each is on.
    switches: Vec<(RectF, bool)>,
}

pub struct List {
    dev: RenderDevice,
    c: Compositor,
    /// What it lies on, and right above what of that.
    host: ContainerVisual,
    over: Visual,
    scale: f32,
    pace: f32,
    clip: ContainerVisual,
    scroller: ContainerVisual,
    strips: BTreeMap<i32, Strip>,
    alive: RangeInclusive<i32>,
    mark: SpriteVisual,
    mark_at: Track,
    hover: Frame,
    blooms: Option<Blooms>,
    ring: Option<Frame>,
    focus: Option<Frame>,
    caret: Option<Caret>,
    switches: Option<Switches>,
    view: RectF,
    total: f32,
    /// How far it is scrolled, or is going to be.
    to: f32,
    place: Track,
    colours: Option<Theme>,
}

impl List {
    /// On `host`, right above its `over`. It has no room yet (`lay`).
    pub(super) fn new(dev: &RenderDevice, host: &ContainerVisual, over: &impl Interface, scale: f32, pace: f32) -> Result<List> {
        let c = dev.compositor.clone();
        let over: Visual = over.cast()?;
        let (clip, scroller, mark, hover) = Self::frame_of(&c, host, &over, pace)?;
        Ok(List {
            dev: dev.clone(),
            c,
            host: host.clone(),
            over,
            scale: scale.max(0.1),
            pace,
            clip,
            scroller,
            strips: BTreeMap::new(),
            alive: 0..=0,
            mark,
            mark_at: Track::new(Vector2 { x: 0.0, y: 0.0 }),
            hover,
            blooms: None,
            ring: None,
            focus: None,
            caret: None,
            switches: None,
            view: RectF::default(),
            total: 0.0,
            to: 0.0,
            place: Track::new(Vector2 { x: 0.0, y: 0.0 }),
            colours: None,
        })
    }

    fn frame_of(c: &Compositor, host: &ContainerVisual, over: &Visual, pace: f32) -> Result<(ContainerVisual, ContainerVisual, SpriteVisual, Frame)> {
        let (clip, scroller, mark) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateSpriteVisual()?);
        clip.SetClip(&c.CreateInsetClip()?)?;
        clip.Children()?.InsertAtTop(&scroller)?;
        mark.SetOpacity(0.0)?;
        clip.Children()?.InsertAtTop(&mark)?;
        let mut hover = Frame::new(c, 0.0)?;
        hover.pace = pace;
        scroller.Children()?.InsertAtTop(&hover.visual)?;
        host.Children()?.InsertAbove(&clip, over)?;
        Ok((clip, scroller, mark, hover))
    }

    fn px(&self, v: f32) -> i32 {
        to_px(v, self.scale)
    }

    /// `r` of the list (DIP) as it shows, in whole pixels.
    fn shown(&self, r: RectF) -> RectF {
        let r = if crate::i18n::rtl() { mirror_x(r, self.view.w) } else { r };
        self.whole(r)
    }

    fn whole(&self, r: RectF) -> RectF {
        in_px(r, self.scale)
    }

    fn high(&self) -> (i32, i32, i32) {
        (self.px(self.view.h), self.px(self.total).max(1), self.px(STRIP).max(1))
    }

    /// The most it can be scrolled.
    pub fn limit(&self) -> f32 {
        (self.total - self.view.h).max(0.0)
    }

    /// How far it is scrolled, or is on its way to be: what is seen then begins
    /// here.
    pub fn at(&self) -> f32 {
        self.to
    }

    pub fn view(&self) -> RectF {
        self.view
    }

    /// For a new one: it begins this far down, as the one it takes the place of
    /// was (before `lay`).
    pub fn begin_at(&mut self, at: f32) {
        self.to = at.max(0.0);
    }

    /// The list is `total` high and shows in `view`, which is where it is seen,
    /// mirrored or not. When that is new everything has to be drawn (true).
    pub fn lay(&mut self, view: RectF, total: f32) -> Result<bool> {
        if (view, total) == (self.view, self.total) {
            return Ok(false);
        }
        (self.view, self.total) = (view, total);
        let v = self.whole(view);
        self.clip.SetOffset(Vector3 { x: v.x, y: v.y, z: 0.0 })?;
        self.clip.SetSize(Vector2 { x: v.w, y: v.h })?;
        self.forget()?;
        self.put(self.to.min(self.limit()))?;
        Ok(true)
    }

    /// No strip shows what is there any more.
    fn forget(&mut self) -> Result<()> {
        let kids = self.scroller.Children()?;
        std::mem::take(&mut self.strips).into_values().try_for_each(|s| kids.Remove(&s.visual))?;
        // Theirs fade at the ends of the view as it was.
        self.switches.as_mut().map_or(Ok(()), Switches::clear)
    }

    /// It is there at once.
    fn put(&mut self, to: f32) -> Result<()> {
        self.to = to;
        let (view, total, tile) = self.high();
        let y = self.px(to);
        self.alive = near(y, y, view, total, tile);
        let at = Vector2 { x: 0.0, y: -y as f32 };
        self.place.put(at);
        self.scroller.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.c, Vector3 { x: 0.0, y: at.y, z: 0.0 })?)?;
        self.move_mark(None)
    }

    /// Draws the list, `rows` once for each strip that is to be drawn: `again`
    /// all of them, as something on it has changed, else only those that have
    /// just come near. The painter draws as if all of the list were there; what
    /// lies outside of the range it is told (DIP) can be left out. What can be
    /// clicked isn't to be gathered in there: it may run three times, or never.
    pub fn draw(&mut self, ink: &Ink, again: bool, rows: &mut dyn FnMut(&mut Painter, Range<f32>)) -> Result<()> {
        self.wear(ink.theme)?;
        let kids = self.scroller.Children()?;
        // One that is no longer needed becomes one that is.
        let (stay, go): (BTreeMap<_, _>, BTreeMap<_, _>) = std::mem::take(&mut self.strips).into_iter().partition(|(i, _)| self.alive.contains(i));
        self.strips = stay;
        let mut spare: Vec<Strip> = go.into_values().collect();
        let mut other = !spare.is_empty();
        let (_, total, tile) = self.high();
        let (width, scale) = (self.view.w, self.scale);
        let (mut caret, mut ring) = (None, None);
        for i in self.alive.clone() {
            let fresh = !self.strips.contains_key(&i);
            if !fresh && !again {
                continue;
            }
            let (y, h) = strip(i, total, tile);
            if fresh {
                let s = match spare.iter().position(|s| s.high == h) {
                    Some(k) => spare.swap_remove(k),
                    None => self.new_strip(h)?,
                };
                self.lay_strip(&s, y)?;
                self.strips.insert(i, s);
            }
            let Some(s) = self.strips.get_mut(&i) else { continue };
            other = true;
            let mut switches = Vec::new();
            let from = y as f32 / scale;
            draw_on(&s.surface, ink.dwrite, ink.text, ink.theme, scale, |p| {
                p.look_at(0.0, from);
                if crate::i18n::rtl() {
                    p.mirror(width);
                }
                p.keep_switches();
                rows(p, from..from + h as f32 / scale);
                switches = p.take_switches();
                caret = p.take_caret().or(caret);
                ring = p.take_ring().or(ring);
            })?;
            s.switches = switches.into_iter().map(|(r, on)| (in_px(r, scale), on)).collect();
        }
        if other {
            self.show_switches(ink.theme)?;
        }
        spare.iter().try_for_each(|s| kids.Remove(&s.visual))?;
        // Those come as they show. What isn't on the strips just drawn may still
        // be on the others.
        if again || ring.is_some() {
            let at = ring.map(|(r, q)| (self.whole(r), q * self.scale));
            self.frame_at(at, false)?;
        }
        if again || caret.is_some() {
            let at = caret.map(|r| self.whole(r));
            page::caret(&self.c, &self.scroller, &mut self.caret, at, ink.theme.accent, self.scale)?;
        }
        Ok(())
    }

    /// Those of all strips there are.
    fn show_switches(&mut self, t: &Theme) -> Result<()> {
        let all: Vec<_> = self.strips.values().flat_map(|s| s.switches.iter().copied()).collect();
        if self.switches.is_none() {
            if all.is_empty() {
                return Ok(());
            }
            let new = Switches::new(&self.c)?;
            self.scroller.Children()?.InsertBelow(&new.layer, &self.hover.visual)?;
            self.switches = Some(new);
        }
        let (view, total, _) = self.high();
        let scroller: Visual = self.scroller.cast()?;
        let ends = (self.limit() > 0.0).then(|| Ends { scroller: &scroller, view: view as f32, total: total as f32, soft: marks::SOFT * self.scale });
        self.switches.as_mut().map_or(Ok(()), |s| s.show(&all, t, self.scale, self.pace, ends.as_ref()))
    }

    fn new_strip(&self, h: i32) -> Result<Strip> {
        let w = self.px(self.view.w).max(1) as f32;
        let surface = self.dev.create_surface(w, h as f32)?;
        let brush = plain_brush(&self.c, &surface)?;
        let visual = self.c.CreateSpriteVisual()?;
        visual.SetSize(Vector2 { x: w, y: h as f32 })?;
        // Below the light and the marks.
        self.scroller.Children()?.InsertAtBottom(&visual)?;
        Ok(Strip { visual, surface, brush, high: h, switches: Vec::new() })
    }

    fn lay_strip(&self, s: &Strip, y: i32) -> Result<()> {
        s.visual.SetOffset(Vector3 { x: 0.0, y: y as f32, z: 0.0 })?;
        let (view, total, _) = self.high();
        if self.limit() <= 0.0 {
            return s.visual.SetBrush(&s.brush);
        }
        marks::soft_strip(&self.c, &s.visual, &s.brush, &self.scroller.cast()?, y as f32, (view as f32, total as f32), marks::SOFT * self.scale)
    }

    fn wear(&mut self, t: &Theme) -> Result<()> {
        if self.colours.as_ref() == Some(t) {
            return Ok(());
        }
        self.hover.colour(t.glow())?;
        self.mark.SetBrush(&self.c.CreateColorBrushWithColor(color(t.faint()))?)?;
        self.colours = Some(t.clone());
        Ok(())
    }

    fn colour(&self, of: fn(&Theme) -> Rgba) -> Rgba {
        self.colours.as_ref().map_or_else(|| of(&Theme::default()), of)
    }

    /// Scrolls by so many DIP, on top of where it is already going. Whether it
    /// moves: at its end it doesn't.
    pub fn scroll_by(&mut self, by: f32) -> Result<bool> {
        self.scroll_to(self.to + by)
    }

    pub fn scroll_to(&mut self, to: f32) -> Result<bool> {
        let to = to.clamp(0.0, self.limit());
        if to == self.to {
            return Ok(false);
        }
        self.to = to;
        let now = Instant::now();
        let (view, total, tile) = self.high();
        let (end, was) = (self.px(to), -self.place.value(now).y);
        self.alive = near(was.round() as i32, end, view, total, tile);
        let from = sets_out(was.round() as i32, &self.alive, view, total, tile);
        if (from as f32 - was).abs() >= 1.0 {
            // A long way: only the last part of it is seen.
            self.place.shift(Vector2 { x: 0.0, y: was - from as f32 }, now);
        }
        let on = spring::spring(Move::Scroll, self.pace);
        self.place.go3(&self.scroller, "Offset", Vector2 { x: 0.0, y: -end as f32 }, on, now)?;
        self.move_mark(Some(now))?;
        // For a moment it shows where one is.
        let a = self.c.CreateScalarKeyFrameAnimation()?;
        MARK_SHOWS.iter().try_for_each(|(t, k)| a.InsertKeyFrame(*t, *k))?;
        a.SetDuration(MARK_TIME)?;
        self.mark.StartAnimation(&HSTRING::from("Opacity"), &a)?;
        Ok(true)
    }

    /// Scrolls no further than it takes to see all of `r` (DIP, in the list).
    pub fn reveal(&mut self, r: RectF) -> Result<bool> {
        self.scroll_to(to_see((r.y, r.h), self.to, self.view.h))
    }

    /// Puts the mark where the scrolling is going, on the same spring.
    fn move_mark(&mut self, on: Option<Instant>) -> Result<()> {
        let long = (self.view.h * self.view.h / self.total.max(1.0)).max(MARK_LEAST).min(self.view.h);
        let y = (self.view.h - long) * self.to / self.limit().max(1.0);
        let thick = (MARK * self.scale).round().max(1.0);
        let x = if crate::i18n::rtl() { MARK_IN - MARK } else { self.view.w - MARK_IN };
        let at = Vector2 { x: (x * self.scale).round(), y: y * self.scale };
        self.mark.StartAnimation(&HSTRING::from("Size"), &at_once2(&self.c, Vector2 { x: thick, y: long * self.scale })?)?;
        match on {
            Some(now) => self.mark_at.go3(&self.mark, "Offset", at, spring::spring(Move::Scroll, self.pace), now),
            None => {
                self.mark_at.put(at);
                self.mark.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.c, Vector3 { x: at.x, y: at.y, z: 0.0 })?)
            }
        }
    }

    /// Another list comes in the place of this one, under the same head: what is
    /// there fades out, and what is drawn next comes in, from its beginning.
    /// `lay` and `draw` it right after.
    pub fn swap(&mut self) -> Result<()> {
        let (clip, scroller, mark, hover) = Self::frame_of(&self.c, &self.host, &self.over, self.pace)?;
        let old = std::mem::replace(&mut self.clip, clip);
        (self.scroller, self.mark, self.hover) = (scroller, mark, hover);
        self.strips.clear();
        (self.ring, self.focus, self.caret, self.switches, self.blooms, self.colours) = (None, None, None, None, None, None);
        (self.view, self.total, self.to) = (RectF::default(), 0.0, 0.0);
        let m = spring::motion();
        marks::leave(&self.c, &self.host, &old, m.content_out(), self.pace)?;
        if m.content_in().is_zero() {
            return Ok(());
        }
        let ms = m.content_in().as_secs_f32() * 1000.0 * self.pace;
        self.clip.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, Some(0.0), 1.0, ms, 0.0)?)
    }

    /// The point (`x`, `y`) of what the list lies on, as it shows (DIP), as a
    /// point of the list: `None` beside its view.
    pub fn inside(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        if !self.view.contains(x, y) {
            return None;
        }
        let along = x - self.view.x;
        let along = if crate::i18n::rtl() { self.view.w - along } else { along };
        Some((along, y - self.view.y + self.to))
    }

    /// The light under the pointer, around `r` of the list with these corners
    /// (DIP). With `glide` it comes over from where it was, a neighbour.
    pub fn set_hover(&mut self, at: Framed, glide: bool) -> Result<()> {
        // As on the glass itself.
        let time = spring::motion().content_in().mul_f32(0.6);
        match at {
            Some((r, radius)) => {
                let (r, q) = (self.shown(r), radius * self.scale);
                self.hover.go(r, q, glide.then_some(Move::Feedback), time)
            }
            None => self.hover.hide(time),
        }
    }

    /// The button is down at a point of the list: the light there gives way, and
    /// another spreads from it. Nothing where nothing is lit.
    pub fn press(&mut self, x: f32, y: f32) -> Result<()> {
        let Some((r, radius)) = self.hover.at() else { return Ok(()) };
        if spring::still() {
            return Ok(());
        }
        self.hover.squeeze(SQUEEZE * self.scale, Move::Feedback)?;
        if self.blooms.is_none() {
            let b = Blooms::new(&self.c)?;
            self.scroller.Children()?.InsertAbove(&b.layer, &self.hover.visual)?;
            self.blooms = Some(b);
        }
        let light = self.colour(light_on);
        let at = self.shown(RectF { x, y, w: 0.0, h: 0.0 });
        let time = spring::span(spring::motion().bloom(), self.pace);
        self.blooms.as_mut().map_or(Ok(()), |b| b.spread(r, radius, (at.x, at.y), light, time))
    }

    /// The button is let go.
    pub fn release(&mut self) -> Result<()> {
        self.hover.squeeze(0.0, Move::Bounce)
    }

    /// The frame around what is chosen, which glides there. Drawing says it too
    /// (`Painter::ring`); this one is for when nothing has to be drawn for it.
    pub fn set_ring(&mut self, at: Framed) -> Result<()> {
        let at = at.map(|(r, q)| (self.shown(r), q * self.scale));
        self.frame_at(at, false)
    }

    /// The same around where the keyboard is.
    pub fn set_focus(&mut self, at: Framed) -> Result<()> {
        let at = at.map(|(r, q)| (self.shown(r), q * self.scale));
        self.frame_at(at, true)
    }

    fn frame_at(&mut self, at: Framed, focus: bool) -> Result<()> {
        let line = (marks::RING * self.scale).round().max(1.0);
        let colour = self.colour(if focus { |t| t.text } else { |t| t.accent });
        let slot = if focus { &mut self.focus } else { &mut self.ring };
        page::frame(&self.c, &self.scroller, slot, None, at, colour, line, self.pace)
    }

    /// How long until it lies still (nothing has to wait for it to click).
    #[cfg(test)]
    pub fn settles_in(&self) -> std::time::Duration {
        self.place.left(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::island::IslandVisual;
    use crate::ui::painter::TextStyle;

    #[test]
    fn strips_lie_one_right_after_the_other_and_end_with_the_list() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.25f32] {
            let tile = (STRIP * scale).round() as i32;
            let total = 5 * tile + 7;
            let all: Vec<_> = (0..6).map(|i| strip(i, total, tile)).collect();
            assert!(all.windows(2).all(|w| w[0].0 + w[0].1 == w[1].0), "{all:?}");
            assert_eq!(all[5], (5 * tile, 7));
        }
        assert_eq!(strip(0, 1, 480), (0, 1), "never nothing");
    }

    #[test]
    fn there_are_three_strips_at_most_and_all_that_is_seen_is_there() {
        let tile = 480;
        for total in [10, 480, 481, 2000, 20_000] {
            for view in [60, 260, 480, 700, 900] {
                let end = (total - view).max(0);
                for to in (0..=end).step_by(37) {
                    for from in [to, to - 92, to + 92, 0, end].map(|v| v.clamp(0, end)) {
                        let s = near(from, to, view, total, tile);
                        assert!(s.clone().count() <= 3, "{s:?}");
                        let has = |y: i32| s.contains(&(y / tile));
                        assert!(has(to) && has((to + view).min(total) - 1), "{from} to {to} of {total}, {view} high: {s:?}");
                        // All the way there.
                        let out = sets_out(from, &s, view, total, tile);
                        assert!(has(out) && has((out + view).min(total) - 1), "from {out}: {s:?}");
                        // One turn of the wheel is never cut short.
                        if (from - to).abs() <= 92 && view <= 860 {
                            assert_eq!(out, from, "{from} to {to} of {total}, {view} high: {s:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn it_scrolls_no_further_than_it_takes_to_see_something() {
        // A view of 300, scrolled to 500.
        assert_eq!(to_see((600.0, 40.0), 500.0, 300.0), 500.0, "it is seen");
        assert_eq!(to_see((790.0, 40.0), 500.0, 300.0), 554.0);
        assert_eq!(to_see((400.0, 40.0), 500.0, 300.0), 376.0);
        assert_eq!(to_see((50.0, 40.0), 500.0, 300.0), 0.0, "with the heading above it");
        assert_eq!(to_see((600.0, 900.0), 500.0, 300.0), 576.0, "too high for the view: its beginning");
    }

    struct Rig {
        dev: RenderDevice,
        text: TextCache,
        theme: Theme,
        island: IslandVisual,
        _queue: windows::System::DispatcherQueueController,
    }

    impl Rig {
        fn new() -> (Rig, List) {
            let queue = crate::ui_thread().unwrap();
            let dev = RenderDevice::new().unwrap();
            let island = IslandVisual::nowhere(&dev);
            let list = island.list(&dev, 1.5).unwrap();
            (Rig { dev, text: TextCache::default(), theme: Theme::default(), island, _queue: queue }, list)
        }

        /// Draws rows 40 high, the ring around row `chosen`; which ranges were asked for.
        fn draw(&self, l: &mut List, again: bool, chosen: usize) -> Vec<Range<f32>> {
            let mut asked = Vec::new();
            let ink = Ink { dwrite: &self.dev.dwrite, text: &self.text, theme: &self.theme };
            l.draw(&ink, again, &mut |p, range| {
                for k in (range.start / 40.0) as usize..(range.end / 40.0).ceil() as usize {
                    let r = RectF { x: 0.0, y: k as f32 * 40.0, w: 300.0, h: 40.0 };
                    p.text(&format!("Row {k}"), r, &TextStyle::default());
                    if k == chosen {
                        p.ring(r, 12.0);
                    }
                }
                asked.push(range);
            })
            .unwrap();
            asked
        }
    }

    const VIEW: RectF = RectF { x: 10.0, y: 40.0, w: 300.0, h: 260.0 };

    /// With Windows' own compositor, but in no window.
    #[test]
    fn only_what_comes_near_is_drawn() {
        let (rig, mut l) = Rig::new();
        assert!(l.lay(VIEW, 4000.0).unwrap() && !l.lay(VIEW, 4000.0).unwrap());
        assert_eq!(rig.draw(&mut l, true, 1), [0.0..480.0, 480.0..960.0, 960.0..1440.0]);
        assert!(rig.draw(&mut l, false, 1).is_empty(), "nothing has come near");
        let ring = |l: &List| l.ring.as_ref().and_then(Frame::at);
        assert_eq!(ring(&l), Some((RectF { x: 0.0, y: 60.0, w: 450.0, h: 60.0 }, 18.0)), "in pixels");
        // One notch after the other, until a strip is needed.
        let mut drawn = Vec::new();
        for _ in 0..14 {
            assert!(l.scroll_by(NOTCH).unwrap());
            drawn.extend(rig.draw(&mut l, false, 1));
            assert_eq!(l.strips.len(), 3);
        }
        assert_eq!((l.at(), drawn), (14.0 * NOTCH, vec![1440.0..1920.0]));
        // To its end, and no further.
        assert!(l.scroll_to(1e9).unwrap() && !l.scroll_by(NOTCH).unwrap());
        assert_eq!(l.at(), 3740.0);
        let there = rig.draw(&mut l, false, 1);
        assert_eq!(there.last().unwrap().end, 4000.0, "{there:?}");
        // Something changed on it: all that is there is drawn, and the ring is gone.
        assert_eq!(rig.draw(&mut l, true, 1).len(), l.strips.len());
        assert_eq!(ring(&l), None);
        assert!(l.reveal(RectF { x: 0.0, y: 40.0, w: 300.0, h: 40.0 }).unwrap());
        rig.draw(&mut l, false, 1);
        assert!(l.at() == 0.0 && ring(&l).is_some());
        // A shorter list can't be scrolled as far.
        l.scroll_to(3000.0).unwrap();
        assert!(l.lay(VIEW, 1000.0).unwrap());
        assert_eq!((l.at(), l.limit()), (740.0, 740.0));
        assert_eq!(rig.draw(&mut l, true, 0).last().unwrap().end, 1000.0);
    }

    #[test]
    fn switches_scroll_with_the_list_and_go_with_their_strip() {
        let (rig, mut l) = Rig::new();
        l.lay(VIEW, 4000.0).unwrap();
        // One in the first strip, one across it and the second.
        let draw = |l: &mut List, again: bool, on: f32| {
            let ink = Ink { dwrite: &rig.dev.dwrite, text: &rig.text, theme: &rig.theme };
            l.draw(&ink, again, &mut |p, range| {
                for y in [60.0f32, 480.0, 1700.0] {
                    if y + 12.0 > range.start && y - 12.0 < range.end {
                        crate::ui::parts::switch(p, 290.0, y, on);
                    }
                }
            })
            .unwrap();
            l.switches.as_ref().map_or(0, Switches::count)
        };
        assert_eq!(draw(&mut l, true, 0.0), 2);
        assert_eq!(draw(&mut l, true, 1.0), 2, "both flipped");
        l.scroll_to(1500.0).unwrap();
        assert_eq!(draw(&mut l, false, 1.0), 2, "the second strip is still there, and the last one's has come");
        l.scroll_to(1e9).unwrap();
        assert_eq!(draw(&mut l, false, 1.0), 0);
    }

    #[test]
    fn points_go_to_where_the_list_is_scrolled_and_the_light_goes_with_them() {
        let (rig, mut l) = Rig::new();
        l.lay(VIEW, 4000.0).unwrap();
        rig.draw(&mut l, true, 0);
        assert_eq!((l.inside(9.0, 50.0), l.inside(20.0, 50.0)), (None, Some((10.0, 10.0))));
        l.scroll_by(100.0).unwrap();
        assert_eq!(l.inside(20.0, 50.0), Some((10.0, 110.0)), "where it is going, at once");
        assert!(l.settles_in() > std::time::Duration::ZERO);
        l.set_hover(Some((RectF { x: 0.0, y: 80.0, w: 300.0, h: 40.0 }, 11.0)), true).unwrap();
        l.press(10.0, 110.0).unwrap();
        l.release().unwrap();
        l.set_focus(Some((RectF { x: 0.0, y: 80.0, w: 300.0, h: 40.0 }, 11.0))).unwrap();
        l.set_hover(None, false).unwrap();
        // Another list under the same head begins at its top.
        l.swap().unwrap();
        assert!(l.lay(VIEW, 900.0).unwrap());
        assert_eq!((l.at(), rig.draw(&mut l, true, 0).len()), (0.0, 2));
        assert!(rig.island.is_seen());
    }

    /// The strips as they come out, one under the other, to compare with one
    /// drawing of all of it.
    #[test]
    fn a_row_across_two_strips_is_drawn_as_on_one() {
        use crate::ui::painter::shot;
        let dev = shot::device();
        for scale in [1.0, 1.25, 1.5, 1.75f32] {
            let (w, high) = ((120.0 * scale) as u32, 60i32);
            let rows = |p: &mut Painter| {
                for k in 0..12 {
                    let r = RectF { x: 4.0, y: k as f32 * 23.0, w: 110.0, h: 20.0 };
                    p.round_rect(r, 6.0, Rgba(255, 255, 255, 60));
                    p.text("Agjy 12", r, &TextStyle { size: 12.5, ..TextStyle::default() });
                }
            };
            let all = shot::drawn(&dev, (w, 3 * high as u32), scale, (0, 0), Rgba(0, 0, 0, 0), |p| rows(p));
            let parts: Vec<u8> = (0..3)
                .flat_map(|i| {
                    shot::drawn(&dev, (w, high as u32), scale, (0, 0), Rgba(0, 0, 0, 0), |p| {
                        p.look_at(0.0, strip(i, 3 * high, high).0 as f32 / scale);
                        rows(p);
                    })
                })
                .collect();
            let off = all.iter().zip(&parts).filter(|(a, b)| a.abs_diff(**b) > 2).count();
            assert_eq!(off, 0, "{scale}");
        }
    }
}
