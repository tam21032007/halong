//! The song that plays as a card in the colour of its cover: on Home, and a
//! larger one that fills the Music tab. It is drawn once a second at most: only
//! the time moves on it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;

use super::{MediaSnapshot, MusicAction, panel::fmt_time};
use crate::config::Rgba;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;

/// How high it is on Home (DIP).
pub const HEIGHT: f32 = 116.0;
const CORNER: f32 = 18.0;
const PAD: f32 = 12.0;
/// On the tab there is more room for all of it.
const TAB_PAD: f32 = 16.0;
const TAB_COVER: f32 = 124.0;
const COVER_CORNER: f32 = 13.0;
/// How much of the cover's colour is in the card, from its left to its right.
const WASH: (f32, f32) = (0.26, 0.07);
/// The line, the knob on it, and the room to take hold of it.
const LINE: f32 = 4.0;
const KNOB: f32 = 5.0;
const GRAB: f32 = 14.0;
/// The round buttons: how large, and from one to the next.
const KEY: f32 = 32.0;
const KEY_STEP: f32 = 48.0;
const CHIP_H: f32 = 24.0;
const CHIP_CORNER: f32 = 12.0;
/// More dots than this would crowd the rest out.
const PLAYER_DOTS: usize = 6;
const DOT_STEP: f32 = 10.0;
const LYRICS_H: f32 = 38.0;

const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PREV: char = '\u{E892}';
const GLYPH_NEXT: char = '\u{E893}';
const GLYPH_MUSIC: char = '\u{E8D6}';
const GLYPH_CAST: char = '\u{EC15}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_PIN: char = '\u{E718}';

/// The song as it is now.
pub struct Song<'a> {
    pub s: &'a MediaSnapshot,
    pub art: Option<&'a ID2D1Bitmap1>,
    /// Of its cover, or the accent.
    pub colour: Rgba,
    /// How far it is, 0 to 1 and in ms.
    pub part: f32,
    pub at_ms: u64,
}

/// What only the tab has room for.
pub struct More<'a> {
    /// The player's name; a click on it goes there when that is possible.
    pub app: &'a str,
    pub opens: bool,
    pub volume: Option<(f32, bool)>,
    /// Lyrics are shown on the closed island too: whether they are pinned there.
    pub pin: Option<bool>,
    /// The line that is sung and the next one, or why there is none.
    pub lyrics: Option<(&'a str, &'a str)>,
}

fn words(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

fn background(p: &mut Painter, r: RectF, colour: Rgba) {
    p.wash(r, CORNER, colour.alpha(WASH.0), colour.alpha(WASH.1), (r.x, 0.0), (r.x + r.w, 0.0));
}

fn cover(p: &mut Painter, r: RectF, song: &Song, hits: &mut Vec<HitRegion>) {
    match song.art {
        Some(b) => p.image(b, r, COVER_CORNER),
        None => {
            p.round_rect(r, COVER_CORNER, p.theme.track());
            p.icon(GLYPH_MUSIC, r, r.h * 0.34, p.theme.dim());
        }
    }
    if opens(song.s) {
        p.light_as(r, COVER_CORNER);
        p.call(r, tr("Open the player"), None);
        hits.push(HitRegion { rect: r, action: Action::OpenPlayer, drag: false });
    }
}

/// Whether the player's window can be gone to (#343).
fn opens(s: &MediaSnapshot) -> bool {
    crate::taskbar::pins::valid_app_id(&s.app_id)
}

fn title_and_artist(p: &mut Painter, r: RectF, s: &MediaSnapshot, app: &str) {
    let title = if s.title.is_empty() { tr("Unknown title") } else { s.title.as_str() };
    // Browsers often send no artist: where it plays goes in its place.
    let artist = if s.artist.is_empty() { app } else { s.artist.as_str() };
    p.text(title, RectF { h: 21.0, ..r }, &words(14.5, 600, p.theme.text));
    p.text(artist, RectF { y: r.y + 20.0, h: 18.0, ..r }, &words(12.5, 400, p.theme.dim()));
}

/// The line with how far it is, in the upper part of `r`, and under it the times
/// and the buttons.
fn line_and_keys(p: &mut Painter, r: RectF, song: &Song, hits: &mut Vec<HitRegion>) {
    let s = song.s;
    let row = RectF { y: r.y + r.h - KEY, h: KEY, ..r };
    if s.duration_ms > 0 {
        let line = RectF { h: GRAB, ..r };
        let y = line.y + GRAB / 2.0;
        let part = song.part.clamp(0.0, 1.0);
        p.round_rect(RectF { y: y - LINE / 2.0, h: LINE, ..line }, LINE / 2.0, p.theme.track());
        p.round_rect(RectF { y: y - LINE / 2.0, h: LINE, w: (line.w * part).max(LINE), ..line }, LINE / 2.0, song.colour);
        p.tell_level(line, part);
        if !s.no_seek {
            p.circle(line.x + line.w * part, y, KNOB, song.colour);
            hits.push(HitRegion { rect: RectF { y: line.y - 3.0, h: GRAB + 6.0, ..line }, action: Action::Music(MusicAction::Seek(0.0)), drag: true });
        }
        let st = words(11.5, 400, p.theme.dim());
        p.text(&fmt_time(song.at_ms), row, &st);
        p.text(&fmt_time(s.duration_ms), row, &TextStyle { align: Align::Right, ..st });
    }
    let x = row.x + (row.w - 2.0 * KEY_STEP - KEY) / 2.0;
    let key = |i: f32| RectF { x: x + i * KEY_STEP, w: KEY, ..row };
    for (r, glyph, a) in [(key(0.0), GLYPH_PREV, MusicAction::Prev), (key(2.0), GLYPH_NEXT, MusicAction::Next)] {
        parts::icon_button(p, r, glyph);
        hits.push(HitRegion { rect: r, action: Action::Music(a), drag: false });
    }
    let play = key(1.0);
    let ink = p.theme.ink_on(p.theme.text);
    p.circle(play.x + KEY / 2.0, play.y + KEY / 2.0, KEY / 2.0, p.theme.text);
    p.icon(if s.playing { GLYPH_PAUSE } else { GLYPH_PLAY }, play, 14.0, ink);
    // Its light would be lost on it: a ring around it.
    p.light_as(play.inset(-4.0), KEY / 2.0 + 4.0);
    hits.push(HitRegion { rect: play, action: Action::Music(MusicAction::PlayPause), drag: false });
}

/// The card on Home, `HEIGHT` high.
pub fn draw(p: &mut Painter, r: RectF, song: &Song, app: &str, hits: &mut Vec<HitRegion>) {
    background(p, r, song.colour);
    let a = r.inset(PAD);
    let pic = RectF { w: a.h, ..a };
    cover(p, pic, song, hits);
    let x = pic.x + pic.w + 14.0;
    let mut top = RectF { x, w: a.x + a.w - x, h: 40.0, ..a };
    let below = RectF { y: a.y + 43.0, h: a.h - 43.0, ..top };
    if song.s.players > 1 {
        let b = RectF { x: top.x + top.w - 28.0, w: 28.0, h: 28.0, ..top };
        parts::icon_button(p, b, GLYPH_CAST);
        hits.push(HitRegion { rect: b, action: Action::Music(MusicAction::Switch), drag: false });
        top.w -= 34.0;
    }
    title_and_artist(p, top, song.s, app);
    line_and_keys(p, below, song, hits);
}

/// A quiet button with a sign and a word, from `x` on in the row `r`, no wider
/// than `most`. Where it is.
fn chip(p: &mut Painter, x: f32, r: RectF, most: f32, glyph: char, label: &str, on: bool) -> RectF {
    let ink = if on { p.theme.on_accent() } else { p.theme.dim() };
    let st = words(11.5, 600, ink);
    let w = (p.text_width(label, &st).ceil() + 34.0).min(most);
    let b = RectF { x, w, ..r };
    p.round_rect(b, CHIP_CORNER, if on { p.theme.accent } else { p.theme.track() });
    p.icon(glyph, RectF { x: x + 9.0, w: 12.0, ..b }, 11.0, ink);
    p.text(label, RectF { x: x + 25.0, w: w - 33.0, ..b }, &st);
    b
}

/// A dot for each open player, the one shown in the accent; a click shows the
/// next (#261). How wide it is.
fn players(p: &mut Painter, x: f32, r: RectF, s: &MediaSnapshot, hits: &mut Vec<HitRegion>) -> f32 {
    let n = s.players.min(PLAYER_DOTS);
    let b = RectF { x, w: n as f32 * DOT_STEP + 10.0, ..r };
    p.round_rect(b, CHIP_CORNER, p.theme.track());
    for i in 0..n {
        let on = i == s.player.min(n - 1);
        let (radius, colour) = if on { (3.2, p.theme.accent) } else { (2.4, p.theme.faint()) };
        p.circle(b.x + 10.0 + i as f32 * DOT_STEP, b.y + b.h / 2.0, radius, colour);
    }
    hits.push(HitRegion { rect: b, action: Action::Music(MusicAction::Switch), drag: false });
    b.w
}

/// The card that fills the tab. Where the volume can be turned with the wheel.
pub fn draw_tab(p: &mut Painter, r: RectF, song: &Song, more: &More, hits: &mut Vec<HitRegion>) -> Option<RectF> {
    background(p, r, song.colour);
    let a = r.inset(TAB_PAD);
    let below = if more.lyrics.is_some() { LYRICS_H } else { 0.0 };
    let top = (a.y + ((a.h - below - TAB_COVER) / 2.0).max(0.0)).round();
    let pic = RectF { x: a.x, y: top, w: TAB_COVER, h: TAB_COVER };
    cover(p, pic, song, hits);
    let x = pic.x + pic.w + 16.0;
    let side = RectF { x, y: top, w: a.x + a.w - x, h: TAB_COVER };
    title_and_artist(p, side, song.s, more.app);

    let row = RectF { y: side.y + 46.0, h: CHIP_H, ..side };
    let volume = more.volume.map(|(level, muted)| {
        let w = 120.0;
        let sign = RectF { x: row.x + row.w - w, w: CHIP_H, ..row };
        p.light_as(sign, CHIP_H / 2.0);
        p.icon(crate::controls::panel::volume_glyph(level, muted), sign, 13.0, p.theme.dim());
        hits.push(HitRegion { rect: sign, action: Action::ToggleMute, drag: false });
        let bar = RectF { x: sign.x + sign.w + 6.0, w: w - sign.w - 6.0 - KNOB, ..row };
        p.slider(bar, level, if muted { p.theme.faint() } else { song.colour });
        hits.push(HitRegion { rect: bar, action: Action::VolumeBar, drag: true });
        RectF { x: sign.x, w, ..row }
    });
    let end = volume.map_or(row.x + row.w, |v| v.x) - 8.0;
    let mut x = row.x;
    if !more.app.is_empty() && more.opens {
        // With several things to say each gets its share.
        let most = if more.pin.is_some() { (end - x) * 0.5 } else { end - x - if song.s.players > 1 { 76.0 } else { 0.0 } };
        let b = chip(p, x, row, most, GLYPH_OPEN, more.app, false);
        p.call(b, tr("Open the player"), None);
        hits.push(HitRegion { rect: b, action: Action::OpenPlayer, drag: false });
        x += b.w + 6.0;
    }
    if song.s.players > 1 {
        x += players(p, x, row, song.s, hits) + 6.0;
    }
    if let Some(on) = more.pin.filter(|_| end - x > 50.0) {
        let b = chip(p, x, row, end - x, GLYPH_PIN, if on { tr("Pinned") } else { tr("Pin lyrics") }, on);
        hits.push(HitRegion { rect: b, action: Action::TogglePinLyrics, drag: false });
    }

    let foot = RectF { y: side.y + 75.0, h: side.h - 75.0, ..side };
    line_and_keys(p, foot, song, hits);
    if song.s.duration_ms == 0 {
        p.text(tr("Player doesn't report progress"), RectF { h: GRAB, ..foot }, &TextStyle { align: Align::Center, ..words(11.5, 400, p.theme.faint()) });
    }
    if let Some((now, next)) = more.lyrics {
        let y = top + TAB_COVER + ((a.y + a.h - top - TAB_COVER - LYRICS_H) / 2.0).max(4.0);
        p.text(now, RectF { y, h: 20.0, ..a }, &TextStyle { align: Align::Center, ..words(13.5, 600, if next.is_empty() { p.theme.dim() } else { p.theme.text }) });
        p.text(next, RectF { y: y + 20.0, h: 18.0, ..a }, &TextStyle { align: Align::Center, ..words(12.0, 400, p.theme.dim()) });
    }
    volume
}
