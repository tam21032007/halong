//! Hiding and restoring Windows' own taskbar.
//!
//! While ours runs, Windows' bar is switched to auto-hide (so the screen
//! space it reserves is freed) and its windows are hidden. Its original
//! auto-hide setting is written to a note, a small file, *before* anything
//! changes, and the note stays until the taskbar is really back. So every way
//! out (quitting, the guard, the next start) can put it back exactly.
//!
//! Whoever asks Explorer for something waits for its answer, and an Explorer
//! that hangs never gives one. So a thread of its own does the asking, one
//! thing after the other, and the dock waits for a moment at most.
//!
//! The asking and `settle` are from Smooth (GPL-3.0-only), changed since.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PtInRect};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_GETTASKBARPOS, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_OBJECT_SHOW, FindWindowExW, GetCursorPos, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, MSG, OBJID_WINDOW, PM_NOREMOVE,
    PM_QS_SENDMESSAGE, PeekMessageW, SW_HIDE, SW_SHOWNA, ShowWindow, WINEVENT_OUTOFCONTEXT,
};
use windows::core::{PCWSTR, w};

use super::geometry::{Side, side_from_abe};
use super::{winwatch, workarea};
use crate::layout::RectI;
use crate::log;
use crate::setup::smooth::{self, State};

/// How long the interface waits for an answer of Explorer's.
pub const PATIENCE: Duration = Duration::from_secs(2);

/// What to put back when Windows' bar is restored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Marker {
    pub autohide_was: bool,
}

impl Marker {
    pub fn to_text(&self) -> String {
        format!("autohide_was={}\n", u8::from(self.autohide_was))
    }

    pub fn parse(s: &str) -> Option<Marker> {
        match s.trim().strip_prefix("autohide_was=")? {
            "1" => Some(Marker { autohide_was: true }),
            "0" => Some(Marker { autohide_was: false }),
            _ => None,
        }
    }
}

/// The marker as found on disk: no file means nothing to restore; a file we
/// can't read still means Windows' bar may be hidden, so restore it with
/// auto-hide off (Windows' default).
pub fn marker_from_file(text: Option<&str>) -> Option<Marker> {
    text.map(|t| Marker::parse(t).unwrap_or(Marker { autohide_was: false }))
}

pub fn marker_path() -> PathBuf {
    crate::config::data_dir().join("taskbar-hidden.txt")
}

/// What this program noted last. Somebody may empty the data folder while the
/// taskbar is hidden, and it comes back all the same.
static NOTED: Mutex<Option<Marker>> = Mutex::new(None);

fn noted() -> MutexGuard<'static, Option<Marker>> {
    NOTED.lock().unwrap_or_else(|e| e.into_inner())
}

fn marker_at(file: &Path) -> Option<Marker> {
    let text = std::fs::read(file).ok().map(|b| String::from_utf8_lossy(&b).into_owned());
    marker_from_file(text.as_deref())
}

fn read_marker() -> Option<Marker> {
    marker_at(&marker_path()).or(*noted())
}

/// Whether Windows' taskbar is still to be given back.
pub fn note_left() -> bool {
    noted().is_some() || marker_path().exists()
}

fn write_marker(m: &Marker) -> std::io::Result<()> {
    crate::kept::write_plain(&marker_path(), m.to_text().as_bytes())?;
    *noted() = Some(*m);
    Ok(())
}

/// Whether the guard would find the note, should this program end now. One that
/// somebody took away is written again.
fn is_noted_on_disk() -> bool {
    let known = *noted();
    marker_path().exists() || known.is_some_and(|m| write_marker(&m).is_ok())
}

// ---- Explorer's windows ----

/// Whether a program is the one that owns Windows' taskbar. Others have windows
/// of the same class: ours for the tray icons, and Smooth's.
fn is_explorer(program: &str) -> bool {
    program.rsplit(['\\', '/']).next().is_some_and(|n| n.eq_ignore_ascii_case("explorer.exe"))
}

/// The windows known to be Explorer's, with its process: they are asked for
/// with every move of a window.
static EXPLORERS: Mutex<Vec<(isize, u32)>> = Mutex::new(Vec::new());
const MOST_KNOWN: usize = 16;

fn belongs_to_explorer(h: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut known = EXPLORERS.lock().unwrap_or_else(|e| e.into_inner());
    let this = (h.0 as isize, pid);
    if known.contains(&this) {
        return true;
    }
    let yes = crate::taskmgr::sys::exe_path(pid).is_some_and(|p| is_explorer(&p));
    if yes {
        if known.len() == MOST_KNOWN {
            known.clear();
        }
        known.push(this);
    }
    yes
}

fn windows_of_class(class: PCWSTR) -> Vec<HWND> {
    let mut out = Vec::new();
    let mut after: Option<HWND> = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, class, None) {
            if h.is_invalid() {
                break;
            }
            if belongs_to_explorer(h) {
                out.push(h);
            }
            after = Some(h);
        }
    }
    out
}

/// Windows' taskbar windows (main and per-monitor), never ours or another
/// program's.
pub fn explorer_trays() -> Vec<HWND> {
    let mut all = windows_of_class(w!("Shell_TrayWnd"));
    all.extend(windows_of_class(w!("Shell_SecondaryTrayWnd")));
    all
}

fn is_shown(h: HWND) -> bool {
    unsafe { IsWindowVisible(h) }.as_bool()
}

/// Where Windows' taskbars are (screen px), only those shown or hidden.
fn tray_rects(shown: bool) -> Vec<RectI> {
    explorer_trays()
        .into_iter()
        .filter(|h| is_shown(*h) == shown)
        .filter_map(|h| {
            let mut r = RECT::default();
            unsafe { GetWindowRect(h, &mut r) }.ok()?;
            Some(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
        })
        .collect()
}

/// Where Windows' taskbars are while hidden: space Windows may still count
/// as taken.
pub fn hidden_tray_rects() -> Vec<RectI> {
    tray_rects(false)
}

/// Windows' main taskbar window (Explorer's `Shell_TrayWnd`), never ours.
pub fn explorer_main_tray() -> Option<HWND> {
    windows_of_class(w!("Shell_TrayWnd")).into_iter().next()
}

// ---- asking Explorer ----

type Job = Box<dyn FnOnce() + Send>;

/// Does one thing after the other on a thread of its own.
struct Asker {
    jobs: Sender<Job>,
    /// Somebody gave up waiting, and it still sits there: nobody else waits.
    stuck: Arc<AtomicBool>,
    /// How many wait for an answer just now: what only sleeps makes way.
    waiting: AtomicUsize,
}

impl Asker {
    fn start() -> Asker {
        let (jobs, todo) = channel::<Job>();
        let stuck = Arc::new(AtomicBool::new(false));
        let done = stuck.clone();
        let spawned = std::thread::Builder::new().name("taskbar-ask".into()).spawn(move || {
            for job in todo {
                job();
                done.store(false, Ordering::SeqCst);
            }
        });
        if let Err(e) = spawned {
            log::debug(&format!("taskbar: nobody can ask Explorer: {e}"));
        }
        Asker { jobs, stuck, waiting: AtomicUsize::new(0) }
    }

    fn ask(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }

    /// The answer to `job`, once everything before it is done; `None` when
    /// that takes longer than `limit`. It is done later all the same.
    fn asked<R: Send + 'static>(&self, limit: Duration, job: impl FnOnce() -> R + Send + 'static) -> Option<R> {
        let (tx, rx) = channel();
        self.ask(move || {
            let _ = tx.send(job());
        });
        if self.stuck.load(Ordering::SeqCst) {
            return None;
        }
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let answer = wait_for(&rx, limit);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        if answer.is_none() {
            self.stuck.store(true, Ordering::SeqCst);
        }
        answer
    }

    /// The same, and an answer that takes longer isn't lost: `later` gets it.
    fn asked_or_later<R: Send + 'static>(&self, limit: Duration, job: impl FnOnce() -> R + Send + 'static, later: impl FnOnce(R) + Send + 'static) -> Option<R> {
        // Whether nobody waits any more, and the answer if it came just before.
        let between = Arc::new(Mutex::new((false, None)));
        let there = between.clone();
        self.asked(limit, move || {
            let answer = job();
            let mut b = there.lock().unwrap_or_else(|e| e.into_inner());
            if b.0 {
                drop(b);
                later(answer);
            } else {
                b.1 = Some(answer);
            }
        });
        let mut b = between.lock().unwrap_or_else(|e| e.into_inner());
        b.0 = true;
        b.1.take()
    }
}

fn wait_for<R>(rx: &Receiver<R>, limit: Duration) -> Option<R> {
    let since = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(5)) {
            Ok(r) => return Some(r),
            Err(RecvTimeoutError::Timeout) if since.elapsed() < limit => unsafe {
                // Explorer may be waiting for one of our windows itself. This
                // lets them answer, and nothing else.
                let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
            },
            Err(_) => return None,
        }
    }
}

static ASKER: OnceLock<Asker> = OnceLock::new();

/// Has it done, without waiting for it.
pub fn ask(job: impl FnOnce() + Send + 'static) {
    ASKER.get_or_init(Asker::start).ask(job);
}

/// Has it done and waits for its answer, but no longer than `PATIENCE`.
pub fn asked<R: Send + 'static>(job: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    ASKER.get_or_init(Asker::start).asked(PATIENCE, job)
}

/// The program ends.
static LEAVING: AtomicBool = AtomicBool::new(false);

/// As the program ends: what was asked and not waited for gets a moment. What
/// takes longer is the guard's.
pub fn finish() {
    LEAVING.store(true, Ordering::SeqCst);
    if let Some(a) = ASKER.get() {
        a.asked(PATIENCE, || ());
    }
}

fn appbar_data(hwnd: HWND, lparam: isize) -> APPBARDATA {
    APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: hwnd, lParam: LPARAM(lparam), ..Default::default() }
}

fn autohide_on(main: HWND) -> bool {
    let mut d = appbar_data(main, 0);
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut d) } as u32;
    state & ABS_AUTOHIDE != 0
}

fn set_autohide(main: HWND, on: bool) {
    let mut d = appbar_data(main, if on { ABS_AUTOHIDE as isize } else { 0 });
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut d);
    }
}

/// The edge Windows' own taskbar is on: `Some(None)` when there is none. `None`
/// when there is no answer for now, which is something else: `later` gets it.
/// It is the edge from before the taskbar was hidden all the same, as one
/// thing is done after the other.
pub fn windows_side(later: impl FnOnce(Option<Side>) + Send + 'static) -> Option<Option<Side>> {
    let look = || {
        let mut d = appbar_data(HWND::default(), 0);
        let ok = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut d) } != 0;
        if ok { side_from_abe(d.uEdge) } else { None }
    };
    ASKER.get_or_init(Asker::start).asked_or_later(PATIENCE, look, later)
}

// ---- the order of things ----

/// What hiding and giving back need of Windows. A test has one of its own that
/// writes down what is done to it.
trait Desk {
    /// Explorer has its taskbar.
    fn there(&self) -> bool;
    fn note(&self) -> Option<Marker>;
    fn write_note(&self, m: &Marker) -> std::io::Result<()>;
    fn clear_note(&self);
    /// Whether the taskbar hides by itself, as the person wants it.
    fn autohide(&self) -> bool;
    fn set_autohide(&self, on: bool);
    /// Shows or hides all its windows.
    fn show(&self, on: bool);
    /// The main one is in sight.
    fn shown(&self) -> bool;
    /// The screens' room is Windows' taskbar's again.
    fn give_room(&self, m: &Marker);
}

/// Note first, then hide. A note that is there already (a restore that didn't
/// finish) is kept, so what the person had is never overwritten by our own
/// auto-hide.
fn hide_on(d: &impl Desk) -> Result<(), String> {
    if !d.there() {
        return Err("Windows' taskbar was not found".into());
    }
    let m = d.note().unwrap_or_else(|| Marker { autohide_was: d.autohide() });
    d.write_note(&m).map_err(|e| format!("can't save the taskbar marker: {e}"))?;
    d.set_autohide(true);
    d.show(false);
    Ok(())
}

/// Gives the taskbar back as it was, and only then forgets how that is. False
/// while there is no taskbar to give back: the note stays for later.
fn restore_on(d: &impl Desk) -> bool {
    let Some(m) = d.note() else { return true };
    if !d.there() {
        return false;
    }
    d.show(true);
    d.set_autohide(m.autohide_was);
    // Another copy may have hidden it in the meantime.
    d.show(true);
    // Explorer may have ended over it, and the new one knows nothing of this.
    if !d.there() || !d.shown() {
        return false;
    }
    d.give_room(&m);
    d.clear_note();
    true
}

/// Only what Windows remembers beyond the sign-out: whether the taskbar hides by
/// itself. It stays out of sight, and noted, for the session may go on after all.
fn unset_on(d: &impl Desk) {
    if let Some(m) = d.note().filter(|_| d.there()) {
        d.set_autohide(m.autohide_was);
    }
}

/// It is to be hidden. Not any more once it is being given back, so that
/// nothing asked for before that hides it again.
static HIDING: AtomicBool = AtomicBool::new(false);
/// The last one given back hides by itself: it can come back stuck in view.
static MAY_STICK: AtomicBool = AtomicBool::new(false);

/// Windows' real taskbar.
#[derive(Default)]
struct Windows {
    /// The strips our docks held.
    docks: Vec<RectI>,
    /// Where the note is, if it is that of a copy in another folder.
    elsewhere: Option<PathBuf>,
}

fn forget(note: &Path) {
    match std::fs::remove_file(note) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => log::debug(&format!("taskbar marker not removed: {e}")),
        _ => {}
    }
}

impl Desk for Windows {
    fn there(&self) -> bool {
        explorer_main_tray().is_some()
    }

    fn note(&self) -> Option<Marker> {
        self.elsewhere.as_deref().map_or_else(read_marker, marker_at)
    }

    fn write_note(&self, m: &Marker) -> std::io::Result<()> {
        write_marker(m)
    }

    fn clear_note(&self) {
        MAY_STICK.store(self.note().is_some_and(|m| m.autohide_was), Ordering::SeqCst);
        if let Some(note) = &self.elsewhere {
            return forget(note);
        }
        *noted() = None;
        forget(&marker_path());
    }

    fn autohide(&self) -> bool {
        // Smooth may have ended without giving the taskbar back. Then it hides
        // by itself because of Smooth, whose note knows better.
        explorer_main_tray().is_some_and(autohide_on) && smooth::noted_autohide().unwrap_or(true)
    }

    fn set_autohide(&self, on: bool) {
        if let Some(main) = explorer_main_tray() {
            set_autohide(main, on);
        }
    }

    fn show(&self, on: bool) {
        if !on {
            return cover();
        }
        for h in explorer_trays() {
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNA);
            }
        }
    }

    fn shown(&self) -> bool {
        explorer_main_tray().is_some_and(is_shown)
    }

    fn give_room(&self, m: &Marker) {
        workarea::give_back(&self.docks, &if m.autohide_was { Vec::new() } else { tray_rects(true) });
    }
}

/// Hides the windows of Windows' taskbar. The one place that does, and never
/// without the note. Waits for Explorer: only for the thread that asks.
fn cover() {
    if !HIDING.load(Ordering::SeqCst) || !is_noted_on_disk() {
        return;
    }
    for h in explorer_trays().into_iter().filter(|h| is_shown(*h)) {
        unsafe {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
}

/// Hides Windows' taskbar, saving what to restore first. If Explorer doesn't
/// answer for a while, it is hidden as soon as it does.
pub fn hide() {
    HIDING.store(true, Ordering::SeqCst);
    let job = || if HIDING.load(Ordering::SeqCst) { hide_on(&Windows::default()) } else { Err("no longer wanted".into()) };
    match asked(job) {
        Some(Ok(())) => {}
        Some(Err(e)) => log::debug(&format!("taskbar: {e}")),
        None => log::debug("taskbar: Explorer doesn't answer yet"),
    }
}

/// Hides Windows' taskbar windows again (Explorer may re-show them).
pub fn rehide() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    let wanted = HIDING.load(Ordering::SeqCst) && explorer_trays().into_iter().any(is_shown);
    if wanted && !ASKED.swap(true, Ordering::SeqCst) {
        ask(|| {
            ASKED.store(false, Ordering::SeqCst);
            cover();
        });
    }
}

/// Whether a window of that class is a taskbar of Windows'.
fn is_tray_class(class: &str) -> bool {
    matches!(class, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

/// Hides Windows' taskbar the moment Explorer shows it, for as long as this
/// lives: Explorer does so on its own now and then (an app asking for
/// attention, a screen coming or going), without any window coming to the
/// front, and its bar would stay beside ours until the next click.
pub struct Keeper(HWINEVENTHOOK);

impl Keeper {
    /// Watches the Explorer that runs now; `None` without one.
    pub fn start() -> Option<Keeper> {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(explorer_main_tray()?, Some(&mut pid));
            // 0 would mean every process.
            if pid == 0 {
                return None;
            }
            let hook = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), pid, 0, WINEVENT_OUTOFCONTEXT);
            (!hook.is_invalid()).then_some(Keeper(hook))
        }
    }
}

impl Drop for Keeper {
    fn drop(&mut self) {
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
    }
}

unsafe extern "system" fn on_show(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if object == OBJID_WINDOW.0 && child == 0 && is_tray_class(&winwatch::class_of(hwnd)) {
        rehide();
    }
}

/// Ends Explorer, which somebody has asked for: Windows starts it again by itself.
/// All of its windows close.
pub fn restart() {
    let mut pid = 0;
    if let Some(tray) = explorer_main_tray() {
        unsafe { GetWindowThreadProcessId(tray, Some(&mut pid)) };
    }
    let started = std::thread::Builder::new().name("restart explorer".into()).spawn(move || {
        if pid != 0 {
            super::buttons::end_program(pid);
        }
        std::thread::sleep(Duration::from_secs(3));
        // Usually it is back by now.
        if explorer_main_tray().is_none() {
            crate::controls::system::open("explorer.exe");
        }
    });
    if let Err(e) = started {
        crate::log::debug(&format!("taskbar: Explorer isn't restarted: {e}"));
    }
}

/// How often a taskbar is looked for that Explorer doesn't have just now, once
/// a second. It has crashed, or is only starting.
pub const LOOKS: u32 = 600;
/// How long things take to calm down after it is back.
pub const CALM: Duration = Duration::from_secs(2);

/// Whether the taskbar is ours to give back while Smooth is there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Give {
    Now,
    /// Not known yet: Smooth may be about to take it.
    Later,
    /// It is Smooth's. Ours comes after it.
    Never,
}

/// That Smooth runs isn't enough to leave the taskbar to it: with "Replace the
/// taskbar" off it would never come back.
fn give(smooth: State) -> Give {
    match smooth {
        State::HasTaskbar => Give::Never,
        State::Starts => Give::Later,
        State::Away | State::Comes | State::Beside | State::Goes => Give::Now,
    }
}

/// Shows Windows' taskbar again with its original auto-hide setting and
/// removes the note. `docks`: the strips our docks held. Waits a moment at
/// most: what isn't done by then goes on, and is the guard's once we end.
pub fn give_back(docks: Vec<RectI>) {
    HIDING.store(false, Ordering::SeqCst);
    // Without a note too: hiding it may be going on just now.
    if ASKER.get().is_none() && !note_left() {
        return;
    }
    match give(smooth::state()) {
        Give::Never => return,
        Give::Later => {}
        Give::Now => {
            let first = docks.clone();
            if asked(move || restore_on(&Windows { docks: first, ..Windows::default() })) != Some(true) {
                log::debug("taskbar: Windows' taskbar isn't back yet");
            }
        }
    }
    ask(move || keep_giving(docks, LOOKS));
}

/// Until it is back, or wanted hidden again. `looks`: how many are left.
fn keep_giving(docks: Vec<RectI>, looks: u32) {
    let desk = Windows { docks, ..Windows::default() };
    for left in (0..looks).rev() {
        // By now somebody may want it hidden, and has it hidden before this.
        if HIDING.load(Ordering::SeqCst) {
            return;
        }
        match give(smooth::state()) {
            Give::Never => return,
            Give::Now if restore_on(&desk) => break,
            Give::Now | Give::Later => {}
        }
        match rest(Duration::from_secs(1)) {
            Rest::Over => {}
            Rest::Unwanted => return,
            Rest::Asked => return ask(move || keep_giving(desk.docks, left)),
        }
    }
    if MAY_STICK.load(Ordering::SeqCst) {
        match rest(CALM) {
            Rest::Over => settle(),
            Rest::Unwanted => {}
            // Given back already: only the calm starts over.
            Rest::Asked => ask(move || keep_giving(desk.docks, 1)),
        }
    }
}

/// How a time of waiting for things to calm down ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rest {
    Over,
    /// Something else is wanted now: this isn't any more.
    Unwanted,
    /// Somebody waits for an answer: they come first, and this goes on after.
    Asked,
}

fn rest(time: Duration) -> Rest {
    let unwanted = || HIDING.load(Ordering::SeqCst) || LEAVING.load(Ordering::SeqCst);
    rest_while(time, unwanted, || ASKER.get().is_some_and(|a| a.waiting.load(Ordering::SeqCst) > 0))
}

fn rest_while(time: Duration, unwanted: impl Fn() -> bool, asked: impl Fn() -> bool) -> Rest {
    let since = Instant::now();
    while since.elapsed() < time {
        if unwanted() {
            return Rest::Unwanted;
        }
        // First a moment: whoever has just got an answer still counts.
        std::thread::sleep(Duration::from_millis(50).min(time));
        if asked() {
            return if unwanted() { Rest::Unwanted } else { Rest::Asked };
        }
    }
    Rest::Over
}

/// Whether something is left for the guard, should this program end now: the
/// note, an Explorer that hasn't answered, or a taskbar that may need `settle`.
pub fn needs_the_guard() -> bool {
    note_left() || MAY_STICK.load(Ordering::SeqCst) || ASKER.get().is_some_and(|a| a.stuck.load(Ordering::SeqCst))
}

/// The same for whoever has time to wait (the guard, `--restore`): once.
/// True when there is nothing left to give back.
pub fn restore() -> bool {
    !note_left() || (give(smooth::state()) == Give::Now && restore_on(&Windows::default()))
}

/// The same for the copy whose data are in the folder `data`: once its files are
/// gone, nobody knows any more how the taskbar was.
pub fn restore_for(data: &Path) -> bool {
    let note = data.join(marker_path().file_name().unwrap_or_default());
    !note.exists() || (give(smooth::state()) == Give::Now && restore_on(&Windows { elsewhere: Some(note), ..Windows::default() }))
}

/// Shows it, whatever is noted, and changes nothing else.
pub fn show_only() {
    Windows::default().show(true);
}

/// Whether the taskbar's own setting is put right at sign-out already. Otherwise
/// the dock is there soon after the next one and takes the taskbar as it is,
/// which spares the person a blink (#21). `ours`, `smooths`: which of the two
/// programs starts at sign-in. Smooth would note what we changed as theirs.
fn unsets_at_sign_out(ours: bool, smooths: bool) -> bool {
    !ours || smooths
}

/// Windows signs out or shuts down, and this program ends with it. What the
/// person set for the taskbar would stay changed for as long as we don't start.
pub fn sign_out() {
    if !note_left() || give(smooth::state()) != Give::Now || !unsets_at_sign_out(crate::autostart::on(), smooth::starts_with_windows()) {
        return;
    }
    if asked(|| unset_on(&Windows::default())).is_none() {
        log::debug("taskbar: Explorer didn't answer at sign-out");
    }
}

/// At start: a note left by a run that didn't end cleanly means Windows'
/// bar may still be hidden; put it back before anything else.
pub fn recover_at_startup() {
    if note_left() {
        log::debug("taskbar: restoring Windows' taskbar left hidden by an earlier run");
        give_back(Vec::new());
    }
}

/// A taskbar that hides itself can come back stuck in view, until the pointer
/// passes over it. Called once things have calmed down.
pub fn settle() {
    let Some(main) = explorer_main_tray() else { return };
    if !note_left() && give(smooth::state()) == Give::Now && autohide_on(main) && explorer_trays().into_iter().any(is_stuck) {
        set_autohide(main, false);
        set_autohide(main, true);
    }
}

fn is_stuck(h: HWND) -> bool {
    let (mut r, mut p) = (RECT::default(), POINT::default());
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetCursorPos(&mut p);
        let known = is_shown(h) && GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool();
        // Under the pointer it is in use.
        known && !PtInRect(&r, p).as_bool() && mostly_inside(r, mi.rcMonitor)
    }
}

/// Whether more than half of `r` is on the screen `s`: tucked away, only a line
/// of it is.
fn mostly_inside(r: RECT, s: RECT) -> bool {
    let size = |r: RECT| i64::from((r.right - r.left).max(0)) * i64::from((r.bottom - r.top).max(0));
    let both = RECT { left: r.left.max(s.left), top: r.top.max(s.top), right: r.right.min(s.right), bottom: r.bottom.min(s.bottom) };
    size(both) * 2 > size(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn marker_round_trips() {
        for v in [true, false] {
            assert_eq!(Marker::parse(&Marker { autohide_was: v }.to_text()), Some(Marker { autohide_was: v }));
        }
    }

    #[test]
    fn only_windows_taskbars_are_kept_hidden() {
        assert!(is_tray_class("Shell_TrayWnd") && is_tray_class("Shell_SecondaryTrayWnd"));
        // The desktop, File Explorer, Start's and Alt+Tab's window.
        for other in ["Progman", "WorkerW", "CabinetWClass", "XamlExplorerHostIslandWindow", ""] {
            assert!(!is_tray_class(other), "{other}");
        }
    }

    #[test]
    fn unreadable_marker_still_restores_with_autohide_off() {
        assert_eq!(marker_from_file(None), None);
        assert_eq!(marker_from_file(Some("garbage")), Some(Marker { autohide_was: false }));
        assert_eq!(marker_from_file(Some("autohide_was=1\n")), Some(Marker { autohide_was: true }));
    }

    #[test]
    fn only_explorers_windows_are_windows_taskbar() {
        assert!(is_explorer(r"C:\Windows\explorer.exe") && is_explorer(r"C:\WINDOWS\Explorer.EXE"));
        // Other taskbars have a window of the same class.
        for other in [r"C:\Users\A\AppData\Local\Programs\Smooth\smooth.exe", r"D:\explorer.exe\bar.exe", r"C:\notexplorer.exe", ""] {
            assert!(!is_explorer(other), "{other}");
        }
    }

    /// A desktop that writes down what is done to it.
    #[derive(Default)]
    struct Pretend {
        there: Cell<bool>,
        note: Cell<Option<Marker>>,
        autohide: Cell<bool>,
        shown: Cell<bool>,
        read_only: bool,
        /// Explorer ends as soon as it is told to hide or not.
        dies: bool,
        did: RefCell<Vec<String>>,
    }

    impl Pretend {
        fn new(autohide: bool) -> Pretend {
            Pretend { there: true.into(), shown: true.into(), autohide: autohide.into(), ..Default::default() }
        }

        fn say(&self, what: impl Into<String>) {
            self.did.borrow_mut().push(what.into());
        }

        /// What was done since the last look.
        fn did(&self) -> Vec<String> {
            self.did.take()
        }
    }

    impl Desk for Pretend {
        fn there(&self) -> bool {
            self.there.get()
        }

        fn note(&self) -> Option<Marker> {
            self.note.get()
        }

        fn write_note(&self, m: &Marker) -> std::io::Result<()> {
            if self.read_only {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            self.say("note");
            self.note.set(Some(*m));
            Ok(())
        }

        fn clear_note(&self) {
            assert!(self.shown.get() && self.there.get(), "the note goes only once the taskbar is back");
            self.say("forget");
            self.note.set(None);
        }

        fn autohide(&self) -> bool {
            self.autohide.get()
        }

        fn set_autohide(&self, on: bool) {
            assert!(self.note.get().is_some(), "nothing is changed without a note");
            self.say(format!("autohide {on}"));
            self.autohide.set(on);
            if self.dies {
                self.there.set(false);
            }
        }

        fn show(&self, on: bool) {
            assert!(on || self.note.get().is_some(), "never hidden without a note");
            self.say(if on { "show" } else { "hide" });
            self.shown.set(on);
        }

        fn shown(&self) -> bool {
            self.shown.get()
        }

        fn give_room(&self, _: &Marker) {
            self.say("room");
        }
    }

    #[test]
    fn the_note_comes_before_everything_else() {
        for was in [false, true] {
            let d = Pretend::new(was);
            assert_eq!(hide_on(&d), Ok(()));
            assert_eq!(d.did(), ["note", "autohide true", "hide"]);
            assert_eq!(d.note(), Some(Marker { autohide_was: was }));
            // Hidden again (Explorer restarted): what was noted stays, though
            // the taskbar hides by itself now because of us.
            assert_eq!(hide_on(&d), Ok(()));
            assert_eq!(d.did(), ["note", "autohide true", "hide"]);
            assert_eq!(d.note(), Some(Marker { autohide_was: was }));
            assert!(restore_on(&d));
            assert_eq!((d.shown(), d.autohide(), d.note()), (true, was, None));
        }
    }

    #[test]
    fn without_a_note_nothing_is_hidden() {
        let d = Pretend { read_only: true, ..Pretend::new(false) };
        assert!(hide_on(&d).is_err());
        let gone = Pretend::new(false);
        gone.there.set(false);
        assert!(hide_on(&gone).is_err());
        for d in [d, gone] {
            assert!(d.did().is_empty() && d.shown() && !d.autohide(), "all as it was");
        }
    }

    #[test]
    fn the_note_stays_until_the_taskbar_is_really_back() {
        let d = Pretend::new(true);
        hide_on(&d).unwrap();
        d.did();
        // Explorer isn't there.
        d.there.set(false);
        assert!(!restore_on(&d));
        assert_eq!((d.did(), d.note()), (Vec::new(), Some(Marker { autohide_was: true })));
        // It ends just as it is asked.
        let d = Pretend { dies: true, ..Pretend::new(true) };
        d.note.set(Some(Marker { autohide_was: false }));
        assert!(!restore_on(&d) && d.note().is_some());
        // It is back.
        d.there.set(true);
        let d = Pretend { dies: false, ..d };
        d.did();
        assert!(restore_on(&d));
        assert_eq!(d.did(), ["show", "autohide false", "show", "room", "forget"]);
        assert!(restore_on(&d) && d.did().is_empty(), "nothing left to do");
    }

    #[test]
    fn beside_a_smooth_that_leaves_the_taskbar_alone_it_comes_back() {
        // It runs, but has no note: "Replace the taskbar" is off there.
        assert_eq!(give(State::Beside), Give::Now);
        assert_eq!(give(State::HasTaskbar), Give::Never);
        assert_eq!(give(State::Starts), Give::Later, "it may write its note in a moment");
        assert_eq!([State::Away, State::Comes, State::Goes].map(give), [Give::Now; 3]);
    }

    #[test]
    fn at_sign_out_only_the_persons_setting_is_put_back() {
        let d = Pretend::new(false);
        hide_on(&d).unwrap();
        d.did();
        unset_on(&d);
        assert_eq!(d.did(), ["autohide false"], "nothing shows");
        assert_eq!(d.note(), Some(Marker { autohide_was: false }), "the session may go on after all");
        // The next dock hides it again, and still knows how it was.
        hide_on(&d).unwrap();
        assert!(restore_on(&d) && !d.autohide());
        let nothing = Pretend::new(true);
        unset_on(&nothing);
        assert!(nothing.did().is_empty());
        // Only the dock coming back by itself makes up for it.
        assert_eq!([(true, false), (false, false), (true, true), (false, true)].map(|(o, s)| unsets_at_sign_out(o, s)), [false, true, true, true]);
    }

    #[test]
    fn the_note_of_a_copy_elsewhere_is_read_and_goes() {
        let note = std::env::temp_dir().join(format!("np-note-{}.txt", std::process::id()));
        let there = Windows { elsewhere: Some(note.clone()), ..Windows::default() };
        assert_eq!(there.note(), None);
        std::fs::write(&note, Marker { autohide_was: true }.to_text()).unwrap();
        assert_eq!(there.note(), Some(Marker { autohide_was: true }));
        there.clear_note();
        assert!(!note.exists());
        MAY_STICK.store(false, Ordering::SeqCst);
    }

    #[test]
    fn nobody_waits_for_an_explorer_that_does_not_answer() {
        let a = Asker::start();
        let (tx, rx) = channel::<()>();
        let (done, order) = channel();
        let first = done.clone();
        a.ask(move || {
            let _ = rx.recv();
            let _ = first.send(1);
        });
        a.ask(move || {
            let _ = done.send(2);
        });
        assert_eq!(a.asked(Duration::from_millis(30), || 3), None, "it is still busy, and we go on");
        let since = Instant::now();
        assert_eq!(a.asked(Duration::from_secs(60), || 4), None);
        assert!(since.elapsed() < Duration::from_secs(10), "nobody waits a second time for the same");
        drop(tx);
        assert_eq!(order.iter().collect::<Vec<_>>(), [1, 2], "all of it is done, in its order");
        // It answers again, and is waited for again.
        let since = Instant::now();
        while a.asked(Duration::from_secs(5), || 5).is_none() {
            assert!(since.elapsed() < Duration::from_secs(10));
        }
    }

    #[test]
    fn a_late_answer_is_no_answer_and_still_comes() {
        let a = Asker::start();
        let (late, came) = channel();
        let say = |late: &Sender<Option<i32>>| {
            let late = late.clone();
            move |r| {
                let _ = late.send(r);
            }
        };
        // "There is none" is an answer.
        assert_eq!(a.asked_or_later(Duration::from_secs(60), || None, say(&late)), Some(None));
        let (tx, rx) = channel::<()>();
        a.ask(move || {
            let _ = rx.recv();
        });
        assert_eq!(a.asked_or_later(Duration::from_millis(30), || Some(7), say(&late)), None);
        assert!(came.try_recv().is_err(), "nobody was told anything yet");
        drop(tx);
        assert_eq!(came.recv_timeout(Duration::from_secs(60)), Ok(Some(7)), "each one once: the first was no late one");
    }

    #[test]
    fn what_only_sleeps_makes_way_for_whoever_waits() {
        let long = Duration::from_secs(60);
        assert_eq!(rest_while(Duration::ZERO, || true, || true), Rest::Over);
        assert_eq!(rest_while(long, || true, || false), Rest::Unwanted);
        let since = Instant::now();
        assert_eq!(rest_while(long, || false, || true), Rest::Asked);
        assert!(since.elapsed() < Duration::from_secs(10));
        // Wanted hidden while somebody waits for just that: it isn't given back.
        let looks = Cell::new(0);
        assert_eq!(rest_while(long, || looks.replace(looks.get() + 1) > 0, || true), Rest::Unwanted);

        // As it goes in the program: the one who sleeps comes after the one who waits.
        let a = Arc::new(Asker::start());
        let order = Arc::new(Mutex::new(Vec::new()));
        let (sleeper, says) = (a.clone(), order.clone());
        a.ask(move || {
            let r = rest_while(long, || false, || sleeper.waiting.load(Ordering::SeqCst) > 0);
            says.lock().unwrap().push(format!("{r:?}"));
            let says = says.clone();
            sleeper.ask(move || says.lock().unwrap().push("again".into()));
        });
        let says = order.clone();
        assert_eq!(a.asked(Duration::from_secs(20), move || says.lock().unwrap().push("answer".into())), Some(()));
        a.asked(Duration::from_secs(20), || ());
        assert_eq!(*order.lock().unwrap(), ["Asked", "answer", "again"]);
    }

    #[test]
    fn a_taskbar_tucked_away_is_not_stuck() {
        let r = |left, top, right, bottom| RECT { left, top, right, bottom };
        let screen = r(0, 0, 1920, 1080);
        assert!(mostly_inside(r(0, 1032, 1920, 1080), screen));
        assert!(!mostly_inside(r(0, 1078, 1920, 1126), screen), "two lines of it are left");
        // On the screen beside it, it is not this one's.
        assert!(!mostly_inside(r(1920, 1032, 3840, 1080), screen));
    }
}
