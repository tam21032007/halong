//! Previews of an app's windows beside its button: live pictures Windows
//! itself draws (DWM thumbnails) on our glass, each with its title and a
//! close button, and below those of a player its keys. The popup never takes
//! focus; the host opens it when the pointer rests on a button and closes it
//! once the pointer has left both.
//!
//! From one app to the next the same glass springs over, and what is on it turns.
//! Windows' pictures belong to the window, not to our glass: they go as it sets
//! out, and come when it has arrived. The window is as wide as the screen for
//! that, and takes the pointer only where the glass is.

use std::sync::Once;
use std::time::Duration;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{
    DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    DWMWA_USE_HOSTBACKDROPBRUSH, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmSetWindowAttribute, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties,
};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, KillTimer, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::geometry::{self, Side};
use super::peekbar::Watch;
use crate::config::{Rgba, Theme};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::monitors::MonitorInfo;
use crate::render::device::RenderDevice;
use crate::music::session::{Player, PlayerButton};
use crate::render::island::IslandVisual;
use crate::render::spring::{self, Move};
use crate::render::{glass, play};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::i18n::tr;

pub const CLASS: PCWSTR = w!("PixelPerchPeek");

/// Smooth's sizes (DIP): the popup's padding, a card and the step to the next one,
/// its title row, the room around its picture, how many stand in a row, and the
/// gap from the dock.
const PAD: f32 = 10.0;
const CARD: (f32, f32) = (230.0, 170.0);
const STEP: (f32, f32) = (236.0, 176.0);
const HEAD: f32 = 34.0;
const CARD_PAD: f32 = 8.0;
const COLS: usize = 4;
/// Down a side there is less room across.
const ROWS_ASIDE: usize = 4;
const DOCK_GAP: f32 = 10.0;
/// Between the popup and the far end of the screen, above a dock along the bottom with
/// what that takes; down a side half of it, as its window ends there.
const FAR: f32 = 80.0;
const RADIUS: f32 = 24.0;
const CARD_RADIUS: f32 = 15.0;
const PICTURE_RADIUS: f32 = 9.0;
/// How much of the accent lies behind the window that is in front.
const FRONT: f32 = 0.18;
const CLOSE: f32 = 26.0;
const CLOSE_GLYPH: char = '\u{E8BB}';
const APP_GLYPH: char = '\u{ECAA}';
pub const APP_ICON: f32 = 40.0;
const TITLE: f32 = 12.0;
/// A player's keys, in a row under all of its windows, as in Smooth: how high
/// the row is, a key, and from one key to the next. The light behind the round
/// one in the middle shows around it.
const KEYS_H: f32 = 44.0;
const KEY: f32 = 32.0;
const KEY_STEP: f32 = 48.0;
const KEY_GLYPH: f32 = 14.0;
const KEY_HALO: f32 = 3.0;
const KEYS: [PlayerButton; 3] = [PlayerButton::Previous, PlayerButton::PlayPause, PlayerButton::Next];
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PREVIOUS: char = '\u{E892}';
const GLYPH_NEXT: char = '\u{E893}';
/// The live pictures are there (on the previews' own window).
pub const TIMER_THERE: usize = 1;
/// Never sooner than the glass has faded in (ms).
const LEAST_WAY: u128 = 140;

/// One window's card (DIP, from the popup's corner).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub rect: RectF,
    pub title: RectF,
    pub close: RectF,
    /// The box its picture is fitted into.
    pub picture: RectF,
}

impl Card {
    /// The card whose corner is there.
    fn at(x: f32, y: f32) -> Card {
        let (w, h) = CARD;
        let close = RectF { x: x + w - CLOSE - 5.0, y: y + (HEAD - CLOSE) / 2.0, w: CLOSE, h: CLOSE };
        Card {
            rect: RectF { x, y, w, h },
            title: RectF { x: x + CARD_PAD + 4.0, y, w: close.x - x - CARD_PAD - 8.0, h: HEAD },
            close,
            picture: RectF { x: x + CARD_PAD, y: y + HEAD, w: w - 2.0 * CARD_PAD, h: h - HEAD - CARD_PAD },
        }
    }

    /// One by itself, on glass of its own size, without a button to close it.
    pub(super) fn alone() -> Card {
        let c = Card::at(0.0, 0.0);
        Card { title: RectF { w: c.picture.w, ..c.title }, ..c }
    }
}

/// How many of `n` cards stand side by side where there is room enough.
fn columns(n: usize, vertical: bool) -> usize {
    if vertical { n.div_ceil(ROWS_ASIDE) } else { n.min(COLS) }.max(1)
}

/// `n` cards in so many columns, more rows of them below, and the popup's size. With
/// `keys` there is a row under them for those of a player.
pub fn cards(n: usize, cols: usize, keys: bool) -> (Vec<Card>, (f32, f32)) {
    let apart = ((STEP.0 - CARD.0) / 2.0, (STEP.1 - CARD.1) / 2.0);
    let card = |i: usize| Card::at(PAD + (i % cols) as f32 * STEP.0 + apart.0, PAD + (i / cols) as f32 * STEP.1 + apart.1);
    let (w, h) = (2.0 * PAD + cols as f32 * STEP.0, 2.0 * PAD + n.div_ceil(cols) as f32 * STEP.1);
    ((0..n).map(card).collect(), (w, if keys { h + KEYS_H } else { h }))
}

/// Previous, play or pause, next, at the bottom of a popup of this size.
fn keys_in((w, h): (f32, f32)) -> [RectF; 3] {
    let y = h - PAD - KEYS_H + (KEYS_H - KEY) / 2.0;
    [-1.0, 0.0, 1.0].map(|i| RectF { x: w / 2.0 + i * KEY_STEP - KEY / 2.0, y, w: KEY, h: KEY })
}

/// Whether the player takes that button now.
pub(super) fn offers(p: &Player, b: PlayerButton) -> bool {
    match b {
        PlayerButton::Previous => p.can_previous,
        PlayerButton::PlayPause => p.can_toggle,
        PlayerButton::Next => p.can_next,
    }
}

/// In how many columns `n` previews fit beside their button at `anchor` (px on the
/// screen, which is there too). Down a side only what the button leaves free counts, and
/// where they would be too high more of them stand side by side. `None`: there is no
/// room, and a list has to do.
fn columns_that_fit(n: usize, keys: bool, side: Side, anchor: RectI, screen: RectI, scale: f32) -> Option<usize> {
    let px = |v: f32| (v * scale).round() as i32;
    let vertical = side.is_vertical();
    let usual = columns(n, vertical);
    let wide = match side {
        Side::Left => screen.right - px(FAR / 2.0) - anchor.right - px(DOCK_GAP),
        Side::Right => anchor.left - px(DOCK_GAP) - screen.left - px(FAR / 2.0),
        Side::Top | Side::Bottom => screen.width() - 2 * px(DOCK_GAP),
    };
    let most = if vertical { n.min(COLS).max(usual) } else { usual };
    (usual..=most).filter(|_| n > 0).find(|cols| {
        let (_, (w, h)) = cards(n, *cols, keys);
        px(w) <= wide && px(h + FAR) <= screen.height()
    })
}

/// Whether there is room for them.
pub fn fits(of: &PeekOf) -> bool {
    fit(of).is_some()
}

fn fit(of: &PeekOf) -> Option<usize> {
    columns_that_fit(of.windows.len(), of.player.is_some(), of.side, of.anchor, of.monitor.rect, of.monitor.scale)
}

/// A picture `src` large, whole, in the middle of `area`; never enlarged.
pub fn fitted(src: (f32, f32), area: RectF) -> RectF {
    let k = (area.w / src.0.max(1.0)).min(area.h / src.1.max(1.0)).min(1.0);
    let (w, h) = (src.0 * k, src.1 * k);
    RectF { x: area.x + (area.w - w) / 2.0, y: area.y + (area.h - h) / 2.0, w, h }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeekHit {
    Open(usize),
    Close(usize),
    /// A key of the player.
    Key(PlayerButton),
}

/// `player`: its keys are at the bottom of a popup this large.
pub fn hit(cards: &[Card], player: Option<(&Player, (f32, f32))>, x: f32, y: f32) -> Option<PeekHit> {
    if let Some((p, size)) = player
        && let Some(i) = keys_in(size).iter().position(|k| k.contains(x, y))
    {
        return Some(PeekHit::Key(KEYS[i])).filter(|_| offers(p, KEYS[i]));
    }
    let i = cards.iter().position(|c| c.rect.contains(x, y))?;
    Some(if cards[i].close.contains(x, y) { PeekHit::Close(i) } else { PeekHit::Open(i) })
}

/// A window as its card shows it.
#[derive(Clone, Default)]
pub struct Shown {
    pub title: String,
    pub front: bool,
    /// It has no picture now: its app's icon stands there.
    pub icon: Option<ID2D1Bitmap1>,
}

/// A window's title, and its app where Windows has no picture of it: its `icon`, or
/// a plain one.
pub(super) fn paint_card(p: &mut Painter, c: &Card, w: &Shown, picture: bool) {
    let t = p.theme;
    if w.front {
        p.round_rect(c.rect, CARD_RADIUS, t.accent.alpha(FRONT));
    }
    p.round_rect(c.picture, PICTURE_RADIUS, t.card());
    let st = TextStyle { size: TITLE, color: t.text, align: Align::Left, ellipsis: true, ..TextStyle::default() };
    p.text(if w.title.is_empty() { tr("Untitled window") } else { &w.title }, c.title, &st);
    match &w.icon {
        _ if picture => {}
        Some(b) => p.scaled_image(b, super::bar::centred(c.picture, APP_ICON)),
        None => p.icon(APP_GLYPH, c.picture, 32.0, t.dim()),
    }
}

fn paint_close(p: &mut Painter, c: &Card) {
    p.icon(CLOSE_GLYPH, c.close, 10.0, p.theme.dim());
}

/// The player's keys, those it takes now; the one in the middle on a round button.
fn paint_keys(p: &mut Painter, player: &Player, size: (f32, f32)) {
    let text = p.theme.text;
    let ink = if glass::is_dark(p.theme) { Rgba(0x11, 0x11, 0x14, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) };
    for (b, r) in KEYS.into_iter().zip(keys_in(size)).filter(|(b, _)| offers(player, *b)) {
        match b {
            PlayerButton::Previous => p.icon(GLYPH_PREVIOUS, r, KEY_GLYPH, text),
            PlayerButton::Next => p.icon(GLYPH_NEXT, r, KEY_GLYPH, text),
            PlayerButton::PlayPause => {
                p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, r.w / 2.0, Rgba(text.0, text.1, text.2, 0xFF));
                p.icon(if player.playing { GLYPH_PAUSE } else { GLYPH_PLAY }, r, KEY_GLYPH, ink);
            }
        }
    }
}

/// A window's live picture; unregistered when dropped.
pub struct Thumb(isize);

impl Thumb {
    /// Registers `source`'s picture on `dest`. `None` when Windows has none.
    pub fn new(dest: HWND, source: HWND) -> Option<Thumb> {
        unsafe { DwmRegisterThumbnail(dest, crate::render::stage::seen_of(source)) }.ok().map(Thumb)
    }

    /// Shows `source` whole in the middle of `area` (DIP) of `dest`.
    pub(super) fn fitted_in(dest: HWND, source: isize, area: RectF, scale: f32) -> Option<Thumb> {
        let t = Thumb::new(dest, HWND(source as *mut _))?;
        let src = t.source_size()?;
        let r = fitted((src.0 / scale, src.1 / scale), area);
        let px = |v: f32| (v * scale).round() as i32;
        let r = RECT { left: px(r.x), top: px(r.y), right: px(r.x + r.w), bottom: px(r.y + r.h) };
        t.place(r, 255).map_err(|e| log::debug(&format!("taskbar preview failed: {e}"))).ok()?;
        Some(t)
    }

    pub fn source_size(&self) -> Option<(f32, f32)> {
        let s = unsafe { DwmQueryThumbnailSourceSize(self.0) }.ok()?;
        (s.cx > 0 && s.cy > 0).then_some((s.cx as f32, s.cy as f32))
    }

    /// Shows it at `r` (physical px in the popup), `opacity` of 255 of it.
    pub fn place(&self, r: RECT, opacity: u8) -> Result<()> {
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: r,
            opacity,
            fVisible: BOOL(1),
            fSourceClientAreaOnly: BOOL(0),
            ..Default::default()
        };
        unsafe { DwmUpdateThumbnailProperties(self.0, &p) }
    }

    pub fn hide(&self) -> Result<()> {
        let p = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_VISIBLE, fVisible: BOOL(0), ..Default::default() };
        unsafe { DwmUpdateThumbnailProperties(self.0, &p) }
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if super::BUSY.get() && matches!(msg, WM_LBUTTONUP | WM_MBUTTONUP | WM_LBUTTONDOWN | WM_MBUTTONDOWN) {
        super::run(super::Deferred::PeekClick(hwnd.0 as isize, msg, lp.0));
        return LRESULT(0);
    }
    if let Some(r) = super::route(hwnd, msg, wp, lp) {
        return r;
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// The previews on screen.
pub struct Peek {
    pub hwnd: HWND,
    /// Whose windows these are (a group key), and from which dock (its window): the
    /// number of that can be another's by the time it is asked for.
    pub key: String,
    pub dock: HWND,
    /// The button it hangs from (screen px).
    pub anchor: RectI,
    /// Where it is, or is going (screen px).
    pub rect: RectI,
    pub windows: Vec<isize>,
    /// Whose keys are under them.
    pub player: Option<Player>,
    pub hover: Option<PeekHit>,
    pub pressed: Option<(PeekHit, bool)>,
    /// Where that was (client px).
    pub press_at: (i32, i32),
    pub failed_close: Option<usize>,
    /// It has just been drawn, with everything as it is now (`Host::show`).
    pub fresh: bool,
    pub tracking: bool,
    /// Whether the pointer is still at them.
    pub watch: Watch,
    cards: Vec<Card>,
    /// How large it is (DIP).
    size: (f32, f32),
    visual: IslandVisual,
    /// Its own surfaces: they go with it.
    dev: RenderDevice,
    scale: f32,
    /// All of its window (screen px).
    window: RectI,
    /// Where it springs out of (px in the window).
    origin: Vector2,
    /// Dropped before the window they are on.
    thumbs: Vec<Option<Thumb>>,
    /// Which of the windows can have one: not those that are minimised.
    live: Vec<bool>,
}

/// What to show and where.
pub struct PeekOf<'a> {
    pub key: &'a str,
    pub dock: HWND,
    pub anchor: RectI,
    pub monitor: &'a MonitorInfo,
    pub side: Side,
    pub windows: Vec<isize>,
    pub player: Option<Player>,
}

/// Where the previews `of` something stand (px on the screen), their cards, and how
/// large they are (DIP).
fn place(of: &PeekOf) -> (RectI, Vec<Card>, (f32, f32)) {
    let s = of.monitor.scale;
    let cols = fit(of).unwrap_or_else(|| columns(of.windows.len(), of.side.is_vertical()));
    let (cards, size) = cards(of.windows.len(), cols, of.player.is_some());
    let (w, h) = ((size.0 * s).round() as i32, (size.1 * s).round() as i32);
    (geometry::beside(of.anchor, w, h, of.monitor.rect, (DOCK_GAP * s).round() as i32, of.side), cards, size)
}

/// The middle of the button, on the edge of the glass that is nearest (px in the
/// window).
fn springs_from(rect: RectI, anchor: RectI, window: RectI) -> Vector2 {
    let (x, y) = super::flyout::pop_origin(rect, anchor);
    Vector2 { x: x + (rect.left - window.left) as f32, y: y + (rect.top - window.top) as f32 }
}

impl Peek {
    pub fn open(dev: &RenderDevice, theme: &Theme, of: PeekOf) -> Result<Peek> {
        register_class();
        let s = of.monitor.scale;
        let (rect, cards, size) = place(&of);
        // Not all of the screen: that would be a full-screen window.
        let far = (FAR * s / 2.0).round() as i32;
        let m = of.monitor.rect;
        let window = match of.side {
            Side::Bottom => RectI { top: m.top + far, bottom: of.anchor.top, ..m },
            Side::Top => RectI { top: of.anchor.bottom, bottom: m.bottom - far, ..m },
            Side::Left => RectI { left: of.anchor.right, right: m.right - far, ..m },
            Side::Right => RectI { left: m.left + far, right: of.anchor.left, ..m },
        };
        let dev = dev.apart();
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = unsafe {
            CreateWindowExW(ex, CLASS, w!("Halong previews"), WS_POPUP, window.left, window.top, window.width(), window.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)?
        };
        let built = (|| {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32);
            }
            let mut visual = IslandVisual::beneath(&dev, hwnd)?;
            visual.set_pace(super::pace());
            visual.set_theme(theme)?;
            visual.content_from_island();
            visual.opens_from(0.5, if of.side == Side::Top { 0.0 } else { 1.0 });
            visual.resize_content(&dev, rect.width() as f32, rect.height() as f32)?;
            visual.set_shape(size_of_rect(rect), offset_in(rect, window), RADIUS * s, None, 0.0, false)?;
            Ok(visual)
        })();
        let visual = match built {
            Ok(v) => v,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        let peek = Peek {
            hwnd,
            key: of.key.to_string(),
            dock: of.dock,
            anchor: of.anchor,
            rect,
            live: of.windows.iter().map(|h| !super::winwatch::is_minimised(*h)).collect(),
            windows: of.windows,
            player: of.player,
            hover: None,
            pressed: None,
            press_at: (0, 0),
            failed_close: None,
            fresh: false,
            tracking: false,
            watch: Watch::new(of.dock),
            cards,
            size,
            visual,
            dev,
            scale: s,
            window,
            origin: springs_from(rect, of.anchor, window),
            thumbs: Vec::new(),
        };
        peek.clip(rect);
        Ok(peek)
    }

    /// The same glass goes on to another app: draw that right after this. False: it
    /// can't, as that is on another dock.
    pub fn turn(&mut self, of: PeekOf) -> Result<bool> {
        if of.dock != self.dock || of.monitor.scale != self.scale {
            return Ok(false);
        }
        // They can't travel with it.
        self.thumbs.clear();
        let was = self.rect;
        (self.rect, self.cards, self.size) = place(&of);
        self.origin = springs_from(self.rect, of.anchor, self.window);
        self.live = of.windows.iter().map(|h| !super::winwatch::is_minimised(*h)).collect();
        (self.key, self.anchor, self.windows, self.player) = (of.key.to_string(), of.anchor, of.windows, of.player);
        (self.hover, self.pressed, self.failed_close, self.watch) = (None, None, None, Watch::new(of.dock));
        self.visual.set_highlight_now(None, 0.0, Rgba(0, 0, 0, 0))?;
        self.visual.turn_page(&self.dev, self.rect.width() as f32, self.rect.height() as f32)?;
        self.visual.goes(Move::Follow);
        self.visual.set_shape(size_of_rect(self.rect), offset_in(self.rect, self.window), RADIUS * self.scale, None, 0.0, true)?;
        // All of the way, while it is on it.
        self.clip(self.rect.union(&was));
        self.arrives_after(spring::way_takes(Move::Follow).mul_f32(super::pace()));
        Ok(true)
    }

    /// Its button is there now. False: the glass has to go along, with `turn`.
    pub fn hangs_from(&mut self, anchor: RectI, monitor: &MonitorInfo, side: Side) -> bool {
        let of = PeekOf { key: &self.key, dock: self.dock, anchor, monitor, side, windows: self.windows.clone(), player: self.player.clone() };
        if place(&of).0 != self.rect {
            return false;
        }
        (self.anchor, self.origin) = (anchor, springs_from(self.rect, anchor, self.window));
        true
    }

    fn arrives_after(&self, time: Duration) {
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_THERE, time.as_millis().max(LEAST_WAY) as u32, None);
        }
    }

    /// The pointer meets the window only there (px on the screen).
    fn clip(&self, r: RectI) {
        let o = self.window;
        unsafe { SetWindowRgn(self.hwnd, Some(CreateRectRgn(r.left - o.left, r.top - o.top, r.right - o.left, r.bottom - o.top)), true) };
    }

    /// The glass stands still: here are the live pictures.
    pub fn there(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_THERE);
        }
        self.clip(self.rect);
        let (dx, dy) = ((self.rect.left - self.window.left) as f32 / self.scale, (self.rect.top - self.window.top) as f32 / self.scale);
        let picture = |c: &Card| RectF { x: c.picture.x + dx, y: c.picture.y + dy, ..c.picture };
        self.thumbs = self.windows.iter().zip(&self.live).zip(&self.cards).map(|((h, live), c)| live.then(|| Thumb::fitted_in(self.hwnd, *h, picture(c), self.scale)).flatten()).collect();
    }

    /// Whether window `i` can have a live picture.
    pub fn is_live(&self, i: usize) -> bool {
        self.live.get(i).copied().unwrap_or(false)
    }

    /// Draws the cards (one per window) and the buttons.
    pub fn draw(&self, text: &TextCache, theme: &Theme, windows: &[Shown]) {
        let res = draw_on(self.visual.content_surface(), &self.dev.dwrite, text, theme, self.scale, |p| {
            for (i, (c, w)) in self.cards.iter().zip(windows).enumerate() {
                let failed = self.failed_close == Some(i);
                let w = if failed { &Shown { title: tr("Windows refused the change").into(), ..w.clone() } } else { w };
                paint_card(p, c, w, self.is_live(i));
                paint_close(p, c);
            }
            if let Some(player) = &self.player {
                paint_keys(p, player, self.size);
            }
        });
        if let Err(e) = res {
            log::debug(&format!("taskbar preview draw failed: {e}"));
        }
    }

    pub fn show(&self) {
        // A movement begun before its window is there is over before it is seen.
        let hidden = self.visual.wait_inside();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if let Err(e) = hidden.and_then(|()| self.visual.set_content_opacity(1.0)).and_then(|()| self.visual.pop(self.origin, true)) {
            log::debug(&format!("taskbar previews are just there: {e}"));
        }
        self.arrives_after(spring::motion().popover().mul_f32(super::pace()));
    }

    /// It goes: the owner drops it once it has faded out: how long that takes (ms).
    pub fn leave(&mut self) -> u32 {
        self.thumbs.clear();
        self.clip(RectI { left: self.window.left, top: self.window.top, right: self.window.left, bottom: self.window.top });
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_THERE);
        }
        if let Err(e) = self.visual.pop(self.origin, false) {
            log::debug(&format!("taskbar previews just go: {e}"));
        }
        self.visual.pop_wait()
    }

    /// A client point (px) as the cards count it (DIP).
    fn dip(&self, x: i32, y: i32) -> (f32, f32) {
        ((x - self.rect.left + self.window.left) as f32 / self.scale, (y - self.rect.top + self.window.top) as f32 / self.scale)
    }

    /// What is under a client point (physical px).
    pub fn hit(&self, x: i32, y: i32) -> Option<PeekHit> {
        let (x, y) = self.dip(x, y);
        hit(&self.cards, self.player.as_ref().map(|p| (p, self.size)), x, y)
    }

    pub(super) fn scale(&self) -> f32 {
        self.scale
    }

    /// Where preview `k` is (screen px).
    pub(super) fn card_on_screen(&self, k: usize) -> Option<RectI> {
        let r = self.cards.get(k)?.rect;
        let px = |v: f32| (v * self.scale).round() as i32;
        let (left, top) = (self.rect.left + px(r.x), self.rect.top + px(r.y));
        Some(RectI { left, top, right: left + px(r.w), bottom: top + px(r.h) })
    }

    /// Lights up the card, its close button or the key under the pointer.
    pub fn show_hover(&mut self, theme: &Theme) {
        let lit = |r: RectF, radius: f32| Some((r, radius));
        let found = match self.hover {
            Some(PeekHit::Open(i)) => self.cards.get(i).and_then(|c| lit(c.rect, CARD_RADIUS)),
            Some(PeekHit::Close(i)) => self.cards.get(i).and_then(|c| lit(c.close, CLOSE / 2.0)),
            Some(PeekHit::Key(b)) => KEYS.iter().position(|k| *k == b).and_then(|i| {
                let r = keys_in(self.size)[i].inset(if b == PlayerButton::PlayPause { -KEY_HALO } else { 0.0 });
                lit(r, r.w / 2.0)
            }),
            None => None,
        };
        let s = self.scale;
        let px = found.map(|(r, _)| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s });
        // It lies over what is drawn, so all of it can be seen through it.
        let c = theme.glow();
        if let Err(e) = self.visual.set_highlight_now(px, found.map_or(CARD_RADIUS, |(_, q)| q) * s, c) {
            log::debug(&format!("taskbar preview hover failed: {e}"));
        }
    }

    /// The button is down at this client point: the light there gives way, and
    /// another spreads from the click. `None`: let go of.
    pub(super) fn press(&mut self, at: Option<(i32, i32)>, theme: &Theme) {
        let done = match at {
            Some((x, y)) => {
                let (x, y) = self.dip(x, y);
                self.visual.press((x * self.scale, y * self.scale), self.scale, play::light_on(theme))
            }
            None => self.visual.release(),
        };
        if let Err(e) = done {
            log::debug(&format!("taskbar preview press failed: {e}"));
        }
    }
}

fn size_of_rect(r: RectI) -> Vector2 {
    Vector2 { x: r.width() as f32, y: r.height() as f32 }
}

fn offset_in(r: RectI, window: RectI) -> Vector2 {
    Vector2 { x: (r.left - window.left) as f32, y: (r.top - window.top) as f32 }
}

impl Drop for Peek {
    fn drop(&mut self) {
        self.thumbs.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// What the pictures of the dock's popups stand on.
#[cfg(test)]
pub(super) mod pictures {
    use super::*;

    /// The dark and the light glass, by name; with `NP_GLASS=liquid` the clear kind.
    pub fn themes() -> [(&'static str, Theme); 2] {
        let kind = std::env::var("NP_GLASS").unwrap_or("live".into());
        ["glass", "light"].map(|n| (if n == "glass" { "dark" } else { n }, crate::config::parse(&format!("theme = \"{n}\"\n[general]\nglass = \"{kind}\"")).unwrap().active_theme().clone()))
    }

    /// The tint of its glass, top and bottom.
    pub fn tint(t: &Theme) -> (Rgba, Rgba) {
        t.liquid.map_or_else(|| glass::shades(t.tint, glass::is_dark(t)), |l| crate::render::liquid::shades(t, l))
    }

    /// Something colourful behind the glass, though nothing blurs it here.
    pub fn glass(p: &mut Painter, r: RectF, radius: f32) {
        let dark = glass::is_dark(p.theme);
        let (a, b) = if dark { (Rgba(0x3A, 0x2A, 0x9E, 0xFF), Rgba(0x1E, 0x62, 0xD0, 0xFF)) } else { (Rgba(0xF6, 0xD2, 0xC4, 0xFF), Rgba(0xC4, 0xD6, 0xF8, 0xFF)) };
        p.blend_rect(r, 0.0, a, b);
        let (top, bottom) = tint(p.theme);
        p.wash(r, radius, top, bottom, (0.0, r.y), (0.0, r.y + r.h));
        p.round_rect_stroke(r, radius, 1.0, glass::rim(dark));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` cards as they stand where there is room enough.
    fn usual(n: usize, vertical: bool, keys: bool) -> (Vec<Card>, (f32, f32)) {
        cards(n, columns(n, vertical), keys)
    }

    #[test]
    fn cards_stand_four_in_a_row_with_more_rows_below() {
        let (v, size) = usual(6, false, false);
        assert_eq!(size, (964.0, 372.0));
        assert_eq!((v[3].rect.y, v[4].rect.x, v[4].rect.y), (v[0].rect.y, v[0].rect.x, v[0].rect.y + 176.0));
        assert_eq!((v[0].rect.x, v[0].picture.w, v[0].picture.h), (13.0, 214.0, 128.0));
        assert!(v.windows(2).all(|c| c[1].rect.x >= c[0].rect.x + c[0].rect.w || c[1].rect.y >= c[0].rect.y + c[0].rect.h));
        // One is as wide as one, and down a side they stand below each other.
        assert_eq!(usual(1, false, false).1, (256.0, 196.0));
        assert_eq!((usual(3, true, false).1, usual(5, true, false).1.0), ((256.0, 548.0), 492.0));
    }

    /// The columns of previews on a screen this large, over a button in the middle of a
    /// dock along the bottom, or down the left side.
    fn columns_on((w, h): (i32, i32), n: usize, keys: bool, side: Side) -> Option<usize> {
        let screen = RectI { left: 0, top: 0, right: w, bottom: h };
        let anchor = if side == Side::Bottom { RectI { left: w / 2, top: h - 50, right: w / 2 + 40, bottom: h - 10 } } else { RectI { left: 20, top: h / 2, right: 60, bottom: h / 2 + 40 } };
        columns_that_fit(n, keys, side, anchor, screen, 1.0)
    }

    #[test]
    fn too_many_previews_do_not_fit() {
        let laptop = (1536, 864);
        let fits = |n, side| columns_on(laptop, n, false, side).is_some();
        assert!(fits(16, Side::Bottom) && !fits(17, Side::Bottom));
        assert!(fits(8, Side::Left));
        assert!(!fits(0, Side::Bottom));
        // A player's keys count too.
        assert!(columns_on((1536, 630), 12, false, Side::Bottom).is_some() && columns_on((1536, 630), 12, true, Side::Bottom).is_none());
    }

    #[test]
    fn vertical_previews_leave_the_anchor_free() {
        // An upright screen: nine would reach over their button, and no more than four
        // stand below each other, so there is a list.
        let upright = (760, 1000);
        assert_eq!(columns_on(upright, 9, false, Side::Left), None);
        assert_eq!(columns_on(upright, 8, false, Side::Left), Some(2));
        assert_eq!(columns_on((1536, 1000), 9, false, Side::Left), Some(3), "with room it is as before");
        // Too high for one column, but not for two; a player's keys can make it so.
        assert_eq!((columns_on((1536, 864), 4, false, Side::Left), columns_on((1536, 600), 4, false, Side::Left)), (Some(1), Some(2)));
        assert_eq!((columns_on((1536, 640), 3, false, Side::Left), columns_on((1536, 640), 3, true, Side::Left)), (Some(1), Some(2)));
        // Along the bottom the button isn't in the way.
        assert_eq!((columns_on(upright, 3, false, Side::Bottom), columns_on((1536, 600), 4, false, Side::Bottom)), (Some(3), Some(4)));
    }

    #[test]
    fn right_edge_uses_its_own_monitor() {
        // Upright and at 125 %, left of the main screen and higher than it.
        let screen = RectI { left: -950, top: -200, right: 0, bottom: 1050 };
        let monitor = MonitorInfo { id: "left".into(), rect: screen, scale: 1.25, primary: false };
        let left = RectI { left: -925, top: 400, right: -875, bottom: 450 };
        let right = RectI { left: -75, right: -25, ..left };
        for (side, anchor) in [(Side::Left, left), (Side::Right, right)] {
            let of = |n: isize| PeekOf { key: "a", dock: HWND::default(), anchor, monitor: &monitor, side, windows: (0..n).collect(), player: None };
            assert!(!fits(&of(9)) && fits(&of(8)), "{side:?}");
            let (r, cards, _) = place(&of(8));
            assert!(r.right <= anchor.left || r.left >= anchor.right, "{side:?}: {r:?} lies on the button");
            assert!(r.left >= screen.left && r.right <= screen.right && r.top >= screen.top && r.bottom <= screen.bottom, "{side:?}: {r:?}");
            assert_eq!(cards.len(), 8);
        }
    }

    fn player(can_previous: bool, can_toggle: bool, can_next: bool) -> Player {
        Player { key: 1, app: "a".into(), playing: true, can_toggle, can_previous, can_next }
    }

    #[test]
    fn keys_get_a_row_only_with_a_player_and_touch_no_card() {
        for vertical in [false, true] {
            let ((c, small), (same, large)) = (usual(2, vertical, false), usual(2, vertical, true));
            assert_eq!((c, small.0, small.1 + KEYS_H), (same.clone(), large.0, large.1));
            for k in keys_in(large) {
                assert!(same.iter().all(|c| k.y >= c.rect.y + c.rect.h) && k.y + k.h <= large.1 - PAD, "{k:?}");
                assert!(k.x >= PAD && k.x + k.w <= large.0 - PAD);
            }
        }
    }

    #[test]
    fn only_a_key_the_player_takes_can_be_pressed() {
        let (c, size) = usual(1, false, true);
        let mid = |r: RectF| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let at = |p: &Player, i: usize| {
            let (x, y) = mid(keys_in(size)[i]);
            hit(&c, Some((p, size)), x, y)
        };
        let all = player(true, true, true);
        assert_eq!([0, 1, 2].map(|i| at(&all, i)), KEYS.map(|b| Some(PeekHit::Key(b))));
        assert_eq!(at(&player(false, true, true), 0), None);
        assert_eq!(at(&player(true, true, false), 2), None);
        // Between two keys is no card either.
        assert_eq!(hit(&c, Some((&all, size)), size.0 / 2.0 + KEY_STEP / 2.0, mid(keys_in(size)[0]).1), None);
    }

    #[test]
    fn a_card_alone_starts_at_its_corner() {
        let c = Card::alone();
        assert_eq!((c.rect.x, c.rect.y, c.rect.w, c.rect.h), (0.0, 0.0, CARD.0, CARD.1));
        assert!(c.title.w > usual(1, false, false).0[0].title.w, "with room where the button was");
    }

    /// Previews with and without a player's keys, and one on its way over the
    /// screen. Run: NP_SHOTS=<folder> cargo test picture_previews -- --ignored
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_previews() {
        use crate::ui::painter::shot;
        for (name, theme) in pictures::themes() {
            for (n, vertical) in [(2, false), (6, false), (1, true)] {
                let (c, size) = usual(n, vertical, true);
                shot::take(&format!("peek-{name}-{n}"), size.0 as u32, size.1 as u32, |p| {
                    let p = &mut shot::as_if(p, &theme);
                    pictures::glass(p, RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, RADIUS);
                    for (i, c) in c.iter().enumerate() {
                        let icon = shot::app_icon(p, 80, '\u{E774}', Rgba(0x3B, 0x82, 0xF6, 0xFF));
                        let w = Shown { title: ["Chill mix", "", "A page with quite a long title of its own", "Report.docx"][i % 4].into(), front: i == 0, icon: Some(icon) };
                        paint_card(p, c, &w, i != 1);
                        if i != 1 {
                            let pic = shot::landscape(p, 400, 224, i);
                            p.image(&pic, fitted((400.0, 224.0), c.picture), 0.0);
                        }
                        paint_close(p, c);
                    }
                    paint_keys(p, &player(true, true, n == 2), size);
                    // The light under the pointer, over the key in the middle.
                    let k = keys_in(size)[1].inset(-KEY_HALO);
                    p.round_rect(k, k.w / 2.0, theme.glow());
                });
            }
        }
    }

    #[test]
    fn a_picture_keeps_its_shape_and_is_never_enlarged() {
        let area = RectF { x: 10.0, y: 20.0, w: 200.0, h: 100.0 };
        assert_eq!(fitted((1600.0, 800.0), area), area);
        assert_eq!(fitted((800.0, 800.0), area), RectF { x: 60.0, y: 20.0, w: 100.0, h: 100.0 });
        assert_eq!(fitted((50.0, 20.0), area), RectF { x: 85.0, y: 60.0, w: 50.0, h: 20.0 });
    }

    #[test]
    fn the_close_button_is_its_own_part_of_a_card() {
        let (c, _) = usual(2, true, false);
        let mid = |r: RectF| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (x, y) = mid(c[1].close);
        assert_eq!(hit(&c, None, x, y), Some(PeekHit::Close(1)));
        let (x, y) = mid(c[0].picture);
        assert_eq!(hit(&c, None, x, y), Some(PeekHit::Open(0)));
        assert_eq!(hit(&c, None, 1.0, 1.0), None);
    }
}
