//! What a card of Alt+Tab looks like. Its pieces are drawn once, when it comes
//! into sight; then the compositor only moves and dims them (`render::cards`).
//! All sizes are of the card as it is in the middle; those beside it are the
//! same card, smaller. What is typed stands over them (`Words`).

use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::core::Result;

use super::carousel::{ASIDE, HEAD, NUMBERS, PAD, Spot, mix, picture, smooth};
use super::grid;
use super::scene::Seen;
use crate::config::{Rgba, Theme};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::render::cards::{Card, Cards, Lamp, Look as Piece};
use crate::render::device::RenderDevice;
use crate::taskbar::peek::fitted;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};

const APP_GLYPH: char = '\u{ECAA}';
const SEARCH_GLYPH: char = '\u{E721}';
const RADIUS: f32 = 22.0;
/// How far the light behind the chosen card reaches.
const GLOW: f32 = 40.0;
/// The light has no edges: a small picture of it, stretched, is as good.
const GLOW_FINE: f32 = 0.25;
const TITLE: f32 = 14.5;
/// The titles beside the chosen one stay readable: this large there...
const LEAST_TITLE: f32 = 11.5;
/// ...so this large on the card they are on.
const TITLE_BESIDE: f32 = LEAST_TITLE / ASIDE;
const ICON: f32 = 24.0;
/// The icon in place of a picture Windows doesn't have.
const BIG_ICON: f32 = 84.0;

/// A card in the grid is as large as it is drawn, and has corners for that.
const GRID_RADIUS: f32 = 16.0;
const GRID_TITLE: f32 = 13.5;
const GRID_ICON: f32 = 20.0;
/// What closes a window from there.
const CLOSE: f32 = 24.0;
const CLOSE_GLYPH: char = '\u{E8BB}';

/// The number that jumps to a window: as large on every card (DIP).
const NUMBER: f32 = 22.0;

/// The box what is typed stands in, its corners and its words.
const WORDS_H: f32 = 44.0;
const WORDS_LEAST: f32 = 220.0;
const WORDS_SIZE: f32 = 16.0;
/// Between it and the chosen card, and at least from the screen's edge.
const WORDS_GAP: f32 = 22.0;
/// What is said instead of the cards when nothing fits.
const NONE_SIZE: (f32, f32) = (300.0, 128.0);

/// An app's icon, and its own colour.
pub type Look = (Option<ID2D1Bitmap1>, Option<Rgba>);

/// What a face is drawn with.
#[derive(Clone, Copy)]
pub struct Tools<'a> {
    pub dev: &'a RenderDevice,
    pub text: &'a TextCache,
    pub theme: &'a Theme,
    /// Pixels in a DIP.
    pub scale: f32,
}

pub fn faint(c: Rgba, a: f32) -> Rgba {
    Rgba(c.0, c.1, c.2, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// The colour between some, of which there is so much each. Mixed as light is:
/// halfway from red to green isn't dark.
pub fn mixed(of: &[(Rgba, f32)]) -> Rgba {
    let all: f32 = of.iter().map(|(_, much)| much).sum::<f32>().max(1e-6);
    let one = |part: fn(&Rgba) -> u8| {
        let light = of.iter().map(|(c, much)| (f32::from(part(c)) / 255.0).powf(2.2) * much).sum::<f32>() / all;
        (light.powf(1.0 / 2.2) * 255.0).round() as u8
    };
    Rgba(one(|c| c.0), one(|c| c.1), one(|c| c.2), 0xFF)
}

/// The room for the picture in a card of `size`.
fn room((w, h): (f32, f32)) -> RectF {
    picture(Spot { rect: RectF { x: 0.0, y: 0.0, w, h }, scale: 1.0 })
}

/// A card has two titles, the one it has beside the chosen and the bolder one
/// it has there. On the way each is as large as the other, and as wide, so that
/// one can come out of the other.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Titled {
    shows: f32,
    /// As large as it was drawn (across, down).
    scale: (f32, f32),
}

/// Both titles on a card `near` (0 to 1) the middle: the one beside and the
/// chosen one's; that is so much `wider` at the same size.
fn titles(near: f32, wider: f32) -> [Titled; 2] {
    let t = smooth(near);
    let size = mix(LEAST_TITLE, TITLE, t) / large(near);
    // The second is there before the first goes, or both would be faint.
    let swaps = (near - 0.3) / 0.4 * 2.0;
    let of = |shows: f32, drawn: f32, wide: f32| Titled { shows, scale: (size / drawn * wide, size / drawn) };
    [of(1.0 - smooth(swaps - 1.0), TITLE_BESIDE, mix(1.0, wider, t)), of(smooth(swaps), TITLE, mix(1.0 / wider, 1.0, t))]
}

/// How large a card `near` the middle is, of what it was drawn.
fn large(near: f32) -> f32 {
    mix(ASIDE, 1.0, smooth(near))
}

/// Where the titles begin, and how much room they have on a card `w` wide
/// that is `near` the middle.
fn title_room(w: f32, near: f32, numbered: bool) -> (f32, f32) {
    let x = icon_place().x + ICON + 10.0;
    let end = if numbered { w - 20.0 - NUMBER / large(near) } else { w - 16.0 };
    (x, (end - x).max(1.0))
}

fn number_place(w: f32) -> RectF {
    RectF { x: w - 14.0 - NUMBER, y: (HEAD - NUMBER) / 2.0, w: NUMBER, h: NUMBER }
}

/// How far `local` (px on a card that is `scale` as large, its corner at
/// `corner`) is from a whole pixel: there words are sharp.
fn off_whole(corner: f32, scale: f32, local: f32) -> f32 {
    let at = corner + scale * local;
    (at.round() - at) / scale.max(0.01)
}

/// What is drawn once for all cards.
#[derive(Default)]
pub struct Stock {
    /// The numbers from 1 to 9.
    digits: [Option<CompositionDrawingSurface>; NUMBERS],
    /// What lies over a card to make it darker.
    shade: Option<CompositionDrawingSurface>,
    /// The light behind one, in no colour yet.
    glow: Option<CompositionDrawingSurface>,
}

/// What is kept in `place`, drawn by `f` the first time, this large (DIP).
fn kept<'a>(place: &'a mut Option<CompositionDrawingSurface>, t: &Tools, size: (f32, f32), f: impl FnOnce(&mut Painter)) -> Result<&'a CompositionDrawingSurface> {
    if place.is_none() {
        let surface = t.dev.create_surface((size.0 * t.scale).ceil(), (size.1 * t.scale).ceil())?;
        draw_on(&surface, &t.dev.dwrite, t.text, t.theme, t.scale, f)?;
        *place = Some(surface);
    }
    place.as_ref().ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
}

pub struct Face {
    card: Card,
    /// Its piece in the app's colour, for the chosen one.
    lit: usize,
    kind: Kind,
}

enum Kind {
    /// One of the row, which is large in the middle and smaller beside it.
    Row(Row),
    /// One of the grid: `close` is the piece that shows on the chosen one.
    Tile { close: usize },
}

struct Row {
    w: f32,
    numbered: bool,
    /// More of its pieces: both titles, the number.
    titles: [usize; 2],
    number: usize,
    /// The dark over all of them.
    shade: usize,
    /// The number that was painted last.
    digit: Option<usize>,
    /// How much wider the bold title is.
    wider: f32,
}

/// Draws a piece of `card` at `r` (DIP), `fine` as finely as the screen shows.
/// What is within `edge` of its sides isn't stretched.
fn drawn(cards: &Cards, t: &Tools, card: &mut Card, r: RectF, fine: f32, edge: Option<f32>, f: &dyn Fn(&mut Painter)) -> Result<usize> {
    let k = t.scale * fine;
    // An edge that isn't stretched needs only a little between.
    let of = edge.map_or((r.w, r.h), |e| (2.0 * e + 4.0, 2.0 * e + 4.0));
    let px = ((of.0 * k).ceil(), (of.1 * k).ceil());
    let surface = t.dev.create_surface(px.0, px.1)?;
    draw_on(&surface, &t.dev.dwrite, t.text, t.theme, k, f)?;
    let at = scaled(r, t.scale);
    match edge {
        Some(e) => cards.piece(card, at, Piece::Framed(&surface, (e * k).round())),
        // As large as its pixels are, or they would blur.
        None => cards.piece(card, RectF { w: px.0 / fine, h: px.1 / fine, ..at }, Piece::Drawn(&surface)),
    }
}

impl Face {
    /// `pictured`: how large the window's live picture is (DIP), if there is
    /// one; `numbered`: there is a number on it.
    pub fn new(cards: &Cards, t: &Tools, stock: &mut Stock, size: (f32, f32), title: &str, numbered: bool, pictured: Option<(f32, f32)>, (icon, shade): &Look) -> Result<Face> {
        let own = shade.unwrap_or(t.theme.accent);
        let mut card = cards.card()?;
        let mut drawn = |r: RectF, fine: f32, edge: Option<f32>, f: &dyn Fn(&mut Painter)| drawn(cards, t, &mut card, r, fine, edge, f);
        let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
        let edge = RADIUS + 3.0;
        // Only its corners matter: the rest is stretched.
        let plate = RectF { x: 0.0, y: 0.0, w: 2.0 * edge + 4.0, h: 2.0 * edge + 4.0 };
        drawn(all, 1.0, Some(edge), &|p| paint_plate(p, plate, RADIUS, own, false))?;
        let lit = drawn(all, 1.0, Some(edge), &|p| paint_plate(p, plate, RADIUS, own, true))?;
        let title = if title.is_empty() { tr("Untitled window") } else { title };
        let wide = |chosen: bool| t.text.width(&t.dev.dwrite, title, title_style(t.theme, chosen).size, title_style(t.theme, chosen).weight);
        let widths = [wide(false), wide(true)];
        let mut lettered = |chosen: bool| {
            let (x, most) = title_room(size.0, f32::from(u8::from(chosen)), numbered);
            let r = RectF { x, y: 0.0, w: (widths[usize::from(chosen)] + 2.0).min(most), h: HEAD };
            drawn(r, if chosen { 1.0 } else { ASIDE }, None, &|p| paint_title(p, RectF { x: 0.0, ..r }, title, chosen))
        };
        let titles = [lettered(false)?, lettered(true)?];
        let at = icon_place();
        drawn(at, 1.0, None, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
        if pictured.is_none() {
            let r = room(size);
            let at = RectF { x: r.x + (r.w - BIG_ICON) / 2.0, y: r.y + (r.h - BIG_ICON) / 2.0, w: BIG_ICON, h: BIG_ICON };
            drawn(at, 1.0, None, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
        }
        titles.iter().try_for_each(|i| cards.cuttable(&mut card, *i))?;
        // The room of the picture: in the app's colour where there is none, and
        // black under one, so that one further away is dimmer and not paler.
        let (r, look) = match pictured {
            Some(own) => (fitted(own, room(size)).inset(1.0), Rgba(0, 0, 0, 0xFF)),
            None => (room(size), faint(own, 0.10)),
        };
        cards.piece(&mut card, scaled(r, t.scale), Piece::Plain(look))?;
        // Nothing is on it until it has its number.
        let number = cards.piece(&mut card, scaled(number_place(size.0), t.scale), Piece::Plain(Rgba(0, 0, 0, 0)))?;
        let shade = kept(&mut stock.shade, t, (plate.w, plate.h), |p| p.round_rect(plate, RADIUS, Rgba(0, 0, 0, 0xFF)))?;
        let shade = cards.piece(&mut card, scaled(all, t.scale), Piece::Framed(shade, (edge * t.scale).round()))?;
        Ok(Face { card, lit, kind: Kind::Row(Row { w: size.0, numbered, titles, number, shade, digit: None, wider: wider(widths) }) })
    }

    /// One for the grid, as large as it is there.
    pub fn tile(cards: &Cards, t: &Tools, size: (f32, f32), title: &str, pictured: Option<(f32, f32)>, (icon, shade): &Look) -> Result<Face> {
        let own = shade.unwrap_or(t.theme.accent);
        let mut card = cards.card()?;
        let mut drawn = |r: RectF, edge: Option<f32>, f: &dyn Fn(&mut Painter)| drawn(cards, t, &mut card, r, 1.0, edge, f);
        let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
        let edge = GRID_RADIUS + 3.0;
        let plate = RectF { x: 0.0, y: 0.0, w: 2.0 * edge + 4.0, h: 2.0 * edge + 4.0 };
        drawn(all, Some(edge), &|p| paint_plate(p, plate, GRID_RADIUS, own, false))?;
        let lit = drawn(all, Some(edge), &|p| paint_plate(p, plate, GRID_RADIUS, own, true))?;
        let title = if title.is_empty() { tr("Untitled window") } else { title };
        let r = tile_title(size.0);
        let wide = t.text.width(&t.dev.dwrite, title, GRID_TITLE, 500) + 2.0;
        drawn(RectF { w: wide.min(r.w), ..r }, None, &|p| paint_tile_title(p, RectF { x: 0.0, y: 0.0, w: wide.min(r.w), h: r.h }, title))?;
        let at = tile_icon();
        drawn(at, None, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
        let r = grid::picture(all);
        if pictured.is_none() {
            let long = BIG_ICON.min(r.h * 0.6).min(r.w * 0.6);
            let at = RectF { x: r.x + (r.w - long) / 2.0, y: r.y + (r.h - long) / 2.0, w: long, h: long };
            drawn(at, None, &|p| paint_icon(p, RectF { x: 0.0, y: 0.0, ..at }, icon.as_ref()))?;
        }
        let at = close_place(all);
        let close = drawn(at, None, &|p| paint_close(p, RectF { x: 0.0, y: 0.0, ..at }))?;
        let (r, look) = match pictured {
            Some(own) => (fitted(own, r).inset(1.0), Rgba(0, 0, 0, 0xFF)),
            None => (r, faint(own, 0.10)),
        };
        cards.piece(&mut card, scaled(r, t.scale), Piece::Plain(look))?;
        Ok(Face { card, lit, kind: Kind::Tile { close } })
    }

    /// Comes in front of the others.
    pub fn raise(&self, cards: &Cards) -> Result<()> {
        cards.raise(&self.card)
    }

    pub fn hide(&self) -> Result<()> {
        self.card.hide()
    }

    /// Puts it where `c` says: its corner is at `at` (px) and `shows` of it is
    /// to be seen. `still`: it rests there, and its words are to be sharp.
    pub fn place(&mut self, cards: &Cards, t: &Tools, stock: &mut Stock, c: &Seen, at: (f32, f32), shows: f32, still: bool) -> Result<()> {
        let (near, scale) = (c.near, c.card.scale);
        self.card.place(at, scale, shows)?;
        self.card.light(self.lit, near)?;
        let Row { w, numbered, titles: both, number, shade, digit, wider } = match &mut self.kind {
            Kind::Row(r) => r,
            Kind::Tile { close } => return self.card.light(*close, near),
        };
        self.card.light(*shade, c.dark)?;
        let nudge = |r: RectF, scale_in: (f32, f32), of: (f32, f32)| {
            let first = |at: f32, long: f32, of: f32, k: f32| at + long * of * (1.0 - k);
            if still { (off_whole(at.0, scale, first(r.x, r.w, of.0, scale_in.0)), off_whole(at.1, scale, first(r.y, r.h, of.1, scale_in.1))) } else { (0.0, 0.0) }
        };
        let (_, most) = title_room(*w, near, *numbered);
        for (i, title) in both.iter().copied().zip(titles(near, *wider)) {
            self.card.light(i, title.shows)?;
            if title.shows > 0.0 {
                let (r, of) = (self.card.at(i), (0.0, 0.5));
                self.card.turn(i, title.scale, of, nudge(r, title.scale, of))?;
                self.card.cut(i, (r.w - most * t.scale / title.scale.0).max(0.0))?;
            }
        }
        let shows = c.number.map_or(0.0, |(_, shows)| shows);
        self.card.light(*number, (shows / c.frame.max(0.01)).min(1.0))?;
        if let Some((n, _)) = c.number.filter(|_| shows > 0.0) {
            if *digit != Some(n) {
                cards.repaint(&self.card, *number, Piece::Drawn(kept(&mut stock.digits[n], t, (NUMBER, NUMBER), |p| paint_number(p, n))?))?;
                *digit = Some(n);
            }
            let (k, of) = (1.0 / large(near), (1.0, 0.5));
            self.card.turn(*number, (k, k), of, nudge(self.card.at(*number), (k, k), of))?;
        }
        Ok(())
    }
}

/// How much wider the second of two titles is than the first at the same size.
fn wider([beside, chosen]: [f32; 2]) -> f32 {
    if beside > 1.0 && chosen > 1.0 { ((chosen / TITLE) / (beside / TITLE_BESIDE)).clamp(0.8, 1.3) } else { 1.0 }
}

/// Another light behind the cards, which are of `size`.
pub fn lamp(cards: &Cards, t: &Tools, stock: &mut Stock, size: (f32, f32)) -> Result<Lamp> {
    let coarse = Tools { scale: t.scale * GLOW_FINE, ..*t };
    let shape = kept(&mut stock.glow, &coarse, (size.0 + 2.0 * GLOW, size.1 + 2.0 * GLOW), |p| paint_glow(p, size, Rgba(0xFF, 0xFF, 0xFF, 0xFF)))?;
    cards.lamp(shape)
}

/// How far the light reaches around a card.
pub fn lit_around(card: Spot) -> RectF {
    card.rect.inset(-GLOW * card.scale)
}

/// The box with what is typed, over the chosen card.
pub struct Words {
    line: Card,
    w: f32,
}

/// How wide the box for these words is, on a screen `most` wide.
fn words_width(words: f32, most: f32) -> f32 {
    (words + 76.0).clamp(WORDS_LEAST, most.max(WORDS_LEAST))
}

fn sheet(cards: &Cards, t: &Tools, (w, h): (f32, f32), f: impl FnOnce(&mut Painter)) -> Result<Card> {
    let mut card = cards.card()?;
    let surface = t.dev.create_surface((w * t.scale).ceil(), (h * t.scale).ceil())?;
    draw_on(&surface, &t.dev.dwrite, t.text, t.theme, t.scale, f)?;
    cards.piece(&mut card, RectF { x: 0.0, y: 0.0, w: w * t.scale, h: h * t.scale }, Piece::Drawn(&surface))?;
    Ok(card)
}

/// Puts a sheet around `middle`; `there` (0 to 1): how far it has come.
fn put(c: &Card, (w, h): (f32, f32), (x, y): (f32, f32), scale: f32, there: f32) -> Result<()> {
    let k = 0.9 + 0.1 * there;
    c.place(((scale * (x - w * k / 2.0)).round(), (scale * (y - h * k / 2.0)).round()), k, there.clamp(0.0, 1.0))
}

impl Words {
    /// `most`: how wide it may get.
    pub fn new(cards: &Cards, t: &Tools, most: f32, typed: &str) -> Result<Words> {
        let w = words_width(t.text.width(&t.dev.dwrite, typed, WORDS_SIZE, 400), most);
        let line = sheet(cards, t, (w, WORDS_H), |p| paint_words(p, RectF { x: 0.0, y: 0.0, w, h: WORDS_H }, typed))?;
        Ok(Words { line, w })
    }

    /// `middle` of the screen, and the height of a card there.
    pub fn place(&self, middle: (f32, f32), card_h: f32, scale: f32, there: f32) -> Result<()> {
        put(&self.line, (self.w, WORDS_H), (middle.0, words_top(middle.1, card_h) + WORDS_H / 2.0), scale, there)
    }

    /// Comes in front of the cards.
    pub fn raise(&self, cards: &Cards) -> Result<()> {
        cards.raise(&self.line)
    }
}

/// What says that nothing fits, in the middle of the screen.
pub struct Nothing(Card);

impl Nothing {
    pub fn new(cards: &Cards, t: &Tools) -> Result<Nothing> {
        sheet(cards, t, NONE_SIZE, |p| paint_none(p, RectF { x: 0.0, y: 0.0, w: NONE_SIZE.0, h: NONE_SIZE.1 })).map(Nothing)
    }

    pub fn place(&self, middle: (f32, f32), scale: f32, there: f32) -> Result<()> {
        put(&self.0, NONE_SIZE, middle, scale, there)
    }
}

/// Where the box begins: over the card in the middle, on the screen in any case.
pub fn words_top(middle: f32, card_h: f32) -> f32 {
    (middle - card_h / 2.0 - WORDS_GAP - WORDS_H).max(WORDS_GAP / 2.0)
}

/// Glass as the cards have it, for words over the dark screen.
fn paint_sheet(p: &mut Painter, r: RectF, radius: f32) {
    let (tint, text) = (p.theme.tint, p.theme.text);
    p.round_rect(r, radius, Rgba(tint.0, tint.1, tint.2, 0xF4));
    p.round_rect_stroke(r, radius, 1.0, faint(text, 0.18));
}

/// The box with what is typed, and a line where it goes on.
pub fn paint_words(p: &mut Painter, r: RectF, typed: &str) {
    paint_sheet(p, r, r.h / 2.0);
    let (text, accent) = (p.theme.text, p.theme.accent);
    p.icon(SEARCH_GLYPH, RectF { x: r.x + 16.0, w: 18.0, ..r }, 15.0, p.theme.subtext);
    let st = TextStyle { size: WORDS_SIZE, color: text, ..TextStyle::default() };
    let room = RectF { x: r.x + 46.0, w: r.w - 46.0 - 24.0, ..r };
    let w = p.text_width(typed, &st).ceil();
    // Too long for it: its end shows, where the typing is.
    let over = (w - room.w).max(0.0);
    p.push_clip(room);
    p.text(typed, RectF { x: room.x - over, w: w + 2.0, ..room }, &st);
    p.pop_clip();
    p.round_rect(RectF { x: room.x + w - over + 2.0, y: r.y + (r.h - 20.0) / 2.0, w: 2.0, h: 20.0 }, 1.0, accent);
}

/// No window fits.
pub fn paint_none(p: &mut Painter, r: RectF) {
    paint_sheet(p, r, RADIUS);
    p.icon(APP_GLYPH, RectF { y: r.y + 22.0, h: 36.0, ..r }, 30.0, p.theme.subtext);
    let st = TextStyle { size: TITLE, weight: 600, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
    p.text(tr("No matches"), RectF { x: r.x + 16.0, y: r.y + 72.0, w: r.w - 32.0, h: 28.0 }, &st);
}

fn scaled(r: RectF, k: f32) -> RectF {
    RectF { x: r.x * k, y: r.y * k, w: r.w * k, h: r.h * k }
}

/// The light around a card of size `w` by `h`, which begins `GLOW` in.
fn paint_glow(p: &mut Painter, (w, h): (f32, f32), own: Rgba) {
    // Many thin sheets, so no edge of one shows.
    const SHEETS: usize = 14;
    for k in 1..=SHEETS {
        let g = GLOW * (k as f32 / SHEETS as f32).powf(1.4);
        p.round_rect(RectF { x: GLOW - g, y: GLOW - g, w: w + 2.0 * g, h: h + 2.0 * g }, RADIUS + g, faint(own, 0.026));
    }
}

fn paint_plate(p: &mut Painter, r: RectF, radius: f32, own: Rgba, lit: bool) {
    let (tint, text) = (p.theme.tint, p.theme.text);
    p.round_rect(r, radius, Rgba(tint.0, tint.1, tint.2, 0xF4));
    p.round_rect(r, radius, faint(own, if lit { 0.17 } else { 0.06 }));
    if lit {
        p.round_rect_stroke(r, radius, 2.5, faint(own, 0.80));
    } else {
        // In the row it is seen smaller than it is drawn.
        p.round_rect_stroke(r, radius, if radius == RADIUS { 1.0 / ASIDE } else { 1.0 }, faint(text, 0.18));
    }
}

fn tile_icon() -> RectF {
    RectF { x: grid::PAD + 3.0, y: (grid::HEAD - GRID_ICON) / 2.0, w: GRID_ICON, h: GRID_ICON }
}

/// The room for the title on a card `w` wide: up to where it can be closed.
fn tile_title(w: f32) -> RectF {
    let x = tile_icon().x + GRID_ICON + 8.0;
    RectF { x, y: 0.0, w: (w - x - CLOSE - 12.0).max(1.0), h: grid::HEAD }
}

fn paint_tile_title(p: &mut Painter, r: RectF, title: &str) {
    let st = TextStyle { size: GRID_TITLE, weight: 500, color: p.theme.text, ..TextStyle::default() };
    p.text(title, r, &st);
}

/// Where the window of a card in the grid can be closed.
pub fn close_place(card: RectF) -> RectF {
    RectF { x: card.x + card.w - CLOSE - 6.0, y: card.y + (grid::HEAD - CLOSE) / 2.0, w: CLOSE, h: CLOSE }
}

fn paint_close(p: &mut Painter, r: RectF) {
    let text = p.theme.text;
    p.round_rect(r, r.h / 2.0, faint(text, 0.12));
    p.icon(CLOSE_GLYPH, r, 10.0, text);
}

fn icon_place() -> RectF {
    RectF { x: PAD + 2.0, y: (HEAD - ICON) / 2.0, w: ICON, h: ICON }
}

/// The title over the picture, on the chosen card or on one beside it.
fn title_style(theme: &Theme, chosen: bool) -> TextStyle {
    TextStyle { size: if chosen { TITLE } else { TITLE_BESIDE }, weight: if chosen { 600 } else { 400 }, color: theme.text, ..TextStyle::default() }
}

fn paint_title(p: &mut Painter, r: RectF, title: &str, chosen: bool) {
    let st = title_style(p.theme, chosen);
    p.text(title, r, &st);
}

/// The number of the key that jumps to a window (`n` from 0).
fn paint_number(p: &mut Painter, n: usize) {
    let r = RectF { x: 0.0, y: 0.0, w: NUMBER, h: NUMBER };
    let text = p.theme.text;
    p.round_rect(r, NUMBER * 0.3, faint(text, 0.12));
    let st = TextStyle { size: TITLE * 0.88, weight: 600, align: Align::Center, color: faint(text, 0.86), ..TextStyle::default() };
    p.text(&(n + 1).to_string(), r, &st);
}

fn paint_icon(p: &mut Painter, at: RectF, icon: Option<&ID2D1Bitmap1>) {
    let c = p.theme.text;
    match icon {
        Some(b) => p.scaled_image(b, at),
        None => p.icon(APP_GLYPH, at, at.w * 0.8, c),
    }
}

/// Draws `f` as if everything were `scale` as large (across, down), from `at` on.
#[cfg(test)]
pub fn larger(p: &mut Painter, at: (f32, f32), scale: (f32, f32), f: impl FnOnce(&mut Painter)) {
    use windows::Foundation::Numerics::Matrix3x2;
    let mut was = Matrix3x2::default();
    unsafe {
        p.ctx.GetTransform(&mut was);
        p.ctx.SetTransform(&(Matrix3x2 { m11: scale.0, m12: 0.0, m21: 0.0, m22: scale.1, m31: at.0, m32: at.1 } * was));
        f(p);
        p.ctx.SetTransform(&was);
    }
}

/// The whole card as the compositor puts it together, on one drawing: for
/// pictures of it.
#[cfg(test)]
pub fn paint_card(p: &mut Painter, size: (f32, f32), title: &str, pictured: Option<(f32, f32)>, c: &Seen, (icon, shade): &Look) {
    let own = shade.unwrap_or(p.theme.accent);
    let (near, numbered) = (c.near, c.number.is_some());
    let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
    larger(p, (c.card.rect.x, c.card.rect.y), (c.card.scale, c.card.scale), |p| {
        p.moved(c.frame, (0.0, 0.0), |p| {
            paint_plate(p, all, RADIUS, own, false);
            p.moved(near, (0.0, 0.0), |p| paint_plate(p, all, RADIUS, own, true));
            let widths = [false, true].map(|chosen| p.text_width(title, &title_style(p.theme, chosen)));
            for (chosen, look) in [false, true].into_iter().zip(titles(near, wider(widths))) {
                let (x, most) = title_room(size.0, f32::from(u8::from(chosen)), numbered);
                let r = RectF { x: 0.0, y: 0.0, w: (widths[usize::from(chosen)] + 2.0).min(most), h: HEAD };
                let cut = title_room(size.0, near, numbered).1 / look.scale.0;
                p.moved(look.shows, (0.0, 0.0), |p| {
                    larger(p, (x, HEAD / 2.0 * (1.0 - look.scale.1)), look.scale, |p| {
                        p.push_clip(RectF { w: r.w.min(cut), ..r });
                        paint_title(p, r, title, chosen);
                        p.pop_clip();
                    });
                });
            }
            paint_icon(p, icon_place(), icon.as_ref());
            match pictured {
                Some(own) => p.round_rect(fitted(own, room(size)).inset(1.0), 0.0, Rgba(0, 0, 0, 0xFF)),
                None => {
                    let r = room(size);
                    p.round_rect(r, 0.0, faint(own, 0.10));
                    paint_icon(p, RectF { x: r.x + (r.w - BIG_ICON) / 2.0, y: r.y + (r.h - BIG_ICON) / 2.0, w: BIG_ICON, h: BIG_ICON }, icon.as_ref());
                }
            }
            if let Some((n, shows)) = c.number {
                let (r, k) = (number_place(size.0), 1.0 / large(near));
                p.moved(shows / c.frame.max(0.01), (0.0, 0.0), |p| larger(p, (r.x + r.w * (1.0 - k), r.y + r.h / 2.0 * (1.0 - k)), (k, k), |p| paint_number(p, n)));
            }
            p.round_rect(all, RADIUS, faint(Rgba(0, 0, 0, 0xFF), c.dark));
        });
    });
}

/// The same of one in the grid.
#[cfg(test)]
pub fn paint_tile(p: &mut Painter, size: (f32, f32), title: &str, pictured: Option<(f32, f32)>, c: &Seen, (icon, shade): &Look) {
    let own = shade.unwrap_or(p.theme.accent);
    let all = RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 };
    larger(p, (c.card.rect.x, c.card.rect.y), (c.card.scale, c.card.scale), |p| {
        p.moved(c.frame, (0.0, 0.0), |p| {
            paint_plate(p, all, GRID_RADIUS, own, false);
            p.moved(c.near, (0.0, 0.0), |p| {
                paint_plate(p, all, GRID_RADIUS, own, true);
                paint_close(p, close_place(all));
            });
            paint_tile_title(p, tile_title(size.0), title);
            paint_icon(p, tile_icon(), icon.as_ref());
            let r = grid::picture(all);
            match pictured {
                Some(own) => p.round_rect(fitted(own, r).inset(1.0), 0.0, Rgba(0, 0, 0, 0xFF)),
                None => {
                    p.round_rect(r, 0.0, faint(own, 0.10));
                    let long = BIG_ICON.min(r.h * 0.6).min(r.w * 0.6);
                    paint_icon(p, RectF { x: r.x + (r.w - long) / 2.0, y: r.y + (r.h - long) / 2.0, w: long, h: long }, icon.as_ref());
                }
            }
        });
    });
}

/// The light behind the cards, the same way.
#[cfg(test)]
pub fn paint_light(p: &mut Painter, size: (f32, f32), card: Spot, c: Rgba, shows: f32) {
    let r = lit_around(card);
    larger(p, (r.x, r.y), (r.w / (size.0 + 2.0 * GLOW), r.h / (size.1 + 2.0 * GLOW)), |p| p.moved(shows, (0.0, 0.0), |p| paint_glow(p, size, c)));
}

#[cfg(test)]
mod tests {
    use super::super::carousel::near;
    use super::*;

    #[test]
    fn what_is_typed_stands_over_the_card_and_on_the_screen() {
        assert_eq!(words_top(500.0, 466.0), 500.0 - 233.0 - WORDS_GAP - WORDS_H);
        assert!(words_top(200.0, 380.0) > 0.0, "a very low screen");
        assert_eq!((words_width(10.0, 700.0), words_width(9000.0, 700.0)), (WORDS_LEAST, 700.0));
        assert!(words_width(300.0, 700.0) > 300.0);
    }

    #[test]
    fn one_title_comes_out_of_the_other_at_the_same_size() {
        // Of a title 100 wide beside the chosen, which is 5 % wider in bold.
        let (beside, chosen) = (100.0, 100.0 / TITLE_BESIDE * TITLE * 1.05);
        let r = wider([beside, chosen]);
        assert!((r - 1.05).abs() < 1e-4);
        let mut last: Option<(f32, f32)> = None;
        for i in 0..=200 {
            let near = i as f32 / 200.0;
            let [a, b] = titles(near, r);
            assert!(a.shows.max(b.shows) == 1.0, "{near}: one of them is always whole");
            assert!((a.scale.1 * TITLE_BESIDE - b.scale.1 * TITLE).abs() < 1e-3, "{near}: as large as each other");
            assert!((a.scale.0 * beside - b.scale.0 * chosen).abs() < 0.01, "{near}: as wide as each other");
            // How large and how wide it is on the screen changes little by little.
            let on = (a.scale.1 * TITLE_BESIDE * large(near), a.scale.0 * beside * large(near));
            assert!(last.is_none_or(|l| (l.0 - on.0).abs() < 0.05 && (l.1 - on.1).abs() < 0.4), "{near}: {last:?} {on:?}");
            last = Some(on);
        }
        // At rest each is as it was drawn.
        let ([a, b], [c, d]) = (titles(0.0, r), titles(1.0, r));
        assert!((a.scale.0 - 1.0).abs() < 1e-4 && (a.scale.1 - 1.0).abs() < 1e-4 && (d.scale.0 - 1.0).abs() < 1e-4 && (d.scale.1 - 1.0).abs() < 1e-4);
        assert_eq!((a.shows, b.shows, c.shows, d.shows), (1.0, 0.0, 0.0, 1.0));
        assert_eq!(wider([0.0, 0.0]), 1.0);
    }

    #[test]
    fn what_closes_a_window_lies_on_its_card_and_beside_the_title() {
        for w in [120.0, 260.0, 700.0] {
            let card = RectF { x: 40.0, y: 60.0, w, h: 200.0 };
            let (close, title) = (close_place(card), tile_title(w));
            assert!(close.x > card.x + title.x + title.w && close.x + close.w < card.x + card.w, "{w}");
            assert!(close.y > card.y && close.y + close.h < grid::picture(card).y, "{w}");
        }
    }

    #[test]
    fn a_title_never_runs_into_the_number() {
        for i in 0..=100 {
            let near = i as f32 / 100.0;
            let (x, w) = title_room(600.0, near, true);
            let number = 600.0 - 14.0 - NUMBER / large(near);
            assert!(x + w <= number - 5.9 && NUMBER / large(near) < HEAD, "{near}");
        }
        assert!(title_room(600.0, 1.0, false).1 > title_room(600.0, 1.0, true).1);
    }

    #[test]
    fn halfway_between_two_colours_it_is_as_bright() {
        let (red, green) = (Rgba(0xE0, 0x20, 0x20, 0xFF), Rgba(0x20, 0xE0, 0x20, 0xFF));
        assert_eq!((mixed(&[(red, 1.0)]), mixed(&[(red, 1.0), (green, 0.0)])), (red, red));
        let half = mixed(&[(red, 0.5), (green, 0.5)]);
        assert!(half.0 == half.1 && half.0 > 0x98, "{half:?}");
        assert_eq!(mixed(&[(red, 2.0), (green, 2.0)]), half);
    }

    #[test]
    fn words_at_rest_stand_on_whole_pixels() {
        for (corner, scale, local) in [(300.0, 0.62, 60.0), (41.25, 1.0, 17.3), (12.5, 0.54, 710.9)] {
            let at = corner + scale * (local + off_whole(corner, scale, local));
            assert!((at - at.round()).abs() < 1e-3, "{at}");
        }
    }

    /// Everything a face is made of, with Windows' own compositor but in no window.
    #[test]
    fn a_face_is_drawn_and_goes_wherever_it_is_put() {
        use crate::render::cards::tests::nowhere;
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cards = nowhere(&dev);
        let (text, theme) = (TextCache::default(), Theme::default());
        let t = Tools { dev: &dev, text: &text, theme: &theme, scale: 1.25 };
        let size = (600.0, 416.0);
        let mut stock = Stock::default();
        let mut c = Seen { window: 0, d: 0.4, near: near(0.4), card: Spot { rect: RectF { x: 10.0, y: 20.0, w: 480.0, h: 333.0 }, scale: 0.8 }, frame: 0.9, dark: 0.1, number: Some((2, 0.5)), picture: RectF::default(), shows: 1.0, over: 0.0 };
        for pictured in [Some((1500.0, 800.0)), None] {
            let mut f = Face::new(&cards, &t, &mut stock, size, "Ảnh đám cưới", true, pictured, &(None, None)).unwrap();
            for (d, number) in [(0.4, Some((2, 0.5))), (0.0, Some((8, 1.0))), (-1.0, None)] {
                (c.d, c.near, c.number) = (d, near(d), number);
                f.place(&cards, &t, &mut stock, &c, (100.0, 50.0), 1.0, d == 0.0).unwrap();
            }
            assert!(matches!(&f.kind, Kind::Row(r) if r.digit == Some(8)));
            f.raise(&cards).unwrap();
            f.hide().unwrap();
            // The same in the grid, where a card has no number.
            let mut f = Face::tile(&cards, &t, (240.0, 180.0), "", pictured, &(None, None)).unwrap();
            f.place(&cards, &t, &mut stock, &c, (100.0, 50.0), 1.0, true).unwrap();
        }
        assert_eq!(stock.digits.iter().filter(|d| d.is_some()).count(), 2, "each number is drawn once");
        let light = lamp(&cards, &t, &mut stock, size).unwrap();
        light.place(lit_around(c.card), mixed(&[(theme.accent, 1.0)]), 0.5).unwrap();
        Words::new(&cards, &t, 600.0, "ảnh").unwrap().place((768.0, 432.0), 416.0, 1.25, 0.5).unwrap();
        Nothing::new(&cards, &t).unwrap().place((768.0, 432.0), 1.25, 1.0).unwrap();
    }
}
