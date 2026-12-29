//! Another key in the place of the Windows key, for a keyboard whose own is
//! broken (`[keys] win_from`): by itself it opens Start, with another key it is
//! their shortcut. The hook in `numkeys` asks here first.
//!
//! The Windows key is never held down for Windows meanwhile. Its letting go
//! could be missed (no hook is told of keys that go to an administrator's
//! window), and from then on every letter typed would be a shortcut. So
//! nothing of this key arrives anywhere, and each shortcut of Windows' own is
//! pressed whole, down and up in one go.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{KBDLLHOOKSTRUCT, LLKHF_EXTENDED};

/// The key that stands in (0: none).
static KEY: AtomicU32 = AtomicU32::new(0);

/// Before the right Alt, a keyboard with AltGr presses a Ctrl nobody touched.
/// This scan code tells it from a real one.
const CTRL_OF_ALTGR: u32 = 0x21D;

/// A key held down says so at least this often (ms), as in `numkeys::Held`.
/// After longer than this it was let go where nobody could see it.
const SAYS_SO_MS: u32 = 2100;

/// What becomes of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    Pass,
    /// It never arrives.
    Swallow,
    /// Nor does this one: it is a shortcut with the Windows key.
    Shortcut,
    /// The key in its place was pressed and let go with nothing in between.
    Alone,
}

/// What the key is to the one that stands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    ItSelf,
    /// Shift, Ctrl, Alt or a real Windows key.
    Modifier,
    Other,
}

/// Whether the key that stands in is down, and what was pressed with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Down {
    down: bool,
    /// Something was pressed with it, so it doesn't open Start.
    used: bool,
    /// When it, or a key pressed with it, last said something.
    at: u32,
    /// The other keys whose going down never arrived: a bit for each.
    kept: [u64; 4],
}

impl Down {
    fn holds(&self, at: u32) -> bool {
        self.down && at.wrapping_sub(self.at) <= SAYS_SO_MS
    }

    /// `held`: Shift, Ctrl or Alt is down as well.
    fn on_key(&mut self, vk: u32, kind: Kind, up: bool, held: bool, at: u32) -> Does {
        let holds = self.holds(at);
        if kind == Kind::ItSelf {
            if !up {
                // Held down, it repeats.
                *self = if holds { Down { at, ..*self } } else { Down { down: true, used: held, at, kept: [0; 4] } };
                return Does::Swallow;
            }
            let was = std::mem::take(&mut self.down);
            return match (was, holds && !self.used) {
                (false, _) => Does::Pass,
                (true, true) => Does::Alone,
                (true, false) => Does::Swallow,
            };
        }
        let (word, bit) = ((vk as usize / 64) % 4, 1u64 << (vk % 64));
        let kept = self.kept[word] & bit != 0;
        if up {
            // Its going down never arrived; nor does this.
            self.kept[word] &= !bit;
            return if kept { Does::Swallow } else { Does::Pass };
        }
        if !holds {
            self.down = false;
            self.kept[word] &= !bit;
            return Does::Pass;
        }
        (self.used, self.at) = (true, at);
        // Shift, Ctrl and Alt are held as they are while the shortcut is pressed.
        if kind == Kind::Modifier {
            return Does::Pass;
        }
        self.kept[word] |= bit;
        // One press opens one Explorer, however long it lasts.
        if kept { Does::Swallow } else { Does::Shortcut }
    }
}

thread_local! {
    /// On the hook's thread only.
    static DOWN: Cell<Down> = const { Cell::new(Down { down: false, used: false, at: 0, kept: [0; 4] }) };
}

fn kind(vk: u32, key: u32) -> Kind {
    const MODIFIERS: [VIRTUAL_KEY; 11] = [VK_SHIFT, VK_LSHIFT, VK_RSHIFT, VK_CONTROL, VK_LCONTROL, VK_RCONTROL, VK_MENU, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN];
    match vk {
        _ if vk == key => Kind::ItSelf,
        _ if MODIFIERS.iter().any(|m| u32::from(m.0) == vk) => Kind::Modifier,
        _ => Kind::Other,
    }
}

/// `key` stands in for the Windows key from now on; `None`: nothing does.
pub fn set(key: Option<VIRTUAL_KEY>) {
    KEY.store(key.map_or(0, |k| u32::from(k.0)), Ordering::Relaxed);
}

/// Whether any key does.
pub fn is_on() -> bool {
    KEY.load(Ordering::Relaxed) != 0
}

/// A key somebody pressed or let go, before anything else looks at it. `held`
/// says whether Shift, Ctrl or Alt is down.
pub fn on_key(k: &KBDLLHOOKSTRUCT, up: bool, held: impl FnOnce() -> bool) -> Does {
    let key = KEY.load(Ordering::Relaxed);
    if key == 0 {
        return Does::Pass;
    }
    if k.scanCode == CTRL_OF_ALTGR && key == u32::from(VK_RMENU.0) {
        return Does::Swallow;
    }
    let kind = kind(k.vkCode, key);
    let held = kind == Kind::ItSelf && !up && held();
    let mut d = DOWN.get();
    let does = d.on_key(k.vkCode, kind, up, held, k.time);
    DOWN.set(d);
    does
}

fn key(vk: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, dwExtraInfo: super::numkeys::OURS, ..Default::default() } } }
}

/// Presses the Windows key, `inside` it whatever is pressed with it. False when
/// Windows didn't take it (some games see to that).
fn press(inside: &[INPUT]) -> bool {
    let win = |up: KEYBD_EVENT_FLAGS| key(VK_LWIN, 0, KEYEVENTF_EXTENDEDKEY | up);
    let mut all = vec![win(KEYBD_EVENT_FLAGS(0))];
    all.extend_from_slice(inside);
    all.push(win(KEYEVENTF_KEYUP));
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) == all.len() as u32 }
}

/// The Windows key by itself: Windows' own Start.
pub fn press_win() {
    press(&[]);
}

/// The Windows key with this key: a shortcut that is Windows' own. False when
/// Windows didn't take it.
pub fn press_with(k: &KBDLLHOOKSTRUCT, alone: bool) -> bool {
    // Windows takes this one only from a real keyboard.
    if alone && k.vkCode == u32::from(b'L') {
        if let Err(e) = unsafe { LockWorkStation() } {
            crate::log::debug(&format!("lock: {e}"));
        }
        return true;
    }
    let far = if k.flags.0 & LLKHF_EXTENDED.0 != 0 { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) };
    let one = |up| key(VIRTUAL_KEY(k.vkCode as u16), k.scanCode as u16, far | up);
    press(&[one(KEYBD_EVENT_FLAGS(0)), one(KEYEVENTF_KEYUP)])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALT: u32 = VK_RMENU.0 as u32;
    const E: u32 = b'E' as u32;
    const SHIFT: u32 = VK_LSHIFT.0 as u32;

    /// Presses (`true`: lets go of) `vk` at that time with the right Alt standing in.
    fn at(d: &mut Down, vk: u32, up: bool, ms: u32) -> Does {
        d.on_key(vk, kind(vk, ALT), up, false, ms)
    }

    #[test]
    fn by_itself_it_opens_start_and_arrives_nowhere() {
        let mut d = Down::default();
        assert_eq!(at(&mut d, ALT, false, 0), Does::Swallow);
        // Held down, it repeats.
        assert_eq!(at(&mut d, ALT, false, 500), Does::Swallow);
        assert_eq!(at(&mut d, ALT, true, 700), Does::Alone);
        assert_eq!(at(&mut d, ALT, true, 800), Does::Pass, "one that was never seen going down");
        // Pressed with Ctrl it is another shortcut.
        d.on_key(ALT, Kind::ItSelf, false, true, 900);
        assert_eq!(at(&mut d, ALT, true, 950), Does::Swallow);
    }

    #[test]
    fn with_a_letter_it_is_one_shortcut_and_no_start() {
        let mut d = Down::default();
        at(&mut d, ALT, false, 0);
        assert_eq!(at(&mut d, E, false, 100), Does::Shortcut);
        assert_eq!(at(&mut d, E, false, 600), Does::Swallow, "held down it opens no second one");
        assert_eq!(at(&mut d, E, true, 700), Does::Swallow);
        assert_eq!(at(&mut d, E, false, 800), Does::Shortcut, "pressed again it does");
        // Let go in the other order.
        assert_eq!(at(&mut d, ALT, true, 850), Does::Swallow);
        assert_eq!(at(&mut d, E, true, 900), Does::Swallow);
        assert_eq!((at(&mut d, E, false, 950), at(&mut d, E, true, 990)), (Does::Pass, Does::Pass), "typed");
    }

    #[test]
    fn shift_and_ctrl_go_with_it_as_they_are() {
        let mut d = Down::default();
        at(&mut d, ALT, false, 0);
        assert_eq!(at(&mut d, SHIFT, false, 50), Does::Pass);
        assert_eq!(at(&mut d, u32::from(b'S'), false, 100), Does::Shortcut);
        assert_eq!(at(&mut d, SHIFT, true, 200), Does::Pass);
        assert_eq!(at(&mut d, ALT, true, 250), Does::Swallow, "it was used");
    }

    #[test]
    fn let_go_where_nobody_sees_it_it_makes_no_shortcuts_of_what_is_typed() {
        // The clock begins anew after 49 days.
        for start in [0, u32::MAX - 1000] {
            let t = |ms: u32| start.wrapping_add(ms);
            let mut d = Down::default();
            at(&mut d, ALT, false, t(0));
            at(&mut d, u32::from(b'1'), false, t(100));
            // Task Manager came to the front and got the letting go of both.
            assert_eq!(at(&mut d, E, false, t(5000)), Does::Pass);
            assert_eq!(at(&mut d, E, true, t(5050)), Does::Pass);
            // The same shortcut again: the 1 counts as pressed anew.
            at(&mut d, ALT, false, t(9000));
            assert_eq!(at(&mut d, u32::from(b'1'), false, t(9100)), Does::Shortcut);
        }
    }

    #[test]
    fn the_other_alt_stays_alt() {
        let left = u32::from(VK_LMENU.0);
        assert_eq!((kind(left, ALT), kind(ALT, ALT), kind(E, ALT)), (Kind::Modifier, Kind::ItSelf, Kind::Other));
        let mut d = Down::default();
        for (vk, up) in [(left, false), (u32::from(b'\t'), false), (u32::from(b'\t'), true), (left, true)] {
            assert_eq!(at(&mut d, vk, up, 10), Does::Pass, "Alt+Tab");
        }
    }
}
