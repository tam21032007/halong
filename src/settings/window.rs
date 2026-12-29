//! The Settings window: a sheet of the program's own glass in the middle of the
//! screen, moved by its empty head and closed by its cross or Esc. It stays open
//! beside other windows. Every change is written straight into config.toml, which
//! the island already watches, so it applies live; a slider shows what it does
//! while it is dragged, and is written once it is let go. All of it can be used
//! with the keyboard alone: Tab and the arrows go through it, Enter and Space
//! press, Esc puts the ring away and then the window.
//!
//! What is on it is `view`'s. The compositor glides and fades (`render::island`,
//! `render::list`), so nothing runs here while nothing is done.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_END, VK_ESCAPE, VK_HOME, VK_NEXT, VK_PRIOR, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, HICON, HTCAPTION, HTCLIENT, IDC_ARROW, IDC_IBEAM, IMAGE_ICON, IsIconic, KillTimer, LR_DEFAULTCOLOR, LoadCursorW,
    LoadIconW, LoadImageW, PostMessageW, RegisterClassExW, SM_CXSMICON, SM_CYSMICON, SW_RESTORE, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW, ShowWindow,
    WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_GETOBJECT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_REQUEST, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_RBUTTONUP, WM_SETCURSOR, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::apps::{self, AppsHit};
use super::calendars::{CalHit, PROVIDERS};
use super::edit::{self, SaveError, toml_array, toml_string};
use super::model::{Control, Does, Typed, languages, needs, slider_toml, slider_value, toggle_panel};
use super::more::Answer;
use super::notes;
use super::notes_view::NotesHit;
use super::pages::pages;
use super::tray;
use super::view::{self, Hit, LEAVES, RADIUS, SIZE, Spot, Typing, View, labels, lights_up};
use crate::access::{self, names};
use crate::app::{ime_steps, ime_string};
use crate::backup;
use crate::calendar::feeds::{self, Check};
use crate::config::{self, Config, Theme};
use crate::events::{AppEvent, EventSender, WM_APP_ANIM_DONE};
use crate::i18n::{tr, trf};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::monitors::{self, MonitorInfo};
use crate::notifications::windows_settings;
use crate::render::device::{OwnDevice, RenderDevice};
use crate::render::island::IslandVisual;
use crate::render::list::{self, Ink, List};
use crate::render::play::light_on;
use crate::taskbar::winwatch;
use crate::ui::field::Field;
use crate::ui::focus;
use crate::ui::hover;
use crate::ui::ime;
use crate::ui::menu::{self, Line, Of};
use crate::ui::painter::{Said, TextCache, draw_on, mirror_x};
use crate::ui::textbox::CTRL_A;
use crate::ui::touch;
use crate::window::tray::TrayCommand;

pub use crate::window::frame::{glass, raise};

const CLASS: PCWSTR = w!("PixelPerchSettings");
/// Windows' message when the pointer leaves the window.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Set in a key message's lparam while the key was down already.
const REPEATS: isize = 1 << 30;
/// It goes a little quicker than other things that spring up (112 ms of 120).
const GOES: f32 = 112.0 / 120.0;
const GOES_MS: i64 = 120;

thread_local! {
    /// The open window, so the tray brings it forward instead of opening a second.
    static OPEN: Cell<isize> = const { Cell::new(0) };
    /// True while `Win::handle` runs. Windows calls the window again from
    /// inside it (SetWindowPos, ReleaseCapture), and a second `&mut Win` then
    /// would alias the first (GHSA-rfh6-5x47-2vq6).
    static BUSY: Cell<bool> = const { Cell::new(false) };
    /// Messages that came while busy, handled as soon as it is done.
    static LATER: RefCell<VecDeque<(u32, WPARAM, LPARAM)>> = const { RefCell::new(VecDeque::new()) };
    /// The window's state when it was destroyed while busy: freed once
    /// `handle` has returned.
    static DOOMED: Cell<*mut Win> = const { Cell::new(std::ptr::null_mut()) };
}

/// What `refresh` and `reread` ask for, as messages so they wait their turn.
const WM_REDRAW_NOW: u32 = WM_APP + 101;
const WM_REREAD_NOW: u32 = WM_APP + 102;
/// The icons by the clock, or what is known of them, may have changed.
const WM_TRAY_NOW: u32 = WM_APP + 103;
/// `show_page`: its place among the pages.
const WM_PAGE_NOW: u32 = WM_APP + 104;
/// `picked`: which line of the menu.
const WM_PICKED_NOW: u32 = WM_APP + 105;
/// `on_places` has put them down.
const WM_TOWNS_NOW: u32 = WM_APP + 106;
/// Enough for nested messages; anything past it is dropped.
const MAX_LATER: usize = 64;

/// Looks again while a calendar link is being checked.
const TIMER_CHECK: usize = 1;
/// Looks again while the apps on this PC are being read.
const TIMER_APPS: usize = 2;
const CHECK_MS: u32 = 250;
/// Shows what a slider is at, while it is dragged: not for each step of the mouse.
const TIMER_TRY: usize = 3;
const TRY_MS: u32 = 30;
/// For some the dock's windows are all made anew, and with a dock that keeps its
/// room every maximised window moves: those wait until the hand rests.
const TRY_RESTED_MS: u32 = 200;
/// Which they are, all of `[taskbar]`.
const MAKES_DOCK_ANEW: [&str; 3] = ["height", "gap", "icons"];
/// Looks again while Windows' dialog for a backup is up.
const TIMER_BACKUP: usize = 4;
/// It has faded out.
const TIMER_GONE: usize = 5;

/// The most towns that are offered.
const TOWNS: usize = 6;

struct Win {
    hwnd: HWND,
    tx: EventSender,
    /// A graphics device of its own, which goes when the window does.
    dev: OwnDevice,
    list: List,
    visual: IslandVisual,
    text: TextCache,
    theme: Theme,
    view: View,
    /// What can be pressed beside the list.
    hits: Vec<(RectF, Hit)>,
    /// What was drawn there says, for screen readers.
    said: Said,
    /// What is lit: in the list or beside it, where, and its corners.
    lit: Option<(bool, RectF, f32)>,
    /// The mouse, as it shows (DIP).
    at: Option<(f32, f32)>,
    /// A finger down: where, its last height, and whether it has dragged.
    finger: Option<((f32, f32), f32, bool)>,
    /// Windows will say when the mouse leaves.
    tracking: bool,
    /// Pixels in a DIP: Windows' own scale, times `[general] size`.
    scale: f32,
    /// The slider that is "dragged" is moved by an arrow key held down.
    nudged: bool,
    /// The settings' text as a drag began, to try values in.
    tried: Option<String>,
    /// A value waits to be tried.
    trying: bool,
    cursor: ime::Cursor,
    /// It fades out.
    leaving: bool,
    /// The row whose menu is open.
    menu: Option<usize>,
}

/// Opens the Settings window, or brings it forward if it is already open.
pub fn open(dev: &RenderDevice, tx: &EventSender) {
    let open = OPEN.get();
    if open != 0 {
        let h = HWND(open as *mut _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            raise(h);
        }
        // On its way out it turns around.
        with_win(|w| w.come(false));
        return;
    }
    if let Err(e) = create(dev, tx) {
        log::debug(&format!("settings window failed: {e}"));
    }
}

/// Whether the key for it (`[keys] settings`) closes the window: `open`, `front`: it
/// and what has the keyboard (raw HWNDs, 0: none); `leaves`: it fades out already,
/// and comes back.
fn key_closes(open: isize, front: isize, leaves: bool) -> bool {
    open != 0 && open == front && !leaves
}

/// Closes the window when it is in front, as its cross does; else it is to be
/// opened or brought forward (false).
pub fn close_in_front() -> bool {
    let (open, mut leaves) = (OPEN.get(), false);
    with_win(|w| leaves = w.leaving);
    let closes = key_closes(open, winwatch::foreground().unwrap_or_default(), leaves);
    if closes {
        menu::close_of(HWND(open as *mut _));
        tell(WM_CLOSE);
    }
    closes
}

/// After a key that a hook took: Windows thinks another window was used last, and
/// leaves this one without the keyboard.
pub fn take_keyboard() {
    let open = OPEN.get();
    if open != 0 {
        winwatch::come_to_front(HWND(open as *mut _));
    }
}

/// Turns the open window to the page with this (English) title.
pub fn show_page(title: &str) {
    if let Some(i) = pages().iter().position(|p| p.title == title) {
        tell_with(WM_PAGE_NOW, i);
    }
}

/// Something it shows has changed elsewhere.
pub fn refresh() {
    tell(WM_REDRAW_NOW);
}

/// The settings themselves mean something else now.
pub fn reread() {
    tell(WM_REREAD_NOW);
}

/// The icons by the clock may be others now.
pub fn tray_changed() {
    tell(WM_TRAY_NOW);
}

/// Something was chosen in the menu of a row (`AppEvent::Picked`).
pub fn picked(id: u32) {
    tell_with(WM_PICKED_NOW, id as usize);
}

thread_local! {
    /// The places `on_places` brought, until the window takes them.
    static PLACES: RefCell<Option<(String, Vec<String>)>> = const { RefCell::new(None) };
}

/// The places called as was typed (`AppEvent::Places`).
pub fn on_places(asked: &str, names: &[String]) {
    if OPEN.get() != 0 {
        PLACES.set(Some((asked.to_string(), names.to_vec())));
        tell(WM_TOWNS_NOW);
    }
}

fn tell(msg: u32) {
    tell_with(msg, 0);
}

fn tell_with(msg: u32, what: usize) {
    let open = OPEN.get();
    if open != 0 {
        let _ = run(HWND(open as *mut _), msg, WPARAM(what), LPARAM(0));
    }
}

/// Where the window goes on this screen (px): in its middle, and never larger
/// than there is room.
fn place(m: &MonitorInfo) -> RectI {
    let (w, h) = size_on(m.rect, m.scale);
    let (left, top) = (m.rect.left + (m.rect.width() - w) / 2, m.rect.top + (m.rect.height() - h) / 2);
    RectI { left, top, right: left + w, bottom: top + h }
}

fn size_on(screen: RectI, scale: f32) -> (i32, i32) {
    let side = |want: f32, leaves: f32, there: i32| (want.min(there as f32 / scale - leaves) * scale).round() as i32;
    (side(SIZE.0, LEAVES.0, screen.width()), side(SIZE.1, LEAVES.1, screen.height()))
}

fn create(dev: &RenderDevice, tx: &EventSender) -> Result<()> {
    let Some(monitor) = monitors::cursor_monitor() else { return Ok(()) };
    let at = place(&monitor);
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            // The app icon (resource 1), for the dock and Alt+Tab.
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR)
                .map(|h| HICON(h.0))
                .unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW;
        let hwnd = CreateWindowExW(ex, CLASS, &HSTRING::from(tr("Settings")), WS_POPUP, at.left, at.top, at.width(), at.height(), None, None, Some(instance.into()), None)?;
        let win = match Win::new(hwnd, dev, tx, &monitor) {
            Ok(w) => w,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(win)) as isize);
        OPEN.set(hwnd.0 as isize);
        with_win(|w| {
            w.turned_to();
            w.redraw();
        });
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        with_win(|w| w.come(true));
    }
    Ok(())
}

fn state(hwnd: HWND) -> Option<&'static mut Win> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Win;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY; only
    // `run` and `with_win` call this, on the one UI thread, and `BUSY` keeps it
    // to one `&mut Win` at a time.
    unsafe { p.as_mut() }
}

/// Lends the open window's state, unless it is in the middle of a message.
fn with_win(f: impl FnOnce(&mut Win)) {
    let hwnd = HWND(OPEN.get() as *mut _);
    if hwnd.is_invalid() || BUSY.replace(true) {
        return;
    }
    if let Some(w) = state(hwnd) {
        f(w);
    }
    BUSY.set(false);
    free_doomed();
}

fn free_doomed() {
    let doomed = DOOMED.replace(std::ptr::null_mut());
    if !doomed.is_null() {
        // SAFETY: from Box::into_raw in `create`, taken out of the window in
        // WM_NCDESTROY, and no `&mut Win` is left now.
        drop(unsafe { Box::from_raw(doomed) });
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_GETOBJECT {
        // A screen reader asks; the first time the words are drawn anew for it.
        if access::comes(hwnd, lparam) {
            let _ = run(hwnd, WM_REDRAW_NOW, WPARAM(0), LPARAM(0));
        }
        return access::answer(hwnd, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) });
    }
    if msg == WM_NCDESTROY {
        access::forget(hwnd);
        let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Win;
        if !p.is_null() {
            if BUSY.get() {
                DOOMED.set(p);
            } else {
                drop(unsafe { Box::from_raw(p) });
            }
        }
        OPEN.set(0);
        return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    }
    if msg == WM_TIMER && wparam.0 == TIMER_GONE {
        // Outside `handle`: destroying frees the `Win` it would be using.
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_GONE);
            let _ = DestroyWindow(hwnd);
        }
        return LRESULT(0);
    }
    // Twice on its head isn't "as large as the screen".
    if msg == WM_NCLBUTTONDBLCLK {
        return LRESULT(0);
    }
    run(hwnd, msg, wparam, lparam).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

/// Hands one message to the window, or keeps it for later when the window is
/// in the middle of another; `None` leaves it to Windows.
fn run(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    if BUSY.get() {
        // Only what `handle` does something with; Windows does the rest now.
        // (WM_DPICHANGED's lparam points at a RECT that is gone by then.)
        let kept = [WM_CAPTURECHANGED, WM_ACTIVATE, WM_TIMER, WM_CLOSE, WM_REDRAW_NOW, WM_REREAD_NOW, WM_TRAY_NOW, WM_PAGE_NOW, WM_PICKED_NOW, WM_TOWNS_NOW];
        if kept.contains(&msg) {
            LATER.with_borrow_mut(|q| q.push_back((msg, wparam, lparam)));
        }
        return (msg == WM_CLOSE).then_some(LRESULT(0));
    }
    BUSY.set(true);
    let answer = state(hwnd).and_then(|w| w.handle(msg, wparam, lparam));
    for _ in 0..MAX_LATER {
        let Some((m, w, l)) = LATER.with_borrow_mut(|q| q.pop_front()) else { break };
        // Losing the mouse is old news once a new drag has taken it again.
        if m == WM_CAPTURECHANGED && unsafe { GetCapture() } == hwnd {
            continue;
        }
        if let Some(win) = state(hwnd) {
            let _ = win.handle(m, w, l);
        }
    }
    LATER.with_borrow_mut(|q| q.clear());
    BUSY.set(false);
    free_doomed();
    answer
}

fn glass_of(dev: &RenderDevice, hwnd: HWND, theme: &Theme, scale: f32, (w, h): (f32, f32)) -> Result<(IslandVisual, List)> {
    let mut visual = IslandVisual::new(dev, hwnd)?;
    visual.set_theme(theme)?;
    let (pw, ph) = ((w * scale).round(), (h * scale).round());
    visual.resize_content(dev, pw, ph)?;
    visual.set_shape(Vector2 { x: pw, y: ph }, Vector2 { x: 0.0, y: 0.0 }, RADIUS * scale, None, 0.0, false)?;
    let list = visual.list(dev, scale)?;
    Ok((visual, list))
}

impl Win {
    fn new(hwnd: HWND, dev: &RenderDevice, tx: &EventSender, m: &MonitorInfo) -> Result<Win> {
        // What an earlier window was told is no news; a dialog still up is.
        backup::forget();
        if backup::state() == backup::State::Choosing {
            set_timer(hwnd, TIMER_BACKUP, CHECK_MS);
        }
        let dev = dev.own();
        let cfg = read_config();
        let theme = cfg.active_theme().clone();
        let (w, h) = size_on(m.rect, m.scale);
        let size = (w as f32 / m.scale, h as f32 / m.scale);
        let (visual, list) = glass_of(&dev, hwnd, &theme, m.scale, size)?;
        Ok(Win {
            hwnd,
            tx: tx.clone(),
            dev,
            list,
            visual,
            text: TextCache::default(),
            theme,
            view: View::new(pages(), cfg, size),
            hits: Vec::new(),
            said: Said::default(),
            lit: None,
            at: None,
            finger: None,
            tracking: false,
            scale: m.scale,
            nudged: false,
            tried: None,
            trying: false,
            cursor: ime::Cursor::default(),
            leaving: false,
            menu: None,
        })
    }

    /// It springs up, or back when it was on its way out.
    fn come(&mut self, first: bool) {
        if !first && !std::mem::take(&mut self.leaving) {
            return;
        }
        kill_timer(self.hwnd, TIMER_GONE);
        let (w, h) = (self.view.size.0 * self.scale, self.view.size.1 * self.scale);
        ok(self.visual.pop(Vector2 { x: w / 2.0, y: h / 2.0 }, true));
    }

    /// It fades out, and then it is gone with all it has taken.
    fn go(&mut self) {
        if std::mem::replace(&mut self.leaving, true) {
            return;
        }
        self.stop_typing(true);
        let (w, h) = (self.view.size.0 * self.scale, self.view.size.1 * self.scale);
        self.visual.set_pace(GOES);
        ok(self.visual.pop(Vector2 { x: w / 2.0, y: h / 2.0 }, false));
        let ms = self.visual.takes(GOES_MS);
        self.visual.set_pace(1.0);
        set_timer(self.hwnd, TIMER_GONE, ms.max(1));
    }

    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // What is pressed while it fades out is meant for nothing any more.
        if self.leaving && matches!(msg, WM_LBUTTONDOWN | WM_KEYDOWN | WM_CHAR | WM_MOUSEWHEEL) {
            return Some(LRESULT(0));
        }
        match msg {
            WM_CLOSE => self.go(),
            WM_APP_ANIM_DONE => ok(self.visual.arrived()),
            WM_DPICHANGED => {
                let r = unsafe { &*(lparam.0 as *const RECT) };
                self.resize((wparam.0 & 0xFFFF) as f32 / 96.0, ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
            }
            WM_ACTIVATE => {
                if wparam.0 as u32 & 0xFFFF == WA_INACTIVE {
                    self.stop_typing(true);
                } else {
                    // Pick up edits made in the file or the island meanwhile.
                    self.read_again();
                }
                return None;
            }
            // Its head, where nothing is to be pressed, moves it.
            WM_NCHITTEST => {
                let mut p = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                unsafe {
                    let _ = ScreenToClient(self.hwnd, &mut p);
                }
                let at = self.unmirrored((p.x as f32 / self.scale, p.y as f32 / self.scale));
                return Some(LRESULT(if self.view.moves_by(at, &self.hits) { HTCAPTION } else { HTCLIENT } as isize));
            }
            WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
                let types = self.at.and_then(|at| self.under(at)).is_some_and(|(_, _, h)| matches!(h, Hit::Type(_)));
                unsafe {
                    SetCursor(LoadCursorW(None, if types { IDC_IBEAM } else { IDC_ARROW }).ok());
                }
                return Some(LRESULT(1));
            }
            WM_KEYDOWN => {
                if !self.on_key(VIRTUAL_KEY(wparam.0 as u16), lparam.0 & REPEATS != 0) {
                    return None;
                }
            }
            // Held down, an arrow moves a slider on and on: saved once it is let go.
            WM_KEYUP | WM_KILLFOCUS if self.nudged => {
                self.on_drag_end();
                return None;
            }
            WM_KILLFOCUS => {
                self.cursor.lost_keyboard(self.hwnd);
                return None;
            }
            WM_CHAR if self.view.typing.is_some() => self.on_char(wparam.0 as u16),
            // A keyboard that composes would show a box of its own, away from ours.
            WM_IME_SETCONTEXT => {
                let lp = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                return Some(unsafe { DefWindowProcW(self.hwnd, msg, wparam, lp) });
            }
            WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION | WM_IME_ENDCOMPOSITION if self.view.typing.is_some() => self.on_ime(msg, lparam.0 as u32),
            WM_IME_REQUEST if self.cursor.answer(self.hwnd, wparam.0, lparam) => return Some(LRESULT(1)),
            WM_LBUTTONDOWN => {
                let at = self.shown_at(lparam);
                self.put_ring_away();
                // A finger lost on the way never lifted: start afresh.
                self.finger = None;
                self.at = Some(at);
                // A finger may be scrolling: its tap counts when it lifts.
                if touch::from_finger() && !matches!(self.under(at), Some((_, _, Hit::Slider(..)))) {
                    self.finger = Some((at, at.1, false));
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                } else {
                    self.on_down(at);
                }
            }
            WM_MOUSEMOVE if self.finger.is_some() => {
                let (x, y) = self.shown_at(lparam);
                let mut by = 0.0;
                if let Some(((sx, sy), last, moved)) = self.finger.as_mut() {
                    *moved = *moved || touch::is_drag(x - *sx, y - *sy);
                    if *moved {
                        by = std::mem::replace(last, y) - y;
                    }
                }
                self.scroll_by(by);
            }
            WM_LBUTTONUP if self.finger.is_some() => {
                // Taken first: letting go of the mouse sends WM_CAPTURECHANGED
                // straight away, and that clears it.
                let finger = self.finger.take();
                unsafe {
                    let _ = ReleaseCapture();
                }
                if let Some((at, _, false)) = finger {
                    self.on_down(at);
                }
                // A finger leaves nothing under it to light up.
                self.at = None;
                self.light();
            }
            // Taken away (Alt+Tab, a dialog): no button-up follows.
            WM_CAPTURECHANGED => {
                self.finger = None;
                if self.view.drag.is_some() && !self.nudged {
                    self.on_drag_end();
                }
            }
            WM_MOUSEMOVE if self.view.drag.is_some() && !self.nudged => {
                let x = self.unmirrored(self.shown_at(lparam)).0;
                self.on_drag(x);
            }
            WM_LBUTTONUP if self.view.drag.is_some() && !self.nudged => self.on_drag_end(),
            WM_MOUSEMOVE => {
                if !touch::from_finger() {
                    self.track_leave();
                    self.at = Some(self.shown_at(lparam));
                    self.light();
                }
            }
            WM_LBUTTONUP => {
                ok(self.visual.release());
                ok(self.list.release());
            }
            // The menu for the text in a box, which is typed into from now on.
            WM_RBUTTONUP => {
                let at = self.shown_at(lparam);
                if matches!(self.under(at), Some((_, _, Hit::Type(_)))) {
                    self.on_down(at);
                    if let Some(t) = &self.view.typing {
                        crate::window::text_menu::show(self.hwnd, t.field.clicked(), crate::clipboard::watch::has_text(), &self.theme, &self.tx);
                    }
                }
            }
            WM_MOUSELEAVE => {
                (self.tracking, self.at) = (false, None);
                self.light();
            }
            WM_MOUSEWHEEL => {
                let notches = f32::from(((wparam.0 >> 16) & 0xFFFF) as i16) / 120.0;
                self.scroll_by(-notches * list::NOTCH);
            }
            WM_TIMER => self.on_timer(wparam.0),
            WM_REDRAW_NOW => self.redraw(),
            WM_PAGE_NOW if wparam.0 < self.view.pages.len() => self.turn_to(wparam.0),
            WM_PICKED_NOW => self.on_picked(wparam.0),
            WM_TOWNS_NOW => self.on_towns(),
            WM_TRAY_NOW => {
                if self.look_at_tray() {
                    self.redraw();
                }
            }
            WM_REREAD_NOW => {
                self.retitle();
                self.read_again();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn on_timer(&mut self, id: usize) {
        let goes_on = match id {
            TIMER_APPS => apps::looking(),
            TIMER_CHECK => feeds::check() == Check::Checking || self.view.rows().iter().any(|r| matches!(r.control, Control::Block(b) if b.busy())),
            TIMER_BACKUP => backup::state() == backup::State::Choosing,
            TIMER_TRY => {
                kill_timer(self.hwnd, id);
                return self.try_it();
            }
            _ => return,
        };
        if !goes_on {
            kill_timer(self.hwnd, id);
        }
        self.redraw();
    }

    // --------------------------------------------------------- places

    /// A point of the window, as it shows (DIP).
    fn shown_at(&self, lparam: LPARAM) -> (f32, f32) {
        ((lparam.0 & 0xFFFF) as i16 as f32 / self.scale, ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / self.scale)
    }

    /// The same as it is drawn, before mirroring.
    fn unmirrored(&self, (x, y): (f32, f32)) -> (f32, f32) {
        (if crate::i18n::rtl() { self.view.size.0 - x } else { x }, y)
    }

    /// `r` (DIP) as it shows, in whole pixels.
    fn px(&self, r: RectF) -> RectF {
        let r = if crate::i18n::rtl() { mirror_x(r, self.view.size.0) } else { r };
        in_px(r, self.scale)
    }

    /// What is under a point as it shows: whether it is in the list, where (in the
    /// list's own coordinates then), and what.
    fn under(&self, at: (f32, f32)) -> Option<(bool, RectF, Hit)> {
        let (x, y) = self.unmirrored(at);
        if let Some((r, h)) = self.hits.iter().rev().find(|(r, _)| r.contains(x, y)) {
            return Some((false, *r, h.clone()));
        }
        let (r, h) = self.view.hit_in_list(self.list.inside(at.0, at.1)?)?;
        Some((true, r, h))
    }

    /// Asks Windows for WM_MOUSELEAVE, once each time the mouse comes in.
    fn track_leave(&mut self) {
        if self.tracking {
            return;
        }
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
        self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
    }

    /// The light goes to what is under the pointer; over from its neighbour.
    fn light(&mut self) {
        let want = self.at.filter(|_| self.view.drag.is_none()).and_then(|at| self.under(at)).filter(|(.., h)| lights_up(h));
        let want = want.map(|(in_list, r, h)| {
            let (r, q) = match h {
                Hit::Nav(_) => (r, 12.0f32.min(r.h / 2.0)),
                Hit::Close | Hit::NotesBack => (r, r.h / 2.0),
                _ => hover::look(r, &self.view.shapes.borrow()),
            };
            (in_list, r, q)
        });
        let was = std::mem::replace(&mut self.lit, want);
        if was == want {
            return;
        }
        let glide = was.zip(want).is_some_and(|(a, b)| a.0 == b.0 && hover::neighbours(a.1, b.1));
        let (frame, rows) = match want {
            Some((false, r, q)) => (Some((r, q)), None),
            Some((true, r, q)) => (None, Some((r, q))),
            None => (None, None),
        };
        let place = frame.map(|(r, _)| self.px(r));
        ok(self.visual.set_hover(place, frame.map_or(0.0, |(_, q)| q * self.scale), self.theme.glow(), glide, hover::animations_on()));
        ok(self.list.set_hover(rows, glide));
    }

    // ------------------------------------------------------- drawing

    /// All of it anew.
    fn redraw(&mut self) {
        let theme = self.view.cfg.active_theme().clone();
        if theme != self.theme {
            ok(self.visual.set_theme(&theme));
            self.theme = theme;
        }
        self.measure();
        self.draw_frame();
        self.draw_list(true);
    }

    /// Where everything goes, which has to be known before anything is drawn.
    fn measure(&mut self) {
        let (view, mut laid) = (&self.view, None);
        // Any surface has a painter to measure with, and the frame's is drawn next.
        ok(draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &self.theme, self.scale, |p| laid = Some(view.measure(p))));
        if let Some(laid) = laid {
            self.view.laid = laid;
        }
    }

    fn draw_frame(&mut self) {
        let mut hits = Vec::new();
        let (mut ring, mut said) = (None, None);
        let (view, reads) = (&self.view, access::wanted(self.hwnd));
        ok(draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &self.theme, self.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(view.size.0);
            }
            if reads {
                p.keep_said();
            }
            view.draw_frame(p, &mut hits);
            ring = p.take_ring();
            said = p.take_said();
        }));
        self.hits = hits;
        let k = self.scale;
        ok(self.visual.set_ring(ring.map(|(r, q)| (in_px(r, k), q * k)), self.theme.accent));
        let focus = match self.view.focus {
            Some(Spot::Nav(i)) => Some((self.px(self.view.nav_rect(i).inset(-2.0)), 13.0 * k)),
            _ => None,
        };
        ok(self.visual.set_focus(focus, self.theme.text));
        self.said = said.unwrap_or_default();
    }

    /// The rows: `again` all that is near, or only what has just come near.
    fn draw_list(&mut self, again: bool) {
        let reads = access::wanted(self.hwnd);
        let at = self.view.list_at();
        let shown = if crate::i18n::rtl() { mirror_x(at, self.view.size.0) } else { at };
        let fresh = self.list.lay(shown, self.view.laid.total.max(1.0)).unwrap_or(true);
        // A screen reader is told of all that can be seen.
        let again = again || fresh || reads;
        if again {
            self.view.forget_drawn();
        }
        let (view, mut said) = (&self.view, Said::default());
        let ink = Ink { dwrite: &self.dev.dwrite, text: &self.text, theme: &self.theme };
        ok(self.list.draw(&ink, again, &mut |p, range| {
            if reads {
                p.keep_said();
            }
            view.draw_list(p, range);
            if let Some(s) = p.take_said() {
                said.words.extend(s.words);
                said.levels.extend(s.levels);
                said.switches.extend(s.switches);
                said.names.extend(s.names);
            }
        }));
        let ring = self.view.ringed().map(|(r, h)| {
            let r = if let Hit::Slider(_, track) = h { track } else { r };
            // As wide as the list there is no room around it.
            let wide = r.w + 1.0 > self.view.list_at().w;
            let around = if view::is_theme(&h) { r.inset(-6.0) } else if wide { r } else { r.inset(-2.0) };
            (around, view::focus_radius(&h, r) + (r.x - around.x))
        });
        ok(self.list.set_focus(ring));
        self.tell_cursor();
        self.light();
        if reads {
            self.publish(&said, ring.map(|(r, _)| r));
        }
    }

    /// Windows' own text cursor, and with it the lists of keyboards that compose,
    /// goes where the typing is.
    fn tell_cursor(&mut self) {
        let list = self.list.view();
        let at = self.view.typing.as_ref().and(self.view.caret.get()).map(|c| RectF { x: c.x + list.x, y: c.y + list.y - self.list.at(), ..c });
        let at = at.filter(|c| c.y > list.y && c.y + c.h < list.y + list.h);
        self.cursor.drawn(self.hwnd, at.map(|c| ime::in_window(c, self.scale, (0, 0))));
    }

    /// The list for screen readers: the frame, and what can be seen of the rows.
    fn publish(&self, said: &Said, ring: Option<RectF>) {
        let list = self.view.list_at();
        let off = self.list.at();
        let seen = |r: &RectF| r.y + r.h > off && r.y < off + list.h;
        let in_window = |r: RectF| RectF { x: r.x + list.x, y: r.y + list.y - off, ..r };
        let mut all = names::nodes(self.view.places(&self.hits), &self.said, |r| self.px(r));
        let hits: Vec<(RectF, Hit)> = self.view.in_rows.borrow().values().flatten().filter(|(r, _)| seen(r)).cloned().collect();
        let near = Said {
            words: said.words.iter().filter(|(r, _)| seen(r)).cloned().collect(),
            levels: said.levels.clone(),
            switches: said.switches.clone(),
            names: said.names.clone(),
        };
        all.extend(names::nodes(self.view.places(&hits), &near, |r| self.px(in_window(r))));
        let focus = match self.view.focus {
            Some(Spot::Nav(i)) => Some(self.px(self.view.nav_rect(i))),
            _ => ring.map(|r| self.px(in_window(r))),
        };
        access::publish(self.hwnd, tr("Settings"), all, focus);
    }

    fn scroll_by(&mut self, by: f32) {
        if by != 0.0 && self.list.scroll_by(by).unwrap_or_default() {
            self.draw_list(false);
        }
    }

    // -------------------------------------------------- size and settings

    /// The window at another scale, its middle at `middle` (px on the screen).
    fn resize(&mut self, own: f32, middle: (i32, i32)) {
        let scale = monitors::window_scale(self.hwnd, own, self.view.cfg.general.size.factor());
        let screen = monitors::enumerate().into_iter().find(|m| m.rect.contains(middle.0, middle.1)).or_else(monitors::cursor_monitor);
        let Some(screen) = screen.map(|m| m.rect) else { return };
        let (w, h) = size_on(screen, scale);
        let (x, y) = (middle.0 - w / 2, (middle.1 - h / 2).max(screen.top));
        self.scale = scale;
        self.view.size = (w as f32 / scale, h as f32 / scale);
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        match glass_of(&self.dev, self.hwnd, &self.theme, scale, self.view.size) {
            // The old glass goes with its stage. What was in sight stays there.
            Ok((visual, mut list)) => {
                list.begin_at(self.list.at());
                (self.visual, self.list, self.lit) = (visual, list, None);
            }
            Err(e) => log::debug(&format!("settings: no new glass: {e}")),
        }
        self.redraw();
    }

    /// `[general] size` may be another: the window grows or shrinks with it.
    fn follow_size(&mut self) {
        let own = unsafe { GetDpiForWindow(self.hwnd) } as f32 / 96.0;
        let factor = self.view.cfg.general.size.factor();
        if monitors::window_scale(self.hwnd, own, factor) == self.scale {
            return;
        }
        // The glass asks for it (`render::stage`), before the island has read it.
        monitors::set_size(self.view.cfg.general.size);
        let mut r = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut r) }.is_ok() {
            self.resize(own, ((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        }
    }

    fn read_again(&mut self) {
        // What is being tried isn't written yet.
        if self.view.drag.is_none() {
            self.view.cfg = read_config();
        }
        self.follow_size();
        self.redraw();
    }

    /// The window's name, in the current language.
    fn retitle(&self) {
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(tr("Settings")));
        }
    }

    // --------------------------------------------------- the keyboard

    /// A key: whether it meant anything here.
    fn on_key(&mut self, key: VIRTUAL_KEY, again: bool) -> bool {
        if self.view.typing.is_some() && self.type_key(key) {
            return true;
        }
        let page = self.list.view().h - 60.0;
        match key {
            VK_TAB => self.step(if focus::is_held(VK_SHIFT) { -1 } else { 1 }),
            // Held down it would switch on and off.
            VK_RETURN | VK_SPACE if again => {}
            VK_RETURN | VK_SPACE => self.press_spot(),
            VK_ESCAPE if self.view.focus.is_some() => self.put_ring_away(),
            VK_ESCAPE if self.view.notes.is_some() => self.close_notes(),
            VK_ESCAPE => self.go(),
            VK_PRIOR => self.scroll_by(-page),
            VK_NEXT => self.scroll_by(page),
            VK_HOME => self.scroll_by(f32::MIN),
            VK_END => self.scroll_by(f32::MAX),
            _ => match focus::arrow(key, crate::i18n::rtl()) {
                Some(way) => self.go_by(way),
                None => return false,
            },
        }
        true
    }

    fn put_ring_away(&mut self) {
        if self.view.focus.take().is_some() {
            ok(self.visual.set_focus(None, self.theme.text));
            ok(self.list.set_focus(None));
        }
    }

    /// The ring goes to a page at the side.
    fn ring_page(&mut self, i: usize) {
        self.view.focus = Some(Spot::Nav(i));
        self.draw_frame();
        self.draw_list(false);
    }

    /// Tab: to the next thing to press, over the open page's name and back.
    fn step(&mut self, by: isize) {
        self.stop_typing(true);
        if self.view.notes.is_some() {
            let now = if let Some(Spot::Note(i)) = self.view.focus { Some(i) } else { None };
            let to = focus::step(now, by, self.view.in_row(0).len());
            return self.ring_note(to);
        }
        let from = match self.view.focus {
            Some(Spot::Row(row, nth)) => {
                let next = nth as isize + by;
                if (0..self.view.in_row(row).len() as isize).contains(&next) {
                    return self.put(row, next as usize);
                }
                Some(row)
            }
            _ => None,
        };
        match self.next_row(from, by) {
            Some((row, n)) => self.put(row, if by > 0 { 0 } else { n - 1 }),
            None => self.ring_page(self.view.page),
        }
    }

    fn ring_note(&mut self, to: Option<usize>) {
        self.view.focus = to.map(Spot::Note);
        if let Some((r, _)) = to.and_then(|i| self.view.in_row(0).get(i).cloned()) {
            ok(self.list.reveal(r));
        }
        self.draw_list(false);
    }

    /// The next row (or the one before) with anything to press in it, brought
    /// into sight, and how many things there are. From none: the first, or last.
    fn next_row(&mut self, from: Option<usize>, by: isize) -> Option<(usize, usize)> {
        let all: Vec<(usize, RectF)> = self.view.laid.rows.iter().map(|p| (p.row, p.card)).collect();
        let mut i = match from.and_then(|f| all.iter().position(|(r, _)| *r == f)) {
            Some(i) => i as isize,
            None if by > 0 => -1,
            None => all.len() as isize,
        } + by;
        while let Some((row, card)) = usize::try_from(i).ok().and_then(|i| all.get(i)) {
            // Only what is near has been drawn.
            self.show(*card);
            let n = self.view.in_row(*row).len();
            if n > 0 {
                return Some((*row, n));
            }
            i += by;
        }
        None
    }

    /// Scrolls until `r` of the list is in sight, and draws what comes near.
    fn show(&mut self, r: RectF) {
        if self.list.reveal(r).unwrap_or_default() {
            self.draw_list(false);
        }
    }

    /// The ring goes to the `nth` thing in `row`, all of which comes into sight.
    fn put(&mut self, row: usize, nth: usize) {
        self.view.focus = Some(Spot::Row(row, nth));
        if let Some((r, _)) = self.view.in_row(row).get(nth) {
            ok(self.list.reveal(*r));
        }
        ok(self.visual.set_focus(None, self.theme.text));
        self.draw_list(false);
    }

    /// An arrow: a slider moves, or the ring goes that way.
    fn go_by(&mut self, way: (f32, f32)) {
        let by = if way.0 + way.1 > 0.0 { 1 } else { -1 };
        match self.view.focus {
            None => self.step(1),
            Some(Spot::Note(i)) => {
                let rects: Vec<RectF> = self.view.in_row(0).iter().map(|(r, _)| *r).collect();
                match rects.get(i).and_then(|r| focus::go(&rects, *r, way)) {
                    Some(to) => self.ring_note(Some(to)),
                    None => self.scroll_by(way.1 * list::NOTCH),
                }
            }
            Some(Spot::Nav(i)) if way.0 == 0.0 => self.ring_page((i as isize + by).clamp(0, self.view.pages.len() as isize - 1) as usize),
            // Into the page.
            Some(Spot::Nav(i)) => {
                if way.0 > 0.0 {
                    if i != self.view.page {
                        self.turn_to(i);
                    }
                    self.view.focus = None;
                    self.step(1);
                }
            }
            Some(Spot::Row(row, nth)) => {
                let here = self.view.in_row(row);
                let rects: Vec<RectF> = here.iter().map(|(r, _)| *r).collect();
                let Some(at) = rects.get(nth).copied() else { return self.step(by) };
                if way.0 != 0.0 && matches!(here[nth].1, Hit::Slider(..)) {
                    return self.nudge(row, way.0);
                }
                if let Some(to) = focus::go(&rects, at, way) {
                    return self.put(row, to);
                }
                if way.0 < 0.0 {
                    return self.ring_page(self.view.page);
                }
                if way.1 != 0.0
                    && let Some((to, _)) = self.next_row(Some(row), by)
                {
                    let there: Vec<RectF> = self.view.in_row(to).iter().map(|(r, _)| *r).collect();
                    self.put(to, below(&there, at, by > 0));
                }
            }
        }
    }

    /// A slider that is still being moved is saved now, while it is known which
    /// one it is: its row stands for another one on the next page.
    fn let_go(&mut self) {
        if self.view.drag.is_some() {
            self.on_drag_end();
        }
    }

    /// A step of a slider, shown at once and saved when the key is let go.
    fn nudge(&mut self, row: usize, way: f32) {
        let Some(Control::Slider { min, max, step, get, .. }) = self.view.rows().get(row).map(|r| &r.control) else { return };
        let now = match self.view.drag {
            Some((i, _, v)) if i == row => v,
            _ => get(&self.view.cfg),
        };
        let v = slider_value((now + way * step - min) / (max - min), *min, *max, *step);
        self.view.drag = Some((row, RectF::default(), v));
        self.nudged = true;
        self.try_soon(row);
        self.draw_list(true);
    }

    /// Enter or Space: what a click would do.
    fn press_spot(&mut self) {
        let hit = match self.view.focus {
            None => return,
            Some(Spot::Nav(i)) => Some(Hit::Nav(i)),
            _ => self.view.ringed().map(|(_, h)| h),
        };
        // The arrows move a slider.
        let Some(hit) = hit.filter(|h| !matches!(h, Hit::Slider(..))) else { return };
        let before = self.view.focus;
        self.press(hit.clone(), 0.0);
        self.view.focus = match hit {
            // To the versions, or out of them.
            Hit::WhatsNew => Some(Spot::Note(0)),
            Hit::Close | Hit::Type(_) => None,
            _ => before,
        };
        // Something was taken off a list: on to what stands there now.
        if let Some(Spot::Row(row, nth)) = self.view.focus {
            let n = self.view.in_row(row).len();
            self.view.focus = n.checked_sub(1).map(|last| Spot::Row(row, nth.min(last)));
        }
        self.draw_frame();
        self.draw_list(false);
    }

    // --------------------------------------------------------- typing

    /// The box of a row takes the keyboard.
    fn type_into(&mut self, row: usize) {
        if self.view.typing.as_ref().is_some_and(|t| t.row == row) {
            return;
        }
        self.stop_typing(true);
        let Some(Control::Text(typed)) = self.view.rows().get(row).map(|r| &r.control) else { return };
        // Long enough for the secret link of a calendar.
        let mut field = Field::with_room(1024);
        field.text = self.view.text_of(*typed);
        field.focus(self.hwnd);
        if !field.text.is_empty() {
            field.on_char(CTRL_A, self.hwnd);
        }
        self.view.typing = Some(Typing { row, field, ime: String::new() });
        self.draw_list(true);
    }

    /// Done with it; `keep`: what was typed counts.
    fn stop_typing(&mut self, keep: bool) {
        let Some(mut t) = self.view.typing.take() else { return };
        t.field.let_go();
        if keep {
            self.typed(t.row, t.field.text.trim().to_string(), false);
        }
        self.cursor.drawn(self.hwnd, None);
        self.redraw();
    }

    /// Whether the key meant something to the box.
    fn type_key(&mut self, key: VIRTUAL_KEY) -> bool {
        match key {
            VK_RETURN => {
                let Some(t) = &mut self.view.typing else { return false };
                let (row, text) = (t.row, t.field.text.trim().to_string());
                self.typed(row, text, true);
            }
            VK_ESCAPE => self.stop_typing(false),
            VK_TAB => return false,
            // As a letter it comes again.
            VK_SPACE => {}
            _ => {
                let Some(t) = &mut self.view.typing else { return false };
                if t.field.on_key(key) {
                    self.draw_list(true);
                } else {
                    // Up and down mean nothing in one line, and letters come later.
                    return focus::arrow(key, false).is_some();
                }
            }
        }
        true
    }

    fn on_char(&mut self, unit: u16) {
        let Some(t) = &mut self.view.typing else { return };
        // Enter, Esc and Tab have been keys already. Nothing that is typed here
        // needs two halves.
        let Some(c) = char::from_u32(unit.into()).filter(|c| !['\r', '\n', '\t', '\u{1b}'].contains(c)) else { return };
        t.field.on_char(c, self.hwnd);
        self.draw_list(true);
    }

    fn on_ime(&mut self, msg: u32, flags: u32) {
        match msg {
            WM_IME_STARTCOMPOSITION => {
                if let Some(t) = &mut self.view.typing {
                    t.ime.clear();
                }
                self.cursor.composing(self.hwnd, true);
            }
            WM_IME_COMPOSITION => {
                if flags & GCS_RESULTSTR.0 != 0 {
                    let done = ime_string(self.hwnd, GCS_RESULTSTR);
                    self.retype(&done);
                    if let Some(t) = &mut self.view.typing {
                        t.ime.clear();
                    }
                    // What is composed next starts here.
                    self.cursor.composing(self.hwnd, false);
                    self.cursor.composing(self.hwnd, true);
                }
                if flags & GCS_COMPSTR.0 != 0 || flags & GCS_RESULTSTR.0 == 0 {
                    let now = if flags & GCS_COMPSTR.0 != 0 { ime_string(self.hwnd, GCS_COMPSTR) } else { String::new() };
                    self.retype(&now);
                }
            }
            _ => {
                self.retype("");
                self.cursor.composing(self.hwnd, false);
            }
        }
    }

    /// The word that is composed is `want` now.
    fn retype(&mut self, want: &str) {
        let hwnd = self.hwnd;
        let Some(t) = &mut self.view.typing else { return };
        let (back, add) = ime_steps(&t.ime, want);
        (0..back).for_each(|_| t.field.on_char('\u{8}', hwnd));
        add.chars().for_each(|c| t.field.on_char(c, hwnd));
        t.ime = want.to_string();
        self.draw_list(true);
    }

    /// What was typed in a row counts: on Enter (`asked`), or as it is left.
    fn typed(&mut self, row: usize, text: String, asked: bool) {
        let Some(Control::Text(typed)) = self.view.rows().get(row).map(|r| &r.control) else { return };
        let typed = *typed;
        let is_new = text != self.view.text_of(typed);
        match typed {
            Typed::Key { table, key, .. } => {
                if is_new {
                    self.write(table, key, &toml_string(&text));
                }
                if asked {
                    self.stop_typing(false);
                }
            }
            Typed::Town => {
                if is_new {
                    self.write("widgets", "place", &toml_string(&text));
                    self.view.towns.clear();
                }
                // Which one of them, when there are several of that name.
                if asked && !text.is_empty() && !text.contains(',') {
                    crate::widgets::weather::find(text, self.tx.clone());
                }
                if asked {
                    self.stop_typing(false);
                }
            }
            // These are looked at on the web, so only when asked for.
            Typed::Calendar if asked && !text.is_empty() => {
                feeds::add(&text);
                self.stop_typing(false);
                set_timer(self.hwnd, TIMER_CHECK, CHECK_MS);
            }
            Typed::Limits if asked && !text.is_empty() => {
                match crate::ai::own::add(&text, &self.view.cfg.limits.sources) {
                    Some(new) => self.write("limits", "sources", &toml_array(&new)),
                    None => set_timer(self.hwnd, TIMER_CHECK, CHECK_MS),
                }
                self.stop_typing(false);
            }
            Typed::Calendar | Typed::Limits => {}
        }
    }

    /// The places called as was typed have come.
    fn on_towns(&mut self) {
        let Some((asked, mut names)) = PLACES.take() else { return };
        if asked != self.view.cfg.widgets.place {
            return;
        }
        names.truncate(TOWNS);
        // Only one: that is the one.
        self.view.towns = if names.len() > 1 { names } else { Vec::new() };
        self.redraw();
    }

    // -------------------------------------------------------- pressing

    fn on_down(&mut self, at: (f32, f32)) {
        let Some((in_list, _, hit)) = self.under(at) else { return self.stop_typing(true) };
        let light = light_on(&self.theme);
        if in_list {
            if let Some((x, y)) = self.list.inside(at.0, at.1) {
                ok(self.list.press(x, y));
            }
        } else {
            ok(self.visual.press((at.0 * self.scale, at.1 * self.scale), self.scale, light));
        }
        if !matches!(hit, Hit::Type(_)) {
            self.stop_typing(true);
        }
        let x = self.unmirrored(at).0;
        self.press(hit, x);
    }

    /// A press on `hit`, with the mouse at `x` or with a key.
    fn press(&mut self, hit: Hit, x: f32) {
        // An arrow is held down meanwhile.
        self.let_go();
        match hit {
            Hit::Nav(i) => return self.turn_to(i),
            Hit::Close => return self.go(),
            Hit::Toggle(t, k, on) => {
                let value = on.to_string();
                match needs(t, k, on) {
                    Some(other) => self.write_all(t, &[(k, &value), (other, "true")]),
                    None => self.write(t, k, &value),
                }
            }
            Hit::Flip(row, on) => {
                if let Some(Control::Flip { table, keys, .. }) = self.view.rows().get(row).map(|r| &r.control) {
                    let (table, keys) = (*table, keys(on));
                    self.write_all(table, keys);
                }
            }
            Hit::Quiet(on) => match windows_settings::set_do_not_disturb(on) {
                Ok(()) => self.view.quiet = on,
                Err(e) => log::debug(&format!("do not disturb: {e}")),
            },
            Hit::Choice(t, k, v) => self.write(t, k, &toml_string(v)),
            Hit::Menu(row) => return self.open_menu(row),
            Hit::Type(row) => return self.type_into(row),
            Hit::Town(name) => {
                self.view.towns.clear();
                self.write("widgets", "place", &toml_string(&name));
            }
            Hit::Do(Does::Open(what)) => shell_open(what),
            Hit::Do(Does::Quit) => {
                self.tx.send(AppEvent::Run(TrayCommand::Quit));
                return self.go();
            }
            Hit::Panel(name, on) => {
                let list = toggle_panel(&self.view.cfg.panels, name, on);
                // At least one tab stays.
                if !list.is_empty() {
                    self.write_all("", &[("panels", &toml_array(&list)), ("panels_version", &config::PANELS_VERSION.to_string())]);
                }
            }
            Hit::Theme(name) => self.write("", "theme", &toml_string(&name)),
            Hit::Unmute(app) => {
                let list: Vec<String> = self.view.cfg.notifications.muted_apps.iter().filter(|a| **a != app).cloned().collect();
                self.write("notifications", "muted_apps", &toml_array(&list));
            }
            Hit::Unskip(app) => {
                let list: Vec<String> = self.view.cfg.clipboard.skip_apps.iter().filter(|a| **a != app).cloned().collect();
                self.write("clipboard", "skip_apps", &toml_array(&list));
            }
            Hit::OpenData | Hit::Do(Does::OpenData) => shell_open(&config::data_dir().to_string_lossy()),
            Hit::OpenConfig => shell_open(&config::config_path().to_string_lossy()),
            Hit::Export | Hit::ChooseBackup => {
                if matches!(hit, Hit::Export) { backup::export() } else { backup::choose() }
                set_timer(self.hwnd, TIMER_BACKUP, CHECK_MS);
            }
            Hit::Restore => {
                if backup::restore() {
                    crate::update::ask_restart();
                }
            }
            Hit::ForgetBackup => backup::forget(),
            Hit::WhatsNew => {
                self.view.releases = notes::releases();
                self.view.notes = Some(0);
                ok(self.list.swap());
            }
            Hit::Notes(NotesHit::Version(i)) => {
                self.view.notes = Some(i);
                ok(self.list.swap());
            }
            Hit::NotesBack => return self.close_notes(),
            Hit::CheckUpdate => crate::update::check_now(),
            Hit::InstallUpdate => crate::update::ask_install(),
            Hit::Slider(i, track) => {
                unsafe {
                    SetCapture(self.hwnd);
                }
                self.view.drag = Some((i, track, 0.0));
                self.on_drag(x);
                self.light();
                return;
            }
            Hit::Cal(h) => self.on_calendar(h),
            Hit::Apps(h) => self.on_apps(h),
            Hit::Block(b, what) => match b.press(&what, &self.view.cfg, self.hwnd) {
                Answer::Nothing => {}
                Answer::Write { table, keys } => {
                    let keys: Vec<(&str, &str)> = keys.iter().map(|(k, v)| (*k, v.as_str())).collect();
                    self.write_all(table, &keys);
                }
                Answer::Watch => set_timer(self.hwnd, TIMER_CHECK, CHECK_MS),
            },
            Hit::Tray(h) => {
                let (shown, hidden) = h.lists(&self.view.cfg.taskbar);
                self.write_all("taskbar", &[("tray_shown", &toml_array(&shown)), ("tray_hidden", &toml_array(&hidden))]);
            }
        }
        self.redraw();
    }

    /// The choices of a row, below its button.
    fn open_menu(&mut self, row: usize) {
        let Some(control) = self.view.rows().get(row).map(|r| &r.control) else { return };
        let all: Vec<(&str, bool)> = match control {
            Control::Choice { options, get, .. } => {
                let now = get(&self.view.cfg);
                labels(options).into_iter().zip(options.iter()).map(|(l, (v, _))| (l, *v == now)).collect()
            }
            Control::Language => {
                let now = super::model::chosen_language(&self.view.cfg.general.language);
                languages().into_iter().map(|(code, name)| (tr(name), code == now)).collect()
            }
            _ => return,
        };
        let lines: menu::Lines = all.into_iter().zip(1..).map(|((label, on), id)| Some(Line::new(id, None, label).on(on))).collect();
        self.menu = Some(row);
        let at = self.view.in_row(row).into_iter().find(|(_, h)| matches!(h, Hit::Menu(_))).map(|(r, _)| {
            let list = self.view.list_at();
            let r = self.px(RectF { x: r.x + list.x, y: r.y + list.y - self.list.at(), ..r });
            let mut own = RECT::default();
            unsafe {
                let _ = GetWindowRect(self.hwnd, &mut own);
            }
            (own.left + r.x as i32, own.top + (r.y + r.h + 4.0 * self.scale) as i32)
        });
        menu::show(self.hwnd, Of::Settings, lines, at, &self.theme, &self.tx);
    }

    fn on_picked(&mut self, id: usize) {
        let Some(row) = self.menu.take() else { return };
        let Some(i) = id.checked_sub(1) else { return };
        match self.view.rows().get(row).map(|r| &r.control) {
            Some(Control::Choice { table, key, options, .. }) => {
                let (table, key, v) = (*table, *key, options.get(i).map(|(v, _)| *v));
                if let Some(v) = v {
                    self.write(table, key, &toml_string(v));
                }
            }
            Some(Control::Language) => {
                if let Some((code, _)) = languages().get(i) {
                    self.write("general", "language", &toml_string(code));
                }
            }
            _ => return,
        }
        self.redraw();
    }

    fn on_apps(&mut self, h: AppsHit) {
        let cfg = &self.view.cfg;
        let add = |w: &mut Self, new: config::AiApp| match apps::apps_after_adding(&w.view.cfg, new) {
            Some(list) => {
                w.write("ai", "apps", &crate::ai::apps_toml(&list));
                w.view.apps_said = None;
            }
            None => w.view.apps_said = Some(k!("It is in the AI tab already.")),
        };
        match h {
            AppsHit::Show(id, show) => {
                if let Some(list) = apps::hidden_after(cfg, id, show) {
                    self.write("ai", "hidden", &toml_array(&list));
                }
            }
            AppsHit::Remove(i) => {
                let list: Vec<config::AiApp> = cfg.ai.apps.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, a)| a.clone()).collect();
                self.write("ai", "apps", &crate::ai::apps_toml(&list));
            }
            AppsHit::Add(new) => add(self, new),
            AppsHit::Paste => {
                // Only on a press: the clipboard is read once and not kept.
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                match crate::ai::from_paste(&text) {
                    Some(new) => add(self, new),
                    None => self.view.apps_said = Some(k!("The clipboard has no link or program path.")),
                }
            }
            AppsHit::Player(id) => self.write("music", "player", &toml_string(&id)),
        }
    }

    fn on_calendar(&mut self, h: CalHit) {
        match h {
            CalHit::Provider(i) => self.view.provider = i,
            CalHit::Open(i) => shell_open(PROVIDERS[i.min(PROVIDERS.len() - 1)].page),
            CalHit::Paste => {
                // Only on a press: the clipboard is read once and not kept.
                let text = crate::clipboard::watch::read_text(self.hwnd).unwrap_or_default();
                feeds::add(&text);
                set_timer(self.hwnd, TIMER_CHECK, CHECK_MS);
            }
            CalHit::Remove(i) => feeds::remove(i),
        }
    }

    // --------------------------------------------------------- sliders

    fn on_drag(&mut self, x: f32) {
        let Some((i, track, was)) = self.view.drag else { return };
        let Some((_, _, min, max, step)) = self.view.slider_of(i) else { return };
        // The track is where it is in the list.
        let v = slider_value(crate::ui::parts::slid(track, x - self.view.list_at().x), min, max, step);
        if v != was {
            self.view.drag = Some((i, track, v));
            self.try_soon(i);
            self.draw_list(true);
        }
    }

    /// The program shows in a moment what slider `i` is at.
    fn try_soon(&mut self, i: usize) {
        if self.tried.is_none() {
            self.tried = Some(std::fs::read_to_string(config::config_path()).unwrap_or_default());
        }
        let rested = self.view.slider_of(i).is_some_and(|(t, k, ..)| makes_dock_anew(t, k));
        // One that waits already takes the newest value along.
        if !std::mem::replace(&mut self.trying, true) || rested {
            set_timer(self.hwnd, TIMER_TRY, if rested { TRY_RESTED_MS } else { TRY_MS });
        }
    }

    fn try_it(&mut self) {
        self.trying = false;
        let (Some((i, _, v)), Some(text)) = (self.view.drag, &self.tried) else { return };
        let Some((t, k, _, _, step)) = self.view.slider_of(i) else { return };
        let Some(kept) = config::parse_kept(&edit::set_value(text, t, k, &slider_toml(v, step))) else { return };
        // This glass is one of those that change.
        let theme = kept.cfg.active_theme().clone();
        if theme != self.theme {
            ok(self.visual.set_theme(&theme));
            self.theme = theme;
        }
        self.tx.send(AppEvent::TryConfig(Box::new(kept.cfg)));
    }

    fn on_drag_end(&mut self) {
        // Taken before letting go, which runs WM_CAPTURECHANGED at once.
        let drag = self.view.drag.take();
        let tried = self.tried.take().is_some();
        (self.nudged, self.trying) = (false, false);
        kill_timer(self.hwnd, TIMER_TRY);
        unsafe {
            let _ = ReleaseCapture();
        }
        let Some((i, _, v)) = drag else { return };
        if let Some((t, k, _, _, step)) = self.view.slider_of(i) {
            self.write(t, k, &slider_toml(v, step));
        }
        // The program may still show a value on the way here. Nothing else tells
        // it, when the slider came back to where it was or nothing was saved.
        if tried {
            self.tx.send(AppEvent::TryConfig(Box::new(self.view.cfg.clone())));
        }
        self.redraw();
    }

    // ----------------------------------------------------------- pages

    /// Looks at the icons by the clock again, on the page that lists them;
    /// whether the list has changed.
    fn look_at_tray(&mut self) -> bool {
        if !self.view.rows().iter().any(|r| matches!(r.control, Control::TrayIcons)) {
            return false;
        }
        let hwnd = self.hwnd.0 as isize;
        let named = move || unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_TRAY_NOW, WPARAM(0), LPARAM(0));
        };
        tray::look(&mut self.view.tray, &self.dev, self.scale, self.theme.is_dark(), named)
    }

    fn turn_to(&mut self, i: usize) {
        self.let_go();
        self.stop_typing(true);
        if i == self.view.page && self.view.notes.is_none() {
            return;
        }
        self.view.close_notes();
        self.view.focus = None;
        self.view.page = i;
        (self.view.apps_said, self.view.unsaved) = (None, None);
        self.view.towns.clear();
        self.view.tray.clear();
        self.turned_to();
        // What was there fades out as the other comes in.
        ok(self.list.swap());
        self.lit = None;
        self.redraw();
    }

    /// What the open page shows besides the settings is looked at.
    fn turned_to(&mut self) {
        self.look_at_tray();
        let has = |f: fn(&Control) -> bool| self.view.rows().iter().any(|r| f(&r.control));
        let (quiet, adds) = (has(|c| matches!(c, Control::Quiet)), has(|c| matches!(c, Control::AiAdd)));
        if quiet {
            self.view.quiet = windows_settings::do_not_disturb();
        }
        if adds {
            // What was installed since is found too.
            apps::look_again();
            set_timer(self.hwnd, TIMER_APPS, CHECK_MS);
        }
    }

    fn close_notes(&mut self) {
        self.view.close_notes();
        self.view.focus = None;
        ok(self.list.swap());
        self.redraw();
    }

    // --------------------------------------------------------- writing

    fn write(&mut self, table: &str, key: &str, value: &str) {
        self.write_all(table, &[(key, value)]);
    }

    fn write_all(&mut self, table: &str, keys: &[(&str, &str)]) {
        match edit::save_keys(table, keys) {
            Ok(c) => {
                // The words change at once; the island follows when it reads the file.
                if crate::i18n::apply(&c.general.language) {
                    self.retitle();
                }
                self.view.cfg = c;
                self.view.unsaved = None;
                self.follow_size();
            }
            Err(e) => {
                log::debug(&format!("settings: {e}"));
                self.view.unsaved = Some(why_unsaved(&e));
            }
        }
    }
}

fn makes_dock_anew(table: &str, key: &str) -> bool {
    table == "taskbar" && MAKES_DOCK_ANEW.contains(&key)
}

/// All it had goes with it: the App gives that back to Windows in a while.
impl Drop for Win {
    fn drop(&mut self) {
        self.tx.send(AppEvent::WindowGone);
    }
}

fn ok<T>(r: Result<T>) {
    if let Err(e) = r {
        log::debug(&format!("settings: {e}"));
    }
}

fn set_timer(hwnd: HWND, id: usize, ms: u32) {
    unsafe {
        SetTimer(Some(hwnd), id, ms, None);
    }
}

fn kill_timer(hwnd: HWND, id: usize) {
    unsafe {
        let _ = KillTimer(Some(hwnd), id);
    }
}

/// `r` (DIP) in whole pixels.
fn in_px(r: RectF, k: f32) -> RectF {
    let (x, y) = ((r.x * k).round(), (r.y * k).round());
    RectF { x, y, w: ((r.x + r.w) * k).round() - x, h: ((r.y + r.h) * k).round() - y }
}

/// What the window says when a change couldn't be saved.
fn why_unsaved(e: &SaveError) -> String {
    match e {
        SaveError::Disk(_) => trf("Not saved. This program can't write to its folder: {}", &[&config::data_dir().display()]),
        SaveError::Refused(_) => tr("Not saved. There is a mistake in config.toml.").into(),
    }
}

fn read_config() -> Config {
    let text = std::fs::read_to_string(config::config_path()).unwrap_or_default();
    config::parse_kept(&text).map(|k| k.cfg).unwrap_or_default()
}

fn shell_open(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

/// Which of a row's things an arrow goes to from `here` in another row: on its
/// first line (`down`) or its last, the nearest across.
fn below(row: &[RectF], here: RectF, down: bool) -> usize {
    let middle = |r: &RectF| r.x + r.w / 2.0;
    let line = |r: &RectF| if down { r.y } else { -r.y };
    let edge = row.iter().map(line).fold(f32::MAX, f32::min);
    let away = |r: &RectF| (middle(r) - middle(&here)).abs();
    (0..row.len()).filter(|i| line(&row[*i]) - edge < 6.0).min_by(|a, b| away(&row[*a]).total_cmp(&away(&row[*b]))).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_never_larger_than_its_screen_has_room() {
        let screen = |w, h| RectI { left: 0, top: 0, right: w, bottom: h };
        assert_eq!(size_on(screen(1920, 1080), 1.0), (880, 620));
        assert_eq!(size_on(screen(2560, 1440), 1.5), (1320, 930));
        assert_eq!(size_on(screen(1366, 768), 1.25), (1100, 656), "lower than usual, and clear of the dock");
        assert_eq!(size_on(screen(800, 600), 1.0), (776, 510));
    }

    #[test]
    fn a_slider_waits_for_the_hand_to_rest_when_the_dock_is_made_anew_for_it() {
        let all = pages();
        let sliders = all.iter().flat_map(|p| &p.rows).filter_map(|r| if let Control::Slider { table, key, min, max, step, .. } = r.control { Some((table, key, min, max, step)) } else { None });
        let mut waits = 0;
        for (t, k, min, max, step) in sliders {
            let at = |v: f32| config::parse(&edit::set_value("", t, k, &slider_toml(v, step))).unwrap().taskbar;
            let anew = !crate::taskbar::same_bars(&at(min), &at(max));
            assert_eq!(makes_dock_anew(t, k), anew, "{t}.{k}");
            waits += usize::from(anew);
        }
        assert_eq!(waits, MAKES_DOCK_ANEW.len());
    }

    #[test]
    fn its_key_closes_it_only_while_it_is_in_front() {
        assert!(key_closes(7, 7, false));
        assert!(!key_closes(7, 9, false), "it comes forward");
        assert!(!key_closes(7, 7, true), "it comes back");
        assert!(!key_closes(0, 9, false) && !key_closes(0, 0, false), "it opens");
    }

    #[test]
    fn a_change_that_was_not_saved_says_why() {
        assert!(why_unsaved(&SaveError::Disk("denied".into())).contains("folder"));
        assert!(why_unsaved(&SaveError::Refused("bad".into())).contains("config.toml"));
    }

    #[test]
    fn an_arrow_goes_to_the_nearest_thing_of_the_next_row() {
        let at = |x: f32, y: f32| RectF { x, y, w: 40.0, h: 20.0 };
        // Two lines of three.
        let row = [at(0.0, 100.0), at(50.0, 100.0), at(100.0, 100.0), at(0.0, 130.0), at(50.0, 130.0)];
        assert_eq!((below(&row, at(52.0, 10.0), true), below(&row, at(300.0, 10.0), true)), (1, 2));
        assert_eq!((below(&row, at(52.0, 200.0), false), below(&row, at(300.0, 200.0), false)), (4, 4));
        assert_eq!(below(&[], at(0.0, 0.0), true), 0);
    }
}
