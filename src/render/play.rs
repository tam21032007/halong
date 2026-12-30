//! Small things that move on top of what is drawn: light spreading from a
//! click, bars that dance to the music, and a line of text too long for its
//! place, passing by. The compositor runs all of them; once started they cost
//! the program nothing.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Everything is in physical pixels.

use std::time::Duration;

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::TimeSpan;
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionBrush, CompositionColorBrush, CompositionColorSpace, CompositionDrawingSurface, CompositionEasingFunction, CompositionPropertySet,
    CompositionRoundedRectangleGeometry, CompositionStretch, Compositor, ContainerVisual, ShapeVisual, SpriteVisual,
};
use windows::core::{HSTRING, Interface, Result};

use super::fades::{color, fade};
use super::spring;
use crate::config::{Rgba, Theme};
use crate::layout::RectF;

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { x, y, z: 0.0 }
}

/// How the light of a click fades from its middle to its rim.
const LIGHT: [(f32, f32); 4] = [(0.0, 1.0), (0.35, 0.62), (0.7, 0.18), (1.0, 0.0)];
/// How bright it is over its time.
const SHINE: [(f32, f32); 4] = [(0.0, 0.7), (0.15, 1.0), (0.4, 0.75), (1.0, 0.0)];
/// As many can be seen at once; the next takes the place of the oldest.
const MOST: usize = 4;

/// How much brighter the light of a click is than the one under the pointer, and
/// the most there is of it.
const BRIGHTER: f32 = 3.2;
const BRIGHTEST: f32 = 0.5;

/// The light of a click on glass of this theme: a good deal brighter than the
/// one under the pointer, as it is gone at once.
pub fn light_on(t: &Theme) -> Rgba {
    let c = t.glow();
    c.alpha((f32::from(c.3) / 255.0 * BRIGHTER).min(BRIGHTEST))
}

/// Light that spreads from the point of a click, inside the place that was
/// clicked. Its visuals stay and are used again, so there is nothing to clear
/// away once a light has gone out.
pub struct Blooms {
    /// Where they are in the tree is up to whoever has them.
    pub layer: ContainerVisual,
    compositor: Compositor,
    spots: Vec<Spot>,
    next: usize,
    brush: Option<(Rgba, CompositionBrush)>,
}

struct Spot {
    place: ContainerVisual,
    shape: CompositionRoundedRectangleGeometry,
    light: SpriteVisual,
}

impl Blooms {
    pub fn new(c: &Compositor) -> Result<Blooms> {
        Ok(Blooms { layer: c.CreateContainerVisual()?, compositor: c.clone(), spots: Vec::new(), next: 0, brush: None })
    }

    /// Spreads `light` from `at` inside `r`, whose corners are `radius` round.
    pub fn spread(&mut self, r: RectF, radius: f32, at: (f32, f32), light: Rgba, time: TimeSpan) -> Result<()> {
        let brush = match &self.brush {
            Some((c, b)) if *c == light => b.clone(),
            _ => {
                let b = round_light(&self.compositor, light)?;
                self.brush = Some((light, b.clone()));
                b
            }
        };
        if self.spots.len() < MOST {
            let s = Spot::new(&self.compositor)?;
            self.layer.Children()?.InsertAtTop(&s.place)?;
            self.spots.push(s);
            self.next = self.spots.len() - 1;
        }
        let s = &self.spots[self.next];
        self.next = (self.next + 1) % MOST;
        s.put(r, radius)?;
        let (x, y) = (at.0 - r.x, at.1 - r.y);
        let far = reach((r.w, r.h), (x, y));
        s.light.SetSize(v2(far * 2.0, far * 2.0))?;
        s.light.SetOffset(v3(x - far, y - far))?;
        s.light.SetCenterPoint(v3(far, far))?;
        s.light.SetBrush(&brush)?;
        spring::zoom(&s.light, Some(0.12), 1.0, time)?;
        let a = self.compositor.CreateScalarKeyFrameAnimation()?;
        SHINE.iter().try_for_each(|(t, k)| a.InsertKeyFrame(*t, *k))?;
        a.SetDuration(time)?;
        s.light.StartAnimation(&HSTRING::from("Opacity"), &a)
    }
}

impl Spot {
    fn new(c: &Compositor) -> Result<Spot> {
        let (place, light) = (c.CreateContainerVisual()?, c.CreateSpriteVisual()?);
        let shape = c.CreateRoundedRectangleGeometry()?;
        place.SetClip(&c.CreateGeometricClipWithGeometry(&shape)?)?;
        light.SetOpacity(0.0)?;
        place.Children()?.InsertAtTop(&light)?;
        Ok(Spot { place, shape, light })
    }

    /// Light is to be seen only in `r`, whose corners are `radius` round.
    fn put(&self, r: RectF, radius: f32) -> Result<()> {
        self.place.SetOffset(v3(r.x, r.y))?;
        self.place.SetSize(v2(r.w, r.h))?;
        self.shape.SetSize(v2(r.w, r.h))?;
        let round = radius.min(r.w / 2.0).min(r.h / 2.0);
        self.shape.SetCornerRadius(v2(round, round))
    }
}

/// How bright the light behind an app that was started gets: the accent, this opaque.
const STARTED: f32 = 0.42;

/// That light on glass of this theme. The one under the pointer and those of clicks are
/// white or black, so it can't be taken for one of them.
pub fn started_on(t: &Theme) -> Rgba {
    t.accent.alpha(STARTED)
}

/// The soft warning glow behind an app that calls for attention.
pub fn calling_on(t: &Theme) -> Rgba {
    t.warn().alpha(STARTED)
}

/// How long it takes to come up and to go out again. Out as slowly as the light of the
/// click that may lie over it, or nobody would see one beside the other.
pub fn shines_for() -> (Duration, Duration) {
    let m = spring::motion();
    (m.content_in(), m.bloom())
}

/// Light that comes up behind something and goes out again, once and by itself. Its
/// visuals stay and are used again.
pub struct Shines {
    /// Where they are in the tree is up to whoever has them.
    pub layer: ContainerVisual,
    compositor: Compositor,
    spots: Vec<(String, Spot)>,
    next: usize,
}

impl Shines {
    pub fn new(c: &Compositor) -> Result<Shines> {
        Ok(Shines { layer: c.CreateContainerVisual()?, compositor: c.clone(), spots: Vec::new(), next: 0 })
    }

    /// One behind what is called `key`: in `r`, whose corners are `radius` round. It
    /// comes and goes within these times, `pace` times as long.
    pub fn shine(&mut self, key: &str, place: (RectF, f32), light: Rgba, times: (Duration, Duration), pace: f32) -> Result<()> {
        self.pulse(key, place, light, times, 1, pace)
    }

    /// The same, pulsing softly `beats` times and ending back at zero opacity.
    pub fn pulse(&mut self, key: &str, (r, radius): (RectF, f32), light: Rgba, (comes, goes): (Duration, Duration), beats: u8, pace: f32) -> Result<()> {
        if beats == 0 || (comes + goes).is_zero() {
            return Ok(());
        }
        let slot = match self.spots.iter().position(|(name, _)| name == key) {
            Some(i) => i,
            None if self.spots.len() < MOST => {
                let s = Spot::new(&self.compositor)?;
                self.layer.Children()?.InsertAtTop(&s.place)?;
                self.spots.push((String::new(), s));
                self.spots.len() - 1
            }
            None => {
                let i = self.next;
                self.next = (self.next + 1) % MOST;
                i
            }
        };
        let (name, s) = &mut self.spots[slot];
        *name = key.into();
        s.put(r, radius)?;
        s.light.SetOffset(v3(0.0, 0.0))?;
        s.light.SetSize(v2(r.w, r.h))?;
        s.light.SetBrush(&self.compositor.CreateColorBrushWithColor(color(light))?)?;
        let c = &self.compositor;
        let a = c.CreateScalarKeyFrameAnimation()?;
        let soft = c.CreateCubicBezierEasingFunction(v2(0.4, 0.0), v2(0.2, 1.0))?;
        let peak = comes.as_secs_f32() / (comes + goes).as_secs_f32().max(0.001);
        a.InsertKeyFrame(0.0, 0.0)?;
        a.InsertKeyFrameWithEasingFunction(peak, 1.0, &soft)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &soft)?;
        a.SetDuration(spring::span(comes + goes, pace))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Count)?;
        a.SetIterationCount(i32::from(beats))?;
        s.light.StartAnimation(&HSTRING::from("Opacity"), &a)
    }

    /// The one behind `key` goes out within `time`, wherever it is.
    pub fn dim(&mut self, key: &str, time: Duration, pace: f32) -> Result<()> {
        for (name, s) in self.spots.iter_mut().filter(|(name, _)| name == key) {
            name.clear();
            s.light.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, None, 0.0, time.as_secs_f32() * 1000.0 * pace, 0.0)?)?;
        }
        Ok(())
    }
}

/// How far the light goes from `at` in a place of `size`: over its furthest corner.
fn reach((w, h): (f32, f32), (x, y): (f32, f32)) -> f32 {
    x.max(w - x).hypot(y.max(h - y)) * 1.35
}

/// How the light on the edge of the screen comes and goes over its time.
const TOUCHED: [(f32, f32); 3] = [(0.0, 0.0), (0.16, 1.0), (1.0, 0.0)];

/// Light where the pointer touches the edge of the screen: `size` large around
/// the point `middle`, it is there at once and goes out within `time`.
pub fn touch(c: &Compositor, size: (f32, f32), middle: (f32, f32), light: Rgba, time: TimeSpan) -> Result<SpriteVisual> {
    let v = c.CreateSpriteVisual()?;
    v.SetSize(v2(size.0, size.1))?;
    v.SetOffset(v3(middle.0 - size.0 / 2.0, middle.1 - size.1 / 2.0))?;
    v.SetCenterPoint(v3(size.0 / 2.0, size.1 / 2.0))?;
    v.SetBrush(&round_light(c, light)?)?;
    v.SetOpacity(0.0)?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    TOUCHED.iter().try_for_each(|(t, k)| a.InsertKeyFrame(*t, *k))?;
    a.SetDuration(time)?;
    v.StartAnimation(&HSTRING::from("Opacity"), &a)?;
    spring::zoom(&v, Some(0.35), 1.0, time)?;
    Ok(v)
}

fn round_light(c: &Compositor, col: Rgba) -> Result<CompositionBrush> {
    let b = c.CreateRadialGradientBrush()?;
    for (at, k) in LIGHT {
        let faint = Rgba(col.0, col.1, col.2, (col.3 as f32 * k).round() as u8);
        b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, color(faint))?)?;
    }
    b.cast()
}

/// How many bars there are, and what each is called in their property set.
pub const BARS: usize = 5;
const NAMES: [&str; BARS] = ["a", "b", "c", "d", "e"];
/// How long each takes to go up and down while nobody listens to the music (ms).
const ALONE_MS: [i64; BARS] = [820, 640, 960, 720, 880];
/// How low they go then (0 to 1).
const ALONE_LOW: f32 = 0.18;
/// How they stand while nothing may move.
const RESTING: [f32; BARS] = [0.34, 0.72, 1.0, 0.56, 0.4];
/// A new height is there after this long: about as long as until the next one.
const HEARD: Duration = Duration::from_millis(60);

/// What the bars do.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Doing {
    Nothing,
    /// They look alive, by themselves.
    Alone,
    /// They stand as high as the music is loud.
    Heard,
    /// The music was paused: a row of dots.
    Rest,
}

/// What the bars are to do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bars {
    /// They move by themselves.
    Alone,
    /// They wait for the next levels (`Wave::heard`).
    Heard,
    /// They sink to dots.
    Rest,
}

/// How long they take to sink.
const TO_REST: Duration = Duration::from_millis(250);

/// How long the music bars take to glide from one song's colour to the next:
/// derived from `Motion` (~210 ms at normal speed, zero when reduced).
pub fn colour_time(m: smooth_motion::Motion) -> Duration {
    m.bloom() / 2
}

/// Bars that dance to the music.
pub struct Wave {
    pub visual: ShapeVisual,
    heights: CompositionPropertySet,
    brush: CompositionColorBrush,
    size: (f32, f32),
    colour: Option<Rgba>,
    doing: Doing,
}

/// How wide a bar is and where each starts, for all of them `w` wide: on whole
/// pixels and as far from each other, or some would look thicker than others.
pub fn bars_in(w: f32) -> (f32, [f32; BARS]) {
    let step = (w / BARS as f32).round().max(3.0);
    let bar = (step * 0.62).round().max(2.0);
    let first = ((w - step * BARS as f32 + step - bar) / 2.0).round().max(0.0);
    (bar, std::array::from_fn(|i| first + i as f32 * step))
}

/// How high a bar stands at `level` (0 to 1): never lower than it is wide, so
/// that silence is a row of dots.
#[cfg(test)]
pub fn bar_height(level: f32, bar_w: f32, h: f32) -> f32 {
    bar_w + (h - bar_w) * level.clamp(0.0, 1.0)
}

impl Wave {
    /// Bars that fill `size` when all of them are at their loudest.
    #[cfg(test)]
    pub fn new(c: &Compositor, size: (f32, f32)) -> Result<Wave> {
        Self::with_brush(c, size, None)
    }

    /// The same, optionally adopting the brush and colour from a retiring `Wave`
    /// so song changes continue smoothly from the colour currently on screen.
    pub fn with_brush(c: &Compositor, size: (f32, f32), from: Option<(CompositionColorBrush, Option<Rgba>)>) -> Result<Wave> {
        let (w, h) = size;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(v2(w, h))?;
        let heights = c.CreatePropertySet()?;
        let (brush, colour) = match from {
            Some((b, col)) => (b, col),
            None => (c.CreateColorBrush()?, None),
        };
        let (bar, at) = bars_in(w);
        for (name, x) in NAMES.iter().zip(at) {
            heights.InsertScalar(&HSTRING::from(*name), 0.0)?;
            let geo = c.CreateRoundedRectangleGeometry()?;
            geo.SetCornerRadius(v2(bar / 2.0, bar / 2.0))?;
            // As in `bar_height`.
            let tall = format!("({bar} + {} * p.{name})", h - bar);
            for (what, formula) in [("Size", format!("Vector2({bar}, {tall})")), ("Offset", format!("Vector2({x}, ({h} - {tall}) / 2)"))] {
                let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
                e.SetReferenceParameter(&HSTRING::from("p"), &heights)?;
                geo.StartAnimation(&HSTRING::from(what), &e)?;
            }
            let s = c.CreateSpriteShapeWithGeometry(&geo)?;
            s.SetFillBrush(&brush)?;
            visual.Shapes()?.Append(&s)?;
        }
        Ok(Wave { visual, heights, brush, size, colour, doing: Doing::Nothing })
    }

    /// Its single brush and last requested colour, to hand over across a page turn.
    pub fn handoff(&self) -> (CompositionColorBrush, Option<Rgba>) {
        (self.brush.clone(), self.colour)
    }

    #[cfg(test)]
    pub(super) fn brush(&self) -> &CompositionColorBrush {
        &self.brush
    }

    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// Glides the shared brush to `to` over ~200 ms, or sets it immediately on
    /// first appearance / reduced motion. Consecutive calls continue from the
    /// live animated colour on screen.
    pub fn colour(&mut self, to: Rgba, pace: f32) -> Result<()> {
        if self.colour == Some(to) {
            return Ok(());
        }
        let had = self.colour.replace(to);
        let c = self.visual.Compositor()?;
        let prop = HSTRING::from("Color");
        let time = colour_time(spring::motion());
        if had.is_none() || time.is_zero() {
            self.brush.SetColor(color(to))?;
            let a = c.CreateColorKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, color(to))?;
            a.InsertKeyFrame(1.0, color(to))?;
            a.SetDuration(spring::AT_ONCE)?;
            return self.brush.StartAnimation(&prop, &a);
        }
        let a = c.CreateColorKeyFrameAnimation()?;
        a.SetInterpolationColorSpace(CompositionColorSpace::Rgb)?;
        let soft = c.CreateCubicBezierEasingFunction(v2(0.4, 0.0), v2(0.2, 1.0))?;
        // No 0.0 keyframe so back-to-back song changes continue from the colour seen now.
        a.InsertKeyFrameWithEasingFunction(1.0, color(to), &soft)?;
        a.SetDuration(spring::span(time, pace))?;
        self.brush.StartAnimation(&prop, &a)
    }

    /// They move by themselves, or stand still where nothing may move.
    pub fn alone(&mut self) -> Result<()> {
        if self.doing == Doing::Alone {
            return Ok(());
        }
        let c = self.heights.Compositor()?;
        for (i, name) in NAMES.iter().enumerate() {
            let name = HSTRING::from(*name);
            if spring::still() {
                self.heights.StartAnimation(&name, &spring::at_once1(&c, RESTING[i])?)?;
                continue;
            }
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, ALONE_LOW)?;
            a.InsertKeyFrame(0.5, 1.0)?;
            a.InsertKeyFrame(1.0, ALONE_LOW)?;
            a.SetDuration(TimeSpan { duration: ALONE_MS[i] * 10_000 })?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            self.heights.StartAnimation(&name, &a)?;
        }
        self.doing = Doing::Alone;
        Ok(())
    }

    /// The music is this loud now (0 to 1 for each bar). Silence from the start
    /// changes nothing: there may be nothing to listen to at all, as with a
    /// player that has the sound card for itself.
    pub fn heard(&mut self, levels: &[f32; BARS]) -> Result<()> {
        if self.doing != Doing::Heard && levels.iter().all(|v| *v <= 0.0) {
            return Ok(());
        }
        let c = self.heights.Compositor()?;
        let linear: CompositionEasingFunction = c.CreateLinearEasingFunction()?.cast()?;
        for (name, v) in NAMES.iter().zip(levels) {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, v.clamp(0.0, 1.0), &linear)?;
            a.SetDuration(spring::span(HEARD, 1.0))?;
            self.heights.StartAnimation(&HSTRING::from(*name), &a)?;
        }
        self.doing = Doing::Heard;
        Ok(())
    }

    pub fn rests(&self) -> bool {
        self.doing == Doing::Rest
    }

    /// The music pauses: they sink to dots, where they are at first too.
    pub fn rest(&mut self) -> Result<()> {
        let was = std::mem::replace(&mut self.doing, Doing::Rest);
        if matches!(was, Doing::Rest | Doing::Nothing) {
            return Ok(());
        }
        let c = self.heights.Compositor()?;
        let linear: CompositionEasingFunction = c.CreateLinearEasingFunction()?.cast()?;
        for name in NAMES {
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &linear)?;
            a.SetDuration(if spring::still() { spring::AT_ONCE } else { spring::span(TO_REST, 1.0) })?;
            self.heights.StartAnimation(&HSTRING::from(name), &a)?;
        }
        Ok(())
    }

    /// Nothing of it runs any more.
    pub fn stop(&mut self) -> Result<()> {
        self.doing = Doing::Nothing;
        NAMES.iter().try_for_each(|n| self.heights.StopAnimation(&HSTRING::from(*n)))
    }
}

/// The soft edge lies before the text, so its first letter is whole at rest (DIP).
pub const SOFT: f32 = 8.0;
/// Between the end of the text and its start coming round again (DIP).
const GAP: f32 = 36.0;
/// How long it rests at its start, and how far it goes each second (DIP).
const REST_S: f32 = 3.0;
const SPEED: f32 = 32.0;
/// From here on (0 to 1) it gets softer towards its end.
const SOFT_END: f32 = 0.9;
/// Longer than this it isn't drawn: no picture may be wider than 16384 pixels.
const LONGEST: f32 = 3000.0;

/// How a text `wide` DIP wide passes through a place `room` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lap {
    /// From one start of the text to the next.
    pub one: f32,
    /// The place, with the soft edge before the text.
    pub view: f32,
    /// It reads right to left, and goes the other way.
    pub rtl: bool,
}

impl Lap {
    pub fn new(wide: f32, room: f32, rtl: bool) -> Lap {
        Lap { one: wide.min(LONGEST).ceil() + GAP, view: room + SOFT, rtl }
    }

    /// How wide the picture of the text is: it stands there twice, so that its
    /// start can follow its end.
    pub fn picture(&self) -> f32 {
        self.one + self.view
    }

    /// Where the text stands on it, each time `one` less `GAP` wide.
    pub fn texts(&self) -> [f32; 2] {
        if self.rtl { [self.view - SOFT - self.one + GAP, self.view - SOFT + GAP] } else { [SOFT, SOFT + self.one] }
    }

    /// Where the picture lies at rest and at the end of a lap, which looks the same.
    pub fn way(&self) -> (f32, f32) {
        if self.rtl { (-self.one, 0.0) } else { (0.0, -self.one) }
    }

    /// How much of it shows along the place: soft at both ends.
    pub fn mask(&self) -> [(f32, f32); 4] {
        let soft = SOFT / self.view.max(SOFT * 2.0);
        let stops = [(0.0, 0.0), (soft, 1.0), (SOFT_END, 1.0), (1.0, 0.0)];
        if self.rtl {
            let [a, b, c, d] = stops.map(|(at, k)| (1.0 - at, k));
            [d, c, b, a]
        } else {
            stops
        }
    }

    /// One lap with its rest: how long, and which part of it is the rest.
    pub fn time(&self) -> (Duration, f32) {
        let go = self.one / SPEED;
        (Duration::from_secs_f32(REST_S + go), REST_S / (REST_S + go))
    }
}

/// A line of text passing by. The picture of the text is drawn once; after
/// that the compositor alone moves it.
pub struct Marquee {
    pub visual: SpriteVisual,
}

impl Marquee {
    /// `picture`: the text as `lap` has it, at `scale`. `r`: the place, where
    /// the text itself starts.
    pub fn new(c: &Compositor, picture: &CompositionDrawingSurface, lap: Lap, r: RectF, scale: f32) -> Result<Marquee> {
        let text = c.CreateSurfaceBrushWithSurface(picture)?;
        text.SetStretch(CompositionStretch::None)?;
        text.SetHorizontalAlignmentRatio(0.0)?;
        text.SetVerticalAlignmentRatio(0.0)?;
        let soft = c.CreateLinearGradientBrush()?;
        soft.SetStartPoint(v2(0.0, 0.0))?;
        soft.SetEndPoint(v2(1.0, 0.0))?;
        for (at, k) in lap.mask() {
            soft.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, color(Rgba(0xFF, 0xFF, 0xFF, (k * 255.0) as u8)))?)?;
        }
        let through = c.CreateMaskBrush()?;
        through.SetSource(&text)?;
        through.SetMask(&soft)?;
        let visual = c.CreateSpriteVisual()?;
        visual.SetSize(v2((lap.view * scale).round(), r.h))?;
        let before = if lap.rtl { 0.0 } else { SOFT * scale };
        visual.SetOffset(v3((r.x - before).round(), r.y.round()))?;
        visual.SetBrush(&through)?;
        // Rests, passes by, rests again.
        let (start, end) = lap.way();
        let (time, rest) = lap.time();
        let linear: CompositionEasingFunction = c.CreateLinearEasingFunction()?.cast()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, (start * scale).round())?;
        a.InsertKeyFrame(rest, (start * scale).round())?;
        a.InsertKeyFrameWithEasingFunction(1.0, (end * scale).round(), &linear)?;
        a.SetDuration(spring::span(time, 1.0))?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        text.StartAnimation(&HSTRING::from("Offset.X"), &a)?;
        Ok(Marquee { visual })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_light_of_a_click_reaches_every_corner() {
        for at in [(0.0, 0.0), (50.0, 10.0), (100.0, 40.0), (99.0, 1.0)] {
            let far = reach((100.0, 40.0), at);
            for (x, y) in [(0.0f32, 0.0f32), (100.0, 0.0), (0.0, 40.0), (100.0, 40.0)] {
                // Its rim is dark: what is to be seen of it goes over the corner.
                assert!((x - at.0).hypot(y - at.1) < far * 0.75, "{at:?}");
            }
        }
    }

    /// With Windows' own compositor, in no window.
    #[test]
    fn the_lights_behind_started_apps_are_used_again_and_go_out_by_name() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let mut all = Shines::new(&dev.compositor).unwrap();
        let r = RectF { x: 10.0, y: 4.0, w: 38.0, h: 34.0 };
        let times = (Duration::from_millis(150), Duration::from_millis(420));
        for i in 0..3 * MOST {
            all.shine(&i.to_string(), (r, 11.0), Rgba(1, 2, 3, 100), times, 1.0).unwrap();
        }
        assert_eq!(all.layer.Children().unwrap().Count().unwrap() as usize, MOST, "however often something is started");
        let last = (3 * MOST - 1).to_string();
        all.dim(&last, Duration::from_millis(80), 1.0).unwrap();
        all.dim("nobody", Duration::from_millis(80), 1.0).unwrap();
        assert_eq!(all.spots.iter().filter(|(name, _)| name.is_empty()).count(), 1);
    }

    #[test]
    fn the_light_behind_a_started_app_is_of_another_colour_than_that_under_the_pointer() {
        for name in ["glass", "light", "mono", "black"] {
            let t = crate::config::parse(&format!("theme = \"{name}\"")).unwrap().active_theme().clone();
            let (light, under, warn) = (started_on(&t), t.glow(), calling_on(&t));
            assert_eq!((light.0, light.1, light.2), (t.accent.0, t.accent.1, t.accent.2));
            assert_eq!((warn.0, warn.1, warn.2), (t.warn().0, t.warn().1, t.warn().2));
            assert!(light.3 > 2 * under.3 && warn.3 == light.3, "{name}: and stronger");
        }
    }

    #[test]
    fn a_pulse_repeats_a_fixed_number_of_times_and_reuses_its_own_spot() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let mut all = Shines::new(&dev.compositor).unwrap();
        let r = RectF { x: 10.0, y: 4.0, w: 38.0, h: 34.0 };
        let times = (Duration::from_millis(150), Duration::from_millis(420));
        all.pulse("call", (r, 11.0), Rgba(250, 190, 36, 100), times, 0, 1.0).unwrap();
        assert_eq!(all.layer.Children().unwrap().Count().unwrap(), 0, "zero beats creates nothing");
        all.pulse("call", (r, 11.0), Rgba(250, 190, 36, 100), times, 2, 1.0).unwrap();
        all.pulse("call", (r, 11.0), Rgba(250, 190, 36, 100), times, 1, 1.0).unwrap();
        assert_eq!(all.layer.Children().unwrap().Count().unwrap(), 1, "same key reuses its spot");
        all.dim("call", Duration::from_millis(80), 1.0).unwrap();
    }

    #[test]
    fn the_bars_stand_apart_on_whole_pixels_inside_their_place() {
        for w in 14..60 {
            let w = w as f32;
            let (bar, at) = bars_in(w);
            assert!(at.iter().all(|x| *x == x.round()) && bar == bar.round());
            for pair in at.windows(2) {
                assert!(pair[0] + bar < pair[1], "{w}: room between them");
                assert_eq!(pair[1] - pair[0], at[1] - at[0], "{w}: the same everywhere");
            }
            assert!(at[0] >= 0.0 && at[BARS - 1] + bar <= w + 0.5, "{w}: {at:?}");
        }
    }

    #[test]
    fn a_silent_bar_is_a_dot_and_a_loud_one_fills_its_place() {
        assert_eq!(bar_height(0.0, 3.0, 20.0), 3.0);
        assert_eq!(bar_height(1.0, 3.0, 20.0), 20.0);
        assert_eq!((bar_height(-1.0, 3.0, 20.0), bar_height(7.0, 3.0, 20.0)), (3.0, 20.0));
    }

    #[test]
    fn wave_colour_time_follows_motion_and_is_zero_when_reduced() {
        use smooth_motion::{Motion, Speed, Style};
        let normal = colour_time(Motion::default());
        assert!(normal.abs_diff(Duration::from_millis(210)) <= Duration::from_millis(1), "{normal:?}");
        assert_eq!(colour_time(Motion { style: Style::Calm, ..Default::default() }), normal);
        assert!(colour_time(Motion { speed: Speed::Relaxed, ..Default::default() }) > normal);
        assert!(colour_time(Motion { speed: Speed::Snappy, ..Default::default() }) < normal);
        assert!(colour_time(Motion { reduced: true, ..Default::default() }).is_zero());
    }

    #[test]
    fn wave_keeps_one_brush_across_song_changes_and_rapid_skips() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let mut w = Wave::new(&dev.compositor, (20.0, 14.0)).unwrap();
        let first_brush = w.brush().clone();
        w.colour(Rgba(220, 40, 60, 255), 1.0).unwrap();
        assert_eq!(w.brush().Color().unwrap(), color(Rgba(220, 40, 60, 255)));
        // Back-to-back song changes keep the same brush and animate smoothly without replacing it.
        w.colour(Rgba(40, 140, 240, 255), 1.0).unwrap();
        w.colour(Rgba(50, 200, 120, 255), 1.0).unwrap();
        assert!(w.brush() == &first_brush, "same CompositionColorBrush is kept");
        // Handing off to the next page's wave keeps the very same brush too.
        let mut next = Wave::with_brush(&dev.compositor, (20.0, 14.0), Some(w.handoff())).unwrap();
        assert!(next.brush() == &first_brush);
        next.colour(Rgba(240, 180, 30, 255), 1.0).unwrap();
        assert!(next.brush() == &first_brush);
    }

    #[test]
    fn a_text_ends_its_lap_where_it_started() {
        for rtl in [false, true] {
            let lap = Lap::new(300.4, 180.0, rtl);
            let (start, end) = lap.way();
            // What the place shows of the text, at rest and at the end of the lap.
            let seen = |by: f32| lap.texts().map(|x| x + by).into_iter().filter(|x| *x < lap.view && x + lap.one - GAP > 0.0).collect::<Vec<_>>();
            assert_eq!(seen(start), seen(end), "rtl {rtl}: no jump");
            assert_eq!(seen(start).len(), 1, "and only one of the two");
            assert!((start - end).abs() == lap.one);
            // Nothing of the picture's end is ever seen.
            assert!(start.min(end) + lap.picture() >= lap.view - 0.01);
        }
        // It starts right after the soft edge, or ends right before it.
        assert_eq!(Lap::new(300.0, 180.0, false).texts()[0], SOFT);
        let rtl = Lap::new(300.0, 180.0, true);
        assert_eq!(rtl.texts()[1] + 300.0 + rtl.way().0, rtl.view - SOFT);
    }

    #[test]
    fn it_is_whole_where_it_rests_and_soft_at_both_ends() {
        let lap = Lap::new(300.0, 192.0, false);
        let [first, whole, still, last] = lap.mask();
        assert_eq!((first, last), ((0.0, 0.0), (1.0, 0.0)));
        assert_eq!(whole, (SOFT / 200.0, 1.0), "whole from the first letter on");
        assert_eq!(still.1, 1.0);
        let back = Lap { rtl: true, ..lap }.mask();
        assert!(back.windows(2).all(|p| p[0].0 <= p[1].0), "in their order: {back:?}");
        assert_eq!(back[2], (1.0 - SOFT / 200.0, 1.0));
    }

    #[test]
    fn a_longer_title_takes_longer_but_goes_no_faster_and_never_gets_too_wide_to_draw() {
        let (short, long) = (Lap::new(200.0, 180.0, false), Lap::new(900.0, 180.0, false));
        let speed = |l: Lap| l.one / (l.time().0.as_secs_f32() * (1.0 - l.time().1));
        assert!((speed(short) - speed(long)).abs() < 0.1 && long.time().0 > short.time().0);
        assert!((short.time().0.as_secs_f32() * short.time().1 - REST_S).abs() < 0.01);
        assert!(Lap::new(1e6, 600.0, false).picture() * 4.0 < 16384.0);
    }
}
