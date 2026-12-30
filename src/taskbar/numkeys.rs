//! Windows' keys that open something of ours instead: Win+1 to Win+9 for the
//! dock's apps (with Shift, a new window), the Windows key and Ctrl+Esc for
//! our Start, Win+S and Win+Q for the same with its search, Win+V, Win+A, Win+N and Win+Ctrl+V
//! for tabs of the island, Win+B for the dock's tray icons, Win and the comma for Settings, and Win+T
//! for the dock's apps one after the other (`ring.rs`). One table
//! (`asked`), one wish for each (`Wants`), one low-level keyboard hook on a
//! thread of its own, which runs while the dock or the island wants any of
//! them. Windows' own taskbar keeps these keys even while it is hidden, so
//! nothing else gets them. Every other key passes straight through, but for Esc while
//! something is dragged along the dock: that puts it back, and reaches nobody else.
//!
//! Some games see to it that Windows takes no keys from other programs. Then a key
//! of no meaning can't keep Windows' own Start closed, and it isn't told about the
//! Windows key at all; what it would have done with it is done here (`Native`).
//! That part is from Smooth (GPL-3.0-only), changed since.

use std::cell::{Cell, RefCell};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LWIN,
    VK_MENU, VK_OEM_COMMA, VK_RWIN, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW,
    PostThreadMessageW, WM_QUIT,
};

use super::standin;
use crate::events::{AppEvent, EventSender, WM_APP_HOOK_AGAIN, WM_APP_LAUNCHER, WM_APP_LET_GO, WM_APP_NUMBER, WM_APP_RING};
use crate::log;
use crate::window::keyhook::Placed;

/// `WM_APP_LAUNCHER`'s wParam: our own Start, the same by Win+S, or the desktop.
pub const ASKS_START: usize = 0;
pub const ASKS_SEARCH: usize = 1;
pub const ASKS_DESKTOP: usize = 2;
/// Marks keys that this program presses itself: they are meant for Windows, and
/// open nothing of ours.
pub const OURS: usize = 0x5050_6B79;

/// Windows' keys that open something of the island or the dock instead
/// (`[keys]`), told with `AppEvent::Key`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Win+V: the Clipboard tab.
    Clips,
    /// Win+A: Quick Controls.
    Quick,
    /// Win+N: the Notifications tab.
    Notes,
    /// Win+Ctrl+V: the volume of each app.
    Sound,
    /// Win+B: the dock's tray icons.
    Tray,
    /// Win and the comma: our own Settings.
    Settings,
}

/// Which of the keys are taken: a bit for each wish.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Wants(u32);

impl Wants {
    /// Win+1 to Win+9.
    pub const NUMBERS: Wants = Wants(1);
    /// The Windows key by itself, and Ctrl+Esc.
    pub const START: Wants = Wants(1 << 1);
    pub const SEARCH: Wants = Wants(1 << 2);
    pub const CLIPS: Wants = Wants(1 << 3);
    pub const QUICK: Wants = Wants(1 << 4);
    pub const NOTES: Wants = Wants(1 << 5);
    pub const SOUND: Wants = Wants(1 << 6);
    pub const TRAY: Wants = Wants(1 << 7);
    pub const SETTINGS: Wants = Wants(1 << 8);
    /// Esc, for as long as something is dragged (`dragging`).
    const LET_GO: Wants = Wants(1 << 9);
    /// Win+T, for as long as there are apps to go along (`ring`).
    const RING: Wants = Wants(1 << 10);

    /// The same, and `more` too if `on`.
    pub fn and(self, more: Wants, on: bool) -> Wants {
        if on { Wants(self.0 | more.0) } else { self }
    }

    pub fn has(self, one: Wants) -> bool {
        self.0 & one.0 != 0
    }

    pub fn any(self) -> bool {
        self.0 != 0
    }
}

/// Which modifier keys are down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Mods {
    win: bool,
    shift: bool,
    ctrl: bool,
    alt: bool,
}

/// What a key that is taken asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Took {
    /// The dock's app `app` (from 0), or a new window of it.
    Number { app: usize, new: bool },
    Start,
    Search,
    Tab(Ask),
    /// What is dragged along the dock goes back.
    LetGo,
    /// The keyboard goes along the dock's apps.
    Ring,
    Native(Native),
}

/// What Windows does with the Windows key and a letter, for when it doesn't get to
/// see them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Native {
    Explorer,
    Run,
    Desktop,
    Lock,
    Settings,
    Project,
    GameBar,
    Snip,
    /// The window in front: larger, or smaller.
    Larger,
    Smaller,
}

/// The one for `vk`, pressed with nothing but the Windows key (and Shift). What
/// isn't listed goes to whoever has the keyboard, as nobody can do it.
fn native(vk: u32, m: Mods) -> Option<Native> {
    if m.ctrl || m.alt {
        return None;
    }
    let letter = u8::try_from(vk).unwrap_or(0);
    if m.shift {
        return (letter == b'S').then_some(Native::Snip);
    }
    Some(match letter {
        b'E' => Native::Explorer,
        b'R' => Native::Run,
        b'D' | b'M' => Native::Desktop,
        b'L' => Native::Lock,
        b'I' => Native::Settings,
        b'P' => Native::Project,
        b'G' => Native::GameBar,
        _ if vk == u32::from(VK_UP.0) => Native::Larger,
        _ if vk == u32::from(VK_DOWN.0) => Native::Smaller,
        _ => return None,
    })
}

/// The key with the comma, wherever a layout has that.
const COMMA: u8 = VK_OEM_COMMA.0 as u8;

/// The letters taken with the Windows key: with Ctrl or without, what each
/// opens, and the wish for it. None with Shift (Win+Shift+S is a screenshot).
const LETTERS: [(u8, bool, Took, Wants); 9] = [
    (b'S', false, Took::Search, Wants::SEARCH),
    (b'Q', false, Took::Search, Wants::SEARCH),
    (b'V', false, Took::Tab(Ask::Clips), Wants::CLIPS),
    (b'A', false, Took::Tab(Ask::Quick), Wants::QUICK),
    (b'N', false, Took::Tab(Ask::Notes), Wants::NOTES),
    (b'V', true, Took::Tab(Ask::Sound), Wants::SOUND),
    (b'B', false, Took::Tab(Ask::Tray), Wants::TRAY),
    (COMMA, false, Took::Tab(Ask::Settings), Wants::SETTINGS),
    (b'T', false, Took::Ring, Wants::RING),
];

fn digit(vk: u32) -> Option<usize> {
    vk.checked_sub(u32::from(b'1')).filter(|d| *d < 9).map(|d| d as usize)
}

/// Whether `vk` can be one of the table at all; for every other key nothing
/// more is looked at.
fn is_listed(vk: u32) -> bool {
    digit(vk).is_some() || vk == u32::from(VK_ESCAPE.0) || LETTERS.iter().any(|(c, ..)| u32::from(*c) == vk)
}

/// The table: what `vk` going down asks for with these keys held, if it is
/// wanted. `None` leaves it to Windows.
fn asked(vk: u32, m: Mods, wants: Wants) -> Option<Took> {
    if m.alt {
        return None;
    }
    if let Some(app) = digit(vk) {
        return (m.win && !m.ctrl && wants.has(Wants::NUMBERS)).then_some(Took::Number { app, new: m.shift });
    }
    if m.shift {
        return None;
    }
    if vk == u32::from(VK_ESCAPE.0) && !m.ctrl && !m.win && wants.has(Wants::LET_GO) {
        return Some(Took::LetGo);
    }
    // Windows' other key for Start. (With Shift it is Task Manager.)
    if vk == u32::from(VK_ESCAPE.0) {
        return (m.ctrl && !m.win && wants.has(Wants::START)).then_some(Took::Start);
    }
    LETTERS.iter().find(|(c, ctrl, _, want)| m.win && u32::from(*c) == vk && *ctrl == m.ctrl && wants.has(*want)).map(|(.., took, _)| *took)
}

/// What becomes of a key of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Pass,
    /// It never arrives.
    Swallow,
    /// Nor does this one, and it opens something.
    Take(Took),
}

/// A key that is down says so at least this often (ms): it repeats, and the
/// longest anybody can choose to wait for that is two seconds.
const SAYS_SO_MS: u32 = 2100;

/// The key that was taken and is still down (0: none), and when it last said so
/// (ms, Windows' clock for input).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    vk: u32,
    at: u32,
    /// It was taken by itself: it repeats with nothing else held.
    alone: bool,
}

impl Held {
    /// `at`: when it went down or up; `hidden`: Windows knows nothing of the
    /// Windows key that is held.
    fn on_key(&mut self, vk: u32, up: bool, m: Mods, wants: Wants, hidden: bool, at: u32) -> Does {
        let held = self.vk == vk;
        if up {
            // Its press never arrived anywhere; nor does this.
            return if held { self.vk = 0; Does::Swallow } else { Does::Pass };
        }
        // Let go over an administrator's window (Win+1 has just brought one to the
        // front), of which Windows tells no hook: this is a new press.
        let last = std::mem::replace(&mut self.at, at);
        let held = held && at.wrapping_sub(last) <= SAYS_SO_MS;
        // It repeats, as long as what it was pressed with is down.
        if held && (m.win || self.alone || (m.ctrl && vk == u32::from(VK_ESCAPE.0))) {
            return Does::Swallow;
        }
        // One held as the PC was locked was never let go here.
        self.vk = 0;
        match asked(vk, m, wants).or_else(|| native(vk, m).filter(|_| hidden).map(Took::Native)) {
            Some(t) => {
                (self.vk, self.alone) = (vk, t == Took::LetGo);
                Does::Take(t)
            }
            None => Does::Pass,
        }
    }
}

/// What becomes of the Windows key itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Win {
    Pass,
    Swallow,
    /// It was pressed and let go with nothing in between: Start. Windows still has
    /// to learn that it is up.
    Opens,
    /// The same, and Windows knows nothing of it.
    OpensHidden,
}

/// A hidden Windows key that hasn't been heard of for this long was let go where
/// we couldn't see it (ms).
const LOST_AFTER: u32 = 5000;

/// The Windows key as it is held now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WinKey {
    down: bool,
    /// By a finger, not by a program: a remote desktop, or a button of a mouse.
    by_hand: bool,
    /// Nothing else was pressed since.
    alone: bool,
    /// Windows doesn't know that it is down.
    hidden: bool,
    /// When it was last heard of, in the time of the messages (ms).
    at: u32,
}

/// How the Windows key comes to the hook.
#[derive(Clone, Copy, Debug, Default)]
struct Pressed {
    up: bool,
    /// Sent by a program.
    sent: bool,
    /// Windows didn't have it as down before (keys repeat).
    fresh: bool,
    /// Ctrl, Alt or Shift is held.
    with: bool,
    /// Windows takes no keys from us.
    deaf: bool,
    at: u32,
}

impl WinKey {
    fn on_win(&mut self, k: Pressed) -> Win {
        // Whoever keeps it back for a moment sends it again while the finger is
        // still on it. Without a finger on it, it is a press like any other.
        if k.sent && (self.down && self.by_hand || k.up && !self.down) {
            return Win::Pass;
        }
        if k.up {
            let was = std::mem::take(self);
            return match (was.down && was.alone, was.hidden) {
                (true, false) => Win::Opens,
                (true, true) => Win::OpensHidden,
                (false, true) => Win::Swallow,
                (false, false) => Win::Pass,
            };
        }
        // Of a hidden one Windows says each time that it wasn't down.
        let repeats = self.down && if self.hidden { k.at.wrapping_sub(self.at) < LOST_AFTER } else { !k.fresh };
        if !repeats {
            *self = WinKey { down: true, by_hand: !k.sent, alone: !k.with, hidden: k.deaf, at: k.at };
        }
        self.at = k.at;
        if self.hidden { Win::Swallow } else { Win::Pass }
    }

    /// Another key goes down (or up) meanwhile.
    fn on_other(&mut self, up: bool, at: u32) {
        if self.hidden && at.wrapping_sub(self.at) >= LOST_AFTER {
            *self = WinKey::default();
        }
        if !up {
            (self.alone, self.at) = (false, at);
        }
    }

    /// It is held, and only we know.
    fn holds(&self) -> bool {
        self.down && self.hidden
    }
}

thread_local! {
    /// On the hook's thread only.
    static WIN: Cell<WinKey> = const { Cell::new(WinKey { down: false, by_hand: false, alone: false, hidden: false, at: 0 }) };
    static HELD: Cell<Held> = const { Cell::new(Held { vk: 0, at: 0, alone: false }) };
    /// On the UI thread only: who wants what, and the hook meanwhile.
    static OWNER: RefCell<Owner> = RefCell::new(Owner::default());
}

/// What the hook takes now (`Wants`).
static WANTS: AtomicU32 = AtomicU32::new(0);
/// The number of the press that drags something along the dock (0: none).
static DRAG: AtomicU32 = AtomicU32::new(0);
/// Whether Win+T has anything to go along.
static RING: AtomicBool = AtomicBool::new(false);
/// The dock told about its own keys (`WM_APP_NUMBER`, `WM_APP_LAUNCHER`, `WM_APP_RING`).
static TARGET: AtomicIsize = AtomicIsize::new(0);
/// Told about the tabs' keys. As an event: a message is lost while a menu is up.
static APP: Mutex<Option<EventSender>> = Mutex::new(None);
/// A key Windows gives no meaning: pressed while Win is down, it keeps
/// Start from opening when Win is let go (the digit itself never arrives).
const VK_NOTHING: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// The dock and the island want keys, together or each by itself.
#[derive(Default)]
struct Owner {
    dock: Wants,
    island: Wants,
    hook: Option<Hook>,
}

impl Owner {
    /// The hook runs as long as anything is wanted.
    fn settle(&mut self) {
        let all = self.dock.and(self.island, true);
        WANTS.store(all.0, Ordering::Relaxed);
        if !all.any() && !standin::is_on() {
            self.hook = None;
        } else if self.hook.is_none() {
            self.hook = Hook::start().inspect_err(|e| log::debug(e)).ok();
        }
    }
}

fn change(f: impl FnOnce(&mut Owner)) {
    OWNER.with_borrow_mut(|o| {
        f(o);
        o.settle();
    });
}

/// The dock's keys, from now on (nothing: it has gone).
pub fn dock(wants: Wants) {
    change(|o| o.dock = wants);
}

/// Presses of the dock's keys go to this window from now on.
pub fn report_to(target: HWND) {
    TARGET.store(target.0 as isize, Ordering::Relaxed);
}

/// The keys of the island's tabs (and of the tray icons, which the island
/// hands on), told through `tx`.
pub fn island(wants: Wants, tx: &EventSender) {
    *APP.lock().unwrap_or_else(|e| e.into_inner()) = wants.any().then(|| tx.clone());
    change(|o| o.island = wants);
}

/// Another key is the Windows key from now on (`standin`), or none is.
pub fn stand_in(key: Option<VIRTUAL_KEY>) {
    standin::set(key);
    change(|_| {});
}

/// The press with this number drags something along the dock (0: none does any more).
/// The hook isn't started for it.
pub fn dragging(no: u32) {
    DRAG.store(no, Ordering::Relaxed);
}

/// Win+T is taken from now on, or is Windows' own. The hook isn't started for it.
pub fn ring(taken: bool) {
    RING.store(taken, Ordering::Relaxed);
}

/// Alt+Tab's hook was not told of its keys: this one may be deaf as well, and is
/// put in place once more.
pub fn renew() {
    OWNER.with_borrow(|o| {
        if let Some(h) = &o.hook {
            unsafe {
                let _ = PostThreadMessageW(h.thread_id, WM_APP_HOOK_AGAIN, WPARAM(0), LPARAM(0));
            }
        }
    });
}

/// Whether any key is taken now.
pub fn runs() -> bool {
    OWNER.with_borrow(|o| o.hook.is_some())
}

/// Gives every key back to Windows, before the app ends.
pub fn stop() {
    standin::set(None);
    change(|o| (o.dock, o.island) = (Wants::default(), Wants::default()));
}

/// The hook and its thread; dropping it gives the keys back to Windows.
struct Hook {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl Hook {
    fn start() -> Result<Hook, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name("windows-keys".into()).spawn(move || run(&tx)).map_err(|e| format!("windows keys: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Hook { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("windows keys: the thread ended early".into()),
        }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            // Not joined: that panics while the process ends.
            crate::window::keyhook::finish(h);
        }
    }
}

fn run(ready: &Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        // As in `switcher::keys`: a game can keep it waiting too long.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        GetCurrentThreadId()
    };
    let mut hook = match Placed::new(hook_proc) {
        Ok(h) => h,
        Err(e) => {
            let _ = ready.send(Err(format!("windows keys: {e}")));
            return;
        }
    };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        if msg.message == WM_APP_HOOK_AGAIN {
            hook.renew();
        }
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

fn mods() -> Mods {
    Mods { win: down(VK_LWIN) || down(VK_RWIN) || WIN.get().holds(), shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) }
}

fn key(vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, dwFlags: flags, dwExtraInfo: OURS, ..Default::default() } } }
}

/// False when Windows didn't take it.
pub fn press_nothing() -> bool {
    unsafe { SendInput(&[key(VK_NOTHING, KEYBD_EVENT_FLAGS(0)), key(VK_NOTHING, KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) == 2 }
}

/// Lets the Windows key go for the programs, in a way that opens no Start:
/// its real letting go was taken, and this comes after a key of no meaning.
fn let_win_go(vk: VIRTUAL_KEY) {
    unsafe {
        SendInput(&[key(VK_NOTHING, KEYBD_EVENT_FLAGS(0)), key(VK_NOTHING, KEYEVENTF_KEYUP), key(vk, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY)], size_of::<INPUT>() as i32);
    }
}

fn tell(took: Took) {
    let (msg, wp, lp) = match took {
        Took::Number { app, new } => (WM_APP_NUMBER, app, isize::from(new)),
        Took::Start => (WM_APP_LAUNCHER, ASKS_START, 0),
        Took::Search => (WM_APP_LAUNCHER, ASKS_SEARCH, 0),
        Took::LetGo => (WM_APP_LET_GO, DRAG.load(Ordering::Relaxed) as usize, 0),
        Took::Ring => (WM_APP_RING, 0, 0),
        Took::Native(Native::Desktop) => (WM_APP_LAUNCHER, ASKS_DESKTOP, 0),
        Took::Native(n) => {
            // Never on the thread of the hook: every key waits for that.
            crate::search::running::launch_in_background(move || instead_of_windows(n));
            return;
        }
        Took::Tab(ask) => {
            if let Some(tx) = APP.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
                tx.send(AppEvent::Key(ask));
            }
            return;
        }
    };
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(target), msg, WPARAM(wp), LPARAM(lp));
    }
}

/// Does what Windows would have done.
fn instead_of_windows(n: Native) {
    use crate::controls::system::open;
    match n {
        Native::Explorer => open("explorer.exe"),
        // Explorer's own dialog, by its address.
        Native::Run => open("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
        Native::Settings => open("ms-settings:"),
        Native::Project => open("DisplaySwitch.exe"),
        Native::GameBar => open("ms-gamebar:"),
        Native::Snip => open("ms-screenclip:"),
        Native::Lock => {
            if let Err(e) = unsafe { windows::Win32::System::Shutdown::LockWorkStation() } {
                log::debug(&format!("windows keys: locking failed: {e}"));
            }
        }
        Native::Larger => resize_front(true),
        Native::Smaller => resize_front(false),
        // The dock's own (`tell`).
        Native::Desktop => {}
    }
}

/// The window in front as with Win+Up and Win+Down: as large as the screen, back
/// to its own size, off the screen. Only one that has the button for it.
fn resize_front(larger: bool) {
    use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetForegroundWindow, GetWindowLongW, IsZoomed, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, ShowWindowAsync, WS_MAXIMIZEBOX, WS_MINIMIZEBOX};
    unsafe {
        let front = GetForegroundWindow();
        let (needs, to) = match (larger, IsZoomed(front).as_bool()) {
            (true, _) => (WS_MAXIMIZEBOX, SW_MAXIMIZE),
            (false, true) => (WS_MAXIMIZEBOX, SW_RESTORE),
            (false, false) => (WS_MINIMIZEBOX, SW_MINIMIZE),
        };
        if GetWindowLongW(front, GWL_STYLE) as u32 & needs.0 != 0 {
            let _ = ShowWindowAsync(front, to);
        }
    }
}

fn is_win(vk: u32) -> bool {
    vk == u32::from(VK_LWIN.0) || vk == u32::from(VK_RWIN.0)
}

/// The Windows key goes down or up.
fn on_win(vk: u32, up: bool, sent: bool, at: u32) -> Win {
    let mut win = WIN.get();
    let fresh = !down(VIRTUAL_KEY(vk as u16));
    let m = if up { Mods::default() } else { mods() };
    // Tried out before it matters: once Windows has seen the key it is too late.
    let deaf = !up && (!win.down || fresh && !win.hidden) && !press_nothing();
    let does = win.on_win(Pressed { up, sent, fresh, with: m.ctrl || m.alt || m.shift, deaf, at });
    WIN.set(win);
    does
}

/// The key that stands in for the Windows key, and what is pressed with it:
/// true when nothing of this key is to arrive.
fn stands_in(k: &KBDLLHOOKSTRUCT, up: bool, wants: Wants) -> bool {
    let any = || {
        let m = mods();
        m.ctrl || m.alt || m.shift
    };
    match standin::on_key(k, up, any) {
        standin::Does::Pass => return false,
        standin::Does::Swallow => {}
        standin::Does::Alone if wants.has(Wants::START) => tell(Took::Start),
        standin::Does::Alone => standin::press_win(),
        standin::Does::Shortcut => {
            let m = Mods { win: true, ..mods() };
            match asked(k.vkCode, m, wants) {
                Some(took) => tell(took),
                None if standin::press_with(k, !(m.ctrl || m.alt || m.shift)) => {}
                // Windows takes no keys from us: we do it, as with a real Windows key.
                None => native(k.vkCode, m).map(Took::Native).into_iter().for_each(tell),
            }
        }
    }
    true
}

/// Runs for every key on the system: only looks closer at the few it takes.
unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the key's KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let sent = k.flags.0 & LLKHF_INJECTED.0 != 0;
        let up = k.flags.0 & LLKHF_UP.0 != 0;
        if !up {
            // Whose picture comes to the clipboard next (Win+Shift+S, Print Screen).
            crate::tools::waiting::on_key(k.vkCode);
        }
        // Keys of our own are for Windows: with the same ones we hand on what
        // can't open here (`App::on_ask`), and shortcuts of the key that stands in.
        if k.dwExtraInfo == OURS {
            return unsafe { CallNextHookEx(None, code, wp, lp) };
        }
        let wants = Wants(WANTS.load(Ordering::Relaxed)).and(Wants::LET_GO, DRAG.load(Ordering::Relaxed) != 0).and(Wants::RING, RING.load(Ordering::Relaxed));
        if !sent && stands_in(k, up, wants) {
            return LRESULT(1);
        }
        if is_win(k.vkCode) {
            if wants.has(Wants::START) {
                match on_win(k.vkCode, up, sent, k.time) {
                    Win::Pass => {}
                    Win::Swallow => return LRESULT(1),
                    Win::Opens => {
                        let_win_go(VIRTUAL_KEY(k.vkCode as u16));
                        tell(Took::Start);
                        return LRESULT(1);
                    }
                    Win::OpensHidden => {
                        tell(Took::Start);
                        return LRESULT(1);
                    }
                }
            }
        } else {
            let mut win = WIN.get();
            win.on_other(up, k.time);
            WIN.set(win);
            let hidden = win.holds();
            if is_listed(k.vkCode) || hidden || up && HELD.get().vk == k.vkCode {
                let m = mods();
                let mut held = HELD.get();
                let does = held.on_key(k.vkCode, up, m, wants, hidden, k.time);
                HELD.set(held);
                match does {
                    Does::Pass => {}
                    Does::Swallow => return LRESULT(1),
                    Does::Take(took) => {
                        if m.win && !hidden {
                            press_nothing();
                        }
                        tell(took);
                        return LRESULT(1);
                    }
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// But for Esc, which is taken only for a drag.
    const ALL: Wants = Wants(0x5FF);
    const WIN: Mods = Mods { win: true, shift: false, ctrl: false, alt: false };

    fn vk(c: u8) -> u32 {
        u32::from(c)
    }

    const DOWN: Pressed = Pressed { up: false, sent: false, fresh: true, with: false, deaf: false, at: 0 };
    const UP: Pressed = Pressed { up: true, ..DOWN };

    #[test]
    fn the_windows_key_counts_only_by_itself() {
        let mut w = WinKey::default();
        assert_eq!(w.on_win(DOWN), Win::Pass);
        // Held down, it repeats.
        assert_eq!(w.on_win(Pressed { fresh: false, ..DOWN }), Win::Pass);
        assert_eq!(w.on_win(UP), Win::Opens, "pressed and let go");
        assert_eq!(w.on_win(UP), Win::Pass, "only once");
        // Win+D, and Win+V, which never arrives: the letter goes down in between.
        w.on_win(DOWN);
        w.on_other(false, 0);
        w.on_other(true, 0);
        assert_eq!(w.on_win(UP), Win::Pass);
        // A key let go in between was pressed before: it doesn't count.
        w.on_win(DOWN);
        w.on_other(true, 0);
        assert_eq!(w.on_win(UP), Win::Opens);
        // With Ctrl held it is another shortcut.
        w.on_win(Pressed { with: true, ..DOWN });
        assert_eq!(w.on_win(UP), Win::Pass);
        // Win+L: the letting go was never seen. The next press counts again.
        w.on_win(DOWN);
        w.on_other(false, 0);
        w.on_win(DOWN);
        assert_eq!(w.on_win(UP), Win::Opens);
    }

    #[test]
    fn a_windows_key_sent_by_a_program_counts_unless_a_finger_holds_it() {
        let sent = |k: Pressed| Pressed { sent: true, ..k };
        let mut w = WinKey::default();
        // From a remote desktop, or a button of a mouse.
        assert_eq!((w.on_win(sent(DOWN)), w.on_win(sent(UP))), (Win::Pass, Win::Opens));
        w.on_win(sent(DOWN));
        w.on_other(false, 0);
        assert_eq!(w.on_win(sent(UP)), Win::Pass, "Win+V from there");
        assert_eq!(w.on_win(sent(UP)), Win::Pass, "let go without having been pressed");
        // By hand: what another program sends meanwhile ends nothing.
        w.on_win(DOWN);
        assert_eq!((w.on_win(sent(UP)), w.on_win(UP)), (Win::Pass, Win::Opens));
        // Whoever keeps it back until the next key, and sends it again then.
        w.on_win(DOWN);
        w.on_other(false, 110);
        assert_eq!((w.on_win(sent(DOWN)), w.on_win(UP)), (Win::Pass, Win::Pass));
    }

    #[test]
    fn where_windows_takes_no_keys_from_us_it_hears_nothing_of_the_windows_key() {
        let deaf = |at: u32| Pressed { deaf: true, at, ..DOWN };
        let mut w = WinKey::default();
        assert_eq!((w.on_win(deaf(0)), w.on_win(deaf(30)), w.on_win(UP)), (Win::Swallow, Win::Swallow, Win::OpensHidden));
        // Several letters while it is held, although Windows says that it isn't.
        w.on_win(deaf(0));
        for t in [1000, 3000, 6000] {
            w.on_other(false, t);
            assert!(w.holds(), "{t}");
        }
        assert_eq!(w.on_win(UP), Win::Swallow, "Start must not open afterwards");
        // Nobody holds it for that long: it was let go where we couldn't see it.
        w.on_win(deaf(0));
        w.on_other(false, 20_000);
        assert!(!w.holds());
        // What Windows would have done is done here; the rest is the game's.
        let hidden = |c: u8, m: Mods| Held::default().on_key(vk(c), false, m, ALL, true, 0);
        assert_eq!(hidden(b'E', WIN), Does::Take(Took::Native(Native::Explorer)));
        assert_eq!(hidden(b'S', Mods { shift: true, ..WIN }), Does::Take(Took::Native(Native::Snip)));
        assert_eq!((hidden(b'W', WIN), hidden(b'E', Mods { ctrl: true, ..WIN })), (Does::Pass, Does::Pass));
        assert_eq!(hidden(b'3', WIN), Does::Take(Took::Number { app: 2, new: false }), "what is ours stays ours");
        assert_eq!(Held::default().on_key(vk(b'E'), false, WIN, ALL, false, 0), Does::Pass, "and Windows' own is Windows'");
    }

    #[test]
    fn every_key_of_the_table_opens_its_own_and_nothing_with_another_modifier() {
        let letters = [(b'S', Took::Search), (b'Q', Took::Search), (b'V', Took::Tab(Ask::Clips)), (b'A', Took::Tab(Ask::Quick)), (b'N', Took::Tab(Ask::Notes)), (b'B', Took::Tab(Ask::Tray)), (COMMA, Took::Tab(Ask::Settings)), (b'T', Took::Ring)];
        for (c, took) in letters {
            assert_eq!(asked(vk(c), WIN, ALL), Some(took), "{}", c as char);
            // Win+Shift+S takes a screenshot, Win+Alt+B turns HDR on.
            for m in [Mods { shift: true, ..WIN }, Mods { alt: true, ..WIN }, Mods { win: false, ..WIN }, Mods { win: false, ctrl: true, ..WIN }] {
                assert_eq!(asked(vk(c), m, ALL), None, "{} {m:?}", c as char);
            }
        }
        let ctrl = Mods { ctrl: true, ..WIN };
        assert_eq!(asked(vk(b'V'), ctrl, ALL), Some(Took::Tab(Ask::Sound)));
        assert_eq!(asked(vk(b'V'), Mods { shift: true, ..ctrl }, ALL), None, "Win+Ctrl+Shift+V");
        for c in *b"SQANBT" {
            assert_eq!(asked(vk(c), ctrl, ALL), None, "Win+Ctrl+{}", c as char);
        }
        for c in *b"CDELX0" {
            assert_eq!(asked(vk(c), WIN, ALL), None, "Win+{} stays Windows'", c as char);
        }
    }

    #[test]
    fn ctrl_and_esc_open_start_and_task_manager_keeps_its_key() {
        let esc = u32::from(VK_ESCAPE.0);
        let ctrl = Mods { ctrl: true, ..Mods::default() };
        assert_eq!(asked(esc, ctrl, ALL), Some(Took::Start));
        for m in [Mods { shift: true, ..ctrl }, Mods { alt: true, ..ctrl }, Mods { win: true, ..ctrl }, Mods::default(), WIN, Mods { alt: true, ..Mods::default() }] {
            assert_eq!(asked(esc, m, ALL), None, "{m:?}");
        }
        assert_eq!(asked(esc, ctrl, Wants::NUMBERS), None, "Windows' own Start is chosen");
    }

    #[test]
    fn esc_by_itself_ends_a_drag_and_reaches_nobody_else() {
        let (esc, none) = (u32::from(VK_ESCAPE.0), Mods::default());
        let drags = ALL.and(Wants::LET_GO, true);
        assert_eq!((asked(esc, none, drags), asked(esc, none, ALL)), (Some(Took::LetGo), None), "only while something is dragged");
        // With Ctrl it is Start as ever, and Task Manager and the next window are Windows'.
        assert_eq!(asked(esc, Mods { ctrl: true, ..none }, drags), Some(Took::Start));
        assert_eq!(asked(esc, Mods { ctrl: true, ..none }, Wants::LET_GO), None, "or Windows' own Start");
        for m in [Mods { shift: true, ..none }, Mods { alt: true, ..none }, Mods { ctrl: true, shift: true, ..none }, WIN] {
            assert_eq!(asked(esc, m, drags), None, "{m:?}");
        }
        // The drag is over at once, while the finger is still on the key.
        let mut h = Held::default();
        assert_eq!(h.on_key(esc, false, none, drags, false, 0), Does::Take(Took::LetGo));
        assert_eq!((h.on_key(esc, false, none, ALL, false, 500), h.on_key(esc, true, none, ALL, false, 600)), (Does::Swallow, Does::Swallow));
        assert_eq!((h.on_key(esc, false, none, ALL, false, 900), h.on_key(esc, true, none, ALL, false, 950)), (Does::Pass, Does::Pass), "the next one is anybody's");
        // Its letting go was never seen.
        h.on_key(esc, false, none, drags, false, 1000);
        assert_eq!(h.on_key(esc, false, none, ALL, false, 9000), Does::Pass);
    }

    #[test]
    fn a_ring_takes_win_t_and_no_other_key() {
        let ring = Wants::default().and(Wants::RING, true);
        for vk in 1..=0xFE_u32 {
            for m in [WIN, Mods::default(), Mods { shift: true, ..Mods::default() }, Mods { ctrl: true, ..Mods::default() }, Mods { alt: true, ..Mods::default() }] {
                let took = asked(vk, m, ring);
                assert_eq!(took, (vk == u32::from(b'T') && m == WIN).then_some(Took::Ring), "{vk:x} {m:?}");
            }
        }
        // One press goes on by one, also with another key in the place of the Windows
        // key (`stands_in` asks the same table, as if that were down).
        let mut h = Held::default();
        assert_eq!(h.on_key(vk(b'T'), false, WIN, ring, false, 0), Does::Take(Took::Ring));
        assert_eq!((h.on_key(vk(b'T'), false, WIN, ring, false, 500), h.on_key(vk(b'T'), true, WIN, ring, false, 600)), (Does::Swallow, Does::Swallow));
        assert_eq!(h.on_key(vk(b'T'), false, WIN, ring, false, 700), Does::Take(Took::Ring));
        assert_eq!(asked(vk(b'T'), Mods { win: true, ..Mods::default() }, ring), Some(Took::Ring));
        assert_eq!(asked(vk(b'T'), WIN, Wants::NUMBERS), None, "Windows' own, as long as there is nothing here to go along");
    }

    #[test]
    fn only_win_and_a_digit_is_the_docks_app() {
        let app = |c, m| asked(vk(c), m, ALL);
        assert_eq!(app(b'1', WIN), Some(Took::Number { app: 0, new: false }));
        assert_eq!(app(b'9', WIN), Some(Took::Number { app: 8, new: false }));
        assert_eq!(app(b'3', Mods { shift: true, ..WIN }), Some(Took::Number { app: 2, new: true }));
        // Typing a digit, Win+0 and Win+Alt+1 are not ours.
        assert_eq!(app(b'1', Mods::default()), None);
        assert_eq!(app(b'0', WIN), None);
        assert_eq!(app(b'1', Mods { alt: true, ..WIN }), None);
        assert_eq!(app(b'1', Mods { ctrl: true, ..WIN }), None);
    }

    #[test]
    fn what_nobody_wants_is_windows_own() {
        for (c, ctrl, _, want) in LETTERS {
            let m = Mods { ctrl, ..WIN };
            assert_eq!(asked(vk(c), m, Wants(ALL.0 & !want.0)), None, "{} switched off", c as char);
            assert!(asked(vk(c), m, want).is_some(), "and nothing else has to be on for it");
            assert!(is_listed(vk(c)));
        }
        assert_eq!(asked(vk(b'1'), WIN, Wants::CLIPS), None, "Win+V alone leaves Win+1 to Windows");
        assert!(!Wants::default().any() && !Wants::default().and(Wants::TRAY, false).any());
        assert!(Wants::default().and(Wants::TRAY, true).has(Wants::TRAY));
    }

    #[test]
    fn a_key_held_down_opens_once_and_its_letting_go_never_arrives() {
        let mut h = Held::default();
        assert_eq!(h.on_key(vk(b'V'), false, WIN, ALL, false, 0), Does::Take(Took::Tab(Ask::Clips)));
        assert_eq!(h.on_key(vk(b'V'), false, WIN, ALL, false, 0), Does::Swallow, "it repeats");
        assert_eq!(h.on_key(vk(b'V'), true, Mods::default(), ALL, false, 0), Does::Swallow, "after Win was let go");
        assert_eq!(h.on_key(vk(b'V'), true, WIN, ALL, false, 0), Does::Pass);
        assert_eq!(h.on_key(vk(b'V'), false, Mods::default(), ALL, false, 0), Does::Pass, "a letter is typed");
        // Locked while it was held: typed later, it arrives.
        h.on_key(vk(b'A'), false, WIN, ALL, false, 0);
        assert_eq!(h.on_key(vk(b'A'), false, Mods::default(), ALL, false, 0), Does::Pass);
        assert_eq!(h.on_key(vk(b'A'), true, Mods::default(), ALL, false, 0), Does::Pass, "and so does its letting go");
        // Ctrl+Esc repeats with Ctrl.
        let (esc, ctrl) = (u32::from(VK_ESCAPE.0), Mods { ctrl: true, ..Mods::default() });
        assert_eq!(h.on_key(esc, false, ctrl, ALL, false, 0), Does::Take(Took::Start));
        assert_eq!(h.on_key(esc, false, ctrl, ALL, false, 0), Does::Swallow);
        assert_eq!(h.on_key(esc, true, ctrl, ALL, false, 0), Does::Swallow);
        assert_eq!(h.on_key(esc, false, Mods::default(), ALL, false, 0), Does::Pass, "Esc by itself");
    }

    #[test]
    fn a_key_whose_letting_go_was_never_seen_works_again() {
        // The clock begins anew after 49 days, also in the middle of it.
        for first in [5_000_000, u32::MAX - 100] {
            let mut h = Held::default();
            let press = |h: &mut Held, after: u32| h.on_key(vk(b'1'), false, WIN, ALL, false, first.wrapping_add(after));
            assert!(matches!(press(&mut h, 0), Does::Take(_)));
            // Held down: a while until it repeats, then quickly.
            assert_eq!((press(&mut h, 1000), press(&mut h, 1030), press(&mut h, 3000)), (Does::Swallow, Does::Swallow, Does::Swallow));
            // Task Manager came to the front, and got the letting go alone.
            assert!(matches!(press(&mut h, 9000), Does::Take(_)));
        }
    }
}
