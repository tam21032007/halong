//! The icons on the dock, by app and size.
//!
//! What the shell draws is read by the helper (`icon_helper`): the first icon it
//! reads in a process costs that nearly 4 MB for good, and each holds up whoever
//! asks for it, which was the thread that moves the dock. So the buttons take their
//! icons in two steps: `gather` says whether they are there, and what isn't is asked
//! for with `ask`, or read at once for a dock that has none yet (`read_now`). Menus
//! and lists, which want theirs at sizes of their own, still read them here (`get`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use super::icon_helper::{hurry, icon_pixels_aside};
use super::icons::{self, Pixels, file_icon, file_of, picture_icon, picture_of, retry_due, shell_icon, shortcut_icon_gone, shortcut_target, window_icon, window_of, zoom_pixels, zoom_source};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;

/// Reading a whole dock's icons takes at most about this long; the rest comes later.
const PATIENCE: Duration = Duration::from_secs(2);

/// What the helper is asked for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Ask {
    source: String,
    px: i32,
    /// Only to compare a window's own icon with (`icons::note_program`).
    program: bool,
}

/// What it read; `None`: there is no such icon.
pub type Read = Vec<(Ask, Option<Pixels>)>;

/// An icon is being read: it can't be said yet whether there is one.
#[derive(Debug)]
struct Coming;

/// An icon, and what it was made from; a failed lookup is remembered too.
struct Kept {
    /// All that was offered, the best first.
    sources: Vec<String>,
    /// Which of them it is from.
    by: Option<usize>,
    icon: Option<ID2D1Bitmap1>,
}

impl Kept {
    /// Whether these sources give the same icon: nothing better than the one it is
    /// from is another now. So nothing is read when a pinned app starts.
    fn serves(&self, sources: &[String]) -> bool {
        self.sources == sources || self.by.is_some_and(|i| sources.get(..=i).is_some_and(|s| s == &self.sources[..=i]))
    }
}

/// Icons by app (group key) and size.
#[derive(Default)]
pub struct IconCache {
    map: HashMap<(String, i32), Kept>,
    /// Apps whose window had no icon yet: when it was last asked, and how
    /// often before.
    waiting: HashMap<(String, i32), (Instant, u32)>,
    /// What the helper has read and nobody has made a picture of yet.
    read: HashMap<Ask, Option<Pixels>>,
    /// On their way, and still to be asked for.
    asked: HashSet<Ask>,
    wanted: Vec<Ask>,
    /// The sizes a dock has had its icons in.
    sizes: HashSet<i32>,
}

/// The sizes a button has its icon in (px).
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub px: i32,
    /// For when it grows.
    pub large: Option<i32>,
    /// Only the large one is ever drawn: on islands.
    pub only_large: bool,
}

/// The two pictures of a button: at its size, and with more pixels.
pub type Two = (Option<ID2D1Bitmap1>, Option<ID2D1Bitmap1>);

fn zoom_key(key: &str) -> String {
    format!("zoom:{key}")
}

/// Whether the shell draws this one: the others come from windows and files, and
/// take no time.
fn is_shells(source: &str) -> bool {
    window_of(source).is_none() && file_of(source).is_none() && picture_of(source).is_none()
}

impl IconCache {
    /// The icon for `key`, from the first of `sources` that has one, read here and
    /// now if need be.
    pub fn get(&mut self, dev: &RenderDevice, key: &str, sources: &[String], px: i32) -> Option<ID2D1Bitmap1> {
        self.find(dev, key, sources, px, false).unwrap_or(None)
    }

    /// The icon for `key` at `large` px, for the dock's zoom: the drawing it
    /// has at `small` px (see `zoom_pixels`).
    pub fn get_zoom(&mut self, dev: &RenderDevice, key: &str, sources: &[String], small: i32, large: i32) -> Option<ID2D1Bitmap1> {
        self.find_zoom(dev, key, sources, small, large, false).unwrap_or(None)
    }

    /// Whether the icons of an app's button are there. If not, what is missing is
    /// noted (`ask`, `read_now`).
    pub fn gather(&mut self, dev: &RenderDevice, key: &str, sources: &[String], how: Sizes) -> bool {
        let mut is_there = true;
        if let Some(large) = how.large {
            is_there = self.find_zoom(dev, key, sources, how.px, large, true).is_ok();
            // The small one would only say how large it is, and what the shell draws is
            // as large as it was asked for.
            if how.only_large && (!is_there || self.map.contains_key(&(zoom_key(key), large))) {
                return is_there;
            }
        }
        // Both are asked for at once.
        self.find(dev, key, sources, how.px, true).is_ok() && is_there
    }

    /// What was last gathered for `key`; `None` when that never was.
    pub fn kept(&self, key: &str, how: Sizes) -> Option<Two> {
        let at = |key: String, px: i32| self.map.get(&(key, px));
        let small = at(key.into(), how.px);
        let large = how.large.and_then(|px| at(zoom_key(key), px).or_else(|| at(key.into(), px)));
        let icon = |k: Option<&Kept>| k.and_then(|k| k.icon.clone());
        (small.is_some() || large.is_some()).then(|| (icon(small), icon(large)))
    }

    /// The first time a dock has icons of this size (also after `clear`).
    pub fn is_new_size(&mut self, px: i32) -> bool {
        self.sizes.insert(px)
    }

    /// `exe`'s own icon is to be compared with a window's.
    pub fn want_program(&mut self, exe: String) {
        self.want(Ask { source: exe, px: icons::COMPARE_PX, program: true });
    }

    fn want(&mut self, ask: Ask) {
        if !self.asked.contains(&ask) && !self.wanted.contains(&ask) {
            self.wanted.push(ask);
        }
    }

    /// Reads what is missing on this thread. False when there was nothing to read,
    /// or it has taken too long `since` then: `ask` sees to the rest.
    pub fn read_now(&mut self, since: Instant) -> bool {
        let mut any = false;
        let _soon = (!self.wanted.is_empty()).then(hurry);
        while since.elapsed() < PATIENCE
            && let Some(ask) = self.wanted.pop()
        {
            let icon = icon_pixels_aside(&ask.source, ask.px);
            self.take_in(&[(ask, icon)]);
            any = true;
        }
        any
    }

    /// Has what is missing read in the background: `AppEvent::DockIcons`.
    pub fn ask(&mut self, tx: &EventSender) {
        if self.wanted.is_empty() {
            return;
        }
        let asks = std::mem::take(&mut self.wanted);
        self.asked.extend(asks.iter().cloned());
        let (theirs, to) = (asks.clone(), tx.clone());
        let spawned = std::thread::Builder::new().name("dock-icons".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let _soon = hurry();
            let read: Read = theirs.into_iter().map(|a| (a.clone(), icon_pixels_aside(&a.source, a.px))).collect();
            to.send(AppEvent::DockIcons(Arc::new(read)));
        });
        if let Err(e) = spawned {
            log::debug(&format!("taskbar: icons can't be read: {e}"));
            // Buttons without icons are better than none.
            self.take_in(&asks.into_iter().map(|a| (a, None)).collect::<Read>());
        }
    }

    /// The helper has read these.
    pub fn take_in(&mut self, read: &[(Ask, Option<Pixels>)]) {
        for (ask, icon) in read {
            self.asked.remove(ask);
            if ask.program {
                icons::note_program(&ask.source, icon.as_ref().map(|(_, _, px)| px.clone()).unwrap_or_default());
            } else {
                self.read.insert(ask.clone(), icon.clone());
            }
        }
    }

    fn find(&mut self, dev: &RenderDevice, key: &str, sources: &[String], px: i32, aside: bool) -> Result<Option<ID2D1Bitmap1>, Coming> {
        let k = (key.to_string(), px);
        if let Some(kept) = self.map.get_mut(&k).filter(|kept| kept.serves(sources)) {
            if !self.waiting.get(&k).is_some_and(|&(at, tries)| retry_due(tries, at.elapsed())) {
                if kept.sources != sources {
                    kept.sources = sources.to_vec();
                }
                return Ok(kept.icon.clone());
            }
            // Asked again: that there was none counts no longer.
            self.read.retain(|ask, icon| icon.is_some() || !sources.contains(&ask.source));
        }
        let mut no_window_icon = false;
        let mut found = None;
        for (i, s) in sources.iter().enumerate().filter(|(_, s)| !s.is_empty()) {
            let icon = match (window_of(s), picture_of(s), file_of(s)) {
                (Some(h), ..) => {
                    let icon = window_icon(dev, h, px).ok();
                    no_window_icon = icon.is_none();
                    icon
                }
                (_, Some(path), _) => picture_icon(dev, path, px).ok(),
                (.., Some((index, path))) => file_icon(dev, path, index, px).ok(),
                _ => self.from_shell(dev, s, px, aside)?,
            };
            if icon.is_some() {
                found = Some((Some(i), icon));
                break;
            }
        }
        // A pinned shortcut whose icon file is gone, with no window to lend
        // its icon: the program it opens, rather than an empty button (#313).
        if found.is_none()
            && let Some(target) = sources.iter().filter(|s| shortcut_icon_gone(s)).find_map(|s| shortcut_target(s))
        {
            found = Some((None, self.from_shell(dev, &target, px, aside)?));
        }
        let (by, icon) = found.unwrap_or_default();
        // No icon from anywhere (its file can come back, #313) is asked
        // again too, as a window's missing one is.
        if no_window_icon || icon.is_none() {
            let tries = self.waiting.get(&k).map_or(0, |&(_, t)| t + 1);
            self.waiting.insert(k.clone(), (Instant::now(), tries));
        } else {
            self.waiting.remove(&k);
        }
        self.map.insert(k, Kept { sources: sources.to_vec(), by, icon: icon.clone() });
        Ok(icon)
    }

    fn find_zoom(&mut self, dev: &RenderDevice, key: &str, sources: &[String], small: i32, large: i32, aside: bool) -> Result<Option<ID2D1Bitmap1>, Coming> {
        let k = (zoom_key(key), large);
        if let Some(kept) = self.map.get_mut(&k).filter(|kept| kept.serves(sources)) {
            if kept.sources != sources {
                kept.sources = sources.to_vec();
            }
            return Ok(kept.icon.clone());
        }
        // Only the shell's icons come in sizes of their own; a window's
        // icon, the other kinds, are what `find` gives.
        let icon = match sources.iter().enumerate().find(|(_, s)| !s.is_empty()) {
            None => return Ok(None),
            Some((_, first)) if !is_shells(first) => None,
            Some((i, first)) => {
                let icon = if aside {
                    self.from_shell(dev, &zoom_source(first, small), large, true)?
                } else {
                    zoom_pixels(first, small, large).and_then(|(w, h, px)| upload_pbgra(dev, w, h, &px)).ok()
                };
                icon.map(|icon| (i, icon))
            }
        };
        let Some((by, icon)) = icon else {
            // One of another drawing from before is no longer right.
            self.map.remove(&k);
            return self.find(dev, key, sources, large, aside);
        };
        self.map.insert(k, Kept { sources: sources.to_vec(), by: Some(by), icon: Some(icon.clone()) });
        Ok(Some(icon))
    }

    fn from_shell(&mut self, dev: &RenderDevice, source: &str, px: i32, aside: bool) -> Result<Option<ID2D1Bitmap1>, Coming> {
        if !aside {
            return Ok(shell_icon(dev, source, px).ok());
        }
        let ask = Ask { source: source.into(), px, program: false };
        match self.read.get(&ask) {
            Some(None) => Ok(None),
            Some(Some((w, h, pixels))) => {
                let icon = upload_pbgra(dev, *w, *h, pixels).ok();
                // The picture has them now.
                self.read.remove(&ask);
                Ok(icon)
            }
            None => {
                self.want(ask);
                Err(Coming)
            }
        }
    }

    /// Forgets every icon (the device or the pins changed).
    pub fn clear(&mut self) {
        self.map.clear();
        self.waiting.clear();
        self.read.clear();
        self.sizes.clear();
    }
}

/// Starts the helper before the dock needs it: it takes a moment to begin, and this
/// program's own start goes on meanwhile. Once is enough.
pub fn get_ready() {
    static BEGUN: AtomicBool = AtomicBool::new(false);
    // A test starts none.
    if cfg!(test) || BEGUN.swap(true, Ordering::Relaxed) {
        return;
    }
    let explorer = std::env::var("SystemRoot").map(|w| format!(r"{w}\explorer.exe"));
    let _ = std::thread::Builder::new().name("dock-icons".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let _soon = hurry();
        if let Ok(e) = explorer {
            icon_pixels_aside(&e, icons::COMPARE_PX);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_app_that_starts_keeps_its_pins_icon_and_a_better_source_is_read() {
        let kept = |sources: &[&str], by| Kept { sources: texts(sources), by, icon: None };
        let pin = kept(&["a.lnk"], Some(0));
        assert!(pin.serves(&texts(&["a.lnk", r"C:\a.exe"])), "its window's come after it");
        assert!(!pin.serves(&texts(&["window:7", "a.lnk"])) && !pin.serves(&[]));
        // The first had none: that is still so, whatever stands behind the second.
        let second = kept(&["gone.lnk", r"C:\a.exe", "window:7"], Some(1));
        assert!(second.serves(&texts(&["gone.lnk", r"C:\a.exe"])));
        assert!(!second.serves(&texts(&["there.lnk", r"C:\a.exe"])) && !second.serves(&texts(&["gone.lnk"])));
        // None at all is only so for the very same.
        let none = kept(&["a"], None);
        assert!(none.serves(&texts(&["a"])) && !none.serves(&texts(&["a", "b"])));
    }

    #[test]
    fn what_the_shell_draws_is_told_from_what_windows_and_files_have() {
        assert!(is_shells(r"C:\a.exe") && is_shells(r"shell:AppsFolder\x!App") && is_shells("steam://rungameid/1"));
        assert!(!is_shells(&icons::window_source(7)) && !is_shells(&icons::file_icon_source(r"C:\a.dll", 2)) && !is_shells(&icons::picture_source(r"C:\a.png")));
    }

    #[test]
    fn a_button_waits_until_all_its_icons_are_read_and_asks_for_each_once() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut c = IconCache::default();
        let sources = texts(&[r"C:\none.exe", r"C:\app.exe"]);
        let how = Sizes { px: 24, large: Some(48), only_large: false };
        let gather = |c: &mut IconCache| c.gather(&dev, "app", &sources, how);
        assert!(!gather(&mut c) && c.kept("app", how).is_none());
        assert_eq!(c.wanted.iter().map(|a| (a.source.as_str(), a.px)).collect::<Vec<_>>(), [(r"zoom:24|C:\none.exe", 48), (r"C:\none.exe", 24)]);
        // Asked for: not once more while they are on their way.
        c.asked = c.wanted.drain(..).collect();
        assert!(!gather(&mut c) && c.wanted.is_empty());
        // The first source has none, so the second is asked, at both sizes.
        let read_all = |c: &mut IconCache| {
            let asks: Vec<Ask> = c.wanted.drain(..).chain(c.asked.iter().cloned().collect::<Vec<_>>()).collect();
            let icon = |a: &Ask| a.source.ends_with("app.exe").then(|| (a.px as u32, a.px as u32, vec![200u8; (a.px * a.px * 4) as usize]));
            c.take_in(&asks.into_iter().map(|a| (a.clone(), icon(&a))).collect::<Read>());
        };
        read_all(&mut c);
        assert!(!gather(&mut c) && c.asked.is_empty());
        for _ in 0..4 {
            read_all(&mut c);
            gather(&mut c);
        }
        let (small, large) = c.kept("app", how).expect("both are there");
        let size = |b: Option<ID2D1Bitmap1>| unsafe { b.unwrap().GetPixelSize() }.width;
        assert_eq!((size(small), size(large)), (24, 48));
        assert!(gather(&mut c) && c.wanted.is_empty());
        assert!(!c.read.values().any(Option::is_some), "their pixels go once they are pictures");
        // Other sources of the same app: the old icon stays until the new one is read.
        assert!(!c.gather(&dev, "app", &texts(&[r"C:\new.exe"]), how));
        assert!(c.kept("app", how).is_some());
        c.clear();
        assert!(c.kept("app", how).is_none() && c.is_new_size(24) && !c.is_new_size(24));
    }

    #[test]
    fn on_islands_only_the_large_icon_is_read_unless_it_is_a_windows() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut c = IconCache::default();
        let how = Sizes { px: 24, large: Some(48), only_large: true };
        let sources = texts(&[r"C:\app.exe"]);
        assert!(!c.gather(&dev, "app", &sources, how));
        assert_eq!(c.wanted.iter().map(|a| a.px).collect::<Vec<_>>(), [48]);
        let read: Read = c.wanted.drain(..).map(|a| (a, Some((48, 48, vec![9u8; 48 * 48 * 4])))).collect();
        c.take_in(&read);
        assert!(c.gather(&dev, "app", &sources, how) && c.wanted.is_empty());
        assert!(matches!(c.kept("app", how), Some((None, Some(_)))));
        // A window's own comes in one size, whichever that is: there is no such
        // window, so it is asked for the usual way and remembered as none.
        assert!(c.gather(&dev, "other", &texts(&[&icons::window_source(1)]), how) && c.wanted.is_empty());
        assert!(matches!(c.kept("other", how), Some((None, None))));
    }
}
