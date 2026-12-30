//! The small glass label naming what the pointer rests on: a tray icon's
//! tip, an app's window, the date, Start. It springs out beside the dock
//! and never takes focus or the pointer. From one thing to the next the same
//! glass springs over, so its window is a strip as long as the screen, which
//! no click ever meets.
//!
//! From PixelPerch, with the look and the movement of Smooth.

use std::sync::Once;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, WNDCLASSEXW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::flyout::pop_origin;
use super::geometry::{self, Side};
use crate::config::Theme;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::monitors::MonitorInfo;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::render::spring::Move;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};

pub const CLASS: PCWSTR = w!("PixelPerchTip");

/// Smooth's sizes (DIP): corners, padding, the height of a line, the widest a tip
/// grows, and its gap from the dock; over icons that grow it is higher up.
const RADIUS: f32 = 11.0;
const PAD_X: f32 = 11.0;
const PAD_Y: f32 = 6.0;
const LINE_H: f32 = 17.0;
const TEXT: f32 = 12.5;
const MAX_W: f32 = 360.0;
const MAX_LINES: usize = 4;
const GAP: f32 = 9.0;
const GAP_GROWN: f32 = 19.0;

/// How long the pointer rests on something before it is named (ms), and how long
/// where it has just called the dock: whoever did is still looking for something.
const REST_MS: u32 = 450;
const CALLED_MS: u32 = 1000;
/// With a name up, the next one comes as soon as the pointer isn't only passing.
const NEXT_MS: u32 = 60;

pub(super) fn rest_ms(shown: bool, called: bool) -> u32 {
    match (shown, called) {
        (true, _) => NEXT_MS,
        (_, true) => CALLED_MS,
        _ => REST_MS,
    }
}

/// What a tip names, and where.
pub struct Named<'a> {
    pub text: &'a str,
    /// On the screen (px).
    pub anchor: RectI,
    pub mon: &'a MonitorInfo,
    pub side: Side,
    /// The icons there grow under the pointer.
    pub grown: bool,
    /// The dock's window (raw HWND), whose `TIMER_FADE` drops what has faded out.
    pub dock: isize,
}

/// The tip, when one is up.
#[derive(Default)]
pub struct Tip {
    shown: Option<TipWindow>,
    going: Vec<(TipWindow, Instant)>,
}

impl Tip {
    /// Shows a name toward the middle of the screen; one that is up goes there.
    /// Nothing shows for empty text.
    pub fn show(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme, n: &Named) {
        let lines = tip_lines(n.text);
        if lines.is_empty() {
            return self.hide();
        }
        if let Some(t) = &mut self.shown {
            match t.go(dev, cache, theme, &lines, n) {
                Ok(true) => return,
                Ok(false) => {}
                Err(e) => log::debug(&format!("taskbar tip doesn't move: {e}")),
            }
            self.hide();
        }
        match TipWindow::open(dev, cache, theme, &lines, n) {
            Ok(t) => self.shown = Some(t),
            Err(e) => log::debug(&format!("taskbar tip failed: {e}")),
        }
    }

    /// Like `show`, but a tip already up there with as many lines only has its
    /// words drawn again, with no blink: for words that change while shown.
    pub fn update(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme, n: &Named) {
        let lines = tip_lines(n.text);
        if let Some(t) = self.shown.as_mut().filter(|t| t.stays(&lines, n)) {
            match t.redraw(dev, cache, theme, &lines, n) {
                Ok(()) => return,
                Err(e) => log::debug(&format!("taskbar tip redraw failed: {e}")),
            }
        }
        self.show(dev, cache, theme, n);
    }

    /// The dock looks different from now on, and so does the name that is up.
    pub fn wear(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme) {
        if let Some(Err(e)) = self.shown.as_mut().map(|t| t.wear(dev, cache, theme)) {
            log::debug(&format!("taskbar tip keeps its old look: {e}"));
            self.hide();
        }
    }

    pub fn hide(&mut self) {
        let Some(t) = self.shown.take() else { return };
        if let Err(e) = t.visual.pop(t.origin, false) {
            log::debug(&format!("taskbar tip just goes: {e}"));
        }
        let ms = t.visual.pop_wait();
        let dock = t.dock;
        // Without a dock to tell when it has gone, it goes with the next one.
        self.going.push((t, Instant::now() + Duration::from_millis(u64::from(ms))));
        unsafe {
            SetTimer(Some(HWND(dock as *mut _)), super::TIMER_FADE, ms, None);
        }
    }

    /// Drops tips whose close animation has ended by `now`.
    pub fn sweep_due(&mut self, now: Instant) {
        self.going.retain(|(_, due)| *due > now);
    }

    /// Earliest deadline among tips still fading out.
    pub fn next_due(&self) -> Option<Instant> {
        self.going.iter().map(|(_, due)| *due).min()
    }

    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }
}

/// A tip's lines: blank ones dropped, at most `MAX_LINES`.
pub fn tip_lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).take(MAX_LINES).map(String::from).collect()
}

fn style(theme: &Theme) -> TextStyle {
    TextStyle { size: TEXT, color: theme.text, align: Align::Left, ellipsis: true, ..TextStyle::default() }
}

/// How large it is with these lines (DIP).
fn size_of(lines: &[String], width: impl Fn(&str) -> f32) -> (f32, f32) {
    let widest = lines.iter().map(|l| width(l)).fold(0.0, f32::max);
    ((widest.ceil() + 1.0 + 2.0 * PAD_X).min(MAX_W), 2.0 * PAD_Y + lines.len() as f32 * LINE_H)
}

fn paint(p: &mut Painter, lines: &[String], w: f32) {
    let st = style(p.theme);
    for (k, line) in lines.iter().enumerate() {
        p.text(line, RectF { x: PAD_X, y: PAD_Y + k as f32 * LINE_H, w: w - 2.0 * PAD_X, h: LINE_H }, &st);
    }
}

/// Where one this large (px) stands.
fn place(n: &Named, (w, h): (i32, i32)) -> RectI {
    let gap = if n.grown { GAP_GROWN } else { GAP };
    geometry::beside(n.anchor, w, h, n.mon.rect, (gap * n.mon.scale).round() as i32, n.side)
}

/// The strip in which it can go anywhere along the dock (px on the screen).
fn strip(n: &Named) -> RectI {
    let s = n.mon.scale;
    let px = |v: f32| (v * s).ceil() as i32;
    let m = n.mon.rect;
    let (deep, wide) = (px(GAP_GROWN + 2.0 * PAD_Y + MAX_LINES as f32 * LINE_H), px(GAP_GROWN + MAX_W));
    match n.side {
        Side::Bottom => RectI { top: n.anchor.top - deep, bottom: n.anchor.top, ..m },
        Side::Top => RectI { top: n.anchor.bottom, bottom: n.anchor.bottom + deep, ..m },
        // Not as high as the screen: nobody takes it for a full-screen window.
        Side::Left => RectI { left: n.anchor.right, right: n.anchor.right + wide, top: m.top + 1, ..m },
        Side::Right => RectI { left: n.anchor.left - wide, right: n.anchor.left, top: m.top + 1, ..m },
    }
}

fn holds(outer: RectI, r: RectI) -> bool {
    outer.union(&r) == outer
}

struct TipWindow {
    hwnd: HWND,
    visual: IslandVisual,
    dock: isize,
    /// What it names is here (px on the screen).
    anchor: RectI,
    words: Vec<String>,
    /// How wide they are drawn (DIP), and pixels in a DIP.
    wide: f32,
    scale: f32,
    window: RectI,
    /// Where it is, or is going (px on the screen).
    at: RectI,
    /// Where it springs out of (px in the window).
    origin: Vector2,
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl TipWindow {
    fn open(dev: &RenderDevice, cache: &TextCache, theme: &Theme, lines: &[String], n: &Named) -> Result<TipWindow> {
        register_class();
        let window = strip(n);
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = unsafe {
            CreateWindowExW(ex, CLASS, w!("Halong tip"), WS_POPUP, window.left, window.top, window.width(), window.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)?
        };
        // From here, Drop destroys the window.
        let visual = (|| {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), std::mem::size_of::<BOOL>() as u32);
                // Whatever is below gets every click: the glass itself is elsewhere (`stage`).
                SetWindowRgn(hwnd, Some(CreateRectRgn(0, 0, 0, 0)), false);
            }
            let mut v = IslandVisual::new(dev, hwnd)?;
            v.set_pace(super::pace());
            v.set_theme(theme)?;
            v.content_from_island();
            v.opens_from(0.5, if n.side == Side::Top { 0.0 } else { 1.0 });
            Ok(v)
        })();
        let visual = match visual {
            Ok(v) => v,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        let mut t = TipWindow::of(hwnd, visual, window);
        let at = t.takes(dev, cache, lines, n);
        t.at = at;
        t.visual.resize_content(dev, at.width() as f32, at.height() as f32)?;
        t.draw(dev, cache, theme)?;
        t.shape(n, false)?;
        let hidden = t.visual.wait_inside();
        unsafe {
            SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)?;
        }
        hidden.and_then(|()| t.visual.set_content_opacity(1.0))?;
        t.visual.pop(t.origin, true)?;
        Ok(t)
    }

    /// With no words yet.
    fn of(hwnd: HWND, visual: IslandVisual, window: RectI) -> TipWindow {
        TipWindow { hwnd, visual, dock: 0, anchor: window, words: Vec::new(), wide: 0.0, scale: 1.0, window, at: window, origin: Vector2 { x: 0.0, y: 0.0 } }
    }

    /// How wide it gets (DIP), and where it stands.
    fn measure(dev: &RenderDevice, cache: &TextCache, lines: &[String], n: &Named) -> (f32, RectI) {
        let (w, h) = size_of(lines, |l| cache.width(&dev.dwrite, l, TEXT, 400));
        let px = |v: f32| (v * n.mon.scale).round() as i32;
        (w, place(n, (px(w), px(h))))
    }

    /// These are its words from now on. Where that has it stand.
    fn takes(&mut self, dev: &RenderDevice, cache: &TextCache, lines: &[String], n: &Named) -> RectI {
        let (wide, at) = Self::measure(dev, cache, lines, n);
        (self.dock, self.anchor, self.words, self.wide, self.scale) = (n.dock, n.anchor, lines.to_vec(), wide, n.mon.scale);
        at
    }

    fn draw(&self, dev: &RenderDevice, cache: &TextCache, theme: &Theme) -> Result<()> {
        draw_on(self.visual.content_surface(), &dev.dwrite, cache, theme, self.scale, |p| paint(p, &self.words, self.wide))
    }

    /// New words can go where the old ones are: they name the same thing, and are as
    /// many. The same number of lines says nothing by itself: they may be about
    /// something on another screen.
    fn stays(&self, lines: &[String], n: &Named) -> bool {
        self.words.len() == lines.len() && self.dock == n.dock && self.anchor == n.anchor
    }

    /// Its glass and its words as the dock looks now.
    fn wear(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme) -> Result<()> {
        self.visual.set_pace(super::pace());
        self.visual.set_theme(theme)?;
        self.draw(dev, cache, theme)
    }

    fn shape(&mut self, n: &Named, moves: bool) -> Result<()> {
        let (r, o) = (self.at, self.window);
        let (x, y) = pop_origin(r, n.anchor);
        self.origin = Vector2 { x: x + (r.left - o.left) as f32, y: y + (r.top - o.top) as f32 };
        self.visual.set_shape(Vector2 { x: r.width() as f32, y: r.height() as f32 }, Vector2 { x: (r.left - o.left) as f32, y: (r.top - o.top) as f32 }, RADIUS * n.mon.scale, None, 0.0, moves)
    }

    /// The same glass goes on to name something else. False: that is out of its
    /// reach.
    fn go(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme, lines: &[String], n: &Named) -> Result<bool> {
        let (_, at) = Self::measure(dev, cache, lines, n);
        if n.dock != self.dock || !holds(self.window, at) {
            return Ok(false);
        }
        self.at = self.takes(dev, cache, lines, n);
        self.visual.turn_page(dev, at.width() as f32, at.height() as f32)?;
        self.draw(dev, cache, theme)?;
        self.visual.goes(Move::Follow);
        self.shape(n, true)?;
        Ok(true)
    }

    /// New words in the same place; it grows if they need more room, and never gets
    /// narrower, so it doesn't jump about as numbers change.
    fn redraw(&mut self, dev: &RenderDevice, cache: &TextCache, theme: &Theme, lines: &[String], n: &Named) -> Result<()> {
        let at = self.takes(dev, cache, lines, n);
        if at.width() > self.at.width() {
            self.at = at;
            self.visual.resize_content(dev, at.width() as f32, at.height() as f32)?;
            self.shape(n, false)?;
        }
        self.draw(dev, cache, theme)
    }
}

impl Drop for TipWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(scale: f32) -> MonitorInfo {
        MonitorInfo { id: "a".into(), rect: RectI { left: 1920, top: 0, right: 3840, bottom: 1080 }, scale, primary: true }
    }

    #[test]
    fn a_tip_keeps_its_first_lines_without_blanks() {
        assert_eq!(tip_lines("Wi-Fi\n\n  Internet access  \n"), vec!["Wi-Fi", "Internet access"]);
        assert_eq!(tip_lines("a\nb\nc\nd\ne").len(), 4);
        assert!(tip_lines("  \n ").is_empty());
    }

    #[test]
    fn a_name_comes_after_a_rest_and_the_next_one_follows_the_pointer() {
        assert_eq!((rest_ms(false, false), rest_ms(false, true)), (450, 1000), "whoever has just called the dock isn't pointing yet");
        assert_eq!((rest_ms(true, false), rest_ms(true, true)), (60, 60));
    }

    #[test]
    fn it_is_as_large_as_its_words_and_higher_over_icons_that_grow() {
        let wide = |l: &str| l.chars().count() as f32 * 7.0;
        assert_eq!(size_of(&["Settings".into()], wide), (56.0 + 1.0 + 22.0, 29.0));
        assert_eq!(size_of(&["x".repeat(200), "y".into()], wide), (MAX_W, 46.0));
        let mon = screen(1.25);
        let at = |side, grown, anchor| Named { text: "", anchor, mon: &mon, side, grown, dock: 1 };
        let cell = RectI { left: 2800, top: 1020, right: 2852, bottom: 1070 };
        let (low, high) = (place(&at(Side::Bottom, false, cell), (100, 36)), place(&at(Side::Bottom, true, cell), (100, 36)));
        assert_eq!((low.left, low.bottom, high.bottom), (2776, 1020 - 11, 1020 - 24));
        // Wherever along the dock it goes, that is in its window.
        for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
            let cell = match side {
                Side::Bottom => cell,
                Side::Top => RectI { left: 1920, top: 10, right: 1972, bottom: 60 },
                Side::Left => RectI { left: 1930, top: 400, right: 1980, bottom: 440 },
                Side::Right => RectI { left: 3780, top: 400, right: 3830, bottom: 440 },
            };
            let n = at(side, true, cell);
            assert!(holds(strip(&n), place(&n, (450, 100))), "{side:?}");
            let w = strip(&n);
            assert!(w.width() < 1920 || w.height() < 200, "{side:?}: it isn't as large as the screen");
        }
    }

    fn themes() -> [Theme; 2] {
        let plain = |t: Theme| Theme { backdrop: crate::config::Backdrop::Solid, ..t };
        super::super::peek::pictures::themes().map(|(_, t)| plain(t))
    }

    /// With Windows' own compositor, in no window: its glass, and the colour its words
    /// are written in.
    #[test]
    fn a_reused_tip_refreshes_its_glass() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cache = TextCache::default();
        let [dark, light] = themes();
        assert!(dark.is_dark() && !light.is_dark());
        let mon = screen(1.0);
        let cell = |x| RectI { left: x, top: 1020, right: x + 40, bottom: 1060 };
        let named = |text, x| Named { text, anchor: cell(x), mon: &mon, side: Side::Bottom, grown: false, dock: 1 };
        let mut t = TipWindow::of(HWND::default(), IslandVisual::nowhere(&dev), strip(&named("", 2800)));
        t.visual.set_theme(&dark).unwrap();
        t.dock = 1;
        assert!(t.go(&dev, &cache, &dark, &["Mail".into()], &named("Mail", 2800)).unwrap());
        let looks = |t: &TipWindow| {
            let all = super::super::again::pixels::of(&dev, t.visual.content_surface(), 20, 20);
            let ink = all.into_iter().max_by_key(|p| p[3]).unwrap();
            (t.visual.behind_it().unwrap(), ink[3] > 200 && ink[0] > 128)
        };
        let glass = |t: &Theme| (t.tint.0, t.tint.1, t.tint.2);
        assert_eq!(looks(&t), (glass(&dark), true), "light words on dark glass");
        // The dock turns light while it is up: this one too, with the words it has.
        let mut tip = Tip { shown: Some(t), going: Vec::new() };
        tip.wear(&dev, &cache, &light);
        let t = tip.shown.as_mut().unwrap();
        assert_eq!((looks(t), t.words.concat()), ((glass(&light), false), "Mail".into()));
        // And so it stays on the way to the next button.
        assert!(t.go(&dev, &cache, &light, &["Music".into()], &named("Music", 2900)).unwrap());
        assert_eq!(looks(t), (glass(&light), false));
    }

    #[test]
    fn same_line_count_does_not_reuse_another_monitor() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cache = TextCache::default();
        let (mon, other) = (screen(1.0), MonitorInfo { rect: RectI { left: 0, top: 0, right: 1920, bottom: 1080 }, ..screen(1.25) });
        let cell = |x| RectI { left: x, top: 1020, right: x + 40, bottom: 1060 };
        let here = Named { text: "", anchor: cell(2800), mon: &mon, side: Side::Bottom, grown: false, dock: 1 };
        let mut t = TipWindow::of(HWND::default(), IslandVisual::nowhere(&dev), strip(&here));
        let (one, two) = (["62%".to_string()], ["63%".to_string(), "".to_string()]);
        t.takes(&dev, &cache, &one, &here);
        assert!(t.stays(&["63%".into()], &here), "a number that goes up is only written anew");
        assert!(!t.stays(&two, &here));
        assert!(!t.stays(&one, &Named { anchor: cell(2700), ..here }), "its button has moved: the name goes there");
        let there = Named { anchor: cell(800), mon: &other, dock: 2, ..here };
        assert!(!t.stays(&one, &there));
        assert!(!t.go(&dev, &cache, &Theme::default(), &one, &there).unwrap(), "made anew, where that one is");
        assert_eq!((t.dock, t.words.len()), (1, 1), "nothing of it has changed");
    }

    /// Names on their glass, to look at.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_names() {
        use super::super::peek::pictures;
        use crate::ui::painter::shot;
        for (name, theme) in pictures::themes() {
            for (i, text) in ["Settings", "Bộ nhớ\n7.1 GB / 15.7 GB", "Claude  Tuần: còn 70%, đặt lại sau 2 giờ 13 phút\nCodex  Tuần: còn 15%"].into_iter().enumerate() {
                let lines = tip_lines(text);
                let mut size = (0.0, 0.0);
                shot::take("tip-size", 8, 8, |p| size = size_of(&lines, |l| p.text_width(l, &style(&theme))));
                shot::take(&format!("tip-{i}-{name}"), size.0.ceil() as u32, size.1.ceil() as u32, |p| {
                    let p = &mut shot::as_if(p, &theme);
                    pictures::glass(p, RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, RADIUS);
                    paint(p, &lines, size.0);
                });
            }
        }
    }
}
