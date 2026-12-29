//! The panels the dock opens (`[taskbar] panels`): one grows out of an island,
//! which turns into it while the others make room, or floats above what was
//! clicked. Here are the window it is in and its glass; what is on it belongs to
//! the island's tabs (`app::desk`). Start, which stands beside the apps, has a
//! window of its own (`launcher::host`).
//!
//! The window is as wide as the screen and stays where it is, so that glass can
//! spring anywhere in it. The pointer meets it only where the panel is.
//!
//! What grows out of an island starts as its double, in the very place of it.
//! The two change places in one moment (`go`), and again when the panel has
//! gone back into it, so nobody sees that there are two.
//!
//! From Smooth (GPL-3.0-only), changed since: there all of it is one window.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, IsWindow, KillTimer, LoadCursorW, PostMessageW, RegisterClassExW, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowLongPtrW, SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_GETOBJECT, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SYSKEYDOWN, WM_TIMER, WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::bar::{BarHit, Island};
use super::geometry::{self, Side};
use super::hide::Place;
use super::layout::{Gauge, Who};
use super::{Host, enter, islands};
use crate::config::{BarPanels, BatteryOpens, ClockOpens, Theme};
use crate::events::{WM_APP_ANIM_DONE, WM_APP_EVENT, WM_APP_FRAME};
use crate::layout::RectI;
use crate::log;
use crate::monitors::MonitorInfo;
use crate::panels::{DockShows, Load, QuickPage, Tall};
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::TextCache;

pub const CLASS: PCWSTR = w!("PixelPerchPanel");

/// The corners (DIP) of what grows, and of what floats.
pub const GROWN_RADIUS: f32 = 28.0;
pub const FLOATS_RADIUS: f32 = 24.0;
/// Between the dock and what floats above it (DIP): more where icons grow.
const GAP: f32 = 10.0;
const GAP_ZOOM: f32 = 16.0;
/// A panel never comes nearer to the far edge of the screen than this (DIP), and
/// is never higher than that: its window must not look like a full-screen one.
const FAR: f32 = 24.0;
const HIGHEST: f32 = 740.0;
/// Glass that floats has faded out after this (ms): a little longer than it takes.
const FADED_MS: u32 = 160;
/// Should a movement never say that it has ended.
const LOST_MS: u32 = 1500;
/// The panel is to be gone now.
pub const TIMER_GONE: usize = 1;

/// How a panel comes out of the dock.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Rise {
    /// Out of the island itself, which turns into it. `hold`: which part of its
    /// width stays where it is (0: its start).
    Grow { hold: f32 },
    /// Floating above the island, so far from it (DIP).
    Above { gap: f32 },
}

/// What happened to the window of a panel.
#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    pub hwnd: isize,
    pub msg: u32,
    pub wp: usize,
    pub lp: isize,
    /// What a keyboard that composes has put together, with `WM_IME_COMPOSITION`:
    /// what is done, and what still changes.
    pub typed: (Option<String>, Option<String>),
}

thread_local! {
    static LETTERS: RefCell<VecDeque<Letter>> = const { RefCell::new(VecDeque::new()) };
    /// A panel's window is being made or shown: what it says then says nothing.
    static MAKING: Cell<bool> = const { Cell::new(false) };
}

/// The next thing that happened to a panel.
pub fn next_letter() -> Option<Letter> {
    LETTERS.with_borrow_mut(VecDeque::pop_front)
}

/// Puts `new` behind the others. Of moves in a row only the last one counts.
fn put_letter(all: &mut VecDeque<Letter>, new: Letter) {
    match all.back_mut() {
        Some(last) if new.msg == WM_MOUSEMOVE && last.msg == WM_MOUSEMOVE && last.hwnd == new.hwnd => *last = new,
        _ => all.push_back(new),
    }
}

/// Whether the owner has to hear of that message.
fn matters(msg: u32) -> bool {
    const WM_MOUSELEAVE: u32 = 0x02A3;
    matches!(
        msg,
        WM_ACTIVATE | WM_CLOSE | WM_TIMER | WM_KEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_MOUSEWHEEL
            | WM_MOUSEHWHEEL | WM_CAPTURECHANGED | WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION | WM_APP_ANIM_DONE | WM_APP_FRAME
    )
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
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
    let own = |lp| unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    let app = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
    let leaves = msg == WM_ACTIVATE && (wp.0 & 0xFFFF) as u32 == WA_INACTIVE;
    if app == 0 {
        return own(lp);
    }
    if msg == WM_GETOBJECT {
        if crate::access::comes(hwnd, lp) {
            // It is drawn again, with its words noted.
            send(app, Letter { hwnd: hwnd.0 as isize, msg, wp: 0, lp: 0, typed: (None, None) });
        }
        return crate::access::answer(hwnd, wp, lp).unwrap_or_else(|| own(lp));
    }
    if msg == WM_IME_SETCONTEXT {
        // What is composed shows in our own field.
        return own(LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)));
    }
    if (msg == WM_ACTIVATE && !leaves) || MAKING.get() || !matters(msg) && !is_menu_key(msg, wp) {
        return own(lp);
    }
    let has = |kind: u32| msg == WM_IME_COMPOSITION && lp.0 as u32 & kind != 0;
    // These are only there now.
    let typed = (
        has(GCS_RESULTSTR.0).then(|| crate::app::ime_string(hwnd, GCS_RESULTSTR)),
        has(GCS_COMPSTR.0).then(|| crate::app::ime_string(hwnd, GCS_COMPSTR)),
    );
    send(app, Letter { hwnd: hwnd.0 as isize, msg, wp: wp.0, lp: lp.0, typed });
    LRESULT(0)
}

/// Shift+F10 comes as a system key, and is the menu key's other name.
fn is_menu_key(msg: u32, wp: WPARAM) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_F10, VK_SHIFT};
    msg == WM_SYSKEYDOWN && wp.0 as u16 == VK_F10.0 && crate::ui::focus::is_held(VK_SHIFT)
}

fn send(app: isize, l: Letter) {
    LETTERS.with_borrow_mut(|all| put_letter(all, l));
    unsafe {
        let _ = PostMessageW(Some(HWND(app as *mut _)), WM_APP_EVENT, WPARAM(0), LPARAM(0));
    }
}

/// The window for panels of a dock on `side` of a screen (px).
fn window_in(screen: RectI, scale: f32, side: Side) -> RectI {
    // The stage reaches further than the window, and that must not be all of it either.
    let high = (((HIGHEST + FAR) * scale).round() as i32).min(screen.height() - (3.0 * FAR * scale).round() as i32);
    match side {
        Side::Top => RectI { bottom: screen.top + high, ..screen },
        Side::Bottom => RectI { top: screen.bottom - high, ..screen },
        Side::Left | Side::Right => RectI { top: screen.top + (FAR * scale).round() as i32, bottom: screen.bottom - (FAR * scale).round() as i32, ..screen },
    }
}

/// A panel on the screen.
pub struct Grown {
    pub hwnd: HWND,
    pub visual: IslandVisual,
    /// Its own surfaces: they go with it.
    dev: RenderDevice,
    window: RectI,
    scale: f32,
    side: Side,
    rise: Rise,
    /// Where it is, or is going (px on the screen), and where it came out of.
    at: RectI,
    from: RectI,
    leaves: bool,
    /// How many movements are still to say that they have ended.
    moving: u32,
}

impl Grown {
    /// A panel of `place`, still out of sight. What it starts as is drawn on
    /// `surface()` next (for what floats: the panel itself, `size` px large), and
    /// then it is `show`n. What happens to its window is told to the island's
    /// program, whose window `app` is (raw HWND): it gets `WM_APP_EVENT` and reads
    /// its `letters`.
    pub fn new(dev: &RenderDevice, theme: &Theme, app: isize, place: &Spot, rise: Rise, size: (i32, i32)) -> Result<Grown> {
        register_class();
        let (scale, side) = (place.monitor.scale, place.side);
        let window = window_in(place.monitor.rect, scale, side);
        let dev = dev.apart();
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        MAKING.set(true);
        let made = (|| unsafe {
            let hwnd = CreateWindowExW(ex, CLASS, w!("Halong panel"), WS_POPUP, window.left, window.top, window.width(), window.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)?;
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, app);
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of::<BOOL>() as u32);
            // Nothing takes the pointer until there is something.
            SetWindowRgn(hwnd, Some(CreateRectRgn(0, 0, 0, 0)), false);
            let visual = (|| -> Result<IslandVisual> {
                let mut v = IslandVisual::new(&dev, hwnd)?;
                v.set_pace(super::pace());
                v.set_theme(theme)?;
                v.content_from_island();
                Ok(v)
            })();
            visual.map(|v| (hwnd, v)).inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })
        })();
        MAKING.set(false);
        let (hwnd, visual) = made?;
        let mut g = Grown { hwnd, visual, dev, window, scale, side, rise, at: place.from, from: place.from, leaves: false, moving: 0 };
        let (at, radius) = match rise {
            // It stands there with its double's corners.
            Rise::Grow { .. } => (place.from, place.from.height() as f32 / 2.0),
            Rise::Above { gap } => (g.above(place.from, size, gap), FLOATS_RADIUS * scale),
        };
        let hold = if let Rise::Grow { hold } = rise { hold } else { 0.5 };
        g.visual.opens_from(hold, if side == Side::Top { 0.0 } else { 1.0 });
        g.visual.resize_content(&g.dev, at.width() as f32, at.height() as f32)?;
        g.at = at;
        g.shape(radius, false)?;
        Ok(g)
    }

    pub fn surface(&self) -> &CompositionDrawingSurface {
        self.visual.content_surface()
    }

    /// The device its surfaces are made on.
    pub fn dev(&self) -> &RenderDevice {
        &self.dev
    }

    /// Where it is, or is going (px on the screen).
    pub fn rect(&self) -> RectI {
        self.at
    }

    /// Where its corner is in the window (px).
    pub fn corner(&self) -> (i32, i32) {
        (self.at.left - self.window.left, self.at.top - self.window.top)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn rise(&self) -> Rise {
        self.rise
    }


    /// Where a panel this large (px) floats beside `from`, centred on it.
    fn above(&self, from: RectI, (w, h): (i32, i32), gap: f32) -> RectI {
        let screen = RectI { top: self.window.top.min(from.top), bottom: self.window.bottom.max(from.bottom), ..self.window };
        let px = |v: f32| (v * self.scale).round() as i32;
        let margin = px(islands::MARGIN);
        // `beside` keeps the same distance from the dock as from the screen's ends.
        let r = geometry::beside(from, w, h, RectI { left: screen.left + margin - px(gap), right: screen.right - margin + px(gap), ..screen }, px(gap), self.side);
        let top = r.top.max(self.window.top).min((self.window.bottom - h).max(self.window.top));
        RectI { top, bottom: top + h, ..r }
    }

    fn shape(&mut self, radius: f32, animate: bool) -> Result<()> {
        let (r, o) = (self.at, self.window);
        let (size, at) = (Vector2 { x: r.width() as f32, y: r.height() as f32 }, Vector2 { x: (r.left - o.left) as f32, y: (r.top - o.top) as f32 });
        self.visual.set_shape(size, at, radius, None, 0.0, animate)?;
        self.moving += u32::from(animate);
        Ok(())
    }

    /// The pointer meets the window only where the panel is, or nowhere.
    fn clip(&self, on: bool) {
        let r = if on { self.at } else { RectI { left: self.window.left, top: self.window.top, right: self.window.left, bottom: self.window.top } };
        let o = self.window;
        unsafe { SetWindowRgn(self.hwnd, Some(CreateRectRgn(r.left - o.left, r.top - o.top, r.right - o.left, r.bottom - o.top)), false) };
    }

    /// Up it comes, with the keyboard. What floats springs out of what was
    /// clicked now; what grows still can't be seen, and waits for `go`.
    pub fn show(&mut self) {
        let floats = matches!(self.rise, Rise::Above { .. });
        // A movement begun before its window is there is over before it is seen.
        let hidden = if floats { self.visual.wait_inside() } else { self.visual.set_visible(false) };
        MAKING.set(true);
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
        }
        self.clip(floats);
        let done = hidden.and_then(|()| if floats { self.visual.come_out(self.springs_from(), true) } else { Ok(()) });
        if let Err(e) = done {
            log::debug(&format!("a panel of the dock isn't seen to open: {e}"));
        }
        super::winwatch::focus_flyout(self.hwnd);
        MAKING.set(false);
    }

    /// Where it springs out of (px in the window).
    fn springs_from(&self) -> Vector2 {
        let (x, y) = super::flyout::pop_origin(self.at, self.from);
        Vector2 { x: x + (self.at.left - self.window.left) as f32, y: y + (self.at.top - self.window.top) as f32 }
    }

    /// What was drawn last stands in the place of the island from now on: that one
    /// goes in the same moment.
    pub fn appears(&mut self) {
        if let Err(e) = self.visual.set_visible(true) {
            log::debug(&format!("a panel of the dock isn't seen: {e}"));
        }
    }

    /// Another page of `size` px takes the place of what is on it: draw that on
    /// `surface()` right after this, then `go` to where it belongs.
    pub fn turn(&mut self, (w, h): (i32, i32)) -> Result<()> {
        self.visual.turn_page(&self.dev, w as f32, h as f32)
    }

    /// The same page needs a surface of `size` px: draw it again after this.
    pub fn stretch(&mut self, (w, h): (i32, i32)) -> Result<()> {
        self.visual.resize_content(&self.dev, w as f32, h as f32)
    }

    /// It springs to `at` (px on the screen).
    pub fn go(&mut self, at: RectI) {
        self.leaves = false;
        self.at = at;
        self.clip(true);
        let radius = if matches!(self.rise, Rise::Above { .. }) { FLOATS_RADIUS } else { GROWN_RADIUS };
        if let Err(e) = self.shape(radius * self.scale, true) {
            log::debug(&format!("a panel of the dock doesn't grow: {e}"));
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_GONE);
        }
    }

    /// It is `size` px large after all, before anybody has seen it.
    pub fn stands(&mut self, size: (i32, i32)) {
        self.at = self.sized(size);
        if let Err(e) = self.shape(FLOATS_RADIUS * self.scale, false) {
            log::debug(&format!("a panel of the dock has another size: {e}"));
        }
    }

    /// What floats goes on to `from` (px on the screen), `size` px large there.
    pub fn float_to(&mut self, from: RectI, size: (i32, i32)) {
        let Rise::Above { gap } = self.rise else { return };
        self.from = from;
        self.go(self.above(from, size, gap));
    }

    /// Where it goes when it becomes this large (px): what grows keeps the side it
    /// stands on, and its place in the row.
    pub fn sized(&self, (w, h): (i32, i32)) -> RectI {
        match self.rise {
            Rise::Above { gap } => self.above(self.from, (w, h), gap),
            _ if self.side == Side::Top => RectI { right: self.at.left + w, bottom: self.at.top + h, ..self.at },
            _ => RectI { right: self.at.left + w, top: self.at.bottom - h, ..self.at },
        }
    }

    /// It goes: back to where it came out of, which is at `home` (px on the
    /// screen) now. What it turns into there was drawn after `turn`. The pointer
    /// meets what is behind it at once.
    pub fn leave(&mut self, home: RectI) {
        self.leaves = true;
        let mut wait = LOST_MS;
        let done = if matches!(self.rise, Rise::Above { .. }) {
            wait = self.visual.takes(i64::from(FADED_MS));
            self.visual.come_out(self.springs_from(), false)
        } else {
            (self.at, self.from) = (home, home);
            self.shape(home.height() as f32 / 2.0, true)
        };
        self.clip(false);
        if let Err(e) = done {
            log::debug(&format!("a panel of the dock doesn't go back: {e}"));
            wait = 1;
        }
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_GONE, wait, None);
        }
    }

    /// `WM_APP_ANIM_DONE` came for its window: whether it is back where it came out
    /// of, and can go. `TIMER_GONE` says the same.
    pub fn arrived(&mut self) -> bool {
        self.moving = self.moving.saturating_sub(1);
        if self.moving > 0 {
            return false;
        }
        if let Err(e) = self.visual.arrived() {
            log::debug(&format!("a panel's shadow failed: {e}"));
        }
        self.leaves && !matches!(self.rise, Rise::Above { .. })
    }
}

impl Drop for Grown {
    fn drop(&mut self) {
        MAKING.set(true);
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
        MAKING.set(false);
        crate::access::forget(self.hwnd);
    }
}

/// From where on a dock a panel comes.
#[derive(Clone, Debug)]
pub struct Spot {
    /// The dock's window (raw HWND).
    pub bar: isize,
    pub monitor: MonitorInfo,
    pub side: Side,
    /// The island it comes out of (px on the screen).
    pub from: RectI,
    pub(super) key: Option<Island>,
    /// How panels come out of this dock.
    pub rise: Rise,
}

impl Spot {
    /// How large a panel can be (DIP).
    pub fn room(&self) -> (f32, f32) {
        let s = self.monitor.scale;
        let screen = window_in(self.monitor.rect, s, self.side);
        let from_edge = match self.side {
            Side::Bottom => self.monitor.rect.bottom - self.from.bottom,
            Side::Top => self.from.top - self.monitor.rect.top,
            Side::Left | Side::Right => 0,
        };
        let (mut w, mut h) = (screen.width() as f32 / s - 2.0 * islands::MARGIN, (screen.height() - from_edge) as f32 / s - islands::MARGIN);
        if let Rise::Above { gap } = self.rise {
            if self.side.is_vertical() {
                w -= self.from.width() as f32 / s + gap;
            } else {
                h -= self.from.height() as f32 / s + gap;
            }
        }
        (w, h.min(HIGHEST))
    }

    /// Whether both come out of the same island, wherever that has been pushed.
    pub fn same_island(&self, other: &Spot) -> bool {
        self.bar == other.bar && self.key == other.key
    }
}

/// The parts of the dock `what` can come out of, the best first.
fn parts_for(what: DockShows) -> Vec<BarHit> {
    let gauge = |g| vec![BarHit::Gauge(g)];
    match what {
        DockShows::Home => vec![BarHit::Clock],
        DockShows::Tall(Tall::Quick(QuickPage::Tray)) => vec![BarHit::TrayMore, BarHit::Chevron, BarHit::Quick, BarHit::Battery, BarHit::Sound, BarHit::Net],
        DockShows::Tall(Tall::Quick(_)) => vec![BarHit::Quick, BarHit::Battery, BarHit::Sound, BarHit::Net, BarHit::Mic, BarHit::Camera, BarHit::Clock],
        DockShows::Tall(Tall::Load(Load::Cpu)) => gauge(Gauge::Cpu),
        DockShows::Tall(Tall::Load(Load::Memory)) => gauge(Gauge::Memory),
        DockShows::Tall(Tall::Limits) => gauge(Gauge::Limits),
        DockShows::Tall(Tall::Weather) => gauge(Gauge::Weather),
        DockShows::Tall(Tall::Drives) => gauge(Gauge::Disk),
        DockShows::Tall(Tall::Traffic) => vec![BarHit::Gauge(Gauge::Traffic), BarHit::Net],
        DockShows::Tall(Tall::ScreenTime) => gauge(Gauge::Screentime),
        DockShows::Tall(Tall::GitHub) => gauge(Gauge::GitHub),
        DockShows::Tall(Tall::Wallpapers) => gauge(Gauge::Wallpaper),
    }
}

/// What a click on `part` opens at the dock. `None`: something else, as before.
fn panel_for(part: BarHit, cfg: &crate::config::TaskbarCfg, islands: bool) -> Option<DockShows> {
    let quick = DockShows::Tall(Tall::Quick(QuickPage::Main));
    Some(match part {
        // Windows' own is a choice too.
        BarHit::Clock => return (cfg.clock_opens == ClockOpens::Home).then_some(DockShows::Home),
        BarHit::TrayMore => DockShows::Tall(Tall::Quick(QuickPage::Tray)),
        BarHit::Sound | BarHit::Battery | BarHit::Quick => return (cfg.battery != BatteryOpens::Windows).then_some(quick),
        // On one long dock they are buttons of their own.
        BarHit::Net | BarHit::Mic | BarHit::Camera if islands => return (cfg.battery != BatteryOpens::Windows).then_some(quick),
        BarHit::Gauge(g) => DockShows::Tall(match g {
            Gauge::Cpu => Tall::Load(Load::Cpu),
            Gauge::Memory => Tall::Load(Load::Memory),
            Gauge::Disk => Tall::Drives,
            Gauge::Weather => Tall::Weather,
            Gauge::Limits => Tall::Limits,
            Gauge::Screentime => Tall::ScreenTime,
            Gauge::Traffic => Tall::Traffic,
            Gauge::GitHub => Tall::GitHub,
            Gauge::Wallpaper => Tall::Wallpapers,
        }),
        _ => return None,
    })
}

/// Whether it grows out of its island, where that can be.
fn grows(what: DockShows) -> bool {
    matches!(what, DockShows::Home | DockShows::Tall(Tall::Quick(_)))
}

impl Host {
    /// From where on dock `i` something comes, if it is out and has the part for it.
    fn spot(&self, i: usize, what: DockShows) -> Option<Spot> {
        let b = &self.bars[i];
        if b.hiding.place() != Place::Out {
            return None;
        }
        let gap = if self.cfg.zoom { GAP_ZOOM } else { GAP };
        let part = parts_for(what).into_iter().find(|p| b.hits.iter().any(|(_, h)| h == p))?;
        let on = b.island_with(part);
        let rise = if on.is_some() && grows(what) && self.cfg.panels == BarPanels::Grow { Rise::Grow { hold: 0.0 } } else { Rise::Above { gap: if grows(what) { gap } else { GAP } } };
        // What floats springs out of what was clicked, which can share its island.
        let from = on.map(|(_, r)| r).filter(|_| matches!(rise, Rise::Grow { .. })).or_else(|| b.part_on_screen(part))?;
        Some(Spot { bar: b.hwnd.0 as isize, monitor: b.monitor.clone(), side: b.side, from, key: on.map(|(k, _)| k), rise })
    }

    /// What a click on `part` of dock `i` opens at the dock.
    pub(super) fn panel_of(&self, i: usize, part: BarHit) -> Option<DockShows> {
        panel_for(part, &self.cfg, self.bars[i].is_islands())
    }

    /// Dock `i` was asked for a panel by a click on `part`: whoever has it opens it.
    pub(super) fn ask_panel(&mut self, i: usize, what: DockShows) {
        let b = &self.bars[i];
        let from = self.spot(i, what).map(|s| s.from).unwrap_or_else(|| b.body());
        self.tip.hide();
        self.panel_asked = true;
        self.tx.send(crate::events::AppEvent::DockPanel { what, bar: b.hwnd.0 as isize, from, monitor: b.monitor.id.clone() });
    }

    /// The same for a key: no place was clicked, and the keyboard goes to the first
    /// thing there.
    pub(super) fn ask_panel_by_key(&mut self, i: usize, what: DockShows) {
        let b = &self.bars[i];
        self.panel_asked = true;
        self.tx.send(crate::events::AppEvent::DockPanel { what, bar: b.hwnd.0 as isize, from: RectI { left: 0, top: 0, right: 0, bottom: 0 }, monitor: b.monitor.id.clone() });
    }

    fn with_window(&mut self, bar: isize) -> Option<usize> {
        self.bars.iter().position(|b| b.hwnd.0 as isize == bar)
    }

    /// The panels of all docks are to close: their docks go, or stand elsewhere.
    pub(super) fn close_panels(&mut self) {
        for p in self.bars.iter_mut().filter_map(|b| b.panel.take()) {
            unsafe {
                let _ = PostMessageW(Some(HWND(p as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// From where `what` comes on the dock with this window (raw HWND). `None`: the
/// dock is away, has no part for it, or is too busy to say.
pub fn spot(bar: isize, what: DockShows) -> Option<Spot> {
    enter(|h| h.as_mut().and_then(|h| h.with_window(bar).and_then(|i| h.spot(i, what)))).flatten()
}

/// The same on the screen `monitor`: for a key, which is pressed nowhere.
pub fn spot_on(monitor: &str, what: DockShows) -> Option<Spot> {
    enter(|h| h.as_mut().and_then(|h| (0..h.bars.len()).find(|i| h.bars[*i].monitor.id == monitor).and_then(|i| h.spot(i, what)))).flatten()
}

/// The panel in the window `hwnd` takes `w` px for itself in the row of its dock,
/// in the place of the island at `spot`, and the others make room. From where to
/// where it stands there (px on the screen), or `None`: there is no such place.
pub fn take_room(spot: &Spot, hwnd: HWND, w: i32) -> Option<(i32, i32)> {
    enter(|h| {
        let h = h.as_mut()?;
        let i = h.with_window(spot.bar)?;
        let (kind, nth) = spot.key?;
        let hold = if let Rise::Grow { hold } = spot.rise { hold } else { 0.0 };
        let b = &mut h.bars[i];
        let ((x, dip), px) = b.ask_room(Who::Island(kind, nth), w as f32 / b.monitor.scale, hold)?;
        b.panel = Some(hwnd.0 as isize);
        b.give_room(Some((Who::Island(kind, nth), x, dip)));
        Some(px)
    })
    .flatten()
}

/// The panel floats, and the dock stays out for it.
pub fn float_over(bar: isize, hwnd: HWND) {
    enter(|h| {
        if let Some(h) = h.as_mut()
            && let Some(i) = h.with_window(bar)
        {
            h.bars[i].panel = Some(hwnd.0 as isize);
        }
    });
}

/// The panel is on its way back into its island: the others come back too. Where
/// that island is now.
pub fn give_back(spot: &Spot) -> Option<RectI> {
    enter(|h| {
        let h = h.as_mut()?;
        let i = h.with_window(spot.bar)?;
        let (kind, nth) = spot.key?;
        h.bars[i].take_back(Who::Island(kind, nth));
        h.bars[i].island_now((kind, nth))
    })
    .flatten()
}

/// The panel in `hwnd` stands in the place of its island (`on`), or the island is
/// there again and the panel gone.
pub fn lend(spot: &Spot, hwnd: HWND, on: bool) {
    enter(|h| {
        let Some(h) = h.as_mut() else { return };
        let Some(i) = h.with_window(spot.bar) else { return };
        if let Some(key) = spot.key.filter(|_| matches!(spot.rise, Rise::Grow { .. })) {
            h.bars[i].lend(key, on);
        }
        if !on && h.bars[i].panel == Some(hwnd.0 as isize) {
            if let Some((kind, nth)) = spot.key {
                h.bars[i].take_back(Who::Island(kind, nth));
            }
            h.bars[i].panel = None;
            h.refresh_hiding();
        }
    });
}

/// Draws the island at `spot` once more on `to`, which is as large as it is.
pub fn copy(spot: &Spot, dev: &RenderDevice, text: &TextCache, theme: &Theme, to: &CompositionDrawingSurface) {
    let done = enter(|h| {
        let h = h.as_mut()?;
        let i = h.with_window(spot.bar)?;
        Some(h.bars[i].copy(dev, text, theme, spot.key?, to))
    });
    if let Some(Some(Err(e))) = done {
        log::debug(&format!("an island has no double: {e}"));
    }
}

/// Whether the menu of a tray icon, asked for from the panel at `at` (px on the
/// screen) of that dock, is open or just coming: the panel stays for that.
pub fn waits_for_menu(bar: isize, at: RectI) -> bool {
    enter(|h| h.as_mut().is_some_and(|h| h.with_window(bar).is_some_and(|i| h.menu_over(i, at)))).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 1920, top: 0, right: 3840, bottom: 1080 };

    fn letter(msg: u32, lp: isize) -> Letter {
        Letter { hwnd: 7, msg, wp: 0, lp, typed: (None, None) }
    }

    #[test]
    fn of_moves_in_a_row_only_the_last_is_read_and_nothing_else_is_lost() {
        let mut all = VecDeque::new();
        for l in [letter(WM_MOUSEMOVE, 1), letter(WM_MOUSEMOVE, 2), letter(WM_LBUTTONDOWN, 2), letter(WM_MOUSEMOVE, 3), Letter { hwnd: 8, ..letter(WM_MOUSEMOVE, 4) }] {
            put_letter(&mut all, l);
        }
        assert_eq!(all.iter().map(|l| (l.msg == WM_MOUSEMOVE, l.lp)).collect::<Vec<_>>(), [(true, 2), (false, 2), (true, 3), (true, 4)]);
    }

    #[test]
    fn the_window_never_covers_a_whole_screen() {
        for (h, scale) in [(1080, 1.25), (768, 1.0), (1440, 1.0), (2160, 2.0)] {
            let screen = RectI { bottom: h, ..SCREEN };
            for side in [Side::Bottom, Side::Top, Side::Left, Side::Right] {
                let w = window_in(screen, scale, side);
                assert_eq!((w.left, w.right), (screen.left, screen.right));
                // Nor does its stage, which reaches 52 further.
                let left = (screen.height() - w.height()) as f32 / scale;
                assert!(left >= 48.0, "{side:?} {h}: {left}");
                match side {
                    Side::Bottom => assert_eq!(w.bottom, screen.bottom),
                    Side::Top => assert_eq!(w.top, screen.top),
                    _ => assert!(w.top > screen.top && w.bottom < screen.bottom),
                }
            }
        }
    }

    #[test]
    fn a_panel_has_no_more_room_than_there_is_beside_the_dock() {
        let monitor = MonitorInfo { id: "a".into(), rect: SCREEN, scale: 1.25, primary: true };
        let from = RectI { left: 3000, top: 1020, right: 3300, bottom: 1070 };
        let at = |rise| Spot { bar: 1, monitor: monitor.clone(), side: Side::Bottom, from, key: None, rise }.room();
        let (w, h) = at(Rise::Grow { hold: 0.0 });
        assert_eq!(w, 1520.0);
        // 864 DIP of screen, less three times 24 for the window, and the gaps.
        assert!((700.0..=740.0).contains(&h), "{h}");
        let above = at(Rise::Above { gap: 10.0 }).1;
        assert!((h.min(776.0) - above - 50.0).abs() < 40.0 && above < h, "{above} above the island, {h} out of it");
    }

    #[test]
    fn windows_signs_lead_to_quick_settings_and_each_gauge_to_its_own() {
        use crate::config::TaskbarCfg;
        let usual = TaskbarCfg::default();
        let quick = Some(DockShows::Tall(Tall::Quick(QuickPage::Main)));
        for p in [BarHit::Net, BarHit::Sound, BarHit::Battery, BarHit::Quick, BarHit::Mic, BarHit::Camera] {
            assert_eq!(panel_for(p, &usual, true), quick, "{p:?}");
        }
        assert_eq!(panel_for(BarHit::Net, &usual, false), None, "there it shows its speed");
        assert_eq!(panel_for(BarHit::Clock, &usual, true), Some(DockShows::Home));
        assert_eq!(panel_for(BarHit::Gauge(Gauge::Limits), &usual, false), Some(DockShows::Tall(Tall::Limits)));
        // Whoever wants Windows' own there keeps it.
        let windows = TaskbarCfg { clock_opens: ClockOpens::Windows, battery: BatteryOpens::Windows, ..usual };
        assert_eq!((panel_for(BarHit::Clock, &windows, true), panel_for(BarHit::Sound, &windows, true)), (None, None));
        assert_eq!(panel_for(BarHit::Start, &windows, true), None);
    }

    #[test]
    fn signs_and_clock_grow_and_everything_else_floats() {
        assert!(grows(DockShows::Home) && grows(DockShows::Tall(Tall::Quick(QuickPage::Sound))));
        assert!(!grows(DockShows::Tall(Tall::Limits)) && !grows(DockShows::Tall(Tall::Load(Load::Cpu))));
        assert_eq!(parts_for(DockShows::Home), [BarHit::Clock]);
        // Whatever of the signs is there will do.
        assert!(parts_for(DockShows::Tall(Tall::Quick(QuickPage::Main))).len() > 4);
    }
}
