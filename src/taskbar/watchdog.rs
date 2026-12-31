//! The guard: a second, tiny copy of the exe that waits for the first one to
//! end and, however that happens, sees to it that Windows' taskbar comes back.
//!
//! It is started by a copy that ends at once (`--watchdog-start`), so it is
//! nobody's child and "End process tree" in Task Manager doesn't reach it. While
//! Explorer is down it goes on looking for a taskbar to give back, and after a
//! crash it starts the program again.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS, GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, INFINITE, OpenMutexW, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, SYNCHRONIZATION_SYNCHRONIZE, SetProcessWorkingSetSize, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SHUTTINGDOWN};

use super::explorer;
use crate::setup::smooth::{self, State};
use crate::{crash, log};

/// Starts the guard of the process that follows, and ends with its number.
const START: &str = "--watchdog-start";
/// Is the guard of the process that follows.
const WATCH: &str = "--watchdog";
/// How the guard starts the program again. No start by hand: Settings stay
/// closed, and no setup begins.
const AGAIN: &str = "--again";
/// The start in between has this long. Then the guard is started directly.
const BETWEEN: Duration = Duration::from_secs(5);

/// What a start with these arguments is for, if for one of those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Start(u32),
    Watch(u32),
}

pub fn job(args: &[String]) -> Option<Job> {
    let pid = args.get(2)?.parse().ok()?;
    match args[1].as_str() {
        START => Some(Job::Start(pid)),
        WATCH => Some(Job::Watch(pid)),
        _ => None,
    }
}

/// Does it. The exit code: with `Start` the guard's number, 0 without one.
pub fn run(job: Job) -> u32 {
    match job {
        Job::Start(pid) => start(&this_program(), &[WATCH, &pid.to_string()]).map_or(0, |c| c.id()),
        Job::Watch(pid) => {
            after(&Here, wait_for_end(pid));
            0
        }
    }
}

fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Starts a program that has no console, no group and no files with us.
fn start(program: &Path, args: &[&str]) -> std::io::Result<std::process::Child> {
    let apart = CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0;
    Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(apart).spawn()
}

/// The program's guard. Dropped, it ends, unless there is something left to
/// give back: then it stays until this program has ended, and sees to it.
pub struct Watchdog(isize);

/// One that was let go of but stays, for the next time the dock is switched on.
static STAYS: Mutex<Option<Watchdog>> = Mutex::new(None);

fn stays() -> std::sync::MutexGuard<'static, Option<Watchdog>> {
    STAYS.lock().unwrap_or_else(|e| e.into_inner())
}

impl Watchdog {
    fn handle(&self) -> HANDLE {
        HANDLE(self.0 as *mut _)
    }

    fn is_there(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_TIMEOUT }
    }

    /// The process `pid`, when it is a copy of this program: the number may be
    /// another's by now, and what is opened here gets ended.
    fn of(pid: u32) -> Option<Watchdog> {
        let program = |pid| crate::taskmgr::sys::exe_path(pid);
        if !program(pid)?.eq_ignore_ascii_case(&program(std::process::id())?) {
            return None;
        }
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) }.ok()?;
        Some(Watchdog(h.0 as isize))
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        if explorer::needs_the_guard() && self.is_there() {
            let mut kept = stays();
            if kept.is_none() {
                *kept = Some(Watchdog(std::mem::take(&mut self.0)));
            }
        }
        if self.0 != 0 {
            unsafe {
                let _ = TerminateProcess(self.handle(), 0);
                let _ = CloseHandle(self.handle());
            }
        }
    }
}

/// A guard though there is no dock: a note is left, and what is in the way of
/// it (Smooth) may outlive this program.
pub fn stand_by() {
    if stays().as_ref().is_some_and(Watchdog::is_there) {
        return;
    }
    match spawn() {
        Ok(w) => *stays() = Some(w),
        Err(e) => log::debug(&format!("taskbar: {e}")),
    }
}

/// Starts a guard for this process, or keeps the one it has.
pub fn spawn() -> Result<Watchdog, String> {
    let kept = stays().take();
    if let Some(w) = kept.filter(Watchdog::is_there) {
        return Ok(w);
    }
    let (program, me) = (this_program(), std::process::id().to_string());
    if let Some(w) = start_outside(&program, &[START, &me]).and_then(Watchdog::of) {
        return Ok(w);
    }
    log::debug("watchdog: it couldn't be started on its own, so it is a part of this program");
    let child = start(&program, &[WATCH, &me]).map_err(|e| format!("watchdog failed to start: {e}"))?;
    Watchdog::of(child.id()).ok_or_else(|| "watchdog ended at once".into())
}

/// Has `program` start another one and end; the number of that other one, which
/// then belongs to nobody.
fn start_outside(program: &Path, args: &[&str]) -> Option<u32> {
    let mut between = start(program, args).inspect_err(|e| log::debug(&format!("watchdog: {e}"))).ok()?;
    let since = std::time::Instant::now();
    loop {
        match between.try_wait() {
            Ok(Some(code)) => return code.code().map(|c| c as u32).filter(|pid| *pid != 0),
            Ok(None) if since.elapsed() < BETWEEN => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = between.kill();
                return None;
            }
        }
    }
}

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq)]
struct End {
    code: u32,
    lived: Duration,
}

/// Waits for `pid` to end. `None`: nothing is known of it, it had ended before.
fn wait_for_end(pid: u32) -> Option<End> {
    unsafe {
        let p = match OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(p) => p,
            Err(e) => {
                log::debug(&format!("watchdog: can't watch {pid}: {e}"));
                return None;
            }
        };
        // It holds almost nothing in memory while it waits.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        let ended = WaitForSingleObject(p, INFINITE) == WAIT_OBJECT_0;
        let mut code = 0;
        let known = ended && GetExitCodeProcess(p, &mut code).is_ok();
        let mut t = [FILETIME::default(); 4];
        let [from, to, kernel, user] = &mut t;
        let _ = GetProcessTimes(p, from, to, kernel, user);
        let _ = CloseHandle(p);
        let at = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        // Windows counts in tenths of a microsecond.
        known.then(|| End { code, lived: Duration::from_micros(at(t[1]).saturating_sub(at(t[0])) / 10) })
    }
}

/// It crashes for the same reason again if it has only just started.
const LONG_ENOUGH: Duration = Duration::from_secs(60);
/// What Windows ends a console's programs with when it is closed.
const CTRL_C: u32 = 0xC000_013A;

/// Whether it crashed: Windows' numbers for that begin here, and a panic's is
/// one of them. Quitting, Restart and being ended by somebody are others, also
/// from a script: PowerShell's `Stop-Process` leaves -1 behind.
fn is_crash(code: u32) -> bool {
    code >= 0xC000_0000 && code != CTRL_C && code != u32::MAX
}

/// Whether the program is to come back by itself. Not in circles.
fn starts_again(end: Option<End>) -> bool {
    end.is_some_and(|e| is_crash(e.code) && e.lived >= LONG_ENOUGH)
}

/// The program to start again. Not what an update took the place of.
fn program_to_start(exe: &Path) -> Option<&Path> {
    exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")).then_some(exe)
}

/// What the guard asks of the PC, and does to it. A test has one of its own that
/// touches nothing.
trait World {
    /// Windows shuts down or signs out, for now: somebody can still cancel it.
    fn is_leaving(&self) -> bool;
    /// Another copy runs. It looks after the taskbar itself.
    fn another_runs(&self) -> bool;
    /// Something is left to give back.
    fn is_left(&self) -> bool;
    /// Whether the taskbar is back now.
    fn restore(&self) -> bool;
    fn settle(&self);
    fn wait_for_smooth(&self);
    /// What else of Windows' was changed for as long as the program runs.
    fn give_rest_back(&self);
    fn note_crash(&self, end: &End);
    fn start_program(&self);
    fn pause(&self, time: Duration);
}

/// What the guard does once the program has ended.
fn after(w: &impl World, end: Option<End>) {
    // While Windows shuts down or signs out the taskbar stays hidden: the next
    // start takes it over, instead of showing it and hiding it again (a blink,
    // #21). Windows ends the guard with everything else then. But a program that
    // wants to save something can stop it all, after ours has ended: so the
    // guard waits for either.
    let is_over = || {
        while w.is_leaving() {
            w.pause(Duration::from_secs(1));
        }
        w.another_runs()
    };
    if is_over() {
        return;
    }
    if let Some(e) = end.as_ref().filter(|e| is_crash(e.code)) {
        w.note_crash(e);
    }
    let mut back = !w.is_left() || w.restore();
    w.pause(explorer::CALM);
    if back {
        w.settle();
    }
    if starts_again(end) {
        if !is_over() {
            w.start_program();
        }
        // It takes over the note as well.
        return;
    }
    w.give_rest_back();
    if back {
        return;
    }
    // Smooth has the taskbar: its turn first, however long.
    w.wait_for_smooth();
    for _ in 0..explorer::LOOKS {
        if is_over() {
            return;
        }
        back = !w.is_left() || w.restore();
        if back {
            w.pause(explorer::CALM);
            return w.settle();
        }
        w.pause(Duration::from_secs(1));
    }
}

/// This PC.
struct Here;

impl World for Here {
    fn is_leaving(&self) -> bool {
        unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
    }

    fn another_runs(&self) -> bool {
        unsafe {
            let there = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &crate::trial::named(crate::ONLY_ONE));
            there.map(|h| CloseHandle(h)).is_ok()
        }
    }

    fn is_left(&self) -> bool {
        explorer::note_left()
    }

    fn restore(&self) -> bool {
        explorer::restore()
    }

    fn settle(&self) {
        explorer::settle();
    }

    fn wait_for_smooth(&self) {
        while smooth::state() == State::Starts {
            self.pause(Duration::from_secs(1));
        }
        if smooth::state() == State::HasTaskbar {
            smooth::wait_until_gone();
        }
    }

    fn give_rest_back(&self) {
        crate::switcher::touchpad::give_back_now();
    }

    fn note_crash(&self, end: &End) {
        crash::ended(end.code, end.lived);
    }

    fn start_program(&self) {
        let program = this_program();
        let Some(program) = program_to_start(&program) else { return };
        if let Err(e) = start(program, &[AGAIN]) {
            log::debug(&format!("watchdog: the program couldn't be started again: {e}"));
        }
    }

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    const HOUR: Duration = Duration::from_secs(3600);
    /// How a panic ends the program.
    const ABORT: u32 = 0xC000_0409;

    /// A PC that is only pretended. `back_after`: so many tries it takes until
    /// the taskbar is back.
    #[derive(Default)]
    struct Pretend {
        left: Cell<bool>,
        back_after: Cell<u32>,
        /// Windows shuts down, until somebody cancels it after so many seconds.
        leaving: u64,
        another: Cell<bool>,
        /// Another copy is there after so many seconds.
        another_after: Option<u64>,
        waited: Cell<u64>,
        did: RefCell<Vec<&'static str>>,
    }

    impl Pretend {
        fn new(back_after: u32) -> Pretend {
            Pretend { left: true.into(), back_after: back_after.into(), ..Default::default() }
        }

        fn after(self, code: u32, lived: Duration) -> (Vec<&'static str>, bool, u64) {
            after(&self, Some(End { code, lived }));
            (self.did.take(), self.left.get(), self.waited.get())
        }
    }

    impl World for Pretend {
        fn is_leaving(&self) -> bool {
            self.waited.get() < self.leaving
        }

        fn another_runs(&self) -> bool {
            self.another.get() || self.another_after.is_some_and(|s| self.waited.get() >= s)
        }

        fn is_left(&self) -> bool {
            self.left.get()
        }

        fn restore(&self) -> bool {
            self.back_after.set(self.back_after.get().saturating_sub(1));
            if self.back_after.get() == 0 {
                self.did.borrow_mut().push("back");
                self.left.set(false);
            }
            !self.left.get()
        }

        fn settle(&self) {
            assert!(!self.left.get(), "only once it is back");
            self.did.borrow_mut().push("settle");
        }

        fn wait_for_smooth(&self) {}

        fn give_rest_back(&self) {}

        fn note_crash(&self, _: &End) {
            self.did.borrow_mut().push("crash");
        }

        fn start_program(&self) {
            self.did.borrow_mut().push("again");
        }

        fn pause(&self, time: Duration) {
            self.waited.set(self.waited.get() + time.as_secs());
        }
    }

    #[test]
    fn the_taskbar_comes_back_whatever_ended_the_program() {
        // Quit without giving it back, ended in Task Manager, crashed at once.
        assert_eq!(Pretend::new(1).after(0, HOUR), (vec!["back", "settle"], false, 2));
        assert_eq!(Pretend::new(1).after(1, HOUR), (vec!["back", "settle"], false, 2));
        assert_eq!(Pretend::new(1).after(ABORT, Duration::from_secs(5)), (vec!["crash", "back", "settle"], false, 2));
        // Nothing is known of it.
        let p = Pretend::new(1);
        after(&p, None);
        assert_eq!((p.did.take(), p.left.get()), (vec!["back", "settle"], false));
        // Given back already.
        let p = Pretend::new(1);
        p.left.set(false);
        assert_eq!(p.after(0, HOUR).0, ["settle"]);
    }

    #[test]
    fn a_missing_explorer_is_waited_for_but_not_for_ever() {
        let (did, left, waited) = Pretend::new(30).after(1, HOUR);
        assert_eq!((did, left), (vec!["back", "settle"], false));
        assert!((25..60).contains(&waited), "{waited}");
        let (did, left, waited) = Pretend::new(u32::MAX).after(1, HOUR);
        assert_eq!((did.len(), left), (0, true), "the note stays for the next start");
        assert!((600..620).contains(&waited), "{waited}");
        // Started by hand in the meantime: that one sees to it.
        let p = Pretend { another_after: Some(10), ..Pretend::new(100) };
        assert_eq!(p.after(1, HOUR), (vec![], true, 10));
    }

    #[test]
    fn beside_another_copy_nothing_is_done() {
        let p = Pretend { another: true.into(), ..Pretend::new(1) };
        assert_eq!(p.after(ABORT, HOUR), (vec![], true, 0));
    }

    #[test]
    fn a_shutdown_somebody_cancels_leaves_no_desktop_without_a_taskbar() {
        // Nothing happens while Windows shuts down; it would end the guard.
        let p = Pretend { leaving: 40, ..Pretend::new(1) };
        assert_eq!(p.after(1, HOUR), (vec!["back", "settle"], false, 42));
        // The program was opened again after that: it has the taskbar.
        let p = Pretend { leaving: 40, another_after: Some(30), ..Pretend::new(1) };
        assert_eq!(p.after(1, HOUR), (vec![], true, 40));
        // Explorer was ended too, and is waited for as ever.
        let (did, left, waited) = Pretend { leaving: 40, ..Pretend::new(5) }.after(1, HOUR);
        assert_eq!((did, left), (vec!["back", "settle"], false));
        assert!((44..50).contains(&waited), "{waited}");
    }

    #[test]
    fn it_comes_back_after_a_crash_but_not_in_circles() {
        assert_eq!(Pretend::new(1).after(ABORT, HOUR).0, ["crash", "back", "settle", "again"]);
        // Explorer is down as well: the new copy takes the note over.
        assert_eq!(Pretend::new(100).after(ABORT, HOUR), (vec!["crash", "again"], true, 2));
        let p = Pretend { another_after: Some(1), ..Pretend::new(1) };
        assert_eq!(p.after(ABORT, HOUR).0, ["crash", "back", "settle"], "somebody was faster");

        let e = |code, secs| starts_again(Some(End { code, lived: Duration::from_secs(secs) }));
        assert!(e(ABORT, 60) && e(0xC000_0005, 9999) && e(0xC000_001D, 61));
        assert!(!e(ABORT, 59), "it would only crash again");
        assert!(!e(0, 9999) && !e(1, 9999), "quit, or ended by somebody");
        assert!(!e(CTRL_C, 9999) && !e(u32::MAX, 9999) && !starts_again(None));
    }

    #[test]
    fn what_an_update_replaced_is_not_started() {
        assert!(program_to_start(Path::new(r"D:\P\halong.exe")).is_some());
        assert_eq!(program_to_start(Path::new(r"D:\P\halong.old")), None);
        assert_eq!(program_to_start(Path::new("")), None);
    }

    #[test]
    fn both_flags_need_a_pid() {
        let a = |v: &[&str]| job(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&["x.exe", "--watchdog", "42"]), Some(Job::Watch(42)));
        assert_eq!(a(&["x.exe", "--watchdog-start", "42"]), Some(Job::Start(42)));
        for none in [&["x.exe", "--watchdog"][..], &["x.exe", "--settings"], &["x.exe"], &[], &["x.exe", "--watchdog", "-1"], &["x.exe", "--open", "42"]] {
            assert_eq!(a(none), None, "{none:?}");
        }
    }

    #[test]
    fn how_a_program_ended_and_how_long_it_lived_is_seen() {
        let run = |line: &str| {
            let mut child = Command::new("cmd").args(["/d", "/c", line]).creation_flags(CREATE_NO_WINDOW.0).stdout(Stdio::null()).spawn().unwrap();
            // While the handle in `child` is open, the number stays its own.
            let end = wait_for_end(child.id());
            let _ = child.wait();
            end.unwrap()
        };
        // -1073740791 is what a panic ends with.
        let end = run("ping -n 2 127.0.0.1 >nul & exit -1073740791");
        assert_eq!(end.code, ABORT);
        assert!((Duration::from_millis(500)..Duration::from_secs(50)).contains(&end.lived), "{:?}", end.lived);
        assert!(is_crash(end.code) && !starts_again(Some(end)));
        assert_eq!(run("exit 1").code, 1);
        assert_eq!(wait_for_end(0), None, "no such program");
    }

    const PLAY: &str = "NP_TEST_PLAYS_THE_START";

    /// Not a test of its own: started again by the next one, it is the copy that
    /// starts the guard and ends. The guard is a harmless program here.
    #[test]
    fn plays_the_start_in_between() {
        if std::env::var_os(PLAY).is_none() {
            return;
        }
        let ping = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\PING.EXE");
        let guard = start(&ping, &["-n", "60", "127.0.0.1"]).map_or(0, |c| c.id());
        std::process::exit(guard as i32);
    }

    #[test]
    fn the_guard_is_nobodys_child() {
        use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
        // As `start_outside`, with the variable that makes it play.
        let mut between = Command::new(this_program());
        between.args(["--exact", "taskbar::watchdog::tests::plays_the_start_in_between"]).env(PLAY, "1").creation_flags(CREATE_NO_WINDOW.0);
        let mut between = between.stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        let started_it = between.id();
        let pid = between.wait().unwrap().code().unwrap() as u32;
        drop(between);
        let guard = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) }.expect("it lives on");
        let mut parents = std::collections::HashMap::new();
        unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
            let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(all, &mut e);
            while more.is_ok() {
                parents.insert(e.th32ProcessID, e.th32ParentProcessID);
                more = Process32NextW(all, &mut e);
            }
            let _ = (CloseHandle(all), TerminateProcess(guard, 0), WaitForSingleObject(guard, 5000), CloseHandle(guard));
        }
        assert_eq!(parents.get(&pid), Some(&started_it));
        // Task Manager ends what is below a process, step by step.
        let below_us = |mut p: u32| (0..64).any(|_| {
            p = parents.get(&p).copied().unwrap_or(0);
            p == std::process::id()
        });
        assert!(!parents.contains_key(&started_it) && !below_us(pid));
    }

    #[test]
    fn only_a_copy_of_this_program_is_taken_for_the_guard() {
        // We are one, but this is only asked, never dropped: that would end us.
        let me = Watchdog::of(std::process::id()).map(std::mem::ManuallyDrop::new);
        assert!(me.is_some_and(|w| w.is_there()));
        let mut other = Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn().unwrap();
        assert!(Watchdog::of(other.id()).is_none());
        let _ = (other.kill(), other.wait());
        assert!(Watchdog::of(0).is_none());
    }
}
