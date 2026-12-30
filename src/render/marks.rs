//! What the compositor keeps on top of a drawing: the frame around what is
//! chosen, the caret of a box that is typed in, switches, and the soft ends of
//! something that scrolls. They glide, blink, slide over and fade by themselves,
//! so nothing is drawn again for them.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Everything is in physical pixels, from the corner of what they lie on.

use std::time::{Duration, Instant};

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::UI::Color;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionBatchTypes, CompositionColorGradientStop, CompositionLinearGradientBrush, CompositionMappingMode, CompositionMaskBrush, CompositionPropertySet,
    CompositionRoundedRectangleGeometry, CompositionSpriteShape, CompositionSurfaceBrush, Compositor, ContainerVisual, ShapeVisual, SpriteVisual, Visual,
};
use windows::core::{HSTRING, Interface, Result};

use super::fades::{color, fade};
use super::spring::{self, Move, Track, at_once1, at_once2, at_once3};
use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::ui::parts::{KNOB, KNOB_SHADE};

/// How thick the frame around what is chosen is (DIP).
pub const RING: f32 = 1.25;
/// How wide a caret is (DIP), and how long it takes to go and come back.
const CARET: f32 = 1.6;
const BLINK: TimeSpan = TimeSpan { duration: 1060 * 10_000 };
/// How far something that scrolls fades out at an end that has more (DIP).
pub const SOFT: f32 = 26.0;

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { x, y, z: 0.0 }
}

fn millis(t: Duration) -> f32 {
    t.as_secs_f32() * 1000.0
}

/// `v` fades out and is then no longer on `host`.
pub(super) fn leave(c: &Compositor, host: &ContainerVisual, v: &ContainerVisual, time: Duration, pace: f32) -> Result<()> {
    if spring::still() || time.is_zero() {
        return host.Children()?.Remove(v);
    }
    let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
    v.StartAnimation(&HSTRING::from("Opacity"), &fade(c, None, 0.0, millis(time) * pace, 0.0)?)?;
    batch.End()?;
    let (host, v) = (host.clone(), v.clone());
    // Its pictures go with it; a rapid tab turn may have already removed it.
    batch.Completed(&TypedEventHandler::new(move |_, _| {
        if v.Parent().ok().and_then(|p| p.cast::<ContainerVisual>().ok()).is_some_and(|p| p == host) {
            let _ = host.Children().and_then(|kids| kids.Remove(&v));
        }
        Ok(())
    }))?;
    Ok(())
}

/// A rounded outline, or a filled light, that glides from place to place.
pub struct Frame {
    pub visual: ShapeVisual,
    c: Compositor,
    geometry: CompositionRoundedRectangleGeometry,
    shape: CompositionSpriteShape,
    line: f32,
    place: Track,
    size: Track,
    /// Where it is or glides to, and its corners; `None` while it doesn't show.
    at: Option<(RectF, f32)>,
    colour: Option<Rgba>,
    /// How long its movements take next to the usual ones.
    pub pace: f32,
}

impl Frame {
    /// `line`: how thick the outline is; 0 for a filled light. It doesn't show yet.
    pub fn new(c: &Compositor, line: f32) -> Result<Frame> {
        let visual = c.CreateShapeVisual()?;
        visual.SetOpacity(0.0)?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        // The line lies half on either side of the shape's edge, and all of it
        // inside the visual, which is no larger than what it is around.
        geometry.SetOffset(v2(line / 2.0, line / 2.0))?;
        let follow = c.CreateExpressionAnimationWithExpression(&HSTRING::from(format!("Vector2(Max(v.Size.X - {line}, 0), Max(v.Size.Y - {line}, 0))")))?;
        follow.SetReferenceParameter(&HSTRING::from("v"), &visual)?;
        geometry.StartAnimation(&HSTRING::from("Size"), &follow)?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        if line > 0.0 {
            shape.SetStrokeThickness(line)?;
        }
        visual.Shapes()?.Append(&shape)?;
        let still = Track::new(v2(0.0, 0.0));
        Ok(Frame { visual, c: c.clone(), geometry, shape, line, place: still, size: still, at: None, colour: None, pace: 1.0 })
    }

    /// The colour of its line, or of the light.
    pub fn colour(&mut self, to: Rgba) -> Result<()> {
        if self.colour.replace(to) == Some(to) {
            return Ok(());
        }
        let b = self.c.CreateColorBrushWithColor(color(to))?;
        if self.line > 0.0 { self.shape.SetStrokeBrush(&b) } else { self.shape.SetFillBrush(&b) }
    }

    /// Fills an outline too.
    pub fn fill(&self, with: Rgba) -> Result<()> {
        self.shape.SetFillBrush(&self.c.CreateColorBrushWithColor(color(with))?)
    }

    pub fn at(&self) -> Option<(RectF, f32)> {
        self.at
    }

    /// Goes to `r`, whose corners are `radius` round, gliding there as `glide`
    /// says when it shows already. Else it comes up there within `time`.
    pub fn go(&mut self, r: RectF, radius: f32, glide: Option<Move>, time: Duration) -> Result<()> {
        let was = self.at.replace((r, radius));
        if was == Some((r, radius)) {
            return Ok(());
        }
        let q = (radius - self.line / 2.0).clamp(0.0, ((r.w.min(r.h) - self.line) / 2.0).max(0.0));
        self.geometry.SetCornerRadius(v2(q, q))?;
        self.send(r, glide.filter(|_| was.is_some()))?;
        if was.is_none() { self.fade_to(1.0, time) } else { Ok(()) }
    }

    /// Draws in by `by` on every side under a finger, and out again with 0.
    pub fn squeeze(&mut self, by: f32, way: Move) -> Result<()> {
        match self.at {
            Some((r, _)) => self.send(r.inset(by), Some(way)),
            None => Ok(()),
        }
    }

    pub fn hide(&mut self, time: Duration) -> Result<()> {
        if self.at.take().is_some() { self.fade_to(0.0, time) } else { Ok(()) }
    }

    fn send(&mut self, r: RectF, way: Option<Move>) -> Result<()> {
        let (at, size) = (v2(r.x, r.y), v2(r.w, r.h));
        if let Some(way) = way {
            let (on, now) = (spring::spring(way, self.pace), Instant::now());
            self.place.go3(&self.visual, "Offset", at, on, now)?;
            return self.size.go2(&self.visual, "Size", size, on, now);
        }
        self.place.put(at);
        self.size.put(size);
        self.visual.SetOffset(v3(r.x, r.y))?;
        self.visual.SetSize(size)?;
        self.visual.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.c, v3(r.x, r.y))?)?;
        self.visual.StartAnimation(&HSTRING::from("Size"), &at_once2(&self.c, size)?)
    }

    fn fade_to(&self, to: f32, time: Duration) -> Result<()> {
        self.visual.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, to, millis(time) * self.pace, 0.0)?)
    }
}

/// The blinking line in a box that is typed in.
pub struct Caret {
    pub visual: SpriteVisual,
    at: Option<(RectF, Rgba)>,
}

impl Caret {
    pub fn new(c: &Compositor) -> Result<Caret> {
        Ok(Caret { visual: c.CreateSpriteVisual()?, at: None })
    }

    /// Puts it at `r`, as high as that and as wide as all of them are. Each move
    /// starts the blinking over, so it can always be seen while one types.
    pub fn place(&mut self, r: RectF, colour: Rgba, scale: f32) -> Result<()> {
        if self.at.replace((r, colour)) == Some((r, colour)) {
            return Ok(());
        }
        let c = self.visual.Compositor()?;
        self.visual.SetBrush(&c.CreateColorBrushWithColor(color(colour))?)?;
        self.visual.SetOffset(v3(r.x.round(), r.y.round()))?;
        self.visual.SetSize(v2((CARET * scale).round().max(1.0), r.h.round().max(1.0)))?;
        let opacity = HSTRING::from("Opacity");
        if spring::still() {
            return self.visual.StartAnimation(&opacity, &at_once1(&c, 1.0)?);
        }
        let a = c.CreateScalarKeyFrameAnimation()?;
        let step = c.CreateStepEasingFunctionWithStepCount(1)?;
        a.InsertKeyFrame(0.0, 1.0)?;
        a.InsertKeyFrameWithEasingFunction(0.5, 0.0, &step)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &step)?;
        a.SetDuration(BLINK)?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        self.visual.StartAnimation(&opacity, &a)
    }
}

/// Something that scrolls, for the switches on it: they fade at its ends like
/// what is drawn there. `view` and `total` are heights.
pub(super) struct Ends<'a> {
    pub scroller: &'a Visual,
    pub view: f32,
    pub total: f32,
    pub soft: f32,
}

/// One switch, as `ui::parts::switch` draws it.
struct Switch {
    visual: ContainerVisual,
    /// "x": the middle of its knob, by which one colour gives way to the other.
    state: CompositionPropertySet,
    slid: Track,
    at: RectF,
    on: bool,
}

/// All the switches of a drawing, on a layer of their own.
pub(super) struct Switches {
    pub layer: ContainerVisual,
    c: Compositor,
    all: Vec<Switch>,
    /// What they were made in: the colours, pixels in a DIP, and which way round.
    made: Option<([Rgba; 2], f32, bool)>,
}

impl Switches {
    pub fn new(c: &Compositor) -> Result<Switches> {
        Ok(Switches { layer: c.CreateContainerVisual()?, c: c.clone(), all: Vec::new(), made: None })
    }

    /// Those there are from now on: where, and whether each is on. One that was
    /// in the same place and has been flipped springs over.
    pub fn show(&mut self, now: &[(RectF, bool)], t: &Theme, scale: f32, pace: f32, ends: Option<&Ends>) -> Result<()> {
        let made = ([t.track(), t.accent], scale, crate::i18n::rtl());
        if self.made.replace(made) != Some(made) {
            self.clear()?;
        }
        let mut old = std::mem::take(&mut self.all);
        for &(at, on) in now {
            // A strip and the next one both have it when it lies across them.
            if self.all.iter().any(|s| s.at == at) {
                continue;
            }
            let mut s = match old.iter().position(|s| s.at == at) {
                Some(i) => old.swap_remove(i),
                None => self.make(at, on, made, ends)?,
            };
            if s.on != on {
                s.on = on;
                s.slide(&self.c, knob_at(at, on, made.2), pace)?;
            }
            self.all.push(s);
        }
        let kids = self.layer.Children()?;
        old.iter().try_for_each(|s| kids.Remove(&s.visual))
    }

    #[cfg(test)]
    pub fn count(&self) -> usize {
        self.all.len()
    }

    pub fn clear(&mut self) -> Result<()> {
        self.all.clear();
        self.layer.Children()?.RemoveAll()
    }

    fn make(&self, at: RectF, on: bool, ([off_colour, on_colour], scale, turned): ([Rgba; 2], f32, bool), ends: Option<&Ends>) -> Result<Switch> {
        let c = &self.c;
        let x = v2(knob_at(at, on, turned), 0.0);
        let state = c.CreatePropertySet()?;
        state.InsertScalar(&HSTRING::from("x"), x.x)?;
        let formula = |of: &str| {
            let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(of))?;
            e.SetReferenceParameter(&HSTRING::from("s"), &state)?;
            Ok::<_, windows::core::Error>(e)
        };
        let visual = c.CreateContainerVisual()?;
        visual.SetOffset(v3(at.x, at.y))?;
        visual.SetSize(v2(at.w, at.h))?;
        let kids = visual.Children()?;
        let part = |w: f32| -> Result<ShapeVisual> {
            let v = c.CreateShapeVisual()?;
            v.SetSize(v2(w, at.h))?;
            kids.InsertAtTop(&v)?;
            Ok(v)
        };
        let (from, to) = (knob_at(at, false, turned), knob_at(at, true, turned));
        let span = to - from;
        // One pill goes as the other comes.
        let over = if span.abs() < 1e-3 { "0".to_string() } else { format!("Clamp((s.x - {from}) / ({span}), 0, 1)") };
        for (of, shows) in [(off_colour, format!("1 - {over}")), (on_colour, over.clone())] {
            let pill = c.CreateRoundedRectangleGeometry()?;
            pill.SetSize(v2(at.w, at.h))?;
            pill.SetCornerRadius(v2(at.h / 2.0, at.h / 2.0))?;
            let shape = c.CreateSpriteShapeWithGeometry(&pill)?;
            shape.SetFillBrush(&c.CreateColorBrushWithColor(color(of))?)?;
            let v = part(at.w)?;
            v.Shapes()?.Append(&shape)?;
            v.StartAnimation(&HSTRING::from("Opacity"), &formula(&shows)?)?;
        }
        // The knob and its shadow stretch horizontally in mid-travel from `s.x` alone.
        let knob = part(at.w)?;
        let lo = at.h / 2.0;
        let hi = (at.w - at.h / 2.0).max(lo);
        let max_extra = if span.abs() < 1e-3 { 0.0 } else { (KNOB_STRETCH * 2.0 * KNOB * scale).min((hi - lo).max(0.0)) };
        let half = format!("(2 * {max_extra} * ({over}) * (1 - ({over})))");
        let shade = KNOB_SHADE.map(|(down, more, dark)| (down, KNOB + more, Rgba(0, 0, 0, 0xFF).alpha(dark)));
        for (down, radius, of) in shade.into_iter().chain([(0.0, KNOB, Rgba(0xFF, 0xFF, 0xFF, 0xFF))]) {
            let r = radius * scale;
            let d = 2.0 * r;
            let y = at.h / 2.0 - r + down * scale;
            let (left0, w0) = knob_span(x.x, at, scale, r, turned);
            let g = c.CreateRoundedRectangleGeometry()?;
            g.SetCornerRadius(v2(r, r))?;
            g.SetSize(v2(w0, d))?;
            g.SetOffset(v2(left0, y))?;
            g.StartAnimation(&HSTRING::from("Size"), &formula(&format!("Vector2({d} + 2 * {half}, {d})"))?)?;
            g.StartAnimation(&HSTRING::from("Offset"), &formula(&format!("Vector2(Clamp(s.x - {half}, {lo}, {hi} - 2 * {half}) - {r}, {y})"))?)?;
            let round = c.CreateSpriteShapeWithGeometry(&g)?;
            round.SetFillBrush(&c.CreateColorBrushWithColor(color(of))?)?;
            knob.Shapes()?.Append(&round)?;
        }
        if let Some(e) = ends {
            let fade = c.CreateExpressionAnimationWithExpression(&HSTRING::from(ends_formula(at.y + at.h / 2.0, e)))?;
            fade.SetReferenceParameter(&HSTRING::from("v"), e.scroller)?;
            visual.StartAnimation(&HSTRING::from("Opacity"), &fade)?;
        }
        self.layer.Children()?.InsertAtTop(&visual)?;
        Ok(Switch { visual, state, slid: Track::new(x), at, on })
    }
}

impl Switch {
    fn slide(&mut self, c: &Compositor, to: f32, pace: f32) -> Result<()> {
        let on = spring::spring(Move::Follow, pace);
        let x = HSTRING::from("x");
        match self.slid.head(v2(to, 0.0), on, Instant::now()) {
            Some(start) => spring::push1(&self.state, "x", to, start.velocity.x, on),
            None => self.state.StartAnimation(&x, &at_once1(c, to)?),
        }
    }
}

/// How much wider the knob stretches horizontally at the midpoint of its travel,
/// as a fraction of its resting diameter.
const KNOB_STRETCH: f32 = 0.20;

/// Where the middle of the knob is in the switch at `at` (px). `turned`: mirrored,
/// so on is at the left.
fn knob_at(at: RectF, on: bool, turned: bool) -> f32 {
    if on != turned { at.w - at.h / 2.0 } else { at.h / 2.0 }
}

/// Left edge and width `(left, width)` of a knob layer of radius `r` (px) at
/// spring position `x`, inside a switch at `at` (px). Stretches up to
/// `KNOB_STRETCH` in the middle, is round at both ends, and clamps so overshoot
/// never distorts the knob or pushes it past the pill ends.
fn knob_span(x: f32, at: RectF, scale: f32, r: f32, turned: bool) -> (f32, f32) {
    let lo = at.h / 2.0;
    let hi = (at.w - at.h / 2.0).max(lo);
    let (from, to) = (knob_at(at, false, turned), knob_at(at, true, turned));
    let span = to - from;
    let max_extra = if span.abs() < 1e-3 { 0.0 } else { (KNOB_STRETCH * 2.0 * KNOB * scale).min((hi - lo).max(0.0)) };
    let p = if span.abs() < 1e-3 { 0.0 } else { ((x - from) / span).clamp(0.0, 1.0) };
    let extra = 4.0 * max_extra * p * (1.0 - p);
    let half = extra / 2.0;
    let left = (x - half).clamp(lo, hi - extra) - r;
    (left, 2.0 * r + extra)
}

/// How much of something shows whose middle is `y` down the list that `v`
/// scrolls: less and less over the last of the way to an end that has more.
fn ends_formula(y: f32, e: &Ends) -> String {
    let Ends { view, total, soft, .. } = e;
    let part = |far: String, more: String| format!("Clamp(({far}) / Max(Clamp({more}, 0, {soft}), 1), 0, 1)");
    let above = part(format!("{y} + v.Offset.Y"), "-v.Offset.Y".into());
    let below = part(format!("{view} - {y} - v.Offset.Y"), format!("{total} - {view} + v.Offset.Y"));
    format!("{above} * {below}")
}

const CLEAR: Color = Color { A: 0, R: 0xFF, G: 0xFF, B: 0xFF };
const WHOLE: Color = Color { A: 0xFF, R: 0xFF, G: 0xFF, B: 0xFF };

/// From clear to whole and to clear again, from the top of a view `high` to its
/// bottom, and the two stops in between that say how soon.
fn both_ends(c: &Compositor, high: f32) -> Result<(CompositionLinearGradientBrush, [CompositionColorGradientStop; 2])> {
    let g = c.CreateLinearGradientBrush()?;
    g.SetMappingMode(CompositionMappingMode::Absolute)?;
    g.SetStartPoint(v2(0.0, 0.0))?;
    g.SetEndPoint(v2(0.0, high))?;
    let stop = |at: f32, col: Color| -> Result<CompositionColorGradientStop> {
        let s = c.CreateColorGradientStopWithOffsetAndColor(at, col)?;
        g.ColorStops()?.Append(&s)?;
        Ok(s)
    };
    stop(0.0, CLEAR)?;
    let between = [stop(0.0, WHOLE)?, stop(1.0, WHOLE)?];
    stop(1.0, CLEAR)?;
    Ok((g, between))
}

fn masked(c: &Compositor, picture: &CompositionSurfaceBrush, by: &CompositionLinearGradientBrush) -> Result<CompositionMaskBrush> {
    let b = c.CreateMaskBrush()?;
    b.SetSource(picture)?;
    b.SetMask(by)?;
    Ok(b)
}

/// Lets a strip of something that scrolls fade out at the ends of its view
/// instead of being cut off there. `scroller` moves the strips and `y` is this
/// one's place on it; `view` and `total` are heights. All of it is a formula of
/// where the scroller is, so an end that was reached is whole.
pub(super) fn soft_strip(c: &Compositor, strip: &SpriteVisual, picture: &CompositionSurfaceBrush, scroller: &Visual, y: f32, (view, total): (f32, f32), soft: f32) -> Result<()> {
    let (g, [top, bottom]) = both_ends(c, view)?;
    let formula = |what: &windows::UI::Composition::CompositionObject, name: &str, e: String| -> Result<()> {
        let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(e))?;
        e.SetReferenceParameter(&HSTRING::from("s"), scroller)?;
        what.StartAnimation(&HSTRING::from(name), &e)
    };
    formula(&top.cast()?, "Offset", format!("Clamp(-s.Offset.Y, 0, {soft}) / {view}"))?;
    formula(&bottom.cast()?, "Offset", format!("1 - Clamp({total} - {view} + s.Offset.Y, 0, {soft}) / {view}"))?;
    formula(&g.cast()?, "Offset", format!("Vector2(0, -s.Offset.Y - {y})"))?;
    strip.SetBrush(&masked(c, picture, &g)?)
}

/// The same for a view that is drawn anew as it scrolls: how much there is
/// before and after it is told each time.
pub(super) struct SoftView {
    pub visual: SpriteVisual,
    stops: [CompositionColorGradientStop; 2],
    pub at: RectF,
}

impl SoftView {
    /// Shows the part `at` of `picture`, which is drawn from the corner this one
    /// lies on.
    pub fn new(c: &Compositor, picture: &CompositionSurfaceBrush, at: RectF) -> Result<SoftView> {
        picture.SetOffset(v2(-at.x, -at.y))?;
        let (g, stops) = both_ends(c, at.h.max(1.0))?;
        let visual = c.CreateSpriteVisual()?;
        visual.SetOffset(v3(at.x, at.y))?;
        visual.SetSize(v2(at.w, at.h))?;
        visual.SetBrush(&masked(c, picture, &g)?)?;
        Ok(SoftView { visual, stops, at })
    }

    /// `before` and `after`: how much there is above and below; `soft`: the most
    /// it fades over.
    pub fn ends(&self, before: f32, after: f32, soft: f32) -> Result<()> {
        let part = |v: f32| v.clamp(0.0, soft.min(self.at.h / 2.0)) / self.at.h.max(1.0);
        self.stops[0].SetOffset(part(before))?;
        self.stops[1].SetOffset(1.0 - part(after))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::device::RenderDevice;

    const BLUE: Rgba = Rgba(0x33, 0x66, 0x99, 0xFF);

    /// With Windows' own compositor, but in no window.
    #[test]
    fn a_frame_glides_only_while_it_shows() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut f = Frame::new(&dev.compositor, 2.0).unwrap();
        f.colour(BLUE).unwrap();
        let (a, b) = (RectF { x: 10.0, y: 10.0, w: 100.0, h: 40.0 }, RectF { x: 10.0, y: 60.0, w: 140.0, h: 40.0 });
        f.go(a, 12.0, Some(Move::Follow), Duration::ZERO).unwrap();
        assert_eq!(f.place.value(Instant::now()), v2(10.0, 10.0), "it comes up where it belongs");
        f.go(b, 12.0, Some(Move::Follow), Duration::ZERO).unwrap();
        let on_its_way = f.place.value(Instant::now()).y;
        assert!((10.0..50.0).contains(&on_its_way), "{on_its_way}");
        f.squeeze(2.0, Move::Feedback).unwrap();
        assert_eq!(f.at(), Some((b, 12.0)), "a finger on it doesn't move it");
        f.hide(Duration::from_millis(100)).unwrap();
        assert_eq!(f.at(), None);
        f.go(a, 60.0, Some(Move::Follow), Duration::ZERO).unwrap();
        assert_eq!(f.place.value(Instant::now()), v2(10.0, 10.0), "not from where it was hidden");
        assert_eq!(f.geometry.CornerRadius().unwrap(), v2(19.0, 19.0), "never rounder than it is high");
        // Smaller than its own line.
        f.go(RectF { w: 1.0, h: 0.0, ..a }, 5.0, None, Duration::ZERO).unwrap();
    }

    #[test]
    fn a_caret_starts_over_only_when_it_moves() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut c = Caret::new(&dev.compositor).unwrap();
        let r = RectF { x: 10.4, y: 20.6, w: 3.0, h: 21.0 };
        c.place(r, BLUE, 1.5).unwrap();
        assert_eq!((c.visual.Offset().unwrap(), c.visual.Size().unwrap()), (v3(10.0, 21.0), v2(2.0, 21.0)), "sharp, and as wide as all of them");
        c.place(r, BLUE, 1.5).unwrap();
        c.place(RectF { x: 18.0, ..r }, BLUE, 1.0).unwrap();
        assert_eq!(c.visual.Size().unwrap().x, 2.0);
    }

    #[test]
    fn a_flipped_switch_springs_over_and_the_others_stay() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let c = &dev.compositor;
        let mut all = Switches::new(c).unwrap();
        let t = Theme::default();
        let (a, b) = (RectF { x: 100.0, y: 10.0, w: 63.0, h: 36.0 }, RectF { x: 100.0, y: 80.0, w: 63.0, h: 36.0 });
        all.show(&[(a, false), (b, true), (b, true)], &t, 1.5, 1.0, None).unwrap();
        assert_eq!(all.all.len(), 2, "one that two strips have is one");
        let x = |s: &Switch| s.slid.value(Instant::now()).x;
        assert_eq!((x(&all.all[0]), x(&all.all[1])), (18.0, 45.0));
        let was = all.all[0].visual.clone();
        all.show(&[(a, true), (b, true)], &t, 1.5, 1.0, None).unwrap();
        assert!(all.all[0].visual == was && all.all[0].slid.left(Instant::now()) > Duration::from_millis(100), "it is on its way");
        assert!(x(&all.all[0]) < 30.0 && x(&all.all[1]) == 45.0);
        // Back before it has arrived.
        all.show(&[(a, false), (b, true)], &t, 1.5, 1.0, None).unwrap();
        assert!(!all.all[0].on);
        // Scrolled away: another place is another switch, there at once.
        all.show(&[(RectF { y: 40.0, ..a }, true)], &t, 1.5, 1.0, None).unwrap();
        assert_eq!((all.all.len(), x(&all.all[0]), all.layer.Children().unwrap().Count().unwrap()), (1, 45.0, 1));
        // Other colours: all of them are made anew.
        let was = all.all[0].visual.clone();
        let other = Theme { accent: BLUE, ..t };
        all.show(&[(RectF { y: 40.0, ..a }, true)], &other, 1.5, 1.0, None).unwrap();
        assert!(all.all[0].visual != was && all.layer.Children().unwrap().Count().unwrap() == 1);
        // On a list, whose ends the compositor works out.
        let scroller: Visual = c.CreateContainerVisual().unwrap().cast().unwrap();
        let ends = Ends { scroller: &scroller, view: 300.0, total: 900.0, soft: 26.0 };
        all.show(&[(a, true)], &t, 1.0, 1.0, Some(&ends)).unwrap();
        all.show(&[], &t, 1.0, 1.0, None).unwrap();
        assert_eq!(all.layer.Children().unwrap().Count().unwrap(), 0);
    }

    #[test]
    fn mirrored_a_switch_is_on_at_the_left() {
        let r = RectF { x: 7.0, y: 0.0, w: 42.0, h: 24.0 };
        assert_eq!([(false, false), (true, false), (false, true), (true, true)].map(|(on, turned)| knob_at(r, on, turned)), [12.0, 30.0, 30.0, 12.0]);
    }

    #[test]
    fn switch_knob_stretches_in_mid_travel_and_clamps_under_overshoot() {
        for scale in [1.0f32, 1.5] {
            let at = RectF { x: 0.0, y: 0.0, w: 42.0 * scale, h: 24.0 * scale };
            let r = KNOB * scale;
            let d = 2.0 * r;
            let lo = at.h / 2.0;
            let hi = at.w - at.h / 2.0;
            let mid = (lo + hi) / 2.0;
            for turned in [false, true] {
                // Circular at both ends.
                let (l0, w0) = knob_span(lo, at, scale, r, turned);
                let (l1, w1) = knob_span(hi, at, scale, r, turned);
                assert!((w0 - d).abs() < 1e-4 && (w1 - d).abs() < 1e-4, "round at both ends");
                assert!((l0 - (lo - r)).abs() < 1e-4 && (l1 + w1 - (hi + r)).abs() < 1e-4);

                // Maximum +20% stretch at midpoint, centered.
                let (lm, wm) = knob_span(mid, at, scale, r, turned);
                assert!((wm - d * (1.0 + KNOB_STRETCH)).abs() < 1e-4, "20% wider at midpoint: {wm} vs {d}");
                assert!(((lm + wm / 2.0) - mid).abs() < 1e-4, "centered at midpoint");

                // Overshoot on either side stays circular and never pokes past resting bounds.
                for x in [lo - 50.0, lo - 0.5, hi + 0.5, hi + 50.0] {
                    let (lx, wx) = knob_span(x, at, scale, r, turned);
                    assert!((wx - d).abs() < 1e-4, "overshoot {x}: still round");
                    assert!(lx >= lo - r - 1e-4 && lx + wx <= hi + r + 1e-4, "overshoot {x}: stays inside pill");
                }
            }
        }
    }

    #[test]
    fn an_end_fades_only_as_far_as_there_is_more() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let c = &dev.compositor;
        let brush = c.CreateSurfaceBrushWithSurface(&dev.create_surface(100.0, 200.0).unwrap()).unwrap();
        let v = SoftView::new(c, &brush, RectF { x: 5.0, y: 50.0, w: 90.0, h: 100.0 }).unwrap();
        let stops = || (v.stops[0].Offset().unwrap(), v.stops[1].Offset().unwrap());
        let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
        v.ends(0.0, 500.0, 26.0).unwrap();
        assert!(near(stops(), (0.0, 0.74)), "{:?}", stops());
        v.ends(10.0, 0.0, 26.0).unwrap();
        assert!(near(stops(), (0.1, 1.0)), "{:?}", stops());
        assert_eq!(brush.Offset().unwrap(), v2(-5.0, -50.0));
        // A strip's are formulas the compositor has to understand.
        let (strip, scroller) = (c.CreateSpriteVisual().unwrap(), c.CreateContainerVisual().unwrap());
        soft_strip(c, &strip, &brush, &scroller.cast().unwrap(), 480.0, (300.0, 1200.0), 26.0).unwrap();
    }
}
