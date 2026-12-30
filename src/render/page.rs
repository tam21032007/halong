//! What is on a piece of glass at one time: its drawing, and what moves on top
//! of it. When something else takes its place the old page goes out as the new
//! one comes in (`IslandVisual::turn_page`), so the glass is never empty.
//!
//! ```text
//! content (ContainerVisual, pinned to where the island is going)
//! ├── head  (SpriteVisual: the part of the drawing that stays when only the
//! │          rest is swapped)
//! ├── body  (ContainerVisual: the rest, which comes in as one)
//! │   ├── paper (ContainerVisual)
//! │   │   ├── whole (SpriteVisual), or what is around a view with soft ends ...
//! │   │   └── ... and that view (marks.rs)
//! │   ├── switches (marks.rs)
//! │   └── lists (each with strips of its own, see list.rs)
//! └── tab_dot, bars, marquee, ring, focus, caret
//! ```

use std::cell::Cell;
use std::time::Duration;

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::{
    CompositionColorBrush, CompositionDrawingSurface, CompositionRoundedRectangleGeometry, CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual, InsetClip, SpriteVisual,
};
use windows::core::{HSTRING, Result};

use super::device::RenderDevice;
use super::marks::{Caret, Frame, SoftView, Switches};
use super::play::{Marquee, Wave};
use super::spring::{Move, Track};
use crate::config::{Rgba, Theme};
use crate::layout::RectF;

/// Shows the drawing on `surface` pixel for pixel, from its corner.
pub(super) fn plain_brush(c: &Compositor, surface: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
    let brush = c.CreateSurfaceBrushWithSurface(surface)?;
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.0)?;
    brush.SetVerticalAlignmentRatio(0.0)?;
    Ok(brush)
}

/// Where a frame is, and its corners.
pub type Framed = Option<(RectF, f32)>;

pub(super) struct Page {
    c: Compositor,
    pub content: ContainerVisual,
    head: SpriteVisual,
    head_clip: InsetClip,
    pub body: ContainerVisual,
    body_clip: InsetClip,
    pub paper: ContainerVisual,
    whole: SpriteVisual,
    /// A view with soft ends, and what is above, below, left and right of it.
    soft: Option<(SoftView, [SpriteVisual; 4])>,
    pub surface: CompositionDrawingSurface,
    brush: CompositionSurfaceBrush,
    pub size: Vector2,
    switches: Option<Switches>,
    /// The active tab's dot, animated by the compositor so switching tabs
    /// never redraws the panel each frame.
    pub tab_dot: SpriteVisual,
    pub tab_dot_geo: CompositionRoundedRectangleGeometry,
    /// Where the dot is or slides to, and its colour.
    pub tab_dot_at: Cell<Option<(RectF, Rgba)>>,
    /// Its spring, so that it goes on from where it is when the tab changes again.
    pub tab_dot_way: Cell<Track>,
    /// The bars beside the music on the closed island.
    pub bars: Option<Wave>,
    /// The retiring page's bars brush and colour, so song changes glide from the live colour.
    pub bars_was: Option<(CompositionColorBrush, Option<Rgba>)>,
    /// A song's title too long for its place there.
    pub marquee: Option<Marquee>,
    ring: Option<Frame>,
    /// Where it was on the page before this one: from there it comes over.
    ring_was: Framed,
    focus: Option<Frame>,
    caret: Option<Caret>,
}

impl Page {
    pub fn new(c: &Compositor, dev: &RenderDevice) -> Result<Page> {
        let content = c.CreateContainerVisual()?;
        // Head and body show the same drawing. At first the body shows all of it.
        let (head, body, paper, whole) = (c.CreateSpriteVisual()?, c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateSpriteVisual()?);
        let (head_clip, body_clip) = (c.CreateInsetClip()?, c.CreateInsetClip()?);
        head.SetClip(&head_clip)?;
        head.SetIsVisible(false)?;
        body.SetClip(&body_clip)?;
        paper.Children()?.InsertAtTop(&whole)?;
        body.Children()?.InsertAtTop(&paper)?;
        content.Children()?.InsertAtTop(&head)?;
        content.Children()?.InsertAtTop(&body)?;
        let tab_dot = c.CreateSpriteVisual()?;
        tab_dot.SetIsVisible(false)?;
        tab_dot.SetAnchorPoint(Vector2 { x: 0.5, y: 0.0 })?;
        let tab_dot_geo = c.CreateRoundedRectangleGeometry()?;
        tab_dot.SetClip(&c.CreateGeometricClipWithGeometry(&tab_dot_geo)?)?;
        let follow_dot = c.CreateExpressionAnimationWithExpression(&HSTRING::from("dot.Size"))?;
        follow_dot.SetReferenceParameter(&HSTRING::from("dot"), &tab_dot)?;
        tab_dot_geo.StartAnimation(&HSTRING::from("Size"), &follow_dot)?;
        content.Children()?.InsertAtTop(&tab_dot)?;
        let surface = dev.create_surface(1.0, 1.0)?;
        let brush = plain_brush(c, &surface)?;
        whole.SetBrush(&brush)?;
        Ok(Page {
            c: c.clone(),
            content,
            head,
            head_clip,
            body,
            body_clip,
            paper,
            whole,
            soft: None,
            surface,
            brush,
            size: Vector2 { x: 1.0, y: 1.0 },
            switches: None,
            tab_dot,
            tab_dot_geo,
            tab_dot_at: Cell::new(None),
            tab_dot_way: Cell::new(Track::new(Vector2 { x: 0.0, y: 0.0 })),
            bars: None,
            bars_was: None,
            marquee: None,
            ring: None,
            ring_was: None,
            focus: None,
            caret: None,
        })
    }

    /// A new drawing surface of this size (px), with nothing on it yet.
    pub fn resize(&mut self, dev: &RenderDevice, w: f32, h: f32) -> Result<()> {
        self.surface = dev.create_surface(w, h)?;
        self.brush = plain_brush(&self.c, &self.surface)?;
        self.size = Vector2 { x: w, y: h };
        self.harden()?;
        for part in [&self.head, &self.whole] {
            part.SetBrush(&self.brush)?;
            part.SetSize(self.size)?;
        }
        self.body.SetSize(self.size)?;
        // All of it is the body's again, until the next swap.
        self.head.SetIsVisible(false)?;
        self.body_clip.SetTopInset(0.0)?;
        self.content.SetSize(self.size)
    }

    /// The upper `keep` px are the head's from now on, which stays as it is
    /// while the body comes and goes.
    pub fn split(&self, keep: f32) -> Result<()> {
        self.head_clip.SetBottomInset((self.size.y - keep).max(0.0))?;
        self.body_clip.SetTopInset(keep)?;
        self.head.SetIsVisible(true)
    }

    /// Shows no head any more: another page has it.
    pub fn behead(&self, keep: f32) -> Result<()> {
        self.body_clip.SetTopInset(keep)?;
        self.head.SetIsVisible(false)
    }

    /// The tab's dot goes on from where it is, on the page that takes this one's
    /// place.
    pub fn hand_over_dot(&mut self, to: &mut Page) -> Result<()> {
        self.content.Children()?.Remove(&self.tab_dot)?;
        to.content.Children()?.Remove(&to.tab_dot)?;
        std::mem::swap(&mut self.tab_dot, &mut to.tab_dot);
        std::mem::swap(&mut self.tab_dot_geo, &mut to.tab_dot_geo);
        self.tab_dot_at.swap(&to.tab_dot_at);
        self.tab_dot_way.swap(&to.tab_dot_way);
        to.content.Children()?.InsertAtTop(&to.tab_dot)
    }

    /// It is on its way out: nothing on it moves any more, and the ring goes on
    /// from here on the `next` one.
    pub fn retire(&mut self, next: &mut Page) -> Result<()> {
        next.ring_was = self.ring.as_ref().and_then(Frame::at);
        next.bars_was = self.bars.as_ref().map(Wave::handoff).or_else(|| self.bars_was.clone());
        self.bars.as_mut().map_or(Ok(()), Wave::stop)
    }

    /// The part of the drawing at `view` (px) fades out at an end that has more:
    /// `before` px above what shows of it, `after` px below. `None`: no part does.
    pub fn soft_ends(&mut self, view: Option<(RectF, f32, f32)>, soft: f32) -> Result<()> {
        let Some((at, before, after)) = view else { return self.harden() };
        if self.soft.as_ref().is_none_or(|(v, _)| v.at != at) {
            self.harden()?;
            // Of its own: it is moved to where the view begins.
            let v = SoftView::new(&self.c, &plain_brush(&self.c, &self.surface)?, at)?;
            let (w, h) = (self.size.x, self.size.y);
            let (right, bottom) = (at.x + at.w, at.y + at.h);
            // Left, top, right and bottom of what each of them shows.
            let around = [(0.0, 0.0, w, at.y), (0.0, bottom, w, h), (0.0, at.y, at.x, bottom), (right, at.y, w, bottom)];
            let kids = self.paper.Children()?;
            let mut sheets = Vec::with_capacity(around.len());
            for (l, t, r, b) in around {
                let sheet = self.c.CreateSpriteVisual()?;
                sheet.SetSize(self.size)?;
                sheet.SetBrush(&self.brush)?;
                let clip = self.c.CreateInsetClip()?;
                clip.SetLeftInset(l)?;
                clip.SetTopInset(t)?;
                clip.SetRightInset(w - r)?;
                clip.SetBottomInset(h - b)?;
                sheet.SetClip(&clip)?;
                sheet.SetIsVisible(r > l && b > t)?;
                kids.InsertAtTop(&sheet)?;
                sheets.push(sheet);
            }
            kids.InsertAtTop(&v.visual)?;
            self.whole.SetIsVisible(false)?;
            let Ok(sheets) = sheets.try_into() else { return Ok(()) };
            self.soft = Some((v, sheets));
        }
        self.soft.as_ref().map_or(Ok(()), |(v, _)| v.ends(before, after, soft))
    }

    /// One plain drawing again.
    fn harden(&mut self) -> Result<()> {
        if let Some((v, sheets)) = self.soft.take() {
            let kids = self.paper.Children()?;
            kids.Remove(&v.visual)?;
            sheets.iter().try_for_each(|s| kids.Remove(s))?;
            self.whole.SetIsVisible(true)?;
        }
        Ok(())
    }

    /// The frame around what is chosen; it glides from place to place.
    pub fn set_ring(&mut self, at: Framed, colour: Rgba, line: f32, pace: f32) -> Result<()> {
        // The first one on this page comes over from where the last one was.
        let from = self.ring_was.take();
        frame(&self.c, &self.content, &mut self.ring, from, at, colour, line, pace)
    }

    /// The one around where the keyboard is.
    pub fn set_focus(&mut self, at: Framed, colour: Rgba, line: f32, pace: f32) -> Result<()> {
        frame(&self.c, &self.content, &mut self.focus, None, at, colour, line, pace)
    }

    pub fn set_switches(&mut self, all: &[(RectF, bool)], t: &Theme, scale: f32, pace: f32) -> Result<()> {
        if self.switches.is_none() && !all.is_empty() {
            let new = Switches::new(&self.c)?;
            self.body.Children()?.InsertAbove(&new.layer, &self.paper)?;
            self.switches = Some(new);
        }
        self.switches.as_mut().map_or(Ok(()), |s| s.show(all, t, scale, pace, None))
    }

    pub fn set_caret(&mut self, at: Option<RectF>, colour: Rgba, scale: f32) -> Result<()> {
        caret(&self.c, &self.content, &mut self.caret, at, colour, scale)
    }
}

/// Puts the frame in `slot` (made when it is first needed, on top of `on`) at
/// `at`, or takes it away.
#[allow(clippy::too_many_arguments)]
pub(super) fn frame(c: &Compositor, on: &ContainerVisual, slot: &mut Option<Frame>, from: Framed, at: Framed, colour: Rgba, line: f32, pace: f32) -> Result<()> {
    let Some((r, radius)) = at else { return slot.as_mut().map_or(Ok(()), |f| f.hide(Duration::ZERO)) };
    if slot.is_none() {
        let mut f = Frame::new(c, line)?;
        f.pace = pace;
        on.Children()?.InsertAtTop(&f.visual)?;
        if let Some((r, radius)) = from {
            f.go(r, radius, None, Duration::ZERO)?;
        }
        *slot = Some(f);
    }
    let Some(f) = slot else { return Ok(()) };
    f.colour(colour)?;
    f.go(r, radius, Some(Move::Follow), Duration::ZERO)
}

/// The same for the caret, which goes when there is none: one that can't be
/// seen would go on blinking.
pub(super) fn caret(c: &Compositor, on: &ContainerVisual, slot: &mut Option<Caret>, at: Option<RectF>, colour: Rgba, scale: f32) -> Result<()> {
    let Some(r) = at else {
        return match slot.take() {
            Some(gone) => on.Children()?.Remove(&gone.visual),
            None => Ok(()),
        };
    };
    if slot.is_none() {
        let new = Caret::new(c)?;
        on.Children()?.InsertAtTop(&new.visual)?;
        *slot = Some(new);
    }
    slot.as_mut().map_or(Ok(()), |c| c.place(r, colour, scale))
}

/// Horizontal offset (DIP) the incoming tab body slides in from on a tab switch.
pub const TAB_SLIDE_DIP: f32 = 12.0;

/// Starting X offset (px) for the incoming tab body when moving from tab `from`
/// to tab `to`. Moving to a tab on the right enters from the right (`+`); RTL
/// mirrors the tab row, so it reverses. Same tab returns `0.0`.
pub fn tab_slide_px(from: usize, to: usize, rtl: bool, scale: f32) -> f32 {
    let dir = match to.cmp(&from) {
        std::cmp::Ordering::Greater => 1.0,
        std::cmp::Ordering::Less => -1.0,
        std::cmp::Ordering::Equal => return 0.0,
    };
    (if rtl { -dir } else { dir }) * TAB_SLIDE_DIP * scale
}

/// Up to its own size from `from`, in `time`: how a page opens.
pub(super) fn opens(content: &ContainerVisual, from: f32, middle: (f32, f32), time: windows::Foundation::TimeSpan) -> Result<()> {
    content.SetCenterPoint(Vector3 { x: middle.0, y: middle.1, z: 0.0 })?;
    super::spring::zoom(content, Some(from), 1.0, time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_slide_direction_follows_tab_order_and_reverses_for_rtl() {
        assert_eq!(tab_slide_px(0, 1, false, 1.0), TAB_SLIDE_DIP);
        assert_eq!(tab_slide_px(3, 1, false, 1.0), -TAB_SLIDE_DIP);
        assert_eq!(tab_slide_px(0, 1, true, 1.0), -TAB_SLIDE_DIP);
        assert_eq!(tab_slide_px(3, 1, true, 1.0), TAB_SLIDE_DIP);
        assert_eq!(tab_slide_px(2, 2, false, 1.5), 0.0);
        assert_eq!(tab_slide_px(2, 2, true, 1.5), 0.0);
        assert_eq!(tab_slide_px(0, 2, false, 1.5), TAB_SLIDE_DIP * 1.5);
    }
}
