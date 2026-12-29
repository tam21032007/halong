//! The timer, and the time of focus, which is one too: runs, pauses, ends, and goes on after a restart. There is one for the
//! whole program, with or without the Widgets tab: the tab and Search start it, the closed island shows it. Times are in ms on
//! Windows' uptime clock, which also runs while the PC sleeps; only what is kept in `data\timer.json` has the time of day.
//!
//! While a time of focus runs, messages of others wait in their tab, and Windows' own banners are told to keep quiet too. Only
//! what was switched here is switched back, also after a crash.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::System::SystemInformation::GetTickCount64;

use crate::clipboard::panel::now_unix_ms;
use crate::events::{AppEvent, EventSender};
use crate::notifications::windows_settings::{do_not_disturb, set_do_not_disturb};
use crate::{kept, log};

/// The waiting thread looks at the clock at least this often, so a timer
/// that ran out while the PC slept is noticed soon after it wakes.
const LOOK_MS: u64 = 20_000;
/// One that ran out while the program was away is still said within this time.
const LATE_MS: i64 = 60 * 60_000;
/// How long the end of the program waits for Windows to take its quiet back.
const QUIET_WAIT: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Running { end: u64 },
    Paused { left: u64 },
    /// Ran out, not yet dismissed.
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Timer {
    pub state: State,
    pub total_ms: u64,
    /// A time of focus.
    pub focus: bool,
    /// Counts starts, so an end set before a pause or a stop is ignored.
    pub run: u64,
}

impl Timer {
    pub fn start(self, total_ms: u64, focus: bool, now: u64) -> Timer {
        Timer { state: State::Running { end: now + total_ms }, total_ms, focus, run: self.run + 1 }
    }

    pub fn pause_or_go_on(self, now: u64) -> Timer {
        match self.state {
            State::Running { end } => Timer { state: State::Paused { left: end.saturating_sub(now) }, ..self },
            State::Paused { left } => Timer { state: State::Running { end: now + left }, run: self.run + 1, ..self },
            _ => self,
        }
    }

    pub fn stop(self) -> Timer {
        Timer { state: State::Idle, ..self }
    }

    /// The wait begun as `run` is over: the timer's end, unless it was
    /// paused, stopped or started again since.
    pub fn ended(self, run: u64) -> Option<Timer> {
        (run == self.run && matches!(self.state, State::Running { .. })).then_some(Timer { state: State::Done, ..self })
    }

    /// What is left, while there is a countdown.
    pub fn left(self, now: u64) -> Option<u64> {
        match self.state {
            State::Running { end } => Some(end.saturating_sub(now)),
            State::Paused { left } => Some(left),
            State::Idle | State::Done => None,
        }
    }

    /// How much is left, 1 to 0.
    pub fn fraction(self, now: u64) -> f32 {
        self.left(now).map_or(0.0, |l| l as f32 / self.total_ms.max(1) as f32).clamp(0.0, 1.0)
    }

    pub fn running(self) -> bool {
        matches!(self.state, State::Running { .. })
    }
}

/// What asking for a timer does with the one there is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    /// A time of focus that was paused goes on.
    GoesOn,
    /// A new one begins, in place of one that had this much left (ms).
    Anew { instead_of: Option<u64> },
}

/// `focus`: a time of focus is asked for, not just a timer.
pub fn asked(now: Timer, focus: bool, at: u64) -> Asked {
    match now.left(at) {
        Some(_) if focus && now.focus && !now.running() => Asked::GoesOn,
        left => Asked::Anew { instead_of: left.filter(|l| *l > 0) },
    }
}

/// The one there is.
static NOW: Mutex<Timer> = Mutex::new(Timer { state: State::Idle, total_ms: 0, focus: false, run: 0 });

pub fn current() -> Timer {
    *NOW.lock().unwrap_or_else(|e| e.into_inner())
}

/// Makes another one of it. True when it is another.
fn change(how: impl FnOnce(Timer) -> Option<Timer>) -> Option<Timer> {
    let mut now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    let new = how(*now)?;
    *now = new;
    drop(now);
    keep();
    settle();
    Some(new)
}

pub fn start(total_ms: u64, focus: bool, tx: &EventSender) {
    if let Some(t) = change(|t| (total_ms > 0).then(|| t.start(total_ms, focus, now_ms()))) {
        wait(t, tx.clone());
    }
}

pub fn pause_or_go_on(tx: &EventSender) {
    if let Some(t) = change(|t| Some(t.pause_or_go_on(now_ms()))) {
        wait(t, tx.clone());
    }
}

pub fn stop() {
    change(|t| Some(t.stop()));
}

/// `TimerEnded(run)` has come: the timer that is over now, if that one still ran.
pub fn ended(run: u64) -> Option<Timer> {
    change(|t| t.ended(run))
}

/// Whether a time of focus runs.
pub fn in_focus() -> bool {
    let t = current();
    t.focus && t.running()
}

/// Whether it does, and messages of others keep quiet meanwhile.
pub fn focusing() -> bool {
    in_focus() && WANTED.load(Ordering::Relaxed)
}

/// "24:59", "1:00:00"; a started second counts whole.
pub fn left_text(ms: u64) -> String {
    let s = ms.div_ceil(1000);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// What somebody typed as a length, in any language: "45", "1h30", "20 phút".
pub fn typed(text: &str) -> Option<u64> {
    smooth_core::quickadd::duration(text).and_then(|s| u64::try_from(s).ok()).map(|s| s * 1000)
}

pub fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Sends `TimerEnded` when the running `t` runs out.
fn wait(t: Timer, tx: EventSender) {
    let State::Running { end } = t.state else { return };
    crate::net::spawn("timer", move || {
        loop {
            let left = end.saturating_sub(now_ms());
            if left == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(left.min(LOOK_MS)));
            // Paused, stopped or started again: nobody waits for this one.
            if current().run != t.run || !current().running() {
                return;
            }
        }
        tx.send(AppEvent::TimerEnded(t.run));
    });
}

// --------------------------------------------------------- kept for a restart

/// The timer in `data\timer.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    total_ms: u64,
    /// What was left of it then.
    left_ms: u64,
    /// When that was, in ms since 1970.
    at_unix_ms: i64,
    paused: bool,
    focus: bool,
    /// Windows' Do Not Disturb is on because of us.
    quiet_by_us: bool,
}

impl Kept {
    fn of(t: Timer, now: u64, unix: i64, quiet_by_us: bool) -> Kept {
        let left = t.left(now);
        Kept { total_ms: if left.is_some() { t.total_ms } else { 0 }, left_ms: left.unwrap_or(0), at_unix_ms: unix, paused: matches!(t.state, State::Paused { .. }), focus: t.focus, quiet_by_us }
    }

    /// What became of it: still going, or over. Nothing when there was none, or it was over long ago.
    fn timer(&self, now: u64, unix: i64) -> Option<Timer> {
        let of = |state| Some(Timer { state, total_ms: self.total_ms, focus: self.focus, run: 1 });
        // A clock that was set back takes nothing away.
        let gone = if self.paused { 0 } else { (unix - self.at_unix_ms).max(0) };
        let left = i64::try_from(self.left_ms).ok()? - gone;
        match left {
            _ if self.total_ms == 0 || self.left_ms > self.total_ms => None,
            left if left <= -LATE_MS => None,
            left if self.paused => of(State::Paused { left: left.max(0) as u64 }),
            left => of(State::Running { end: now + left.max(0) as u64 }),
        }
    }

    fn is_nothing(&self) -> bool {
        self.total_ms == 0 && !self.quiet_by_us
    }
}

/// Never the one of the program that is installed beside a test.
fn file() -> Option<PathBuf> {
    (!cfg!(test)).then(|| crate::config::data_dir().join("timer.json"))
}

/// Writes down what there is now, or takes the file away.
fn keep() {
    let Some(file) = file() else { return };
    // The one that comes last has the newest to write.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let now = Kept::of(current(), now_ms(), now_unix_ms(), OURS.load(Ordering::Relaxed));
    let done = if now.is_nothing() {
        std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
    } else {
        kept::save(&file, &now)
    };
    if let Err(e) = done {
        log::debug(&format!("keeping the timer failed: {e}"));
    }
}

/// The program has started: the timer of before goes on. Only the first call does anything.
pub fn load(tx: &EventSender) {
    static LOADED: AtomicBool = AtomicBool::new(false);
    let Some(file) = file().filter(|_| !LOADED.swap(true, Ordering::Relaxed)) else { return };
    let was: Kept = kept::load(&file);
    if was.is_nothing() {
        return;
    }
    OURS.store(was.quiet_by_us, Ordering::Relaxed);
    let t = change(|t| was.timer(now_ms(), now_unix_ms()).map(|k| Timer { run: t.run + 1, ..k }));
    match t {
        // One that ran out meanwhile ends at once.
        Some(t) => wait(t, tx.clone()),
        None => {
            keep();
            settle();
        }
    }
}

// --------------------------------------------------- Windows' Do Not Disturb

/// Whether a time of focus is to be a quiet one (`[widgets] focus_quiet`).
static WANTED: AtomicBool = AtomicBool::new(true);
/// Whether Do Not Disturb is on because of us.
static OURS: AtomicBool = AtomicBool::new(false);

/// The setting.
pub fn set_quiet(on: bool) {
    if WANTED.swap(on, Ordering::Relaxed) != on {
        settle();
    }
}

/// What to do with Do Not Disturb: `Some(on)` to switch it, and whether it is ours afterwards. One that somebody has switched on
/// is theirs, and one they switch off during a time of focus stays off.
fn quiet_step(want: bool, ours: bool, on: bool) -> (Option<bool>, bool) {
    match (want, ours) {
        (true, false) if !on => (Some(true), true),
        (false, true) => (on.then_some(false), false),
        (_, ours) => (None, ours),
    }
}

/// Makes Windows as quiet as it should be now, away from the UI thread: the call goes to another process.
fn settle() {
    // A copy for trying things changes nothing there is only one of.
    if cfg!(test) || crate::trial::on() || focusing() == OURS.load(Ordering::Relaxed) {
        return;
    }
    crate::net::spawn("focus", || settle_as(focusing));
}

fn settle_as(want: impl Fn() -> bool) {
    // One after the other: it may have been started and stopped again by now.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (to, ours) = quiet_step(want(), OURS.load(Ordering::Relaxed), do_not_disturb());
    if let Some(on) = to
        && let Err(e) = set_do_not_disturb(on)
    {
        log::debug(&format!("Do Not Disturb for focus: {e}"));
        return;
    }
    if OURS.swap(ours, Ordering::Relaxed) != ours {
        keep();
    }
}

/// The next copy of the program has started already.
static HANDED_OVER: AtomicBool = AtomicBool::new(false);

/// The program starts anew: the next copy finds the timer in the file, and that
/// the quiet is ours. Were it ended here, that one might have read this before.
pub fn hand_over() {
    HANDED_OVER.store(true, Ordering::Relaxed);
}

/// The program ends: without it nobody would switch Windows' banners on again.
pub fn leave() {
    if cfg!(test) || !OURS.load(Ordering::Relaxed) || HANDED_OVER.load(Ordering::Relaxed) {
        return;
    }
    let (done, wait) = channel();
    crate::net::spawn("focus", move || {
        settle_as(|| false);
        let _ = done.send(());
    });
    // Should Windows not answer: the file still says so, and the next start does it.
    let _ = wait.recv_timeout(QUIET_WAIT);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60_000;

    #[test]
    fn pausing_keeps_what_is_left() {
        let t = Timer::default().start(5 * MIN, false, 1_000);
        assert_eq!(t.left(61_000), Some(240_000));
        let p = t.pause_or_go_on(61_000);
        assert_eq!(p.left(900_000), Some(240_000));
        let on = p.pause_or_go_on(900_000);
        assert_eq!((on.left(900_000), on.left(1_020_000)), (Some(240_000), Some(120_000)));
        assert!((on.fraction(900_000) - 0.8).abs() < 0.001);
    }

    #[test]
    fn only_the_current_runs_end_counts() {
        let t = Timer::default().start(5 * MIN, false, 0);
        assert_eq!(t.ended(t.run).map(|t| t.state), Some(State::Done));
        assert_eq!(t.pause_or_go_on(10).ended(t.run), None);
        let resumed = t.pause_or_go_on(10).pause_or_go_on(20);
        assert_eq!(resumed.ended(t.run), None);
        assert_eq!(t.stop().ended(t.run), None);
        assert_eq!(t.start(15 * MIN, true, 50).ended(t.run), None);
    }

    #[test]
    fn a_paused_focus_goes_on_and_a_timer_that_is_replaced_is_known() {
        let oven = Timer::default().start(45 * MIN, false, 0);
        assert_eq!(asked(oven, true, 5 * MIN), Asked::Anew { instead_of: Some(40 * MIN) });
        assert_eq!(asked(oven, false, 5 * MIN), Asked::Anew { instead_of: Some(40 * MIN) }, "nor does another one go unsaid");
        let focus = Timer::default().start(25 * MIN, true, 0).pause_or_go_on(5 * MIN);
        assert_eq!(asked(focus, true, 9 * MIN), Asked::GoesOn);
        assert_eq!(asked(focus, false, 9 * MIN), Asked::Anew { instead_of: Some(20 * MIN) });
        for over in [Timer::default(), oven.stop(), oven.ended(oven.run).unwrap()] {
            assert_eq!(asked(over, true, MIN), Asked::Anew { instead_of: None });
        }
    }

    #[test]
    fn the_countdown_reads_like_a_clock() {
        assert_eq!(left_text(25 * 60_000), "25:00");
        assert_eq!(left_text(59_001), "1:00");
        assert_eq!(left_text(9_000), "0:09");
        assert_eq!(left_text(60 * 60_000), "1:00:00");
        assert_eq!(left_text(0), "0:00");
    }

    #[test]
    fn any_length_can_be_typed() {
        for (text, minutes) in [("45", 45), ("1h30", 90), ("20 phút", 20), ("20 phut", 20), ("1 tiếng rưỡi", 90), ("nửa tiếng", 30), ("2 Stunden", 120), ("10分", 10)] {
            assert_eq!(typed(text), Some(minutes * MIN), "{text}");
        }
        assert_eq!(typed("90s"), Some(90_000));
        assert_eq!([typed(""), typed("soon"), typed("0"), typed("99h")], [None; 4]);
    }

    #[test]
    fn a_timer_goes_on_after_a_restart() {
        let t = Timer { run: 7, ..Timer::default() }.start(10 * MIN, true, 0);
        // Written down after eight minutes; the PC's uptime begins anew.
        let kept = Kept::of(t, 8 * MIN, 1_000_000, true);
        assert_eq!((kept.total_ms, kept.left_ms, kept.focus, kept.quiet_by_us), (10 * MIN, 2 * MIN, true, true));
        let after = |ms: i64| kept.timer(500, 1_000_000 + ms).map(|t| (t.state, t.focus));
        assert_eq!(after(30_000), Some((State::Running { end: 500 + 90_000 }, true)));
        assert_eq!(after(-5_000), Some((State::Running { end: 500 + 120_000 }, true)), "the clock was set back");
        // It ran out while the program was away: said at once, but not hours later.
        assert_eq!(after(10 * 60_000), Some((State::Running { end: 500 }, true)));
        assert_eq!(after(3 * 60 * 60_000), None);
        let paused = Kept::of(t.pause_or_go_on(MIN), 5 * MIN, 0, false);
        assert_eq!(paused.timer(0, i64::MAX / 2).map(|t| t.state), Some(State::Paused { left: 9 * MIN }));
    }

    #[test]
    fn nothing_is_kept_of_a_timer_that_is_over() {
        for t in [Timer::default(), Timer::default().start(MIN, false, 0).stop(), Timer::default().start(MIN, false, 0).ended(1).unwrap()] {
            assert!(Kept::of(t, 0, 0, false).is_nothing(), "{t:?}");
            // But what has to be put back is.
            assert!(!Kept::of(t, 0, 0, true).is_nothing());
            assert_eq!(Kept::of(t, 0, 0, true).timer(0, 0), None);
        }
        assert_eq!(Kept::default().timer(0, 0), None);
        assert_eq!(Kept { total_ms: 5, left_ms: 900, ..Kept::default() }.timer(0, 0), None, "more left than there was");
    }

    #[test]
    fn only_a_quiet_of_our_own_is_ended() {
        // Focus begins: quiet, unless it was before.
        assert_eq!(quiet_step(true, false, false), (Some(true), true));
        assert_eq!(quiet_step(true, false, true), (None, false));
        // It is over (or paused, or the program ends).
        assert_eq!(quiet_step(false, true, true), (Some(false), false));
        assert_eq!(quiet_step(false, false, true), (None, false));
        // Somebody has switched it off meanwhile: it stays off.
        assert_eq!(quiet_step(true, true, false), (None, true));
        assert_eq!(quiet_step(false, true, false), (None, false));
    }
}
