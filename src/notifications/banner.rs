//! One message, said once: while the island says it, Windows' own banner in the
//! corner is out of sight.
//!
//! That banner is a window of Windows' shell, which lays it down anew for every
//! message. As it comes it is moved off the screens; no setting of Windows is
//! touched, so without this program all is as it was. If the island then says
//! nothing (the app is muted here, or its message isn't in Windows' list), the
//! banner goes back to its place for the rest of its time: nothing is lost.
//! Calls, alarms and reminders have buttons that are needed, so they are left to
//! Windows (`leave`).
//!
//! Only on Windows 11: on Windows 10 the same process has the panels for network
//! and sound in windows of the same kind.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_CLOAKED, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_UNCLOAKED, GetWindowRect, GetWindowThreadProcessId, KillTimer,
    OBJID_WINDOW, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use super::listener;
use crate::events::{AppEvent, EventSender};
use crate::taskbar::winwatch;

/// Where windows are that nobody is meant to see (Windows puts minimised ones
/// there too).
const AWAY: i32 = -32_000;
/// So long the island has to say it itself. A banner stays for five seconds.
const WAIT_MS: u32 = 1300;
/// What the island said this shortly before the banner came was the same.
const JUST_MS: u64 = 1800;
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
    /// When the island last said something (ms).
    static SAID: Cell<u64> = const { Cell::new(0) };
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

/// Whether what comes now has been said on the island already.
fn just_said(said: u64, now: u64) -> bool {
    said != 0 && now.saturating_sub(said) < JUST_MS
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

/// The island says it: Windows' banner stays away until it ends.
pub fn ours() {
    SAID.set(now_ms());
    stop_timer();
}

/// Whether Windows' banner is there to be seen: then the island needn't say it.
pub fn on_screen() -> bool {
    BANNER.get().filter(|b| !b.away).is_some_and(|b| {
        let f = winwatch::facts(b.window);
        f.visible && !f.cloaked
    })
}

/// This message is better answered in Windows' banner, which goes back to its
/// place. False: there is none.
pub fn leave() -> bool {
    give_back();
    on_screen()
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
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
    BANNER.set(None);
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
    gone();
    BANNER.set(Some(b));
    // It is read at once, not only when it is looked for the next time.
    TX.with_borrow(|tx| {
        if let Some(tx) = tx {
            tx.send(AppEvent::BannerCame);
        }
    });
    if !TAKING.load(Ordering::Relaxed) || !listener::reads() || listener::unreadable() {
        return;
    }
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        let hook = SetWinEventHook(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, None, Some(on_move), pid, thread, WINEVENT_OUTOFCONTEXT);
        MOVES.set((!hook.is_invalid()).then_some(hook));
    }
    put_away(b);
    if !just_said(SAID.get(), now_ms()) {
        TIMER.set(unsafe { SetTimer(None, 0, WAIT_MS, Some(on_wait)) });
    }
}

/// Windows lays it down again once it knows how high it is.
unsafe extern "system" fn on_move(_hook: HWINEVENTHOOK, _event: u32, h: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    let Some(b) = BANNER.get().filter(|b| b.window == h && object == OBJID_WINDOW.0 && child == 0) else { return };
    let mut place = RECT::default();
    if unsafe { GetWindowRect(h, &mut place) }.is_err() || place.left <= AWAY / 2 {
        return;
    }
    if b.away && b.moves < MOST_MOVES {
        put_away(Banner { place, ..b });
    } else {
        BANNER.set(Some(Banner { place, away: false, ..b }));
    }
}

/// The island had time enough and said nothing.
unsafe extern "system" fn on_wait(_: HWND, _: u32, id: usize, _: u32) {
    if id == TIMER.get() {
        give_back();
    } else {
        unsafe {
            let _ = KillTimer(None, id);
        }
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
    fn what_was_said_a_moment_before_the_banner_came_was_the_same() {
        assert!(just_said(10_000, 10_300) && !just_said(10_000, 13_000));
        assert!(!just_said(0, 500), "nothing was said since the PC started");
    }

    #[test]
    fn without_a_banner_nothing_is_left_to_windows() {
        assert!(!leave() && !on_screen());
        ours();
        assert!(!leave());
    }
}
