//! Handing the keyboard on to what was just started: its first new window, or
//! one that flashes because it may not come forward. Windows lets a new window
//! have the keyboard only sometimes: not after the next key, and that is already
//! the release of Enter; and not if a program hands the work to a copy that is
//! running, as browsers do. Without this the next words typed go into the window
//! from before.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::HashSet;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use super::pins::{self, PinTarget};
use super::{Host, buttons, winwatch};
use crate::monitors;

/// What was started, and who may have the keyboard until its window is there.
pub(super) struct Passing {
    /// Who had it then, which may be one of ours.
    holder: Option<isize>,
    /// The window that had it before anything of ours: as ours close it gets it back
    /// for a moment.
    before: Option<isize>,
    /// The windows that were open.
    known: HashSet<isize>,
    /// Which app it is, by the key of its button, where that is known.
    app: Option<String>,
    /// When it has taken too long (ms since boot).
    until: u64,
}

/// How long a window is waited for: started from Start or Search, or from the
/// dock, where the keyboard is with another program and somebody may go on typing.
pub(super) const FROM_LAUNCHER_MS: u64 = 15_000;
pub(super) const FROM_DOCK_MS: u64 = 5_000;

/// What a window that has just come, or calls, means.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    /// It was open before, or is another app's: whatever was started is still to
    /// come.
    Wait,
    /// It is what was started, and may have the keyboard.
    Gets,
    /// The keyboard is somewhere else by now, most likely where it belongs, or it
    /// took too long.
    Over,
}

impl Passing {
    /// `calls`: the window flashes, so it wants to come forward, known or not, if
    /// it can be the one that was started and not only a message in a chat. `app`:
    /// the key of its button. `front`: the window in front now; `ours`: that is one
    /// of this program's.
    fn turn(&self, w: isize, calls: bool, app: Option<&str>, front: Option<isize>, ours: bool, now: u64) -> Turn {
        if now > self.until {
            return Turn::Over;
        }
        let another = self.app.is_some() && self.app.as_deref() != app;
        if self.known.contains(&w) && (!calls || another) {
            return Turn::Wait;
        }
        let still = ours || front.is_none() || front == self.holder || front == self.before;
        if still && front != Some(w) { Turn::Gets } else { Turn::Over }
    }
}

impl Host {
    /// Something is about to be opened: its window has the keyboard, when it
    /// comes within `ms`.
    pub(super) fn expect(&mut self, ms: u64) {
        let (holder, before) = (winwatch::foreground(), winwatch::had_keyboard());
        let known = self.tasks.handles().filter(|h| !winwatch::is_minimised(*h)).collect();
        self.passing = Some(Passing { holder, before, known, app: None, until: buttons::now_ms() + ms });
        unsafe {
            // Whoever wants to come to the front, as far as that is ours to give.
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    /// The same, for the app with the button `key`.
    pub(super) fn expect_app(&mut self, key: &str, ms: u64) {
        self.expect(ms);
        if let Some(p) = &mut self.passing {
            p.app = Some(key.to_string());
        }
    }

    /// Start or Search opens something. An app (an entry as in the pins) with a
    /// button here hops until it is there, as if it had been started from that.
    pub(super) fn opens(&mut self, app: Option<&str>) {
        self.expect(FROM_LAUNCHER_MS);
        let key = app.and_then(|entry| {
            let keys = match pins::pin_target(entry) {
                PinTarget::App(id) => crate::search::running::app_keys(&id),
                PinTarget::Path(_) => pins::keys_for(entry),
            };
            Some(self.tasks.button_of(&keys)?.key.clone())
        });
        if let Some(key) = key {
            self.expect_app(&key, FROM_LAUNCHER_MS);
            self.starts(&key);
        }
    }

    /// The window `w` has just got its button, or flashes (`calls`). Whether it
    /// was given the keyboard.
    pub(super) fn pass_to(&mut self, w: isize, calls: bool) -> bool {
        let Some(p) = &self.passing else { return false };
        if self.tasks.window(w).is_none() || winwatch::is_minimised(w) && !calls {
            return false;
        }
        let front = winwatch::foreground();
        let ours = front.is_some_and(winwatch::is_this_program);
        let app = self.tasks.group_of(w).map(|g| self.tasks.groups()[g].key.as_str());
        match p.turn(w, calls, app, front, ours, buttons::now_ms()) {
            Turn::Wait => return false,
            Turn::Over => {
                self.passing = None;
                return false;
            }
            Turn::Gets => self.passing = None,
        }
        // Never over a game.
        if monitors::game_holds_screen() {
            return false;
        }
        // First with input of our own: the last key was another program's, and
        // Windows would only let the window flash.
        winwatch::come_to_front(HWND(w as *mut _));
        if winwatch::foreground() != Some(w) {
            let home = self.screens.get(&w).and_then(|id| self.bars.iter().position(|b| b.monitor.id == *id));
            self.bring(w, home.or_else(|| self.main_bar()).unwrap_or_default());
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passing() -> Passing {
        Passing { holder: Some(10), before: Some(20), known: HashSet::from([20, 30]), app: None, until: 5_000 }
    }

    #[test]
    fn the_first_new_window_has_the_keyboard_and_one_known_before_is_left_alone() {
        let p = passing();
        assert_eq!(p.turn(99, false, None, Some(10), false, 100), Turn::Gets);
        assert_eq!(p.turn(99, false, None, Some(20), false, 100), Turn::Gets, "it has it back for a moment as Search closes");
        assert_eq!(p.turn(99, false, None, None, false, 100), Turn::Gets, "between two windows");
        assert_eq!(p.turn(99, false, None, Some(77), true, 100), Turn::Gets, "a menu of ours");
        assert_eq!(p.turn(30, false, None, Some(10), false, 100), Turn::Wait);
    }

    #[test]
    fn a_flash_counts_as_new() {
        // The link opens in the browser that runs already.
        assert_eq!(passing().turn(30, true, Some("browser"), Some(10), false, 100), Turn::Gets);
        let browser = Passing { app: Some("browser".into()), ..passing() };
        assert_eq!(browser.turn(30, true, Some("browser"), Some(10), false, 100), Turn::Gets);
        assert_eq!(browser.turn(30, true, Some("chat"), Some(10), false, 100), Turn::Wait, "only a message");
        assert_eq!(browser.turn(99, false, Some("browsers own updater"), Some(10), false, 100), Turn::Gets, "a new one is it, whatever it is called");
    }

    #[test]
    fn nobody_is_pushed_away_who_took_the_keyboard_meanwhile() {
        let p = passing();
        assert_eq!(p.turn(99, false, None, Some(50), false, 100), Turn::Over);
        assert_eq!(p.turn(30, true, None, Some(50), false, 100), Turn::Over);
        assert_eq!(p.turn(99, false, None, Some(99), false, 100), Turn::Over, "Windows gave it the front itself");
        assert_eq!(p.turn(99, false, None, Some(10), false, 5_001), Turn::Over, "too late");
    }
}
