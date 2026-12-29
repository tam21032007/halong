//! Going with the keyboard through what can be clicked: Tab from one to the
//! next, the arrows to the nearest place, and the ring around where one is.
//! Whoever draws knows nothing of it: it works on the places that are recorded
//! for the mouse anyway.
//!
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP};

use crate::layout::RectF;

/// How thick the ring is (DIP).
pub const LINE: f32 = 2.0;
/// Two drawings may put the same thing this far apart (DIP).
const NEARLY: f32 = 3.0;
/// Room kept beyond what is scrolled into view (DIP).
const EDGE: f32 = 6.0;
/// How far an arrow moves a slider that has no steps of its own.
pub const NUDGE: f32 = 0.05;

/// Whether `key` is held, as far as the messages have got.
pub fn is_held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// Which way an arrow goes: right and down are 1. In a right-to-left language
/// the drawing is mirrored, and its places are not.
pub fn arrow(key: VIRTUAL_KEY, mirrored: bool) -> Option<(f32, f32)> {
    let across = if mirrored { -1.0 } else { 1.0 };
    Some(match key {
        VK_LEFT => (-across, 0.0),
        VK_RIGHT => (across, 0.0),
        VK_UP => (0.0, -1.0),
        VK_DOWN => (0.0, 1.0),
        _ => return None,
    })
}

/// The one `by` further of `n`, round and round; from nowhere the first, or
/// the last going back.
pub fn step(now: Option<usize>, by: isize, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match now {
        Some(i) => (i as isize + by).rem_euclid(n as isize) as usize,
        None if by < 0 => n - 1,
        None => 0,
    })
}

/// The nearest of `all` from `here` in a direction (`arrow`), if there is any:
/// what is straight ahead comes before what is nearer but aside.
pub fn go(all: &[RectF], here: RectF, (dx, dy): (f32, f32)) -> Option<usize> {
    let middle = |r: RectF| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (hx, hy) = middle(here);
    let far = |r: RectF| {
        let (x, y) = middle(r);
        let (ox, oy) = (x - hx, y - hy);
        let (along, aside, half, off) = if dx != 0.0 {
            (ox * dx, (oy.abs() - (r.h + here.h) / 2.0).max(0.0), (r.w + here.w) / 2.0, oy.abs())
        } else {
            (oy * dy, (ox.abs() - (r.w + here.w) / 2.0).max(0.0), (r.h + here.h) / 2.0, ox.abs())
        };
        // From edge to edge; one that lies over it isn't beside it.
        let gap = along - half;
        (gap > -4.0 && along > 1.0).then(|| gap.max(0.0) + aside * 3.0 + off * 0.2)
    };
    all.iter().enumerate().filter_map(|(i, r)| Some((i, far(*r)?))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// Which of them can be clicked at all: not one that something drawn later
/// lies over completely.
pub fn uncovered(all: &[RectF]) -> Vec<usize> {
    let over = |a: RectF, b: RectF| a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h;
    (0..all.len()).filter(|&i| !all[i + 1..].iter().any(|later| over(*later, all[i]))).collect()
}

/// Where the ring is after a new drawing: around the same thing (the nearest,
/// if there are several), or around what stands in its place now (a switch
/// that was pressed does something else from then on).
pub fn again<T: PartialEq>(now: &[(RectF, T)], was: &(RectF, T)) -> Option<usize> {
    let away = |r: RectF| (r.x - was.0.x).abs() + (r.y - was.0.y).abs();
    let same = now.iter().enumerate().filter(|(_, (_, t))| *t == was.1).min_by(|a, b| away(a.1.0).total_cmp(&away(b.1.0)));
    let near = |a: f32, b: f32| (a - b).abs() <= NEARLY;
    let here = |r: RectF| near(r.x, was.0.x) && near(r.y, was.0.y) && near(r.w, was.0.w) && near(r.h, was.0.h);
    same.map(|(i, _)| i).or_else(|| now.iter().position(|(r, _)| here(*r)))
}

/// How far to scroll so that a thing `len` long at `at` is seen in a view that
/// begins at `from` and is `room` long: 0 when it is.
pub fn reveal((at, len): (f32, f32), (from, room): (f32, f32)) -> f32 {
    let before = at - EDGE - from;
    let after = at + len + EDGE - (from + room);
    // Longer than there is room for: its beginning.
    if before < 0.0 || len + 2.0 * EDGE > room { before } else { after.max(0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> RectF {
        RectF { x, y, w: 40.0, h: 20.0 }
    }

    const RIGHT: (f32, f32) = (1.0, 0.0);
    const LEFT: (f32, f32) = (-1.0, 0.0);
    const DOWN: (f32, f32) = (0.0, 1.0);
    const UP: (f32, f32) = (0.0, -1.0);

    #[test]
    fn tab_goes_round_and_begins_at_either_end() {
        assert_eq!((step(None, 1, 3), step(None, -1, 3)), (Some(0), Some(2)));
        assert_eq!((step(Some(2), 1, 3), step(Some(0), -1, 3)), (Some(0), Some(2)));
        assert_eq!(step(None, 1, 0), None);
    }

    #[test]
    fn an_arrow_goes_to_the_nearest_straight_ahead() {
        // Two rows of three, and one far below on the right.
        let all = [at(0.0, 0.0), at(50.0, 0.0), at(100.0, 0.0), at(0.0, 30.0), at(50.0, 30.0), at(100.0, 30.0), at(100.0, 200.0)];
        let from = |i: usize, way| go(&all, all[i], way);
        assert_eq!((from(0, RIGHT), from(1, LEFT), from(1, DOWN), from(4, UP)), (Some(1), Some(0), Some(4), Some(1)));
        assert_eq!((from(5, DOWN), from(3, DOWN)), (Some(6), Some(6)), "also the only one further down");
        assert_eq!((from(2, RIGHT), from(0, UP), from(0, LEFT)), (None, None, None), "nothing there");
        // A wide thing under narrow ones is below each of them.
        let wide = [at(0.0, 0.0), at(200.0, 0.0), RectF { x: 0.0, y: 30.0, w: 240.0, h: 20.0 }];
        assert_eq!((go(&wide, wide[1], DOWN), go(&wide, wide[2], UP)), (Some(2), Some(0)));
    }

    #[test]
    fn arrows_are_turned_around_where_the_drawing_is() {
        assert_eq!((arrow(VK_LEFT, false), arrow(VK_LEFT, true)), (Some(LEFT), Some(RIGHT)));
        assert_eq!((arrow(VK_DOWN, false), arrow(VK_DOWN, true)), (Some(DOWN), Some(DOWN)));
        assert_eq!(arrow(VIRTUAL_KEY(0x20), false), None);
    }

    #[test]
    fn what_lies_under_something_else_is_left_out_but_a_card_with_a_button_is_not() {
        let card = RectF { x: 0.0, y: 0.0, w: 200.0, h: 100.0 };
        assert_eq!(uncovered(&[card, at(10.0, 10.0)]), [0, 1]);
        assert_eq!(uncovered(&[at(10.0, 10.0), card]), [1], "a page drawn over it");
        assert_eq!(uncovered(&[card, card]), [1], "recorded twice");
    }

    #[test]
    fn the_ring_stays_where_it_was_when_everything_is_drawn_again() {
        let now = [(at(0.0, 0.0), "pin"), (at(50.0, 0.0), "delete"), (at(50.0, 30.0), "delete")];
        assert_eq!(again(&now, &(at(50.0, 34.0), "delete")), Some(2), "the nearest of two");
        assert_eq!(again(&now, &(at(1.0, 0.0), "unpin")), Some(0), "pressed, it does the opposite now");
        assert_eq!(again(&now, &(at(0.0, 60.0), "gone")), None);
    }

    #[test]
    fn what_is_out_of_sight_is_scrolled_to_and_no_further() {
        let view = (100.0, 200.0);
        assert_eq!(reveal((150.0, 40.0), view), 0.0);
        assert_eq!(reveal((280.0, 40.0), view), 26.0, "with a little room below");
        assert_eq!(reveal((90.0, 40.0), view), -16.0);
        assert_eq!(reveal((150.0, 400.0), view), 44.0, "too long: its beginning");
    }
}
