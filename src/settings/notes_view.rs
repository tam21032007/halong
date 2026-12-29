//! The What's new page in Settings: the versions to choose from as chips, and
//! the chosen one's notes under them on a card, as on its release page.

use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout};

use super::notes::{Block, Release};
use super::widgets::{self, INSET};
use crate::config::Rgba;
use crate::i18n::trf;
use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotesHit {
    /// Show this version's notes (its place in the list).
    Version(usize),
}

const CHIP_H: f32 = 32.0;
const CHIP_GAP: f32 = 8.0;
/// Room beside a chip's words, and for the chosen one's tick.
const CHIP_ROOM: f32 = 28.0;
const CHIP_TICK: f32 = 22.0;
/// From the chips to the card.
const CARD_GAP: f32 = 18.0;
/// Inside the card, above the first line and below the last.
const PAD_Y: f32 = 20.0;
/// How far each level of a list goes in, and the room for its bullet.
const INDENT: f32 = 18.0;
const BULLET_W: f32 = 16.0;

/// One laid-out line or paragraph of the notes.
struct Piece {
    x: f32,
    y: f32,
    lines: IDWriteTextLayout,
    color: Rgba,
    /// A point of a list: a bullet goes before its first line.
    bullet: Option<TextStyle>,
}

/// Draws the chips from `y` and the notes of `releases[shown]` under them,
/// `w` wide. The height it took.
pub fn draw(p: &mut Painter, x: f32, y: f32, w: f32, releases: &[Release], shown: usize, hits: &mut Vec<(RectF, NotesHit)>) -> f32 {
    let top = y;
    let y = chips(p, x, y, w, releases, shown, hits);
    let Some(release) = releases.get(shown) else { return y - top };
    let y = y + CARD_GAP;
    let (pieces, height) = lay_out(p, release, w - 2.0 * INSET);
    let card = RectF { x, y, w, h: height + 2.0 * PAD_Y };
    widgets::card(p, card);
    let (left, first) = (x + INSET, y + PAD_Y);
    for piece in &pieces {
        if let Some(st) = &piece.bullet {
            let line = st.size * 1.4;
            p.text("•", RectF { x: left + piece.x - BULLET_W, y: first + piece.y, w: BULLET_W, h: line }, st);
        }
        p.draw_lines(&piece.lines, left + piece.x, first + piece.y, piece.color);
    }
    card.y + card.h - top
}

/// How tall `draw` makes it.
pub fn height(p: &Painter, w: f32, releases: &[Release], shown: usize) -> f32 {
    let chips = chip_places(p, 0.0, 0.0, w, releases, shown).last().map_or(0.0, |r| r.y + r.h);
    releases.get(shown).map_or(chips, |r| chips + CARD_GAP + lay_out(p, r, w - 2.0 * INSET).1 + 2.0 * PAD_Y)
}

/// The versions as chips, as many in a line as fit.
fn chip_places(p: &Painter, x: f32, y: f32, w: f32, releases: &[Release], shown: usize) -> Vec<RectF> {
    let (mut cx, mut cy) = (x, y);
    let mut out = Vec::with_capacity(releases.len());
    for (i, r) in releases.iter().enumerate() {
        // As `widgets::chip` draws it: the chosen one bold, with its tick.
        let on = i == shown;
        let cw = p.text_width(&r.version, &widgets::style(12.5, if on { 600 } else { 400 }, p.theme.text)).ceil() + CHIP_ROOM + if on { CHIP_TICK } else { 0.0 };
        if cx > x && cx + cw > x + w {
            (cx, cy) = (x, cy + CHIP_H + CHIP_GAP);
        }
        out.push(RectF { x: cx, y: cy, w: cw, h: CHIP_H });
        cx += cw + CHIP_GAP;
    }
    out
}

/// Draws them; where the next thing goes.
#[allow(clippy::too_many_arguments)]
fn chips(p: &mut Painter, x: f32, y: f32, w: f32, releases: &[Release], shown: usize, hits: &mut Vec<(RectF, NotesHit)>) -> f32 {
    let places = chip_places(p, x, y, w, releases, shown);
    for (i, (r, chip)) in releases.iter().zip(&places).enumerate() {
        widgets::chip(p, *chip, &r.version, None, i == shown);
        hits.push((*chip, NotesHit::Version(i)));
    }
    places.last().map_or(y, |r| r.y + r.h)
}

/// The version's lines, laid out `w` wide from the top: the title, its date,
/// then every block. The pieces, and how tall they are together.
fn lay_out(p: &Painter, r: &Release, w: f32) -> (Vec<Piece>, f32) {
    let t = p.theme;
    let style = |size: f32, weight: u16, color: Rgba| TextStyle { size, weight, color, align: Align::Left, ..TextStyle::default() };
    let mut pieces = Vec::new();
    let mut y = 0.0;
    let mut add = |text: &str, st: TextStyle, indent: f32, before: f32, bullet: bool| {
        let Some(lines) = p.lines(text, w - indent, &st) else { return };
        y += if pieces.is_empty() { 0.0 } else { before };
        let h = high(&lines);
        pieces.push(Piece { x: indent, y, lines, color: st.color, bullet: bullet.then_some(st) });
        y += h;
    };
    add(&trf("Version {}", &[&r.version]), style(20.0, 600, t.text), 0.0, 0.0, false);
    add(&r.date, style(12.5, 400, t.faint()), 0.0, 2.0, false);
    for b in &r.blocks {
        match b {
            Block::Text(s) => add(s, style(14.0, 400, t.text), 0.0, 12.0, false),
            Block::Heading(s) => add(s, style(17.0, 600, t.text), 0.0, 22.0, false),
            Block::Group(s) => add(s, style(14.0, 600, t.accent), 0.0, 14.0, false),
            Block::Point(s, depth) => add(s, style(13.5, 400, t.dim()), f32::from(*depth) * INDENT + BULLET_W, 6.0, true),
        }
    }
    (pieces, y)
}

fn high(lines: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { lines.GetMetrics(&mut m) }.map_or(0.0, |_| m.height.ceil())
}
