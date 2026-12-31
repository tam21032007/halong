//! Three fingers up on a touchpad for all windows at once. Nobody can take that
//! swipe from Windows, but it can be told to press keys for it: Settings, Touchpad,
//! Advanced gestures, "custom shortcut". The same is done here, by writing what
//! that page writes.
//!
//! Only where the swipe opens Windows' Task View, as it does at first: who has
//! chosen something else for it keeps that, unless the switch in our settings is
//! turned off and on again. What was there is written down before (`touchpad.txt` in the
//! data folder), and comes back when it is switched off, when the program ends and
//! when it is removed. What somebody changes in Windows meanwhile stays as well.
//!
//! Explorer has a copy of these settings in mind and doesn't look at the registry
//! by itself. The page tells it, by an interface that nobody has written down
//! (`explorers`), and so do we; where that isn't there, nothing is changed at all.
//! Found by reading Windows' own files (26H2, build 26300): the names and numbers
//! are in a table of twinui.dll, how a key is packed in touchpadkeyboardaction.cpp.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RegDeleteKeyValueW};
use windows::core::{PCWSTR, w};

use crate::config::Config;
use crate::controls::registry::{read_number, write_number};
use crate::log;
use crate::taskbar::explorer;

const KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad");
/// There, whether this PC has such a touchpad at all.
const THERE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad\Status");

/// The settings in question by their names, and by Explorer's numbers for them.
const SETTINGS: [(PCWSTR, u32); 6] = [
    (w!("ThreeFingerSlideEnabled"), 0x11),
    (w!("ThreeFingerLeft"), 0x14),
    (w!("ThreeFingerUp"), 0x16),
    (w!("ThreeFingerUpKeyParams"), 0x17),
    (w!("ThreeFingerRight"), 0x18),
    (w!("ThreeFingerDown"), 0x1A),
];
/// Their places in `Values`.
const ALL: usize = 0;
const LEFT: usize = 1;
const UP: usize = 2;
const UP_KEYS: usize = 3;
const RIGHT: usize = 4;
const DOWN: usize = 5;

/// One that isn't written is as it is at first.
type Values = [Option<u32>; SETTINGS.len()];

/// For all three fingers: each way as it is set by itself. For one way: keys.
const OWN: u32 = 0xFFFF;
const TASK_VIEW: u32 = 2;

/// What the four ways do now: left, up, right, down. `None`: a kind of setting
/// this doesn't know.
fn ways(v: &Values) -> Option<[u32; 4]> {
    Some(match v[ALL].unwrap_or(1) {
        0 => [0; 4],
        // Apps, desktops, music and its volume.
        1 => [1, TASK_VIEW, 1, 3],
        2 => [4, TASK_VIEW, 4, 3],
        3 => [15, 16, 14, 17],
        OWN => [v[LEFT].unwrap_or(1), v[UP].unwrap_or(TASK_VIEW), v[RIGHT].unwrap_or(1), v[DOWN].unwrap_or(3)],
        _ => return None,
    })
}

/// The settings with which three fingers up press these keys, and the other ways do
/// what they did. `None` where that swipe is somebody's own choice, unless `even_so`.
fn taken(was: &Values, keys: u32, even_so: bool) -> Option<Values> {
    let [left, up, right, down] = ways(was)?;
    let mut v = [None; SETTINGS.len()];
    (v[ALL], v[LEFT], v[UP], v[UP_KEYS], v[RIGHT], v[DOWN]) = (Some(OWN), Some(left), Some(OWN), Some(keys), Some(right), Some(down));
    (up == TASK_VIEW || even_so).then_some(v)
}

/// Whether three fingers up press these keys.
fn presses(v: &Values, keys: u32) -> bool {
    (v[ALL], v[UP], v[UP_KEYS]) == (Some(OWN), Some(OWN), Some(keys))
}

/// Keys as Windows packs them: which one, and what is held with it.
fn packed(mods: u32, vk: u16) -> u32 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN};
    let held = [(MOD_CONTROL, 1), (MOD_SHIFT, 2), (MOD_WIN, 4), (MOD_ALT, 0x10)];
    let held: u32 = held.into_iter().filter(|(m, _)| mods & m.0 != 0).map(|(_, n)| n).sum();
    u32::from(vk) << 16 | held
}

/// What is written down as long as the swipe is ours.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Note {
    keys: u32,
    was: Values,
    /// Somebody has changed it in Windows since: it is left alone until our own
    /// switch is used.
    left: bool,
}

/// What is wanted of the swipe.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Want {
    /// It presses these keys. `even_so`: whatever it does now.
    Keys { keys: u32, even_so: bool },
    Nothing,
    /// The program ends, and will want the same again.
    End,
}

/// What has to be done: the note from now on, and what is written into the
/// settings, if anything.
fn next(now: &Values, note: Option<&Note>, want: Want) -> (Option<Note>, Option<Values>) {
    let ours = note.filter(|n| !n.left && presses(now, n.keys));
    match (want, note, ours) {
        (Want::Keys { keys, even_so }, None, _) => match taken(now, keys, even_so) {
            Some(v) => (Some(Note { keys, was: *now, left: false }), Some(v)),
            None => (None, None),
        },
        (Want::Keys { keys, .. }, _, Some(n)) if n.keys == keys => (Some(n.clone()), None),
        (Want::Keys { keys, .. }, _, Some(n)) => {
            let mut v = *now;
            v[UP_KEYS] = Some(keys);
            (Some(Note { keys, ..n.clone() }), Some(v))
        }
        (Want::Keys { .. } | Want::End, Some(n), None) => (Some(Note { left: true, ..n.clone() }), None),
        (_, _, Some(n)) => (None, Some(n.was)),
        (Want::Nothing, _, None) | (Want::End, None, _) => (None, None),
    }
}

/// Windows' settings, or those of a test.
trait Touchpad {
    fn read(&self) -> Values;
    /// Explorer knows of it once this returns.
    fn write(&self, v: &Values) -> Result<(), String>;
}

/// Does what is wanted. The note comes before the change and goes after it.
fn settle(pad: &impl Touchpad, file: &Path, want: Want) -> Result<(), String> {
    let note: Option<Note> = std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok());
    let was = pad.read();
    let (then, write) = next(&was, note.as_ref(), want);
    if let Some(n) = then.as_ref().filter(|n| Some(*n) != note.as_ref()) {
        crate::kept::save_through(file, n).map_err(|e| e.to_string())?;
    }
    if let Some(v) = write
        && let Err(e) = pad.write(&v)
    {
        // Half of it would be a swipe that does nothing.
        let _ = pad.write(&was);
        if note.is_none() {
            let _ = std::fs::remove_file(file);
        }
        return Err(e);
    }
    if then.is_none() && note.is_some() {
        let _ = std::fs::remove_file(file);
    }
    Ok(())
}

struct Windows;

impl Touchpad for Windows {
    fn read(&self) -> Values {
        SETTINGS.map(|(name, _)| read_number(KEY, name))
    }

    fn write(&self, v: &Values) -> Result<(), String> {
        for ((name, _), v) in SETTINGS.iter().zip(v) {
            match v {
                Some(n) => write_number(KEY, *name, *n)?,
                None => {
                    // It may not be there.
                    let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, KEY, *name) };
                }
            }
        }
        explorers::told(v).map_err(|e| format!("Explorer: {e}"))
    }
}

/// Explorer's copy of the settings.
mod explorers {
    use windows::Win32::Foundation::{E_FAIL, RPC_E_CHANGED_MODE};
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider};
    use windows::core::{Error, GUID, HRESULT, IUnknown, Result, interface};

    use super::{SETTINGS, Values};

    const IMMERSIVE_SHELL: GUID = GUID::from_u128(0xc2f03a33_21f5_47fa_b4bb_156362a2f239);
    const SETTINGS_CACHE: GUID = GUID::from_u128(0x53660488_8855_460b_a9ab_5cfc6b5012ca);

    #[interface("4214f6fa-eb36-4e2f-9ca2-23fdc1832df7")]
    unsafe trait ISettingsCache: IUnknown {
        fn read_again(&self, setting: u32) -> HRESULT;
        fn not_used(&self) -> HRESULT;
        fn number(&self, setting: u32, value: *mut u32) -> HRESULT;
    }

    struct ComInit(bool);

    impl Drop for ComInit {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Runs `f` with it.
    fn with<R>(f: impl FnOnce(&ISettingsCache) -> Result<R>) -> Result<R> {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _com = ComInit(hr.is_ok());
        if hr.is_err() && hr != RPC_E_CHANGED_MODE {
            return Err(hr.into());
        }
        let shell: IServiceProvider = unsafe { CoCreateInstance(&IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)? };
        f(&unsafe { shell.QueryService(&SETTINGS_CACHE)? })
    }

    fn number(c: &ISettingsCache, setting: u32) -> Result<u32> {
        let mut v = 0;
        // SAFETY: the number outlives the call.
        unsafe { c.number(setting, &mut v) }.ok()?;
        Ok(v)
    }

    /// Has it read the settings again, and looks whether it has taken what is
    /// written in them.
    pub fn told(written: &Values) -> Result<()> {
        with(|c| {
            for ((_, setting), v) in SETTINGS.iter().zip(written) {
                unsafe { c.read_again(*setting) }.ok()?;
                if v.is_some_and(|v| number(c, *setting) != Ok(v)) {
                    return Err(Error::new(E_FAIL, "it has kept another value"));
                }
            }
            Ok(())
        })
    }

    /// What it has in mind.
    #[cfg(test)]
    pub fn values() -> Result<[u32; SETTINGS.len()]> {
        with(|c| {
            let mut all = [0; SETTINGS.len()];
            for ((_, setting), v) in SETTINGS.iter().zip(&mut all) {
                *v = number(c, *setting)?;
            }
            Ok(all)
        })
    }
}

/// Whether this Windows can press keys for a swipe, and there is something to swipe
/// on. Older builds would take the number for it for none, and do nothing any more.
fn is_possible() -> bool {
    let name: Vec<u8> = "ThreeFingerUpKeyParams".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let knows = || crate::controls::system::system32("twinui.dll").and_then(|f| std::fs::read(f).ok()).is_some_and(|b| b.windows(name.len()).step_by(2).any(|w| w == name));
    crate::winver::is_11() && !crate::store::STORE && read_number(THERE, w!("Enabled")).is_some() && knows()
}

fn file() -> PathBuf {
    crate::config::data_dir().join("touchpad.txt")
}

/// False when it has to be tried again.
fn settle_here(want: Want) -> bool {
    // Nothing of ours, and nothing to be ours: the usual case on a PC without one.
    if !file().exists() && (!matches!(want, Want::Keys { .. }) || !is_possible()) {
        return true;
    }
    settle(&Windows, &file(), want).inspect_err(|e| log::debug(&format!("three fingers up: {e}"))).is_ok()
}

/// What was asked for last.
static WANTED: Mutex<Option<Want>> = Mutex::new(None);

fn wanted() -> std::sync::MutexGuard<'static, Option<Want>> {
    WANTED.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the settings ask for. `before`: what they did a moment ago; somebody who
/// has just switched it on means it, whatever the swipe does now.
fn want(keys: Option<u32>, before: Option<Want>) -> Want {
    match (keys, before) {
        (None, _) => Want::Nothing,
        (Some(keys), Some(w @ Want::Keys { keys: k, .. })) if k == keys => w,
        (Some(keys), before) => Want::Keys { keys, even_so: before == Some(Want::Nothing) },
    }
}

/// Makes the swipe as the settings say. Not on the thread that asks: Explorer may
/// take its time.
pub fn sync(cfg: &Config) {
    if crate::trial::on() {
        return;
    }
    let keys = cfg.general.all_windows_key.parts().filter(|_| cfg.general.three_fingers);
    let mut last = wanted();
    let want = want(keys.map(|(mods, vk)| packed(mods, vk)), *last);
    if last.replace(want) != Some(want) {
        explorer::ask(move || {
            if !settle_here(want) {
                // Explorer may only just be starting: asked again once it is there
                // (`App::sync_switcher`).
                wanted().take_if(|w| *w == want);
            }
        });
    }
}

/// The program ends: the swipe is Windows' again. `explorer::finish` waits for it.
pub fn give_back() {
    if !crate::trial::on() {
        explorer::ask(|| {
            settle_here(Want::End);
        });
    }
}

/// Windows signs out. If the program starts with it again the swipe stays ours, and
/// is there from the first moment on.
pub fn sign_out() {
    if !crate::trial::on() && !crate::autostart::on() {
        let _ = explorer::asked(|| settle_here(Want::End));
    }
}

/// For those who come after the program: the guard after a crash.
pub fn give_back_now() {
    settle_here(Want::End);
}

/// The same for the copy with its data in this folder, which is removed.
pub fn give_back_for(data: &Path) {
    let file = data.join("touchpad.txt");
    if file.exists()
        && let Err(e) = settle(&Windows, &file, Want::Nothing)
    {
        log::debug(&format!("three fingers up: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const CTRL_ALT_W: u32 = 0x0057_0011;
    const FIRST: Values = [None; 6];

    fn keys(keys: u32) -> Want {
        Want::Keys { keys, even_so: false }
    }

    #[test]
    fn keys_are_packed_as_windows_does_it() {
        use crate::window::hotkeys::Hotkey;
        let of = |s: &str| Hotkey::parse(s).unwrap().parts().map(|(m, k)| packed(m, k));
        assert_eq!(of("ctrl+alt+w"), Some(CTRL_ALT_W));
        assert_eq!((of("ctrl+shift+alt+w"), of("win+f12"), of("off")), (Some(0x0057_0013), Some(0x007B_0004), None));
    }

    #[test]
    fn the_other_three_ways_do_what_they_did() {
        let v = |all: u32| [Some(all), None, None, None, None, None];
        let ways_after = |was: &Values, even_so| taken(was, CTRL_ALT_W, even_so).map(|v| (v[LEFT], v[RIGHT], v[DOWN]));
        assert_eq!(taken(&FIRST, CTRL_ALT_W, false), Some([Some(OWN), Some(1), Some(OWN), Some(CTRL_ALT_W), Some(1), Some(3)]));
        assert_eq!(ways_after(&v(2), false), Some((Some(4), Some(4), Some(3))), "desktops");
        // Each way chosen by hand, but up is still what it was at first.
        assert_eq!(ways_after(&[Some(OWN), Some(9), None, None, Some(10), Some(0)], false), Some((Some(9), Some(10), Some(0))));
    }

    #[test]
    fn a_swipe_somebody_has_chosen_is_theirs_unless_ours_was_switched_on_by_hand() {
        let nothing = [Some(0), None, None, None, None, None];
        let music = [Some(3), None, None, None, None, None];
        let own_keys = [Some(OWN), None, Some(OWN), Some(0x0044_0004), None, None];
        for v in [nothing, music, own_keys] {
            assert_eq!(taken(&v, CTRL_ALT_W, false), None, "{v:?}");
            assert!(taken(&v, CTRL_ALT_W, true).is_some_and(|t| presses(&t, CTRL_ALT_W)), "{v:?}");
        }
        assert_eq!(taken(&music, CTRL_ALT_W, true).map(|v| (v[LEFT], v[RIGHT], v[DOWN])), Some((Some(15), Some(14), Some(17))));
        assert_eq!(taken(&[Some(7), None, None, None, None, None], CTRL_ALT_W, true), None, "what a newer Windows means by that isn't known");
    }

    /// A touchpad that is none.
    struct Pad {
        v: RefCell<Values>,
        /// So many more times it can be written.
        works: Cell<u32>,
    }

    impl Pad {
        fn new(v: Values) -> Pad {
            Pad { v: RefCell::new(v), works: Cell::new(u32::MAX) }
        }
    }

    impl Touchpad for Pad {
        fn read(&self) -> Values {
            *self.v.borrow()
        }

        fn write(&self, v: &Values) -> Result<(), String> {
            *self.v.borrow_mut() = *v;
            let left = self.works.get();
            self.works.set(left.saturating_sub(1));
            if left == 0 { Err("no".into()) } else { Ok(()) }
        }
    }

    #[test]
    fn it_is_taken_once_and_given_back_exactly_as_it_was() {
        let file = crate::kept::test_file("touchpad");
        for was in [FIRST, [Some(2), Some(5), None, Some(7), None, None], [Some(OWN), None, Some(TASK_VIEW), None, Some(6), None]] {
            let pad = Pad::new(was);
            settle(&pad, &file, keys(CTRL_ALT_W)).unwrap();
            assert!(presses(&pad.read(), CTRL_ALT_W) && file.exists());
            // Again, as with every start after a crash: what was there first is still known.
            settle(&pad, &file, keys(CTRL_ALT_W)).unwrap();
            settle(&pad, &file, keys(0x0057_0013)).unwrap();
            assert!(presses(&pad.read(), 0x0057_0013), "other keys");
            let end = if was == FIRST { Want::End } else { Want::Nothing };
            settle(&pad, &file, end).unwrap();
            assert_eq!((pad.read(), file.exists()), (was, false));
            settle(&pad, &file, end).unwrap();
            assert_eq!(pad.read(), was);
        }
    }

    #[test]
    fn what_is_changed_in_windows_meanwhile_stays_until_our_switch_is_used() {
        let file = crate::kept::test_file("touchpad-left");
        let pad = Pad::new(FIRST);
        settle(&pad, &file, keys(CTRL_ALT_W)).unwrap();
        let theirs = [Some(3), Some(1), Some(OWN), Some(CTRL_ALT_W), Some(1), Some(3)];
        *pad.v.borrow_mut() = theirs;
        for want in [Want::End, keys(CTRL_ALT_W), Want::End, keys(CTRL_ALT_W)] {
            settle(&pad, &file, want).unwrap();
            assert_eq!(pad.read(), theirs, "{want:?}");
        }
        // Even if they choose what it was at first.
        *pad.v.borrow_mut() = FIRST;
        settle(&pad, &file, keys(CTRL_ALT_W)).unwrap();
        assert_eq!(pad.read(), FIRST);
        // Off and on again in our settings.
        settle(&pad, &file, Want::Nothing).unwrap();
        assert!(!file.exists() && pad.read() == FIRST);
        settle(&pad, &file, Want::Keys { keys: CTRL_ALT_W, even_so: true }).unwrap();
        assert!(presses(&pad.read(), CTRL_ALT_W));
        settle(&pad, &file, Want::Nothing).unwrap();
    }

    #[test]
    fn only_who_switches_it_on_by_hand_means_it_whatever_the_swipe_does() {
        let start = want(Some(5), None);
        assert_eq!(start, keys(5), "as the program starts");
        assert_eq!(want(Some(5), Some(start)), start, "other settings changed");
        assert_eq!(want(Some(6), Some(start)), keys(6));
        let off = want(None, Some(start));
        assert_eq!(off, Want::Nothing);
        let on = want(Some(5), Some(off));
        assert_eq!(on, Want::Keys { keys: 5, even_so: true });
        assert_eq!(want(Some(5), Some(on)), on);
    }

    #[test]
    fn where_explorer_cant_be_told_nothing_is_changed() {
        let file = crate::kept::test_file("touchpad-deaf");
        let pad = Pad::new(FIRST);
        pad.works.set(0);
        assert!(settle(&pad, &file, keys(CTRL_ALT_W)).is_err());
        assert_eq!((pad.read(), file.exists()), (FIRST, false));
    }

    #[test]
    fn a_choice_of_somebodys_own_leaves_no_note() {
        let file = crate::kept::test_file("touchpad-own");
        let music = [Some(3), None, None, None, None, None];
        let pad = Pad::new(music);
        settle(&pad, &file, keys(CTRL_ALT_W)).unwrap();
        assert_eq!((pad.read(), file.exists()), (music, false));
    }

    /// Takes the swipe on this PC for a moment and gives it back: Explorer has to
    /// know each time. Started from a program that comes as a package, that has a
    /// registry of its own and this test says nothing.
    /// Run: cargo test live_the_swipe -- --ignored --nocapture
    #[test]
    #[ignore = "changes a touchpad setting of this PC for a moment"]
    fn live_the_swipe_is_taken_and_given_back() {
        assert!(is_possible(), "no touchpad here, or an older Windows");
        let file = crate::kept::test_file("touchpad-live");
        let (was, mind) = (Windows.read(), explorers::values().unwrap());
        println!("written before: {was:x?}, Explorer: {mind:x?}");
        settle(&Windows, &file, Want::Keys { keys: CTRL_ALT_W, even_so: true }).unwrap();
        println!("taken: {:x?}, Explorer: {:x?}", Windows.read(), explorers::values().unwrap());
        assert!(presses(&explorers::values().unwrap().map(Some), CTRL_ALT_W));
        settle(&Windows, &file, Want::Nothing).unwrap();
        println!("given back: {:x?}, Explorer: {:x?}", Windows.read(), explorers::values().unwrap());
        assert_eq!((Windows.read(), explorers::values().unwrap()), (was, mind));
    }
}
