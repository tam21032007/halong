//! Where everything of Start is (pure; DIP from the corner of its glass, and for
//! what scrolls from the beginning of the list).
//!
//! One sheet of glass: the field on top, a list below it, and a foot. With
//! something typed the list has the results, a card stands beside it, and the
//! foot has the keys that can be pressed.
//!
//! From Smooth (GPL-3.0-only), changed since.

use crate::layout::{RectF, RectI};
use crate::taskbar::geometry::{self, Side};

/// Inside the glass, and its corners.
pub const PAD: f32 = 18.0;
pub const RADIUS: f32 = 28.0;
pub const FIELD_H: f32 = 48.0;
const BELOW_FIELD: f32 = 12.0;
const ABOVE_FOOT: f32 = 10.0;
const FOOT_H: f32 = 40.0;
const WIDE: f32 = 640.0;

/// Headings: the first one, and those further down.
const HEAD_H: f32 = 30.0;
const NEXT_HEAD_H: f32 = 34.0;
pub const COLS: usize = 6;
pub const TILE_H: f32 = 92.0;
/// Rows of pins on view without scrolling, and of all apps: so that it is clear
/// that there is more below.
const PIN_ROWS: usize = 3;
const APP_ROWS: f32 = 2.4;
pub const RECENT_H: f32 = 48.0;
const RECENT_COLS: usize = 2;
const RECENT_APART: f32 = 6.0;
pub const MOST_RECENT: usize = 6;

const FOUND_WIDE: f32 = 800.0;
pub const FOUND_H: f32 = 50.0;
/// Rows of results on view, and how low the list can get.
pub const FOUND_ROWS: usize = 7;
const FOUND_LEAST: f32 = 300.0;
const HINTS_H: f32 = 20.0;
const ABOVE_HINTS: f32 = 12.0;
/// The card beside the results: its part of the width, how far it is from them,
/// what is on it always, and each line below.
const CARD_PART: f32 = 0.4;
const CARD_APART: f32 = 14.0;
const CARD_H: f32 = 198.0;
pub const LINE_H: f32 = 34.0;

/// Kept free of the screen: from both edges together, along and across.
pub const AWAY: f32 = 24.0;
/// Beside the apps it stays this far from the other edge, and floats where that
/// leaves less than this.
pub const FAR: f32 = 80.0;
const LOWEST: f32 = 420.0;

/// `r` drawn in by so much at its sides, and above and below.
pub fn inset(r: RectF, x: f32, y: f32) -> RectF {
    RectF { x: r.x + x, y: r.y + y, w: (r.w - 2.0 * x).max(0.0), h: (r.h - 2.0 * y).max(0.0) }
}

/// How much there is to show; nothing where the settings leave it out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub pins: usize,
    pub recent: usize,
    pub apps: usize,
}

/// The headings of the list, from the top down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    Pinned,
    Recent,
    Apps,
}

/// The list while nothing is typed, `w` wide.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    pub w: f32,
    pub n: Counts,
}

fn tile_rows(n: usize) -> usize {
    n.div_ceil(COLS)
}

impl Home {
    fn recent_top(&self) -> f32 {
        // Without a pin a line of words stands in their place.
        HEAD_H + tile_rows(self.n.pins).max(1) as f32 * TILE_H
    }

    fn recent_h(&self) -> f32 {
        if self.n.recent == 0 { 0.0 } else { NEXT_HEAD_H + self.n.recent.div_ceil(RECENT_COLS) as f32 * RECENT_H }
    }

    fn apps_top(&self) -> f32 {
        self.recent_top() + self.recent_h()
    }

    /// How high all of it is.
    pub fn total(&self) -> f32 {
        self.apps_top() + if self.n.apps == 0 { 0.0 } else { NEXT_HEAD_H + tile_rows(self.n.apps) as f32 * TILE_H }
    }

    pub fn heads(&self) -> Vec<(Head, RectF)> {
        let at = |y: f32, h: f32| RectF { x: 6.0, y, w: (self.w - 12.0).max(0.0), h };
        let mut all = vec![(Head::Pinned, at(0.0, HEAD_H))];
        if self.n.recent > 0 {
            all.push((Head::Recent, at(self.recent_top(), NEXT_HEAD_H)));
        }
        if self.n.apps > 0 {
            all.push((Head::Apps, at(self.apps_top(), NEXT_HEAD_H)));
        }
        all
    }

    fn tile(&self, top: f32, i: usize) -> RectF {
        let w = self.w / COLS as f32;
        RectF { x: (i % COLS) as f32 * w, y: top + (i / COLS) as f32 * TILE_H, w, h: TILE_H }
    }

    /// The cell of pin `i`.
    pub fn pin(&self, i: usize) -> RectF {
        self.tile(HEAD_H, i)
    }

    /// The cell of app `i` in "All apps".
    pub fn app(&self, i: usize) -> RectF {
        self.tile(self.apps_top() + NEXT_HEAD_H, i)
    }

    /// What was opened lately, number `i`: the place that lights up.
    pub fn recent(&self, i: usize) -> RectF {
        let w = (self.w - RECENT_APART * (RECENT_COLS - 1) as f32) / RECENT_COLS as f32;
        let (col, row) = ((i % RECENT_COLS) as f32, (i / RECENT_COLS) as f32);
        inset(RectF { x: col * (w + RECENT_APART), y: self.recent_top() + NEXT_HEAD_H + row * RECENT_H, w, h: RECENT_H }, 2.0, 2.0)
    }

    /// Which place a pin dragged to this point of the list takes.
    pub fn place_at(&self, x: f32, y: f32) -> usize {
        let col = ((x / (self.w / COLS as f32)).floor().max(0.0) as usize).min(COLS - 1);
        let row = ((y - HEAD_H) / TILE_H).floor().max(0.0) as usize;
        (row * COLS + col).min(self.n.pins.saturating_sub(1))
    }
}

/// The part of a tile's cell that lights up.
pub fn lit(cell: RectF) -> RectF {
    inset(cell, 4.0, 3.0)
}

/// The size of the glass while nothing is typed, in `room`.
pub fn home_size(n: Counts, room: (f32, f32)) -> (f32, f32) {
    let shown = Home { w: WIDE, n: Counts { pins: n.pins.min(PIN_ROWS * COLS), apps: 0, ..n } };
    let apps = if n.apps == 0 { 0.0 } else { NEXT_HEAD_H + APP_ROWS * TILE_H };
    let h = PAD + FIELD_H + BELOW_FIELD + shown.total() + apps + ABOVE_FOOT + FOOT_H + PAD;
    (WIDE.min(room.0), h.min(room.1))
}

/// The size with `n` results, one of which has at most `lines` lines on its card.
pub fn found_size(n: usize, lines: usize, room: (f32, f32)) -> (f32, f32) {
    let list = (n.min(FOUND_ROWS) as f32 * FOUND_H).max(CARD_H + lines as f32 * LINE_H).max(FOUND_LEAST);
    let h = PAD + FIELD_H + BELOW_FIELD + list + ABOVE_HINTS + HINTS_H + PAD;
    (FOUND_WIDE.min(room.0), h.min(room.1))
}

/// The largest either of them ever gets.
pub fn largest(room: (f32, f32)) -> [(f32, f32); 2] {
    let all = Counts { pins: PIN_ROWS * COLS, recent: MOST_RECENT, apps: 1 };
    [home_size(all, room), found_size(FOUND_ROWS, 8, room)]
}

/// What doesn't scroll.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub field: RectF,
    /// The list is seen through this.
    pub list: RectF,
    pub foot: RectF,
    /// Beside the results.
    pub card: Option<RectF>,
}

pub fn chrome(size: (f32, f32), typed: bool) -> Chrome {
    let all = inset(RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, PAD, PAD);
    let (foot_h, above) = if typed { (HINTS_H, ABOVE_HINTS) } else { (FOOT_H, ABOVE_FOOT) };
    let foot = RectF { y: all.y + all.h - foot_h, h: foot_h, ..all };
    let top = all.y + FIELD_H + BELOW_FIELD;
    let body = RectF { y: top, h: (foot.y - above - top).max(0.0), ..all };
    let mut c = Chrome { field: RectF { h: FIELD_H, ..all }, list: body, foot, card: None };
    if typed {
        let w = body.w * CARD_PART;
        c.card = Some(RectF { x: body.x + body.w - w, w, ..body });
        c.list.w = body.w - w - CARD_APART;
    }
    c
}

/// Result `i` in its list, `w` wide: the place that is framed and lights up.
pub fn found(i: usize, w: f32) -> RectF {
    inset(RectF { x: 0.0, y: i as f32 * FOUND_H, w, h: FOUND_H }, 0.0, 1.5)
}

/// The person at the left of the foot, and the three round buttons at its right:
/// settings, lock, power.
pub fn foot(foot: RectF) -> (RectF, [RectF; 3]) {
    const CELL: f32 = 40.0;
    const ROUND: f32 = 36.0;
    let me = RectF { w: 260.0_f32.min(foot.w - 3.0 * CELL), ..foot };
    let round = |n: f32| RectF { x: foot.x + foot.w - n * CELL + (CELL - ROUND) / 2.0, y: foot.y + (foot.h - ROUND) / 2.0, w: ROUND, h: ROUND };
    (me, [round(3.0), round(2.0), round(1.0)])
}

/// What is on the card.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// Room for the picture: of what is in a file, or of the app itself.
    pub picture: RectF,
    pub title: RectF,
    pub sub: RectF,
    pub button: RectF,
    /// Where the lines begin; as many as fit are drawn.
    lines: RectF,
}

pub fn card(r: RectF, file: bool) -> Card {
    let a = inset(r, 14.0, 16.0);
    let mut y = a.y;
    let mut cut = |h: f32, gap: f32| {
        let at = RectF { y, h, ..a };
        y += h + gap;
        at
    };
    let picture = cut(if file { 76.0 } else { 62.0 }, 10.0);
    let title = cut(24.0, 0.0);
    let sub = cut(20.0, 12.0);
    let button = cut(36.0, 0.0);
    Card { picture, title, sub, button, lines: RectF { y, h: (a.y + a.h - y).max(0.0), ..a } }
}

impl Card {
    /// Line `i`, if there is room for it.
    pub fn line(&self, i: usize) -> Option<RectF> {
        let y = self.lines.y + i as f32 * LINE_H + 2.0;
        (y + LINE_H - 2.0 <= self.lines.y + self.lines.h + 0.5).then_some(RectF { y, h: LINE_H - 2.0, ..self.lines })
    }
}

/// What the screen `screen` (px) has room for beside the dock's button (or the
/// dock itself) at `anchor`, `gap` from it (DIP).
pub fn room(anchor: RectI, screen: RectI, scale: f32, gap: f32, side: Side) -> (f32, f32) {
    let s = scale.max(0.1);
    let (w, h) = (screen.width() as f32 / s, screen.height() as f32 / s);
    let beside = |px: i32| (px as f32 / s - gap - (AWAY - 10.0)).max(200.0);
    match side {
        Side::Bottom => (w - AWAY, beside(anchor.top - screen.top)),
        Side::Top => (w - AWAY, beside(screen.bottom - anchor.bottom)),
        Side::Left => (beside(screen.right - anchor.right), h - AWAY),
        Side::Right => (beside(anchor.left - screen.left), h - AWAY),
    }
}

/// Whether Start can stand in the dock's row beside the apps, which leave `w` (DIP)
/// for it, its lower edge (or on a dock along the top its upper one) `along` px
/// from the far end of the screen: the room it has there. It never covers all of
/// the screen's height, or Windows would take it for a full-screen window.
pub fn room_beside(w: f32, along: i32, scale: f32) -> Option<(f32, f32)> {
    let h = along as f32 / scale.max(0.1) - FAR;
    (w >= WIDE && h >= LOWEST).then_some((w, h))
}

/// Glass of this size (DIP) in the middle over `anchor`, `gap` from it: where on
/// the screen it floats (px).
pub fn floats(anchor: RectI, size: (f32, f32), screen: RectI, scale: f32, gap: f32, side: Side) -> RectI {
    let px = |v: f32| (v * scale).round() as i32;
    geometry::beside(anchor, px(size.0), px(size.1), screen, px(gap), side)
}

/// All of `a` and all of `b`.
pub fn around(a: RectI, b: RectI) -> RectI {
    RectI { left: a.left.min(b.left), top: a.top.min(b.top), right: a.right.max(b.right), bottom: a.bottom.max(b.bottom) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// What an arrow key goes to from `from`: the closest row that way, and in it
/// what is straightest ahead. Sideways only within the same row.
pub fn nearest(rects: &[RectF], from: RectF, way: Way) -> Option<usize> {
    /// Rows this close together count as one.
    const SAME_ROW: f32 = 20.0;
    let middle = |r: &RectF| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let here = middle(&from);
    let look = |r: &RectF| {
        let there = middle(r);
        let (along, across) = match way {
            Way::Up => (from.y - (r.y + r.h), (there.0 - here.0).abs()),
            Way::Down => (r.y - (from.y + from.h), (there.0 - here.0).abs()),
            Way::Left => (from.x - (r.x + r.w), (there.1 - here.1).abs()),
            Way::Right => (r.x - (from.x + from.w), (there.1 - here.1).abs()),
        };
        let aside = matches!(way, Way::Left | Way::Right) && across >= (r.h + from.h) / 2.0;
        // Touching edges may overlap by a rounding.
        (along > -1.0 && !aside).then_some((along.max(0.0), across))
    };
    let all: Vec<(usize, (f32, f32))> = rects.iter().enumerate().filter_map(|(i, r)| Some((i, look(r)?))).collect();
    let closest = all.iter().map(|(_, (along, _))| *along).min_by(f32::total_cmp)?;
    all.iter().filter(|(_, (along, _))| *along <= closest + SAME_ROW).min_by(|a, b| a.1.1.total_cmp(&b.1.1)).map(|(i, _)| *i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: (f32, f32) = (1500.0, 1000.0);
    const ALL: Counts = Counts { pins: 14, recent: 6, apps: 40 };

    fn end(r: RectF) -> (f32, f32) {
        (r.x + r.w, r.y + r.h)
    }

    #[test]
    fn it_is_as_high_as_what_it_has_to_show() {
        // As in Smooth: 18 + 48 + 12 + the list + 10 + 40 + 18.
        let h = |n| home_size(n, ROOM).1 - 146.0;
        assert_eq!(h(ALL), 30.0 + 3.0 * 92.0 + 34.0 + 3.0 * 48.0 + 34.0 + 2.4 * 92.0);
        assert_eq!(h(Counts { recent: 0, ..ALL }), h(ALL) - 34.0 - 144.0, "nothing opened lately, or not wanted");
        assert_eq!(h(Counts { apps: 0, ..ALL }), h(ALL) - 34.0 - 2.4 * 92.0);
        assert_eq!(h(Counts::default()), 30.0 + 92.0, "room for the words about pinning");
        assert_eq!((h(Counts { pins: 60, ..ALL }), h(Counts { pins: 6, ..ALL })), (h(ALL), h(ALL) - 184.0), "three rows of pins at most");
        // A small screen: 768 px high at 150 %.
        assert_eq!(home_size(ALL, (886.0, 420.0)), (640.0, 420.0));
    }

    #[test]
    fn results_make_it_wider_and_as_high_as_the_longest_card() {
        assert_eq!(found_size(1, 0, ROOM), (800.0, 128.0 + 300.0));
        assert_eq!(found_size(7, 0, ROOM).1, 128.0 + 350.0);
        assert_eq!(found_size(20, 0, ROOM).1, found_size(7, 0, ROOM).1, "more than seven scroll");
        assert_eq!(found_size(7, 6, ROOM).1, 128.0 + 198.0 + 6.0 * 34.0);
        assert_eq!(found_size(7, 6, (600.0, 400.0)), (600.0, 400.0));
        let [home, found] = largest(ROOM);
        assert!(home.1 >= home_size(ALL, ROOM).1 && found.1 >= found_size(9, 7, ROOM).1);
    }

    #[test]
    fn the_list_has_all_the_room_between_field_and_foot() {
        let size = home_size(ALL, ROOM);
        let c = chrome(size, false);
        assert_eq!((c.field.y, c.field.h, c.list.y, c.list.w), (18.0, 48.0, 78.0, 604.0));
        assert_eq!((c.foot.y - end(c.list).1, end(c.foot).1), (10.0, size.1 - 18.0));
        let size = found_size(7, 4, ROOM);
        let c = chrome(size, true);
        let card = c.card.unwrap();
        assert_eq!((end(c.list).0 + 14.0, end(card).0), (card.x, size.0 - 18.0));
        assert_eq!((c.list.h, card.h, c.foot.h), (350.0, 350.0, 20.0));
        // Four lines fit on the card for which it was made that high, and no fifth.
        let on = super::card(card, true);
        assert!(on.line(3).is_some_and(|l| end(l).1 <= end(card).1) && on.line(4).is_none(), "{on:?}");
    }

    #[test]
    fn pins_what_was_opened_and_all_apps_follow_one_another() {
        let h = Home { w: 604.0, n: ALL };
        let heads = h.heads();
        assert_eq!(heads.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [Head::Pinned, Head::Recent, Head::Apps]);
        assert_eq!((h.pin(0).y, heads[1].1.y), (30.0, end(h.pin(13)).1));
        assert_eq!(heads[2].1.y, end(h.recent(5)).1 + 2.0);
        assert_eq!((h.app(0).y, h.total()), (end(heads[2].1).1, end(h.app(39)).1));
        assert_eq!((h.app(7).x, h.app(7).y - h.app(0).y), (h.pin(1).x, 92.0));
        assert!((h.recent(1).x - end(h.recent(0)).0 - 10.0).abs() < 1e-3, "two beside each other");
        let none = Home { w: 604.0, n: Counts { pins: 2, ..Counts::default() } };
        assert_eq!((none.heads().len(), none.total()), (1, 122.0));
    }

    #[test]
    fn a_dragged_pin_takes_the_place_it_is_over() {
        let h = Home { w: 600.0, n: ALL };
        assert_eq!((h.place_at(5.0, 40.0), h.place_at(305.0, 130.0)), (0, 9));
        assert_eq!(h.place_at(590.0, 300.0), 13, "after the last is the last");
        assert_eq!(h.place_at(-50.0, -20.0), 0);
    }

    #[test]
    fn it_floats_over_its_button_and_stays_on_the_screen() {
        let screen = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let button = RectI { left: 1200, top: 1530, right: 1260, bottom: 1590 };
        let at = floats(button, (640.0, 600.0), screen, 1.5, 10.0, Side::Bottom);
        assert_eq!((at.left + at.right, at.bottom), (2460, 1515));
        let wider = floats(button, (800.0, 500.0), screen, 1.5, 10.0, Side::Bottom);
        assert_eq!((wider.left + wider.right, wider.bottom), (2460, 1515), "the same edge and the same middle");
        let corner = floats(RectI { left: 12, right: 60, ..button }, (640.0, 600.0), screen, 1.5, 10.0, Side::Bottom);
        assert_eq!(corner.left, 15);
        assert_eq!(around(at, wider), RectI { top: at.top, ..wider });
        // It has room there: 768 px high at 150 %.
        let small = RectI { left: 0, top: 0, right: 1366, bottom: 768 };
        let button = RectI { left: 600, top: 700, right: 650, bottom: 760 };
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            let button = match side {
                Side::Top => RectI { top: 8, bottom: 68, ..button },
                Side::Left => RectI { left: 8, right: 68, ..button },
                Side::Right => RectI { left: 1298, right: 1358, ..button },
                Side::Bottom => button,
            };
            let room = room(button, small, 1.5, 10.0, side);
            let r = floats(button, found_size(7, 8, room), small, 1.5, 10.0, side);
            assert!(r.left >= 0 && r.top >= 0 && r.right <= small.right && r.bottom <= small.bottom, "{side:?}: {r:?}");
            assert!(r.right <= button.left || r.left >= button.right || r.bottom <= button.top || r.top >= button.bottom, "{side:?}: {r:?}");
        }
    }

    #[test]
    fn the_round_buttons_stand_at_the_right_end() {
        let c = chrome(home_size(ALL, ROOM), false);
        let (me, [settings, lock, power]) = foot(c.foot);
        assert!(end(me).0 < settings.x && settings.x < lock.x && lock.x < power.x);
        assert_eq!((end(power).0 + 2.0, power.w, lock.x - settings.x), (end(c.foot).0, 36.0, 40.0));
    }

    #[test]
    fn arrows_go_to_the_nearest_that_way() {
        let h = Home { w: 600.0, n: ALL };
        let mut all: Vec<RectF> = (0..8).map(|i| h.pin(i)).collect();
        // A wide row below the pins, and a button at the right end.
        all.push(RectF { x: 0.0, y: 220.0, w: 290.0, h: 34.0 });
        all.push(RectF { x: 460.0, y: 420.0, w: 40.0, h: 40.0 });
        let go = |from: usize, way| nearest(&all, all[from], way);
        assert_eq!((go(0, Way::Right), go(1, Way::Down), go(7, Way::Up)), (Some(1), Some(7), Some(1)));
        assert_eq!((go(6, Way::Down), go(0, Way::Up), go(0, Way::Left)), (Some(8), None, None));
        assert_eq!(go(5, Way::Right), None, "not down to what is further right");
        assert_eq!(go(5, Way::Down), Some(7), "nothing right below: the closest one");
        assert_eq!(go(8, Way::Down), Some(9));
    }
}
