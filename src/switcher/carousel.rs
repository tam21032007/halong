//! The row of windows of Alt+Tab as it glides past (pure). The chosen one is
//! large in the middle; `Line` knows which window is how far from it at any
//! moment: as the row turns, as others fit what is typed, and as one closes.
//! Where all that is on the screen, and how it comes and goes, says `scene`.

use std::time::Instant;

use smooth_motion::{Motion, Spring};

use crate::layout::RectF;
use crate::render::spring::{self, Move};

/// With this many windows and more the row is a ring: after the last comes
/// the first, from the same side. The card that goes over from one end to the
/// other fades out there and in here.
const RING: usize = 3;
/// How large the ones beside the chosen are, next to it.
pub const ASIDE: f32 = 0.62;
/// ...and those further away.
const FAR: f32 = 0.54;
const GAP: f32 = 30.0;
/// Further from the middle than this nothing shows.
const SEEN: f32 = 3.0;
/// The first nine have a number, whose key jumps there.
pub const NUMBERS: usize = 9;
/// How large a card still is as it is gone after its window was closed.
const CLOSED: f32 = 0.5;
/// One that goes is gone this far along: soon, as others come where it was.
const GONE_AT: f32 = 0.6;

/// The chosen window's card on a screen `w` by `h` (DIP).
pub fn card_size((w, h): (f32, f32)) -> (f32, f32) {
    let wide = (w * 0.40).clamp(300.0, 760.0).min(h * 0.86);
    (wide, HEAD + wide * 0.60 + PAD)
}

/// Above a card's picture is its title, and around the picture some room.
pub const HEAD: f32 = 44.0;
pub const PAD: f32 = 12.0;

pub fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// From 0 to 1, slow at both ends.
pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The two ends of a ring of `n`, where it is closed. At rest every window is
/// half a place or more away from them.
fn ends(n: usize) -> (f32, f32) {
    let low = -((n.saturating_sub(1) / 2) as f32) - 0.5;
    (low, low + n as f32)
}

/// How far something `d` places from the middle really is: less than 0 is to
/// the left. In a ring that is the way that shows.
fn around(d: f32, n: usize) -> f32 {
    if n < RING {
        return d;
    }
    let (low, _) = ends(n);
    (d - low).rem_euclid(n as f32) + low
}

/// How much shows of a card that far away...
fn in_sight(d: f32) -> f32 {
    smooth((SEEN - d.abs()) / 0.8)
}

/// ...and of one near where the ring is closed.
fn off_the_seam(d: f32, n: usize) -> f32 {
    if n < RING {
        return 1.0;
    }
    let (low, high) = ends(n);
    smooth((d - low).min(high - d) * 2.0)
}

/// How large something `d` away is.
fn scale(d: f32) -> f32 {
    let d = d.abs();
    if d < 1.0 { mix(1.0, ASIDE, smooth(d)) } else { mix(ASIDE, FAR, (d - 1.0).min(1.0)) }
}

/// How bright a card `d` away is: a little dimmer the further.
pub fn bright(d: f32) -> f32 {
    let d = d.abs();
    1.0 - 0.14 * smooth(d) - 0.14 * (d - 1.0).clamp(0.0, 1.0) - 0.10 * (d - 2.0).clamp(0.0, 1.0)
}

/// How near the middle a card `d` away is: 1 is the chosen one.
pub fn near(d: f32) -> f32 {
    (1.0 - d.abs()).clamp(0.0, 1.0)
}

/// A card's place, and how large it is of what it was drawn as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub rect: RectF,
    pub scale: f32,
}

/// Where the card `d` from the middle is, around `centre`.
pub fn spot(d: f32, size: (f32, f32), centre: (f32, f32)) -> Spot {
    let s = scale(d);
    let near = size.0 * (1.0 + ASIDE) / 2.0 + GAP;
    let next = size.0 * ASIDE * 0.97 + GAP * 0.7;
    let far = d.abs();
    let x = d.signum() * (near * far.min(1.0) + next * (far - 1.0).max(0.0));
    let (w, h) = (size.0 * s, size.1 * s);
    Spot { rect: RectF { x: centre.0 + x - w / 2.0, y: centre.1 - h / 2.0, w, h }, scale: s }
}

/// The room for the picture in a card.
pub fn picture(card: Spot) -> RectF {
    let (r, s) = (card.rect, card.scale);
    RectF { x: r.x + PAD * s, y: r.y + HEAD * s, w: r.w - 2.0 * PAD * s, h: r.h - (HEAD + PAD) * s }
}

/// This near its end and this slow, a number is there.
const THERE: f32 = 0.0004;

/// A number on its way, on one of the springs of `render::spring`. Turned
/// around on the way it goes on from where it is and as fast as it was.
///
/// (`Animated` of crates/motion does the same for what the compositor moves,
/// but counts a calm spring as arrived with 0.4 % of its way left. Here every
/// frame is worked out from the number: the row jumped by 3 px at the end.)
#[derive(Clone, Copy, Debug)]
pub struct Way {
    from: f32,
    speed: f32,
    to: f32,
    on: Option<(Instant, Spring)>,
}

impl Way {
    /// It is there and stays.
    pub fn at(v: f32) -> Way {
        Way { from: v, speed: 0.0, to: v, on: None }
    }

    /// From `from`, as fast as `speed` (a second), to `to`. Where nothing is
    /// to move (`[general] movement`) it is there at once.
    pub fn new((from, speed): (f32, f32), to: f32, how: Move, motion: &Motion, now: Instant) -> Way {
        if motion.reduced {
            return Way::at(to);
        }
        Way { from, speed, to, on: Some((now, spring::spring_of(motion, how, 1.0))) }
    }

    pub fn go(&mut self, to: f32, how: Move, motion: &Motion, now: Instant) {
        *self = Way::new(self.now(now), to, how, motion, now);
    }

    /// Where it is, and how fast it goes.
    pub fn now(&self, now: Instant) -> (f32, f32) {
        let Some((since, spring)) = self.on else { return (self.to, 0.0) };
        let (x, v) = spring.sample(self.from, self.speed, self.to, now.saturating_duration_since(since).as_secs_f32());
        if (x - self.to).hypot(v / spring.omega) < THERE { (self.to, 0.0) } else { (x, v) }
    }

    pub fn value(&self, now: Instant) -> f32 {
        self.now(now).0
    }

    pub fn moves(&self, now: Instant) -> bool {
        self.now(now) != (self.to, 0.0)
    }
}

/// The row on its way to the chosen place.
#[derive(Clone, Copy, Debug)]
struct Row {
    at: Way,
    target: f32,
}

impl Row {
    fn at(place: usize) -> Row {
        Row { at: Way::at(place as f32), target: place as f32 }
    }

    /// `by` places further (or back). It never waits for the last way to end:
    /// it only gets faster.
    fn go(&mut self, by: i32, n: usize, motion: &Motion, now: Instant) {
        self.target += by as f32;
        if n < RING {
            // A short row turns around at its ends.
            self.target = self.target.rem_euclid(n.max(1) as f32);
        }
        self.at.go(self.target, Move::Follow, motion, now);
    }

    /// Straight to place `k`, the short way.
    fn go_to(&mut self, k: usize, n: usize, motion: &Motion, now: Instant) {
        self.target = if n < RING { k as f32 } else { self.target + around(k as f32 - self.target, n).round() };
        self.at.go(self.target, Move::Follow, motion, now);
    }

    /// The place it goes to.
    fn chosen(&self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.target.round() as i64).rem_euclid(n as i64) as usize }
    }
}

/// Where a window's card is in the row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// How far from the middle, and how fast that changes (a second).
    pub d: f32,
    speed: f32,
    /// How much of it shows (0 to 1).
    pub shows: f32,
    /// How large it is of what it is there usually: less only as it closes.
    pub size: f32,
}

/// What becomes of a card that was seen, as other windows are in the row.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    /// To its new place.
    Glides,
    /// The same, but that is on the other side: it would go through the chosen
    /// one. It goes out here and comes there.
    Hops,
    /// It is in the row no longer: it fades where it is...
    Goes,
    /// ...and shrinks, its window having closed.
    Closes,
}

#[derive(Clone, Copy, Debug)]
struct Moved {
    window: usize,
    does: Does,
    /// As it was when that began.
    was: Place,
    /// How far it still is from where it goes.
    off: Way,
}

/// Other windows are in the row than a moment ago.
#[derive(Clone, Debug)]
struct Change {
    cards: Vec<Moved>,
    /// The numbers that were on them, and how much of each showed.
    numbers: Vec<(usize, usize, f32)>,
    /// How far all that is (0 to 1).
    goes: Way,
}

impl Change {
    fn far(&self, now: Instant) -> f32 {
        self.goes.value(now).clamp(0.0, 1.0)
    }

    fn is_over(&self, now: Instant) -> bool {
        !self.goes.moves(now) && self.cards.iter().all(|c| !c.off.moves(now))
    }
}

/// The windows in their row.
#[derive(Clone, Debug)]
pub struct Line {
    row: Row,
    /// The windows that are in it, in order.
    order: Vec<usize>,
    /// Digits jump to them.
    numbered: bool,
    change: Option<Change>,
    motion: Motion,
}

impl Line {
    /// `n` windows, the first of them in the middle.
    pub fn new(n: usize, motion: Motion) -> Line {
        Line { row: Row::at(0), order: (0..n).collect(), numbered: true, change: None, motion }
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Which windows are in the row, in order.
    pub fn order(&self) -> &[usize] {
        &self.order
    }

    /// The place that is chosen, and the window there.
    pub fn at(&self) -> usize {
        self.row.chosen(self.len())
    }

    pub fn chosen(&self) -> Option<usize> {
        self.order.get(self.at()).copied()
    }

    pub fn go(&mut self, by: i32, now: Instant) {
        self.row.go(by, self.order.len(), &self.motion, now);
    }

    pub fn go_to(&mut self, place: usize, now: Instant) {
        self.row.go_to(place, self.order.len(), &self.motion, now);
    }

    /// Everything is where it goes.
    pub fn arrive(&mut self) {
        self.row.at = Way::at(self.row.target);
        self.change = None;
    }

    pub fn moves(&self, now: Instant) -> bool {
        self.row.at.moves(now) || self.change.as_ref().is_some_and(|c| !c.is_over(now))
    }

    /// Lets go of what is over.
    pub fn tidy(&mut self, now: Instant) {
        self.change.take_if(|c| c.is_over(now));
    }

    /// The windows that may show now.
    pub fn windows(&self) -> Vec<usize> {
        let leaving = self.change.iter().flat_map(|c| &c.cards).map(|c| c.window).filter(|w| !self.order.contains(w));
        self.order.iter().copied().chain(leaving).collect()
    }

    /// Other windows are in the row from now on, the one at place `at` in the
    /// middle; `closed` are those that closed. Each card goes on from where it
    /// is and as fast as it was, also in the middle of the last change.
    pub fn reorder(&mut self, order: Vec<usize>, at: usize, numbered: bool, closed: &[usize], now: Instant) {
        let windows = self.windows();
        let closing = |w: usize| closed.contains(&w) || self.change.iter().flat_map(|c| &c.cards).any(|c| c.window == w && c.does == Does::Closes);
        let cards = windows.iter().filter_map(|w| Some((*w, self.place(*w, now)?))).filter(|(_, p)| p.shows > 0.004).map(|(window, was)| {
            let to = order.iter().position(|o| *o == window).map(|k| around(k as f32 - at as f32, order.len()));
            let (does, off) = match to {
                None if closing(window) => (Does::Closes, 0.0),
                None => (Does::Goes, 0.0),
                Some(to) if was.d * to < 0.0 && was.d.abs().min(to.abs()) > 0.5 => (Does::Hops, 0.0),
                Some(to) => (Does::Glides, was.d - to),
            };
            Moved { window, does, was, off: Way::new((off, was.speed), 0.0, Move::Follow, &self.motion, now) }
        });
        let cards = cards.collect();
        let numbers = windows.iter().filter_map(|w| self.number(*w, now).map(|(n, shows)| (*w, n, shows))).collect();
        self.change = Some(Change { cards, numbers, goes: Way::new((0.0, 0.0), 1.0, Move::Follow, &self.motion, now) });
        self.row = Row::at(at);
        (self.order, self.numbered) = (order, numbered);
    }

    /// Where window `w` belongs, without what is still changing.
    fn own(&self, w: usize, now: Instant) -> Option<Place> {
        let (n, (pos, speed)) = (self.order.len(), self.row.at.now(now));
        let k = self.order.iter().position(|o| *o == w)?;
        let d = around(k as f32 - pos, n);
        Some(Place { d, speed: -speed, shows: in_sight(d) * off_the_seam(d, n), size: 1.0 })
    }

    /// Where window `w` is now; `None` if it is nowhere.
    pub fn place(&self, w: usize, now: Instant) -> Option<Place> {
        let own = self.own(w, now);
        let Some(change) = &self.change else { return own };
        let far = change.far(now);
        let Some(m) = change.cards.iter().find(|m| m.window == w) else { return own.map(|o| Place { shows: o.shows * far, ..o }) };
        let (off, speed) = m.off.now(now);
        match m.does {
            Does::Glides => own.map(|o| {
                let d = o.d + off;
                let shows = in_sight(d) * off_the_seam(o.d, self.order.len());
                Place { d, speed: o.speed + speed, shows: mix(m.was.shows, shows, far), size: mix(m.was.size, 1.0, far) }
            }),
            Does::Hops if far < 0.5 => Some(Place { shows: m.was.shows * (1.0 - 2.0 * far), ..m.was }),
            Does::Hops => own.map(|o| Place { shows: o.shows * (2.0 * far - 1.0), ..o }),
            Does::Goes | Does::Closes => {
                let size = if m.does == Does::Closes { mix(m.was.size, CLOSED, far) } else { m.was.size };
                Some(Place { d: m.was.d + off, speed, shows: m.was.shows * (1.0 - smooth(far / GONE_AT)), size })
            }
        }
    }

    /// The number on the card of window `w` (from 0), and how much of it shows.
    /// One that becomes another goes out first.
    pub fn number(&self, w: usize, now: Instant) -> Option<(usize, f32)> {
        let own = self.order.iter().position(|o| *o == w).filter(|n| self.numbered && *n < NUMBERS);
        let Some(change) = &self.change else { return own.map(|n| (n, 1.0)) };
        let far = change.far(now);
        match change.numbers.iter().find(|(window, ..)| *window == w) {
            Some((_, before, shows)) if own == Some(*before) => Some((*before, mix(*shows, 1.0, far))),
            Some((_, before, shows)) if far < 0.5 => Some((*before, shows * (1.0 - 2.0 * far))),
            _ => own.map(|n| (n, (2.0 * far - 1.0).max(0.0))),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use smooth_motion::Style;
    use std::time::Duration;

    const SIZE: (f32, f32) = (600.0, 416.0);
    const MIDDLE: (f32, f32) = (850.0, 500.0);

    pub const CALM: Motion = Motion { style: Style::Calm, speed: smooth_motion::Speed::Normal, reduced: false };
    pub const SPRINGY: Motion = Motion { style: Style::Springy, ..CALM };
    pub const STILL: Motion = Motion { reduced: true, ..CALM };

    fn after(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    #[test]
    fn the_chosen_window_is_large_in_the_middle_and_the_others_beside_it() {
        let at = |d| spot(d, SIZE, MIDDLE);
        let (a, b, c) = (at(0.0).rect, at(1.0).rect, at(-1.0).rect);
        assert_eq!((a.w, a.x + a.w / 2.0, a.y + a.h / 2.0), (600.0, 850.0, 500.0));
        assert!(b.w < a.w * 0.7 && b.x > a.x + a.w, "beside it, not under it: {b:?}");
        assert!((a.x - (c.x + c.w) - (b.x - a.x - a.w)).abs() < 0.01, "as far on both sides");
        assert!(at(2.0).rect.x > b.x + b.w, "and the next beside that");
        assert_eq!((in_sight(4.0), in_sight(1.0)), (0.0, 1.0));
        // Its picture is inside.
        let p = picture(at(1.0));
        assert!(p.x > b.x && p.x + p.w < b.x + b.w && p.y > b.y && p.y + p.h < b.y + b.h);
        assert!(bright(0.0) == 1.0 && bright(1.0) < 1.0 && bright(2.0) < bright(1.0) && bright(3.0) > 0.5, "dimmer the further, but to be seen");
    }

    #[test]
    fn cards_that_glide_never_touch() {
        for i in 0..=100 {
            let f = i as f32 / 100.0;
            for k in -2..2 {
                let (a, b) = (spot(k as f32 - f, SIZE, MIDDLE).rect, spot(k as f32 + 1.0 - f, SIZE, MIDDLE).rect);
                assert!(b.x - (a.x + a.w) > 12.0, "{k} {f}");
            }
        }
    }

    #[test]
    fn three_windows_and_more_are_a_ring_and_two_are_a_row() {
        // After the last of eight comes the first, from the right.
        assert_eq!((around(0.0 - 7.0, 8), around(7.0, 8)), (1.0, -1.0));
        assert_eq!((around(0.0 - 2.0, 3), around(2.0, 3)), (1.0, -1.0));
        assert_eq!((around(-1.0, 2), around(1.0, 2)), (-1.0, 1.0));
        // At rest every window shows whole, but the ones too far away.
        for n in 1..12usize {
            for k in 0..n {
                let d = around(k as f32, n);
                assert_eq!(off_the_seam(d, n), 1.0, "{k} of {n}: {d}");
            }
        }
        let now = Instant::now();
        let mut l = Line::new(8, CALM);
        (0..8).for_each(|_| l.go(1, now));
        assert_eq!((l.at(), l.row.target), (0, 8.0), "on and on, never back");
        let mut l = Line::new(2, CALM);
        l.go(1, now);
        l.go(1, now);
        assert_eq!((l.at(), l.row.target), (0, 0.0));
        l.go(-1, now);
        assert_eq!(l.at(), 1);
        assert_eq!((Line::new(0, CALM).at(), Line::new(0, CALM).chosen()), (0, None));
    }

    #[test]
    fn a_click_goes_the_short_way_around() {
        let now = Instant::now();
        let mut l = Line::new(8, CALM);
        l.go(1, now);
        l.go_to(7, now);
        assert_eq!((l.row.target, l.at()), (-1.0, 7));
        l.go_to(1, now);
        assert_eq!(l.row.target, 1.0);
        // To each window of a small ring, too.
        for n in 1..7 {
            for k in 0..n {
                let mut l = Line::new(n, CALM);
                l.go(1, now);
                l.go_to(k, now);
                assert_eq!(l.at(), k, "{k} of {n}");
            }
        }
    }

    /// The largest step and the largest change of speed of a number, looked at
    /// every 4 ms for `ms`.
    fn steps(ms: u64, from: Instant, f: impl Fn(Instant) -> f32) -> (f32, f32) {
        let all: Vec<f32> = (0..ms / 4).map(|i| f(from + after(4 * i))).collect();
        let by: Vec<f32> = all.windows(2).map(|w| w[1] - w[0]).collect();
        (by.iter().fold(0.0, |m, b| m.max(b.abs())), by.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs())))
    }

    #[test]
    fn a_way_has_no_jump_and_ends_exactly_where_it_goes() {
        let t = Instant::now();
        for m in [CALM, SPRINGY] {
            for how in [Move::Follow, Move::Sink, Move::Feedback, Move::Shrink] {
                let s = spring::spring_of(&m, how, 1.0);
                let w = Way::new((0.0, 0.0), 1.0, how, &m, t);
                let (step, change) = steps(1200, t, |now| w.value(now));
                // Nothing goes faster than its spring can, nor gets there sooner.
                assert!(step < s.omega * 0.55 * 0.004 && change < s.omega * s.omega * 0.004 * 0.004, "{how:?}: {step} {change}");
                assert!(w.moves(t + after(200)) && !w.moves(t + after(900)) && w.value(t + after(900)) == 1.0, "{how:?}");
            }
        }
        let w = Way::new((0.0, 0.0), 1.0, Move::Follow, &STILL, t);
        assert_eq!((w.value(t), w.moves(t)), (1.0, false), "where nothing moves it is there at once");
    }

    #[test]
    fn calm_never_goes_past_and_springy_hardly() {
        let t = Instant::now();
        let most = |m: Motion| {
            let mut l = Line::new(8, m);
            l.go(1, t);
            (0..150).map(|i| l.row.at.value(t + after(i * 4))).fold(0.0f32, f32::max)
        };
        assert!(most(CALM) <= 1.0 && most(SPRINGY) > 1.0 && most(SPRINGY) < 1.06);
    }

    #[test]
    fn tab_held_down_glides_on_at_one_speed_and_doesnt_pile_up() {
        for m in [CALM, SPRINGY] {
            let t = Instant::now();
            let mut l = Line::new(8, m);
            // Thirty a second, for a second and a half.
            let press = |i: u64| t + after(33 * i);
            let (mut slowest, mut fastest, mut behind) = (f32::MAX, 0.0f32, 0.0f32);
            for i in 0..45 {
                let (at, speed) = l.row.at.now(press(i));
                l.go(1, press(i));
                assert_eq!(l.row.at.now(press(i)), (at, speed), "as fast as it was");
                if i > 12 {
                    let at = l.row.at.now(press(i) + after(16));
                    (slowest, fastest, behind) = (slowest.min(at.1), fastest.max(at.1), behind.max(l.row.target - at.0));
                }
            }
            assert!(slowest > 27.0 && fastest < 33.0, "one speed: {slowest} to {fastest}");
            assert!(behind < 3.5, "never further behind than the spring is long: {behind}");
            let end = press(44);
            assert!((l.row.target - l.row.at.value(end + after(180))).abs() < 0.3, "and there soon after it is let go");
        }
    }

    #[test]
    fn turned_around_on_the_way_it_slows_down_first() {
        let t = Instant::now();
        let mut l = Line::new(8, CALM);
        l.go(1, t);
        let mid = t + after(60);
        let before = l.row.at.now(mid);
        l.go(-1, mid);
        assert_eq!(l.row.at.now(mid), before);
        assert!(l.row.at.value(mid + after(4)) > before.0, "still going there for a moment");
        assert_eq!((l.row.at.value(mid + after(900)), l.moves(mid + after(900))), (0.0, false));
    }

    /// All cards of a line at one moment.
    fn all(l: &Line, now: Instant) -> Vec<(usize, Place)> {
        l.windows().into_iter().filter_map(|w| Some((w, l.place(w, now)?))).collect()
    }

    /// Nothing that shows is somewhere else at once, nor appears at once.
    fn has_no_jump(l: &Line, from: Instant, ms: u64, what: &str) {
        for i in 0..ms / 4 {
            let (now, next) = (from + after(4 * i), from + after(4 * i + 4));
            for (w, a) in all(l, now) {
                let Some(b) = l.place(w, next) else { panic!("{what}: {w} is gone") };
                // A card that goes over the seam comes as fast as it moves.
                assert!((a.shows - b.shows).abs() < 0.1 + 3.1 * (a.d - b.d).abs(), "{what} {w} at {}: {a:?} {b:?}", 4 * i);
                assert!(a.shows.min(b.shows) < 0.02 || (a.d - b.d).abs() < 0.2, "{what} {w} at {}: {a:?} {b:?}", 4 * i);
                assert!((a.size - b.size).abs() < 0.03, "{what} {w}");
            }
        }
    }

    /// As it was a moment before, whatever has been changed.
    fn goes_on(before: &[(usize, Place)], l: &Line, now: Instant, what: &str) {
        for (w, a) in before.iter().filter(|(_, p)| p.shows > 0.01) {
            let b = l.place(*w, now).unwrap_or_else(|| panic!("{what}: {w} is gone"));
            assert!((a.d - b.d).abs() < 1e-3 && (a.shows - b.shows).abs() < 1e-3 && (a.size - b.size).abs() < 1e-3, "{what} {w}: {a:?} {b:?}");
            // One that hops goes out where it stands.
            assert!((a.speed - b.speed).abs() < 1e-2 || a.d.abs() > 0.5, "{what} {w}: {a:?} {b:?}");
        }
    }

    #[test]
    fn around_the_end_of_a_ring_of_any_size_nothing_jumps() {
        for n in 1..10 {
            let t = Instant::now();
            for by in [1, -1] {
                let mut l = Line::new(n, SPRINGY);
                for i in 0..2 * n as u64 {
                    l.go(by, t + after(70 * i));
                    has_no_jump(&l, t + after(70 * i), 70, &format!("{n} windows"));
                }
                has_no_jump(&l, t + after(140 * n as u64), 800, &format!("{n} windows at the end"));
            }
        }
    }

    #[test]
    fn cards_that_still_fit_glide_and_the_others_fade() {
        let t = Instant::now();
        let mut l = Line::new(7, CALM);
        l.go(1, t);
        l.arrive();
        // Of 0 (left), 1 (middle), 2 and 3 (right) only 3, 5 and 1 stay.
        let before = all(&l, t);
        l.reorder(vec![1, 3, 5], 0, false, &[], t);
        goes_on(&before, &l, t, "typed");
        has_no_jump(&l, t, 1000, "typed");
        let end = t + after(1200);
        assert!(l.moves(t) && !l.moves(end));
        l.tidy(end);
        assert!(l.change.is_none() && l.windows() == [1, 3, 5]);
        assert_eq!((l.place(1, end).unwrap().d, l.place(3, end).unwrap().d, l.place(0, end)), (0.0, 1.0, None));
    }

    #[test]
    fn a_letter_taken_back_turns_the_cards_around_without_a_jump() {
        for m in [CALM, SPRINGY] {
            for ms in [20, 60, 90, 140, 260] {
                let t = Instant::now();
                let mut l = Line::new(6, m);
                l.go(1, t);
                let first = t + after(40);
                l.reorder(vec![2, 4], 0, false, &[], first);
                has_no_jump(&l, first, ms, "typed");
                let back = first + after(ms);
                let before = all(&l, back);
                l.reorder((0..6).collect(), 0, true, &[], back);
                goes_on(&before, &l, back, "taken back");
                has_no_jump(&l, back, 1000, "taken back");
                assert_eq!(l.place(0, back + after(1200)).unwrap(), Place { d: 0.0, speed: -0.0, shows: 1.0, size: 1.0 });
            }
        }
    }

    #[test]
    fn a_closed_window_shrinks_away_and_the_others_close_up() {
        for n in 2..9usize {
            for k in 0..n {
                let t = Instant::now();
                let mut l = Line::new(n, CALM);
                l.go_to(k, t);
                l.arrive();
                let before = all(&l, t);
                let rest: Vec<usize> = (0..n).filter(|w| *w != k).collect();
                l.reorder(rest.clone(), if k < rest.len() { k } else { 0 }, true, &[k], t);
                let what = format!("{k} of {n}");
                goes_on(&before, &l, t, &what);
                has_no_jump(&l, t, 1000, &what);
                let half = l.place(k, t + after(80)).unwrap();
                assert!(half.size < 1.0 && half.size > CLOSED && half.shows < 1.0, "{what}: {half:?}");
                // Another one closes meanwhile: the first goes on shrinking.
                let (mid, next) = (t + after(80), rest[0]);
                l.reorder(rest[1..].to_vec(), 0, true, &[next], mid);
                assert!((l.place(k, mid).unwrap().size - half.size).abs() < 1e-3 && l.place(k, mid + after(40)).unwrap().size < half.size, "{what}");
            }
        }
    }

    #[test]
    fn a_number_goes_out_before_the_next_comes() {
        let t = Instant::now();
        let mut l = Line::new(12, CALM);
        assert_eq!((l.number(2, t), l.number(8, t), l.number(9, t)), (Some((2, 1.0)), Some((8, 1.0)), None));
        l.reorder((0..12).filter(|w| *w != 1).collect(), 0, true, &[1], t);
        assert_eq!((l.number(0, t), l.number(2, t)), (Some((0, 1.0)), Some((2, 1.0))));
        let end = t + after(1000);
        assert_eq!((l.number(0, end), l.number(2, end), l.number(9, end)), (Some((0, 1.0)), Some((1, 1.0)), Some((8, 1.0))));
        let mut last = l.number(2, t).unwrap();
        for i in 1..250 {
            let now = l.number(2, t + after(4 * i)).unwrap();
            assert!((now.1 - last.1).abs() < 0.1 && (now.0 == last.0 || now.1 < 0.1), "{last:?} {now:?}");
            last = now;
        }
        // While something is typed there are none.
        l.reorder(vec![3, 4], 0, false, &[], end);
        assert!(l.number(3, end).is_some() && l.number(3, end + after(1000)).is_none());
    }

    #[test]
    fn the_card_fits_any_screen() {
        for (w, h) in [(1707.0, 1067.0), (1366.0, 768.0), (910.0, 512.0), (3440.0, 1440.0), (1080.0, 1920.0)] {
            let (cw, ch) = card_size((w, h));
            assert!(cw < w * 0.5 && ch < h * 0.8, "{w}x{h}: {cw}x{ch}");
        }
    }
}
