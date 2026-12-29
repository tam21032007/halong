//! Icons that give way under a click, hop while their app starts, dip when its
//! window goes down to them, and glide to their new place when others come or go.
//! The one that moves gets a picture of its own above the glass, and the
//! compositor does the rest: whoever shows it leaves it out of its own drawing.
//! On islands all icons live here for good, so that they can grow under the pointer
//! as well (`lens.rs`); on one long dock they go back into the drawing once they
//! stand still again.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! ```text
//! layer (ContainerVisual, in the frame of its parent)
//! └── slider (ContainerVisual: how far the icon still is from its place)
//!     └── holder (ContainerVisual: its place, and how much it has grown)
//!         └── picture (SpriteVisual: squashed, stretched, off the ground)
//! ```
//!
//! Everything is in physical pixels. A slider that comes lies above those that are there,
//! but for the one that is held: that is above all others until it is let go of.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::{CompositionDrawingSurface, CompositionEasingFunction, CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual, SpriteVisual};
use windows::core::{HSTRING, Interface, Result};

use super::lens::Lens;
use super::fades::fade;
use super::shoulder::Edge;
use super::spring::{self, Move, Track, at_once3};
use crate::layout::RectF;

/// What happens to an icon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Poke {
    /// The button is down on it, and stays down.
    Down,
    /// Let go again.
    Up,
    /// Off the ground and back, this high (DIP).
    Hop(f32),
    /// What it stands for went away, down to it.
    Dip,
}

/// How far a hop goes when something opens, and when it only comes to the
/// front (DIP).
pub const LEAP: f32 = 15.0;
pub const STEP: f32 = 6.0;
/// How far an icon sinks for `Poke::Dip` (DIP), and how small it gets for
/// `Poke::Down`.
const SINK: f32 = 7.0;
const SQUEEZED: f32 = 0.8;
/// Smooth's icons, which all of these were tried out with, are this large (DIP).
const ICON: f32 = 28.0;
/// The way of a hop: at which part of its time, how high it is (1: as high as it goes),
/// and whether it rises to there or falls. Before the first of these it is where it is
/// when the hop begins: on the ground.
const HOP: [(f32, f32, bool); 5] = [(0.08, 0.0, false), (0.36, 1.0, true), (0.64, 0.0, false), (0.80, 0.16, true), (1.0, 0.0, false)];
/// How it rises and falls (the two points of a cubic curve).
const RISE: [(f32, f32); 2] = [(0.2, 0.75), (0.45, 1.0)];
const FALL: [(f32, f32); 2] = [(0.55, 0.0), (0.8, 0.25)];
/// At its most an icon off the ground is this much longer than it is.
pub const STRETCHED: f32 = 1.07;
/// A new icon starts this small, one that goes ends this small.
const POP_FROM: f32 = 0.35;
const POP_TO: f32 = 0.4;

struct Icon {
    slider: ContainerVisual,
    slide: Track,
    holder: ContainerVisual,
    picture: SpriteVisual,
    brush: CompositionSurfaceBrush,
    /// The edge of the screen it stands on. One without turns round its middle.
    ground: Option<Edge>,
    size: Vector2,
}

pub struct Hopper {
    compositor: Compositor,
    layer: ContainerVisual,
    icons: HashMap<String, Icon>,
    /// The one that hangs on the pointer.
    held: Option<String>,
    pace: f32,
}

impl Hopper {
    /// Its icons lie on `parent`, over what that has already.
    pub fn new(compositor: &Compositor, parent: &ContainerVisual) -> Result<Hopper> {
        let layer = compositor.CreateContainerVisual()?;
        parent.Children()?.InsertAtTop(&layer)?;
        Ok(Hopper { compositor: compositor.clone(), layer, icons: HashMap::new(), held: None, pace: 1.0 })
    }

    /// Its movements take `pace` times as long (1 is the usual).
    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace;
    }

    /// Shows the icon `key` with `picture`, stretched over `r` (from the parent's
    /// corner), standing on `ground`. One that is there already goes on moving.
    pub fn show(&mut self, key: &str, picture: &CompositionDrawingSurface, r: RectF, ground: Option<Edge>) -> Result<()> {
        if !self.icons.contains_key(key) {
            let c = &self.compositor;
            let (slider, holder, sprite) = (c.CreateContainerVisual()?, c.CreateContainerVisual()?, c.CreateSpriteVisual()?);
            let brush = c.CreateSurfaceBrush()?;
            brush.SetStretch(CompositionStretch::Fill)?;
            sprite.SetBrush(&brush)?;
            holder.Children()?.InsertAtTop(&sprite)?;
            slider.Children()?.InsertAtTop(&holder)?;
            let all = self.layer.Children()?;
            match self.held.as_ref().and_then(|k| self.icons.get(k)) {
                Some(held) => all.InsertBelow(&slider, &held.slider)?,
                None => all.InsertAtTop(&slider)?,
            }
            self.icons.insert(key.to_string(), Icon { slider, slide: Track::new(HERE), holder, picture: sprite, brush, ground, size: HERE });
        }
        let Some(i) = self.icons.get_mut(key) else { return Ok(()) };
        i.ground = ground;
        i.size = Vector2 { x: r.w, y: r.h };
        i.brush.SetSurface(picture)?;
        i.holder.SetOffset(Vector3 { x: r.x, y: r.y, z: 0.0 })?;
        i.holder.SetSize(i.size)?;
        i.picture.SetSize(i.size)?;
        let (x, y) = ground.map_or((r.w / 2.0, r.h / 2.0), |edge| stands_at(edge, r.w, r.h));
        i.picture.SetCenterPoint(Vector3 { x, y, z: 0.0 })
    }

    /// The icon `key` grows as the pointer comes near, away from the edge it stands
    /// on: that is `base` px down in its picture. `reach`: from how far off (px).
    pub fn magnify(&mut self, key: &str, lens: &Lens, base: f32, reach: f32) -> Result<()> {
        let Some(i) = self.icons.get(key) else { return Ok(()) };
        i.holder.SetCenterPoint(Vector3 { x: i.size.x / 2.0, y: base, z: 0.0 })?;
        lens.attach(&i.holder, reach)
    }

    /// The place of icon `key` has moved: it is still `by` px from it, and glides
    /// there. It takes this long.
    pub fn slide(&mut self, key: &str, by: Vector2) -> Result<Duration> {
        let on = spring::spring(Move::Follow, self.pace);
        let Some(i) = self.icons.get_mut(key) else { return Ok(Duration::ZERO) };
        let now = Instant::now();
        i.slide.shift(by, now);
        i.slide.go3(&i.slider, "Offset", HERE, on, now)?;
        Ok(over(on))
    }

    /// Whether the icon `key` is here.
    pub fn has(&self, key: &str) -> bool {
        self.icons.contains_key(key)
    }

    /// The icon `key` lies above all others from now on, until `let_go`.
    fn hold(&mut self, key: &str) -> Result<()> {
        let Some(i) = self.icons.get(key).filter(|_| self.held.as_deref() != Some(key)) else { return Ok(()) };
        let all = self.layer.Children()?;
        all.Remove(&i.slider)?;
        if let Err(e) = all.InsertAtTop(&i.slider) {
            // On no tree nothing of it would ever be seen: whoever shows it makes a new one.
            self.icons.remove(key);
            return Err(e);
        }
        self.held = Some(key.to_string());
        Ok(())
    }

    /// None is held any more. It stays where it lies: they only meet on the pointer.
    pub fn let_go(&mut self) {
        self.held = None;
    }

    /// The icon `key` is held `by` px from its place, and goes nowhere by itself.
    pub fn hang(&mut self, key: &str, by: Vector2) -> Result<()> {
        self.hold(key)?;
        let Some(i) = self.icons.get_mut(key) else { return Ok(()) };
        i.slide.put(by);
        i.slider.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.compositor, Vector3 { x: by.x, y: by.y, z: 0.0 })?)
    }

    /// The icon `key` is new: it pops up where it is shown.
    pub fn pop(&mut self, key: &str) -> Result<Duration> {
        let Some(i) = self.icons.get(key).filter(|_| !spring::still()) else { return Ok(Duration::ZERO) };
        let on = spring::spring(Move::Bounce, self.pace);
        i.slider.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, Some(0.0), 1.0, ms(spring::motion().content_in(), self.pace), 0.0)?)?;
        i.picture.SetScale(Vector3 { x: POP_FROM, y: POP_FROM, z: 1.0 })?;
        spring::scale(&i.picture, 1.0, on)?;
        Ok(over(on))
    }

    /// The icon `key` goes for good: after this long nothing of it is seen.
    pub fn leave(&mut self, key: &str) -> Result<Duration> {
        let Some(i) = self.icons.get(key) else { return Ok(Duration::ZERO) };
        let time = spring::motion().popover();
        i.slider.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.compositor, None, 0.0, ms(time, self.pace), 0.0)?)?;
        spring::zoom(&i.picture, None, POP_TO, spring::span(time, self.pace))?;
        Ok(time.mul_f32(self.pace))
    }

    /// The icon `key` turns until it lies at `angle` (degrees).
    pub fn turn(&mut self, key: &str, angle: f32) -> Result<Duration> {
        let Some(i) = self.icons.get(key) else { return Ok(Duration::ZERO) };
        let on = spring::spring(Move::Grow, self.pace);
        spring::send1(&i.picture, "RotationAngleInDegrees", angle, on)?;
        Ok(over(on))
    }

    /// Lets the icon feel `what`, and says how long it takes until it stands
    /// still again; nothing for one that isn't shown. `high`: how far a hop goes
    /// (px), which can be less than it is meant to where there is no room.
    pub fn poke(&self, key: &str, what: Poke, high: f32) -> Result<Duration> {
        let Some((i, ground)) = self.icons.get(key).and_then(|i| Some((i, i.ground?))) else { return Ok(Duration::ZERO) };
        if spring::still() {
            return Ok(Duration::ZERO);
        }
        let bounce = spring::spring(Move::Bounce, self.pace);
        let k = i.size.y.max(1.0) / ICON;
        match what {
            Poke::Down => {
                let quick = spring::spring(Move::Feedback, self.pace);
                spring::scale(&i.picture, SQUEEZED, quick)?;
                Ok(over(quick))
            }
            Poke::Hop(meant) if !hop_time(meant).is_zero() => {
                let time = hop_time(meant).mul_f32(self.pace);
                self.hop(i, ground, high.max(0.0), time)?;
                Ok(time)
            }
            // Those who like it calm see it let go, no more.
            Poke::Up | Poke::Hop(_) => {
                spring::scale(&i.picture, 1.0, bounce)?;
                Ok(over(bounce))
            }
            Poke::Dip => {
                let (name, away, _, _) = axes(ground);
                spring::push1(&i.picture, name, 0.0, -away * SINK * k * bounce.omega * 1.7, bounce)?;
                spring::scale(&i.picture, 1.0, bounce)?;
                Ok(over(bounce))
            }
        }
    }

    /// Leaves the ground and lands again, `up` px high, squashed a little on
    /// both occasions.
    fn hop(&self, i: &Icon, ground: Edge, up: f32, time: Duration) -> Result<()> {
        let c = &self.compositor;
        let curve = |[a, b]: [(f32, f32); 2]| -> Result<CompositionEasingFunction> { c.CreateCubicBezierEasingFunction(Vector2 { x: a.0, y: a.1 }, Vector2 { x: b.0, y: b.1 })?.cast() };
        let (rise, fall) = (curve(RISE)?, curve(FALL)?);
        let through = |name: &str, keys: [(f32, f32, &CompositionEasingFunction); 5]| -> Result<()> {
            let a = c.CreateScalarKeyFrameAnimation()?;
            for (t, x, on) in keys {
                a.InsertKeyFrameWithEasingFunction(t, x, on)?;
            }
            a.SetDuration(spring::span(time, 1.0))?;
            i.picture.StartAnimation(&HSTRING::from(name), &a)
        };
        let (offset, away, across, along) = axes(ground);
        let up = away * up;
        through(offset, HOP.map(|(t, high, rises)| (t, up * high, if rises { &rise } else { &fall })))?;
        through(across, [(0.08, 1.08, &fall), (0.24, 0.95, &rise), (0.60, 0.98, &fall), (0.70, 1.10, &rise), (1.0, 1.0, &rise)])?;
        through(along, [(0.08, 0.88, &fall), (0.24, STRETCHED, &rise), (0.60, 1.02, &fall), (0.70, 0.88, &rise), (1.0, 1.0, &rise)])
    }

    /// The icon `key` is drawn elsewhere again.
    pub fn clear(&mut self, key: &str) -> Result<()> {
        self.held.take_if(|k| k == key);
        match self.icons.remove(key) {
            Some(i) => self.layer.Children()?.Remove(&i.slider),
            None => Ok(()),
        }
    }

}

const HERE: Vector2 = Vector2 { x: 0.0, y: 0.0 };

/// When a spring has as good as arrived.
fn over(s: smooth_motion::Spring) -> Duration {
    Duration::from_secs_f32(s.settle(0.01))
}

fn ms(t: Duration, pace: f32) -> f32 {
    t.as_secs_f32() * 1000.0 * pace
}

/// The point of an icon that stays where it is while it is squashed: where it
/// touches the edge of the screen.
fn stands_at(edge: Edge, w: f32, h: f32) -> (f32, f32) {
    match edge {
        Edge::Bottom => (w / 2.0, h),
        Edge::Top => (w / 2.0, 0.0),
        Edge::Left => (0.0, h / 2.0),
        Edge::Right => (w, h / 2.0),
    }
}

/// Which number takes an icon off the ground, which way (1 or -1), and the
/// sides that get wider and lower as it lands.
fn axes(edge: Edge) -> (&'static str, f32, &'static str, &'static str) {
    match edge {
        Edge::Bottom => ("Offset.Y", -1.0, "Scale.X", "Scale.Y"),
        Edge::Top => ("Offset.Y", 1.0, "Scale.X", "Scale.Y"),
        Edge::Left => ("Offset.X", 1.0, "Scale.Y", "Scale.X"),
        Edge::Right => ("Offset.X", -1.0, "Scale.Y", "Scale.X"),
    }
}

/// A smaller hop takes less time, as it does with everything that falls. Only by
/// how high it is `meant` to be (DIP): one that has less room would be over
/// before it is seen. Nothing at all when it is to be calm.
pub fn hop_time(meant: f32) -> Duration {
    spring::motion().hop().mul_f32((meant.max(0.0) / LEAP).sqrt().min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::UI::Composition::Visual;

    #[test]
    fn an_icon_hops_away_from_the_edge_it_stands_on() {
        for (edge, off, way) in [(Edge::Bottom, "Offset.Y", -1.0), (Edge::Top, "Offset.Y", 1.0), (Edge::Left, "Offset.X", 1.0), (Edge::Right, "Offset.X", -1.0)] {
            let (name, away, across, along) = axes(edge);
            assert_eq!((name, away), (off, way), "{edge:?}");
            assert_ne!(across, along);
            assert_eq!(along.ends_with('Y'), off.ends_with('Y'), "{edge:?}: it gets lower along the way it falls");
            let (x, y) = stands_at(edge, 30.0, 40.0);
            // The point it stands on is at that edge, in the middle of it.
            let there = match edge {
                Edge::Bottom => (15.0, 40.0),
                Edge::Top => (15.0, 0.0),
                Edge::Left => (0.0, 20.0),
                Edge::Right => (30.0, 20.0),
            };
            assert_eq!((x, y), there, "{edge:?}");
        }
    }

    /// How far along a curve with these two points is at the part `x` of its time.
    fn eased([a, b]: [(f32, f32); 2], x: f32) -> f32 {
        let on = |p: f32, q: f32, s: f32| 3.0 * p * s * (1.0 - s) * (1.0 - s) + 3.0 * q * s * s * (1.0 - s) + s * s * s;
        let (mut low, mut high) = (0.0f32, 1.0f32);
        for _ in 0..30 {
            let s = (low + high) / 2.0;
            if on(a.0, b.0, s) < x { low = s } else { high = s }
        }
        on(a.1, b.1, low)
    }

    /// How high an icon is at the part `t` of a hop that began when it was `from` high, as
    /// the compositor works it out: the first key is gone to from there.
    fn height(from: f32, t: f32) -> f32 {
        let mut before = (0.0, from);
        for (at, high, rises) in HOP {
            if t <= at {
                return before.1 + (high - before.1) * eased(if rises { RISE } else { FALL }, (t - before.0) / (at - before.0));
            }
            before = (at, high);
        }
        0.0
    }

    #[test]
    fn a_hop_begun_at_the_top_of_another_would_pull_the_icon_down() {
        let ms = |part: f32| part * hop_time(LEAP).as_secs_f32() * 1000.0;
        // The top, and how long it takes to fall from there by itself.
        let (top, _, _) = HOP[1];
        let falls = HOP[2].0 - top;
        assert!((height(0.0, top) - 1.0).abs() < 1e-3 && height(0.0, HOP[2].0).abs() < 1e-3);
        // Left alone it is still nearly at the top after so long; with another hop begun
        // there it has hit the ground by then, as that sets out from the ground.
        let hit = HOP[0].0;
        assert!(height(0.0, top + hit) > 0.8, "{}", height(0.0, top + hit));
        assert!(height(1.0, hit).abs() < 1e-3);
        assert!(ms(hit) < 45.0 && ms(falls) > 140.0, "{} ms instead of {} ms", ms(hit), ms(falls));
        // From the ground there is nothing to pull: so the next one waits until it lands
        // (`taskbar/spring.rs`).
        assert!((0..=8).all(|i| height(0.0, i as f32 * 0.01).abs() < 1e-3));
    }

    #[test]
    fn a_smaller_hop_takes_less_time_and_none_takes_longer_than_the_full_one() {
        let (leap, step) = (hop_time(LEAP), hop_time(STEP));
        assert!(step < leap && !step.is_zero());
        assert!(leap.abs_diff(Duration::from_millis(520)) < Duration::from_millis(1), "Smooth's: {leap:?}");
        assert_eq!(hop_time(500.0), leap);
        assert!(hop_time(0.0).is_zero() && hop_time(-3.0).is_zero());
    }

    /// The icons from the lowest to the topmost.
    fn from_below(h: &Hopper) -> Vec<String> {
        let name = |v: &Visual| h.icons.iter().find(|(_, i)| i.slider.cast::<Visual>().is_ok_and(|s| s == *v)).map(|(k, _)| k.clone()).unwrap();
        h.layer.Children().unwrap().into_iter().map(|v| name(&v)).collect()
    }

    #[test]
    fn the_held_slider_stays_above_a_new_icon() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let root = dev.compositor.CreateContainerVisual().unwrap();
        let mut h = Hopper::new(&dev.compositor, &root).unwrap();
        let picture = dev.create_surface(30.0, 30.0).unwrap();
        let show = |h: &mut Hopper, key: &str| h.show(key, &picture, RectF { x: 0.0, y: 0.0, w: 30.0, h: 30.0 }, Some(Edge::Bottom)).unwrap();
        show(&mut h, "a");
        show(&mut h, "b");
        assert_eq!(from_below(&h), ["a", "b"], "what comes lies above the others");
        let by = |x: f32| Vector2 { x, y: 0.0 };
        h.hang("a", by(5.0)).unwrap();
        assert_eq!(from_below(&h), ["b", "a"], "raised as it is taken");
        show(&mut h, "c");
        assert_eq!(from_below(&h), ["b", "c", "a"], "one that comes meanwhile goes under it");
        // Neither the pointer that goes on nor a new drawing of it changes the order.
        for x in [6.0, 7.0] {
            h.hang("a", by(x)).unwrap();
            show(&mut h, "a");
        }
        assert_eq!(from_below(&h), ["b", "c", "a"]);
        // Let go of, it is one of them, and another one can be held.
        h.let_go();
        show(&mut h, "d");
        assert_eq!(from_below(&h), ["b", "c", "a", "d"]);
        h.hang("b", by(1.0)).unwrap();
        // Its app closes in the hand.
        h.clear("b").unwrap();
        show(&mut h, "e");
        assert_eq!(from_below(&h), ["c", "a", "d", "e"]);
        h.hang("gone", by(1.0)).unwrap();
        assert!(h.held.is_none() && !h.has("gone") && h.has("e"));
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn everything_an_icon_can_do_is_understood_by_the_compositor() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let root = dev.compositor.CreateContainerVisual().unwrap();
        let mut h = Hopper::new(&dev.compositor, &root).unwrap();
        let picture = dev.create_surface(30.0, 30.0).unwrap();
        let at = RectF { x: 10.0, y: 5.0, w: 30.0, h: 30.0 };
        h.show("app", &picture, at, Some(Edge::Bottom)).unwrap();
        assert!(!h.pop("app").unwrap().is_zero());
        let by = Vector2 { x: 42.0, y: 0.0 };
        let glides = h.slide("app", by).unwrap();
        assert!(glides > Duration::from_millis(50) && glides < Duration::from_millis(600), "{glides:?}");
        // Still on its way as it is pushed on, hops and is taken in hand.
        assert_eq!(h.slide("app", by).unwrap(), glides);
        for what in [Poke::Down, Poke::Up, Poke::Hop(LEAP), Poke::Dip] {
            assert!(!h.poke("app", what, 20.0).unwrap().is_zero(), "{what:?}");
        }
        assert_eq!(h.poke("app", Poke::Hop(LEAP), 0.0).unwrap(), h.poke("app", Poke::Hop(LEAP), 40.0).unwrap(), "as long, however high");
        h.hang("app", by).unwrap();
        h.slide("app", HERE).unwrap();
        h.show("mark", &picture, at, None).unwrap();
        assert!(!h.turn("mark", 90.0).unwrap().is_zero());
        assert!(h.poke("mark", Poke::Hop(LEAP), 20.0).unwrap().is_zero(), "it stands on nothing");
        assert!(!h.leave("app").unwrap().is_zero());
        assert_eq!(h.layer.Children().unwrap().Count().unwrap(), 2);
        h.clear("app").unwrap();
        h.clear("mark").unwrap();
        assert_eq!(h.layer.Children().unwrap().Count().unwrap(), 0);
        assert!(h.slide("app", by).unwrap().is_zero() && h.leave("app").unwrap().is_zero(), "nobody is there");
    }
}
