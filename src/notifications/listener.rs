//! Reads the notifications Windows holds, on a thread of its own; the UI gets
//! the full list as `AppEvent::Notifications` whenever it changes.
//!
//! Which there are, Windows' official listener tells, and it takes them away.
//! What they say comes from Windows' own list (`database`); the official way to
//! that is the last resort (`official`). Neither needs a package identity, only
//! the person's leave to read notifications. With an identity Windows also says
//! when something changes; without one it is looked for every now and then, and
//! that costs next to nothing (`Looks`).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use smooth_core::looks::Looks;
use windows::Foundation::Collections::IVectorView;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{NotificationKinds, UserNotification};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::store::{DismissTracker, NotifItem};
use super::{database, official, senders, windows_settings};
use crate::events::{AppEvent, EventSender};
use crate::log;

/// How often a change is looked for when Windows doesn't tell.
const POLL_MS: u64 = 1500;
/// One Windows lists but hasn't written down yet is there a moment later.
const LATE_MS: u64 = 300;
/// So often a list that can't be read, or lacks something, is tried again.
const TRIES: u32 = 5;
/// Two tries in vain closer together than this count as one: Windows may only
/// be busy with its list, and the official way isn't for that.
const APART_MS: u64 = 1000;
/// How often it is looked whether reading was allowed meanwhile.
const REFUSED_MS: u64 = 15_000;
/// Wait after `ClearNotifications` / `RemoveNotification` before checking what
/// Windows still holds, because WinRT removes toasts asynchronously.
const DISMISS_SETTLE_MS: u64 = 160;
/// Follow-up verification delay after fallback per-ID removals or while
/// tombstones are active.
const DISMISS_VERIFY_MS: u64 = 450;
/// Step and max attempts waiting for Windows' WNF state to reflect a DND toggle.
const DND_SETTLE_STEP_MS: u64 = 30;
const DND_SETTLE_STEPS: usize = 6;
/// 100 ns ticks between 1601-01-01 and 1970-01-01.
const EPOCH_DIFF_TICKS: i64 = 116_444_736_000_000_000;

/// Whether Windows lets us read them, as last seen.
static READS: AtomicBool = AtomicBool::new(false);
/// Its list can't be read, and the official way is no way here either.
static UNREADABLE: AtomicBool = AtomicBool::new(false);

pub fn reads() -> bool {
    READS.load(Ordering::Relaxed)
}

pub fn unreadable() -> bool {
    UNREADABLE.load(Ordering::Relaxed)
}

/// Whether this process runs with a package identity (the sparse package).
pub fn has_package_identity() -> bool {
    let mut len = 0u32;
    unsafe { GetCurrentPackageFullName(&mut len, None) == ERROR_INSUFFICIENT_BUFFER }
}

/// A WinRT `DateTime` (100 ns since 1601) as Unix milliseconds.
pub fn winrt_time_to_unix_ms(universal: i64) -> i64 {
    (universal - EPOCH_DIFF_TICKS) / 10_000
}

/// A toast's text lines as (title, body): the first line, then the rest.
pub fn split_text(lines: &[String]) -> (String, String) {
    let mut it = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty());
    let title = it.next().unwrap_or_default().to_string();
    let body = it.collect::<Vec<_>>().join("\n");
    (title, body)
}

/// IDs from `targets` that Windows still reports in `current`, needing a
/// fallback `RemoveNotification(id)` call.
pub fn remaining_to_remove(targets: &HashSet<u32>, current: &[u32]) -> Vec<u32> {
    current.iter().copied().filter(|id| targets.contains(id)).collect()
}

/// Computes the next `recv_timeout` wait duration for the listener loop.
pub fn next_wait(active: bool, events: bool, settle_in: Option<Duration>, has_pending_dismiss: bool) -> Option<Duration> {
    let mut wait = (active && !events).then_some(Duration::from_millis(POLL_MS));
    let take_min = |cur: Option<Duration>, cand: Duration| Some(cur.map_or(cand, |c| c.min(cand)));
    if let Some(d) = settle_in {
        wait = take_min(wait, d);
    } else if has_pending_dismiss {
        wait = take_min(wait, Duration::from_millis(DISMISS_VERIFY_MS));
    }
    wait
}

enum Cmd {
    /// Island visible and not paused (poll) or not (sleep).
    Active(bool),
    Refresh,
    Dismiss(u32),
    DismissAll(Vec<u32>),
    SetDnd(bool),
    /// The tab was switched off. Windows' change events hold a sender too, so
    /// the channel doesn't end by itself.
    Stop,
}

enum Wake {
    Cmd(Cmd),
    Timeout,
}

/// Handle to the listener thread; dropping it stops the thread.
pub struct Listener {
    cmd: Sender<Cmd>,
}

impl Listener {
    pub fn start(tx: EventSender) -> Listener {
        let (cmd, rx) = channel();
        let refresh = cmd.clone();
        let spawned = std::thread::Builder::new().name("notifications".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            if let Err(e) = run(&tx, &rx, &refresh) {
                log::debug(&format!("notifications listener stopped: {e}"));
                READS.store(false, Ordering::Relaxed);
                tx.send(AppEvent::NotificationAccess(false));
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("notifications thread failed to start: {e}"));
        }
        Listener { cmd }
    }

    pub fn set_active(&self, on: bool) {
        let _ = self.cmd.send(Cmd::Active(on));
    }

    /// Somebody looks: is there something new, or has reading been allowed?
    pub fn look(&self) {
        let _ = self.cmd.send(Cmd::Refresh);
    }

    pub fn dismiss(&self, id: u32) {
        let _ = self.cmd.send(Cmd::Dismiss(id));
    }

    pub fn dismiss_all(&self, ids: Vec<u32>) {
        let _ = self.cmd.send(Cmd::DismissAll(ids));
    }

    pub fn set_dnd(&self, on: bool) {
        let _ = self.cmd.send(Cmd::SetDnd(on));
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = self.cmd.send(Cmd::Stop);
    }
}

fn allowed(status: windows::core::Result<UserNotificationListenerAccessStatus>) -> bool {
    status.is_ok_and(|s| s == UserNotificationListenerAccessStatus::Allowed)
}

fn run(tx: &EventSender, rx: &Receiver<Cmd>, refresh: &Sender<Cmd>) -> windows::core::Result<()> {
    let l = UserNotificationListener::Current()?;
    let mut active = true;
    // Asked for once; from then on only whether it was given.
    let mut given = allowed(l.GetAccessStatus()) || allowed(l.RequestAccessAsync().and_then(|a| a.join()));
    loop {
        if !given {
            READS.store(false, Ordering::Relaxed);
            tx.send(AppEvent::NotificationAccess(false));
            if !until_allowed(&l, tx, rx, &mut active) {
                return Ok(());
            }
        }
        READS.store(true, Ordering::Relaxed);
        tx.send(AppEvent::NotificationAccess(true));
        // Only a program with an identity is told about changes.
        let told = refresh.clone();
        let handler = TypedEventHandler::new(move |_, _| {
            let _ = told.send(Cmd::Refresh);
            Ok(())
        });
        let events = if has_package_identity() { l.NotificationChanged(&handler).ok() } else { None };
        let mut s = Service::new(&l, tx, active, events.is_some());
        let stopped = s.serve(rx);
        active = s.active;
        if let Some(token) = events {
            let _ = l.RemoveNotificationChanged(token);
        }
        if stopped {
            return Ok(());
        }
        given = false;
    }
}

/// Sleeps until reading is allowed. False: nobody wants it any more.
fn until_allowed(l: &UserNotificationListener, tx: &EventSender, rx: &Receiver<Cmd>, active: &mut bool) -> bool {
    loop {
        match next(rx, active.then(|| Duration::from_millis(REFUSED_MS))) {
            None => return false,
            Some(Wake::Cmd(Cmd::Active(on))) => *active = on,
            Some(Wake::Cmd(Cmd::SetDnd(on))) => set_dnd(on, tx, false),
            Some(_) => {}
        }
        if *active && allowed(l.GetAccessStatus()) {
            return true;
        }
    }
}

fn set_dnd(on: bool, tx: &EventSender, reads: bool) {
    if let Err(e) = windows_settings::set_do_not_disturb(on) {
        log::debug(&format!("set DND failed: {e}"));
    } else {
        for _ in 0..DND_SETTLE_STEPS {
            if windows_settings::quiet_hours_wnf().is_some_and(|(cur, _)| cur == on) {
                break;
            }
            std::thread::sleep(Duration::from_millis(DND_SETTLE_STEP_MS));
        }
    }
    // The tab looks at Windows' switch again.
    tx.send(AppEvent::NotificationAccess(reads));
}

/// How often reading Windows' list has failed or come out short.
#[derive(Default)]
struct Patience {
    failed: u32,
    failed_at: u64,
    late: u32,
}

/// What follows a try.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Next {
    /// That is all of it.
    Done,
    /// What there is will do for now; the rest a moment later.
    Again,
    /// Too often in vain.
    Officially,
}

impl Patience {
    /// `read`: how many of the `asked` could be read, `None` when the list
    /// couldn't be read at all.
    fn after(&mut self, read: Option<usize>, asked: usize, now_ms: u64) -> Next {
        let Some(read) = read else {
            if self.failed == 0 || now_ms.saturating_sub(self.failed_at) >= APART_MS {
                self.failed = (self.failed + 1).min(TRIES);
                self.failed_at = now_ms;
            }
            return if self.failed < TRIES { Next::Again } else { Next::Officially };
        };
        self.failed = 0;
        // One that is never written down is left out in the end.
        self.late = if read < asked && self.late < TRIES { self.late + 1 } else { 0 };
        if self.late == 0 { Next::Done } else { Next::Again }
    }
}

type List = IVectorView<UserNotification>;

/// Finds the words of what Windows lists.
struct Reader {
    db: Option<PathBuf>,
    /// What the senders call themselves, asked once for each.
    names: HashMap<String, String>,
    patience: Patience,
    /// What was listed the last time, if all of it could be read.
    looked: Option<Vec<u32>>,
}

impl Reader {
    fn new() -> Reader {
        Reader { db: database::file(), names: HashMap::new(), patience: Patience::default(), looked: None }
    }

    /// Those in `list`, whose numbers are `ids`, and whether to look again
    /// soon. No list: as before.
    fn read(&mut self, list: &List, ids: &[u32]) -> (Option<Vec<NotifItem>>, bool) {
        let names = &mut self.names;
        let mut name = |id: &str| names.entry(id.to_string()).or_insert_with(|| senders::name(id)).clone();
        let got = match &self.db {
            _ if ids.is_empty() => Some(Vec::new()),
            Some(db) => database::read(db, ids, &mut name),
            None => None,
        };
        let next = self.patience.after(got.as_ref().map(Vec::len), ids.len(), tick_ms());
        let got = if next == Next::Officially { officially(list) } else { got };
        self.looked = (next != Next::Again).then(|| ids.to_vec());
        let items = got.map(|mut all| {
            all.retain(|i| !i.title.is_empty() || !i.body.is_empty());
            all
        });
        (items, next == Next::Again)
    }
}

/// The last resort. `None`: it is none here (see `official`).
fn officially(list: &List) -> Option<Vec<NotifItem>> {
    log::debug("notifications: Windows' list can't be read, asking officially");
    let ask = || {
        let read = |n: UserNotification| official::read(&n).inspect_err(|e| log::debug(&format!("notification skipped: {e}"))).ok();
        list.into_iter().filter_map(read).collect()
    };
    official::guarded(&crate::config::data_dir().join(official::NOTE), crate::winver::build(), ask)
}

/// Keeps the UI's list up to date.
struct Service<'a> {
    l: &'a UserNotificationListener,
    tx: &'a EventSender,
    /// Island visible and not paused.
    active: bool,
    /// Windows says when something changes.
    events: bool,
    looks: Looks<database::Stamp>,
    reader: Reader,
    gone: DismissTracker,
    /// Dismissed just now: taken away once more if they are still listed.
    retry: HashSet<u32>,
    settle_at: Option<Instant>,
    /// What the UI was told last.
    said: u64,
    /// Windows doesn't let us read them any more.
    refused: bool,
}

impl<'a> Service<'a> {
    fn new(l: &'a UserNotificationListener, tx: &'a EventSender, active: bool, events: bool) -> Service<'a> {
        log::debug(&format!("notifications: change events {}", if events { "on" } else { "off, looking" }));
        Service {
            l,
            tx,
            active,
            events,
            looks: Looks::default(),
            reader: Reader::new(),
            gone: DismissTracker::default(),
            retry: HashSet::new(),
            settle_at: None,
            said: 0,
            refused: false,
        }
    }

    /// Until the handle is dropped (true), or Windows refuses (false).
    fn serve(&mut self, rx: &Receiver<Cmd>) -> bool {
        self.look(true);
        while !self.refused {
            let settle_in = self.settle_at.map(|t| t.saturating_duration_since(Instant::now()));
            let wait = next_wait(self.active, self.events, settle_in, self.gone.has_pending(tick_ms()));
            let Some(wake) = next(rx, wait) else { return true };
            match wake {
                Wake::Cmd(Cmd::Active(on)) => {
                    self.active = on;
                    if on {
                        self.look(false);
                    }
                }
                Wake::Cmd(Cmd::Refresh) => self.look(false),
                Wake::Cmd(Cmd::Dismiss(id)) => {
                    self.gone.mark(id, tick_ms());
                    self.retry.insert(id);
                    if let Err(e) = self.l.RemoveNotification(id) {
                        log::debug(&format!("dismiss failed: {e}"));
                    }
                    self.settle_in(DISMISS_SETTLE_MS);
                }
                Wake::Cmd(Cmd::DismissAll(ids)) => self.dismiss_all(ids),
                Wake::Cmd(Cmd::SetDnd(on)) => set_dnd(on, self.tx, true),
                Wake::Cmd(Cmd::Stop) => return true,
                Wake::Timeout => {
                    self.gone.prune(tick_ms());
                    if self.settle_at.is_some_and(|t| Instant::now() >= t) {
                        self.settle_at = None;
                        self.settle();
                    } else if self.active && !self.events && self.looks.due(self.reader.db.as_deref().and_then(database::stamp)) {
                        self.look(false);
                    }
                }
            }
        }
        false
    }

    fn settle_in(&mut self, ms: u64) {
        self.settle_at = Some(Instant::now() + Duration::from_millis(ms));
    }

    /// What Windows lists, and the numbers in it.
    fn listed(&mut self) -> Option<(List, Vec<u32>)> {
        self.refused = !allowed(self.l.GetAccessStatus());
        if self.refused {
            return None;
        }
        match self.l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join()) {
            Ok(list) => {
                let ids = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
                Some((list, ids))
            }
            Err(e) => {
                log::debug(&format!("notifications read failed: {e}"));
                self.looks.again();
                None
            }
        }
    }

    /// Tells the UI what there is, if it is something else than before. The
    /// words are only read again when others are listed, or if `forced`.
    fn look(&mut self, forced: bool) {
        if let Some((list, ids)) = self.listed()
            && (forced || self.reader.looked.as_ref() != Some(&ids))
        {
            self.tell(&list, &ids);
        }
    }

    fn tell(&mut self, list: &List, ids: &[u32]) {
        let (items, again) = self.reader.read(list, ids);
        if again {
            self.settle_in(if items.is_some() { LATE_MS } else { POLL_MS });
        }
        let unreadable = items.is_none() && !again;
        if UNREADABLE.swap(unreadable, Ordering::Relaxed) != unreadable {
            self.tx.send(AppEvent::NotificationAccess(true));
        }
        // The first list says what is no news: it is only given out whole.
        let Some(items) = items.filter(|_| self.said != 0 || !again) else { return };
        self.gone.forget(&ids.iter().copied().collect(), tick_ms());
        let items: Vec<NotifItem> = items.into_iter().filter(|i| !self.gone.was_dismissed(i.id)).collect();
        let now = digest(&items);
        if now != self.said {
            self.said = now;
            self.tx.send(AppEvent::Notifications(items));
        }
    }

    fn dismiss_all(&mut self, ids: Vec<u32>) {
        let mut targets: HashSet<u32> = ids.into_iter().collect();
        if let Some((_, current)) = self.listed() {
            targets.extend(current);
        }
        self.gone.mark_all(targets.iter().copied(), tick_ms());
        self.retry.extend(targets);
        if let Err(e) = self.l.ClearNotifications() {
            log::debug(&format!("dismiss all failed: {e}"));
        }
        self.settle_in(DISMISS_SETTLE_MS);
    }

    /// A moment after something was dismissed, or came without its words.
    fn settle(&mut self) {
        let Some((list, ids)) = self.listed() else { return };
        let left = remaining_to_remove(&std::mem::take(&mut self.retry), &ids);
        for id in &left {
            if let Err(e) = self.l.RemoveNotification(*id) {
                log::debug(&format!("fallback dismiss failed for {id}: {e}"));
            }
        }
        if !left.is_empty() {
            self.settle_in(DISMISS_VERIFY_MS);
        }
        self.tell(&list, &ids);
    }
}

/// What to do next: a command, a timeout wakeup, or nothing more.
fn next(rx: &Receiver<Cmd>, wait: Option<Duration>) -> Option<Wake> {
    let got = match wait {
        Some(w) => rx.recv_timeout(w),
        None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
    };
    match got {
        Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => None,
        Ok(c) => Some(Wake::Cmd(c)),
        Err(RecvTimeoutError::Timeout) => Some(Wake::Timeout),
    }
}

fn digest(items: &[NotifItem]) -> u64 {
    let mut h = DefaultHasher::new();
    for i in items {
        (i.id, &i.title, &i.body, i.face.as_ref().map(|f| &f.path), &i.link).hash(&mut h);
    }
    h.finish().max(1)
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn winrt_time_converts_to_unix_ms() {
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS), 0);
        assert_eq!(winrt_time_to_unix_ms(EPOCH_DIFF_TICKS + 15_000), 1);
    }

    #[test]
    fn reading_ends_with_the_handle_although_windows_still_holds_a_sender() {
        let (cmd, rx) = channel();
        let windows = cmd.clone();
        let l = Listener { cmd };
        l.dismiss(7);
        drop(l);
        let soon = Some(Duration::from_millis(1));
        assert!(matches!(next(&rx, soon), Some(Wake::Cmd(Cmd::Dismiss(7)))));
        assert!(next(&rx, soon).is_none());
        drop(windows);
    }

    #[test]
    fn first_text_line_is_the_title_rest_is_body() {
        let l = ["  Anna ".to_string(), "".into(), "Lunch?".into(), "At 1".into()];
        assert_eq!(split_text(&l), ("Anna".into(), "Lunch?\nAt 1".into()));
        assert_eq!(split_text(&[]), (String::new(), String::new()));
    }

    #[test]
    fn fallback_removal_only_targets_dismissed_ids_not_brand_new_toasts() {
        let targets = HashSet::from([10, 11, 12]);
        assert_eq!(remaining_to_remove(&targets, &[11, 13]), [11]);
    }

    #[test]
    fn the_official_way_comes_only_after_five_tries_in_vain() {
        let mut p = Patience::default();
        let turn = |i: u64| i * POLL_MS;
        for i in 0..4 {
            assert_eq!(p.after(None, 3, turn(i)), Next::Again);
        }
        // One good read, and all is forgotten.
        assert_eq!(p.after(Some(3), 3, turn(4)), Next::Done);
        for i in 5..9 {
            assert_eq!(p.after(None, 3, turn(i)), Next::Again);
        }
        // Several messages at once while the list is busy: still one try.
        for ms in 1..100 {
            assert_eq!(p.after(None, 3, turn(8) + ms), Next::Again);
        }
        assert_eq!(p.after(None, 3, turn(9)), Next::Officially);
        assert_eq!(p.after(None, 3, turn(9) + 1), Next::Officially, "from then on without waiting");
        assert_eq!(p.after(Some(3), 3, turn(10)), Next::Done, "though the list is always tried first");
    }

    #[test]
    fn one_not_written_down_yet_is_waited_for_but_not_forever() {
        let mut p = Patience::default();
        assert_eq!((p.after(Some(1), 2, 0), p.after(Some(2), 2, 0)), (Next::Again, Next::Done));
        for _ in 0..5 {
            assert_eq!(p.after(Some(1), 2, 0), Next::Again);
        }
        assert_eq!(p.after(Some(1), 2, 0), Next::Done);
    }

    #[test]
    fn a_message_with_another_picture_or_link_is_news() {
        let of = |face: Option<&str>, link: Option<&str>| {
            let face = face.map(|p| smooth_core::toast::Face { path: p.into(), round: true });
            digest(&[NotifItem { id: 1, title: "t".into(), face, link: link.map(String::from), ..NotifItem::default() }])
        };
        assert_eq!(of(Some("a"), None), of(Some("a"), None));
        assert!(of(None, None) != of(Some("a"), None) && of(None, None) != of(None, Some("a:b")));
    }

    #[test]
    fn next_wait_prioritizes_settle_timer_and_sleeps_when_idle() {
        assert_eq!(next_wait(false, true, None, false), None);
        assert_eq!(next_wait(true, false, None, false), Some(Duration::from_millis(POLL_MS)));
        assert_eq!(next_wait(true, true, None, false), None);
        assert_eq!(
            next_wait(true, false, Some(Duration::from_millis(120)), true),
            Some(Duration::from_millis(120))
        );
        assert_eq!(
            next_wait(false, true, None, true),
            Some(Duration::from_millis(DISMISS_VERIFY_MS))
        );
    }
}
