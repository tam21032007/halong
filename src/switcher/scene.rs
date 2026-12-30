//! All that moves in Alt+Tab, and in all windows at once (`grid`), pure: where
//! each picture, card, light and the dark behind them are at any moment. The
//! windows come from where they are on the screen into their cards, and go back
//! there; the chosen one flies to where its window will be. What is drawn on the
//! screen and what is drawn into the films (`film`) comes from here.
//!
//! One movement takes over from another by mixing: each has a number of its
//! own (`Way`), which begins at 0 and slowly, so whatever was moving goes on
//! moving, and nothing jumps or stops dead.
//!
//! All in DIP of the screen it shows on; other screens lie beside that.

use std::time::{Duration, Instant};

use smooth_motion::Motion;

use super::carousel::{Line, Spot, Way, bright, card_size, mix, near, picture, smooth, spot};
use super::grid::{self, Grid};
use crate::layout::RectF;
use crate::render::spring::Move;
use crate::taskbar::peek::fitted;

/// Less than this (DIP) from where it goes, a picture is there.
const THERE: f32 = 0.7;
/// A card that comes from nowhere (its window is minimised) starts this large.
const FROM_NOTHING: f32 = 0.8;
/// A window that takes long to come is waited for this long, its picture in
/// its place.
const MOST_WAIT: Duration = Duration::from_millis(450);

/// What is to be known of a window.
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    /// Where it is on the screen; `None` when minimised.
    pub at: Option<RectF>,
    /// How large its live picture is of itself; nothing where there is none.
    pub size: (f32, f32),
    /// How many are in front of it.
    pub depth: usize,
}

/// Where something goes, and that this may still change: a window that comes
/// back can turn out to be a little elsewhere.
#[derive(Clone, Copy, Debug)]
struct Aim {
    from: RectF,
    to: RectF,
    goes: Way,
}

impl Aim {
    fn at(to: RectF) -> Aim {
        Aim { from: to, to, goes: Way::at(1.0) }
    }

    fn now(&self, now: Instant) -> RectF {
        between(self.from, self.to, self.goes.value(now))
    }

    fn turn(&mut self, to: RectF, motion: &Motion, now: Instant) {
        *self = Aim { from: self.now(now), to, goes: Way::new((0.0, 0.0), 1.0, Move::Feedback, motion, now) };
    }
}

/// The chosen window's picture on its way there.
#[derive(Clone, Copy, Debug)]
struct Home {
    chosen: usize,
    goes: Way,
    aim: Aim,
    since: Instant,
    /// When the window came to the front.
    came: Option<Instant>,
    /// Windows moves it itself for so long after that.
    hold: Duration,
    /// How far everything had opened when it set out.
    opened: f32,
}

#[derive(Clone, Copy, Debug)]
enum Leaves {
    /// Nothing was chosen: every card goes back to its window.
    Back,
    Home(Home),
}

/// A card and its picture, as one piece.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    pub window: usize,
    /// How far from the middle its place in the row is.
    pub d: f32,
    /// How much it is the chosen one.
    pub near: f32,
    /// Its frame, with the title; and how much of that shows.
    pub card: Spot,
    pub frame: f32,
    /// How much darker it is than the chosen one, its picture too.
    pub dark: f32,
    /// Its number, and how much of that shows.
    pub number: Option<(usize, f32)>,
    pub picture: RectF,
    /// How much of the picture shows...
    pub shows: f32,
    /// ...and of the second one, over all other pictures: the chosen one's as
    /// it flies to its window.
    pub over: f32,
}

/// The light behind the chosen card. It goes over to the next with the row:
/// halfway there is as much of it behind each, and its colour is between theirs.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// The cards it is behind, and how much of it.
    pub behind: Vec<(Spot, f32)>,
    /// The windows whose colour it has, and how much of each.
    pub of: Vec<(usize, f32)>,
}

/// Everything at one moment.
#[derive(Clone, Debug, PartialEq)]
pub struct Moment {
    /// How far what is behind is darkened and blurred.
    pub dim: f32,
    /// Those furthest from the middle first.
    pub cards: Vec<Seen>,
    pub light: Option<Light>,
    /// How far the box with what is typed has come, and that nothing fits.
    pub words: f32,
    pub none: f32,
}

/// Where a window's card is once everything has opened.
struct Stands {
    d: f32,
    near: f32,
    bright: f32,
    card: Spot,
    /// The room for its picture.
    room: RectF,
    shows: f32,
}

pub struct Scene {
    /// Which windows there are in which order, and the chosen one; and where
    /// they stand, but for the grid.
    pub line: Line,
    /// All windows at once, instead of the row.
    grid: Option<Grid>,
    motion: Motion,
    screen: (f32, f32),
    /// -1 where the row runs from right to left.
    flip: f32,
    windows: Vec<Window>,
    /// In which layer each of them lies, and how many of those there are.
    layers: (Vec<usize>, usize),
    began: Instant,
    /// How far the cards are from their windows (0) to the row (1).
    opens: Way,
    words: Way,
    none: Way,
    leaves: Option<Leaves>,
    /// Since when the real windows take over from their pictures.
    hands_over: Option<Instant>,
}

pub fn between(a: RectF, b: RectF, t: f32) -> RectF {
    RectF { x: mix(a.x, b.x, t), y: mix(a.y, b.y, t), w: mix(a.w, b.w, t), h: mix(a.h, b.h, t) }
}

/// `r`, `k` times as large around its middle.
fn grown(r: RectF, k: f32) -> RectF {
    let (w, h) = (r.w * k, r.h * k);
    RectF { x: r.x + (r.w - w) / 2.0, y: r.y + (r.h - h) / 2.0, w, h }
}

/// How far the edges of one are from those of the other, at most.
fn apart(a: RectF, b: RectF) -> f32 {
    [a.x - b.x, a.y - b.y, a.x + a.w - b.x - b.w, a.y + a.h - b.y - b.h].into_iter().fold(0.0, |m, v| v.abs().max(m))
}

/// In which layer each window lies: 0 is what no other one covers any part of,
/// 1 what only those do, and so on.
fn layers(windows: &[Window]) -> Vec<usize> {
    let mut front_first: Vec<usize> = (0..windows.len()).collect();
    front_first.sort_by_key(|i| windows[*i].depth);
    let touches = |a: RectF, b: RectF| a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
    let mut layer = vec![0; windows.len()];
    for (n, i) in front_first.iter().enumerate() {
        let Some(at) = windows[*i].at else { continue };
        let over = front_first[..n].iter().filter(|o| windows[**o].at.is_some_and(|o| touches(o, at)));
        layer[*i] = over.map(|o| layer[*o] + 1).max().unwrap_or(0);
    }
    layer
}

/// The card around a picture that is at `now` instead of `usual`: they are one
/// piece wherever it is, the title right over it.
fn around(card: Spot, usual: RectF, now: RectF) -> Spot {
    let (k, r) = (now.w / usual.w.max(1.0), card.rect);
    Spot { rect: RectF { x: now.x + (r.x - usual.x) * k, y: now.y + (r.y - usual.y) * k, w: r.w * k, h: r.h * k }, scale: card.scale * k }
}

impl Scene {
    /// `n` windows, the first of them in the middle; nothing shows yet.
    pub fn new(n: usize, motion: Motion, now: Instant) -> Scene {
        let at = Way::at(0.0);
        Scene { line: Line::new(n, motion), grid: None, motion, screen: (0.0, 0.0), flip: 1.0, windows: Vec::new(), layers: (Vec::new(), 1), began: now, opens: at, words: at, none: at, leaves: None, hands_over: None }
    }

    /// It is about to show, on a screen this large: the row is where it goes,
    /// as nobody has seen it move.
    pub fn open(&mut self, screen: (f32, f32), rtl: bool, windows: Vec<Window>, now: Instant) {
        self.line.arrive();
        let layers = layers(&windows);
        let many = layers.iter().max().map_or(1, |most| most + 1);
        (self.screen, self.flip, self.windows, self.layers) = (screen, if rtl { -1.0 } else { 1.0 }, windows, (layers, many.max(2)));
        self.begin(now);
    }

    /// The same as a grid.
    pub fn open_all(&mut self, screen: (f32, f32), rtl: bool, windows: Vec<Window>, now: Instant) {
        let sizes: Vec<(f32, f32)> = windows.iter().map(|w| w.size).collect();
        self.grid = Some(Grid::new(&sizes, screen, rtl, self.line.order(), self.line.chosen(), self.motion));
        self.open(screen, rtl, windows, now);
    }

    pub fn is_grid(&self) -> bool {
        self.grid.is_some()
    }

    /// `by` windows further, or back.
    pub fn go(&mut self, by: i32, now: Instant) {
        self.line.go(by, now);
        self.light(now);
    }

    /// Straight to the window at this place.
    pub fn go_to(&mut self, place: usize, now: Instant) {
        self.line.go_to(place, now);
        self.light(now);
    }

    /// To the row above, or below. In the row of Alt+Tab that is the window
    /// before, or after.
    pub fn go_over(&mut self, down: bool, now: Instant) {
        let Some(g) = &self.grid else { return self.go(if down { 1 } else { -1 }, now) };
        let there = self.line.chosen().and_then(|w| g.beside(w, self.line.order(), down));
        if let Some(place) = there.and_then(|w| self.line.order().iter().position(|o| *o == w)) {
            self.go_to(place, now);
        }
    }

    fn light(&mut self, now: Instant) {
        let chosen = self.line.chosen();
        self.grid.iter_mut().for_each(|g| g.light(chosen, now));
    }

    /// Other windows are there from now on (`Line::reorder`).
    pub fn reorder(&mut self, order: Vec<usize>, at: usize, numbered: bool, closed: &[usize], now: Instant) {
        if let Some(g) = &mut self.grid {
            g.reorder(&order, closed, now);
        }
        self.line.reorder(order, at, numbered, closed, now);
        self.light(now);
    }

    /// Where window `w` stands now; `None` if it is nowhere.
    fn stands(&self, w: usize, now: Instant) -> Option<Stands> {
        if let Some(g) = &self.grid {
            let s = g.stands(w, now)?;
            let drawn = RectF { w: s.card.w / s.scale, h: s.card.h / s.scale, ..s.card };
            let of = |r: RectF| RectF { x: s.card.x + (r.x - s.card.x) * s.scale, y: s.card.y + (r.y - s.card.y) * s.scale, w: r.w * s.scale, h: r.h * s.scale };
            return Some(Stands { d: 0.0, near: s.lit, bright: 1.0, card: Spot { rect: s.card, scale: s.scale }, room: of(grid::picture(drawn)), shows: s.shows });
        }
        let place = self.line.place(w, now)?;
        let d = place.d * self.flip;
        let usual = spot(d, self.card(), self.middle());
        let card = Spot { rect: grown(usual.rect, place.size), scale: usual.scale * place.size };
        Some(Stands { d, near: near(d), bright: bright(d), card, room: picture(card), shows: place.shows })
    }

    /// The windows that may show now.
    fn there(&self) -> Vec<usize> {
        self.grid.as_ref().map_or_else(|| self.line.windows(), |g| g.windows().collect())
    }

    /// The windows set out now: drawing the cards may have taken a while.
    pub fn begin(&mut self, now: Instant) {
        self.began = now;
        self.opens = Way::new((0.0, 0.0), 1.0, Move::Follow, &self.motion, now);
    }

    /// Something is typed, and whether nothing fits it.
    pub fn typing(&mut self, typed: bool, none: bool, now: Instant) {
        for (way, on) in [(&mut self.words, typed), (&mut self.none, none)] {
            way.go(f32::from(u8::from(on)), if on { Move::Grow } else { Move::Shrink }, &self.motion, now);
        }
    }

    /// Nothing is chosen: the cards go back to their windows.
    pub fn go_back(&mut self, now: Instant) {
        self.leaves = Some(Leaves::Back);
        self.opens.go(0.0, Move::Sink, &self.motion, now);
    }

    /// The picture of window `chosen` flies to where that is, or will be; where
    /// nobody knows, it stays and fades. Windows moves the window itself for
    /// `hold` once it has come.
    pub fn go_home(&mut self, chosen: usize, to: Option<RectF>, hold: Duration, now: Instant) {
        let here = || self.moment(now).cards.iter().find(|c| c.window == chosen).map(|c| c.picture);
        let to = to.or_else(here).unwrap_or_default();
        let goes = Way::new((0.0, 0.0), 1.0, Move::Feedback, &self.motion, now);
        self.leaves = Some(Leaves::Home(Home { chosen, goes, aim: Aim::at(to), since: now, came: None, hold, opened: self.opens.value(now) }));
    }

    /// Something else begins: it is out of the way soon, wherever it is.
    pub fn hurry(&mut self, now: Instant) {
        self.hands_over.get_or_insert(now);
    }

    /// Once for each frame on the way out. `came`: the chosen window is in
    /// front; `real`: where it shows now.
    pub fn step(&mut self, came: bool, real: Option<RectF>, now: Instant) {
        let motion = self.motion;
        let ready = match &mut self.leaves {
            Some(Leaves::Home(h)) => {
                if came {
                    h.came.get_or_insert(now);
                }
                if let Some(r) = real.filter(|r| apart(*r, h.aim.to) > 0.5) {
                    h.aim.turn(r, &motion, now);
                }
                let since = |t: Instant| now.saturating_duration_since(t);
                h.came.is_some_and(|c| since(c) >= h.hold) || since(h.since) >= MOST_WAIT + h.hold
            }
            Some(Leaves::Back) => true,
            None => return,
        };
        if ready && self.hands_over.is_none() && self.is_there(now) {
            self.hands_over = Some(now);
        }
    }

    /// Every picture on its way out is where its window is.
    fn is_there(&self, now: Instant) -> bool {
        let cards = self.moment(now).cards;
        match &self.leaves {
            Some(Leaves::Home(h)) => cards.iter().filter(|c| c.window == h.chosen).all(|c| apart(c.picture, h.aim.to) < THERE),
            // What has no window to go to has faded by then.
            Some(Leaves::Back) => {
                self.opens.value(now) < 0.04 && cards.iter().filter(|c| c.shows > 0.004).all(|c| self.windows[c.window].at.is_none_or(|at| apart(c.picture, at) < THERE))
            }
            None => false,
        }
    }

    /// How far the real windows have taken over (0 to 1). The pictures lie
    /// right over them by then, so only what isn't the same fades: what was
    /// before the window all the time, its shadow, its corners.
    fn handed(&self, now: Instant) -> f32 {
        let Some(since) = self.hands_over else { return 0.0 };
        let takes = self.motion.content_out().as_secs_f32();
        if takes <= 0.0 { 1.0 } else { (now.saturating_duration_since(since).as_secs_f32() / takes).min(1.0) }
    }

    /// It is on its way out.
    pub fn leaves(&self) -> bool {
        self.leaves.is_some()
    }

    /// It has gone: nothing of it shows any more.
    pub fn is_over(&self, now: Instant) -> bool {
        self.leaves.is_some() && self.handed(now) >= 1.0
    }

    pub fn moves(&self, now: Instant) -> bool {
        let turns = self.grid.as_ref().map_or_else(|| self.line.moves(now), |g| g.moves(now));
        self.leaves() || turns || [self.opens, self.words, self.none].iter().any(|w| w.moves(now)) || self.come(now) < 1.0
    }

    /// How far the pictures have taken over from the real windows (0 to 1).
    fn come(&self, now: Instant) -> f32 {
        let takes = self.motion.content_out().as_secs_f32();
        if takes <= 0.0 { 1.0 } else { (now.saturating_duration_since(self.began).as_secs_f32() / takes).min(1.0) }
    }

    /// How much of the picture of window `w` shows as they take over, `far` (0
    /// to 1) along. They lie right over their windows then, so this can only be
    /// seen where something else is before those: that isn't covered at once.
    /// One layer comes after the other, or what is behind a window would show
    /// through its picture.
    fn taken_over(&self, w: usize, far: f32) -> f32 {
        let (layers, many) = &self.layers;
        smooth(far * *many as f32 - layers.get(w).copied().unwrap_or(0) as f32)
    }

    /// The chosen window's card in the row.
    pub fn card(&self) -> (f32, f32) {
        card_size(self.screen)
    }

    /// How large the card of window `w` is drawn.
    pub fn card_of(&self, w: usize) -> (f32, f32) {
        self.grid.as_ref().map_or_else(|| self.card(), |g| g.size(w))
    }

    pub fn screen(&self) -> (f32, f32) {
        self.screen
    }

    pub fn middle(&self) -> (f32, f32) {
        (self.screen.0 / 2.0, self.screen.1 / 2.0)
    }

    pub fn moment(&self, now: Instant) -> Moment {
        let open = self.opens.value(now);
        let opened = open.clamp(0.0, 1.0);
        let home = self.leaves.and_then(|l| match l {
            Leaves::Home(h) => Some((h.chosen, h.goes.value(now).clamp(0.0, 1.0), h.aim.now(now))),
            Leaves::Back => None,
        });
        let part = home.map_or(0.0, |(_, part, _)| part);
        // On the way home no frame comes that wasn't there yet.
        let framed_at = match &self.leaves {
            Some(Leaves::Home(h)) => opened.min(h.opened),
            _ => opened,
        };
        let (come, stays) = (self.come(now), 1.0 - self.handed(now));
        let mut lit = Vec::new();
        let mut cards: Vec<Seen> = Vec::new();
        for w in self.there() {
            let Some(place) = self.stands(w, now) else { continue };
            let flies = home.filter(|(chosen, ..)| *chosen == w);
            if place.shows < 0.004 && flies.is_none() {
                continue;
            }
            let (d, usual, win) = (place.d, place.card, self.windows.get(w).copied().unwrap_or_default());
            let pictured = win.size.0 > 0.0;
            let room = if pictured { fitted(win.size, place.room) } else { place.room };
            // In its card, on its way between that and its window, or growing
            // out of its place where there is no window to be seen.
            let (mut at, came, dark, mut shows) = match win.at.filter(|_| pictured) {
                // A darker picture is a fainter one, over black: only once they
                // are beside each other, or others would be seen through it.
                Some(window) => (between(window, room, open), smooth((framed_at - 0.5) / 0.45), smooth((opened - 0.92) / 0.08), self.taken_over(w, come)),
                None => (grown(room, mix(FROM_NOTHING, 1.0, open)), smooth(opened), 1.0, smooth(opened)),
            };
            let dark = (1.0 - place.bright) * dark;
            shows *= place.shows * (1.0 - dark);
            // Back over their windows they go as they came: the last layer first.
            let left = self.taken_over(w, stays);
            let (mut framed, mut over) = (place.shows * came * stays, 0.0);
            match (flies, home) {
                // The frame goes on the way, the picture gets there.
                (Some((_, part, to)), _) => {
                    at = between(at, to, part);
                    framed *= 1.0 - smooth(part / 0.5);
                    let rises = smooth(part / 0.4);
                    let both = (1.0 - (1.0 - shows) * (1.0 - rises)) * left;
                    over = rises * left;
                    // The one below makes up what the one over it lacks.
                    shows = if over < 1.0 { (1.0 - (1.0 - both) / (1.0 - over)).max(0.0) } else { 0.0 };
                }
                (None, Some(_)) => {
                    let still = 1.0 - smooth(part / 0.6);
                    (shows, framed) = (shows * left * still, framed * still);
                }
                (None, None) => shows *= left,
            }
            let card = around(usual, room, at);
            // In the grid the chosen card is lit, not what is behind it: that
            // would lie under its neighbours.
            if self.grid.is_none() {
                lit.push((w, place.near * framed, card));
            }
            let number = self.line.number(w, now).filter(|_| self.grid.is_none()).map(|(n, s)| (n, s * framed));
            let (shows, over) = if pictured { (shows, over) } else { (0.0, 0.0) };
            cards.push(Seen { window: w, d, near: place.near, card, frame: framed, dark, number, picture: at, shows, over });
        }
        let before = |c: &Seen| (home.is_some_and(|(chosen, ..)| chosen == c.window), -c.d.abs());
        cards.sort_by(|a, b| before(a).0.cmp(&before(b).0).then(before(a).1.total_cmp(&before(b).1)));
        let goes = 1.0 - smooth(part / 0.5);
        let typed = |w: &Way| w.value(now) * opened * goes * stays;
        // The dark is there before the pictures have left their windows far
        // behind, and goes as the last one lands: a window and its picture
        // beside each other are one too many.
        let dim = smooth(opened / 0.7) * (1.0 - smooth((part - 0.55) / 0.45)) * stays;
        Moment { dim, cards, light: light(lit), words: typed(&self.words), none: typed(&self.none) }
    }
}

/// The light, from the cards near the middle and how near they are.
fn light(mut of: Vec<(usize, f32, Spot)>) -> Option<Light> {
    of.retain(|(_, much, _)| *much > 0.0);
    let all: f32 = of.iter().map(|(_, much, _)| much).sum();
    if all < 0.004 {
        return None;
    }
    Some(Light { behind: of.iter().map(|(_, much, card)| (*card, much.min(1.0))).collect(), of: of.iter().map(|(w, much, _)| (*w, much / all)).collect() })
}

#[cfg(test)]
mod tests {
    use super::super::carousel::tests::{CALM, SPRINGY, STILL};
    use super::*;

    /// The screen this was made for: 1920 by 1080 at 125 %.
    const SCREEN: (f32, f32) = (1536.0, 864.0);
    const FULL: RectF = RectF { x: 0.0, y: 0.0, w: 1536.0, h: 816.0 };

    fn after(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn window(x: f32, y: f32, w: f32, h: f32) -> Window {
        Window { at: Some(RectF { x, y, w, h }), size: (w, h), depth: 1 }
    }

    /// A maximised one in front, one beside the middle, a minimised one with a
    /// picture and one without, one on the screen to the right, and more.
    fn windows() -> Vec<Window> {
        let mut all = vec![
            Window { at: Some(FULL), size: (FULL.w, FULL.h), depth: 0 },
            window(300.0, 90.0, 900.0, 620.0),
            Window { at: None, size: (1000.0, 700.0), depth: 0 },
            Window::default(),
            window(1700.0, 60.0, 1200.0, 800.0),
            window(40.0, 40.0, 500.0, 700.0),
        ];
        all.iter_mut().enumerate().for_each(|(i, w)| w.depth = i);
        all
    }

    #[test]
    fn what_is_covered_lies_in_a_later_layer() {
        // The second screen's window is behind nothing.
        assert_eq!(layers(&windows()), [0, 1, 0, 0, 0, 2]);
        // An order of its own, as with one always on top.
        let mut w = [window(0.0, 0.0, 100.0, 100.0), window(50.0, 50.0, 100.0, 100.0), window(149.0, 0.0, 50.0, 200.0), window(400.0, 0.0, 10.0, 10.0)];
        (w[0].depth, w[1].depth, w[2].depth, w[3].depth) = (2, 1, 0, 3);
        assert_eq!(layers(&w), [2, 1, 0, 0]);
    }

    #[test]
    fn nothing_covered_shows_through_as_pictures_and_windows_take_over() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        let see_through = |m: &Moment| {
            let shows = |w: usize| m.cards.iter().find(|c| c.window == w).map_or(0.0, |c| c.shows);
            // Of 1, behind 0, and of 5, behind both.
            (shows(1) * (1.0 - shows(0))).max(shows(5) * (1.0 - shows(0)).max(1.0 - shows(1)))
        };
        for i in 0..30 {
            assert!(see_through(&s.moment(t + after(4 * i))) < 0.01, "as it opens, {} ms", 4 * i);
        }
        let back = t + after(900);
        s.go_back(back);
        let mut some = false;
        // Until they are over their windows those beside the middle are darker.
        for i in 40..160 {
            let now = back + after(4 * i);
            s.step(false, None, now);
            some |= s.handed(now) > 0.2 && s.handed(now) < 0.8;
            assert!(see_through(&s.moment(now)) < 0.01, "on the way back, {} ms", 4 * i);
        }
        assert!(some && s.is_over(back + after(640)));
    }

    /// Alt+Tab as it opens: the window before the front one is chosen.
    fn opened(motion: Motion, now: Instant) -> Scene {
        let mut s = Scene::new(windows().len(), motion, now);
        s.line.go(1, now);
        s.open(SCREEN, false, windows(), now);
        s
    }

    /// Looks every 4 ms, for `ms`: everything that shows goes no faster than
    /// its springs can, changes its speed no harder, and appears nowhere at once.
    fn is_smooth(s: &mut Scene, from: Instant, ms: u64, what: &str) {
        let mut last: Vec<Moment> = Vec::new();
        for i in 0..=ms / 4 {
            let now = from + after(4 * i);
            if s.leaves.is_some() {
                s.step(true, None, now);
            }
            let m = s.moment(now);
            let at = format!("{what}, {} ms", 4 * i);
            if let Some(b) = last.last() {
                assert!((m.dim - b.dim).abs() < 0.09 && (m.words - b.words).abs() < 0.09, "{at}: the dark {} {}", b.dim, m.dim);
                for w in 0..windows().len() {
                    let of = |m: &Moment| m.cards.iter().find(|c| c.window == w).copied();
                    let shown = |c: Option<Seen>| c.map_or((0.0, 0.0), |c| (1.0 - (1.0 - c.shows) * (1.0 - c.over), c.frame));
                    let ((p, f), (q, g)) = (shown(of(b)), shown(of(&m)));
                    // One of three layers takes over from its windows within 27
                    // ms. And a card that goes over the seam of the ring fades
                    // as fast as it moves, also while all others go out.
                    let by = of(b).zip(of(&m)).map_or(0.02, |(x, y)| (x.d - y.d).abs());
                    let most = 0.25 + 3.1 * by;
                    assert!((p - q).abs() < most && (f - g).abs() < most, "{at}, window {w}: picture {p} to {q}, frame {f} to {g}");
                    let (Some(x), Some(y)) = (of(b), of(&m)) else { continue };
                    if p.max(f) < 0.02 || q.max(g) < 0.02 {
                        continue;
                    }
                    // From one screen to the other it is 2300 DIP; the quickest
                    // spring does no more than a third of its frequency a second.
                    let step = apart(x.picture, y.picture);
                    assert!(step < 110.0, "{at}, window {w} jumps by {step}: {x:?} {y:?}");
                    // Card and picture are one piece.
                    let of_card = |c: &Seen| ((c.picture.x - c.card.rect.x) / c.card.scale, (c.picture.y - c.card.rect.y) / c.card.scale, c.picture.w / c.card.scale);
                    let (a, b) = (of_card(&x), of_card(&y));
                    assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() + (a.2 - b.2).abs() < 0.05, "{at}, window {w}: {a:?} {b:?}");
                    if let Some(z) = last.len().checked_sub(2).and_then(|i| of(&last[i])).filter(|z| z.shows.max(z.over).max(z.frame) > 0.02) {
                        let (a, b) = (y.picture.x - x.picture.x, x.picture.x - z.picture.x);
                        assert!((a - b).abs() < 34.0, "{at}, window {w}: its speed goes from {b} to {a}");
                    }
                }
            }
            last.push(m);
        }
    }

    #[test]
    fn as_it_opens_every_picture_is_where_its_window_is_and_nothing_else_shows() {
        let t = Instant::now();
        let s = opened(CALM, t);
        let m = s.moment(t);
        assert_eq!((m.dim, m.light.clone(), m.words, m.none), (0.0, None, 0.0, 0.0));
        for c in &m.cards {
            assert_eq!((c.frame, c.shows), (0.0, 0.0), "{c:?}");
            if let Some(at) = windows()[c.window].at {
                assert_eq!(c.picture, at);
            }
        }
        // The front one's is there before those behind it, which it covers.
        let soon = s.moment(t + after(26));
        let shows = |w: usize| soon.cards.iter().find(|c| c.window == w).unwrap().shows;
        assert!(shows(0) > 0.9 && shows(1) < 0.1 && s.moment(t + after(80)).cards.iter().all(|c| c.shows > 0.9 || windows()[c.window].at.is_none()));
    }

    #[test]
    fn opening_is_smooth_and_ends_in_the_row() {
        for motion in [CALM, SPRINGY] {
            let t = Instant::now();
            let mut s = opened(motion, t);
            is_smooth(&mut s, t, 1000, "opening");
            let end = t + after(1000);
            let m = s.moment(end);
            assert!(!s.moves(end) && m.dim == 1.0);
            let c = m.cards.last().unwrap();
            assert_eq!((c.window, c.d, c.shows, c.frame, c.card), (1, 0.0, 1.0, 1.0, spot(0.0, card_size(SCREEN), (768.0, 432.0))));
            assert_eq!(m.light.unwrap().of, [(1, 1.0)]);
            // Most of it is over soon.
            let soon = s.moment(t + after(200));
            assert!(soon.dim > 0.99 && soon.cards.iter().find(|c| c.window == 1).unwrap().frame > 0.95);
        }
    }

    #[test]
    fn without_movement_everything_is_simply_there() {
        let t = Instant::now();
        let mut s = opened(STILL, t);
        let m = s.moment(t);
        assert!(!s.moves(t) && m.dim == 1.0 && m.cards.iter().all(|c| c.shows == 1.0 || c.d != 0.0 && c.dark > 0.0));
        s.go_home(1, windows()[1].at, Duration::ZERO, t);
        s.step(false, None, t);
        let m = s.moment(t);
        let c = m.cards.last().unwrap();
        assert_eq!((m.dim, c.window, c.over, c.picture), (0.0, 1, 1.0, windows()[1].at.unwrap()));
        assert!(!s.is_over(t), "the window isn't there yet");
        s.step(true, None, t + after(5));
        assert!(s.is_over(t + after(5)));
    }

    #[test]
    fn letting_go_ends_exactly_on_the_window_whenever_it_comes() {
        let maximised = FULL;
        for motion in [CALM, SPRINGY] {
            // After it has opened, right after that began, and in the middle of a glide.
            for (open, tab) in [(900, None), (0, None), (30, None), (90, None), (600, Some(60)), (600, Some(10)), (40, Some(40))] {
                for (chosen, to) in [(1, windows()[1].at.unwrap()), (2, maximised), (3, RectF { x: 100.0, y: 100.0, w: 700.0, h: 500.0 }), (4, windows()[4].at.unwrap()), (0, maximised)] {
                    let t = Instant::now();
                    let mut s = opened(motion, t);
                    let what = format!("{motion:?} window {chosen} after {open} ms and {tab:?}");
                    let mut now = t + after(open);
                    s.line.go_to(chosen, now);
                    if let Some(ms) = tab {
                        is_smooth(&mut s, now, ms, &what);
                        now += after(ms);
                    }
                    let (a, before) = (s.moment(now), s.line.chosen());
                    assert_eq!(before, Some(chosen));
                    s.go_home(chosen, Some(to), Duration::ZERO, now);
                    let b = s.moment(now);
                    assert_eq!((a.dim, a.cards.len()), (b.dim, b.cards.len().min(a.cards.len())), "{what}");
                    for c in &a.cards {
                        let d = b.cards.iter().find(|d| d.window == c.window).unwrap();
                        assert!(apart(c.picture, d.picture) < 1e-3 && (c.shows - d.shows).abs() < 1e-4 && c.frame == d.frame && c.dark == d.dark, "{what}: {c:?} {d:?}");
                    }
                    is_smooth(&mut s, now, 700, &what);
                    assert!(s.is_over(now + after(700)), "{what}");
                    let m = s.moment(now + after(350));
                    let c = m.cards.last().unwrap();
                    assert!(c.window == chosen && apart(c.picture, to) < THERE, "{what}: {c:?}");
                    let px = |v: f32| (v * 1.25).round();
                    let c = s.moment(now + after(700)).cards.last().unwrap().picture;
                    assert_eq!((px(c.x), px(c.y), px(c.w), px(c.h)), (px(to.x), px(to.y), px(to.w), px(to.h)), "{what}");
                }
            }
        }
    }

    #[test]
    fn on_the_way_home_the_picture_is_whole_and_the_rest_goes_out() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        let now = t + after(900);
        s.go_home(1, windows()[1].at, Duration::ZERO, now);
        let mut dim = 1.0;
        for i in 0..70 {
            let at = now + after(4 * i);
            s.step(true, None, at);
            let m = s.moment(at);
            let c = m.cards.last().unwrap();
            assert!(c.window == 1 && c.shows.max(c.over) == 1.0 || s.hands_over.is_some(), "{c:?}");
            assert!(m.dim <= dim);
            dim = m.dim;
        }
        assert!(s.moment(now + after(60)).dim > 0.9 && s.moment(now + after(150)).dim < 0.1, "the dark goes as it lands");
        let m = s.moment(now + after(110));
        assert!(m.cards.last().unwrap().frame == 0.0 && m.cards.iter().filter(|c| c.window != 1).all(|c| c.shows == 0.0) && m.light.is_none());
    }

    #[test]
    fn let_go_right_after_it_opened_no_frame_comes_any_more() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        let now = t + after(60);
        s.go_home(1, windows()[1].at, Duration::ZERO, now);
        assert!((0..100).all(|i| s.moment(now + after(4 * i)).cards.iter().filter(|c| windows()[c.window].at.is_some()).all(|c| c.frame < 0.05)));
    }

    #[test]
    fn a_window_that_takes_long_is_waited_for_but_not_for_ever() {
        let t = Instant::now();
        let go = |hold: Duration, came: Option<u64>| {
            let mut s = opened(CALM, t);
            s.go_home(1, windows()[1].at, hold, t + after(900));
            (0..400).find(|i| {
                let now = t + after(900 + 4 * i);
                s.step(came.is_some_and(|c| 4 * i >= c), None, now);
                s.is_over(now)
            })
        };
        let ms = |hold, came| go(Duration::from_millis(hold), came).map(|i| 4 * i).unwrap();
        assert!((250..420).contains(&ms(0, Some(0))), "{}", ms(0, Some(0)));
        assert!(ms(0, Some(400)) >= 400 && ms(0, None) >= 450 && ms(0, None) < 650, "it may never come");
        // One that was minimised is moved by Windows for a while.
        assert!(ms(250, Some(200)) >= 450);
    }

    #[test]
    fn a_window_that_turns_out_to_be_elsewhere_is_followed() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        let t = t + after(900);
        s.go_home(2, Some(FULL), Duration::ZERO, t);
        let real = RectF { x: 7.0, y: 0.0, w: 1500.0, h: 800.0 };
        let mut last: Option<RectF> = None;
        for i in 0..200 {
            let now = t + after(4 * i);
            s.step(i > 20, (i > 20).then_some(real), now);
            let c = s.moment(now).cards.last().unwrap().picture;
            assert!(last.is_none_or(|l| apart(l, c) < 60.0), "{i}");
            last = Some(c);
        }
        assert!(apart(last.unwrap(), real) < 0.01);
    }

    #[test]
    fn esc_takes_every_card_back_to_its_window() {
        for motion in [CALM, SPRINGY] {
            for (ms, tab) in [(900, false), (0, false), (20, false), (70, false), (160, false), (900, true)] {
                let t = Instant::now();
                let mut s = opened(motion, t);
                let mut now = t + after(ms);
                if tab {
                    s.line.go(1, now);
                    now += after(50);
                }
                let what = format!("{motion:?} back after {ms} ms, {tab}");
                let a = s.moment(now);
                s.go_back(now);
                assert_eq!(a, s.moment(now), "{what}");
                is_smooth(&mut s, now, 800, &what);
                assert!(s.is_over(now + after(800)), "{what}");
                let end = s.moment(now + after(800));
                for c in end.cards.iter().filter(|c| windows()[c.window].size.0 > 0.0) {
                    if let Some(at) = windows()[c.window].at {
                        assert!(apart(c.picture, at) < 0.6, "{what}: {c:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn gliding_typing_and_closing_in_the_middle_of_each_other_are_smooth() {
        for motion in [CALM, SPRINGY] {
            let t = Instant::now();
            let mut s = opened(motion, t);
            let mut now = t;
            let mut go = |s: &mut Scene, ms: u64, what: &str| {
                is_smooth(s, now, ms, what);
                now += after(ms);
                now
            };
            let at = go(&mut s, 60, "opening");
            s.line.go(1, at);
            let at = go(&mut s, 80, "tab while it opens");
            s.line.go(1, at);
            let at = go(&mut s, 50, "and again");
            s.line.go(-1, at);
            let at = go(&mut s, 70, "and back");
            s.line.reorder(vec![1, 4, 5], 0, false, &[], at);
            s.typing(true, false, at);
            let at = go(&mut s, 60, "typed");
            s.line.reorder((0..6).collect(), 0, true, &[], at);
            s.typing(false, false, at);
            let at = go(&mut s, 90, "taken back");
            s.line.reorder(vec![1, 2, 3, 4, 5], 0, true, &[0], at);
            let at = go(&mut s, 50, "closed");
            s.go_back(at);
            go(&mut s, 800, "esc");
        }
    }

    /// All windows at once, as they open: the front one is chosen.
    fn opened_all(motion: Motion, now: Instant) -> Scene {
        let mut s = Scene::new(windows().len(), motion, now);
        s.open_all(SCREEN, false, windows(), now);
        s
    }

    #[test]
    fn all_windows_open_from_where_they_are_and_go_back_there() {
        for motion in [CALM, SPRINGY] {
            let t = Instant::now();
            let mut s = opened_all(motion, t);
            for c in s.moment(t).cards {
                assert!(windows()[c.window].at.filter(|_| windows()[c.window].size.0 > 0.0).is_none_or(|at| apart(at, c.picture) < 1e-3));
            }
            is_smooth(&mut s, t, 900, "opening all");
            let rest = t + after(1000);
            let m = s.moment(rest);
            assert!(!s.moves(rest) && m.light.is_none() && m.cards.iter().all(|c| c.frame == 1.0 && c.dark == 0.0 && c.number.is_none() && (c.card.scale - 1.0).abs() < 1e-4));
            assert_eq!(m.cards.len(), windows().len(), "also those the row would hide");
            s.go(2, rest);
            is_smooth(&mut s, rest, 60, "chosen");
            s.go_back(rest + after(60));
            is_smooth(&mut s, rest + after(60), 800, "all go back");
            assert!(s.is_over(rest + after(860)));
        }
    }

    #[test]
    fn what_is_typed_and_closed_moves_all_windows_together_and_the_chosen_one_flies_home() {
        for motion in [CALM, SPRINGY] {
            let t = Instant::now();
            let mut s = opened_all(motion, t);
            is_smooth(&mut s, t, 120, "opening all");
            let mut now = t + after(120);
            for (order, closed, what) in [(vec![1, 4, 5], vec![], "typed"), ((0..6).collect(), vec![], "taken back"), (vec![0, 1, 2, 4, 5], vec![3], "closed")] {
                s.reorder(order, 0, true, &closed, now);
                is_smooth(&mut s, now, 90, what);
                now += after(90);
            }
            s.go_to(1, now);
            let (chosen, to) = (s.line.chosen().unwrap(), windows()[1].at.unwrap());
            assert_eq!(chosen, 1);
            s.go_home(chosen, Some(to), Duration::ZERO, now);
            is_smooth(&mut s, now, 700, "home from all");
            assert!(s.is_over(now + after(700)));
            let c = s.moment(now + after(350)).cards.last().copied().unwrap();
            assert!(c.window == chosen && apart(c.picture, to) < THERE, "{c:?}");
        }
    }

    #[test]
    fn up_and_down_change_the_row_and_in_alt_tab_the_window() {
        let t = Instant::now();
        let mut s = opened_all(STILL, t);
        s.go_over(true, t);
        let below = s.line.chosen().unwrap();
        assert!(s.stands(below, t).unwrap().card.rect.y > s.stands(0, t).unwrap().card.rect.y && s.stands(below, t).unwrap().near == 1.0);
        s.go_over(false, t);
        assert_eq!(s.line.chosen(), Some(0));
        s.go_over(false, t);
        assert_eq!(s.line.chosen(), Some(0), "nothing is above");
        let mut row = opened(STILL, t);
        row.go_over(true, t);
        assert_eq!(row.line.chosen(), Some(2));
    }

    #[test]
    fn the_light_goes_over_from_one_card_to_the_next() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        let begin = t + after(900);
        s.line.go(1, begin);
        let mut last = s.moment(begin).light.unwrap();
        let mut both = 0;
        for i in 1..150 {
            let l = s.moment(begin + after(4 * i)).light.unwrap();
            let all: f32 = l.behind.iter().map(|(_, much)| much).sum();
            assert!(all > 0.99 && all < 1.01, "it never goes out: {all}");
            let part = |l: &Light, w: usize| l.of.iter().find(|(x, _)| *x == w).map_or(0.0, |(_, much)| *much);
            assert!((part(&l, 1) - part(&last, 1)).abs() < 0.05, "nor does its colour");
            both += i32::from(part(&l, 1) > 0.1 && part(&l, 2) > 0.1);
            last = l;
        }
        assert!(both > 10 && last.of == [(2, 1.0)], "{both} {:?}", last.of);
    }

    #[test]
    fn something_else_that_begins_sends_the_last_flight_away_soon() {
        let t = Instant::now();
        let mut s = opened(CALM, t);
        s.go_home(1, windows()[1].at, Duration::ZERO, t);
        let now = t + after(60);
        s.hurry(now);
        is_smooth(&mut s, now, 100, "hurried");
        assert!(s.is_over(now + after(81)));
    }
}
