//! What stands in a row of Settings and of the setup: cards, buttons, pickers,
//! chips and the styles of words. All of it is put together from the program's
//! one set of parts (`ui::parts`), in the theme's own shades. The light under the
//! pointer and the switches belong to the compositor, so nothing here asks where
//! the pointer is.

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use crate::config::Rgba;
use crate::layout::RectF;
use crate::ui::painter::{Painter, TextStyle};
use crate::ui::parts::{self, Kind};

/// Corners of a row, and from its edge to what is in it.
pub const R_CARD: f32 = 14.0;
pub const INSET: f32 = 16.0;
/// Buttons and pickers in a row.
pub const BUTTON_H: f32 = 32.0;
const SEG_H: f32 = 34.0;
/// Room on both sides of a cell's words.
const SEG_ROOM: f32 = 26.0;
/// How large a chip's picture is.
pub const PICTURE: f32 = 18.0;
const R_CHIP: f32 = 12.0;
/// How strongly a chosen chip takes the accent.
const CHOSEN: f32 = 0.24;

const GLYPH_CROSS: char = '\u{E711}';
const GLYPH_CHECK: char = '\u{E73E}';
const GLYPH_DOWN: char = '\u{E70D}';

/// What a row lies on.
pub fn card(p: &mut Painter, r: RectF) {
    p.round_rect(r, R_CARD, p.theme.card());
}

pub fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

/// A row's name.
pub fn name(p: &Painter) -> TextStyle {
    style(13.5, 400, p.theme.text)
}

/// What it does, below its name. Not fainter than this: small words on glass
/// couldn't be read.
pub fn hint(p: &Painter) -> TextStyle {
    style(12.0, 400, p.theme.dim())
}

/// How something stands, which looks the same.
pub fn said(p: &Painter) -> TextStyle {
    hint(p)
}

/// What came of something, for the colour of the words that say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Plain,
    Good,
    Trouble,
}

impl How {
    pub fn style(self, p: &Painter) -> TextStyle {
        match self {
            How::Plain => said(p),
            How::Good => style(12.0, 600, p.theme.good()),
            How::Trouble => style(12.0, 600, p.theme.warn()),
        }
    }
}

/// How wide `button` draws `label`.
pub fn button_w(p: &Painter, label: &str) -> f32 {
    parts::button_width(p, None, label)
}

/// A button at (`x`, `y`); returns where it is.
pub fn button(p: &mut Painter, x: f32, y: f32, label: &str) -> RectF {
    let b = RectF { x, y, w: button_w(p, label), h: BUTTON_H };
    parts::button(p, b, Kind::Normal, None, label);
    b
}

/// How wide a button is that opens a menu, for the widest of its choices.
pub fn pick_w(p: &Painter, labels: &[&str]) -> f32 {
    widest(p, labels, 13.0) + 52.0
}

/// A button that shows what is chosen, and opens a menu with the others.
pub fn pick(p: &mut Painter, r: RectF, label: &str) {
    p.round_rect(r, parts::round(r.h), p.theme.track());
    let st = style(13.0, 600, p.theme.text);
    p.text(label, RectF { x: r.x + 14.0, w: r.w - 44.0, ..r }, &st);
    p.icon(GLYPH_DOWN, RectF { x: r.x + r.w - 30.0, w: 20.0, ..r }, 11.0, p.theme.dim());
}

fn widest(p: &Painter, labels: &[&str], size: f32) -> f32 {
    let st = style(size, 600, p.theme.text);
    labels.iter().map(|l| p.text_width(l, &st).ceil()).fold(0.0, f32::max)
}

/// How wide `segments` draws these: every cell is as wide as the widest needs.
pub fn segments_width(p: &Painter, labels: &[&str]) -> f32 {
    (widest(p, labels, 12.5) + SEG_ROOM) * labels.len() as f32
}

/// One of several from `x`, centred on `cy`, with `chosen` raised; returns where
/// each can be pressed.
pub fn segments(p: &mut Painter, x: f32, cy: f32, labels: &[&str], chosen: Option<usize>) -> Vec<RectF> {
    let r = RectF { x, y: cy - SEG_H / 2.0, w: segments_width(p, labels), h: SEG_H };
    let items: Vec<(&str, bool)> = labels.iter().enumerate().map(|(i, l)| (*l, chosen == Some(i))).collect();
    let cells = parts::segments(p, r, &items);
    for ((label, on), cell) in items.iter().zip(&cells) {
        p.call(*cell, label, Some(*on));
    }
    cells
}

/// A choice among many, as a chip of a grid: `name`, and under it `sub` if any;
/// a chosen one is in the accent colour, with a tick.
pub fn chip(p: &mut Painter, r: RectF, name: &str, sub: Option<&str>, on: bool) {
    chip_as(p, r, 0.0, name, sub, on);
}

/// The same choice with a `picture` before its name; room is kept for one that
/// is missing, so the names stay in line.
pub fn picture_chip(p: &mut Painter, r: RectF, picture: Option<&ID2D1Bitmap1>, name: &str, sub: Option<&str>, on: bool) {
    chip_as(p, r, PICTURE + 8.0, name, sub, on);
    if let Some(b) = picture {
        p.crisp_image(b, RectF { x: r.x + 12.0, y: r.y + (r.h - PICTURE) / 2.0, w: PICTURE, h: PICTURE });
    }
}

fn chip_as(p: &mut Painter, r: RectF, lead: f32, name: &str, sub: Option<&str>, on: bool) {
    p.round_rect(r, R_CHIP, if on { p.theme.accent.alpha(CHOSEN) } else { p.theme.track() });
    let tick = if on { 22.0 } else { 0.0 };
    let words = RectF { x: r.x + 12.0 + lead, w: (r.w - 24.0 - lead - tick).max(0.0), ..r };
    let st = style(12.5, if on { 600 } else { 400 }, p.theme.text);
    match sub {
        Some(sub) => {
            p.text(name, RectF { y: r.y + r.h / 2.0 - 16.0, h: 17.0, ..words }, &st);
            p.text(sub, RectF { y: r.y + r.h / 2.0 + 1.0, h: 15.0, ..words }, &style(11.0, 400, p.theme.dim()));
        }
        None => p.text(name, words, &st),
    }
    if on {
        p.icon(GLYPH_CHECK, tick_cell(r), 12.0, p.theme.text);
    }
}

/// Where a chosen chip's tick goes: at its end, halfway down.
fn tick_cell(r: RectF) -> RectF {
    RectF { x: r.x + r.w - 30.0, w: 22.0, ..r }
}

/// A small × in `r`, which lights up as a round button.
pub fn cross(p: &mut Painter, r: RectF, size: f32) {
    let side = r.w.min(r.h) - 2.0;
    let round = RectF { x: r.x + (r.w - side) / 2.0, y: r.y + (r.h - side) / 2.0, w: side, h: side };
    p.light_as(round, side / 2.0);
    p.icon(GLYPH_CROSS, r, size, p.theme.dim());
}

/// Words of several lines, `w` wide: how high they are. Nothing is drawn.
pub fn lines_h(p: &Painter, s: &str, w: f32, st: &TextStyle) -> f32 {
    use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
    let Some(lines) = (!s.is_empty()).then(|| p.lines(s, w, st)).flatten() else { return 0.0 };
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { lines.GetMetrics(&mut m) }.map_or(0.0, |_| m.height.ceil())
}

/// Draws such words from (`x`, `y`) down.
pub fn lines(p: &mut Painter, s: &str, x: f32, y: f32, w: f32, st: &TextStyle) {
    if let Some(l) = p.lines(s, w, st) {
        p.say(RectF { x, y, w, h: st.size * 1.4 }, s);
        p.draw_lines(&l, x, y, st.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_chips_tick_sits_halfway_down_at_its_end() {
        let chip = RectF { x: 0.0, y: 100.0, w: 240.0, h: 48.0 };
        let t = tick_cell(chip);
        assert_eq!(t.y + t.h / 2.0, chip.y + chip.h / 2.0);
        assert!(t.x + t.w <= chip.x + chip.w);
    }

    #[test]
    fn a_long_line_takes_more_room_than_a_short_one() {
        crate::ui::painter::shot::take("widgets-lines", 300, 100, |p| {
            let st = hint(p);
            let one = lines_h(p, "Short", 280.0, &st);
            let more = lines_h(p, "Quite a lot of words, which can't stand on one line of this width", 200.0, &st);
            assert!(one > 10.0 && more >= 2.0 * one - 1.0, "{one} {more}");
            assert_eq!(lines_h(p, "", 200.0, &st), 0.0);
            // Every cell of a picker has room for the widest.
            let labels = ["A", "Quite a long one", "B"];
            let cells = segments(p, 0.0, 40.0, &labels, Some(1));
            assert!(cells.iter().all(|c| (c.w - cells[0].w).abs() < 0.01) && cells[2].x + cells[2].w <= segments_width(p, &labels));
        });
    }
}
