//! One message, said once: while the island says it, Windows' own banner in the
//! corner is out of sight.
//!
//! That banner is a window of Windows' shell, which lays it down anew for every
//! message. As it comes it is moved off the screens, and a clock starts; no
//! setting of Windows is touched, so without this program all is as it was. Once
//! the time is up it stays away only if the island has shown the very message it
//! is about (`whose`). If not (the app is muted here, its message isn't in
//! Windows' list, or it could be about another one), the banner goes back to its
//! place for the rest of its time: nothing is lost. Calls, alarms and reminders
//! have buttons that are needed, so they are left to Windows.
//!
//! Only on Windows 11: on Windows 10 the same process has the panels for network
//! and sound in windows of the same kind.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};

use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CLOAKED, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_UNCLOAKED, GetWindowRect, GetWindowThreadProcessId, KillTimer,
    OBJID_WINDOW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use super::listener;
use super::panel::now_unix_ms;
use super::store::{Key, NotifItem};
use super::whose::{Told, Whose};
use crate::events::{AppEvent, EventSender};
use crate::taskbar::winwatch;

/// Where windows are that nobody is meant to see (Windows puts minimised ones
/// there too).
const AWAY: i32 = -32_000;
/// So long the island has to say it itself, with all looks at the list that may
/// take (`listener::Late`). A banner stays for five seconds.
const WAIT_MS: u32 = 1300;
/// A banner that is laid down more often than this is left where it is.
const MOST_MOVES: u32 = 40;

/// Whether the island would show a message's popup now.
static TAKING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy)]
struct Banner {
    window: HWND,
    /// Where Windows wants it (px).
    place: RECT,
    away: bool,
    moves: u32,
}

thread_local! {
    static BANNER: Cell<Option<Banner>> = const { Cell::new(None) };
    static WHOSE: RefCell<Whose> = RefCell::default();
    /// Where the last one was before it was moved: its window may be uncloaked
    /// again before Windows has laid it down.
    static PLACE: Cell<Option<(HWND, RECT)>> = const { Cell::new(None) };
    /// Hears of windows that come and go, and of the banner being laid down.
    static COMES: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static MOVES: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static TIMER: Cell<usize> = const { Cell::new(0) };
    static TX: RefCell<Option<EventSender>> = const { RefCell::new(None) };
}

/// Whether a window of the shell with this place is the banner, not the list of
/// all messages, which is as high as the screen.
fn is_banner(r: &RECT, screen: &RECT, dpi: u32) -> bool {
    let dip = |v: i32| v * 96 / dpi.max(96) as i32;
    (300..=480).contains(&dip(r.right - r.left)) && (r.bottom - r.top) * 4 <= (screen.bottom - screen.top) * 3
}

/// Whether a window here was moved away, by us or, minimised, by Windows.
fn is_away(place: &RECT) -> bool {
    place.left <= AWAY / 2
}

/// Watches for banners, or no longer. Asked again with every change of the settings.
pub fn sync(on: bool, tx: &EventSender) {
    if !on || !crate::winver::is_11() {
        return stop();
    }
    if COMES.get().is_none() {
        TX.set(Some(tx.clone()));
        let hook = unsafe { SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, None, Some(on_cloak), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
        COMES.set((!hook.is_invalid()).then_some(hook));
    }
}

pub fn stop() {
    give_back();
    unhook(&COMES);
    gone();
    TX.set(None);
}

/// The island can show a popup now, or can't: it is open, hidden or paused.
pub fn set_taking(on: bool) {
    TAKING.store(on, Ordering::Relaxed);
}

/// There is a new message, or an old one says something new, and Windows has a
/// banner for it.
pub fn note(i: &NotifItem) {
    let answer = WHOSE.with_borrow_mut(|w| {
        w.note(i, now_unix_ms());
        w.wants_answer()
    });
    if answer {
        give_back();
    }
}

/// All that is new was noted, and what of it the island shows. A banner whose
/// time is up may have been about another message after all.
pub fn check() {
    if TIMER.get() == 0 && !WHOSE.with_borrow(Whose::told) {
        give_back();
    }
}

/// The island shows this message now, or something else that says it.
pub fn shown(key: Key) {
    WHOSE.with_borrow_mut(|w| w.tell(key, Told::Yes));
}

/// The island has just shown the same words, from another app.
pub fn repeats(key: Key) {
    WHOSE.with_borrow_mut(|w| w.tell(key, Told::Again));
}

/// The list was read to its end for the banner of this turn (`BannerCame`).
pub fn read(turn: u64) {
    WHOSE.with_borrow_mut(|w| w.read(turn));
}

/// Whether Windows' banner is there to be seen and is about this message, for
/// certain: then the island needn't say it.
pub fn says(key: Key) -> bool {
    let seen = |b: Banner| {
        let f = winwatch::facts(b.window);
        f.visible && !f.cloaked
    };
    WHOSE.with_borrow(|w| w.is_of(key)) && BANNER.get().is_some_and(|b| !b.away && seen(b))
}

fn unhook(hook: &'static std::thread::LocalKey<Cell<Option<HWINEVENTHOOK>>>) {
    if let Some(h) = hook.take() {
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
}

fn stop_timer() {
    let t = TIMER.take();
    if t != 0 {
        unsafe {
            let _ = KillTimer(None, t);
        }
    }
}

fn move_to(h: HWND, x: i32, y: i32) {
    // Never waits for the shell.
    let how = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    unsafe {
        let _ = SetWindowPos(h, None, x, y, 0, 0, how);
    }
}

fn give_back() {
    stop_timer();
    if let Some(b) = BANNER.get().filter(|b| b.away) {
        BANNER.set(Some(Banner { away: false, ..b }));
        move_to(b.window, b.place.left, b.place.top);
    }
}

fn gone() {
    if let Some(b) = BANNER.take().filter(|b| !is_away(&b.place)) {
        PLACE.set(Some((b.window, b.place)));
    }
    WHOSE.with_borrow_mut(|w| w.went(now_unix_ms()));
    stop_timer();
    unhook(&MOVES);
}

/// The banner at `h`, if that is what it is.
fn found(h: HWND) -> Option<Banner> {
    if winwatch::class_of(h) != "Windows.UI.Core.CoreWindow" {
        return None;
    }
    let (mut place, mut screen, mut pid) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, 0);
    unsafe {
        GetWindowRect(h, &mut place).ok()?;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut screen).ok().ok()?;
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    if !is_banner(&place, &screen.rcMonitor, unsafe { GetDpiForWindow(h) }) {
        return None;
    }
    let shell = crate::taskmgr::sys::exe_path(pid)?.to_lowercase().ends_with("\\shellexperiencehost.exe");
    shell.then_some(Banner { window: h, place, away: false, moves: 0 })
}

fn put_away(b: Banner) {
    BANNER.set(Some(Banner { away: true, moves: b.moves + 1, ..b }));
    move_to(b.window, AWAY, AWAY);
}

unsafe extern "system" fn on_cloak(_hook: HWINEVENTHOOK, event: u32, h: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    if event == EVENT_OBJECT_CLOAKED {
        if BANNER.get().is_some_and(|b| b.window == h) {
            gone();
        }
        return;
    }
    if event != EVENT_OBJECT_UNCLOAKED {
        return;
    }
    let Some(b) = found(h) else { return };
    // One in another window isn't left where nobody sees it.
    if BANNER.get().is_some_and(|b| b.window != h) {
        give_back();
    }
    gone();
    // Still where the last one had been put, it belongs to where that one was.
    let place = PLACE.get().filter(|(w, _)| *w == h && is_away(&b.place)).map_or(b.place, |(_, p)| p);
    let b = Banner { place, ..b };
    BANNER.set(Some(b));
    let (turn, answer) = WHOSE.with_borrow_mut(|w| (w.came(now_unix_ms()), w.wants_answer()));
    // It is read at once, not only when it is looked for the next time.
    TX.with_borrow(|tx| {
        if let Some(tx) = tx {
            tx.send(AppEvent::BannerCame(turn));
        }
    });
    if answer || !TAKING.load(Ordering::Relaxed) || !listener::reads() || listener::unreadable() {
        return;
    }
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        let hook = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_move), pid, thread, WINEVENT_OUTOFCONTEXT);
        MOVES.set((!hook.is_invalid()).then_some(hook));
    }
    put_away(b);
    TIMER.set(unsafe { SetTimer(None, 0, WAIT_MS, Some(on_wait)) });
    // Without a clock nobody would bring it back.
    if TIMER.get() == 0 {
        give_back();
    }
}

/// Windows lays it down again once it knows how high it is.
unsafe extern "system" fn on_move(_hook: HWINEVENTHOOK, _event: u32, h: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    let Some(b) = BANNER.get().filter(|b| b.window == h && object == OBJID_WINDOW.0 && child == 0) else { return };
    let mut place = RECT::default();
    if unsafe { GetWindowRect(h, &mut place) }.is_err() || is_away(&place) {
        return;
    }
    if b.away && b.moves < MOST_MOVES {
        put_away(Banner { place, ..b });
    } else {
        BANNER.set(Some(Banner { place, away: false, ..b }));
    }
}

/// The island had time enough. Late for a banner before this one, it does nothing.
unsafe extern "system" fn on_wait(_: HWND, _: u32, id: usize, _: u32) {
    if id != TIMER.get() {
        unsafe {
            let _ = KillTimer(None, id);
        }
        return;
    }
    stop_timer();
    if !WHOSE.with_borrow(Whose::told) {
        give_back();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_banner_is_told_from_the_list_of_all_messages() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let screen = r(0, 0, 1920, 1080);
        // As measured at 125%: as it comes, once it is laid down, and the list.
        assert!(is_banner(&r(1425, 1080, 1920, 1080), &screen, 120));
        assert!(is_banner(&r(1425, 890, 1920, 1080), &screen, 120));
        assert!(!is_banner(&r(1470, 0, 1920, 1080), &screen, 120));
        assert!(!is_banner(&r(0, 0, 1, 1), &screen, 120) && !is_banner(&r(0, 0, 1920, 1007), &screen, 120));
        // One with a large picture, at 200%.
        assert!(is_banner(&r(3048, 1300, 3840, 2160), &r(0, 0, 3840, 2160), 192));
    }

    #[test]
    fn without_a_banner_nothing_is_left_to_windows() {
        let i = NotifItem { id: 1, at_ms: now_unix_ms(), answer: true, ..NotifItem::default() };
        note(&i);
        assert!(!says(i.key()));
        shown(i.key());
        read(1);
        assert!(!says(i.key()));
    }

    #[test]
    fn a_place_off_the_screens_is_none_to_go_back_to() {
        let r = |left, top| RECT { left, top, right: left + 396, bottom: top + 152 };
        assert!(is_away(&r(AWAY, AWAY)));
        // A screen left of the first one, or several.
        assert!(!is_away(&r(1425, 890)) && !is_away(&r(-3840, 0)) && !is_away(&r(-11_520, 0)));
    }
}
