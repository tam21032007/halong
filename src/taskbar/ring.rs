//! Win+T goes along the apps of the main dock with a frame around one of them, as on
//! Windows' own taskbar (`[keys] apps`, off at first): the arrows, Home and End move it,
//! Enter does what Win and the app's number does, Esc leaves.
//!
//! The hook takes Win+T and nothing else for this. All other keys come as they come to
//! any window: the dock's own is in front meanwhile and has the keyboard. So whatever
//! goes wrong here, no key is kept from anybody once another window is in front. Every way
//! out ends in `end`: the keyboard goes back to who had it, unless somebody else has it
//! by then. And a key that means nothing here is a way out too, as is half a minute
//! without any.

use std::cell::Cell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_CAPITAL, VK_CONTROL, VK_DOWN, VK_END, VK_HOME, VK_LAUNCH_APP2, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_NUMLOCK, VK_RCONTROL, VK_RETURN,
    VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SCROLL, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP, VK_BROWSER_BACK,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetShellWindow, KillTimer, SetForegroundWindow, SetTimer, WA_INACTIVE, WM_ACTIVATE, WM_CHAR, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};

use super::bar::BarHit;
use super::clicks::{Button, Target};
use super::hide::Place;
use super::traybar::shift_held;
use super::{Deferred, Host, Mode, numkeys, winwatch};
use crate::events::WM_APP_RING;
use crate::log;

/// Runs once, on the dock's own window, from the last key on.
pub(super) const TIMER_RING: usize = 27;
/// Whoever hasn't touched a key for this long has forgotten about it (ms).
const FORGOTTEN_MS: u32 = 30_000;
/// What `numkeys` presses so that Start stays closed. It means nothing to anybody.
const NOTHING: u16 = 0xE8;

thread_local! {
    /// The dock's window (raw HWND) while the frame is on it, for when the host is busy
    /// (0: none).
    static ON: Cell<isize> = const { Cell::new(0) };
}

/// Where the keyboard is on the dock.
#[derive(Debug)]
pub(super) struct Ring {
    /// The dock's window (raw HWND).
    dock: isize,
    /// On what, by a name that lasts, and the how manieth that was.
    on: Target,
    at: usize,
    /// Who had the keyboard before.
    before: Option<isize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Step {
    Next,
    Back,
    First,
    Last,
}

/// What a key means here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Key {
    Go(Step),
    Pick,
    /// Esc, and every key that has nothing to do here.
    Leave,
    /// Shift and its like, and the arrows across the dock.
    Nothing,
}

/// Whatever has to do with it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Event {
    /// Win+T.
    Asked,
    /// A key came to the dock's window; `true`: it is still down from before.
    Key(Key, bool),
    /// The dock, or something else of ours, is used in another way: a button of the mouse
    /// went down, Win and a number, Start.
    Used,
    /// The dock's window doesn't have the keyboard any more.
    Left,
    /// Another window may be in front.
    Front,
    /// The dock was drawn: its row may be another one.
    Drawn,
    /// The dock hides, is made anew or goes, its screen goes, Win+T was switched off or
    /// can't be taken any more.
    Gone,
    /// Nobody has touched a key for long.
    Forgotten,
}

/// The dock it is on (`Host`), or in tests something that writes down what is done.
pub(super) trait Along {
    fn ring(&mut self) -> &mut Option<Ring>;
    /// The main dock comes out for it: its window, and which of its row is in front.
    /// `None`: it can't, or has no app.
    fn comes_out(&mut self) -> Option<(isize, usize)>;
    /// What there is to go along on that dock, in its order.
    fn row(&self, dock: isize) -> Vec<Target>;
    /// The window in front.
    fn front(&self) -> Option<isize>;
    /// Who has the keyboard, or had it before something that only comes and goes.
    fn had_keyboard(&self) -> Option<isize>;
    /// The dock's window comes to the front. Whether it did.
    fn takes_keyboard(&mut self, dock: isize) -> bool;
    /// This one has the keyboard again, or if that has gone, the desktop.
    fn gives_keyboard(&mut self, to: Option<isize>);
    /// The frame goes to where the ring is; `moved`: that is another button. Without a
    /// ring it goes away.
    fn shows(&mut self, dock: isize, moved: bool);
    fn picks(&mut self, dock: isize, on: Target);
}

/// Where the next one is among `n`, one after the other and round again.
fn step(n: usize, at: usize, to: Step) -> usize {
    match to {
        Step::Next => (at + 1) % n.max(1),
        Step::Back => (at + n.max(1) - 1) % n.max(1),
        Step::First => 0,
        Step::Last => n.saturating_sub(1),
    }
}

/// Which of the `row` it is on now: the same as before, wherever that is, or what stands
/// in its place.
fn still_on(row: &[Target], on: &Target, at: usize) -> Option<usize> {
    row.iter().position(|t| t == on).or_else(|| Some(at.min(row.len().checked_sub(1)?)))
}

/// What a key means on a dock that lies along the screen, or is `upright`. `menu`: it is
/// F10, or Alt is held: Alt+F4 and Alt+Space ask for something of a window, and this
/// is none that anybody knows of.
fn meant(vk: VIRTUAL_KEY, menu: bool, shift: bool, upright: bool) -> Key {
    let (back, next) = if upright { (VK_UP, VK_DOWN) } else { (VK_LEFT, VK_RIGHT) };
    match vk {
        _ if menu && vk != VK_MENU => Key::Leave,
        _ if vk == back => Key::Go(Step::Back),
        _ if vk == next => Key::Go(Step::Next),
        VK_TAB => Key::Go(if shift { Step::Back } else { Step::Next }),
        VK_HOME => Key::Go(Step::First),
        VK_END => Key::Go(Step::Last),
        VK_RETURN | VK_SPACE => Key::Pick,
        VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => Key::Nothing,
        VK_SHIFT | VK_CONTROL | VK_MENU | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU | VK_LWIN | VK_RWIN | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL => Key::Nothing,
        // The volume, the music, the browser: they do what they do anywhere.
        VIRTUAL_KEY(k) if k == NOTHING || (VK_BROWSER_BACK.0..=VK_LAUNCH_APP2.0).contains(&k) => Key::Nothing,
        _ => Key::Leave,
    }
}

/// Whether Win+T is taken: only while there is something to go along. `main`: where the
/// main dock is, and how many apps it has. Over a fullscreen app it is Windows' key.
fn may(wanted: bool, real: bool, main: Option<(Place, usize)>) -> bool {
    wanted && real && main.is_some_and(|(place, apps)| place != Place::Gone && apps > 0)
}

pub(super) fn on(d: &mut impl Along, e: Event) {
    let Some(dock) = d.ring().as_ref().map(|r| r.dock) else {
        match e {
            Event::Asked => begin(d),
            // The dock's window has the keyboard, and nobody goes along it.
            Event::Key(Key::Nothing, _) => {}
            Event::Key(..) => {
                let to = d.had_keyboard();
                d.gives_keyboard(to);
            }
            _ => {}
        }
        return;
    };
    let here = d.front() == Some(dock);
    match e {
        Event::Asked if here => go(d, Step::Next),
        Event::Asked => {
            end(d, false);
            begin(d);
        }
        Event::Key(Key::Go(to), _) => go(d, to),
        Event::Key(Key::Pick, false) => {
            // The keyboard goes back first: from there on it is Win and a number.
            if let Some(r) = end(d, true) {
                d.picks(dock, r.on);
            }
        }
        Event::Key(Key::Pick, true) | Event::Key(Key::Nothing, _) => {}
        Event::Key(Key::Leave, _) | Event::Used | Event::Gone | Event::Forgotten => _ = end(d, true),
        Event::Left => _ = end(d, false),
        Event::Front if here => {}
        Event::Front => _ = end(d, false),
        Event::Drawn => {
            let row = d.row(dock);
            let Some(r) = d.ring() else { return };
            match still_on(&row, &r.on, r.at) {
                Some(at) => {
                    let moved = row[at] != r.on;
                    (r.on, r.at) = (row[at].clone(), at);
                    d.shows(dock, moved);
                }
                None => _ = end(d, true),
            }
        }
    }
}

fn begin(d: &mut impl Along) {
    let Some((dock, at)) = d.comes_out() else { return };
    let row = d.row(dock);
    let Some(on) = row.get(at).or(row.first()).cloned() else { return };
    let before = d.had_keyboard().filter(|h| *h != dock);
    // Without the keyboard there is nothing to be done here.
    if !d.takes_keyboard(dock) {
        return;
    }
    let at = row.iter().position(|t| *t == on).unwrap_or(0);
    ON.set(dock);
    *d.ring() = Some(Ring { dock, on, at, before });
    d.shows(dock, true);
}

fn go(d: &mut impl Along, to: Step) {
    let Some(dock) = d.ring().as_ref().map(|r| r.dock) else { return };
    let row = d.row(dock);
    let Some(r) = d.ring() else { return };
    let at = step(row.len(), still_on(&row, &r.on, r.at).unwrap_or(0), to);
    let Some(on) = row.get(at).cloned() else {
        end(d, true);
        return;
    };
    (r.on, r.at) = (on, at);
    d.shows(dock, true);
}

/// It is over. `gives`: the keyboard goes back to who had it, if the dock's window still
/// has it. Never from anybody else: whoever has gone on to another window stays there.
fn end(d: &mut impl Along, gives: bool) -> Option<Ring> {
    let r = d.ring().take()?;
    // First: giving it back is a message to this very window.
    ON.set(0);
    d.shows(r.dock, true);
    if gives && d.front() == Some(r.dock) {
        d.gives_keyboard(r.before);
    }
    Some(r)
}

/// What a message to window `hwnd` (raw) is put off to while the host is busy.
pub(super) fn waits(hwnd: isize, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<Deferred> {
    match msg {
        WM_APP_RING => Some(Deferred::Ring(Event::Asked)),
        _ if hwnd == 0 || ON.get() != hwnd => None,
        WM_KEYDOWN | WM_SYSKEYDOWN => Some(Deferred::Button { hwnd, msg, wp: wp.0, lp: lp.0 }),
        WM_ACTIVATE | WM_KILLFOCUS => Some(Deferred::Ring(Event::Front)),
        _ => None,
    }
}

impl Along for Host {
    fn ring(&mut self) -> &mut Option<Ring> {
        &mut self.ring
    }

    fn comes_out(&mut self) -> Option<(isize, usize)> {
        // Not while something hangs on the pointer: that is still to be put down.
        let i = self.main_bar().filter(|_| !self.clicks.is_drag() && self.haul.is_none())?;
        self.close_peek();
        self.leave_launcher(true);
        self.close_flyout();
        self.close_panels();
        self.call_out(i);
        let b = &self.bars[i];
        let front = self.tasks.active();
        let at = b.scene.as_ref().and_then(|s| s.tasks.iter().take(b.shown_tasks()).position(|t| t.active)).filter(|_| front.is_some());
        (b.hiding.place() == Place::Out).then_some((b.hwnd.0 as isize, at.unwrap_or(0)))
    }

    fn row(&self, dock: isize) -> Vec<Target> {
        let Some(b) = self.bars.iter().find(|b| b.hwnd.0 as isize == dock) else { return Vec::new() };
        let apps = b.scene.iter().flat_map(|s| &s.tasks).take(b.shown_tasks()).map(|t| Target::App(t.key.clone()));
        apps.chain(b.parts.more.map(|_| Target::Part(BarHit::More))).collect()
    }

    fn front(&self) -> Option<isize> {
        winwatch::foreground()
    }

    fn had_keyboard(&self) -> Option<isize> {
        winwatch::had_keyboard()
    }

    fn takes_keyboard(&mut self, dock: isize) -> bool {
        winwatch::come_to_front(HWND(dock as *mut _));
        winwatch::foreground() == Some(dock)
    }

    fn gives_keyboard(&mut self, to: Option<isize>) {
        let desktop = unsafe { GetShellWindow() };
        let to = to.filter(|h| winwatch::is_open(*h) && !winwatch::is_minimised(*h)).map_or(desktop, |h| HWND(h as *mut _));
        for h in [to, desktop] {
            unsafe {
                let _ = SetForegroundWindow(h);
            }
            if !winwatch::foreground().is_some_and(|f| self.bar_index(HWND(f as *mut _)).is_some()) {
                return;
            }
        }
        log::debug("taskbar: the dock keeps the keyboard, nobody takes it");
    }

    fn shows(&mut self, dock: isize, moved: bool) {
        let hwnd = HWND(dock as *mut _);
        let Some(i) = self.bar_index(hwnd) else { return };
        let part = self.ring.as_ref().and_then(|r| self.part_of(i, &r.on));
        self.bars[i].show_ring(part, &self.theme);
        if !moved {
            return;
        }
        match part {
            Some(p) => self.say_name(i, p),
            None => self.tip.hide(),
        }
        unsafe {
            if part.is_some() {
                SetTimer(Some(hwnd), TIMER_RING, FORGOTTEN_MS, None);
            } else {
                let _ = KillTimer(Some(hwnd), TIMER_RING);
            }
        }
        self.tell_readers(i);
    }

    fn picks(&mut self, dock: isize, on: Target) {
        let Some(i) = self.bar_index(HWND(dock as *mut _)) else { return };
        match self.part_of(i, &on) {
            Some(BarHit::Task(g)) => self.open_by_key(i, g, false),
            Some(BarHit::More) => self.toggle_more(i),
            _ => {}
        }
    }
}

impl Host {
    /// Where on dock `i` that is now.
    fn part_of(&self, i: usize, on: &Target) -> Option<BarHit> {
        match on {
            Target::App(key) => self.bars[i].scene.as_ref()?.tasks.iter().take(self.bars[i].shown_tasks()).position(|t| t.key == *key).map(BarHit::Task),
            Target::Part(p) => Some(*p),
            _ => None,
        }
    }

    /// Whether the keyboard goes along dock `i`.
    pub(super) fn ring_on(&self, i: usize) -> bool {
        self.ring.as_ref().is_some_and(|r| r.dock == self.bars[i].hwnd.0 as isize)
    }

    /// The part of dock `i` that the keyboard is on.
    pub(super) fn ringed(&self, i: usize) -> Option<BarHit> {
        let r = self.ring.as_ref().filter(|_| self.ring_on(i))?;
        self.part_of(i, &r.on)
    }

    /// Win+T is ours or Windows', as things are now.
    pub(super) fn mind_ring_key(&self) {
        // Nothing is looked at for a key that is Windows' anyway.
        let wanted = self.whole.keys.apps;
        let main = self.main_bar().filter(|_| wanted).map(|i| (self.bars[i].hiding.place(), self.bar_groups(i).len()));
        numkeys::ring(may(wanted, self.mode == Mode::Real && numkeys::runs(), main));
    }

    /// A message to one of the dock's windows, before anything else is done with it. What
    /// is answered goes no further.
    pub(super) fn on_ring_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        /// In a key's lParam: it was down already.
        const REPEATS: isize = 1 << 30;
        if msg == WM_APP_RING {
            on(self, Event::Asked);
            return Some(LRESULT(0));
        }
        if self.ring.is_some() && Button::down(msg).is_some() {
            on(self, Event::Used);
        }
        self.bar_index(hwnd)?;
        let mine = self.bar_index(hwnd).is_some_and(|i| self.ring_on(i));
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let key = meant(VIRTUAL_KEY(wp.0 as u16), msg == WM_SYSKEYDOWN, shift_held(), self.side.is_vertical());
                on(self, Event::Key(key, lp.0 & REPEATS != 0));
            }
            // Alt by itself would look for a menu.
            WM_KEYUP | WM_SYSKEYUP | WM_CHAR | WM_SYSCHAR => {}
            WM_TIMER if wp.0 == TIMER_RING => {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_RING);
                }
                if mine {
                    on(self, Event::Forgotten);
                }
            }
            WM_ACTIVATE | WM_KILLFOCUS => {
                if mine && (msg == WM_KILLFOCUS || wp.0 as u32 & 0xFFFF == WA_INACTIVE) {
                    on(self, Event::Left);
                }
                return None;
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

    const DOCK: isize = 1;
    const EDITOR: isize = 50;
    const BROWSER: isize = 60;

    fn app(key: &str) -> Target {
        Target::App(key.into())
    }

    /// A dock on a desk with windows, all made up.
    struct Desk {
        ring: Option<Ring>,
        row: Vec<Target>,
        active: usize,
        out: bool,
        front: Option<isize>,
        /// Windows lets the dock come to the front.
        lets: bool,
        frame: Option<Target>,
        given: Vec<Option<isize>>,
        picked: Vec<Target>,
    }

    impl Desk {
        fn new(row: &[&str]) -> Desk {
            Desk { ring: None, row: row.iter().map(|k| app(k)).collect(), active: 0, out: true, front: Some(EDITOR), lets: true, frame: None, given: Vec::new(), picked: Vec::new() }
        }

        /// Win+T was pressed on it.
        fn asked(row: &[&str]) -> Desk {
            let mut d = Desk::new(row);
            on(&mut d, Event::Asked);
            assert_eq!((d.front, d.frame.clone()), (Some(DOCK), Some(app(row[0]))));
            d
        }

        fn key(&mut self, k: Key) {
            on(self, Event::Key(k, false));
        }

        /// Nothing is left of it, neither here nor for when the host is busy.
        fn is_over(&self) -> bool {
            self.ring.is_none() && self.frame.is_none() && ON.get() == 0
        }
    }

    impl Along for Desk {
        fn ring(&mut self) -> &mut Option<Ring> {
            &mut self.ring
        }
        fn comes_out(&mut self) -> Option<(isize, usize)> {
            self.out.then_some((DOCK, self.active))
        }
        fn row(&self, _: isize) -> Vec<Target> {
            self.row.clone()
        }
        fn front(&self) -> Option<isize> {
            self.front
        }
        fn had_keyboard(&self) -> Option<isize> {
            self.front.filter(|h| *h != DOCK).or(Some(EDITOR))
        }
        fn takes_keyboard(&mut self, dock: isize) -> bool {
            if self.lets {
                self.front = Some(dock);
            }
            self.lets
        }
        fn gives_keyboard(&mut self, to: Option<isize>) {
            assert!(ON.get() == 0 && self.ring.is_none(), "over before the message comes that says so");
            self.front = to;
            self.given.push(to);
        }
        fn shows(&mut self, _: isize, _: bool) {
            self.frame = self.ring.as_ref().map(|r| r.on.clone());
        }
        fn picks(&mut self, _: isize, on: Target) {
            assert_ne!(self.front, Some(DOCK), "as by a number: the dock isn't in front");
            self.picked.push(on);
        }
    }

    #[test]
    fn win_t_is_taken_only_when_navigation_is_available() {
        let out = Some((Place::Out, 3));
        assert!(may(true, true, out) && may(true, true, Some((Place::Tucked, 1))), "one that hides comes out");
        assert!(!may(false, true, out), "switched off, as it is at first");
        assert!(!may(true, false, out), "beside Windows' own taskbar, or without the hook");
        assert!(!may(true, true, Some((Place::Gone, 3))), "over a fullscreen app");
        assert!(!may(true, true, Some((Place::Out, 0))) && !may(true, true, None), "no app, no dock");
        assert!(!crate::config::Config::default().keys.apps);
    }

    #[test]
    fn it_starts_at_the_app_in_front_and_goes_round_by_win_t_and_the_arrows() {
        let mut d = Desk { active: 1, ..Desk::new(&["a", "b", "c"]) };
        on(&mut d, Event::Asked);
        assert_eq!(d.frame, Some(app("b")));
        for (e, at) in [
            (Event::Asked, "c"),
            (Event::Asked, "a"),
            (Event::Key(Key::Go(Step::Back), false), "c"),
            (Event::Key(Key::Go(Step::Next), true), "a"),
            (Event::Key(Key::Go(Step::Last), false), "c"),
            (Event::Key(Key::Go(Step::First), false), "a"),
            (Event::Key(Key::Nothing, false), "a"),
        ] {
            on(&mut d, e);
            assert_eq!(d.frame, Some(app(at)), "{e:?}");
        }
        assert!(d.picked.is_empty() && d.given.is_empty(), "nothing opens on the way");
        on(&mut d, Event::Left);
        assert!(d.is_over());
    }

    #[test]
    fn esc_gives_the_keyboard_back() {
        let mut d = Desk::asked(&["a", "b"]);
        d.key(Key::Leave);
        assert!(d.is_over() && d.picked.is_empty());
        assert_eq!(d.given, [Some(EDITOR)]);
        // The next one isn't ours at all.
        assert_eq!(d.front, Some(EDITOR));
    }

    #[test]
    fn enter_opens_that_app_once_and_after_the_keyboard_is_back() {
        let mut d = Desk::asked(&["a", "b"]);
        d.key(Key::Go(Step::Next));
        // Still down from before Win+T.
        on(&mut d, Event::Key(Key::Pick, true));
        assert!(d.picked.is_empty() && d.ring.is_some());
        d.key(Key::Pick);
        assert!(d.is_over());
        assert_eq!((d.picked.as_slice(), d.given.as_slice()), ([app("b")].as_slice(), [Some(EDITOR)].as_slice()));
    }

    #[test]
    fn a_click_or_another_key_of_the_dock_ends_it() {
        let mut d = Desk::asked(&["a"]);
        on(&mut d, Event::Used);
        assert!(d.is_over());
        assert_eq!(d.given, [Some(EDITOR)]);
    }

    #[test]
    fn escape_restores_only_owned_focus() {
        // Another window comes to the front, whoever tells of it first.
        for e in [Event::Left, Event::Front, Event::Used, Event::Gone, Event::Forgotten, Event::Key(Key::Leave, false)] {
            let mut d = Desk::asked(&["a", "b"]);
            d.front = Some(BROWSER);
            on(&mut d, e);
            assert!(d.is_over(), "{e:?}");
            assert_eq!((d.front, d.given.len()), (Some(BROWSER), 0), "{e:?}: whoever went there stays there");
        }
        // Between two windows none is in front for a moment.
        let mut d = Desk::asked(&["a"]);
        d.front = None;
        on(&mut d, Event::Front);
        assert!(d.is_over() && d.given.is_empty());
        // It says so while the dock is still said to be in front.
        let mut d = Desk::asked(&["a"]);
        on(&mut d, Event::Left);
        assert!(d.is_over() && d.given.is_empty(), "nothing is taken from the one that comes");
        // A window of the dock's own that moved is no other one.
        let mut d = Desk::asked(&["a"]);
        on(&mut d, Event::Front);
        assert!(d.ring.is_some());
        on(&mut d, Event::Gone);
        assert!(d.is_over());
    }

    #[test]
    fn it_ends_with_the_dock_the_screen_the_hook_and_the_switch() {
        // All of them say the same, while the window that goes is still there.
        let mut d = Desk::asked(&["a", "b"]);
        on(&mut d, Event::Gone);
        assert!(d.is_over());
        assert_eq!(d.given, [Some(EDITOR)]);
        on(&mut d, Event::Gone);
        assert_eq!(d.given.len(), 1, "once");
    }

    #[test]
    fn whoever_forgets_about_it_can_type_again() {
        let mut d = Desk::asked(&["a"]);
        on(&mut d, Event::Forgotten);
        assert!(d.is_over());
        assert_eq!(d.given, [Some(EDITOR)]);
        // The window that had the keyboard has gone meanwhile, or none had it.
        let mut d = Desk { front: Some(DOCK), ..Desk::new(&["a"]) };
        d.key(Key::Leave);
        assert_eq!(d.given, [Some(EDITOR)], "a key that comes without a frame sends the keyboard away too");
        d.key(Key::Nothing);
        assert_eq!(d.given.len(), 1);
    }

    #[test]
    fn keyboard_selection_survives_a_reorder() {
        let mut d = Desk::asked(&["a", "b"]);
        d.key(Key::Go(Step::Next));
        d.row = vec![app("b"), app("a")];
        on(&mut d, Event::Drawn);
        assert_eq!((d.frame.clone(), d.ring.as_ref().map(|r| r.at)), (Some(app("b")), Some(0)));
        d.key(Key::Pick);
        assert_eq!(d.picked, [app("b")]);
    }

    #[test]
    fn it_goes_to_the_neighbour_of_an_app_that_goes_and_ends_with_the_last_one() {
        let mut d = Desk::asked(&["a", "b", "c"]);
        d.key(Key::Go(Step::Last));
        d.row.pop();
        on(&mut d, Event::Drawn);
        assert_eq!(d.frame, Some(app("b")));
        d.row.remove(0);
        on(&mut d, Event::Drawn);
        assert_eq!(d.frame, Some(app("b")));
        d.row.clear();
        on(&mut d, Event::Drawn);
        assert!(d.is_over());
        assert_eq!(d.given, [Some(EDITOR)]);
        // Gone in the moment of a key, before anything was drawn.
        let mut d = Desk::asked(&["a"]);
        d.row.clear();
        d.key(Key::Go(Step::Next));
        assert!(d.is_over());
    }

    #[test]
    fn without_the_keyboard_there_is_no_frame() {
        let mut d = Desk { lets: false, ..Desk::new(&["a"]) };
        on(&mut d, Event::Asked);
        assert!(d.is_over() && d.given.is_empty() && d.front == Some(EDITOR));
        for mut d in [Desk { out: false, ..Desk::new(&["a"]) }, Desk::new(&[])] {
            on(&mut d, Event::Asked);
            assert!(d.is_over() && d.front == Some(EDITOR));
        }
        // The dock lost it and nobody has said so yet: the key begins anew.
        let mut d = Desk::asked(&["a", "b"]);
        d.key(Key::Go(Step::Next));
        d.front = Some(BROWSER);
        on(&mut d, Event::Asked);
        assert_eq!((d.frame.clone(), d.ring.as_ref().and_then(|r| r.before)), (Some(app("a")), Some(BROWSER)));
        d.key(Key::Leave);
        assert_eq!(d.given, [Some(BROWSER)]);
    }

    #[test]
    fn keys_go_along_the_dock_and_all_others_leave_it() {
        let flat = |vk| meant(vk, false, false, false);
        assert_eq!([VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].map(flat), [Key::Go(Step::Back), Key::Go(Step::Next), Key::Nothing, Key::Nothing]);
        let upright = |vk| meant(vk, false, false, true);
        assert_eq!([VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN].map(upright), [Key::Nothing, Key::Nothing, Key::Go(Step::Back), Key::Go(Step::Next)]);
        assert_eq!((flat(VK_TAB), meant(VK_TAB, false, true, false)), (Key::Go(Step::Next), Key::Go(Step::Back)));
        assert_eq!([VK_HOME, VK_END, VK_RETURN, VK_SPACE, VK_ESCAPE].map(flat), [Key::Go(Step::First), Key::Go(Step::Last), Key::Pick, Key::Pick, Key::Leave]);
        // What comes along with Win+T, and what is to work anywhere.
        for vk in [0xE8, VK_LWIN.0, VK_RMENU.0, VK_MENU.0, 0xAF, 0xB3] {
            assert_eq!(flat(VIRTUAL_KEY(vk)), Key::Nothing, "{vk:x}");
        }
        // Letters, an input method: whoever types isn't here any more.
        for vk in [u16::from(b'T'), u16::from(b'5'), 0xE5] {
            assert_eq!(flat(VIRTUAL_KEY(vk)), Key::Leave, "{vk:x}");
        }
        // Alt+F4 closes no dock, and Alt+Space opens no app.
        for vk in [VIRTUAL_KEY(0x73), VK_SPACE, VK_RIGHT] {
            assert_eq!(meant(vk, true, false, false), Key::Leave);
        }
        assert_eq!(meant(VK_MENU, true, false, false), Key::Nothing, "Alt by itself, on the way to Alt+Tab");
    }

    #[test]
    fn while_the_dock_is_busy_its_keys_and_the_end_of_it_wait() {
        let w = |hwnd, msg| waits(hwnd, msg, WPARAM(0x25), LPARAM(0));
        ON.set(0);
        assert!(w(DOCK, WM_KEYDOWN).is_none() && w(0, WM_KEYDOWN).is_none());
        assert!(matches!(w(DOCK, WM_APP_RING), Some(Deferred::Ring(Event::Asked))));
        ON.set(DOCK);
        assert!(matches!(w(DOCK, WM_KEYDOWN), Some(Deferred::Button { hwnd: DOCK, wp: 0x25, .. })));
        assert!(matches!(w(DOCK, WM_ACTIVATE), Some(Deferred::Ring(Event::Front))));
        assert!(w(EDITOR, WM_KEYDOWN).is_none() && w(DOCK, WM_CHAR).is_none());
        ON.set(0);
    }
}
