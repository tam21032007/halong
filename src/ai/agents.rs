//! What the agents in T3 Code are doing: one that asks something, stopped by an
//! error, or is done, from the database T3 Code keeps on this PC. It is only
//! read, and of a conversation nothing but its title.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Off at first (`[popups] agents`), because T3 Code tells nobody: while it is
//! on, a thread looks every two seconds whether the database was written to,
//! which costs next to nothing, and reads it only then.

use std::ffi::CStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime};

use smooth_core::agents::{self as rules, Agent, Phase, Row};
use smooth_core::config::Agents;

use super::limits::LimitsAction;
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::net;
use crate::panels::StripIndicator;
use crate::sqlite::Db;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

/// How often it is looked at, and how often while there is no such database.
const EVERY: Duration = Duration::from_secs(2);
const WITHOUT: Duration = Duration::from_secs(60);
/// A database that can't be read (T3 Code is writing, or it is of a version
/// this doesn't know) is tried this often before the next change of it.
const TRIES: u32 = 3;
/// Threads nobody has touched for longer don't count (days).
const RECENT: i64 = 2;

pub const GLYPH: char = '\u{E99A}';
const NAME: &str = "T3 Code";

// ------------------------------------------------------------- its database

/// The folder of T3 Code.
fn root() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("T3CODE_HOME").or_else(|| Some(var("USERPROFILE")?.join(".t3")))
}

fn database(root: &Path) -> PathBuf {
    root.join(r"userdata\statev2.sqlite")
}

type Stamp = (u64, SystemTime);

/// Another whenever something was written. `None`: T3 Code wasn't used here.
fn stamp(root: &Path) -> Option<Stamp> {
    let db = database(root);
    // New entries go to a second file first, which is not there while the
    // program is closed. The time in the folder lags behind: only an open file
    // tells the real one.
    let m = File::open(db.with_extension("sqlite-wal")).or_else(|_| File::open(&db)).ok()?.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

/// Only what has moved in the last days.
const THREADS: &CStr = c"
SELECT t.thread_id, t.title,
  (SELECT p.title FROM projection_projects p WHERE p.project_id = t.project_id),
  CASE json_extract(t.payload_json, '$.lineage.relationshipToParent')
    WHEN 'subagent' THEN json_extract(t.payload_json, '$.lineage.parentThreadId') END,
  r.run_id, r.status,
  EXISTS (SELECT 1 FROM orchestration_v2_projection_runs q WHERE q.thread_id = t.thread_id AND q.status = 'queued'),
  (SELECT q.kind FROM orchestration_v2_projection_runtime_requests q
    WHERE q.thread_id = t.thread_id AND q.status = 'pending' ORDER BY q.created_at DESC LIMIT 1),
  (SELECT json_extract(p.payload_json, '$.pendingBackgroundTasks') FROM orchestration_v2_projection_provider_threads p
    WHERE p.provider_thread_id = t.active_provider_thread_id)
FROM orchestration_v2_projection_threads t
LEFT JOIN orchestration_v2_projection_runs r ON r.run_id = (
  SELECT l.run_id FROM orchestration_v2_projection_runs l
  WHERE l.thread_id = t.thread_id AND l.status <> 'queued' ORDER BY l.ordinal DESC LIMIT 1)
WHERE t.updated_at > strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-' || ?1 || ' days')
  AND t.archived_at IS NULL AND t.deleted_at IS NULL";

/// `None` when there is no such database, or one of a version this does not
/// understand.
fn read(root: &Path) -> Option<Vec<Agent>> {
    let rows = Db::open(&database(root))?.rows(THREADS, RECENT)?;
    let row = |v: Vec<String>| {
        let [id, title, project, parent, run, status, queued, request, background] = <[String; 9]>::try_from(v).ok()?;
        Some(Row { id, title, project, parent, run, status, queued: queued == "1", request, background })
    };
    Some(rules::agents(&rows.into_iter().map(row).collect::<Option<Vec<Row>>>()?))
}

/// The address that shows a thread in T3 Code; empty without one.
pub fn link(thread: &str) -> String {
    root().and_then(|r| link_in(&r, thread)).unwrap_or_default()
}

fn link_in(root: &Path, thread: &str) -> Option<String> {
    let env = std::fs::read_to_string(root.join(r"userdata\environment-id")).ok()?;
    let env = env.trim();
    (!env.is_empty() && !thread.is_empty()).then(|| format!("t3code://threads/{}/{}", net::url_encode(env), net::url_encode(thread)))
}

// ------------------------------------------------------------- the thread

struct State {
    by: Agents,
    /// Wakes the thread. Without it, it ends.
    wake: Option<Sender<()>>,
    /// Which thread has the say: one that was sent away may still be reading.
    turn: u64,
}

static STATE: Mutex<State> = Mutex::new(State { by: Agents::Off, wake: None, turn: 0 });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The setting is this now.
pub fn sync(by: Agents, tx: &EventSender) {
    let mut s = state();
    if std::mem::replace(&mut s.by, by) == by {
        return;
    }
    if by == Agents::Off {
        s.wake = None;
        s.turn += 1;
        tx.send(AppEvent::Agents(Vec::new()));
    } else if let Some(w) = &s.wake {
        let _ = w.send(());
    } else if let Some(root) = root() {
        let (wake, woken) = mpsc::channel();
        s.wake = Some(wake);
        s.turn += 1;
        let (tx, turn) = (tx.clone(), s.turn);
        net::spawn("agents", move || run(&root, turn, &tx, &woken));
    }
}

/// Ends the thread, before the app ends.
pub fn stop() {
    let mut s = state();
    s.wake = None;
    s.turn += 1;
}

fn run(root: &Path, turn: u64, tx: &EventSender, woken: &Receiver<()>) {
    let mut w = Watch::default();
    loop {
        let now = stamp(root);
        if w.wants(now)
            && let Some(agents) = w.took(now.and_then(|_| read(root)))
        {
            // Asked now: it may have been switched off while this was reading.
            let (by, here) = {
                let s = state();
                (s.by, s.turn == turn)
            };
            if !here {
                return;
            }
            let news = w.news(&agents, by).cloned();
            if w.known.as_ref() != Some(&agents) {
                tx.send(AppEvent::Agents(agents.clone()));
            }
            w.known = Some(agents);
            // Whoever is looking at T3 Code sees it there.
            if let Some(a) = news.filter(|_| !in_front()) {
                let (title, detail) = said(&a);
                tx.send(AppEvent::AgentNews { title, detail, thread: a.id, waits: a.phase.waits() });
            }
        }
        match woken.recv_timeout(if now.is_some() { EVERY } else { WITHOUT }) {
            Err(RecvTimeoutError::Disconnected) => return,
            Ok(()) | Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// What is known of the database so far.
#[derive(Default)]
struct Watch {
    /// How it was when it was last read.
    at: Option<Stamp>,
    /// How often that failed since.
    failed: u32,
    known: Option<Vec<Agent>>,
}

impl Watch {
    /// Whether it is to be read, being like this now.
    fn wants(&mut self, now: Option<Stamp>) -> bool {
        if self.at != now {
            (self.at, self.failed) = (now, 0);
            return now.is_some();
        }
        now.is_some() && self.failed > 0 && self.failed < TRIES
    }

    /// It was read, or couldn't be. What was known stays then, or the next
    /// reading would take everything for news.
    fn took(&mut self, agents: Option<Vec<Agent>>) -> Option<Vec<Agent>> {
        self.failed = if agents.is_some() { 0 } else { self.failed + 1 };
        agents
    }

    /// What matters most of what is new, if the person wants to hear of it.
    /// Nothing at the first look.
    fn news<'a>(&self, now: &'a [Agent], by: Agents) -> Option<&'a Agent> {
        let all = rules::news(self.known.as_ref()?, now);
        all.into_iter().filter(|a| a.phase.wanted(by)).max_by_key(|a| (a.phase.waits(), a.phase == Phase::Failed))
    }
}

/// Whether T3 Code is the program in front.
fn in_front() -> bool {
    use crate::taskbar::winwatch::{foreground, program_of};
    foreground().and_then(program_of).is_some_and(|p| is_t3(&p))
}

pub fn is_t3(program: &str) -> bool {
    program.rsplit(['\\', '/']).next().is_some_and(|n| n.starts_with(NAME))
}

/// What it is doing, in words.
fn doing(p: Phase) -> &'static str {
    match p {
        Phase::Question => tr("Waiting for your answer"),
        Phase::Approval => tr("Waiting for your permission"),
        Phase::Failed => tr("Stopped by an error"),
        Phase::Done => tr("Finished"),
        Phase::Working | Phase::Idle => tr("At work"),
    }
}

fn name_of(a: &Agent) -> &str {
    if a.title.is_empty() { NAME } else { &a.title }
}

/// The popup's two lines.
fn said(a: &Agent) -> (String, String) {
    let project = a.project.trim();
    let detail = if project.is_empty() { doing(a.phase).to_string() } else { format!("{} \u{B7} {project}", doing(a.phase)) };
    (name_of(a).to_string(), detail)
}

// ------------------------------------------------------------- in the AI tab

const ROW: f32 = 34.0;
const GAP: f32 = 4.0;
/// More would leave no room for the assistants.
const MOST: usize = 3;
const GLYPH_GO: char = '\u{E76C}';
/// One that waits, on the closed island.
const WAITS: Rgba = Rgba(0xFF, 0x9F, 0x0A, 0xFF);

/// Those worth a line in the tab: what waits comes first, then what failed and
/// what is at work. What is done isn't there to be done any more.
pub fn for_tab(all: &[Agent]) -> Vec<Agent> {
    let rank = |p: Phase| match p {
        Phase::Question | Phase::Approval => Some(0),
        Phase::Failed => Some(1),
        Phase::Working => Some(2),
        Phase::Done | Phase::Idle => None,
    };
    let mut some: Vec<(u8, &Agent)> = all.iter().filter_map(|a| Some((rank(a.phase)?, a))).collect();
    some.sort_by_key(|(r, _)| *r);
    some.into_iter().take(MOST).map(|(_, a)| a.clone()).collect()
}

/// The sign on the closed island, while one waits.
pub fn sign(all: &[Agent]) -> Option<StripIndicator> {
    all.iter().any(|a| a.phase.waits()).then_some(StripIndicator { glyph: GLYPH, color: WAITS, badge: None })
}

/// How tall their lines are together.
pub fn height(some: &[Agent]) -> f32 {
    (some.len() as f32 * (ROW + GAP) - GAP).max(0.0)
}

fn dot(theme: &Theme, p: Phase) -> Rgba {
    match p {
        Phase::Failed => theme.bad(),
        p if p.waits() => theme.warn(),
        _ => theme.accent,
    }
}

/// Draws them from the top of `area` down; a click goes to the thread.
pub fn draw(p: &mut Painter, area: RectF, some: &[Agent], hits: &mut Vec<HitRegion>) {
    let theme = p.theme.clone();
    for (i, a) in some.iter().enumerate() {
        let r = RectF { y: area.y + i as f32 * (ROW + GAP), h: ROW, ..area };
        p.round_rect(r, crate::ui::parts::ROW, theme.card());
        p.circle(r.x + 16.0, r.y + ROW / 2.0, 4.0, dot(&theme, a.phase));
        let go = RectF { x: r.x + r.w - 26.0, w: 18.0, ..r };
        p.icon(GLYPH_GO, go, 9.0, theme.dim());
        // What it does is said whole; its title gets the rest.
        let state = TextStyle { size: 11.5, color: if a.phase.waits() { theme.text } else { theme.dim() }, align: Align::Right, ..TextStyle::default() };
        let words = doing(a.phase);
        let words_w = (p.text_width(words, &state).ceil() + 1.0).min(r.w * 0.5);
        let x = r.x + 30.0;
        let words_x = go.x - 6.0 - words_w;
        p.text(words, RectF { x: words_x, w: words_w, ..r }, &state);
        let title = TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() };
        let room = words_x - x - 12.0;
        let title_w = (p.text_width(name_of(a), &title).ceil() + 1.0).min(room);
        p.text(name_of(a), RectF { x, w: title_w, ..r }, &title);
        let rest = room - title_w - 8.0;
        if rest > 40.0 && !a.project.trim().is_empty() {
            p.text(a.project.trim(), RectF { x: x + title_w + 8.0, w: rest, ..r }, &TextStyle { size: 11.5, color: theme.dim(), ..TextStyle::default() });
        }
        hits.push(HitRegion { rect: r, action: Action::Limits(LimitsAction::Agent(a.id.clone())), drag: false });
    }
}

#[cfg(test)]
pub mod samples {
    use super::*;

    pub fn agent(id: &str, title: &str, phase: Phase) -> Agent {
        Agent { id: id.into(), title: title.into(), project: "shop".into(), run: "1".into(), phase }
    }

    pub fn some() -> Vec<Agent> {
        vec![
            agent("1", "Tidy up the build scripts", Phase::Working),
            agent("2", "Payment page in two languages", Phase::Question),
            agent("3", "Old tests", Phase::Done),
            agent("4", "Move to the new database", Phase::Failed),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::samples::{agent, some};
    use super::*;

    /// A made-up database, as T3 Code has it as far as it is asked for.
    fn pretend(root: &Path, rows: &str) {
        std::fs::create_dir_all(root.join("userdata")).unwrap();
        let db = Db::made_up(&database(root));
        let run = |sql: &str| {
            let sql = std::ffi::CString::new(sql).unwrap();
            assert!(db.rows(&sql, 0).is_some(), "{sql:?}");
        };
        run("CREATE TABLE projection_projects (project_id, title)");
        run("CREATE TABLE orchestration_v2_projection_threads (thread_id, title, project_id, payload_json, active_provider_thread_id, updated_at, archived_at, deleted_at)");
        run("CREATE TABLE orchestration_v2_projection_runs (run_id, thread_id, status, ordinal)");
        run("CREATE TABLE orchestration_v2_projection_runtime_requests (thread_id, kind, status, created_at)");
        run("CREATE TABLE orchestration_v2_projection_provider_threads (provider_thread_id, payload_json)");
        for sql in rows.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            run(sql);
        }
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("np-agents-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn its_database_is_read_as_it_is() {
        let d = folder("read");
        assert_eq!((stamp(&d), read(&d)), (None, None), "not on this PC");
        pretend(
            &d,
            "INSERT INTO projection_projects VALUES ('p', 'Shop');
             INSERT INTO orchestration_v2_projection_threads VALUES ('a', 'Payment', 'p', '{}', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), NULL, NULL);
             INSERT INTO orchestration_v2_projection_threads VALUES ('b', 'Old', 'p', '{}', NULL, '2020-01-01T00:00:00.000Z', NULL, NULL);
             INSERT INTO orchestration_v2_projection_threads VALUES ('c', 'Gone', 'p', '{}', NULL, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'), NULL, 'now');
             INSERT INTO orchestration_v2_projection_runs VALUES ('r1', 'a', 'completed', 1);
             INSERT INTO orchestration_v2_projection_runs VALUES ('r2', 'a', 'running', 2);
             INSERT INTO orchestration_v2_projection_runtime_requests VALUES ('a', 'command', 'pending', '1')",
        );
        assert!(stamp(&d).is_some());
        assert_eq!(read(&d).unwrap(), [Agent { id: "a".into(), title: "Payment".into(), project: "Shop".into(), run: "r2".into(), phase: Phase::Approval }]);
        std::fs::write(d.join(r"userdata\environment-id"), "env 1\n").unwrap();
        assert_eq!(link_in(&d, "a/b").as_deref(), Some("t3code://threads/env%201/a%2Fb"));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(link_in(&d, "a"), None);
    }

    #[test]
    fn a_database_of_another_version_says_nothing() {
        let d = folder("other");
        std::fs::create_dir_all(d.join("userdata")).unwrap();
        drop(Db::made_up(&database(&d)));
        std::fs::write(database(&d), "no database at all").unwrap();
        assert!(stamp(&d).is_some() && read(&d).is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn it_is_read_only_after_a_change_and_not_for_ever_if_that_fails() {
        let at = |n| Some((n, SystemTime::UNIX_EPOCH));
        let mut w = Watch::default();
        assert!(!w.wants(None), "no such database");
        assert!(w.wants(at(1)));
        assert!(w.took(Some(vec![])).is_some() && !w.wants(at(1)));
        assert!(w.wants(at(2)) && w.took(None).is_none());
        let mut tries = 1;
        while w.wants(at(2)) {
            w.took(None);
            tries += 1;
        }
        assert_eq!(tries, TRIES);
        assert!(w.wants(at(3)), "something was written: once more");
    }

    #[test]
    fn what_was_so_already_is_no_news_and_what_waits_comes_first() {
        let mut w = Watch::default();
        assert!(w.news(&some(), Agents::All).is_none(), "the first look");
        w.known = Some(some().into_iter().map(|a| Agent { phase: Phase::Working, ..a }).collect());
        assert_eq!(w.news(&some(), Agents::All).map(|a| a.id.as_str()), Some("2"));
        let done = [agent("3", "Old tests", Phase::Done)];
        assert_eq!(w.news(&done, Agents::All).map(|a| a.id.as_str()), Some("3"));
        assert!(w.news(&done, Agents::Needed).is_none());
        // A look that failed in between forgets nothing.
        w.took(None);
        assert!(w.known.is_some());
    }

    #[test]
    fn the_popup_says_which_one_and_what_it_needs() {
        assert_eq!(said(&some()[1]), ("Payment page in two languages".into(), "Waiting for your answer \u{B7} shop".into()));
        let bare = Agent { title: String::new(), project: " ".into(), ..some()[2].clone() };
        assert_eq!(said(&bare), ("T3 Code".into(), "Finished".into()));
        assert!(is_t3(r"C:\Users\A\AppData\Local\Programs\t3\T3 Code (Alpha).exe") && !is_t3(r"C:\T3 Code\other.exe"));
    }

    #[test]
    fn in_the_tab_stand_those_that_still_need_something() {
        let ids = |all: &[Agent]| for_tab(all).into_iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids(&some()), ["2", "4", "1"]);
        assert_eq!(height(&for_tab(&some())), 3.0 * ROW + 2.0 * GAP);
        assert_eq!((height(&[]), sign(&[]), sign(&some()[2..])), (0.0, None, None));
        assert!(sign(&some()).is_some());
        let many: Vec<Agent> = (0..9).map(|i| agent(&i.to_string(), "x", Phase::Working)).collect();
        assert_eq!(ids(&many).len(), MOST);
        // Long titles stay clear of what is said about them.
        let long = agent("1", &"A very long title ".repeat(9), Phase::Approval);
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("agents-long", 464, 40, |p| draw(p, RectF { x: 0.0, y: 0.0, w: 464.0, h: ROW }, &[long], &mut hits));
        assert_eq!(hits[0].action, Action::Limits(LimitsAction::Agent("1".into())));
    }
}
