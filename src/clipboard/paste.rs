//! Pasting into the window the user came from. It has to be in front again,
//! and the keys that chose what to paste have to be let go of: an Enter that is
//! still down would repeat in the other window, and in a chat that sends the
//! message.
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT, VK_V};

/// A window that isn't back by then won't be; the text is on the clipboard.
const GIVE_UP_MS: u64 = 3000;
/// It needs a moment to give the keyboard to the field that had it.
const IN_FRONT_MS: u64 = 30;
/// How often it is looked at meanwhile.
pub const STEP_MS: u32 = 12;

/// On its way to the window `to`.
pub struct Pasting {
    pub to: isize,
    since: u64,
    /// Since when it is in front, with no key down.
    there: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Wait,
    /// Ctrl+V, now.
    Press,
    GiveUp,
}

impl Pasting {
    pub fn new(to: isize, now: u64) -> Pasting {
        Pasting { to, since: now, there: None }
    }

    /// `front`: the window in front; `open`: ours to paste into is still there;
    /// `busy`: keys are down.
    pub fn step(&mut self, now: u64, front: isize, open: bool, busy: bool) -> Next {
        if !open || now.saturating_sub(self.since) > GIVE_UP_MS {
            return Next::GiveUp;
        }
        if front != self.to || busy {
            self.there = None;
            return Next::Wait;
        }
        if now.saturating_sub(*self.there.get_or_insert(now)) >= IN_FRONT_MS { Next::Press } else { Next::Wait }
    }
}

/// Whether a key is down that would mix with Ctrl+V, or repeat afterwards.
pub fn busy() -> bool {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0;
    [VK_LWIN, VK_RWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_RETURN, VK_V].into_iter().any(down)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TO: isize = 7;

    #[test]
    fn it_pastes_once_the_window_is_back_and_enter_is_up() {
        let mut p = Pasting::new(TO, 1000);
        assert_eq!(p.step(1000, 3, true, true), Next::Wait, "still ours in front");
        assert_eq!(p.step(1040, TO, true, true), Next::Wait, "Enter is still down");
        assert_eq!(p.step(1052, TO, true, false), Next::Wait, "a moment for its field");
        assert_eq!(p.step(1064, TO, true, false), Next::Wait);
        assert_eq!(p.step(1082, TO, true, false), Next::Press);
    }

    #[test]
    fn another_window_in_between_starts_the_moment_again() {
        let mut p = Pasting::new(TO, 0);
        p.step(0, TO, true, false);
        assert_eq!(p.step(40, 9, true, false), Next::Wait);
        assert_eq!(p.step(52, TO, true, false), Next::Wait);
        assert_eq!(p.step(82, TO, true, false), Next::Press);
    }

    #[test]
    fn a_window_that_is_gone_or_never_comes_back_is_given_up() {
        assert_eq!(Pasting::new(TO, 0).step(5, TO, false, false), Next::GiveUp);
        let mut p = Pasting::new(TO, 0);
        assert_eq!(p.step(GIVE_UP_MS, 9, true, false), Next::Wait);
        assert_eq!(p.step(GIVE_UP_MS + 1, 9, true, false), Next::GiveUp);
    }
}
