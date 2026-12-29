//! Where a button of the mouse went down, on the dock or in a list that hangs from
//! it. What it does as it comes up is done to the very thing it was pressed on, or
//! not at all: a hand slips onto the neighbour, and apps come and go in between.
//!
//! A screen reader sends the same two messages (`access/provider.rs`) with the
//! pointer anywhere, so only messages count here, never where the pointer is or
//! which buttons are down.

use std::cell::Cell;

use windows::Win32::Foundation::WPARAM;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDBLCLK, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_RBUTTONDBLCLK, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

use super::bar::{BarHit, is_quick};
use super::drag::{Ending, Order, What};
use super::hide::Place;
use super::numkeys;
use super::tasks::{Group, MiddleClick, middle_action};
use super::tray::parse::TrayId;
use super::{Host, RightMenu, right_menu};

/// A button of the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Button {
    #[default]
    Left,
    Middle,
    Right,
}

impl Button {
    /// The one that goes down with this message, and whether for the second half of a
    /// double click, which Windows tells otherwise.
    pub fn down(msg: u32) -> Option<(Button, bool)> {
        Some(match msg {
            WM_LBUTTONDOWN => (Button::Left, false),
            WM_LBUTTONDBLCLK => (Button::Left, true),
            WM_MBUTTONDOWN => (Button::Middle, false),
            WM_MBUTTONDBLCLK => (Button::Middle, true),
            WM_RBUTTONDOWN => (Button::Right, false),
            WM_RBUTTONDBLCLK => (Button::Right, true),
            _ => return None,
        })
    }

    /// The one that comes up with it.
    pub fn up(msg: u32) -> Option<Button> {
        Some(match msg {
            WM_LBUTTONUP => Button::Left,
            WM_MBUTTONUP => Button::Middle,
            WM_RBUTTONUP => Button::Right,
            _ => return None,
        })
    }

    /// Whether it is down as the pointer moves with this wParam.
    fn is_held(self, wp: WPARAM) -> bool {
        let key = match self {
            Button::Left => MK_LBUTTON,
            Button::Middle => MK_MBUTTON,
            Button::Right => MK_RBUTTON,
        };
        wp.0 & key.0 as usize != 0
    }
}

/// What the pointer is on, by a name that lasts: another layout gives the numbers
/// in a `BarHit` to others.
#[derive(Clone, PartialEq, Debug, Default)]
pub(super) enum Target {
    /// An app, by the key of its button.
    App(String),
    Tray(TrayId),
    /// What there is only one of.
    Part(BarHit),
    /// A line in the list of an app's windows, or the cross at its end.
    Window { hwnd: isize, closes: bool },
    /// Between the buttons.
    #[default]
    Ground,
    /// The edge of the screen that a dock is tucked away behind.
    Edge,
}

impl Target {
    /// `app` and `icon` say who has the number in `hit` now; one that is gone is
    /// nobody's.
    pub fn of(hit: Option<BarHit>, app: impl FnOnce(usize) -> Option<String>, icon: impl FnOnce(usize) -> Option<TrayId>) -> Target {
        let found = match hit {
            Some(BarHit::Task(g)) => app(g).map(Target::App),
            Some(BarHit::Tray(k)) => icon(k).map(Target::Tray),
            hit => hit.map(Target::Part),
        };
        found.unwrap_or(Target::Ground)
    }
}

/// Which button `part` belongs to. `together`: Windows' signs light up as one and
/// lead to the same panel, so slipping from one to the next is no slip.
pub(super) fn button_with(part: BarHit, together: bool) -> BarHit {
    if together && is_quick(part) { BarHit::Quick } else { part }
}

thread_local! {
    /// The number of the press that is on and its window (raw HWND), readable while the
    /// host is busy; and the last number given.
    static ON: Cell<Option<(u32, isize)>> = const { Cell::new(None) };
    static LAST: Cell<u32> = const { Cell::new(0) };
}

/// Whether `msg` is about a button, and waits while the host is busy: without its
/// beginning a click is none, and without its end something stays pressed in.
pub(super) fn waits(msg: u32) -> bool {
    Button::down(msg).is_some() || Button::up(msg).is_some()
}

/// The number of the press that `msg` breaks off, told to this window (raw HWND) while
/// the host is busy. By the time that is looked at another one may be on.
pub(super) fn breaks_off(window: isize, msg: u32) -> Option<u32> {
    ON.get().filter(|(_, w)| *w == window && matches!(msg, WM_CAPTURECHANGED | WM_CANCELMODE)).map(|(no, _)| no)
}

/// A button of the mouse went down, and hasn't come up yet.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Press {
    /// What tells it from the next one (`Clicks::down`).
    pub no: u32,
    pub button: Button,
    /// In which window (raw HWND), on what, and where (client px).
    pub window: isize,
    pub on: Target,
    pub at: (i32, i32),
    /// The window that the middle button would have closed then.
    pub closes: Option<isize>,
    /// What comes along once the pointer has moved far enough.
    pub what: Option<What>,
    /// It has: this is the order to go back to when that is broken off.
    pub was: Option<Order>,
    /// It hangs where it can't be let go of.
    pub blocked: bool,
}

impl Press {
    /// Whether what it is on hangs on the pointer.
    pub fn is_drag(&self) -> bool {
        self.was.is_some()
    }

    /// What becomes of a drag as the button comes up.
    pub fn ending(&self) -> Ending {
        if self.blocked { Ending::BrokenOff } else { Ending::LetGo }
    }

    /// What its middle click does, when `now` is what one does by now: it closes only
    /// the window it would have closed as it went down.
    pub fn middle(&self, now: MiddleClick) -> MiddleClick {
        match now {
            MiddleClick::Close(h) if self.closes != Some(h) => MiddleClick::Nothing,
            now => now,
        }
    }
}

/// What the button does as it comes up.
#[derive(Debug, PartialEq)]
pub(super) enum Ends {
    /// All of a click was on one thing.
    Click(Press),
    /// What was dragged is let go of.
    Drag(Press),
    /// It went down elsewhere, or there is nothing left to do.
    Nothing,
}

/// What the last click was on, while a second one can make it a double click.
struct Before {
    button: Button,
    window: isize,
    on: Target,
    /// It started an app that had no window.
    launched: bool,
}

/// The button that is down on the dock, if one is: the last of several.
#[derive(Default)]
pub(super) struct Clicks {
    now: Option<Press>,
    /// What it does was done already, and its end is nobody's.
    spent: bool,
    before: Option<Before>,
}

impl Clicks {
    /// `again`: it is the second half of a double click.
    pub fn down(&mut self, mut press: Press, again: bool) {
        let first = self.before.take().filter(|b| again && (b.button, b.window) == (press.button, press.window) && b.on == press.on);
        // The first half closed an app, and another one has moved into its place.
        if again && first.is_none() {
            press.closes = None;
        }
        // The double click of an icon by the clock is told to its app as the button goes
        // down. One that starts an app is a single command, for those who open everything
        // like that: also when its window is there already, which would only go again.
        self.spent = again && press.button == Button::Left && matches!(press.on, Target::Tray(_)) || first.is_some_and(|b| b.launched);
        press.no = LAST.get().wrapping_add(1).max(1);
        LAST.set(press.no);
        ON.set(Some((press.no, press.window)));
        self.now = Some(press);
    }

    /// From now on it is a drag, and Esc is ours (`numkeys`).
    pub fn hang(&mut self, was: Order) {
        if let Some(p) = &mut self.now {
            p.was = Some(was);
            numkeys::dragging(p.no);
        }
    }

    /// Whether what is dragged can't be let go of here; true when that has changed.
    pub fn block(&mut self, on: bool) -> bool {
        self.now.as_mut().is_some_and(|p| std::mem::replace(&mut p.blocked, on) != on)
    }

    /// `button` comes up in `window`, over `on`. Once: another end of the same press
    /// finds nothing.
    pub fn up(&mut self, button: Button, window: isize, on: &Target) -> Ends {
        if self.now.as_ref().is_none_or(|p| p.button != button || p.is_drag() && p.window != window) {
            return Ends::Nothing;
        }
        match self.take() {
            Some(p) if p.is_drag() => Ends::Drag(p),
            Some(p) if !self.spent && p.window == window && p.on == *on => {
                self.before = Some(Before { button: p.button, window: p.window, on: p.on.clone(), launched: false });
                Ends::Click(p)
            }
            _ => Ends::Nothing,
        }
    }

    /// The click that has just ended starts an app that has no window yet.
    pub fn launches(&mut self) {
        if let Some(b) = &mut self.before {
            b.launched = true;
        }
    }

    /// Whether the button came up over another window, which nobody tells: the pointer
    /// moves with this wParam, and without it.
    pub fn came_up(&self, wp: WPARAM) -> bool {
        self.now.as_ref().is_some_and(|p| !p.button.is_held(wp))
    }

    /// It is over, before anything else is done about it: letting go of the pointer is
    /// told at once.
    pub fn take(&mut self) -> Option<Press> {
        let p = self.now.take()?;
        ON.set(None);
        if p.is_drag() {
            numkeys::dragging(0);
        }
        Some(p)
    }

    pub fn now(&self) -> Option<&Press> {
        self.now.as_ref()
    }

    /// Whether the press with this number is still on.
    pub fn is_on(&self, no: u32) -> bool {
        self.now.as_ref().is_some_and(|p| p.no == no)
    }

    pub fn is_drag(&self) -> bool {
        self.now.as_ref().is_some_and(Press::is_drag)
    }
}

impl Drop for Clicks {
    /// Esc belongs to everybody again.
    fn drop(&mut self) {
        self.take();
    }
}

impl Host {
    /// What `hit` on dock `i` is for this button.
    fn target(&self, i: usize, button: Button, hit: Option<BarHit>) -> Target {
        if self.bars[i].hiding.place() != Place::Out {
            return Target::Edge;
        }
        // What has no menu of its own has the dock's, as the ground does.
        let hit = hit.filter(|h| button != Button::Right || right_menu(Some(*h)) != RightMenu::Dock);
        self.name_of(i, hit.map(|h| button_with(h, self.bars[i].signs_are_one())))
    }

    /// The same for a dock that is out, each of Windows' signs by itself.
    pub(super) fn name_of(&self, i: usize, hit: Option<BarHit>) -> Target {
        let app = |g: usize| self.bar_groups(i).get(g).map(|g| g.key.clone());
        let icon = |k: usize| self.tray_view.shown.get(k).map(|ic| ic.id);
        Target::of(hit, app, icon)
    }

    /// The window that the middle button closes on app `g`.
    pub(super) fn would_close(&self, g: &Group) -> Option<isize> {
        match middle_action(g, self.tasks.active(), self.cfg.middle_close) {
            MiddleClick::Close(h) => Some(h),
            _ => None,
        }
    }

    /// Whether something begins as this button goes down: nothing does while something
    /// hangs on the pointer. But when the left one goes down again, its end was lost.
    pub(super) fn may_press(&mut self, button: Button) -> bool {
        if button == Button::Left {
            self.break_off_drag();
        }
        !self.clicks.is_drag()
    }

    /// A button went down on dock `i`, `again` for the second half of a double click.
    pub(super) fn on_press(&mut self, i: usize, (button, again): (Button, bool), hit: Option<BarHit>, at: (i32, i32)) {
        if !self.may_press(button) {
            return;
        }
        let on = self.target(i, button, hit);
        let what = hit.filter(|_| button == Button::Left && !again && on != Target::Edge).and_then(|h| self.can_drag(i, h, at.0));
        let closes = match hit {
            Some(BarHit::Task(g)) if button == Button::Middle => self.bar_groups(i).get(g).and_then(|g| self.would_close(g)),
            _ => None,
        };
        self.clicks.down(Press { button, window: self.bars[i].hwnd.0 as isize, on, at, closes, what, ..Press::default() }, again);
    }

    /// The button came up over dock `i`, at `hit`.
    pub(super) fn on_release(&mut self, i: usize, button: Button, hit: Option<BarHit>) -> Ends {
        let on = self.target(i, button, hit);
        self.clicks.up(button, self.bars[i].hwnd.0 as isize, &on)
    }

    /// The button that is down does nothing any more as it comes up, and what hangs on
    /// the pointer goes back to where it was.
    pub(super) fn break_off(&mut self) {
        let Some(p) = self.clicks.take() else { return };
        if p.is_drag() {
            self.end_drag(p, Ending::BrokenOff);
        } else if let Some(b) = self.bars.iter_mut().find(|b| b.hwnd.0 as isize == p.window) {
            b.press(None, &self.theme);
        } else if let Some(f) = self.flyout.as_mut().filter(|f| f.flyout.hwnd.0 as isize == p.window) {
            f.flyout.press(None, &self.theme);
        }
    }

    /// The same when it is down in this window (raw HWND), which goes, or has lost the
    /// pointer.
    pub(super) fn break_off_in(&mut self, window: isize) {
        if self.clicks.now().is_some_and(|p| p.window == window) {
            self.break_off();
        }
    }

    /// The same for the press with this number, when that is still on.
    pub(super) fn break_off_no(&mut self, no: u32) {
        if self.clicks.is_on(no) {
            self.break_off();
        }
    }

    /// What is dragged goes back, as the list it is in is about to change.
    pub(super) fn break_off_drag(&mut self) {
        if self.clicks.is_drag() {
            self.break_off();
        }
    }

    /// The pointer left this window (raw HWND). The middle button is let go of there, as
    /// a click with it can close something; the others may come back.
    pub(super) fn press_left(&mut self, window: isize) {
        if self.clicks.now().is_some_and(|p| p.button == Button::Middle) {
            self.break_off_in(window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Several;
    use crate::taskbar::layout::Gauge;
    use crate::taskbar::tasks::{TaskClick, click_action};

    const DOCK: isize = 7;
    const MORE: isize = 9;
    use Button::{Left, Middle, Right};

    fn app(key: &str) -> Target {
        Target::App(key.into())
    }

    fn on(target: Target) -> Press {
        Press { window: DOCK, on: target, ..Press::default() }
    }

    /// Whether it counts as a click when it went down on `from` and comes up on `to`.
    fn click(from: Target, to: Target) -> bool {
        let mut c = Clicks::default();
        c.down(on(from), false);
        up(&mut c, DOCK, &to)
    }

    fn up(c: &mut Clicks, window: isize, to: &Target) -> bool {
        matches!(c.up(Left, window, to), Ends::Click(_))
    }

    #[test]
    fn a_release_cannot_choose_another_app() {
        assert!(click(app("a"), app("a")));
        assert!(!click(app("a"), app("b")), "two pixels too far");
        assert!(!click(app("a"), Target::Ground), "it has gone meanwhile");
        assert!(!click(app("a"), Target::Edge), "the dock has");
        assert!(!click(Target::Edge, app("a")), "or it came out under the pointer");
        assert!(!click(app("a"), Target::Part(BarHit::Start)));
        assert!(click(Target::Ground, Target::Ground), "beside the buttons it closes what is open");
        // Nothing went down here, or on another screen's dock.
        let mut c = Clicks::default();
        assert!(!up(&mut c, DOCK, &app("a")));
        c.down(on(app("a")), false);
        assert!(!up(&mut c, DOCK + 1, &app("a")));
        assert!(!up(&mut c, DOCK, &app("a")), "and each press ends once");
        // It was broken off, or came up where nobody told us.
        c.down(on(app("a")), false);
        c.take();
        assert!(!up(&mut c, DOCK, &app("a")));
    }

    #[test]
    fn a_complete_click_survives_relayout() {
        let at = |apps: &[&str], g: usize| Target::of(Some(BarHit::Task(g)), |g| apps.get(g).map(|k| k.to_string()), |_| None);
        let mut c = Clicks::default();
        // An app before it closes while the button is down, and the dock moves up.
        c.down(on(at(&["a", "b", "c"], 2)), false);
        assert!(up(&mut c, DOCK, &at(&["b", "c"], 1)));
        assert!(!up(&mut c, DOCK, &at(&["b", "c"], 1)), "one command");
        // The number is the same, and somebody else has it.
        c.down(on(at(&["a", "b", "c"], 1)), false);
        assert!(!up(&mut c, DOCK, &at(&["a", "c"], 1)));
        c.down(on(at(&["a"], 0)), false);
        assert!(!up(&mut c, DOCK, &at(&[], 0)));
    }

    #[test]
    fn signs_that_look_like_one_button_are_pressed_as_one() {
        let sign = |part, together| Target::of(Some(button_with(part, together)), |_| None, |_| None);
        assert!(click(sign(BarHit::Net, true), sign(BarHit::Battery, true)));
        assert!(!click(sign(BarHit::Net, false), sign(BarHit::Battery, false)), "on one long dock each is its own");
        assert!(!click(sign(BarHit::Net, true), sign(BarHit::Clock, true)));
        assert!(!click(sign(BarHit::Gauge(Gauge::Cpu), true), sign(BarHit::Gauge(Gauge::Memory), true)));
    }

    fn icon(id: u32) -> Target {
        Target::of(Some(BarHit::Tray(0)), |_| None, |_| Some(TrayId::Window(id, 1)))
    }

    #[test]
    fn a_double_click_by_the_clock_is_told_once_and_its_end_is_nobodys() {
        let mut c = Clicks::default();
        c.down(on(icon(5)), false);
        assert!(up(&mut c, DOCK, &icon(5)));
        c.down(on(icon(5)), true);
        assert!(!up(&mut c, DOCK, &icon(5)), "it was told as the button went down");
        // Its end is lost when a window comes up under the pointer: the next click counts.
        c.down(on(icon(5)), true);
        c.down(on(icon(6)), false);
        assert!(up(&mut c, DOCK, &icon(6)));
        // Anywhere else the second half is a click as well, and so is one with the right button.
        c.down(on(Target::Part(BarHit::Start)), true);
        assert!(up(&mut c, DOCK, &Target::Part(BarHit::Start)));
        c.down(Press { button: Right, ..on(icon(5)) }, true);
        assert!(matches!(c.up(Right, DOCK, &icon(5)), Ends::Click(_)));
    }

    /// The middle button on an app, in the list of those without room.
    fn middle(key: &str, closes: isize) -> Press {
        Press { button: Middle, window: MORE, closes: Some(closes), ..on(app(key)) }
    }

    /// Which window is asked to close when it comes up over `to`, whose middle click
    /// closes `now` by then.
    fn closed(c: &mut Clicks, to: &str, now: isize) -> Option<isize> {
        let Ends::Click(p) = c.up(Middle, MORE, &app(to)) else { return None };
        match p.middle(MiddleClick::Close(now)) {
            MiddleClick::Close(h) => Some(h),
            _ => None,
        }
    }

    #[test]
    fn more_never_closes_the_release_row() {
        let mut c = Clicks::default();
        assert_eq!(closed(&mut c, "b", 12), None, "it went down elsewhere");
        c.down(middle("a", 11), false);
        assert_eq!(closed(&mut c, "b", 12), None);
        assert_eq!(closed(&mut c, "a", 11), None, "that press is over");
        c.down(middle("a", 11), false);
        assert_eq!(closed(&mut c, "a", 11), Some(11));
        // Another of its windows came to the front in between.
        c.down(middle("a", 11), false);
        assert_eq!(closed(&mut c, "a", 13), None);
        // The list closed, or shows other apps now: that is another window.
        c.down(Press { window: MORE + 1, ..middle("a", 11) }, false);
        assert_eq!(closed(&mut c, "a", 11), None);
        // The left button's end isn't the middle one's.
        c.down(middle("a", 11), false);
        assert_eq!(c.up(Left, MORE, &app("a")), Ends::Nothing);
        assert_eq!(closed(&mut c, "a", 11), Some(11));
    }

    #[test]
    fn the_second_half_of_a_double_click_closes_no_app_that_took_the_place() {
        let mut c = Clicks::default();
        c.down(middle("a", 11), false);
        assert_eq!(closed(&mut c, "a", 11), Some(11));
        // "a" has gone, and "b" stands where it was.
        c.down(middle("b", 12), true);
        assert_eq!(closed(&mut c, "b", 12), None);
        // Clicked quickly to close one window after the other.
        c.down(middle("b", 12), false);
        assert_eq!(closed(&mut c, "b", 12), Some(12));
        c.down(middle("b", 14), true);
        assert_eq!(closed(&mut c, "b", 14), Some(14));
    }

    #[test]
    fn middle_new_and_right_need_the_same_target() {
        for button in [Middle, Right] {
            let press = || Press { button, ..on(app("a")) };
            let mut c = Clicks::default();
            c.down(press(), false);
            assert_eq!(c.up(button, DOCK, &app("b")), Ends::Nothing, "{button:?}");
            c.down(press(), false);
            let Ends::Click(p) = c.up(button, DOCK, &app("a")) else { panic!("{button:?}") };
            assert_eq!(p.middle(MiddleClick::New), MiddleClick::New);
            assert_eq!(p.middle(MiddleClick::Choose), MiddleClick::Choose);
            assert_eq!(c.up(button, DOCK, &app("a")), Ends::Nothing, "once");
        }
        // Another button meanwhile takes the place of the first.
        let mut c = Clicks::default();
        c.down(on(app("a")), false);
        c.down(Press { button: Right, ..on(app("a")) }, false);
        assert!(!up(&mut c, DOCK, &app("a")));
        assert!(matches!(c.up(Right, DOCK, &app("a")), Ends::Click(_)));
    }

    #[test]
    fn a_button_that_came_up_elsewhere_is_told_by_the_pointer() {
        let held = |all: &[windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS]| WPARAM(all.iter().map(|k| k.0 as usize).sum());
        let mut c = Clicks::default();
        assert!(!c.came_up(held(&[])), "none was down");
        for (button, key) in [(Left, MK_LBUTTON), (Middle, MK_MBUTTON), (Right, MK_RBUTTON)] {
            c.down(Press { button, ..on(app("a")) }, false);
            assert!(!c.came_up(held(&[key])) && c.came_up(held(&[])), "{button:?}");
        }
        assert!(c.came_up(held(&[MK_LBUTTON])), "another one is down now");
    }

    /// A dock that only counts what its buttons do. An app has at most one window here,
    /// in front as soon as it is there.
    #[derive(Default)]
    struct Counts {
        clicks: Clicks,
        open: Vec<String>,
        launched: Vec<String>,
        new: usize,
        minimised: usize,
    }

    impl Counts {
        /// One half of a click, as `Host::on_message` has it.
        fn click(&mut self, button: Button, key: &str, again: bool) {
            self.clicks.down(Press { button, ..on(app(key)) }, again);
            let Ends::Click(p) = self.clicks.up(button, DOCK, &app(key)) else { return };
            let windows = if self.open.iter().any(|k| k == key) { vec![1] } else { Vec::new() };
            let g = Group { key: key.into(), pin: Some(0), windows, flashing: false };
            if button == Middle {
                self.new += usize::from(p.middle(middle_action(&g, Some(1), false)) == MiddleClick::New);
                return;
            }
            match click_action(&g, Some(1), &[], |_| false, Several::Next) {
                TaskClick::Launch => {
                    self.clicks.launches();
                    self.launched.push(key.into());
                }
                TaskClick::Minimize(_) => self.minimised += 1,
                _ => {}
            }
        }
    }

    #[test]
    fn double_click_on_a_cold_pin_launches_once() {
        let mut d = Counts::default();
        d.click(Left, "a", false);
        d.click(Left, "a", true);
        assert_eq!(d.launched, ["a"]);
        // A quick app: its window is in front before the second half.
        let mut d = Counts::default();
        d.click(Left, "a", false);
        d.open.push("a".into());
        d.click(Left, "a", true);
        assert_eq!((d.launched.len(), d.minimised), (1, 0));
        // It runs now, and each click counts, of a double one too.
        d.click(Left, "a", false);
        d.click(Left, "a", true);
        assert_eq!((d.launched.len(), d.minimised), (1, 2));
        // It didn't start: the next click tries again.
        let mut d = Counts::default();
        d.click(Left, "a", false);
        d.click(Left, "a", true);
        d.click(Left, "a", false);
        assert_eq!(d.launched, ["a", "a"]);
        // The second half on another app is that one's click.
        d.click(Left, "b", true);
        assert_eq!(d.launched, ["a", "a", "b"]);
    }

    #[test]
    fn an_explicit_new_window_is_never_coalesced() {
        let mut d = Counts::default();
        // Each click with the middle button opens another one, also right after the app
        // was started. Win+Shift and a digit never comes here at all.
        d.click(Left, "a", false);
        d.click(Middle, "a", false);
        d.click(Middle, "a", true);
        assert_eq!((d.launched.len(), d.new), (1, 2));
    }

    /// The three pins, the first of which hangs on the pointer.
    fn drag(window: isize, was: Order) -> Clicks {
        let mut c = Clicks::default();
        c.down(Press { window, ..on(app("a")) }, false);
        c.hang(was);
        c
    }

    fn list(all: &str) -> Vec<String> {
        all.chars().map(String::from).collect()
    }

    #[test]
    fn capture_after_commit_is_harmless() {
        let (was, now) = (Order::Pins(list("abc")), Order::Pins(list("bca")));
        let mut written = Vec::new();
        let mut c = drag(DOCK, was.clone());
        let Ends::Drag(p) = c.up(Left, DOCK, &Target::Ground) else { panic!("wherever it comes up") };
        written.extend(Ending::LetGo.writes(p.was.as_ref().unwrap(), &now));
        // We let go of the pointer, and are told so; and the button may be told twice.
        written.extend(c.take().and_then(|p| p.was).and_then(|was| Ending::BrokenOff.writes(&was, &now)));
        assert_eq!(c.up(Left, DOCK, &Target::Ground), Ends::Nothing);
        assert_eq!(written, [("pinned", r#"["b", "c", "a"]"#.to_string())]);
        // The other way round: the pointer is lost first, and the end comes late.
        let mut c = drag(DOCK, was);
        assert!(c.take().is_some_and(|p| p.is_drag()));
        assert_eq!(c.up(Left, DOCK, &app("a")), Ends::Nothing, "nor is it a click");
    }

    #[test]
    fn overflow_cancel_writes_nothing() {
        let (was, now) = (Order::Tray(list("abc")), Order::Tray(list("cab")));
        let p = drag(MORE, was.clone()).take().unwrap();
        assert_eq!((p.window, p.was), (MORE, Some(was.clone())));
        assert_eq!(Ending::BrokenOff.writes(&was, &now), None);
        assert_eq!(Ending::LetGo.writes(&was, &now), Some(("tray_order", r#"["c", "a", "b"]"#.to_string())));
        assert_eq!(Ending::LetGo.writes(&was, &was), None, "back in its place, it was moved for nothing");
    }

    #[test]
    fn let_go_of_beyond_the_line_a_drag_is_broken_off() {
        let ends = |lines: &[bool]| {
            let mut c = drag(DOCK, Order::Apps);
            let turns: Vec<bool> = lines.iter().map(|b| c.block(*b)).collect();
            let Ends::Drag(p) = c.up(Left, DOCK, &Target::Ground) else { panic!("it is a drag") };
            (turns, p.ending())
        };
        // The pointer changes only as the line is crossed.
        assert_eq!(ends(&[false, true, true]), (vec![false, true, false], Ending::BrokenOff));
        assert_eq!(ends(&[true, false]), (vec![true, true], Ending::LetGo), "back again before that");
        assert_eq!(ends(&[]), (vec![], Ending::LetGo));
    }

    #[test]
    fn while_something_hangs_on_the_pointer_only_its_own_end_counts() {
        let mut c = drag(DOCK, Order::Apps);
        assert_eq!(c.up(Right, DOCK, &app("a")), Ends::Nothing);
        assert_eq!(c.up(Left, DOCK + 1, &app("a")), Ends::Nothing, "another window's");
        assert!(matches!(c.up(Left, DOCK, &app("b")), Ends::Drag(_)));
    }

    #[test]
    fn a_busy_dock_loses_no_click_and_a_late_end_breaks_off_no_other_press() {
        for m in [WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_RBUTTONUP] {
            assert!(waits(m), "whether one is on or not: a queue keeps their order");
        }
        assert!(!waits(WM_CAPTURECHANGED));
        assert_eq!(breaks_off(DOCK, WM_CAPTURECHANGED), None, "none is on");
        let mut c = Clicks::default();
        c.down(on(app("a")), false);
        let first = breaks_off(DOCK, WM_CAPTURECHANGED).unwrap();
        assert!(c.is_on(first) && breaks_off(DOCK, WM_CANCELMODE) == Some(first));
        assert_eq!((breaks_off(DOCK + 1, WM_CAPTURECHANGED), breaks_off(DOCK, WM_LBUTTONUP)), (None, None));
        c.down(on(app("b")), false);
        assert!(!c.is_on(first), "it comes too late for that one");
        c.take();
        assert_eq!(breaks_off(DOCK, WM_CAPTURECHANGED), None, "we let go of the pointer ourselves");
        c.down(on(app("b")), false);
        drop(c);
        assert_eq!(breaks_off(DOCK, WM_CAPTURECHANGED), None);
    }

    #[test]
    fn each_message_of_a_button_is_known() {
        for (down, twice, up, button) in [
            (WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, Left),
            (WM_MBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONUP, Middle),
            (WM_RBUTTONDOWN, WM_RBUTTONDBLCLK, WM_RBUTTONUP, Right),
        ] {
            assert_eq!((Button::down(down), Button::down(twice), Button::up(up)), (Some((button, false)), Some((button, true)), Some(button)));
            assert_eq!((Button::down(up), Button::up(down), Button::up(twice)), (None, None, None));
        }
    }
}
