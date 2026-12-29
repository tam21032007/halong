//! Reads the notifications Windows holds, on a thread of its own; the UI gets
//! the full list as `AppEvent::Notifications` whenever it changes.
//!
//! Which there are, Windows' official listener tells, and it takes them away.
//! What they say comes from Windows' own list (`database`); the official way to
//! that is the last resort (`official`). Neither needs a package identity, only
//! the person's leave to read notifications. With an identity Windows also says
//! when something changes; without one it is looked for every now and then, and
//! that costs next to nothing (`Looks`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;

use smooth_core::looks::Looks;
use windows::Foundation::Collections::IVectorView;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{NotificationKinds, UserNotification};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::database::Stamp;
use super::store::{DismissTracker, Key, NotifItem};
use super::{database, official, senders, windows_settings};
use crate::events::{AppEvent, EventSender};
use crate::log;

/// How often a change is looked for when Windows doesn't tell.
const POLL_MS: u64 = 1500;
/// One Windows lists but hasn't written down yet is there a moment later, and
/// so is one whose banner was quicker than the list.
const LATE_MS: u64 = 300;
/// So often the list is looked at again for a sign that brought nothing new.
const LATE_LOOKS: u32 = 2;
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
/// `late_in`: until the list is looked at again for a sign that came early (`Late`).
pub fn next_wait(active: bool, events: bool, settle_in: Option<Duration>, late_in: Option<Duration>, has_pending_dismiss: bool) -> Option<Duration> {
    let turn = (active && !events).then_some(Duration::from_millis(POLL_MS));
    let settle = settle_in.or(has_pending_dismiss.then_some(Duration::from_millis(DISMISS_VERIFY_MS)));
    [turn, settle, late_in].into_iter().flatten().min()
}

enum Cmd {
    /// Island visible and not paused (poll) or not (sleep).
    Active(bool),
    /// Somebody looks.
    Refresh,
    /// Windows says that something changed, not what: it may be what a message
    /// says that was listed before.
    Changed,
    /// Windows' banner came, so there is something new; it is that of this turn.
    Banner(u64),
    Dismiss(Key),
    DismissAll(Vec<Key>),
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

    /// Windows shows a banner: what it says is in the list, or will be shortly.
    /// Once that was read, `AppEvent::BannerRead` comes with the same `turn`.
    pub fn banner(&self, turn: u64) {
        let _ = self.cmd.send(Cmd::Banner(turn));
    }

    pub fn dismiss(&self, one: Key) {
        let _ = self.cmd.send(Cmd::Dismiss(one));
    }

    pub fn dismiss_all(&self, all: Vec<Key>) {
        let _ = self.cmd.send(Cmd::DismissAll(all));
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
            let _ = told.send(Cmd::Changed);
            Ok(())
        });
        let events = if has_package_identity() { l.NotificationChanged(&handler).ok() } else { None };
        let mut s = Service::new(Real { l: &l, reader: Reader::new() }, tx, active, events.is_some());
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
    /// Listed, but never written down: nobody waits for these any more, or each
    /// new one would have to wait with them.
    given_up: HashSet<u32>,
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
    /// `read`: which of the `asked` could be read, `None` when the list couldn't
    /// be read at all.
    fn after(&mut self, read: Option<&[u32]>, asked: &[u32], now_ms: u64) -> Next {
        let Some(read) = read else {
            if self.failed == 0 || now_ms.saturating_sub(self.failed_at) >= APART_MS {
                self.failed = (self.failed + 1).min(TRIES);
                self.failed_at = now_ms;
            }
            return if self.failed < TRIES { Next::Again } else { Next::Officially };
        };
        self.failed = 0;
        self.given_up.retain(|id| asked.contains(id));
        let missing: Vec<u32> = asked.iter().copied().filter(|id| !read.contains(id) && !self.given_up.contains(id)).collect();
        if !missing.is_empty() && self.late < TRIES {
            self.late += 1;
            return Next::Again;
        }
        self.late = 0;
        self.given_up.extend(missing);
        Next::Done
    }
}

/// A banner can come before its message is in the list, and Windows can say
/// that something changed before it is written down; nothing need say so
/// afterwards. So after such a sign that brought nothing new the list is looked
/// at again, at fixed times and `LATE_LOOKS` times at most; then all is quiet.
#[derive(Default)]
struct Late {
    left: u32,
    at: u64,
}

impl Late {
    /// A sign came and there is nothing new. Several share the times: none puts
    /// off those of the one before it.
    fn wait(&mut self, now_ms: u64) {
        if self.left == 0 {
            self.at = now_ms + LATE_MS;
        }
        self.left = LATE_LOOKS;
    }

    fn at(&self) -> Option<u64> {
        (self.left > 0).then_some(self.at)
    }

    /// Whether it is time for a look now, and if so whether that is the last.
    fn due(&mut self, now_ms: u64) -> Option<bool> {
        self.at().filter(|at| now_ms >= *at)?;
        self.left -= 1;
        self.at = now_ms + LATE_MS;
        Some(self.left == 0)
    }

    fn over(&mut self) {
        self.left = 0;
    }
}

/// What a look brought.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Seen {
    Nothing,
    /// Some are gone.
    Fewer,
    /// One that wasn't there, or not like that.
    News,
}

type List = IVectorView<UserNotification>;

/// Finds the words of what Windows lists.
struct Reader {
    db: Option<PathBuf>,
    /// What the senders call themselves, asked once for each.
    names: HashMap<String, String>,
    patience: Patience,
}

impl Reader {
    fn new() -> Reader {
        Reader { db: database::file(), names: HashMap::new(), patience: Patience::default() }
    }

    /// Those in `list`, whose numbers are `ids`, and whether to look again
    /// soon. No list: as before.
    fn read(&mut self, list: &List, ids: &[u32], now_ms: u64) -> (Option<Vec<NotifItem>>, bool) {
        let names = &mut self.names;
        let mut name = |id: &str| names.entry(id.to_string()).or_insert_with(|| senders::name(id)).clone();
        let got = match &self.db {
            _ if ids.is_empty() => Some(Vec::new()),
            Some(db) => database::read(db, ids, &mut name),
            None => None,
        };
        let read: Option<Vec<u32>> = got.as_ref().map(|all| all.iter().map(|i| i.id).collect());
        let next = self.patience.after(read.as_deref(), ids, now_ms);
        let got = if next == Next::Officially { officially(list) } else { got };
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

/// Windows' notification centre, as far as `Service` needs it: made up in the
/// tests.
trait Centre {
    /// What it hands out, for `read`.
    type List;
    fn allowed(&self) -> bool;
    /// What is listed, and the numbers in it.
    fn listed(&self) -> windows::core::Result<(Self::List, Vec<u32>)>;
    /// Another one whenever something was written to the list.
    fn stamp(&self) -> Option<Stamp>;
    /// See `Reader::read`.
    fn read(&mut self, list: &Self::List, ids: &[u32], now_ms: u64) -> (Option<Vec<NotifItem>>, bool);
    fn remove(&self, id: u32) -> windows::core::Result<()>;
    fn clear(&self) -> windows::core::Result<()>;
}

struct Real<'a> {
    l: &'a UserNotificationListener,
    reader: Reader,
}

impl Centre for Real<'_> {
    type List = List;

    fn allowed(&self) -> bool {
        allowed(self.l.GetAccessStatus())
    }

    fn listed(&self) -> windows::core::Result<(List, Vec<u32>)> {
        let list = self.l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|a| a.join())?;
        let ids = (&list).into_iter().filter_map(|n| n.Id().ok()).collect();
        Ok((list, ids))
    }

    fn stamp(&self) -> Option<Stamp> {
        self.reader.db.as_deref().and_then(database::stamp)
    }

    fn read(&mut self, list: &List, ids: &[u32], now_ms: u64) -> (Option<Vec<NotifItem>>, bool) {
        self.reader.read(list, ids, now_ms)
    }

    fn remove(&self, id: u32) -> windows::core::Result<()> {
        self.l.RemoveNotification(id)
    }

    fn clear(&self) -> windows::core::Result<()> {
        self.l.ClearNotifications()
    }
}

/// What commands that came together ask for: one look does for all of them.
#[derive(Clone, Copy, Default)]
struct Asked {
    look: bool,
    changed: bool,
    banner: bool,
}

/// Keeps the UI's list up to date.
struct Service<'a, C> {
    centre: C,
    tx: &'a EventSender,
    /// Island visible and not paused.
    active: bool,
    /// Windows says when something changes.
    events: bool,
    asked: Asked,
    looks: Looks<Stamp>,
    /// What was listed the last time, if all of it could be read.
    looked: Option<Vec<u32>>,
    /// The list's file as it was before the words were read the last time.
    mark: Option<Stamp>,
    late: Late,
    /// The banner that waits for the list to be read (its turn).
    banner: Option<u64>,
    gone: DismissTracker,
    /// Dismissed just now: taken away once more if they are still listed.
    retry: HashSet<u32>,
    settle_at: Option<u64>,
    /// What the UI was told last, each by its number.
    said: Option<HashMap<u32, u64>>,
    /// Windows doesn't let us read them any more.
    refused: bool,
}

impl<'a, C: Centre> Service<'a, C> {
    fn new(centre: C, tx: &'a EventSender, active: bool, events: bool) -> Self {
        log::debug(&format!("notifications: change events {}", if events { "on" } else { "off, looking" }));
        Service {
            centre,
            tx,
            active,
            events,
            asked: Asked::default(),
            looks: Looks::default(),
            looked: None,
            mark: None,
            late: Late::default(),
            banner: None,
            gone: DismissTracker::default(),
            retry: HashSet::new(),
            settle_at: None,
            said: None,
            refused: false,
        }
    }

    /// Until the handle is dropped (true), or Windows refuses (false).
    fn serve(&mut self, rx: &Receiver<Cmd>) -> bool {
        self.look(true, tick_ms());
        while !self.refused {
            let Some(wake) = next(rx, self.wait(tick_ms())) else { return true };
            let timeout = matches!(wake, Wake::Timeout);
            if let Wake::Cmd(first) = wake {
                self.take(first, tick_ms());
                loop {
                    match rx.try_recv() {
                        Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => return true,
                        Ok(c) => self.take(c, tick_ms()),
                        Err(TryRecvError::Empty) => break,
                    }
                }
            }
            self.turn(timeout, tick_ms());
        }
        false
    }

    /// How long there is nothing to do; `None`: until somebody asks.
    fn wait(&self, now_ms: u64) -> Option<Duration> {
        let left = |at: u64| Duration::from_millis(at.saturating_sub(now_ms));
        next_wait(self.active, self.events, self.settle_at.map(left), self.late.at().map(left), self.gone.has_pending(now_ms))
    }

    fn take(&mut self, cmd: Cmd, now_ms: u64) {
        match cmd {
            Cmd::Active(on) => {
                self.active = on;
                self.asked.look |= on;
            }
            Cmd::Refresh => self.asked.look = true,
            Cmd::Changed => self.asked.changed = true,
            Cmd::Banner(turn) => {
                self.asked.banner = true;
                self.banner = Some(turn);
            }
            Cmd::Dismiss(one) => {
                self.gone.mark(one.id, Some(one.from), now_ms);
                self.retry.insert(one.id);
                if let Err(e) = self.centre.remove(one.id) {
                    log::debug(&format!("dismiss failed: {e}"));
                }
                self.settle_in(DISMISS_SETTLE_MS, now_ms);
            }
            Cmd::DismissAll(all) => self.dismiss_all(&all, now_ms),
            Cmd::SetDnd(on) => set_dnd(on, self.tx, true),
            // `serve` sees to it.
            Cmd::Stop => {}
        }
    }

    /// Does what was asked for and what it is time for. `timeout`: nobody
    /// asked for anything meanwhile.
    fn turn(&mut self, timeout: bool, now_ms: u64) {
        let asked = std::mem::take(&mut self.asked);
        let late = self.late.due(now_ms);
        if asked.look || asked.changed || asked.banner || late.is_some() {
            let seen = self.look(asked.changed || late == Some(true), now_ms);
            if seen == Seen::News {
                self.late.over();
            } else if asked.banner || asked.changed && seen == Seen::Nothing {
                self.late.wait(now_ms);
            }
        }
        self.gone.prune(now_ms);
        if self.settle_at.is_some_and(|at| now_ms >= at) {
            self.settle_at = None;
            self.settle(now_ms);
        } else if timeout && late.is_none() && self.active && !self.events && self.looks.due(self.centre.stamp()) {
            self.look(false, now_ms);
        }
        // Not while a word is missing: that may be the one it is about.
        let whole = !self.refused && self.looked.is_some() && self.late.at().is_none();
        if whole && let Some(turn) = self.banner.take() {
            self.tx.send(AppEvent::BannerRead(turn));
        }
    }


    fn settle_in(&mut self, ms: u64, now_ms: u64) {
        self.settle_at = Some(now_ms + ms);
    }

    /// What Windows lists, and the numbers in it.
    fn listed(&mut self) -> Option<(C::List, Vec<u32>)> {
        self.refused = !self.centre.allowed();
        if self.refused {
            return None;
        }
        match self.centre.listed() {
            Ok(all) => Some(all),
            Err(e) => {
                log::debug(&format!("notifications read failed: {e}"));
                self.looks.again();
                self.looked = None;
                None
            }
        }
    }

    /// Tells the UI what there is, if it is something else than before. The
    /// words are only read again when others are listed or something was written
    /// to Windows' list since, or if `forced`. Nothing is ever taken away again
    /// here, as in `settle`.
    fn look(&mut self, forced: bool, now_ms: u64) -> Seen {
        let written = self.centre.stamp() != self.mark;
        match self.listed() {
            Some((list, ids)) if forced || written || self.looked.as_ref() != Some(&ids) => self.tell(&list, &ids, now_ms),
            _ => Seen::Nothing,
        }
    }

    fn tell(&mut self, list: &C::List, ids: &[u32], now_ms: u64) -> Seen {
        // Before it is read: what is written meanwhile counts for the next look.
        self.mark = self.centre.stamp();
        let (items, again) = self.centre.read(list, ids, now_ms);
        self.looked = (!again).then(|| ids.to_vec());
        if again {
            self.settle_in(if items.is_some() { LATE_MS } else { POLL_MS }, now_ms);
        }
        let unreadable = items.is_none() && !again;
        if UNREADABLE.swap(unreadable, Ordering::Relaxed) != unreadable {
            self.tx.send(AppEvent::NotificationAccess(true));
        }
        // The first list says what is no news: it is only given out whole.
        let Some(items) = items.filter(|_| self.said.is_some() || !again) else { return Seen::Nothing };
        self.gone.forget(&ids.iter().copied().collect(), now_ms);
        let items: Vec<NotifItem> = items.into_iter().filter(|i| !self.gone.was_dismissed(i)).collect();
        let now: HashMap<u32, u64> = items.iter().map(|i| (i.id, i.digest())).collect();
        let seen = match &self.said {
            Some(said) if *said == now => return Seen::Nothing,
            Some(said) if now.iter().all(|(id, d)| said.get(id) == Some(d)) => Seen::Fewer,
            _ => Seen::News,
        };
        self.said = Some(now);
        self.tx.send(AppEvent::Notifications(items));
        seen
    }

    fn dismiss_all(&mut self, all: &[Key], now_ms: u64) {
        // The UI may not know of all of them yet: whose those are nobody has asked.
        for id in self.listed().map(|(_, ids)| ids).unwrap_or_default() {
            self.gone.mark(id, None, now_ms);
            self.retry.insert(id);
        }
        self.gone.mark_all(all.iter().copied(), now_ms);
        self.retry.extend(all.iter().map(|k| k.id));
        if let Err(e) = self.centre.clear() {
            log::debug(&format!("dismiss all failed: {e}"));
        }
        self.settle_in(DISMISS_SETTLE_MS, now_ms);
    }

    /// A moment after something was dismissed, or came without its words.
    fn settle(&mut self, now_ms: u64) {
        let Some((list, ids)) = self.listed() else { return };
        let left = remaining_to_remove(&std::mem::take(&mut self.retry), &ids);
        for id in &left {
            if let Err(e) = self.centre.remove(*id) {
                log::debug(&format!("fallback dismiss failed: {e}"));
            }
        }
        if !left.is_empty() {
            self.settle_in(DISMISS_VERIFY_MS, now_ms);
        }
        self.tell(&list, &ids, now_ms);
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


fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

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
        l.dismiss(Key::nth(7));
        drop(l);
        let soon = Some(Duration::from_millis(1));
        assert!(matches!(next(&rx, soon), Some(Wake::Cmd(Cmd::Dismiss(Key { id: 7, .. })))));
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
        const ALL: &[u32] = &[1, 2, 3];
        let mut p = Patience::default();
        let turn = |i: u64| i * POLL_MS;
        for i in 0..4 {
            assert_eq!(p.after(None, ALL, turn(i)), Next::Again);
        }
        // One good read, and all is forgotten.
        assert_eq!(p.after(Some(ALL), ALL, turn(4)), Next::Done);
        for i in 5..9 {
            assert_eq!(p.after(None, ALL, turn(i)), Next::Again);
        }
        // Several messages at once while the list is busy: still one try.
        for ms in 1..100 {
            assert_eq!(p.after(None, ALL, turn(8) + ms), Next::Again);
        }
        assert_eq!(p.after(None, ALL, turn(9)), Next::Officially);
        assert_eq!(p.after(None, ALL, turn(9) + 1), Next::Officially, "from then on without waiting");
        assert_eq!(p.after(Some(ALL), ALL, turn(10)), Next::Done, "though the list is always tried first");
    }

    #[test]
    fn one_not_written_down_yet_is_waited_for_but_not_forever() {
        let mut p = Patience::default();
        assert_eq!((p.after(Some(&[1]), &[1, 2], 0), p.after(Some(&[1, 2]), &[1, 2], 0)), (Next::Again, Next::Done));
        for _ in 0..5 {
            assert_eq!(p.after(Some(&[1]), &[1, 2], 0), Next::Again);
        }
        assert_eq!(p.after(Some(&[1]), &[1, 2], 0), Next::Done);
    }

    #[test]
    fn one_that_is_never_written_down_doesnt_hold_up_the_next() {
        let mut p = Patience::default();
        for _ in 0..=TRIES {
            p.after(Some(&[1]), &[1, 2], 0);
        }
        assert_eq!(p.after(Some(&[1, 3]), &[1, 2, 3], 0), Next::Done, "all but the one that was given up");
        assert_eq!(p.after(Some(&[1, 3]), &[1, 2, 3, 4], 0), Next::Again, "a new one is waited for");
        assert_eq!(p.after(Some(&[1, 3, 4]), &[1, 2, 3, 4], 0), Next::Done);
        // Once Windows doesn't list it any more, its number starts anew.
        p.after(Some(&[1]), &[1], 0);
        assert_eq!(p.after(Some(&[1]), &[1, 2], 0), Next::Again);
    }

    #[test]
    fn a_message_with_another_picture_or_link_is_news() {
        let of = |face: Option<(&str, bool)>, link: Option<&str>| {
            let face = face.map(|(p, round)| smooth_core::toast::Face { path: p.into(), round });
            NotifItem { id: 1, title: "t".into(), face, link: link.map(String::from), ..NotifItem::default() }.digest()
        };
        assert_eq!(of(Some(("a", true)), None), of(Some(("a", true)), None));
        assert!(of(None, None) != of(Some(("a", true)), None) && of(None, None) != of(None, Some("a:b")));
        assert!(of(Some(("a", true)), None) != of(Some(("a", false)), None));
    }

    #[test]
    fn next_wait_prioritizes_settle_timer_and_sleeps_when_idle() {
        let ms = |n| Some(Duration::from_millis(n));
        assert_eq!(next_wait(false, true, None, None, false), None);
        assert_eq!(next_wait(true, false, None, None, false), ms(POLL_MS));
        assert_eq!(next_wait(true, true, None, None, false), None);
        assert_eq!(next_wait(true, false, ms(120), None, true), ms(120));
        assert_eq!(next_wait(false, true, None, None, true), ms(DISMISS_VERIFY_MS));
        assert_eq!(next_wait(false, true, ms(DISMISS_SETTLE_MS), ms(LATE_MS), true), ms(DISMISS_SETTLE_MS));
        assert_eq!(next_wait(true, false, None, ms(LATE_MS), false), ms(LATE_MS));
    }

    /// What a made-up notification centre was asked.
    #[derive(Default)]
    struct Asks {
        listed: Cell<u32>,
        read: Cell<u32>,
        removed: RefCell<Vec<u32>>,
    }

    /// One that lists something else from set times on, whatever is taken away.
    struct MadeUp<'a> {
        now: &'a Cell<u64>,
        asks: &'a Asks,
        lists: Vec<(u64, Vec<NotifItem>)>,
        /// Until then the words of the last one listed aren't written down yet.
        written: u64,
    }

    impl MadeUp<'_> {
        fn turn(&self) -> usize {
            self.lists.iter().rposition(|(from, _)| *from <= self.now.get()).expect("a list from the start on")
        }
    }

    impl Centre for MadeUp<'_> {
        type List = Vec<NotifItem>;

        fn allowed(&self) -> bool {
            true
        }

        fn listed(&self) -> windows::core::Result<(Vec<NotifItem>, Vec<u32>)> {
            self.asks.listed.set(self.asks.listed.get() + 1);
            let list = self.lists[self.turn()].1.clone();
            let ids = list.iter().map(|i| i.id).collect();
            Ok((list, ids))
        }

        fn stamp(&self) -> Option<Stamp> {
            Some(((self.turn() as u64, std::time::SystemTime::UNIX_EPOCH), None))
        }

        fn read(&mut self, list: &Vec<NotifItem>, _ids: &[u32], _now_ms: u64) -> (Option<Vec<NotifItem>>, bool) {
            self.asks.read.set(self.asks.read.get() + 1);
            let late = self.now.get() < self.written;
            (Some(list[..list.len() - usize::from(late)].to_vec()), late)
        }

        fn remove(&self, id: u32) -> windows::core::Result<()> {
            self.asks.removed.borrow_mut().push(id);
            Ok(())
        }

        fn clear(&self) -> windows::core::Result<()> {
            Ok(())
        }
    }

    fn says(id: u32, title: &str) -> NotifItem {
        NotifItem { id, aumid: "Chat".into(), title: title.into(), ..NotifItem::default() }
    }

    /// Lets the made-up time pass up to `end`, with all that is due by then.
    fn pass(s: &mut Service<MadeUp>, end: u64) {
        let now = s.centre.now;
        while let Some(at) = s.wait(now.get()).map(|d| now.get() + d.as_millis() as u64).filter(|at| *at <= end) {
            now.set(at);
            s.turn(true, at);
        }
        now.set(end);
    }

    fn ask(s: &mut Service<MadeUp>, cmd: Cmd) {
        let now = s.centre.now.get();
        s.take(cmd, now);
        s.turn(false, now);
    }

    /// The lists the UI got since it was asked the last time.
    fn told(rx: &Receiver<AppEvent>) -> Vec<Vec<u32>> {
        rx.try_iter().filter_map(|e| if let AppEvent::Notifications(all) = e { Some(all.iter().map(|i| i.id).collect()) } else { None }).collect()
    }

    /// The answers for banners since it was asked the last time, and before each
    /// how many lists the UI got.
    fn answers(rx: &Receiver<AppEvent>) -> Vec<(usize, u64)> {
        let mut lists = 0;
        rx.try_iter()
            .filter_map(|e| match e {
                AppEvent::Notifications(_) => {
                    lists += 1;
                    None
                }
                AppEvent::BannerRead(turn) => Some((lists, turn)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_banner_is_answered_once_the_list_was_read_to_its_end() {
        let ab = || vec![says(1, "a"), says(2, "b")];
        // It is there at once, or 250 ms later, or never.
        for (from, at) in [(0, 0), (250, 300), (9_000, 600)] {
            let (now, asks) = (Cell::new(0), Asks::default());
            let (tx, rx) = EventSender::new(Default::default());
            let lists = vec![(0, vec![says(1, "a")]), (1_000 + from, ab())];
            let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 0 }, &tx, true, true);
            s.look(true, 0);
            pass(&mut s, 1_000);
            answers(&rx);
            ask(&mut s, Cmd::Banner(5));
            if at > 0 {
                pass(&mut s, 1_000 + at - 1);
                assert_eq!(answers(&rx), [], "there may be more to come");
                pass(&mut s, 1_000 + at);
            }
            assert_eq!(answers(&rx), [(usize::from(from < 9_000), 5)], "after what is new");
            pass(&mut s, 8_000);
            assert_eq!(answers(&rx), [], "once");
        }
        // The first of two banners gets no answer of its own.
        let (now, asks) = (Cell::new(0), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists: vec![(0, ab())], written: 0 }, &tx, true, true);
        s.look(true, 0);
        ask(&mut s, Cmd::Banner(1));
        pass(&mut s, 100);
        ask(&mut s, Cmd::Banner(2));
        pass(&mut s, 60_000);
        assert_eq!(answers(&rx), [(1, 2)]);
    }

    #[test]
    fn a_banner_waits_for_words_that_arent_written_down_yet() {
        let (now, asks) = (Cell::new(0), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let lists = vec![(0, vec![says(1, "a")]), (1_000, vec![says(1, "a"), says(2, "b"), says(3, "c")])];
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 1_500 }, &tx, true, true);
        s.centre.written = 0;
        s.look(true, 0);
        s.centre.written = 1_500;
        pass(&mut s, 1_000);
        answers(&rx);
        ask(&mut s, Cmd::Banner(1));
        assert_eq!(answers(&rx), [], "one is new, but another one listed has no words yet");
        pass(&mut s, 60_000);
        assert_eq!((answers(&rx), s.wait(60_000)), (vec![(1, 1)], None));
    }

    #[test]
    fn an_early_banner_gets_a_bounded_second_look() {
        let (now, asks) = (Cell::new(1_000), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let lists = vec![(0, vec![says(1, "a")]), (1_250, vec![says(1, "a"), says(2, "b")])];
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 0 }, &tx, true, true);
        s.look(true, 1_000);
        assert_eq!(told(&rx), [[1]]);
        ask(&mut s, Cmd::Banner(1));
        assert_eq!((told(&rx).len(), s.wait(1_000)), (0, Some(Duration::from_millis(LATE_MS))), "not in the list yet");
        pass(&mut s, 1_000 + LATE_MS);
        assert_eq!(told(&rx), [vec![1, 2]]);
        assert_eq!(s.wait(now.get()), None, "found, so that is all");
        pass(&mut s, 60_000);
        assert_eq!((told(&rx).len(), asks.listed.get()), (0, 3));
    }

    #[test]
    fn an_unmatched_banner_goes_back_to_sleep() {
        let (now, asks) = (Cell::new(1_000), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists: vec![(0, vec![says(1, "a")])], written: 0 }, &tx, true, true);
        s.look(true, 1_000);
        told(&rx);
        ask(&mut s, Cmd::Banner(1));
        assert_eq!((asks.listed.get(), asks.read.get()), (2, 1), "the same ones are listed: nothing to read");
        pass(&mut s, 60_000);
        assert_eq!((asks.listed.get(), asks.read.get()), (4, 2), "two more looks, and only the last one reads");
        assert_eq!((told(&rx).len(), s.wait(60_000)), (0, None));
    }

    #[test]
    fn banners_one_after_the_other_dont_put_off_the_look() {
        let (now, asks) = (Cell::new(0), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let lists = vec![(0, vec![says(1, "a")]), (250, vec![says(1, "b")])];
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 0 }, &tx, false, true);
        s.look(true, 0);
        told(&rx);
        for at in [0, 100, 200] {
            pass(&mut s, at);
            ask(&mut s, Cmd::Banner(at));
        }
        assert_eq!(s.wait(200), Some(Duration::from_millis(100)));
        pass(&mut s, 300);
        assert_eq!(told(&rx), [[1]], "something was written, so the same one is read again");
        assert_eq!(s.wait(300), None);
    }

    #[test]
    fn words_that_change_under_the_same_number_are_told_once() {
        let (now, asks) = (Cell::new(0), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let lists = vec![(0, vec![says(7, "v1")]), (1_000, vec![says(7, "v2")])];
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 0 }, &tx, true, true);
        s.look(true, 0);
        told(&rx);
        // Nothing was written since: nobody who looks has the words read again.
        ask(&mut s, Cmd::Refresh);
        assert_eq!((asks.read.get(), s.wait(0)), (1, None));
        // Windows says so before it is written down.
        pass(&mut s, 900);
        ask(&mut s, Cmd::Changed);
        assert_eq!(told(&rx).len(), 0);
        pass(&mut s, 60_000);
        assert_eq!((told(&rx), s.wait(60_000)), (vec![vec![7]], None));
        for _ in 0..3 {
            ask(&mut s, Cmd::Changed);
        }
        pass(&mut s, 120_000);
        assert_eq!((told(&rx).len(), s.wait(120_000)), (0, None), "the same words once more are no news");
    }

    #[test]
    fn whoever_opens_the_tab_sees_what_was_written_meanwhile() {
        let (now, asks) = (Cell::new(0), Asks::default());
        let (tx, rx) = EventSender::new(Default::default());
        let lists = vec![(0, vec![says(7, "v1")]), (1_000, vec![says(7, "v2")])];
        let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists, written: 0 }, &tx, true, true);
        s.look(true, 0);
        told(&rx);
        pass(&mut s, 5_000);
        ask(&mut s, Cmd::Refresh);
        assert_eq!((told(&rx), s.wait(5_000)), (vec![vec![7]], None));
    }

    #[test]
    fn banner_checks_never_retry_dismiss() {
        // Windows goes on listing what was taken away. How often is it asked to
        // take it away, with and without a banner meanwhile?
        let removed = |banner: bool| {
            let (now, asks) = (Cell::new(0), Asks::default());
            let (tx, _rx) = EventSender::new(Default::default());
            let mut s = Service::new(MadeUp { now: &now, asks: &asks, lists: vec![(0, vec![says(1, "a"), says(2, "b")])], written: 0 }, &tx, true, true);
            s.look(true, 0);
            ask(&mut s, Cmd::Dismiss(says(1, "a").key()));
            if banner {
                ask(&mut s, Cmd::Banner(1));
            }
            pass(&mut s, 60_000);
            assert_eq!(s.wait(60_000), None);
            asks.removed.take()
        };
        assert_eq!(removed(false), [1, 1]);
        assert_eq!(removed(true), [1, 1]);
    }
}
