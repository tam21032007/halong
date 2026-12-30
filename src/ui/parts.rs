//! The one set of parts everything is put together from: cards, buttons,
//! switches, sliders, pickers, fields, tick boxes, key caps, tiles, and what
//! stands on an empty page. They draw and say where what was drawn can be
//! clicked; the colours are the theme's (`config/shades.rs`).
//!
//! From Smooth (GPL-3.0-only), changed since.

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::curves::arc;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::room::{self, centred};

/// Corners: of a card, a row of a list, what is typed in or pressed (never more
/// than half its height), a picker and its cells, a tick box and a key cap.
pub const CARD: f32 = 16.0;
pub const ROW: f32 = 12.0;
pub const FIELD: f32 = 14.0;
pub const PICKER: f32 = 12.0;
pub const CELL: f32 = 9.5;
pub const TICK: f32 = 6.0;
pub const KEY: f32 = 6.0;
/// Of a wide tile, a small one, and a small picture (a part of its height).
pub const WIDE_TILE: f32 = 17.0;
pub const SMALL_TILE: f32 = 15.0;
pub const PICTURE: f32 = 0.26;

/// A switch as on a Mac: a pill, and a white knob that nearly fills its height.
pub const SWITCH: (f32, f32) = (42.0, 24.0);
pub const KNOB: f32 = SWITCH.1 / 2.0 - 2.0;
/// The hint of a shadow the knob casts: each of these circles lies so far below
/// it, is so much larger, and so dark.
pub const KNOB_SHADE: [(f32, f32, f32); 2] = [(0.5, 1.4, 0.07), (1.0, 0.5, 0.14)];
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
const BLACK: Rgba = Rgba(0, 0, 0, 0xFF);
/// A picker's cells are this far from its edge, and from each other.
const PICKER_PAD: f32 = 3.0;
/// What is kept free beside a cell's word, both sides together.
const CELL_PAD: f32 = 8.0;
/// The word in a cell, and how small it may get to fit.
const CELL_WORD: f32 = 12.5;
const CELL_WORD_MIN: f32 = 11.0;
const FIELD_PAD: f32 = 14.0;
/// How high the wide and the small tiles are.
pub const WIDE_TILE_H: f32 = 62.0;
pub const SMALL_TILE_H: f32 = 66.0;
/// The word on a small one, and how small it may get to fit.
const TILE_WORD: f32 = 10.8;
const TILE_WORD_MIN: f32 = 9.6;
/// What stays free beside it: as long as it gets no smaller than that, and at least.
const TILE_SIDE: f32 = 5.0;
const TILE_SIDE_MIN: f32 = 3.0;
/// The height of a key cap.
pub const KEY_H: f32 = 20.0;
/// How strongly a wide tile that is on takes the accent, and a row that is chosen.
const TILE_ON: f32 = 0.24;
pub const CHOSEN: f32 = 0.22;
/// How far the hand of a thin slider stays from its ends.
pub const THIN_HAND: f32 = 6.0;

const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_MORE: char = '\u{E76C}';

/// Of a panel's title and of what stands above a group of things.
const TITLE: f32 = 15.0;
const LABEL: f32 = 12.5;

fn words(size: f32, weight: u16, color: Rgba, align: Align) -> TextStyle {
    TextStyle { size, weight, color, align, ..TextStyle::default() }
}

/// What a button is among others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The one that is meant to be pressed.
    Primary,
    Normal,
    /// Only its words, until the pointer is on it.
    Quiet,
    /// It destroys or ends something.
    Bad,
}

pub fn card(p: &mut Painter, r: RectF) {
    p.round_rect(r, CARD, p.theme.card());
}

/// What a panel is called, and at its end something short about all of it.
pub fn title(p: &mut Painter, r: RectF, name: &str, right: &str) {
    let mut room = r;
    if !right.is_empty() {
        let st = words(LABEL, 400, p.theme.dim(), Align::Right);
        let w = (p.text_width(right, &st).ceil() + 1.0).min(r.w * 0.6);
        p.text(right, RectF { x: r.x + r.w - w, w, ..r }, &st);
        room.w = (room.w - w - 8.0).max(0.0);
    }
    p.text(name, room, &words(TITLE, 600, p.theme.text, Align::Left));
}

/// Stands above a group of things.
pub fn label(p: &mut Painter, r: RectF, name: &str) {
    p.text(name, RectF { x: r.x + 4.0, w: (r.w - 8.0).max(0.0), ..r }, &words(LABEL, 600, p.theme.dim(), Align::Left));
}

/// A ring around the middle of `r`, `part` of it (0 to 1) in `colour`.
pub fn dial(p: &mut Painter, r: RectF, radius: f32, width: f32, part: f32, colour: Rgba, track: Rgba) {
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    p.stroke(&arc(x, y, radius, 1.0), width, track);
    // Even a round end would show as a dot.
    if part > 0.005 {
        p.stroke(&arc(x, y, radius, part), width, colour);
    }
}

/// The corners of a button or field as high as this.
pub fn round(h: f32) -> f32 {
    (h / 2.0).min(FIELD)
}

/// How wide a button with these words wants to be.
pub fn button_width(p: &Painter, glyph: Option<char>, label: &str) -> f32 {
    let text = p.text_width(label, &words(13.0, 600, p.theme.text, Align::Left)).ceil();
    text + 28.0 + if glyph.is_some() { 22.0 } else { 0.0 }
}

/// A button, with a sign before its words or in their place.
pub fn button(p: &mut Painter, r: RectF, kind: Kind, glyph: Option<char>, label: &str) {
    let q = round(r.h);
    let ink = match kind {
        Kind::Primary => {
            p.round_rect(r, q, p.theme.accent);
            p.theme.on_accent()
        }
        Kind::Normal => {
            p.round_rect(r, q, p.theme.track());
            p.theme.text
        }
        Kind::Quiet => {
            p.light_as(r, q);
            p.theme.dim()
        }
        Kind::Bad => {
            p.round_rect(r, q, p.theme.bad().alpha(0.2));
            p.theme.bad()
        }
    };
    let st = words(13.0, 600, ink, Align::Center);
    match glyph {
        Some(g) if label.is_empty() => p.icon(g, r, 14.0, ink),
        Some(g) => {
            let w = (p.text_width(label, &st).ceil() + 23.0).min(r.w - 12.0);
            let row = centred(r, w, r.h);
            p.icon(g, RectF { w: 16.0, ..row }, 14.0, ink);
            p.text(label, RectF { x: row.x + 22.0, w: row.w - 22.0, ..row }, &TextStyle { align: Align::Left, ..st });
        }
        None => p.text(label, RectF { x: r.x + 8.0, w: r.w - 16.0, ..r }, &st),
    }
}

/// A round button that is only a sign.
pub fn icon_button(p: &mut Painter, r: RectF, glyph: char) {
    p.light_as(r, r.h / 2.0);
    p.icon(glyph, r, 15.0, p.theme.dim());
}

/// `a`, or `t` of the way on to `b`.
fn between(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let c = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Rgba(c(a.0, b.0), c(a.1, b.1), c(a.2, b.2), c(a.3, b.3))
}

/// Whether something is on: with its right end at `right`, in the middle of
/// `cy`. `at` is 0 for off and 1 for on. Where it is; the whole row it stands in
/// should be clickable.
///
/// Where the drawing's owner keeps the switches (`Painter::keep_switches`) this
/// draws nothing: the compositor shows them, and one that was flipped springs
/// over by itself. Who has no compositor draws the way over with `at` in between.
pub fn switch(p: &mut Painter, right: f32, cy: f32, at: f32) -> RectF {
    let r = RectF { x: right - SWITCH.0, y: cy - SWITCH.1 / 2.0, w: SWITCH.0, h: SWITCH.1 };
    p.tell_switch(r, at >= 0.5);
    let settled = [0.0, 1.0].contains(&at);
    if settled && p.keeps_switch(r, at == 1.0) {
        return r;
    }
    p.round_rect(r, r.h / 2.0, between(p.theme.track(), p.theme.accent, at.clamp(0.0, 1.0)));
    let x = r.x + r.h / 2.0 + (r.w - r.h) * at;
    for (down, more, dark) in KNOB_SHADE {
        p.circle(x, cy + down, KNOB + more, BLACK.alpha(dark));
    }
    p.circle(x, cy, KNOB, WHITE);
    r
}

/// A thick slider, filled up to the hand, with a sign in its start.
pub fn slider(p: &mut Painter, r: RectF, value: f32, glyph: Option<char>) {
    p.tell_level(r, value);
    let q = r.h / 2.0;
    p.round_rect(r, q, p.theme.track());
    let w = (r.h + (r.w - r.h) * value.clamp(0.0, 1.0)).max(r.h).min(r.w.max(r.h));
    p.round_rect(RectF { w, ..r }, q, p.theme.accent);
    if let Some(g) = glyph {
        p.icon(g, RectF { w: r.h, ..r }, (r.h * 0.44).min(17.0), p.theme.on_accent());
    }
}

/// What a slider at `r` stands at with the hand at `x`.
pub fn slid(r: RectF, x: f32) -> f32 {
    under_hand(r, r.h / 2.0, x)
}

/// Where the hand would be (0 to 1 along `r`) for this value: the other way
/// round, for what drags by the whole width.
pub fn along(r: RectF, value: f32) -> f32 {
    hand_at(r, r.h / 2.0, value)
}

/// The same two for a thin one.
pub fn thin_slid(r: RectF, x: f32) -> f32 {
    under_hand(r, THIN_HAND, x)
}

pub fn thin_along(r: RectF, value: f32) -> f32 {
    hand_at(r, THIN_HAND, value)
}

/// `end`: how far the hand stays from the ends.
fn under_hand(r: RectF, end: f32, x: f32) -> f32 {
    ((x - r.x - end) / (r.w - 2.0 * end).max(1.0)).clamp(0.0, 1.0)
}

fn hand_at(r: RectF, end: f32, value: f32) -> f32 {
    ((end + (r.w - 2.0 * end) * value.clamp(0.0, 1.0)) / r.w.max(1.0)).clamp(0.0, 1.0)
}

/// A thin bar `v` full (0 to 1).
pub fn bar(p: &mut Painter, r: RectF, v: f32, colour: Rgba) {
    p.progress(r, v, colour);
}

/// The same for words this wide: where they don't fit into cells of one width,
/// the longer ones get more of the room.
fn cells_for(r: RectF, wants: &[f32]) -> Vec<RectF> {
    let mut out = cells(r, wants.len());
    let Some(one) = out.first().map(|c| c.w) else { return out };
    if wants.iter().all(|w| w + CELL_PAD <= one) {
        return out;
    }
    let spare = (one * wants.len() as f32 - wants.iter().sum::<f32>()) / wants.len() as f32;
    let k = if spare < 0.0 { one * wants.len() as f32 / wants.iter().sum::<f32>().max(1.0) } else { 1.0 };
    let mut x = r.x + PICKER_PAD;
    for (c, want) in out.iter_mut().zip(wants) {
        *c = RectF { x, w: want * k + spare.max(0.0), ..*c };
        x += c.w + PICKER_PAD;
    }
    out
}

/// The cells of a picker with `n` of them.
pub fn cells(r: RectF, n: usize) -> Vec<RectF> {
    let a = r.inset(PICKER_PAD);
    let w = ((a.w - PICKER_PAD * n.saturating_sub(1) as f32) / n.max(1) as f32).max(0.0);
    (0..n).map(|i| RectF { x: a.x + (w + PICKER_PAD) * i as f32, w, ..a }).collect()
}

/// One of several: each with its words and whether it is chosen. Where each of
/// them can be clicked.
pub fn segments(p: &mut Painter, r: RectF, items: &[(&str, bool)]) -> Vec<RectF> {
    p.round_rect(r, PICKER, p.theme.well());
    // Smaller words before any of them is cut short, the same in all cells.
    let wide = |p: &Painter, size: f32| items.iter().map(|(l, _)| p.text_width(l, &words(size, 600, p.theme.text, Align::Center)).ceil()).collect::<Vec<_>>();
    let room = (r.w - PICKER_PAD * (items.len() + 1) as f32 - 6.0 * items.len() as f32).max(1.0);
    let size = (CELL_WORD * room / wide(p, CELL_WORD).iter().sum::<f32>().max(1.0)).clamp(CELL_WORD_MIN, CELL_WORD);
    let all = cells_for(r, &wide(p, size));
    for ((label, on), cell) in items.iter().zip(&all) {
        if *on {
            p.round_rect(*cell, CELL, p.theme.raised());
        }
        p.light_as(*cell, CELL);
        let (weight, ink) = if *on { (600, p.theme.text) } else { (400, p.theme.dim()) };
        p.text(label, RectF { x: cell.x + 2.0, w: (cell.w - 4.0).max(0.0), ..*cell }, &words(size, weight, ink, Align::Center));
    }
    all
}

/// One of several under each other, each as wide as the panel: the one that is
/// chosen has a tick. It says so to screen readers too.
pub fn choice(p: &mut Painter, r: RectF, name: &str, on: bool) {
    p.round_rect(r, ROW, if on { p.theme.accent.alpha(CHOSEN) } else { p.theme.card() });
    let mut a = RectF { x: r.x + 14.0, w: (r.w - 28.0).max(0.0), ..r };
    if on {
        p.icon(GLYPH_CHECK, RectF { x: a.x + a.w - 16.0, w: 16.0, ..a }, 13.0, p.theme.accent);
        a.w = (a.w - 24.0).max(0.0);
    }
    p.text(name, a, &words(13.0, if on { 600 } else { 400 }, p.theme.text, Align::Left));
    p.call(r, name, Some(on));
}

/// A thin line with a small hand on it, for each of many levels in a list.
pub fn thin_slider(p: &mut Painter, r: RectF, value: f32) {
    let value = value.clamp(0.0, 1.0);
    p.tell_level(r, value);
    let b = RectF { y: r.y + r.h / 2.0 - 3.0, h: 6.0, ..r };
    p.round_rect(b, 3.0, p.theme.track());
    p.round_rect(RectF { w: (b.w * value).max(6.0), ..b }, 3.0, p.theme.accent);
    let ink = between(p.theme.accent, p.theme.text, 0.35);
    p.circle(b.x + THIN_HAND + (b.w - 2.0 * THIN_HAND) * value, b.y + 3.0, 7.0, ink);
}

/// What is typed in: raised while it has the keyboard. The room for its text
/// (`Field::draw`), behind the sign.
pub fn field_box(p: &mut Painter, r: RectF, active: bool, glyph: Option<char>) -> RectF {
    p.round_rect(r, round(r.h), if active { p.theme.raised() } else { p.theme.well() });
    let mut a = RectF { x: r.x + FIELD_PAD, w: (r.w - 2.0 * FIELD_PAD).max(0.0), ..r };
    if let Some(g) = glyph {
        p.icon(g, RectF { w: 18.0, ..a }, 15.0, p.theme.dim());
        a.x += 26.0;
        a.w = (a.w - 26.0).max(0.0);
    }
    a
}

/// A tick box in the middle of `r`.
pub fn check(p: &mut Painter, r: RectF, done: bool) {
    let b = centred(r, 18.0, 18.0);
    p.tell_switch(b, done);
    if done {
        p.round_rect(b, TICK, p.theme.accent);
        p.icon(GLYPH_CHECK, b, 11.0, p.theme.on_accent());
    } else {
        p.round_rect_stroke(b, TICK, 1.6, p.theme.faint());
    }
}

/// A key of the keyboard, its top left corner at (`x`, `y`). How wide it is.
pub fn keycap(p: &mut Painter, x: f32, y: f32, label: &str) -> f32 {
    let st = words(11.0, 600, p.theme.dim(), Align::Center);
    let w = (p.text_width(label, &st).ceil() + 12.0).max(KEY_H);
    let r = RectF { x, y, w, h: KEY_H };
    p.round_rect(r, KEY, p.theme.track());
    p.text(label, r, &st);
    w
}

/// What stands where there is nothing yet: a sign, what that means, and what one
/// could do about it.
pub fn empty(p: &mut Painter, r: RectF, glyph: char, title: &str, sub: &str) {
    let w = (r.w - 40.0).max(0.0);
    let st = words(12.0, 400, p.theme.faint(), Align::Center);
    let lines = (p.text_width(sub, &st) / (w * 0.92).max(1.0)).ceil().clamp(1.0, 3.0);
    let a = centred(r, w, 62.0 + 16.0 * lines);
    p.icon(glyph, RectF { h: 26.0, ..a }, 22.0, p.theme.faint());
    p.text(title, RectF { y: a.y + 32.0, h: 20.0, ..a }, &words(13.0, 600, p.theme.dim(), Align::Center));
    p.text(sub, RectF { y: a.y + 52.0, h: 2.0 + 16.0 * lines, ..a }, &TextStyle { ellipsis: lines == 1.0, ..st });
}

/// In place of a picture that isn't there: the first letter of its name.
pub fn letter(p: &mut Painter, r: RectF, name: &str) {
    p.round_rect(r, r.h * PICTURE, p.theme.track());
    // Its whole name stands beside it.
    let st = words(r.h * 0.5, 600, p.theme.dim(), Align::Center);
    p.untold(|p| p.text(&first(name), r, &st));
}

fn first(name: &str) -> String {
    name.trim().chars().next().unwrap_or('?').to_uppercase().collect()
}

/// A tile that switches something and leads further.
#[derive(Clone, Copy, Debug)]
pub struct Wide<'a> {
    pub glyph: char,
    pub title: &'a str,
    /// What it is connected to, or how it stands.
    pub sub: &'a str,
    pub on: bool,
    /// There is more behind it: an arrow at its end.
    pub more: bool,
}

/// Draws it (62 high). Where its arrow can be clicked, on top of the tile itself.
pub fn wide_tile(p: &mut Painter, r: RectF, t: &Wide) -> Option<RectF> {
    p.round_rect(r, WIDE_TILE, if t.on { p.theme.accent.alpha(TILE_ON) } else { p.theme.card() });
    let sign = RectF { x: r.x + 11.0, y: r.y + (r.h - 36.0) / 2.0, w: 36.0, h: 36.0 };
    let (back, ink) = if t.on { (p.theme.accent, p.theme.on_accent()) } else { (p.theme.track(), p.theme.text) };
    p.circle(sign.x + 18.0, sign.y + 18.0, 18.0, back);
    p.icon(t.glyph, sign, 16.0, ink);
    let x = sign.x + 46.0;
    let mut a = RectF { x, w: (r.x + r.w - 11.0 - x).max(0.0), ..r };
    let arrow = t.more.then(|| {
        a.w = (a.w - 22.0).max(0.0);
        let b = RectF { x: a.x + a.w, w: 22.0, ..r };
        p.icon(GLYPH_MORE, b, 11.0, p.theme.dim());
        RectF { x: b.x - 6.0, w: r.x + r.w - b.x + 6.0, ..r }
    });
    let cy = r.y + r.h / 2.0;
    p.text(t.title, RectF { y: cy - 18.0, h: 18.0, ..a }, &words(13.0, 600, p.theme.text, Align::Left));
    p.text(t.sub, RectF { y: cy + 1.0, h: 16.0, ..a }, &words(11.5, 400, p.theme.dim(), Align::Left));
    arrow
}

/// A tile that is a switch or a button (66 high): a sign above a word.
pub fn small_tile(p: &mut Painter, r: RectF, glyph: char, label: &str, on: bool) {
    let (back, sign, ink) = if on {
        (p.theme.accent, p.theme.on_accent(), p.theme.on_accent())
    } else {
        (p.theme.card(), p.theme.text, p.theme.dim())
    };
    p.round_rect(r, SMALL_TILE, back);
    p.icon(glyph, RectF { y: r.y + 9.0, h: 24.0, ..r }, 17.0, sign);
    let st = words(TILE_WORD, 400, ink, Align::Center);
    tile_word(p, RectF { y: r.y + r.h - 25.0, h: 16.0, ..r }, label, st, TILE_WORD_MIN);
}

/// The word on a tile, on the line `r` from one side of it to the other. A long one
/// gets a little smaller first, down to `least`, then comes closer to the tile's
/// sides, and only then is it cut short.
pub fn tile_word(p: &mut Painter, r: RectF, label: &str, st: TextStyle, least: f32) {
    let size = tile_word_size(r.w, p.text_width(label, &st), st.size, least);
    p.text(label, room::inset(r, TILE_SIDE_MIN, 0.0), &TextStyle { size, ..st });
}

/// How large a word is on a tile `w` wide, that is `wide` in the size `most`.
fn tile_word_size(w: f32, wide: f32, most: f32, least: f32) -> f32 {
    (most * (w - 2.0 * TILE_SIDE).max(0.0) / wide.max(1.0)).clamp(least, most)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Theme;
    use crate::i18n::tr;
    use crate::ui::painter::shot;

    const R: RectF = RectF { x: 10.0, y: 20.0, w: 238.0, h: 38.0 };

    #[test]
    fn the_hand_on_a_slider_is_at_the_end_of_what_is_filled() {
        assert_eq!((slid(R, 0.0), slid(R, 29.0), slid(R, 129.0), slid(R, 229.0), slid(R, 900.0)), (0.0, 0.0, 0.5, 1.0, 1.0));
        for v in [0.0, 0.3, 0.5, 1.0] {
            assert!((slid(R, R.x + R.w * along(R, v)) - v).abs() < 1e-5, "{v}");
            assert!((thin_slid(R, R.x + R.w * thin_along(R, v)) - v).abs() < 1e-5, "{v}");
        }
        assert_eq!((thin_slid(R, 16.0), thin_slid(R, 242.0)), (0.0, 1.0));
        // One with no room at all.
        assert_eq!(slid(RectF { w: 38.0, ..R }, 29.0), 0.0);
    }

    #[test]
    fn a_long_word_on_a_tile_keeps_away_from_its_sides_before_it_gets_too_small() {
        let size = |wide: f32| tile_word_size(82.0, wide, TILE_WORD, TILE_WORD_MIN);
        assert_eq!((size(40.0), size(72.0)), (TILE_WORD, TILE_WORD), "all that fits stays as it is");
        assert!((74.0 * size(74.0) / TILE_WORD - 72.0).abs() < 0.01, "5 free on both sides");
        assert_eq!((size(90.0), size(900.0)), (TILE_WORD_MIN, TILE_WORD_MIN), "but no smaller than can be read");
        assert_eq!(tile_word_size(4.0, 50.0, TILE_WORD, TILE_WORD_MIN), TILE_WORD_MIN);
    }

    #[test]
    fn the_cells_of_a_picker_share_its_room() {
        let c = cells(RectF { x: 0.0, y: 0.0, w: 306.0, h: 36.0 }, 3);
        assert_eq!(c[0], RectF { x: 3.0, y: 3.0, w: 98.0, h: 30.0 });
        assert_eq!(c[2].x + c[2].w, 303.0);
        assert_eq!(c[1].x - c[0].x - c[0].w, 3.0);
        assert!(cells(R, 0).is_empty());
        // Words that don't fit into equal cells: the longer gets more, and all stay inside.
        let r = RectF { x: 10.0, y: 0.0, w: 209.0, h: 26.0 };
        assert_eq!(cells_for(r, &[20.0, 30.0]), cells(r, 2));
        for wants in [[52.0, 36.0, 34.0, 26.0], [90.0, 70.0, 60.0, 50.0]] {
            let c = cells_for(r, &wants);
            assert!(c[0].w > c[3].w && c[0].x == 13.0 && (c[3].x + c[3].w - 216.0).abs() < 0.01, "{c:?}");
            assert!(c.windows(2).all(|p| (p[1].x - p[0].x - p[0].w - 3.0).abs() < 0.01), "{c:?}");
        }
    }

    #[test]
    fn corners_are_never_rounder_than_half_the_height() {
        assert_eq!((round(20.0), round(28.0), round(48.0)), (10.0, 14.0, 14.0));
        assert_eq!((first(" notes"), first("łódź"), first("")), ("N".into(), "Ł".into(), "?".into()));
    }

    /// The colour at (`x`, `y`) of what `f` draws on black.
    fn seen(f: impl Fn(&mut Painter), points: &[(u32, u32)]) -> Vec<[u8; 3]> {
        let px = shot::drawn(&shot::device(), (260, 80), 1.0, (0, 0), Rgba(0, 0, 0, 0xFF), |p| f(p));
        points.iter().map(|(x, y)| { let i = ((y * 260 + x) * 4) as usize; [px[i + 2], px[i + 1], px[i]] }).collect()
    }

    #[test]
    fn a_switch_slides_from_quiet_to_the_accent() {
        let t = Theme::default();
        let accent = [t.accent.0, t.accent.1, t.accent.2];
        // The pill from 18 to 60: left and right end, and its middle.
        let at = |k: f32| seen(move |p| { switch(p, 60.0, 40.0, k); }, &[(22, 40), (56, 40), (39, 40)]);
        let (off, on, half) = (at(0.0), at(1.0), at(0.5));
        let white = [0xFF; 3];
        assert_eq!((off[0], on[1], half[2]), (white, white, white), "the knob at the left, at the right, and half way");
        assert!(off[1].iter().all(|v| v.abs_diff(t.track().3) <= 2), "{off:?}");
        assert_eq!(on[0], accent, "{on:?}");
        assert!(half[0][1] > off[1][1] && half[0][1] < accent[1], "{half:?}");
        // The knob leaves two all around it, and stays inside with its shadow.
        let edge = seen(|p| { switch(p, 60.0, 40.0, 1.0); }, &[(48, 31), (48, 29), (48, 51), (48, 53)]);
        assert_eq!(edge[0], white, "{edge:?}");
        assert!(edge[1][0] < 60 && edge[2][0] < 60 && edge[3] == [0; 3], "{edge:?}");
    }

    #[test]
    fn what_can_be_pressed_says_where_its_light_goes() {
        shot::drawn(&shot::device(), (400, 200), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            p.keep_shapes();
            let got = segments(p, R, &[("A", true), ("B", false)]);
            button(p, R, Kind::Quiet, None, "Later");
            icon_button(p, RectF { w: 32.0, h: 32.0, ..R }, '\u{E711}');
            let meant: Vec<_> = p.take_shapes().into_iter().filter(|s| s.meant).map(|s| (s.rect, s.radius)).collect();
            assert_eq!(meant, [(got[0], CELL), (got[1], CELL), (R, 14.0), (RectF { w: 32.0, h: 32.0, ..R }, 16.0)]);
            // The text of a field begins behind its sign.
            assert_eq!(field_box(p, R, false, None), RectF { x: 24.0, w: 210.0, ..R });
            assert_eq!(field_box(p, R, true, Some('\u{E721}')), RectF { x: 50.0, w: 184.0, ..R });
            let tile = RectF { x: 10.0, y: 20.0, w: 172.0, h: WIDE_TILE_H };
            let t = Wide { glyph: '\u{E701}', title: "Wi-Fi", sub: "Lighthouse", on: true, more: true };
            assert_eq!(wide_tile(p, tile, &t), Some(RectF { x: 143.0, w: 39.0, ..tile }));
            assert_eq!(wide_tile(p, tile, &Wide { more: false, ..t }), None);
            assert!(keycap(p, 0.0, 0.0, "Esc") > keycap(p, 0.0, 0.0, "V"));
            assert_eq!(keycap(p, 0.0, 0.0, "V"), KEY_H, "a letter's is as wide as it is high");
        });
    }

    #[test]
    fn a_reader_is_told_how_they_stand() {
        use crate::access::{Role, names};
        use crate::controls::panel::{CtlAction, Slider, TileId};
        use crate::ui::hit::{Action, HitRegion};
        let (mut said, mut hits) = (None, Vec::new());
        shot::drawn(&shot::device(), (400, 200), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            p.keep_said();
            let row = |y: f32| RectF { x: 0.0, y, w: 300.0, h: 40.0 };
            let mut hit = |rect: RectF, a: CtlAction, drag: bool| hits.push(HitRegion { rect, action: Action::Ctl(a), drag });
            // The whole row can be clicked, and the switch says how it stands,
            // also where the compositor shows it.
            p.keep_switches();
            p.text("Bluetooth", RectF { w: 200.0, ..row(0.0) }, &TextStyle::default());
            switch(p, 290.0, 20.0, 1.0);
            hit(row(0.0), CtlAction::Toggle(TileId::Bluetooth), false);
            p.text("Night light", RectF { x: 40.0, w: 200.0, ..row(50.0) }, &TextStyle::default());
            check(p, RectF { w: 40.0, ..row(50.0) }, false);
            hit(row(50.0), CtlAction::Toggle(TileId::NightLight), false);
            slider(p, row(100.0), 0.25, None);
            hit(row(100.0), CtlAction::Slider(Slider::Brightness), true);
            said = p.take_said();
        });
        let all = names::nodes(names::island(&hits, None, &|_| None), &said.unwrap(), |r| r);
        let all: Vec<_> = all.iter().map(|n| (n.name.as_str(), n.role)).collect();
        assert_eq!(all, [("Bluetooth", Role::Switch(true)), ("Night light", Role::Switch(false)), (tr("Brightness"), Role::Slider(0.25))]);
    }

    /// All of them, on glass: `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_parts() {
        use crate::config::palette;
        if let Some(l) = std::env::var("NP_LANG").ok().and_then(|c| crate::i18n::Lang::from_code(&c)) {
            crate::i18n::set(l);
        }
        let light = shot::is_light();
        // Smooth's pictures have a violet one.
        let theme: &'static Theme = Box::leak(Box::new(palette::glass(!light, Rgba(0x8B, 0x78, 0xFF, 0xFF))));
        shot::clear("parts", 800, 470, |p| {
            p.theme = theme;
            let at = |x: f32, y: f32, w: f32, h: f32| RectF { x, y, w, h };
            let glass = |p: &mut Painter, r: RectF| {
                let (top, bottom) = crate::render::glass::shades(theme.tint, !light);
                p.wash(r, 28.0, top, bottom, (r.x, r.y), (r.x, r.y + r.h));
                p.round_rect_stroke(r, 28.0, 1.0, crate::render::glass::rim(!light));
            };
            // As in docs/images of Smooth: quick settings.
            glass(p, at(10.0, 10.0, 384.0, 450.0));
            let tiles = [
                ('\u{E701}', tr("Wi-Fi"), "Lighthouse", true), ('\u{E702}', "Bluetooth", "Headphones", true),
                ('\u{E7F6}', tr("Sound"), "Headphones", true), ('\u{EC4A}', "Power", "Balanced", false),
            ];
            for (i, (glyph, title, sub, on)) in tiles.into_iter().enumerate() {
                let r = at(26.0 + 180.0 * (i % 2) as f32, 26.0 + 70.0 * (i / 2) as f32, 172.0, WIDE_TILE_H);
                wide_tile(p, r, &Wide { glyph, title, sub, on, more: true });
            }
            slider(p, at(26.0, 170.0, 352.0, 38.0), 0.7, Some('\u{E706}'));
            slider(p, at(26.0, 218.0, 352.0, 38.0), 0.63, Some('\u{E995}'));
            let small = [
                ('\u{EA8F}', tr("Do not disturb"), false), ('\u{EC0A}', tr("Energy saver"), false), ('\u{E706}', tr("Light"), true), ('\u{E8B9}', tr("Screenshot"), false),
                ('\u{E709}', tr("Airplane mode"), false), ('\u{E708}', tr("Night light"), false), ('\u{EC15}', tr("Cast"), false), ('\u{E7F4}', tr("Project"), false),
            ];
            for (i, (glyph, label, on)) in small.into_iter().enumerate() {
                small_tile(p, at(26.0 + 90.0 * (i % 4) as f32, 266.0 + 74.0 * (i / 4) as f32, 82.0, SMALL_TILE_H), glyph, label, on);
            }
            icon_button(p, at(296.0, 418.0, 32.0, 32.0), '\u{E72E}');
            icon_button(p, at(346.0, 418.0, 32.0, 32.0), '\u{E7E8}');
            bar(p, at(26.0, 431.0, 130.0, 6.0), 0.62, theme.accent);
            bar(p, at(166.0, 431.0, 90.0, 6.0), 0.95, theme.load(0.95));

            // And the rest, as they stand on Home and in Settings.
            glass(p, at(406.0, 10.0, 384.0, 450.0));
            let timer = at(424.0, 28.0, 348.0, 52.0);
            card(p, timer);
            button(p, at(436.0, 37.0, 70.0, 34.0), Kind::Normal, None, "5 min");
            button(p, at(512.0, 37.0, 74.0, 34.0), Kind::Quiet, None, "15 min");
            button(p, at(652.0, 37.0, 110.0, 34.0), Kind::Primary, Some('\u{F272}'), "Focus 25");
            segments(p, at(424.0, 90.0, 348.0, 36.0), &[(tr("Clipboard"), true), (tr("Todo"), false), (tr("Notifications"), false)]);
            for (k, (title, done)) in [("Design review", false), ("Call the bank", true)].into_iter().enumerate() {
                let r = at(424.0, 136.0 + 40.0 * k as f32, 348.0, 36.0);
                p.round_rect(r, 11.0, theme.card());
                check(p, at(434.0, r.y, 20.0, 36.0), done);
                let ink = if done { theme.faint() } else { theme.text };
                p.text(title, at(466.0, r.y, 200.0, 36.0), &words(13.0, 400, ink, Align::Left));
                p.text("16:30", at(690.0, r.y, 70.0, 36.0), &words(12.5, 600, theme.dim(), Align::Right));
            }
            let f = field_box(p, at(424.0, 220.0, 348.0, 40.0), false, Some('\u{E710}'));
            p.text("lunch 13:00", f, &words(13.0, 400, theme.faint(), Align::Left));
            let f = field_box(p, at(424.0, 268.0, 348.0, 40.0), true, Some('\u{E721}'));
            p.text("paint", f, &words(13.0, 400, theme.text, Align::Left));
            for (k, on) in [0.0, 0.5, 1.0].into_iter().enumerate() {
                switch(p, 470.0 + 56.0 * k as f32, 330.0, on);
            }
            letter(p, at(600.0, 312.0, 36.0, 36.0), "Notes");
            let mut x = 650.0;
            for key in ["Ctrl", "Enter", "V"] {
                x += keycap(p, x, 320.0, key) + 5.0;
            }
            for (k, c) in [theme.good(), theme.warn(), theme.bad()].into_iter().enumerate() {
                p.circle(766.0, 317.0 + 13.0 * k as f32, 4.5, c);
            }
            empty(p, at(424.0, 356.0, 348.0, 90.0), '\u{EA8F}', tr("Notifications"), tr("New notifications from your apps show up here"));
            p.stroke(&[windows::Foundation::Numerics::Vector2 { x: 424.0, y: 352.0 }, windows::Foundation::Numerics::Vector2 { x: 772.0, y: 352.0 }], 1.0, theme.line());
        });
    }
}
