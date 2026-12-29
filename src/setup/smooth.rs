//! Getting along with Smooth, the program this one took its glass and its
//! movement from, where it is still installed and running.
//!
//! Both would hide Windows' taskbar, stand in for it and take the Windows key,
//! and each would note what the other did as what the person had. So the dock
//! waits while Smooth runs and starts once it has ended. Smooth is asked to end
//! only when somebody presses the button for it, with the message it has for
//! that; it is never stopped. In its folder things are only read.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{ABS_AUTOHIDE, FOLDERID_LocalAppData};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW};
use windows::core::{PCWSTR, w};

use super::install::known;
use crate::autostart;
use crate::events::{AppEvent, EventSender};
use crate::log;

/// What Smooth shows is in windows of this class.
const CLASS: PCWSTR = w!("SmoothShell");
/// The hidden one that hears of the system, and of another copy's wishes.
const HOST: PCWSTR = w!("SmoothShellHost");
/// Another copy's wish, and the one to end.
const CALL: PCWSTR = w!("SmoothShellCall");
const CALL_QUIT: usize = 2;

/// Its entry among what starts at sign-in.
const NAME: PCWSTR = w!("Smooth");

/// A look for it, when nothing tells that it came or went.
const LOOK_EVERY: Duration = Duration::from_secs(5);
/// At sign-in it has this long to come, when it is about to start too.
const COMING: Duration = Duration::from_secs(20);
/// How often its note is looked for after it has ended: whatever happened to
/// it, its guard gives the taskbar back by then.
const LOOKS_AFTER: u32 = 3;
/// So long after its start it may not have got to its note yet.
const FIRST_STEPS: Duration = Duration::from_secs(10);

/// Whether it runs.
pub fn runs() -> bool {
    [CLASS, HOST].into_iter().any(|c| unsafe { FindWindowW(c, None) }.is_ok())
}

/// What it is doing, as far as Windows' taskbar goes. "Replace the taskbar" is
/// a switch in its settings: without it Smooth runs and leaves the taskbar
/// alone, so that it runs doesn't say yet whose the taskbar is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// It isn't here.
    Away,
    /// It is about to start.
    Comes,
    /// It has only just started, and may be about to take the taskbar.
    Starts,
    /// The taskbar is its own.
    HasTaskbar,
    /// It runs, and has left the taskbar alone.
    Beside,
    /// It has ended, and what it changed is being put back.
    Goes,
}

pub fn state() -> State {
    let lived = process().map(|pid| lived(pid).unwrap_or(Duration::MAX));
    state_of(lived, lived.is_some() && noted_autohide().is_some(), is_coming(), WATCHED.load(Ordering::SeqCst))
}

/// `lived`: for how long it has been running; `noted`: it has written down how
/// the taskbar was, which it does before it hides it; `watched`: somebody waits
/// for it to be out of the way.
fn state_of(lived: Option<Duration>, noted: bool, coming: bool, watched: bool) -> State {
    match lived {
        Some(_) if noted => State::HasTaskbar,
        Some(t) if t < FIRST_STEPS => State::Starts,
        Some(_) => State::Beside,
        None if coming => State::Comes,
        None if watched => State::Goes,
        None => State::Away,
    }
}

/// How long the process `pid` has been running.
fn lived(pid: u32) -> Option<Duration> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut t = [FILETIME::default(); 4];
        let [from, to, kernel, user] = &mut t;
        let known = GetProcessTimes(p, from, to, kernel, user).is_ok();
        let _ = CloseHandle(p);
        let at = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        // Windows counts in tenths of a microsecond.
        known.then(|| Duration::from_micros(at(GetSystemTimeAsFileTime()).saturating_sub(at(t[0])) / 10))
    }
}

/// Somebody waits for it to end (`watch`).
static WATCHED: AtomicBool = AtomicBool::new(false);
/// It is about to start as well: until when it is waited for.
static COMES: OnceLock<Instant> = OnceLock::new();

fn is_coming() -> bool {
    COMES.get().is_some_and(|until| Instant::now() < *until)
}

/// Whether the dock has to wait, and all else that takes Windows' keys: Smooth
/// runs, is just ending, or is about to start. Whoever waits calls `watch`, and
/// looks again at `AppEvent::SmoothChanged`.
pub fn in_the_way() -> bool {
    runs() || WATCHED.load(Ordering::SeqCst) || is_coming()
}

/// At the start: whether Smooth starts with Windows too, and so will be there
/// in a moment. Started first, we would hide the taskbar under its hands.
pub fn note_start(args: &[String]) {
    let sign_in = args.iter().any(|a| a == crate::launch::SIGN_IN);
    if sign_in && !crate::trial::on() && !runs() && starts_with_windows() {
        let _ = COMES.set(Instant::now() + COMING);
    }
}

/// Whether it will be there after the next sign-in.
pub fn starts_with_windows() -> bool {
    autostart::starts(NAME)
}

/// Tells the app when Smooth has come after all, and when it is out of the way
/// (`SmoothChanged`). One thread, however often this is called.
pub fn watch(tx: &EventSender) {
    if WATCHED.swap(true, Ordering::SeqCst) {
        return;
    }
    let tx = tx.clone();
    crate::net::spawn("smooth", move || {
        while is_coming() && !runs() {
            std::thread::sleep(LOOK_EVERY);
        }
        if runs() {
            tx.send(AppEvent::SmoothChanged);
        }
        wait_until_gone();
        WATCHED.store(false, Ordering::SeqCst);
        tx.send(AppEvent::SmoothChanged);
    });
}

/// Waits until Smooth has ended and the taskbar is no longer its own. Asks
/// Windows to be woken; it only looks where that can't be.
pub fn wait_until_gone() {
    while let Some(pid) = process() {
        let ended_well = wait_for(pid).unwrap_or_else(|| {
            std::thread::sleep(LOOK_EVERY);
            true
        });
        // A new version of it may be starting; after a crash its guard brings
        // it back in a moment.
        std::thread::sleep(if ended_well { Duration::from_secs(1) } else { LOOK_EVERY });
    }
    for _ in 0..LOOKS_AFTER {
        if noted_autohide().is_none() {
            break;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

fn process() -> Option<u32> {
    let h = [HOST, CLASS].into_iter().find_map(|c| unsafe { FindWindowW(c, None) }.ok())?;
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// Waits for its end; whether it ended by itself. `None`: it can't be waited
/// for (it runs as administrator).
fn wait_for(pid: u32) -> Option<bool> {
    unsafe {
        let p = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        WaitForSingleObject(p, INFINITE);
        let mut code = 0;
        let known = GetExitCodeProcess(p, &mut code).is_ok();
        let _ = CloseHandle(p);
        Some(known && code == 0)
    }
}

/// Asks every running copy to end. Only for the button in Settings: whether to
/// end it is the person's business. False when none could be asked.
pub fn ask_to_quit() -> bool {
    let mut asked = false;
    let mut after: Option<HWND> = None;
    unsafe {
        let call = RegisterWindowMessageW(CALL);
        while let Ok(h) = FindWindowExW(None, after, HOST, None) {
            asked |= PostMessageW(Some(h), call, WPARAM(CALL_QUIT), LPARAM(0)).is_ok();
            after = Some(h);
        }
    }
    asked
}

fn folder() -> Option<PathBuf> {
    known(&FOLDERID_LocalAppData).map(|d| d.join("Smooth"))
}

/// Whether Windows' taskbar hid by itself before Smooth hid it. `None` when
/// Smooth has given it back, or never had it.
pub fn noted_autohide() -> Option<bool> {
    autohide_in(&std::fs::read_to_string(folder()?.join("taskbar.txt")).ok()?)
}

/// From its note: the taskbar's state as Windows' number for it.
fn autohide_in(note: &str) -> Option<bool> {
    note.trim().parse::<u32>().ok().map(|s| s & ABS_AUTOHIDE != 0)
}

/// Its settings, if it has any here.
pub fn settings() -> Option<String> {
    let file = folder()?.join("config.toml");
    std::fs::read_to_string(file).inspect_err(|e| log::debug(&format!("Smooth's settings: {e}"))).ok()
}

/// Whether there is something to take over.
pub fn has_settings() -> bool {
    folder().is_some_and(|d| d.join("config.toml").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_smooth_that_noted_the_taskbar_has_it() {
        let (soon, long) = (Some(Duration::from_secs(2)), Some(Duration::from_secs(3600)));
        assert_eq!([soon, long].map(|t| state_of(t, true, false, false)), [State::HasTaskbar; 2]);
        // "Replace the taskbar" is off: it runs, but has no note.
        assert_eq!(state_of(long, false, false, true), State::Beside);
        assert_eq!(state_of(soon, false, false, false), State::Starts, "it may not have got to it yet");
        // Nothing can be read of its process: it isn't taken for a new one.
        assert_eq!(state_of(Some(Duration::MAX), false, false, false), State::Beside);
        assert_eq!((state_of(None, false, true, true), state_of(None, false, false, true)), (State::Comes, State::Goes));
        assert_eq!(state_of(None, false, false, false), State::Away);
    }

    #[test]
    fn how_long_a_process_has_been_running_is_known() {
        let us = lived(std::process::id()).unwrap();
        assert!(us < Duration::from_secs(6 * 3600), "{us:?}");
        assert_eq!(lived(0), None);
    }

    #[test]
    fn what_smooth_noted_of_the_taskbar_is_understood() {
        // Windows' numbers: 1 hides by itself, 2 is always on top.
        assert_eq!([autohide_in("2"), autohide_in("1\n"), autohide_in("3")], [Some(false), Some(true), Some(true)]);
        assert_eq!((autohide_in(""), autohide_in("on")), (None, None));
    }
}
