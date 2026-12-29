//! What is left of the AI plans, for the AI tab, the dock and the warnings:
//! one reader for all of them (`ai::read`), on one thread that sleeps.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! It reads once at the start, then each minute while somebody can see the
//! numbers (the dock shows them, or the AI tab is open), and otherwise not at
//! all. A warning comes only from what is read anyway.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use smooth_core::config::{Ai, Seat};
use smooth_core::usage::{self, Plan, Turn, Window};

use super::own;
use super::read::{Found, Places, Reader, in_order};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::net;

const EVERY: Duration = Duration::from_secs(60);
const DAY: i64 = 86_400;
/// Numbers older than this show their age, and say nothing about the pace.
pub const FRESH: i64 = 1800;

/// What is asked of the AI tab's part for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LimitsAction {
    /// The dock's were clicked: shows them, or says why there are none.
    Open,
    Settings,
    /// Goes to this agent's thread in T3 Code.
    Agent(String),
}

struct State {
    cfg: Option<Ai>,
    on_dock: bool,
    looking: bool,
    plans: Vec<Plan>,
    found: Found,
    /// Wakes the thread. Without it, it ends.
    wake: Option<Sender<()>>,
}

static STATE: Mutex<State> = Mutex::new(State {
    cfg: None,
    on_dock: false,
    looking: false,
    plans: Vec::new(),
    found: Found { codex_since: None, t3: None, own: std::collections::BTreeMap::new() },
    wake: None,
});

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// The plans as last read, the most important first. `AppEvent::LimitsChanged`
/// says when they are others.
pub fn plans() -> Vec<Plan> {
    #[cfg(test)]
    if let Some(made_up) = PRETEND.with_borrow(Clone::clone) {
        return made_up;
    }
    state().plans.clone()
}

/// What the last reading came upon.
pub fn found() -> Found {
    state().found.clone()
}

/// Somebody looks at them now: reads again soon.
pub fn look_now() {
    if let Some(w) = &state().wake {
        let _ = w.send(());
    }
}

/// The AI tab is open, or closed again.
pub fn looking(on: bool) {
    let mut s = state();
    if std::mem::replace(&mut s.looking, on) != on && let Some(w) = &s.wake {
        let _ = w.send(());
    }
}

/// The settings are these now. The thread starts with the first source.
pub fn sync(cfg: &Ai, on_dock: bool, tx: &EventSender) {
    let mut s = state();
    if s.cfg.as_ref() == Some(cfg) && s.on_dock == on_dock {
        return;
    }
    (s.cfg, s.on_dock) = (Some(cfg.clone()), on_dock);
    if let Some(w) = &s.wake {
        let _ = w.send(());
    } else if wants_any(cfg) {
        let (wake, woken) = mpsc::channel();
        s.wake = Some(wake);
        let tx = tx.clone();
        net::spawn("limits", move || run(&tx, &woken));
    }
}

/// Ends the thread, before the app ends.
pub fn stop() {
    state().wake = None;
}

fn wants_any(cfg: &Ai) -> bool {
    cfg.claude || cfg.codex || cfg.t3 || !cfg.sources.is_empty() || own::any()
}

/// How long to sleep; `None`: until somebody asks.
fn sleep_for(seen: bool, wants: bool) -> Option<Duration> {
    (seen && wants).then_some(EVERY)
}

fn run(tx: &EventSender, woken: &Receiver<()>) {
    let mut reader = Reader::new(Places::of_this_pc());
    let mut told = Told::default();
    let mut shown = None;
    loop {
        let Some(cfg) = state().cfg.clone() else { return };
        let (local, found) = reader.read(&cfg, now());
        // What is on this PC doesn't wait for a page that is slow to answer.
        publish(&cfg, local.iter().cloned().chain(own::plans()).collect(), &found, &mut told, &mut shown, tx);
        if own::ask() {
            publish(&cfg, local.into_iter().chain(own::plans()).collect(), &found, &mut told, &mut shown, tx);
        }
        let wait = {
            let s = state();
            sleep_for(s.on_dock || s.looking, wants_any(&cfg))
        };
        let next = match wait {
            Some(t) => woken.recv_timeout(t),
            None => woken.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if next == Err(RecvTimeoutError::Disconnected) {
            return;
        }
        // Asked several times is asked once.
        while woken.try_recv().is_ok() {}
    }
}

/// Keeps what was read, and tells the UI if it looks different.
fn publish(cfg: &Ai, all: Vec<Plan>, found: &Found, told: &mut Told, shown: &mut Option<(Vec<Plan>, Found)>, tx: &EventSender) {
    let (plans, now) = (in_order(all), now());
    let news = told.news(cfg, &plans, found.codex_since, now);
    let look = (as_seen(&plans, now), found.clone());
    let same = shown.as_ref() == Some(&look);
    {
        let mut s = state();
        s.plans = plans;
        s.found = found.clone();
    }
    if !same {
        *shown = Some(look);
        tx.send(AppEvent::LimitsChanged);
    }
    for (name, w, turn) in news {
        tx.send(AppEvent::LimitNews { name, window: window_name(&w), back: turn == Turn::Fresh, left: 100.0 - w.used });
    }
}

/// The plans as they look at `now`, whenever they were written: a limit that
/// has started over looks different, though nothing was written.
fn as_seen(plans: &[Plan], now: i64) -> Vec<Plan> {
    plans.iter().map(|p| Plan { seen: 0, windows: p.windows.iter().map(|w| w.current(now)).collect(), ..p.clone() }).collect()
}

/// How far each limit was used at the last reading, to tell what has turned.
#[derive(Default)]
struct Told {
    used: HashMap<(String, String, i64), f32>,
    codex_since: Option<i64>,
}

impl Told {
    /// What is worth telling since the last reading: never at the first one.
    fn news(&mut self, cfg: &Ai, plans: &[Plan], codex_since: Option<i64>, now: i64) -> Vec<(String, Window, Turn)> {
        if self.codex_since != codex_since {
            // A new account's lower usage is not a reset of the one before.
            self.codex_since = codex_since;
            self.used.retain(|(id, _, _), _| id != "codex");
        }
        let mut out = Vec::new();
        for (p, seat) in plans.iter().zip(usage::seats(cfg, plans)) {
            for w in p.windows.iter().map(|w| w.current(now)) {
                let was = self.used.insert((p.id.clone(), w.label.clone(), w.length), w.used);
                if let Some(turn) = was.and_then(|was| usage::turn(was, w.used)).filter(|_| cfg.warn && seat != Seat::Hidden) {
                    out.push((p.name.clone(), w, turn));
                }
            }
        }
        out
    }
}

/// The accounts for the AI tab: all but the hidden ones.
pub fn in_tab(cfg: &Ai, plans: Vec<Plan>) -> Vec<Plan> {
    let seats = usage::seats(cfg, &plans);
    plans.into_iter().zip(seats).filter(|(_, s)| *s != Seat::Hidden).map(|(p, _)| p).collect()
}

/// What a limit is on, in words.
pub fn window_name(w: &Window) -> String {
    match w.length / DAY {
        _ if !w.label.is_empty() => w.label.clone(),
        _ if w.length == 0 => tr("Limit").into(),
        0 | 1 => tr("Session").into(),
        2..=10 => tr("Week").into(),
        _ => tr("Month").into(),
    }
}

/// "4 d 3 h", "2 h 13 min", "8 min"; to the minute, and never none.
pub fn span(secs: i64) -> String {
    let m = ((secs.max(0) + 30) / 60).max(1);
    match (m / 1440, m / 60 % 24, m % 60) {
        (0, 0, m) => trf("{} min", &[&m]),
        (0, h, 0) => trf("{} h", &[&h]),
        (0, h, m) => trf("{} h {} min", &[&h, &m]),
        (d, 0, _) => trf("{} d", &[&d]),
        (d, h, _) => trf("{} d {} h", &[&d, &h]),
    }
}

/// How old numbers are, in one unit.
pub fn age(secs: i64) -> String {
    let m = secs.max(0) / 60;
    let one = match (m / 1440, m / 60) {
        (0, 0) => trf("{} min", &[&m]),
        (0, h) => trf("{} h", &[&h]),
        (d, _) => trf("{} d", &[&d]),
    };
    trf("{} ago", &[&one])
}

/// "58% left" or "42% used", as the settings want it, for a limit of which
/// `used` per cent are gone.
pub fn percent(cfg: &Ai, used: f32) -> String {
    let n = (cfg.shown(used / 100.0).clamp(0.0, 1.0) * 100.0).round() as u32;
    match cfg.count {
        smooth_core::config::Count::Left => trf("{}% left", &[&n]),
        smooth_core::config::Count::Used => trf("{}% used", &[&n]),
    }
}

#[cfg(test)]
thread_local! {
    static PRETEND: std::cell::RefCell<Option<Vec<Plan>>> = const { std::cell::RefCell::new(None) };
}

/// Plans as if they had been read, for this test only.
#[cfg(test)]
pub fn pretend(plans: Vec<Plan>) {
    PRETEND.set(Some(plans));
}

#[cfg(test)]
pub mod samples {
    use super::*;

    fn window(used: f32, left: i64, length: i64) -> Window {
        Window { label: String::new(), used, resets_at: if left == 0 { 0 } else { now() + left }, length }
    }

    fn plan(id: &str, name: &str, maker: &str, windows: Vec<Window>) -> Plan {
        Plan { id: id.into(), name: name.into(), maker: maker.into(), windows, seen: now() - 60, spare: 0 }
    }

    pub fn claude() -> Plan {
        plan("claude", "Claude", "Claude", vec![window(42.0, 2 * 3600 + 13 * 60, 5 * 3600), window(28.0, 4 * DAY + 3 * 3600, 7 * DAY)])
    }

    /// Nearly used up before it starts over.
    pub fn codex() -> Plan {
        plan("codex", "Codex", "Codex", vec![window(86.0, 3 * 3600, 5 * 3600), window(61.0, 2 * DAY + 5 * 3600, 7 * DAY)])
    }

    /// Of T3 Code: a name of its own, a named limit, and numbers from yesterday.
    pub fn cursor() -> Plan {
        let mut p = plan("cursor_work", "Work", "Cursor", vec![window(97.0, 16 * DAY, 31 * DAY), Window { label: "Other models".into(), ..window(20.0, 0, 31 * DAY) }]);
        (p.seen, p.spare) = (now() - 26 * 3600, 2);
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3600;

    fn plan(id: &str, used: f32, resets_at: i64) -> Plan {
        Plan { id: id.into(), name: id.to_uppercase(), maker: id.into(), windows: vec![Window { label: String::new(), used, resets_at, length: 5 * HOUR }], ..Default::default() }
    }

    fn turns(news: &[(String, Window, Turn)]) -> Vec<(&str, Turn)> {
        news.iter().map(|(n, _, t)| (n.as_str(), *t)).collect()
    }

    #[test]
    fn a_limit_is_told_of_once_and_never_at_the_first_reading() {
        let (cfg, mut told) = (Ai::default(), Told::default());
        assert!(told.news(&cfg, &[plan("a", 95.0, 1000)], None, 0).is_empty(), "it was so before");
        assert!(told.news(&cfg, &[plan("a", 97.0, 1000)], None, 10).is_empty());
        // Its time is over, and nobody wrote anything.
        assert_eq!(turns(&told.news(&cfg, &[plan("a", 97.0, 1000)], None, 1000)), [("A", Turn::Fresh)]);
        assert!(told.news(&cfg, &[plan("a", 5.0, 9000)], None, 1100).is_empty());
        assert_eq!(turns(&told.news(&cfg, &[plan("a", 91.0, 9000)], None, 1200)), [("A", Turn::NearlyOut)]);
    }

    #[test]
    fn who_wants_no_warnings_or_hides_an_account_hears_nothing() {
        let quiet = Ai { warn: false, ..Ai::default() };
        let hidden = Ai { accounts: [("a".to_string(), Seat::Hidden)].into(), ..Ai::default() };
        for cfg in [quiet, hidden] {
            let mut told = Told::default();
            told.news(&cfg, &[plan("a", 10.0, 1000)], None, 0);
            assert!(told.news(&cfg, &[plan("a", 95.0, 1000)], None, 10).is_empty());
            // Asked for later, it is not told late.
            assert!(told.news(&Ai::default(), &[plan("a", 96.0, 1000)], None, 20).is_empty());
        }
    }

    #[test]
    fn another_codex_account_is_not_a_limit_that_is_back() {
        let (cfg, mut told) = (Ai::default(), Told::default());
        told.news(&cfg, &[plan("codex", 99.0, 1000), plan("claude", 99.0, 1000)], Some(1), 0);
        let news = told.news(&cfg, &[plan("codex", 3.0, 2000), plan("claude", 3.0, 2000)], Some(2), 10);
        assert_eq!(turns(&news), [("CLAUDE", Turn::Fresh)]);
    }

    #[test]
    fn only_what_can_be_seen_is_read_again_by_itself() {
        assert_eq!(sleep_for(true, true), Some(EVERY));
        assert_eq!((sleep_for(false, true), sleep_for(true, false)), (None, None));
    }

    #[test]
    fn numbers_written_again_look_the_same_until_a_limit_starts_over() {
        let first = [plan("a", 40.0, 1000)];
        let again = [Plan { seen: 77, ..plan("a", 40.0, 1000) }];
        assert_eq!(as_seen(&first, 10), as_seen(&again, 20));
        assert_ne!(as_seen(&first, 10), as_seen(&first, 1000));
    }

    #[test]
    fn times_are_said_with_two_units_at_most() {
        let said = [(-5, "1 min"), (40, "1 min"), (125, "2 min"), (HOUR, "1 h"), (HOUR * 2 + 780, "2 h 13 min"), (DAY, "1 d"), (4 * DAY + 3 * HOUR + 700, "4 d 3 h")];
        for (secs, words) in said {
            assert_eq!(span(secs), words);
        }
        assert_eq!((age(2400), age(5 * HOUR + 3000), age(3 * DAY)), ("40 min ago".into(), "5 h ago".into(), "3 d ago".into()));
    }

    #[test]
    fn a_limit_is_named_by_how_long_it_runs() {
        let name = |label: &str, length| window_name(&Window { label: label.into(), used: 0.0, resets_at: 0, length });
        assert_eq!([name("", 5 * HOUR), name("", 7 * DAY), name("", 31 * DAY), name("", 0), name("Tokens", DAY)], ["Session", "Week", "Month", "Limit", "Tokens"]);
    }

    #[test]
    fn hidden_accounts_are_not_in_the_tab() {
        let cfg = Ai { accounts: [("a".to_string(), Seat::Hidden), ("b".to_string(), Seat::Panel)].into(), ..Ai::default() };
        let names: Vec<String> = in_tab(&cfg, vec![plan("a", 1.0, 0), plan("b", 1.0, 0), plan("c", 1.0, 0)]).into_iter().map(|p| p.id).collect();
        assert_eq!(names, ["b", "c"]);
    }

    #[test]
    fn the_share_is_what_is_left_or_what_is_used() {
        assert_eq!(percent(&Ai::default(), 42.4), "58% left");
        assert_eq!(percent(&Ai { count: smooth_core::config::Count::Used, ..Ai::default() }, 142.0), "100% used");
    }
}
