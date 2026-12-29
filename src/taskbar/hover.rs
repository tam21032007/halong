//! What a pointer at rest is on once the dock was laid out again under it. An app
//! comes or goes, and by its number the button there is another one's: its tip, its
//! light and its previews would go on being those of the one before.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_CANCEL, TME_HOVER};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, WindowFromPoint};

use super::bar::BarHit;
use super::clicks::Target;
use super::{Host, track};
use crate::layout::RectI;

/// What has become of the thing under the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Under {
    /// It is there as before.
    Same,
    /// It stands elsewhere, and still under the pointer.
    Moved,
    /// Something else is there, or nothing.
    Other,
}

/// By name and place, `was` then and is `now` (px on the screen).
fn under(was: &(Target, RectI), now: Option<&(Target, RectI)>) -> Under {
    match now {
        Some(n) if n.0 != was.0 => Under::Other,
        Some(n) if n.1 != was.1 => Under::Moved,
        Some(_) => Under::Same,
        None => Under::Other,
    }
}

/// Whether what has come under the pointer is named after a while, as if the pointer
/// had come to it. Not when nothing showed any more of what was there: somebody has
/// clicked it, works on something else, and wants no previews to come up by
/// themselves. `shown`: a tip or previews are up; `rested`: the pointer had been there
/// long enough for them.
fn wakes(shown: bool, rested: bool) -> bool {
    shown || !rested
}

/// Where the pointer is (px on the screen).
pub(super) fn pointer() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.is_ok().then_some((p.x, p.y))
}

impl Host {
    /// A part of dock `i` by its name, and where it is.
    pub(super) fn named(&self, i: usize, part: BarHit) -> Option<(Target, RectI)> {
        Some((self.name_of(i, Some(part)), self.bars[i].part_on_screen(part)?))
    }

    /// Where the pointer is on dock `i` (client px); nowhere when something else lies
    /// over that.
    fn pointer_on(&self, i: usize) -> Option<(i32, i32)> {
        let (x, y) = pointer()?;
        let b = &self.bars[i];
        let on: HWND = unsafe { WindowFromPoint(POINT { x, y }) };
        (on == b.hwnd).then_some((x - b.rect.left, y - b.rect.top))
    }

    /// Dock `i` was drawn again; `moved`: its buttons aren't all where they were.
    pub(super) fn after_layout(&mut self, i: usize, moved: bool) {
        self.look_under_pointer(i, moved);
        if self.peek.as_ref().is_some_and(|p| p.dock == self.bars[i].hwnd) {
            self.peek_keeps_up();
        }
    }

    fn look_under_pointer(&mut self, i: usize, moved: bool) {
        // Whatever is dragged says itself what it is over.
        if self.clicks.is_drag() || self.haul.is_some() || self.dragged_on.is_some() {
            return;
        }
        let dock = self.bars[i].hwnd;
        let Some(before) = self.hover.filter(|(h, _)| *h == dock.0 as isize).map(|(_, p)| p) else { return };
        let Some(was) = self.hovered.clone() else { return };
        // Nothing is asked of Windows for a badge or a clock.
        if !moved && self.named(i, before).as_ref() == Some(&was) {
            return;
        }
        let part = self.pointer_on(i).and_then(|(x, y)| self.bars[i].hit(x, y));
        let now = part.and_then(|p| self.named(i, p));
        match under(&was, now.as_ref()) {
            // Its number may be another one all the same.
            Under::Same if part == Some(before) => {}
            u @ (Under::Same | Under::Moved) => {
                self.hover = part.map(|p| (dock.0 as isize, p));
                self.hovered = now;
                self.bars[i].show_hover(part, &self.theme);
                if u == Under::Moved && self.tip.is_shown() && let Some(p) = part {
                    self.say_name(i, p);
                }
            }
            Under::Other => {
                let peeks = self.peek.as_ref().is_some_and(|p| p.dock == dock);
                let wakes = wakes(self.tip.is_shown() || peeks, self.rested);
                self.tip.hide();
                self.hover = None;
                self.set_hover(i, part);
                // The previews that are up are of the app they were opened for.
                self.stop_waiting();
                if !wakes && part.is_some() {
                    track(dock, TME_CANCEL | TME_HOVER, 0);
                    self.asleep = pointer();
                }
            }
        }
    }

    /// The pointer moves on the dock. True when it does so again after something came
    /// under it unasked: it has come to that only now.
    pub(super) fn wakes_up(&mut self) -> bool {
        self.asleep.is_some() && self.asleep != pointer() && {
            self.asleep = None;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(key: &str) -> Target {
        Target::App(key.into())
    }

    fn cell(left: i32) -> RectI {
        RectI { left, top: 1020, right: left + 40, bottom: 1060 }
    }

    #[test]
    fn stationary_hover_follows_the_new_hit() {
        // A and B were there; A has gone, and C stands where B did, with B's number.
        let b = (app("b"), cell(140));
        assert_eq!(under(&b, Some(&(app("c"), cell(140)))), Under::Other);
        assert_eq!(under(&b, None), Under::Other, "or nothing is there");
        // B again, a little further on; or everything as before.
        assert_eq!(under(&b, Some(&(app("b"), cell(120)))), Under::Moved);
        assert_eq!(under(&b, Some(&b.clone())), Under::Same);
        // An icon by the clock whose program has put another one in its place.
        let tray = |id| (Target::Tray(crate::taskbar::tray::parse::TrayId::Window(id, 1)), cell(900));
        assert_eq!(under(&tray(1), Some(&tray(2))), Under::Other);
    }

    #[test]
    fn what_comes_under_a_hand_that_rests_after_a_click_calls_nothing() {
        assert!(wakes(true, true), "B's tip was up: C gets its own after a while");
        assert!(wakes(false, false), "the pointer had only just come");
        assert!(!wakes(false, true), "B was clicked, and its window opens over there");
    }
}
