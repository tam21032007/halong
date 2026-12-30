//! Smooth's springs (crates/motion) for this program's visuals. The compositor
//! runs them; here each moving value has an exact model of its spring. A
//! movement that is interrupted goes on from where it is on the screen and as
//! fast as it was going there, where a new spring would start from standing
//! still: that is what makes it feel smooth.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

use smooth_motion::{Animated, Motion, Spring, Style};
use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::{IReference, TimeSpan};
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionObject, Compositor, CubicBezierEasingFunction, SpringVector2NaturalMotionAnimation, SpringVector3NaturalMotionAnimation,
};
use windows::core::{HSTRING, Interface, Result};

use crate::config::Movement;

/// The shortest an animation can be.
pub const AT_ONCE: TimeSpan = TimeSpan { duration: 10_000 };

/// `[general] movement`, for everything of ours on the screen.
static MOVEMENT: AtomicU8 = AtomicU8::new(0);

pub fn set_movement(m: Movement) {
    let n = match m {
        Movement::Springy => 0,
        Movement::Calm => 1,
        Movement::Windows => 2,
    };
    MOVEMENT.store(n, Ordering::Relaxed);
}

fn movement() -> Movement {
    match MOVEMENT.load(Ordering::Relaxed) {
        1 => Movement::Calm,
        2 => Movement::Windows,
        _ => Movement::Springy,
    }
}

/// Smooth's movement as it was asked for. `windows` says whether Windows shows
/// animations: it counts only for those who chose to follow it.
fn motion_for(m: Movement, windows: impl FnOnce() -> bool) -> Motion {
    Motion { style: if m == Movement::Calm { Style::Calm } else { Style::Springy }, reduced: m == Movement::Windows && !windows(), ..Motion::default() }
}

/// How things move now: every time and spring there is comes from here.
pub fn motion() -> Motion {
    motion_for(movement(), crate::ui::hover::animations_on)
}

/// Nothing moves: what would, is there at once.
pub fn still() -> bool {
    motion().reduced
}

/// Whether what moves for its own sake may do so (a title passing by): not while
/// Windows is told to show no animations, whatever was chosen for the rest.
/// "Calm" takes only the swing out of movement, as in Smooth: a long title that
/// stood still there could never be read to its end.
pub fn lively() -> bool {
    crate::ui::hover::animations_on()
}

/// How long something takes that has no spring, `pace` times as long as usual.
pub fn span(time: Duration, pace: f32) -> TimeSpan {
    let ticks = (time.as_secs_f32() * pace.clamp(0.25, 4.0) * 1e7) as i64;
    TimeSpan { duration: ticks.max(AT_ONCE.duration) }
}

/// The same for the times this program had before, in ms: at once when nothing moves.
pub fn span_ms(ms: f32, pace: f32) -> TimeSpan {
    if still() { AT_ONCE } else { span(Duration::from_secs_f32(ms.max(0.0) / 1000.0), pace) }
}

/// What moves, and why: each has a spring of its own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Move {
    /// Glass that grows: a little past its end and back.
    Grow,
    /// Glass that shrinks. It never bounces: on the way out that looks like a fault.
    Shrink,
    /// The light under the pointer.
    Follow,
    /// Coming over the edge of the screen. At 1 it swings the most, at 0 hardly.
    Emerge(f32),
    /// Going back over it.
    Sink,
    /// Giving way under the pointer, and the light that goes from one thing to
    /// its neighbour: quick, and without a swing.
    Feedback,
    /// Something small that is let go of, or has just appeared.
    Bounce,
    /// A list on its way: as quick as `Follow`, and it stops where it should.
    Scroll,
}

/// This quick, it isn't a movement: whatever is asked to spring is there.
const NO_TIME: f32 = 1000.0;

/// The spring for `m`, taking `pace` times as long as usual.
pub fn spring(m: Move, pace: f32) -> Spring {
    spring_of(&motion(), m, pace)
}

/// The same of a movement one has already asked for: what works out each frame
/// itself keeps to one until it is through.
pub fn spring_of(all: &Motion, m: Move, pace: f32) -> Spring {
    let s = match m {
        Move::Grow => all.panel(),
        Move::Shrink => all.retreat(),
        Move::Follow => all.follow(),
        Move::Emerge(near) => all.emerge(near.clamp(0.0, 1.0)),
        Move::Sink => all.sink(),
        Move::Feedback => all.feedback(),
        Move::Bounce => all.bounce(),
        Move::Scroll => all.follow().map(|s| Spring::new(s.omega, 1.0)),
    };
    match s {
        Some(s) => Spring::new(s.omega / pace.clamp(0.25, 4.0), s.zeta),
        None => Spring::new(NO_TIME, 1.0),
    }
}

/// How far something is, from 0 to 1, that set out so long ago: for the few that
/// have no compositor and draw their way themselves.
#[cfg(test)]
pub fn way(m: Move, gone: Duration) -> f32 {
    let s = spring(m, 1.0);
    if jumps(s) { 1.0 } else { s.sample(0.0, 0.0, 1.0, gone.as_secs_f32()).0 }
}

/// How long that takes, until nobody would see it move.
pub fn way_takes(m: Move) -> Duration {
    let s = spring(m, 1.0);
    if jumps(s) { Duration::ZERO } else { Duration::from_secs_f32(s.settle(0.01)) }
}

fn jumps(s: Spring) -> bool {
    s.omega >= NO_TIME
}

/// Which spring takes glass from one size to another.
pub fn grows_or_shrinks(from: Vector2, to: Vector2) -> Move {
    if to.x <= from.x && to.y <= from.y { Move::Shrink } else { Move::Grow }
}

/// What Windows calls a spring's period: the inverse of its angular frequency.
fn period(s: Spring) -> TimeSpan {
    TimeSpan { duration: (s.period().as_nanos() / 100) as i64 }
}

/// Quick start, long soft landing: for what fades and zooms without a spring.
pub fn ease(c: &Compositor) -> Result<CubicBezierEasingFunction> {
    c.CreateCubicBezierEasingFunction(Vector2 { x: 0.16, y: 1.0 }, Vector2 { x: 0.3, y: 1.0 })
}

/// Holds visibility while a closing panel shrinks, then dissolves cleanly.
pub fn ease_in(c: &Compositor) -> Result<CubicBezierEasingFunction> {
    c.CreateCubicBezierEasingFunction(Vector2 { x: 0.55, y: 0.0 }, Vector2 { x: 0.85, y: 1.0 })
}

/// Where a movement starts and how fast it is going there.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Start {
    pub from: Vector2,
    pub velocity: Vector2,
}

/// Two numbers on springs, as the compositor has them.
#[derive(Clone, Copy, Debug)]
pub struct Track([Animated; 2]);

impl Track {
    pub fn new(at: Vector2) -> Self {
        Self([Animated::new(at.x), Animated::new(at.y)])
    }

    /// It is somewhere else from now on, and stands still there.
    pub fn put(&mut self, at: Vector2) {
        *self = Self::new(at);
    }

    /// Its place is counted from elsewhere now, `by` further back, and it goes on
    /// as fast as it was.
    pub fn shift(&mut self, by: Vector2, now: Instant) {
        self.0[0].shift(now, by.x);
        self.0[1].shift(now, by.y);
    }

    /// It sets out for `to`. None: it is there already (or jumps there), and
    /// nothing would move.
    pub fn head(&mut self, to: Vector2, s: Spring, now: Instant) -> Option<Start> {
        if jumps(s) {
            self.put(to);
            return None;
        }
        let [x, y] = &mut self.0;
        let from = Vector2 { x: x.value(now), y: y.value(now) };
        let velocity = Vector2 { x: x.go(now, to.x, Some(s)), y: y.go(now, to.y, Some(s)) };
        (!x.settled(now) || !y.settled(now)).then_some(Start { from, velocity })
    }

    pub fn value(&self, now: Instant) -> Vector2 {
        Vector2 { x: self.0[0].value(now), y: self.0[1].value(now) }
    }

    /// How long it still moves, to half a pixel.
    #[cfg(test)]
    pub fn left(&self, now: Instant) -> Duration {
        self.0[0].left(now, 0.5).max(self.0[1].left(now, 0.5))
    }

    /// Springs the property `name` of `o` (a Vector2) to `to`.
    pub fn go2(&mut self, o: &impl Interface, name: &str, to: Vector2, s: Spring, now: Instant) -> Result<()> {
        let o: CompositionObject = o.cast()?;
        let c = o.Compositor()?;
        let start = self.head(to, s, now);
        let name = HSTRING::from(name);
        match start {
            Some(at) => o.StartAnimation(&name, &spring2(&c, at, to, s)?),
            // A spring without a way to go doesn't start, and leaves whatever ran before it.
            None => o.StartAnimation(&name, &at_once2(&c, to)?),
        }
    }

    /// The same for a visual's offset, a Vector3.
    pub fn go3(&mut self, o: &impl Interface, name: &str, to: Vector2, s: Spring, now: Instant) -> Result<()> {
        let o: CompositionObject = o.cast()?;
        let c = o.Compositor()?;
        let start = self.head(to, s, now);
        let name = HSTRING::from(name);
        match start {
            Some(at) => o.StartAnimation(&name, &spring3(&c, Some(at), to, s)?),
            None => o.StartAnimation(&name, &at_once3(&c, flat(to))?),
        }
    }
}

fn flat(v: Vector2) -> Vector3 {
    Vector3 { x: v.x, y: v.y, z: 0.0 }
}

fn spring2(c: &Compositor, at: Start, to: Vector2, s: Spring) -> Result<SpringVector2NaturalMotionAnimation> {
    let a = c.CreateSpringVector2Animation()?;
    a.SetInitialValue(&IReference::from(at.from))?;
    a.SetInitialVelocity(at.velocity)?;
    a.SetFinalValue(&IReference::from(to))?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(period(s))?;
    Ok(a)
}

/// Without `at`, from wherever it is.
fn spring3(c: &Compositor, at: Option<Start>, to: Vector2, s: Spring) -> Result<SpringVector3NaturalMotionAnimation> {
    let a = c.CreateSpringVector3Animation()?;
    if let Some(at) = at {
        a.SetInitialValue(&IReference::from(flat(at.from)))?;
        a.SetInitialVelocity(flat(at.velocity))?;
    }
    a.SetFinalValue(&IReference::from(flat(to)))?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(period(s))?;
    Ok(a)
}

/// Sends a Vector3 of any kind (an offset, a scale) to `to`, from `from` or from
/// wherever it is, `wait` later. Until then it is where it starts from.
pub fn send3(o: &impl Interface, name: &str, from: Option<Vector3>, to: Vector3, s: Spring, wait: Duration) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let c = o.Compositor()?;
    let name = HSTRING::from(name);
    // A spring without a way to go wouldn't start, and leave what ran before it.
    if jumps(s) || from == Some(to) {
        return o.StartAnimation(&name, &at_once3(&c, to)?);
    }
    let a = c.CreateSpringVector3Animation()?;
    if let Some(f) = from {
        a.SetInitialValue(&IReference::from(f))?;
    }
    a.SetFinalValue(&IReference::from(to))?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(period(s))?;
    if !wait.is_zero() {
        a.SetDelayTime(span(wait, 1.0))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    o.StartAnimation(&name, &a)
}

/// Sends one number of something to `to`, from wherever it is.
pub fn send1(o: &impl Interface, name: &str, to: f32, s: Spring) -> Result<()> {
    push1(o, name, to, 0.0, s)
}

/// The same with a push: it sets out as fast as `velocity` (a second).
pub fn push1(o: &impl Interface, name: &str, to: f32, velocity: f32, s: Spring) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let c = o.Compositor()?;
    let name = HSTRING::from(name);
    if jumps(s) {
        return o.StartAnimation(&name, &at_once1(&c, to)?);
    }
    let a = c.CreateSpringScalarAnimation()?;
    a.SetFinalValue(&IReference::from(to))?;
    if velocity != 0.0 {
        a.SetInitialVelocity(velocity)?;
    }
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(period(s))?;
    o.StartAnimation(&name, &a)
}

/// Makes `v` this large, from whatever size it has. Each side goes on its own,
/// as in Smooth: other movements touch only one of them.
pub fn scale(v: &impl Interface, to: f32, s: Spring) -> Result<()> {
    SIDES.iter().try_for_each(|side| send1(v, side, to, s))
}

/// The same from `from`, if that is given.
pub fn scale_from(v: &impl Interface, from: Option<f32>, to: f32, s: Spring) -> Result<()> {
    let Some(from) = from.filter(|_| !jumps(s)) else { return scale(v, to, s) };
    let o: CompositionObject = v.cast()?;
    let c = o.Compositor()?;
    let a = c.CreateSpringScalarAnimation()?;
    a.SetInitialValue(&IReference::from(from))?;
    a.SetFinalValue(&IReference::from(to))?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(period(s))?;
    SIDES.iter().try_for_each(|side| o.StartAnimation(&HSTRING::from(*side), &a))
}

const SIDES: [&str; 2] = ["Scale.X", "Scale.Y"];

/// The same within a time, from `from` if that is given.
pub fn zoom(v: &impl Interface, from: Option<f32>, to: f32, time: TimeSpan) -> Result<()> {
    let o: CompositionObject = v.cast()?;
    let c = o.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(time)?;
    SIDES.iter().try_for_each(|side| o.StartAnimation(&HSTRING::from(*side), &a))
}

/// Puts a property somewhere at once. Setting it plainly is ignored while a
/// spring still moves it, even after `StopAnimation`: it stays wherever the
/// spring had taken it. An animation that stands still takes over for sure.
pub fn at_once1(c: &Compositor, v: f32) -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(AT_ONCE)?;
    Ok(a)
}

pub fn at_once2(c: &Compositor, v: Vector2) -> Result<windows::UI::Composition::Vector2KeyFrameAnimation> {
    let a = c.CreateVector2KeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(AT_ONCE)?;
    Ok(a)
}

pub fn at_once3(c: &Compositor, v: Vector3) -> Result<windows::UI::Composition::Vector3KeyFrameAnimation> {
    let a = c.CreateVector3KeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(AT_ONCE)?;
    Ok(a)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn v(x: f32, y: f32) -> Vector2 {
        Vector2 { x, y }
    }

    #[test]
    fn a_movement_that_is_turned_around_doesnt_jump_or_stop() {
        let t0 = Instant::now();
        let mut t = Track::new(v(100.0, 30.0));
        let first = t.head(v(600.0, 400.0), spring(Move::Grow, 1.0), t0).unwrap();
        assert_eq!((first.from, first.velocity), (v(100.0, 30.0), v(0.0, 0.0)));
        // The pointer leaves while the island is still opening.
        let mid = t0 + Duration::from_millis(80);
        let seen = t.value(mid);
        let back = t.head(v(100.0, 30.0), spring(Move::Shrink, 1.0), mid).unwrap();
        assert!((back.from.x - seen.x).abs() < 1e-3 && (back.from.y - seen.y).abs() < 1e-3, "from where it is");
        assert!(back.velocity.x > 0.0 && back.velocity.y > 0.0, "still opening for a moment: {:?}", back.velocity);
    }

    #[test]
    fn what_is_there_already_needs_no_spring() {
        let t0 = Instant::now();
        let mut t = Track::new(v(5.0, 5.0));
        assert_eq!(t.head(v(5.0, 5.0), spring(Move::Grow, 1.0), t0), None);
        // One side is enough to move.
        assert!(t.head(v(5.0, 9.0), spring(Move::Grow, 1.0), t0).is_some());
        t.put(v(1.0, 2.0));
        assert_eq!(t.value(t0), v(1.0, 2.0));
        assert_eq!(t.head(v(1.0, 2.0), spring(Move::Grow, 1.0), t0), None);
    }

    #[test]
    fn only_what_grows_bounces() {
        assert!(spring(Move::Grow, 1.0).overshoot() > 0.0);
        assert_eq!(spring(Move::Shrink, 1.0).overshoot(), 0.0);
        assert_eq!(spring(Move::Sink, 1.0).overshoot(), 0.0);
        assert_eq!(spring(Move::Scroll, 1.0).overshoot(), 0.0);
        assert_eq!(spring(Move::Scroll, 1.0).omega, spring(Move::Follow, 1.0).omega);
        assert_eq!(grows_or_shrinks(v(200.0, 30.0), v(600.0, 400.0)), Move::Grow);
        assert_eq!(grows_or_shrinks(v(600.0, 400.0), v(200.0, 30.0)), Move::Shrink);
        let gone = |ms| Duration::from_millis(ms);
        assert!(way(Move::Follow, gone(0)) == 0.0 && (way(Move::Follow, gone(2000)) - 1.0).abs() < 0.001);
        assert!((way(Move::Follow, way_takes(Move::Follow)) - 1.0).abs() < 0.02 && way_takes(Move::Follow) < gone(400));
        // Wider but lower counts as growing.
        assert_eq!(grows_or_shrinks(v(200.0, 60.0), v(300.0, 30.0)), Move::Grow);
    }

    const ALL: [Move; 8] = [Move::Scroll, Move::Grow, Move::Shrink, Move::Follow, Move::Emerge(0.5), Move::Sink, Move::Feedback, Move::Bounce];

    #[test]
    fn calm_never_swings_and_windows_switch_counts_only_for_those_who_follow_it() {
        let calm = motion_for(Movement::Calm, || false);
        for m in ALL {
            let s = spring_of(&calm, m, 1.0);
            assert!(s.overshoot() == 0.0 && !jumps(s), "{m:?}: it still moves");
        }
        let springy = motion_for(Movement::Springy, || false);
        assert!(spring_of(&springy, Move::Bounce, 1.0).overshoot() > 0.0 && !springy.reduced, "as before");
        assert!(!motion_for(Movement::Windows, || true).reduced);
        let still = motion_for(Movement::Windows, || false);
        for m in ALL {
            assert!(jumps(spring_of(&still, m, 4.0)), "{m:?}");
        }
        assert!(still.hop().is_zero() && still.bloom().is_zero());
    }

    #[test]
    fn without_movement_it_is_there_at_once() {
        let t0 = Instant::now();
        let mut t = Track::new(v(100.0, 30.0));
        let still = spring_of(&motion_for(Movement::Windows, || false), Move::Grow, 1.0);
        assert_eq!(t.head(v(600.0, 400.0), still, t0), None);
        assert_eq!(t.value(t0), v(600.0, 400.0));
    }

    #[test]
    fn a_time_is_never_nothing_for_the_compositor() {
        assert_eq!(span(Duration::ZERO, 1.0), AT_ONCE);
        assert_eq!(span(Duration::from_millis(100), 1.5).duration, 1_500_000);
    }

    #[test]
    fn the_docks_speed_stretches_every_spring_alike() {
        for m in ALL {
            let (usual, calm, quick) = (spring(m, 1.0), spring(m, 1.5), spring(m, 0.6));
            assert_eq!((usual.zeta, usual.zeta), (calm.zeta, quick.zeta), "{m:?}: the same swing");
            assert!(calm.omega < usual.omega && usual.omega < quick.omega, "{m:?}");
        }
        // Never still, never endless, whatever is asked.
        assert!(spring(Move::Grow, 0.0).omega.is_finite() && spring(Move::Grow, 1e9).omega > 1.0);
    }
}
