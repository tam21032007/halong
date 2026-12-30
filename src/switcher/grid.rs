//! All windows at once, in rows (pure): what three fingers up on a touchpad
//! open, in the place of Windows' Task View. All pictures are equally high and
//! each is as wide as its window is for that, so nothing is cut off; they are as
//! large as they can be with every one in sight, and nobody has to scroll.
//!
//! How high they are is settled as it opens. When windows close or don't fit
//! what is typed the others only move together: a card is drawn once.

use std::ops::Range;
use std::time::Instant;

use smooth_motion::Motion;

use super::carousel::{Way, mix};
use super::scene::between;
use crate::layout::RectF;
use crate::render::spring::Move;

/// Above a picture is its title, and around it some room.
pub const HEAD: f32 = 36.0;
pub const PAD: f32 = 8.0;
const GAP: f32 = 18.0;
/// Free at the sides, above (what is typed stands there) and below.
const SIDE: f32 = 48.0;
const ABOVE: f32 = 68.0;
const BELOW: f32 = 40.0;
/// Narrower or wider than this for its height no card is: a slim window's title
/// must be readable, and one over two screens leaves room for others.
const SHAPES: (f32, f32) = (0.62, 2.3);
/// For a window without a picture.
const USUAL: f32 = 1.5;
/// The picture of a single window is so much of the room for all.
const MOST: f32 = 0.62;
/// How large a card still is as it is gone after its window was closed.
const CLOSED: f32 = 0.6;

fn area((w, h): (f32, f32)) -> RectF {
    RectF { x: SIDE, y: ABOVE, w: (w - 2.0 * SIDE).max(1.0), h: (h - ABOVE - BELOW).max(1.0) }
}

/// How wide a window's picture is for its height.
fn shape((w, h): (f32, f32)) -> f32 {
    if w > 0.0 && h > 0.0 { (w / h).clamp(SHAPES.0, SHAPES.1) } else { USUAL }
}

/// The room for the picture in a card.
pub fn picture(card: RectF) -> RectF {
    RectF { x: card.x + PAD, y: card.y + HEAD, w: card.w - 2.0 * PAD, h: card.h - HEAD - PAD }
}

/// Puts cards into rows no wider than `most`, one after the other.
fn rows(widths: &[f32], most: f32) -> Vec<Range<usize>> {
    let mut all: Vec<Range<usize>> = Vec::new();
    let mut wide = 0.0;
    for (i, w) in widths.iter().enumerate() {
        match all.last_mut() {
            Some(row) if wide + GAP + w <= most + 0.01 => {
                row.end = i + 1;
                wide += GAP + w;
            }
            _ => {
                all.push(i..i + 1);
                wide = *w;
            }
        }
    }
    all
}

fn widths(shapes: &[f32], high: f32) -> Vec<f32> {
    shapes.iter().map(|s| s * high + 2.0 * PAD).collect()
}

/// How high the pictures can be with all of them in sight.
fn height(shapes: &[f32], room: RectF) -> f32 {
    let fits = |high: f32| {
        let w = widths(shapes, high);
        let n = rows(&w, room.w).len() as f32;
        w.iter().all(|w| *w <= room.w) && n * (high + HEAD + PAD) + (n - 1.0) * GAP <= room.h
    };
    let (mut low, mut high) = (8.0, room.h * MOST);
    if fits(high) {
        return high;
    }
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if fits(middle) { low = middle } else { high = middle }
    }
    low.floor()
}

/// The cards for pictures this high, in the middle of the room. No row is much
/// shorter than the others: the same number of them, but as narrow as that goes.
fn cards(shapes: &[f32], high: f32, room: RectF, rtl: bool) -> Vec<RectF> {
    let w = widths(shapes, high);
    let many = rows(&w, room.w).len();
    let (mut low, mut wide) = (0.0, room.w);
    for _ in 0..24 {
        let middle = (low + wide) / 2.0;
        if rows(&w, middle).len() <= many { wide = middle } else { low = middle }
    }
    let rows = rows(&w, wide);
    let card = high + HEAD + PAD;
    let all = rows.len() as f32 * (card + GAP) - GAP;
    let mut y = room.y + (room.h - all) / 2.0;
    let mut out = Vec::with_capacity(w.len());
    for row in rows {
        let long: f32 = w[row.clone()].iter().sum::<f32>() + GAP * (row.len() - 1) as f32;
        let mut x = room.x + (room.w - long) / 2.0;
        for w in &w[row] {
            // From right to left: the same, seen in a mirror.
            let left = if rtl { 2.0 * room.x + room.w - x - w } else { x };
            out.push(RectF { x: left.round(), y: y.round(), w: w.round(), h: card.round() });
            x += w + GAP;
        }
        y += card + GAP;
    }
    out
}

/// A window's card, on its way to its place.
#[derive(Clone, Copy, Debug)]
struct Tile {
    window: usize,
    from: RectF,
    to: RectF,
    goes: Way,
    shows: Way,
    /// How much it is the chosen one.
    lit: Way,
    closes: bool,
}

/// Where a card is, how much of it shows, and how much it is the chosen one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stands {
    pub card: RectF,
    /// How large it is of what it was drawn as: less only as it closes.
    pub scale: f32,
    pub shows: f32,
    pub lit: f32,
}

#[derive(Clone, Debug)]
pub struct Grid {
    tiles: Vec<Tile>,
    shapes: Vec<f32>,
    high: f32,
    room: RectF,
    rtl: bool,
    motion: Motion,
}

impl Grid {
    /// Windows with pictures of these sizes, on a screen this large; `order`: as
    /// they stand, `chosen`: which of them is lit at first.
    pub fn new(sizes: &[(f32, f32)], screen: (f32, f32), rtl: bool, order: &[usize], chosen: Option<usize>, motion: Motion) -> Grid {
        let (shapes, room): (Vec<f32>, _) = (sizes.iter().copied().map(shape).collect(), area(screen));
        let theirs: Vec<f32> = order.iter().map(|w| shapes[*w]).collect();
        let high = height(&theirs, room);
        let on = |yes: bool| Way::at(f32::from(u8::from(yes)));
        let tiles = order.iter().zip(cards(&theirs, high, room, rtl)).map(|(w, at)| Tile { window: *w, from: at, to: at, goes: on(true), shows: on(true), lit: on(chosen == Some(*w)), closes: false });
        Grid { tiles: tiles.collect(), shapes, high, room, rtl, motion }
    }

    /// Only these windows stand here from now on; `closed` are those that closed.
    pub fn reorder(&mut self, order: &[usize], closed: &[usize], now: Instant) {
        let theirs: Vec<f32> = order.iter().map(|w| self.shapes[*w]).collect();
        let cards = cards(&theirs, self.high, self.room, self.rtl);
        let motion = self.motion;
        for t in &mut self.tiles {
            let Some(i) = order.iter().position(|w| *w == t.window) else {
                t.closes |= closed.contains(&t.window);
                t.shows.go(0.0, Move::Shrink, &motion, now);
                continue;
            };
            // One that can't be seen is in its place at once, and comes there.
            let from = if t.shows.value(now) < 0.02 { cards[i] } else { between(t.from, t.to, t.goes.value(now)) };
            (t.from, t.to, t.goes) = (from, cards[i], Way::new((0.0, 0.0), 1.0, Move::Follow, &motion, now));
            t.shows.go(1.0, Move::Grow, &motion, now);
        }
    }

    /// Window `chosen` is the lit one.
    pub fn light(&mut self, chosen: Option<usize>, now: Instant) {
        for t in &mut self.tiles {
            t.lit.go(f32::from(u8::from(chosen == Some(t.window))), Move::Feedback, &self.motion, now);
        }
    }

    pub fn stands(&self, w: usize, now: Instant) -> Option<Stands> {
        let t = self.tiles.iter().find(|t| t.window == w)?;
        let (at, shows) = (between(t.from, t.to, t.goes.value(now)), t.shows.value(now).clamp(0.0, 1.0));
        let scale = if t.closes { mix(CLOSED, 1.0, shows) } else { 1.0 };
        let (w, h) = (at.w * scale, at.h * scale);
        Some(Stands { card: RectF { x: at.x + (at.w - w) / 2.0, y: at.y + (at.h - h) / 2.0, w, h }, scale, shows, lit: t.lit.value(now).clamp(0.0, 1.0) })
    }

    /// All windows that may show.
    pub fn windows(&self) -> impl Iterator<Item = usize> + '_ {
        self.tiles.iter().map(|t| t.window)
    }

    /// How large the card of window `w` is drawn: that never changes.
    pub fn size(&self, w: usize) -> (f32, f32) {
        self.tiles.iter().find(|t| t.window == w).map_or((1.0, 1.0), |t| (t.to.w, t.to.h))
    }

    pub fn moves(&self, now: Instant) -> bool {
        self.tiles.iter().any(|t| t.goes.moves(now) || t.shows.moves(now) || t.lit.moves(now))
    }

    /// The window in the row above that of `w`, or below: the one nearest to it.
    pub fn beside(&self, w: usize, order: &[usize], down: bool) -> Option<usize> {
        let middle = |t: &Tile| (t.to.x + t.to.w / 2.0, t.to.y + t.to.h / 2.0);
        let of = |w: usize| self.tiles.iter().find(|t| t.window == w).map(middle);
        let (x, y) = of(w)?;
        let far = |(ox, oy): (f32, f32)| ((oy - y).abs().round(), (ox - x).abs());
        let there = order.iter().filter_map(|o| Some((*o, of(*o)?))).filter(|(_, (_, oy))| if down { *oy > y + 1.0 } else { *oy < y - 1.0 });
        there.map(|(o, at)| (o, far(at))).min_by(|(_, a), (_, b)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))).map(|(o, _)| o)
    }
}

#[cfg(test)]
mod tests {
    use super::super::carousel::tests::{CALM, STILL};
    use super::*;
    use std::time::Duration;

    /// 1920 by 1080 at 125 %.
    const SCREEN: (f32, f32) = (1536.0, 864.0);

    fn sizes(n: usize) -> Vec<(f32, f32)> {
        [(1536.0, 816.0), (960.0, 620.0), (460.0, 700.0), (0.0, 0.0), (760.0, 560.0), (3000.0, 800.0), (300.0, 1000.0)].into_iter().cycle().take(n).collect()
    }

    fn grid(n: usize, motion: Motion) -> Grid {
        let order: Vec<usize> = (0..n).collect();
        Grid::new(&sizes(n), SCREEN, false, &order, Some(0), motion)
    }

    fn all(g: &Grid) -> Vec<RectF> {
        let now = Instant::now();
        g.windows().map(|w| g.stands(w, now).unwrap().card).collect()
    }

    #[test]
    fn every_window_is_in_sight_and_none_lies_on_another() {
        for n in 1..=40 {
            let cards = all(&grid(n, STILL));
            assert_eq!(cards.len(), n);
            for (i, a) in cards.iter().enumerate() {
                assert!(a.x >= SIDE - 1.0 && a.x + a.w <= SCREEN.0 - SIDE + 1.0, "{n} windows, {i}: {a:?}");
                assert!(a.y >= ABOVE - 1.0 && a.y + a.h <= SCREEN.1 - BELOW + 1.0, "{n} windows, {i}: {a:?}");
                assert!(cards[..i].iter().all(|b| a.x >= b.x + b.w || b.x >= a.x + a.w || a.y >= b.y + b.h || b.y >= a.y + a.h), "{n} windows, {i}");
            }
        }
    }

    #[test]
    fn few_windows_are_large_and_many_get_smaller() {
        let high = |n: usize| grid(n, STILL).high;
        assert!(high(1) > 400.0 && high(2) > 300.0 && high(6) > 190.0 && high(12) > 110.0, "{} {} {} {}", high(1), high(2), high(6), high(12));
        assert!((1..30).all(|n| high(n + 1) <= high(n)));
    }

    #[test]
    fn a_picture_keeps_the_shape_of_its_window() {
        let g = grid(5, STILL);
        let now = Instant::now();
        let of = |w: usize| picture(g.stands(w, now).unwrap().card);
        let (wide, slim) = (of(0), of(2));
        assert!((wide.w / wide.h - 1536.0 / 816.0).abs() < 0.03 && (slim.w / slim.h - 460.0 / 700.0).abs() < 0.03);
        assert!((wide.h - slim.h).abs() < 1.5, "all are equally high");
    }

    #[test]
    fn no_row_is_left_with_a_single_window_when_others_can_give_one() {
        let order: Vec<usize> = (0..8).collect();
        let g = Grid::new(&[(1600.0, 1000.0); 8], SCREEN, false, &order, None, STILL);
        let mut rows: Vec<(f32, usize)> = Vec::new();
        for c in all(&g) {
            match rows.last_mut() {
                Some(r) if r.0 == c.y => r.1 += 1,
                _ => rows.push((c.y, 1)),
            }
        }
        assert!(rows.len() > 1 && rows.iter().map(|r| r.1).max().unwrap() - rows.iter().map(|r| r.1).min().unwrap() <= 1, "{rows:?}");
    }

    #[test]
    fn from_right_to_left_it_is_the_same_in_a_mirror() {
        let order: Vec<usize> = (0..7).collect();
        let (a, b) = (grid(7, STILL), Grid::new(&sizes(7), SCREEN, true, &order, None, STILL));
        for (a, b) in all(&a).into_iter().zip(all(&b)) {
            assert!((a.x - (SCREEN.0 - b.x - b.w)).abs() <= 1.5 && a.y == b.y);
        }
    }

    #[test]
    fn as_windows_go_the_others_move_together_and_stay_as_large() {
        let t = Instant::now();
        let after = |ms: u64| t + Duration::from_millis(ms);
        let mut g = grid(9, CALM);
        let before: Vec<(f32, f32)> = (0..9).map(|w| g.size(w)).collect();
        let was = g.stands(5, t).unwrap();
        g.reorder(&[0, 1, 2, 3, 5, 6, 7, 8], &[4], t);
        assert!((g.stands(5, after(0)).unwrap().card.x - was.card.x).abs() < 0.5, "nothing jumps");
        assert!(g.moves(after(30)));
        let gone = g.stands(4, after(60)).unwrap();
        assert!(gone.shows < 1.0 && gone.scale < 1.0, "it shrinks as it goes");
        g.reorder(&[2, 5], &[], after(100));
        let end = after(3000);
        assert!(!g.moves(end) && (0..9).all(|w| g.size(w) == before[w]), "{before:?}");
        let shown: Vec<usize> = (0..9).filter(|w| g.stands(*w, end).unwrap().shows > 0.0).collect();
        assert_eq!(shown, [2, 5]);
        // What didn't fit and does again comes where it belongs.
        g.reorder(&[1, 2, 5], &[], end);
        let back = g.stands(1, end).unwrap();
        assert!(back.shows < 0.02 && back.card.x < g.stands(2, end + Duration::from_secs(3)).unwrap().card.x);
    }

    #[test]
    fn up_and_down_go_to_the_nearest_window_of_the_next_row() {
        let order: Vec<usize> = (0..8).collect();
        let g = Grid::new(&[(1600.0, 1000.0); 8], SCREEN, false, &order, None, STILL);
        let top = all(&g)[0].y;
        let first = order.iter().copied().filter(|w| all(&g)[*w].y == top).count();
        assert_eq!(g.beside(0, &order, true), Some(first));
        assert_eq!(g.beside(first, &order, false), Some(0));
        assert_eq!(g.beside(0, &order, false), None, "there is nothing above");
        assert_eq!(g.beside(0, &[0, 1], true), None, "what doesn't show can't be chosen");
    }

    #[test]
    fn the_light_goes_over_to_the_chosen_one() {
        let t = Instant::now();
        let mut g = grid(4, CALM);
        g.light(Some(2), t);
        let lit = |ms: u64| [0, 2].map(|w| g.stands(w, t + Duration::from_millis(ms)).unwrap().lit);
        assert_eq!(lit(0), [1.0, 0.0]);
        assert_eq!(lit(2000), [0.0, 1.0]);
    }
}
