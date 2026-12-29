//! The one menu of the whole program: on the dock, on the island, in fields and
//! by the tray icon. Whoever opens it says whose it is and what stands in it; the
//! answer comes as `AppEvent::Picked`, so nobody waits for it.
//!
//! Smooth's glass, which springs out of the point it was opened at. It never
//! closes what lies below it: where one of our own windows has the keyboard, that
//! keeps it, and the menu gets its keys all the same (`keys_hook`). A click beside
//! the menu only closes it.
//!
//! From Smooth (GPL-3.0-only), changed since: its shell/src/views/menu.rs.

use std::cell::{Cell, RefCell};
use std::sync::Once;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LBUTTON, VK_LEFT, VK_MBUTTON, VK_RBUTTON, VK_RETURN, VK_SHIFT, VK_SPACE,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_SYSTEM_FOREGROUND, GetCursorPos, GetForegroundWindow, GetWindowThreadProcessId, HC_ACTION, HHOOK, HWND_TOPMOST, IDC_ARROW,
    KillTimer, LoadCursorW, MA_NOACTIVATE, MOUSEHOOKSTRUCT, RegisterClassExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD, WH_MOUSE, WINEVENT_OUTOFCONTEXT, WM_GETOBJECT, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMBUTTONDOWN, WM_NCMBUTTONUP, WM_NCRBUTTONDOWN, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::field::Keyboard;
use super::painter::{Painter, TextCache, TextStyle, draw_on, mirror_x};
use crate::config::Theme;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{plain, tr};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::monitors;
use crate::panels::{Open, set_open};
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::taskbar::geometry::{self, Side};
use crate::taskbar::launcher::power::{Can, Power, offered};

const CLASS: PCWSTR = w!("PixelPerchMenu");

/// Smooth's sizes (DIP).
const RADIUS: f32 = 18.0;
const PAD: f32 = 7.0;
const ROW: f32 = 34.0;
const LIT: f32 = 11.0;
const GAP: f32 = 9.0;
/// What only says something about the lines below it.
const HEAD: f32 = 28.0;
const INSET: f32 = 11.0;
const GLYPH: f32 = 14.0;
const PLACE: f32 = 16.0;
const WORDS_AT: f32 = INSET + PLACE + 12.0;
const TEXT: f32 = 13.0;
const HEAD_TEXT: f32 = 11.5;
/// The longest line, and how much wider than that the menu is.
const LONGEST: (f32, f32) = (120.0, 320.0);
const AROUND: f32 = 68.0;
/// It keeps away from the ends of the screen.
const MARGIN: f32 = 8.0;
const TICK: char = '\u{E73E}';
/// Room for the tick behind a line that has a picture in front.
const TICK_W: f32 = 22.0;
/// It has faded out (ms), and what was chosen has been done by then.
const FADED_MS: i64 = 160;
const TIMER_GONE: usize = 1;
/// So soon after it has opened, another window in front is none that was clicked.
const FRESH: Duration = Duration::from_millis(400);
const WM_MOUSELEAVE: u32 = 0x02A3;

/// Whose menu it is: there the answer goes (`app::picked`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Of {
    /// A right click on the island, or on the tray icon.
    Island,
    /// Cut, copy, paste in a box.
    Text,
    /// The dock itself.
    Dock,
    /// One of its apps.
    App,
    /// Start's button, and the power button in Start.
    Power,
    /// Something in Start or among what was found.
    Start,
    /// Something in the clipboard's list.
    Clip,
    /// A choice in Settings.
    Settings,
}

/// One line.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    /// Never 0: that means nothing was chosen.
    pub id: u32,
    pub glyph: Option<char>,
    /// A picture in the place of the glyph: an app's.
    pub picture: Option<ID2D1Bitmap1>,
    pub label: String,
    /// It destroys something, and is drawn in the colour for that.
    pub bad: bool,
    /// Whether it can be chosen now.
    pub can: bool,
    /// It is what is so now.
    pub on: bool,
    /// It stands out among others.
    pub bold: bool,
    /// Its words aren't ours: they are cut rather than that the menu gets wider.
    pub cut: bool,
    /// With the keyboard it is asked for twice.
    pub twice: bool,
    /// Only words, which can't be chosen: a question, or what follows.
    pub says: Option<Says>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Says {
    Question,
    Heading,
}

impl Line {
    pub fn new(id: u32, glyph: impl Into<Option<char>>, label: impl Into<String>) -> Line {
        Line { id, glyph: glyph.into(), picture: None, label: label.into(), bad: false, can: true, on: false, bold: false, cut: false, twice: false, says: None }
    }

    /// The first line of a menu that asks: what is asked.
    pub fn question(label: impl Into<String>) -> Line {
        Line { says: Some(Says::Question), can: false, ..Line::new(0, None, label) }
    }

    /// What the lines below it are.
    pub fn heading(label: impl Into<String>) -> Line {
        Line { says: Some(Says::Heading), can: false, ..Line::new(0, None, label) }
    }

    pub fn bad(self) -> Line {
        Line { bad: true, ..self }
    }

    pub fn only_if(self, can: bool) -> Line {
        Line { can, ..self }
    }

    pub fn on(self, on: bool) -> Line {
        Line { on, ..self }
    }

    pub fn bold(self, bold: bool) -> Line {
        Line { bold, ..self }
    }

    pub fn picture(self, picture: Option<ID2D1Bitmap1>) -> Line {
        Line { picture, ..self }
    }

    pub fn cut(self) -> Line {
        Line { cut: true, ..self }
    }

    pub fn twice(self) -> Line {
        Line { twice: true, ..self }
    }

    fn height(&self) -> f32 {
        if self.says == Some(Says::Heading) { HEAD } else { ROW }
    }

    fn weight(&self) -> u16 {
        if self.bold || self.says.is_some() { 600 } else { 400 }
    }

    fn size(&self) -> f32 {
        if self.says == Some(Says::Heading) { HEAD_TEXT } else { TEXT }
    }
}

/// From the top down; `None` is a thin line between two groups.
pub type Lines = Vec<Option<Line>>;

/// `lines` without thin lines that part nothing from something: at either end, or
/// right after another one.
pub fn tidy(lines: Lines) -> Lines {
    let mut out: Lines = Vec::with_capacity(lines.len());
    for l in lines {
        if l.is_some() || out.last().is_some_and(Option::is_some) {
            out.push(l);
        }
    }
    if out.last().is_some_and(Option::is_none) {
        out.pop();
    }
    out
}

/// Locking, sleeping and leaving this PC, for `Of::Power`: Start's button has them,
/// and so has the power button in Start. Restarting and shutting down want a
/// second Enter.
pub fn power_lines(can: Can) -> Lines {
    let mut v = Lines::new();
    for p in offered(can) {
        // What ends all that is open stands apart.
        if p == Power::Restart {
            v.push(None);
        }
        let l = Line::new(power_id(p), p.glyph(), tr(p.name()));
        v.push(Some(if matches!(p, Power::Restart | Power::ShutDown) { l.twice() } else { l }));
    }
    v
}

const POWERS: [Power; 6] = [Power::Lock, Power::Sleep, Power::Hibernate, Power::SignOut, Power::Restart, Power::ShutDown];

fn power_id(p: Power) -> u32 {
    POWERS.iter().position(|o| *o == p).map_or(0, |i| i as u32 + 1)
}

/// What was chosen in `power_lines`.
pub fn power_of(id: u32) -> Option<Power> {
    POWERS.get((id as usize).checked_sub(1)?).copied()
}

/// Where a menu opens (px on the screen).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum At {
    /// With its corner at the pointer.
    Pointer,
    /// Or here.
    Point(i32, i32),
    /// Above, below or beside `anchor` as something on this side of the screen has
    /// it, in the middle over it, this far (DIP).
    Beside { anchor: RectI, side: Side, gap: f32 },
}

thread_local! {
    /// What menus are drawn with (`ready`).
    static DEVICE: RefCell<Option<RenderDevice>> = const { RefCell::new(None) };
    static OPEN: RefCell<Option<Menu>> = const { RefCell::new(None) };
    /// They are fading out.
    static GOING: RefCell<Vec<Menu>> = const { RefCell::new(Vec::new()) };
    /// The button went down beside a menu, which only closed that: it comes up for
    /// nobody either.
    static SWALLOW: Cell<u32> = const { Cell::new(0) };
    /// The window whose menu something was chosen in last (raw HWND).
    static CHOSEN_FOR: Cell<isize> = const { Cell::new(0) };
}

/// From now on menus can be drawn: on the UI thread, once.
pub fn ready(dev: &RenderDevice) {
    DEVICE.with_borrow_mut(|d| *d = Some(dev.clone()));
}

/// The program ends.
pub fn finish() {
    let open = OPEN.with_borrow_mut(Option::take);
    let going = GOING.with_borrow_mut(std::mem::take);
    drop((open, going));
    DEVICE.with_borrow_mut(|d| *d = None);
}

/// Opens it for the window `owner`, with its corner at `at` (px on the screen) or
/// at the pointer.
pub fn show(owner: HWND, of: Of, lines: Lines, at: Option<(i32, i32)>, theme: &Theme, tx: &EventSender) {
    show_at(owner, of, lines, at.map_or(At::Pointer, |(x, y)| At::Point(x, y)), theme, tx);
}

pub fn show_at(owner: HWND, of: Of, lines: Lines, at: At, theme: &Theme, tx: &EventSender) {
    close();
    let lines = tidy(lines);
    let Some(dev) = DEVICE.with_borrow(Clone::clone).filter(|_| !lines.is_empty()) else { return };
    match Menu::open(&dev, owner, of, lines, at, theme, tx) {
        Ok(m) => {
            set_open(Open::Menu, Some(&m.monitor));
            let hwnd = m.hwnd;
            OPEN.with_borrow_mut(|o| *o = Some(m));
            // Showing it lets messages in.
            with(|m| {
                m.come();
                m.publish();
            });
            take_keyboard(hwnd);
        }
        Err(e) => log::debug(&format!("no menu: {e}")),
    }
}

/// The window the open menu belongs to (raw HWND).
pub fn owner() -> Option<isize> {
    OPEN.with(|o| o.try_borrow().ok()?.as_ref().map(|m| m.owner))
}

/// For which window the last thing was chosen (raw HWND): an answer for a box goes
/// to the window it is in.
pub fn chosen_for() -> isize {
    CHOSEN_FOR.get()
}

/// Closes the open menu, as Esc does.
pub fn close() {
    if let Some(mut m) = OPEN.try_with(|o| o.try_borrow_mut().ok()?.take()).ok().flatten() {
        // Whoever had the keyboard has it again at once.
        m.keyboard.release();
        go(m);
    }
}

/// The same, but only for that window's.
pub fn close_of(hwnd: HWND) {
    if owner() == Some(hwnd.0 as isize) {
        close();
    }
}

fn go(m: Menu) {
    set_open(Open::Menu, None);
    if let Err(e) = m.visual.come_out(m.origin, false) {
        log::debug(&format!("a menu just goes: {e}"));
    }
    unsafe {
        SetTimer(Some(m.hwnd), TIMER_GONE, m.visual.takes(FADED_MS), None);
    }
    crate::access::publish(m.hwnd, "", Vec::new(), None);
    GOING.with_borrow_mut(|g| g.push(m));
}

/// Runs `f` on the open menu.
fn with<R>(f: impl FnOnce(&mut Menu) -> R) -> Option<R> {
    OPEN.try_with(|o| o.try_borrow_mut().ok()?.as_mut().map(f)).ok().flatten()
}

/// The keyboard goes to the menu's window only when it isn't one of ours that has
/// it: that would close, and it is on our thread already.
fn take_keyboard(hwnd: HWND) {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    if pid == unsafe { GetCurrentProcessId() } {
        return;
    }
    let Some(mut k) = with(|m| std::mem::take(&mut m.keyboard)) else { return };
    k.focus(hwnd);
    with(|m| m.keyboard = k);
}

/// What listens while a menu is there.
struct Hooks {
    keys: HHOOK,
    mouse: HHOOK,
    front: HWINEVENTHOOK,
}

impl Hooks {
    fn new() -> Hooks {
        unsafe {
            let here = GetCurrentThreadId();
            Hooks {
                keys: SetWindowsHookExW(WH_KEYBOARD, Some(keys_hook), None, here).unwrap_or_default(),
                mouse: SetWindowsHookExW(WH_MOUSE, Some(mouse_hook), None, here).unwrap_or_default(),
                front: SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(front_hook), 0, 0, WINEVENT_OUTOFCONTEXT),
            }
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        unsafe {
            for h in [self.keys, self.mouse] {
                if !h.is_invalid() {
                    let _ = UnhookWindowsHookEx(h);
                }
            }
            if !self.front.is_invalid() {
                let _ = UnhookWinEvent(self.front);
            }
        }
    }
}

/// Every key for a window of ours is the open menu's.
unsafe extern "system" fn keys_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && owner().is_some() {
        const UP: isize = 1 << 31;
        const HELD: isize = 1 << 30;
        if lp.0 & UP == 0 {
            on_key(VIRTUAL_KEY(wp.0 as u16), lp.0 & HELD != 0);
        }
        return LRESULT(1);
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// What the button that went down with this message sends as it comes up. Not for
/// the right one, which may open the next menu (`Mouse::GoesOn`).
fn comes_up_as(down: u32) -> Option<u32> {
    match down {
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_NCLBUTTONDOWN => Some(WM_LBUTTONUP),
        WM_MBUTTONDOWN | WM_NCMBUTTONDOWN => Some(WM_MBUTTONUP),
        WM_RBUTTONDOWN | WM_NCRBUTTONDOWN => Some(0),
        _ => None,
    }
}

/// What becomes of a message of the mouse for one of our windows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mouse {
    Passes,
    Swallowed,
    /// The same, and the menu closes.
    Closes,
    /// The menu closes, and the whole click is for what lies there: a dock wants to
    /// know where the button went down.
    GoesOn,
}

/// `waits`: the release that is for nobody (`SWALLOW`), 0 for none; `beside`: a menu
/// is open, and this isn't for it. With what is waited for after it.
fn mouse_means(waits: u32, msg: u32, beside: bool) -> (u32, Mouse) {
    if let Some(up) = comes_up_as(msg) {
        return match beside {
            true if msg == WM_RBUTTONDOWN => (up, Mouse::GoesOn),
            true => (up, Mouse::Closes),
            // Pressed again: it had come up over another program, which nobody told.
            false if up == waits => (0, Mouse::Passes),
            false => (waits, Mouse::Passes),
        };
    }
    let up = match msg {
        WM_NCLBUTTONUP => WM_LBUTTONUP,
        WM_NCMBUTTONUP => WM_MBUTTONUP,
        m => m,
    };
    if up != 0 && up == waits { (0, Mouse::Swallowed) } else { (waits, Mouse::Passes) }
}

unsafe extern "system" fn mouse_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: this is what Windows points to for these hooks.
        let on = unsafe { (*(lp.0 as *const MOUSEHOOKSTRUCT)).hwnd };
        let (waits, means) = mouse_means(SWALLOW.get(), wp.0 as u32, with(|m| m.hwnd).is_some_and(|m| m != on));
        SWALLOW.set(waits);
        if matches!(means, Mouse::Closes | Mouse::GoesOn) {
            close();
        }
        if matches!(means, Mouse::Closes | Mouse::Swallowed) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

/// Whether a button of the mouse is held down.
fn button_held() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0)
}

/// Another window has come forward: nobody looks at the menu any more.
unsafe extern "system" fn front_hook(_: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32) {
    let Some((away, fresh, menu)) = with(|m| (hwnd != m.hwnd && hwnd.0 as isize != m.owner, m.since.elapsed() < FRESH, m.hwnd)) else { return };
    if away && fresh {
        // What it was opened over goes away under it, and gives the keyboard back.
        take_keyboard(menu);
    } else if away {
        close();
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
    let point = || ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_TIMER if wp.0 == TIMER_GONE => {
            // Not before the button that closed it has come up, which is for nobody.
            if SWALLOW.get() == 0 || !button_held() {
                SWALLOW.set(0);
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_GONE);
                }
                let gone = GOING.with_borrow_mut(|g| g.iter().position(|m| m.hwnd == hwnd).map(|i| g.remove(i)));
                if let Some(mut m) = gone {
                    // Nobody has taken it for what was chosen.
                    m.keyboard.release();
                }
            }
            return LRESULT(0);
        }
        WM_GETOBJECT => {
            if crate::access::comes(hwnd, lp) {
                with(|m| m.publish());
            }
            if let Some(r) = crate::access::answer(hwnd, wp, lp) {
                return r;
            }
        }
        WM_MOUSEMOVE => {
            with(|m| m.moved(point()));
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            with(|m| {
                m.tracking = false;
                m.light(None, false);
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            with(|m| m.pressed(point()));
            return LRESULT(0);
        }
        // The right button chooses too, as in Windows' own.
        WM_LBUTTONUP | WM_RBUTTONUP => {
            let _ = with(|m| m.visual.release());
            if let Some(Some(i)) = with(|m| m.line_at(point())) {
                choose(i);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let by = f32::from((wp.0 >> 16) as u16 as i16) / 120.0;
            with(|m| m.scroll_to(m.scroll - by * ROW * 2.0));
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn choose(i: usize) {
    // It fades, and stays in front until what was chosen has been done: only who
    // is in front may bring another window there.
    let Some(mut m) = OPEN.with_borrow_mut(Option::take) else { return };
    CHOSEN_FOR.set(m.owner);
    if matches!(m.of, Of::Clip | Of::Text) {
        // This goes into the window that had the keyboard.
        m.keyboard.release();
    }
    if let Some(l) = &m.lines[i] {
        m.tx.send(AppEvent::Picked { of: m.of, id: l.id });
    }
    go(m);
}

/// What a key does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    Step(isize),
    First,
    Last,
    Choose,
    Close,
    /// To the next line that begins with this.
    Letter(char),
    Nothing,
}

fn key_means(key: VIRTUAL_KEY, shift: bool) -> Key {
    match key {
        VK_DOWN => Key::Step(1),
        VK_UP => Key::Step(-1),
        VK_TAB => Key::Step(if shift { -1 } else { 1 }),
        VK_HOME => Key::First,
        VK_END => Key::Last,
        VK_RETURN | VK_SPACE => Key::Choose,
        VK_ESCAPE | VK_LEFT => Key::Close,
        VIRTUAL_KEY(c @ (0x30..=0x39 | 0x41..=0x5A)) => Key::Letter(c as u8 as char),
        _ => Key::Nothing,
    }
}

/// The next line a key can stop at, `by` from `at`, going round.
fn step(lines: &[Option<Line>], at: Option<usize>, by: isize) -> Option<usize> {
    let n = lines.len() as isize;
    let start = at.map_or(if by > 0 { -1 } else { n }, |a| a as isize);
    (1..=n).map(|i| (start + by * i).rem_euclid(n) as usize).find(|i| lines[*i].as_ref().is_some_and(|l| l.can))
}

fn on_key(key: VIRTUAL_KEY, held: bool) {
    let Some(does) = with(|_| key_means(key, super::focus::is_held(VK_SHIFT))) else { return };
    let to = |f: &dyn Fn(&Menu) -> Option<usize>| {
        with(|m| {
            let to = f(m);
            m.pick(to);
        });
    };
    match does {
        Key::Step(by) => to(&|m| step(&m.lines, m.at, by)),
        Key::First => to(&|m| step(&m.lines, None, 1)),
        Key::Last => to(&|m| step(&m.lines, None, -1)),
        Key::Letter(c) => to(&|m| {
            let begins = |l: &Line| l.can && l.label.chars().next().is_some_and(|f| plain(f).to_uppercase().next() == Some(c));
            let n = m.lines.len();
            let from = m.at.map_or(0, |a| a + 1);
            (0..n).map(|i| (from + i) % n).find(|i| m.lines[*i].as_ref().is_some_and(begins)).or(m.at)
        }),
        // Held down, a key chooses nothing: it may be the one that opened it.
        Key::Choose if !held => {
            if let Some(Some(i)) = with(Menu::sure) {
                choose(i);
            }
        }
        Key::Close => close(),
        Key::Choose | Key::Nothing => {}
    }
}

struct Menu {
    hwnd: HWND,
    owner: isize,
    of: Of,
    tx: EventSender,
    dev: RenderDevice,
    text: TextCache,
    theme: Theme,
    visual: IslandVisual,
    scale: f32,
    monitor: String,
    lines: Lines,
    rows: Vec<RectF>,
    /// How large it is, and how high all of its lines are together (DIP).
    size: (f32, f32),
    all: f32,
    scroll: f32,
    /// The line that is lit, and whether the keyboard has chosen it.
    at: Option<usize>,
    /// It was asked for once.
    asked: Option<usize>,
    /// Where the pointer lay as it opened: until it moves it points at nothing.
    still: Option<(i32, i32)>,
    tracking: bool,
    keyboard: Keyboard,
    origin: Vector2,
    since: Instant,
    _hooks: Hooks,
}

/// Each line's place, and how high they are together, in a menu this wide (DIP).
fn rows(lines: &[Option<Line>], w: f32) -> (Vec<RectF>, f32) {
    let mut y = PAD;
    let all = lines
        .iter()
        .map(|l| {
            let r = RectF { x: PAD, y, w: w - 2.0 * PAD, h: l.as_ref().map_or(GAP, Line::height) };
            y += r.h;
            r
        })
        .collect();
    (all, y + PAD)
}

/// How wide it is for its words (DIP), which `width` measures.
fn width_for(lines: &[Option<Line>], width: impl Fn(&str, f32, u16) -> f32) -> f32 {
    let own = lines.iter().flatten().filter(|l| !l.cut).map(|l| {
        // Without the place of the picture.
        let less = if l.says.is_some() { WORDS_AT - INSET } else { 0.0 };
        // What it says when it wants to be asked for again.
        let again = if l.twice { width(tr(AGAIN), l.size(), l.weight()) } else { 0.0 };
        width(&l.label, l.size(), l.weight()).max(again) - less + if l.on && has_front(l) { TICK_W } else { 0.0 }
    });
    let least = if lines.iter().flatten().any(|l| l.cut) { LONGEST.0 + 80.0 } else { LONGEST.0 };
    own.fold(least, f32::max).min(LONGEST.1).ceil() + AROUND
}

fn has_front(l: &Line) -> bool {
    l.glyph.is_some() || l.picture.is_some()
}

/// Where a menu of `size` px goes for a point: beside it and below, or above it
/// where there is no room below, and never off the `screen`.
fn at_point((x, y): (i32, i32), (w, h): (i32, i32), screen: RectI, margin: i32) -> RectI {
    let top = if y + h > screen.bottom - margin { y - h } else { y };
    let within = |v: i32, a: i32, b: i32| v.min(b).max(a);
    let left = within(x, screen.left + margin, screen.right - margin - w);
    let top = within(top, screen.top + margin, screen.bottom - margin - h);
    RectI { left, top, right: left + w, bottom: top + h }
}

impl Menu {
    fn open(dev: &RenderDevice, owner: HWND, of: Of, lines: Lines, at: At, theme: &Theme, tx: &EventSender) -> Result<Menu> {
        register_class();
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let pointer = (p.x, p.y);
        let point = match at {
            At::Pointer => pointer,
            At::Point(x, y) => (x, y),
            At::Beside { anchor, .. } => ((anchor.left + anchor.right) / 2, (anchor.top + anchor.bottom) / 2),
        };
        let screen = monitors::info_for(unsafe { MonitorFromPoint(POINT { x: point.0, y: point.1 }, MONITOR_DEFAULTTONEAREST) }).ok_or_else(windows::core::Error::empty)?;
        let s = screen.scale;
        let dev = dev.apart();
        let text = TextCache::default();
        let w = width_for(&lines, |t, size, weight| text.width(&dev.dwrite, t, size, weight));
        let (rows, all) = rows(&lines, w);
        let px = |v: f32| (v * s).round() as i32;
        let room = match at {
            At::Beside { anchor, side: Side::Bottom, gap } => anchor.top - screen.rect.top - px(gap + MARGIN),
            At::Beside { anchor, side: Side::Top, gap } => screen.rect.bottom - anchor.bottom - px(gap + MARGIN),
            _ => screen.rect.height() - 2 * px(MARGIN),
        };
        let size = (w, all.min(room as f32 / s));
        let (pw, ph) = (px(size.0), px(size.1));
        let r = match at {
            At::Beside { anchor, side, gap } => geometry::beside(anchor, pw, ph, screen.rect, px(gap), side),
            _ => at_point(point, (pw, ph), screen.rect, px(MARGIN)),
        };
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = unsafe { CreateWindowExW(ex, CLASS, w!("Halong menu"), WS_POPUP, r.left, r.top, pw, ph, None, None, Some(GetModuleHandleW(None)?.into()), None)? };
        let made = (|| -> Result<IslandVisual> {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of::<BOOL>() as u32);
            }
            let mut v = IslandVisual::new(&dev, hwnd)?;
            v.set_theme(theme)?;
            v.resize_content(&dev, pw as f32, ph as f32)?;
            v.set_shape(Vector2 { x: pw as f32, y: ph as f32 }, Vector2 { x: 0.0, y: 0.0 }, RADIUS * s, None, 0.0, false)?;
            Ok(v)
        })();
        let visual = made.inspect_err(|_| unsafe {
            let _ = DestroyWindow(hwnd);
        })?;
        let (ox, oy) = crate::taskbar::flyout::pop_origin(r, RectI { left: point.0, top: point.1, right: point.0, bottom: point.1 });
        Ok(Menu {
            hwnd,
            owner: owner.0 as isize,
            of,
            tx: tx.clone(),
            dev,
            text,
            theme: theme.clone(),
            visual,
            scale: s,
            monitor: screen.id,
            lines,
            rows,
            size,
            all,
            scroll: 0.0,
            at: None,
            asked: None,
            still: Some(pointer),
            tracking: false,
            keyboard: Keyboard::default(),
            origin: Vector2 { x: ox, y: oy },
            since: Instant::now(),
            _hooks: Hooks::new(),
        })
    }

    fn come(&mut self) {
        self.draw();
        let hidden = self.visual.wait_inside();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        if let Err(e) = hidden.and_then(|()| self.visual.come_out(self.origin, true)) {
            log::debug(&format!("a menu is just there: {e}"));
        }
    }

    fn draw(&self) {
        let (w, h) = self.size;
        let done = draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &self.theme, self.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(w);
            }
            p.push_clip(RectF { x: 0.0, y: 0.0, w, h });
            paint(p, &self.lines, &self.rows, self.scroll, self.asked);
            p.pop_clip();
        });
        if let Err(e) = done {
            log::debug(&format!("a menu isn't drawn: {e}"));
        }
    }

    /// Where line `i` is as it shows (DIP).
    fn shown(&self, i: usize) -> RectF {
        let r = RectF { y: self.rows[i].y - self.scroll, ..self.rows[i] };
        if crate::i18n::rtl() { mirror_x(r, self.size.0) } else { r }
    }

    /// The line at a point of the window (px) that can be chosen.
    fn line_at(&self, (x, y): (i32, i32)) -> Option<usize> {
        let (x, y) = (x as f32 / self.scale, y as f32 / self.scale);
        (0..self.lines.len()).find(|i| self.lines[*i].as_ref().is_some_and(|l| l.can) && self.shown(*i).contains(x, y))
    }

    fn light(&mut self, to: Option<usize>, glides: bool) {
        if self.at == to {
            return;
        }
        self.at = to;
        if std::mem::take(&mut self.asked).is_some() {
            self.draw();
        }
        let s = self.scale;
        let r = to.map(|i| self.shown(i)).map(|r| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s });
        let done = if glides { self.visual.set_highlight(r, LIT * s, self.theme.glow()) } else { self.visual.set_highlight_now(r, LIT * s, self.theme.glow()) };
        if let Err(e) = done {
            log::debug(&format!("a menu's light failed: {e}"));
        }
    }

    /// A key goes to that line, which comes into sight.
    fn pick(&mut self, to: Option<usize>) {
        if let Some(i) = to {
            let (r, h) = (self.rows[i], self.size.1);
            if r.y - self.scroll < PAD {
                self.scroll_to(r.y - PAD);
            } else if r.y + r.h - self.scroll > h - PAD {
                self.scroll_to(r.y + r.h - h + PAD);
            }
        }
        self.light(to, true);
        self.publish();
    }

    fn scroll_to(&mut self, to: f32) {
        let to = to.clamp(0.0, (self.all - self.size.1).max(0.0)).round();
        if to != self.scroll {
            self.scroll = to;
            self.light(None, false);
            self.draw();
        }
    }

    fn moved(&mut self, at: (i32, i32)) {
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p) }.is_ok() && self.still == Some((p.x, p.y)) {
            return;
        }
        self.still = None;
        if !self.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            self.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
        }
        // It keeps up with a pointer run down its lines.
        self.light(self.line_at(at), false);
    }

    fn pressed(&mut self, at: (i32, i32)) {
        self.still = None;
        self.light(self.line_at(at), false);
        let _ = self.visual.press((at.0 as f32, at.1 as f32), self.scale, crate::render::play::light_on(&self.theme));
    }

    /// Enter: which line that chooses. One that wants to be asked for twice says so
    /// first.
    fn sure(&mut self) -> Option<usize> {
        let i = self.at?;
        let l = self.lines[i].as_ref()?;
        if l.twice && self.asked != Some(i) {
            self.asked = Some(i);
            self.draw();
            self.publish();
            return None;
        }
        Some(i)
    }

    fn publish(&self) {
        use crate::access::{Act, Node, Role, publish};
        let s = self.scale;
        let px = |r: RectF| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s };
        let line = |(i, l): (usize, &Option<Line>)| {
            let (l, r) = (l.as_ref()?, px(self.shown(i)));
            let name = if self.asked == Some(i) { format!("{}, {}", l.label, tr(AGAIN)) } else { l.label.clone() };
            let role = if l.says.is_some() { Role::Text } else if l.on { Role::Choice(true) } else { Role::Button };
            Some(Node { name, known: None, role, rect: r, act: if l.can { Act::Click(r.x + r.w / 2.0, r.y + r.h / 2.0) } else { Act::Nothing } })
        };
        let nodes = self.lines.iter().enumerate().filter_map(line).collect();
        publish(self.hwnd, tr("Menu"), nodes, self.at.map(|i| px(self.shown(i))));
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        crate::access::forget(self.hwnd);
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

const AGAIN: &str = k!("Press again to confirm");

/// Draws its lines, scrolled so far; the one that is `asked` for says so.
fn paint(p: &mut Painter, lines: &[Option<Line>], rows: &[RectF], scroll: f32, asked: Option<usize>) {
    let t = p.theme;
    for (i, (l, r)) in lines.iter().zip(rows).enumerate() {
        let r = RectF { y: r.y - scroll, ..*r };
        let Some(l) = l else {
            p.round_rect(RectF { x: r.x + 8.0, y: r.y + r.h / 2.0 - 0.5, w: r.w - 16.0, h: 1.0 }, 0.0, t.line());
            continue;
        };
        let (mut x, end) = (r.x + INSET, r.x + r.w - INSET);
        let colour = match l.says {
            Some(Says::Heading) => t.dim(),
            Some(Says::Question) => t.text,
            None if !l.can => t.faint(),
            None if l.bad || asked == Some(i) => t.bad(),
            None => t.text,
        };
        if l.says.is_none() {
            let front = RectF { x, y: r.y + (r.h - PLACE) / 2.0, w: PLACE, h: PLACE };
            let quiet = if l.can && !l.bad && asked != Some(i) { t.dim() } else { colour };
            if let Some(b) = &l.picture {
                p.crisp_image(b, front);
            } else if let Some(g) = l.glyph {
                p.icon(g, front, GLYPH, quiet);
            } else if l.on {
                p.icon(TICK, front, GLYPH, t.accent);
            }
            x = r.x + WORDS_AT;
        }
        let mut w = end - x;
        if l.on && has_front(l) {
            w -= TICK_W;
            p.icon(TICK, RectF { x: end - PLACE, y: r.y, w: PLACE, h: r.h }, GLYPH, t.accent);
        }
        let st = TextStyle { size: l.size(), weight: l.weight(), color: colour, ellipsis: true, ..TextStyle::default() };
        let words = if asked == Some(i) { tr(AGAIN) } else { &l.label };
        p.text(words, RectF { x, w, ..r }, &st);
    }
}

/// A menu as it looks, for a picture: how large it is, and a drawing of it in the
/// corner of `p`, on glass, with line `lit` under the pointer.
#[cfg(test)]
pub fn sample(p: &mut Painter, lines: Lines, lit: Option<usize>, asked: Option<usize>, back: &dyn Fn(&mut Painter, RectF, f32)) -> (f32, f32) {
    let lines = tidy(lines);
    let w = width_for(&lines, |s, size, weight| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() }));
    let (r, h) = rows(&lines, w);
    back(p, RectF { x: 0.0, y: 0.0, w, h }, RADIUS);
    paint(p, &lines, &r, 0.0, asked);
    if let Some(i) = lit {
        let c = p.theme.glow();
        p.round_rect(r[i], LIT, c);
    }
    (w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: u32) -> Option<Line> {
        Some(Line::new(id, None, "x"))
    }

    #[test]
    fn thin_lines_stand_only_between_two_groups() {
        let ids = |v: Lines| v.iter().map(|l| l.as_ref().map_or(0, |l| l.id)).collect::<Vec<_>>();
        assert_eq!(ids(tidy(vec![None, line(1), None, None, line(2), line(3), None])), [1, 0, 2, 3]);
        assert!(tidy(vec![None, None]).is_empty());
    }

    #[test]
    fn a_line_says_what_it_is() {
        let l = Line::new(7, '\u{E74D}', "Delete").bad().only_if(false).on(true);
        assert_eq!((l.id, l.glyph, l.bad, l.can, l.on), (7, Some('\u{E74D}'), true, false, true));
        assert!(!Line::question("Sure?").can && !Line::heading("Recent").can);
    }

    #[test]
    fn it_is_as_wide_as_its_longest_line_and_no_wider_for_what_others_wrote() {
        let seven = |s: &str, _: f32, _: u16| s.chars().count() as f32 * 7.0;
        let of = |labels: &[&str]| width_for(&labels.iter().map(|l| Some(Line::new(1, 'x', *l))).collect::<Vec<_>>(), seven);
        assert_eq!(of(&["End task"]), 188.0, "never narrower");
        assert_eq!(of(&["End task", &"m".repeat(30)]), 278.0);
        assert_eq!(of(&[&"m".repeat(300)]), 388.0, "never wider");
        let theirs = vec![Some(Line::new(1, 'x', "End task")), Some(Line::new(2, 'x', "m".repeat(300)).cut())];
        assert_eq!(width_for(&theirs, seven), 268.0);
        // A question has the room of the picture too, and a tick needs its own.
        let q = |l: Line| width_for(&[Some(l)], seven);
        assert_eq!(q(Line::question("m".repeat(30))), 278.0 - 28.0);
        assert_eq!(q(Line::new(1, 'x', "m".repeat(30)).on(true)), 278.0 + TICK_W);
        assert_eq!(q(Line::new(1, None, "m".repeat(30)).on(true)), 278.0, "where the picture would be");
    }

    #[test]
    fn a_line_that_is_asked_for_twice_has_room_for_the_question() {
        let wide = |s: &str, _: f32, _: u16| s.chars().count() as f32 * 7.0;
        let mut v = vec![Some(Line::new(1, 'x', "Shut down").twice())];
        assert_eq!(width_for(&v, wide), AGAIN.chars().count() as f32 * 7.0 + AROUND);
        v[0] = Some(Line::new(1, 'x', "Shut down"));
        assert_eq!(width_for(&v, wide), LONGEST.0 + AROUND);
    }

    #[test]
    fn only_the_click_that_closes_a_menu_is_lost() {
        let (down, up) = (WM_LBUTTONDOWN, WM_LBUTTONUP);
        assert_eq!(mouse_means(0, down, true), (up, Mouse::Closes));
        assert_eq!(mouse_means(up, up, false), (0, Mouse::Swallowed));
        assert_eq!(mouse_means(up, WM_NCLBUTTONUP, false), (0, Mouse::Swallowed), "on the head of Settings");
        // It came up over another program: the next click counts, all of it.
        assert_eq!(mouse_means(up, down, false), (0, Mouse::Passes));
        assert_eq!(mouse_means(0, up, false), (0, Mouse::Passes));
        // The other button and the pointer on its way change nothing about it.
        for m in [WM_RBUTTONDOWN, WM_RBUTTONUP, WM_MOUSEMOVE, WM_MBUTTONUP] {
            assert_eq!(mouse_means(up, m, false), (up, Mouse::Passes));
        }
        assert_eq!(mouse_means(WM_MBUTTONUP, WM_NCMBUTTONUP, false), (0, Mouse::Swallowed));
        // The right one may open the next menu as it comes up, where it went down too.
        assert_eq!(mouse_means(0, WM_RBUTTONDOWN, true), (0, Mouse::GoesOn));
        assert_eq!(mouse_means(0, WM_RBUTTONUP, false), (0, Mouse::Passes));
        assert_eq!(mouse_means(0, WM_NCRBUTTONDOWN, true), (0, Mouse::Closes), "on the head of Settings it would open Windows' own");
    }

    #[test]
    fn it_opens_at_the_pointer_and_never_off_the_screen() {
        let screen = RectI { left: 1920, top: 0, right: 3840, bottom: 1080 };
        let at = |x, y| at_point((x, y), (240, 300), screen, 8);
        assert_eq!((at(2000, 100).left, at(2000, 100).top), (2000, 100));
        assert_eq!((at(2000, 1000).left, at(2000, 1000).bottom), (2000, 1000), "up from the pointer where there is no room below");
        assert_eq!(at(3830, 100).right, 3832);
        assert_eq!(at(1921, 100).left, 1928);
        for (x, y) in [(1920, 0), (3839, 1079), (2500, 500)] {
            let r = at(x, y);
            assert!(r.left >= 1928 && r.right <= 3832 && r.top >= 8 && r.bottom <= 1072, "{r:?}");
        }
    }

    #[test]
    fn keys_go_round_the_lines_that_can_be_chosen() {
        let lines = vec![Some(Line::question("?")), None, line(1), Some(Line::new(2, None, "y").only_if(false)), None, line(3)];
        assert_eq!((step(&lines, None, 1), step(&lines, None, -1)), (Some(2), Some(5)));
        assert_eq!((step(&lines, Some(2), 1), step(&lines, Some(5), 1), step(&lines, Some(2), -1)), (Some(5), Some(2), Some(5)));
        assert_eq!(step(&[Some(Line::question("?"))], None, 1), None);
        assert_eq!((key_means(VK_TAB, true), key_means(VK_ESCAPE, false), key_means(VK_SPACE, false)), (Key::Step(-1), Key::Close, Key::Choose));
        assert_eq!(key_means(VIRTUAL_KEY(0x52), false), Key::Letter('R'));
    }

    #[test]
    fn a_click_beside_it_does_nothing_else_but_a_right_click_opens_the_next() {
        assert_eq!((comes_up_as(WM_LBUTTONDOWN), comes_up_as(WM_MBUTTONDOWN)), (Some(WM_LBUTTONUP), Some(WM_MBUTTONUP)));
        assert_eq!(comes_up_as(WM_RBUTTONDOWN), Some(0), "its end is heard");
        assert_eq!((comes_up_as(WM_MOUSEMOVE), comes_up_as(WM_LBUTTONUP)), (None, None));
    }

    #[test]
    fn leaving_the_pc_wants_a_second_enter_and_locking_it_does_not() {
        let all = power_lines(Can { sleep: true, standby: false, hibernate: true });
        let of = |l: &Line| power_of(l.id).unwrap();
        let v: Vec<Option<(Power, bool)>> = all.iter().map(|l| l.as_ref().map(|l| (of(l), l.twice))).collect();
        use Power::*;
        assert_eq!(v, [Some((Lock, false)), Some((Sleep, false)), Some((Hibernate, false)), Some((SignOut, false)), None, Some((Restart, true)), Some((ShutDown, true))]);
        let less = power_lines(Can::default());
        assert_eq!(less.iter().flatten().map(of).collect::<Vec<_>>(), [Lock, SignOut, Restart, ShutDown]);
        assert_eq!((power_of(0), power_of(7)), (None, None));
    }
}
