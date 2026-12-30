//! Alt+Tab before Windows gets it: a low-level keyboard hook on a thread of
//! its own takes Tab while Alt is held, and while the windows show the keys that
//! go through them, choose, close and type. Alt itself always goes through.
//!
//! Not every Tab gets here. A window run as administrator in front (Task
//! Manager) keeps its keys from us; Windows drops a hook that was slow, on a PC
//! that was busy; another program's can lie before it. Windows' own Alt+Tab opens
//! then. `on_front` sees that, puts the hook in place once more and says so, and
//! ours takes its place.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW,
    OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_QUIT,
};

use crate::events::WM_APP_SWITCH;
use crate::taskbar::numkeys::OURS;
use crate::taskbar::winwatch::class_of;
use crate::window::keyhook::Placed;

/// What a key asks for; in `WM_APP_SWITCH`'s wParam.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Says {
    Next = 1,
    Back,
    /// The chosen window is closed.
    CloseIt,
    /// Esc: nothing changes.
    Cancel,
    /// Alt was let go, or Enter pressed: the chosen window comes.
    Done,
    /// Windows' own has opened, by Alt+Tab or with Shift: ours can take its place.
    Instead,
    InsteadBack,
}

impl Says {
    pub fn from_id(id: usize) -> Option<Says> {
        [Says::Next, Says::Back, Says::CloseIt, Says::Cancel, Says::Done, Says::Instead, Says::InsteadBack].into_iter().find(|s| *s as usize == id)
    }
}

/// `WM_APP_SWITCH`'s wParam for a key that types something, whose code is in
/// lParam. What it types depends on the keyboard: that is looked up there, not
/// in the hook.
pub const TYPED: usize = 101;

/// Whether `vk` types a letter, a digit or a space, or takes one away.
fn types(vk: u32) -> bool {
    // 0 to Z, the digits' own block, and the keys whose letter is another one
    // on each keyboard.
    vk == u32::from(VK_BACK.0) || vk == u32::from(VK_SPACE.0) || matches!(vk, 0x30..=0x5A | 0x60..=0x69 | 0xBA..=0xC0 | 0xDB..=0xE2)
}

/// What is held besides the key itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Held {
    alt: bool,
    shift: bool,
    /// Ctrl or the Windows key: another shortcut, Windows'.
    other: bool,
    /// Windows' own Alt+Tab is in front: a second one over it would only be
    /// in its way.
    windows_own: bool,
    /// The key comes from another program: a remote desktop, one that gives
    /// keys another meaning, the driver of a touchpad.
    sent: bool,
}

/// What becomes of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Pass,
    /// It goes on, and we are told.
    PassAnd(Says),
    /// It never arrives.
    Take(Option<Says>),
    /// Nor does this one, but it types something here.
    Type(u32),
}

/// Whether the windows show, and which keys were taken and are still down.
#[derive(Debug, Default)]
struct State {
    open: bool,
    /// They show by the keys of another program, or that isn't known.
    by_sent: bool,
    down: Vec<u32>,
}

impl State {
    fn on_key(&mut self, vk: u32, up: bool, held: Held) -> Does {
        let is = |k: VIRTUAL_KEY| vk == u32::from(k.0);
        let alt = is(VK_LMENU) || is(VK_RMENU) || is(VK_MENU);
        // Under a finger that holds Alt, what a program sends changes nothing.
        let beside = |s: &State| held.sent && s.open && !s.by_sent;
        if up {
            if beside(self) {
                return Does::Pass;
            }
            if let Some(i) = self.down.iter().position(|d| *d == vk) {
                self.down.remove(i);
                return Does::Take(None);
            }
            if alt && std::mem::take(&mut self.open) {
                return Does::PassAnd(Says::Done);
            }
            return Does::Pass;
        }
        // Alt was let go without a word (the lock screen, a prompt).
        self.open &= held.alt || alt;
        if beside(self) {
            return Does::Pass;
        }
        if !self.open {
            if !(is(VK_TAB) && held.alt && !held.other && !held.windows_own) {
                // It arrives, so its letting go must too: one taken before the
                // lock screen may never have been let go here.
                self.down.retain(|d| *d != vk);
                return Does::Pass;
            }
            (self.open, self.by_sent) = (true, held.sent);
        }
        let says = if is(VK_TAB) {
            Some(if held.shift { Says::Back } else { Says::Next })
        } else if is(VK_RIGHT) || is(VK_DOWN) {
            Some(Says::Next)
        } else if is(VK_LEFT) || is(VK_UP) {
            Some(Says::Back)
        } else if is(VK_DELETE) {
            Some(Says::CloseIt)
        } else if is(VK_ESCAPE) {
            self.open = false;
            Some(Says::Cancel)
        } else if is(VK_RETURN) {
            // Alt is let go of later, and says nothing then.
            self.open = false;
            Some(Says::Done)
        } else if alt || [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_LWIN, VK_RWIN].into_iter().any(is) {
            return Does::Pass;
        } else {
            // A letter with Alt would open a menu of the window behind.
            None
        };
        if !self.down.contains(&vk) {
            self.down.push(vk);
        }
        // With Ctrl it is another shortcut, which nobody gets.
        if says.is_none() && !held.other && types(vk) { Does::Type(vk) } else { Does::Take(says) }
    }
}

/// Ours took the place of Windows' own: the keys are for it now.
static TAKEN: AtomicBool = AtomicBool::new(false);

pub fn taken() {
    TAKEN.store(true, Ordering::Release);
}

/// Windows' own Alt+Tab, on Windows 11 and 10. Its volume popup is of the first
/// kind too, but never comes to the front.
fn is_windows_own(h: HWND) -> bool {
    ["XamlExplorerHostIslandWindow", "MultitaskingViewFrame"].contains(&class_of(h).as_str())
}

/// The window that Windows 11 puts in front as Tab goes down, until its own
/// Alt+Tab is ready: on a PC that is busy that takes a second or two, and Alt may
/// be let go before. It has other uses, so Tab must have been pressed just now.
fn comes_before_it(h: HWND) -> bool {
    class_of(h) == "ForegroundStaging" && is_by_tab(unsafe { GetAsyncKeyState(i32::from(VK_TAB.0)) }, HEARD.get(), unsafe { GetTickCount() })
}

/// `tab`: what `GetAsyncKeyState` says of it. That it was pressed since somebody
/// last asked can be long ago: it counts only when the hook, which would know,
/// has `heard` no key at all lately.
fn is_by_tab(tab: i16, heard: Option<u32>, now: u32) -> bool {
    tab < 0 || tab & 1 != 0 && is_missed(heard, now)
}

pub fn windows_own_in_front() -> bool {
    is_windows_own(unsafe { GetForegroundWindow() })
}

/// Another window has come to the front.
unsafe extern "system" fn on_front(_hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, object: i32, _child: i32, _thread: u32, _time: u32) {
    if object != OBJID_WINDOW.0 || !is_down(VK_MENU) || STATE.with_borrow(|s| s.open) || !is_windows_own(hwnd) && !comes_before_it(hwnd) {
        return;
    }
    // Ctrl+Alt+Tab is Windows', wherever it is pressed.
    if !is_down(VK_CONTROL) && is_missed(LEFT.get(), unsafe { GetTickCount() }) {
        HOOK.with_borrow_mut(|h| h.iter_mut().for_each(Placed::renew));
        tell(if is_down(VK_SHIFT) { Says::InsteadBack } else { Says::Instead });
    }
}

/// So long after its Tab (ms) Windows' own has come to the front.
const COMES_WITHIN: u32 = 1500;

/// Whether Windows' own opened with a Tab the hook wasn't told of. One it left to
/// Windows, at `left`, is meant: Ctrl+Alt+Tab.
fn is_missed(left: Option<u32>, now: u32) -> bool {
    left.is_none_or(|at| now.wrapping_sub(at) > COMES_WITHIN)
}

/// The window that is told.
static TARGET: AtomicIsize = AtomicIsize::new(0);
thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static HOOK: RefCell<Option<Placed>> = const { RefCell::new(None) };
    /// When a Tab with Alt held was last left to Windows (`GetTickCount`).
    static LEFT: Cell<Option<u32>> = const { Cell::new(None) };
    /// When the hook was last told of any key.
    static HEARD: Cell<Option<u32>> = const { Cell::new(None) };
}

/// The hook and its thread; dropping it gives Alt+Tab back to Windows.
pub struct Keys {
    thread_id: u32,
    handle: Option<JoinHandle<()>>,
}

impl Keys {
    pub fn start(target: HWND) -> Result<Keys, String> {
        TARGET.store(target.0 as isize, Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let handle = std::thread::Builder::new().name("alt-tab".into()).spawn(move || run(&tx)).map_err(|e| format!("alt+tab: {e}"))?;
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Keys { thread_id, handle: Some(handle) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("alt+tab thread ended early".into()),
        }
    }
}

#[cfg(test)]
impl Keys {
    /// The hook is gone, and nobody was told: as Windows does it.
    pub fn lose(&self) {
        unsafe { PostThreadMessageW(self.thread_id, crate::events::WM_APP_HOOK_AGAIN, WPARAM(0), LPARAM(0)) }.unwrap();
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(h) = self.handle.take() {
            crate::window::keyhook::finish(h);
        }
    }
}

fn run(ready: &Sender<Result<u32, String>>) {
    let mut msg = MSG::default();
    let id = unsafe {
        // Give the thread its message queue before anyone posts to it.
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
        // A game can take all of the processor, and Windows waits only a
        // moment for the answer: a late one would give the key to it.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        GetCurrentThreadId()
    };
    // Without one Windows' own opens, and it is tried again then.
    let hook = Placed::new(hook_proc).unwrap_or_else(|e| {
        crate::log::debug(&format!("alt+tab hook: {e}"));
        Placed::none(hook_proc)
    });
    HOOK.set(Some(hook));
    // Called on this thread, between the keys.
    let fronts = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_front), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
    let _ = ready.send(Ok(id));
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        #[cfg(test)]
        if msg.message == crate::events::WM_APP_HOOK_AGAIN {
            HOOK.with_borrow(|h| h.iter().for_each(Placed::lose));
        }
    }
    unsafe {
        let _ = UnhookWinEvent(fronts);
    }
    HOOK.set(None);
}

pub fn is_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk.0)) < 0 }
}

fn tell(s: Says) {
    post(s as usize, 0);
}

fn post(what: usize, key: u32) {
    let target = HWND(TARGET.load(Ordering::Relaxed) as *mut _);
    unsafe {
        let _ = PostMessageW(Some(target), WM_APP_SWITCH, WPARAM(what), LPARAM(key as isize));
    }
}

/// Runs for every key on the system: nothing here may take long.
unsafe extern "system" fn hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lParam points to the key's KBDLLHOOKSTRUCT.
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        HEARD.set(Some(k.time));
        // Keys of our own are for Windows.
        if k.dwExtraInfo != OURS {
            let up = k.flags.0 & LLKHF_UP.0 != 0;
            let held = Held { alt: k.flags.0 & LLKHF_ALTDOWN.0 != 0, shift: is_down(VK_SHIFT), other: is_down(VK_CONTROL) || is_down(VK_LWIN) || is_down(VK_RWIN), windows_own: k.vkCode == u32::from(VK_TAB.0) && !up && windows_own_in_front(), sent: k.flags.0 & LLKHF_INJECTED.0 != 0 };
            let (does, opened) = STATE.with_borrow_mut(|s| {
                if TAKEN.swap(false, Ordering::Acquire) {
                    (s.open, s.by_sent) = (true, true);
                }
                let was = s.open;
                let d = s.on_key(k.vkCode, up, held);
                (d, s.open && !was)
            });
            if opened {
                // The window in front only saw Alt: let go alone, it would
                // open its menu.
                crate::taskbar::numkeys::press_nothing();
            }
            match does {
                Does::Pass if k.vkCode == u32::from(VK_TAB.0) && !up && held.alt => LEFT.set(Some(k.time)),
                Does::Pass => {}
                Does::PassAnd(s) => tell(s),
                Does::Take(s) => {
                    if let Some(s) = s {
                        tell(s);
                    }
                    return LRESULT(1);
                }
                Does::Type(vk) => {
                    post(TYPED, vk);
                    return LRESULT(1);
                }
            }
        }
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT: Held = Held { alt: true, shift: false, other: false, windows_own: false, sent: false };
    const NONE: Held = Held { alt: false, ..ALT };

    fn vk(k: VIRTUAL_KEY) -> u32 {
        u32::from(k.0)
    }

    #[test]
    fn alt_and_tab_go_through_the_windows_and_letting_go_chooses() {
        let mut s = State::default();
        assert_eq!(s.on_key(vk(VK_LMENU), false, NONE), Does::Pass, "Alt always arrives");
        assert_eq!(s.on_key(vk(VK_TAB), false, ALT), Does::Take(Some(Says::Next)));
        assert_eq!(s.on_key(vk(VK_TAB), true, ALT), Does::Take(None), "nor does its letting go arrive");
        assert_eq!(s.on_key(vk(VK_TAB), false, Held { shift: true, ..ALT }), Does::Take(Some(Says::Back)));
        assert_eq!(s.on_key(vk(VK_TAB), true, ALT), Does::Take(None));
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::PassAnd(Says::Done));
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::Pass);
    }

    #[test]
    fn tab_by_itself_and_other_shortcuts_are_left_alone() {
        let mut s = State::default();
        assert_eq!(s.on_key(vk(VK_TAB), false, NONE), Does::Pass);
        assert_eq!(s.on_key(vk(VK_TAB), true, NONE), Does::Pass);
        // Ctrl+Alt+Tab and Win+Tab stay Windows'.
        assert_eq!(s.on_key(vk(VK_TAB), false, Held { other: true, ..ALT }), Does::Pass);
        assert_eq!(s.on_key(vk(VK_ESCAPE), false, ALT), Does::Pass, "Alt+Esc is Windows' too");
        assert!(!s.open);
    }

    #[test]
    fn over_windows_own_nothing_of_ours_opens_unless_it_took_its_place() {
        let over = Held { windows_own: true, ..ALT };
        let mut s = State::default();
        assert_eq!(s.on_key(vk(VK_TAB), false, over), Does::Pass, "Windows' own goes on");
        assert_eq!(s.on_key(vk(VK_TAB), true, over), Does::Pass);
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::Pass, "and Alt chooses there");
        // Ours took its place (`taken`), which may still be on its way out.
        s.open = true;
        assert_eq!(s.on_key(vk(VK_TAB), false, over), Does::Take(Some(Says::Next)));
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::PassAnd(Says::Done));
    }

    #[test]
    fn keys_of_another_program_open_it_but_dont_reach_one_opened_by_hand() {
        let sent = Held { sent: true, ..ALT };
        let mut s = State::default();
        assert_eq!(s.on_key(vk(VK_TAB), false, sent), Does::Take(Some(Says::Next)), "from a remote desktop");
        assert_eq!(s.on_key(vk(VK_TAB), true, sent), Does::Take(None));
        assert_eq!(s.on_key(vk(VK_TAB), false, ALT), Does::Take(Some(Says::Next)), "a finger counts as well");
        assert_eq!(s.on_key(vk(VK_LMENU), true, sent), Does::PassAnd(Says::Done));
        // By hand: a program that presses Alt for a purpose of its own ends nothing.
        s.on_key(vk(VK_TAB), true, ALT);
        s.on_key(vk(VK_TAB), false, ALT);
        for (k, up) in [(VK_LMENU, true), (VK_ESCAPE, false), (VK_TAB, true)] {
            assert_eq!(s.on_key(vk(k), up, sent), Does::Pass);
        }
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::PassAnd(Says::Done));
        // Alt was let go behind the lock screen: the next one is new.
        s.on_key(vk(VK_TAB), false, ALT);
        assert_eq!(s.on_key(vk(VK_LMENU), false, Held { sent: true, ..NONE }), Does::Pass);
        s.open = false;
        assert_eq!(s.on_key(vk(VK_TAB), false, sent), Does::Take(Some(Says::Next)));
    }

    #[test]
    fn windows_own_gives_way_unless_it_was_meant() {
        assert!(is_missed(None, 5000), "no Tab got here");
        assert!(is_missed(Some(1000), 5000), "the one before this was meant");
        assert!(!is_missed(Some(4800), 5000), "Ctrl+Alt+Tab");
        assert!(!is_missed(Some(u32::MAX - 100), 200), "the clock begins anew after 49 days");
    }

    #[test]
    fn a_tab_from_long_ago_opens_nothing_while_alt_is_held() {
        let (down, before) = (i16::MIN, 1);
        assert!(is_by_tab(down, Some(4990), 5000) && is_by_tab(down, None, 5000));
        assert!(!is_by_tab(before, Some(4400), 5000), "Alt was heard, so this Tab would have been");
        assert!(is_by_tab(before, Some(1000), 5000) && is_by_tab(before, None, 5000), "a deaf hook: it was let go already");
        assert!(!is_by_tab(0, None, 5000));
    }

    #[test]
    fn esc_leaves_everything_as_it_was() {
        let mut s = State::default();
        s.on_key(vk(VK_TAB), false, ALT);
        assert_eq!(s.on_key(vk(VK_ESCAPE), false, ALT), Does::Take(Some(Says::Cancel)));
        assert_eq!(s.on_key(vk(VK_ESCAPE), true, ALT), Does::Take(None));
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::Pass, "Alt chooses nothing any more");
    }

    #[test]
    fn letters_dont_reach_the_window_behind_and_a_lost_alt_ends_it() {
        let mut s = State::default();
        s.on_key(vk(VK_TAB), false, ALT);
        assert_eq!(s.on_key(u32::from(b'F'), false, ALT), Does::Type(u32::from(b'F')), "it is typed here");
        assert_eq!(s.on_key(u32::from(b'F'), true, ALT), Does::Take(None));
        assert_eq!(s.on_key(u32::from(b'F'), false, Held { other: true, ..ALT }), Does::Take(None), "Ctrl+F types nothing");
        assert_eq!(s.on_key(0x74, false, ALT), Does::Take(None), "nor does F5");
        assert_eq!(s.on_key(vk(VK_SHIFT), false, ALT), Does::Pass);
        assert_eq!(s.on_key(vk(VK_LCONTROL), false, ALT), Does::Pass);
        assert_eq!(s.on_key(vk(VK_DELETE), false, ALT), Does::Take(Some(Says::CloseIt)));
        // After the lock screen Alt is up, though nobody said so.
        s.on_key(vk(VK_TAB), false, ALT);
        assert_eq!(s.on_key(vk(VK_TAB), false, NONE), Does::Pass);
        assert_eq!(s.on_key(vk(VK_TAB), true, NONE), Does::Pass, "a Tab that arrived is let go too");
        assert!(!s.open);
    }

    #[test]
    fn enter_chooses_and_alt_let_go_after_it_does_nothing() {
        let mut s = State::default();
        s.on_key(vk(VK_TAB), false, ALT);
        assert_eq!(s.on_key(vk(VK_RETURN), false, ALT), Does::Take(Some(Says::Done)));
        assert_eq!(s.on_key(vk(VK_RETURN), true, ALT), Does::Take(None));
        assert_eq!(s.on_key(vk(VK_LMENU), true, ALT), Does::Pass);
        // With Alt held on, Tab begins anew.
        s.on_key(vk(VK_TAB), false, ALT);
        s.on_key(vk(VK_RETURN), false, ALT);
        assert_eq!(s.on_key(u32::from(b'F'), false, ALT), Does::Pass, "the window that came has its keys");
        assert_eq!(s.on_key(vk(VK_TAB), false, ALT), Does::Take(Some(Says::Next)));
    }

    #[test]
    fn letters_digits_space_and_backspace_type() {
        let mut s = State::default();
        s.on_key(vk(VK_TAB), false, ALT);
        for k in [vk(VK_BACK), vk(VK_SPACE), u32::from(b'0'), u32::from(b'9'), u32::from(b'Z'), 0x65, 0xBA, 0xE2] {
            assert_eq!(s.on_key(k, false, ALT), Does::Type(k), "{k:#x}");
            assert_eq!(s.on_key(k, false, ALT), Does::Type(k), "held down, it repeats");
            assert_eq!(s.on_key(k, true, ALT), Does::Take(None));
        }
        // The menu key, Print Screen, F1, and what a program types for another.
        for k in [0x5D, 0x2C, 0x70, 0xE5, 0xE7] {
            assert_eq!(s.on_key(k, false, ALT), Does::Take(None), "{k:#x}");
        }
        assert!(Says::from_id(TYPED).is_none());
    }

    #[test]
    fn what_is_said_arrives_as_it_was() {
        for s in [Says::Next, Says::Back, Says::CloseIt, Says::Cancel, Says::Done, Says::Instead, Says::InsteadBack] {
            assert_eq!(Says::from_id(s as usize), Some(s));
        }
        assert_eq!(Says::from_id(0), None);
    }
}
