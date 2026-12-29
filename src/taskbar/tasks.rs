//! Which windows get a taskbar button, and how they group (pure).
//!
//! The rules are Alt+Tab's (and Windows' own taskbar's): a visible window
//! that is not cloaked (another virtual desktop, a suspended app) and is
//! either flagged as an app window or is an unowned, activatable,
//! non-tool window. Windows group by app: their AppUserModelID, else
//! their program; a window that matches a pin joins that pin's group.

use std::time::{Duration, Instant};

use crate::config::Several;

/// How long an app keeps its place on the dock after its last window goes:
/// a window hidden for a moment comes back where it was.
pub const KEEP_PLACE: Duration = Duration::from_secs(5);

/// Classes that never get a button: Windows' shell and our own windows.
pub const IGNORED_CLASSES: [&str; 12] = [
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    // Start, Search and Windows' other panels (Store apps' windows are
    // ApplicationFrameWindow).
    "Windows.UI.Core.CoreWindow",
    "PixelPerchBar",
    "PixelPerchFlyout",
    "PixelPerchTip",
    "PixelPerchPeek",
    "PixelPerchCarry",
    "PixelPerchMark",
    "PixelPerchOverlay",
];

/// What the taskbar rules need to know about a window.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WinFacts {
    pub visible: bool,
    pub cloaked: bool,
    pub owned: bool,
    pub tool: bool,
    pub app_window: bool,
    pub no_activate: bool,
    /// The window asked to be left off taskbars (`ITaskList_Deleted`).
    pub deleted: bool,
    pub class: String,
}

pub fn counts_as_task(f: &WinFacts) -> bool {
    f.visible
        && !f.cloaked
        && !f.deleted
        && !IGNORED_CLASSES.contains(&f.class.as_str())
        && (f.app_window || (!f.owned && !f.tool && !f.no_activate))
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskWindow {
    pub hwnd: isize,
    pub title: String,
    pub aumid: Option<String>,
    /// Full path of its program; empty when unknown.
    pub exe: String,
}

/// What identifies a pinned app's windows.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PinKeys {
    pub aumid: Option<String>,
    pub exe: Option<String>,
}

fn same(a: &str, b: &str) -> bool {
    !a.is_empty() && a.to_lowercase() == b.to_lowercase()
}

/// The pin a window goes under: the one with its own app id, else the first
/// of its program.
fn pin_of(w: &TaskWindow, pins: &[Pin]) -> Option<usize> {
    let by_id = |p: &Pin| matches!((p.keys.aumid.as_deref(), w.aumid.as_deref()), (Some(a), Some(b)) if same(a, b));
    pins.iter().position(by_id).or_else(|| pins.iter().position(|p| matches_pin(w, &p.keys)))
}

pub fn matches_pin(w: &TaskWindow, p: &PinKeys) -> bool {
    let named = |id: &Option<String>| id.clone().filter(|s| !s.is_empty());
    match (named(&p.aumid), named(&w.aumid)) {
        // Both name an app: as on Windows, that alone decides. A browser's
        // profiles each name their own, so each has its own button (#173).
        (Some(pin), Some(win)) => same(&pin, &win),
        // A browser's installed web app runs from the browser's program but
        // is an app of its own (#54): only its id joins it to a pin.
        (None, Some(win)) if is_web_app(&win) => false,
        _ => p.exe.as_deref().is_some_and(|e| same_program(e, &w.exe)),
    }
}

/// A website installed as an app from Chrome, Edge or another Chromium
/// browser: its id is the browser's with `_crx_` and the app's own id.
pub fn is_web_app(aumid: &str) -> bool {
    aumid.contains("_crx_")
}

/// `<root>\app-<version>\<name>`, lowercased: an app that updates itself
/// into version folders, with its updater in `<root>` (Discord, Slack...).
/// Some name the folders after their program: `Zalo-<version>\Zalo.exe`.
/// Its windows name no app id of their own, so the program is all there is.
fn versioned(exe: &str) -> Option<(String, String)> {
    let lower = exe.to_lowercase();
    let mut parts = lower.rsplitn(3, '\\');
    let (name, dir, root) = (parts.next()?, parts.next()?, parts.next()?);
    let own = || dir.strip_prefix(name.strip_suffix(".exe")?)?.strip_prefix('-');
    let version = dir.strip_prefix("app-").or_else(own)?;
    (version.starts_with(|c: char| c.is_ascii_digit()) && !root.is_empty()).then(|| (root.to_string(), name.to_string()))
}

/// Whether `win` draws the windows of `pin`: `steamwebhelper.exe`, somewhere
/// in the folder of `steam.exe` (#143). The whole name counts: the games
/// in that folder are apps of their own.
fn is_web_helper(pin: &str, win: &str) -> bool {
    let (pin, win) = (pin.to_lowercase(), win.to_lowercase());
    let Some((root, name)) = pin.rsplit_once('\\').and_then(|(root, file)| Some((root, file.strip_suffix(".exe")?))) else { return false };
    let inside = win.strip_prefix(root).is_some_and(|rest| rest.starts_with('\\'));
    inside && win.rsplit('\\').next().and_then(|f| f.strip_suffix("webhelper.exe")).is_some_and(|f| f == name)
}

/// Whether a pin's program `pin` is the window's program `win`: the same
/// file, or the one that draws its windows, or the same self-updating app in
/// another version folder, or what its shortcuts start beside those folders:
/// its updater, or a launcher with the program's own name.
fn same_program(pin: &str, win: &str) -> bool {
    // A game's pin names its folder: whatever runs from there is the game.
    if pin.ends_with('\\') {
        return win.to_lowercase().starts_with(&pin.to_lowercase());
    }
    if same(pin, win) || is_web_helper(pin, win) {
        return true;
    }
    let Some((root, name)) = versioned(win) else { return false };
    match versioned(pin) {
        Some((r, n)) => r == root && n == name,
        None => pin.to_lowercase().rsplit_once('\\').is_some_and(|(r, file)| (file == "update.exe" || file == name) && r == root),
    }
}

/// Whether what was kept for the button `kept` (that it is hidden, an icon) is
/// for the button `key`. An app that updates itself into folders named by their
/// version has another key after each update.
pub fn same_button(kept: &str, key: &str) -> bool {
    let path = |k: &str| k.get(1..3) == Some(":\\");
    kept == key || (path(kept) && path(key) && (same_program(kept, key) || same_program(key, kept)))
}

/// The group an unpinned window joins.
pub fn window_key(w: &TaskWindow) -> String {
    match (w.aumid.as_deref(), w.exe.as_str()) {
        (Some(id), _) if !id.is_empty() => id.to_lowercase(),
        (_, exe) if !exe.is_empty() => exe.to_lowercase(),
        _ => format!("hwnd:{}", w.hwnd),
    }
}

/// The key of the button for an app that is known by `p`, if by anything.
pub fn app_key(p: &PinKeys) -> Option<String> {
    let known = |k: &Option<String>| k.as_deref().filter(|k| !k.is_empty()).map(str::to_lowercase);
    known(&p.aumid).or_else(|| known(&p.exe))
}

/// A pinned app.
#[derive(Clone, Debug)]
struct Pin {
    keys: PinKeys,
    /// The key of its button (`numbered` if it names no app).
    key: String,
    /// What it opens, as the settings have it.
    opens: String,
}

/// The key of a pin that names neither an app nor a program (a folder, a website):
/// a number, which it keeps while the program runs, wherever it is dragged. Its place
/// would be another's by then.
fn numbered(n: usize) -> String {
    format!("pin:{n}")
}

/// One button on the dock: a pinned app, or an app with open windows.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub key: String,
    /// Its index in the pins.
    pub pin: Option<usize>,
    /// Its windows, in the order they arrived.
    pub windows: Vec<isize>,
    /// One of its windows asks for attention.
    pub flashing: bool,
}

/// The running windows and pins, grouped into buttons.
#[derive(Default)]
pub struct TaskList {
    pins: Vec<Pin>,
    /// How many pins have got a number.
    numbers: usize,
    /// Task windows in the order they arrived.
    windows: Vec<TaskWindow>,
    flashing: Vec<isize>,
    active: Option<isize>,
    /// The order the person gave unpinned apps (group keys); the rest
    /// follow as they arrive.
    order: Vec<String>,
    /// What that was before the drag that is on.
    held: Option<Vec<String>>,
    /// Unpinned apps in the order they first showed: an app keeps its
    /// place while it has a window, whichever of them closes.
    arrived: Vec<String>,
    /// Apps whose last window went, and when; they keep their place a moment.
    gone: Vec<(String, Instant)>,
    groups: Vec<Group>,
}

impl TaskList {
    pub fn new() -> TaskList {
        TaskList::default()
    }

    /// What identifies the pins, and what each of them `opens`.
    pub fn set_pins(&mut self, pins: Vec<PinKeys>, opens: &[String]) {
        let mut before: Vec<Pin> = std::mem::take(&mut self.pins).into_iter().filter(|p| app_key(&p.keys).is_none()).collect();
        for (i, keys) in pins.into_iter().enumerate() {
            let opens = opens.get(i).cloned().unwrap_or_default();
            let key = app_key(&keys).unwrap_or_else(|| match before.iter().position(|b| b.opens == opens) {
                // The same one as before, wherever it stands now.
                Some(b) => before.remove(b).key,
                None => {
                    self.numbers += 1;
                    numbered(self.numbers - 1)
                }
            });
            self.pins.push(Pin { keys, key, opens });
        }
        self.rebuild();
    }

    /// Puts the pin in slot `from` in slot `to`, the others making way.
    pub fn move_pin(&mut self, from: usize, to: usize) {
        self.pins = super::drag::moved(&self.pins, from, to);
        self.rebuild();
    }

    /// Puts the pins where `way` has them (`drag::back_in_order`).
    pub fn order_pins(&mut self, way: &[usize]) {
        self.pins = way.iter().filter_map(|i| self.pins.get(*i).cloned()).collect();
        self.rebuild();
    }

    /// Adds or updates a window; whether anything changed.
    pub fn upsert(&mut self, w: TaskWindow) -> bool {
        match self.windows.iter().position(|x| x.hwnd == w.hwnd) {
            Some(i) if self.windows[i] == w => return false,
            Some(i) => {
                let (old, new) = (window_key(&self.windows[i]), window_key(&w));
                self.windows[i] = w;
                self.rename(&old, &new);
            }
            None => self.windows.push(w),
        }
        self.rebuild();
        true
    }

    /// An app's id came (or changed) after its window did: its place goes
    /// with it, unless another window still goes by the old one.
    fn rename(&mut self, old: &str, new: &str) {
        if old == new || self.windows.iter().any(|w| window_key(w) == old) {
            return;
        }
        for list in [&mut self.order, &mut self.arrived].into_iter().chain(&mut self.held) {
            if !list.iter().any(|k| k == new)
                && let Some(k) = list.iter_mut().find(|k| *k == old)
            {
                *k = new.to_string();
            }
        }
    }

    /// Forgets the places of apps gone longer than `KEEP_PLACE` by `now`.
    pub fn forget_gone(&mut self, now: Instant) {
        let (gone, kept): (Vec<_>, Vec<_>) = self.gone.drain(..).partition(|(_, at)| now.duration_since(*at) > KEEP_PLACE);
        self.gone = kept;
        self.arrived.retain(|k| !gone.iter().any(|(g, _)| g == k));
    }

    pub fn remove(&mut self, hwnd: isize) -> bool {
        let before = self.windows.len();
        self.windows.retain(|w| w.hwnd != hwnd);
        if self.windows.len() == before {
            return false;
        }
        self.flashing.retain(|h| *h != hwnd);
        if self.active == Some(hwnd) {
            self.active = None;
        }
        self.rebuild();
        true
    }

    /// The foreground window changed; activating a window ends its flashing.
    pub fn set_active(&mut self, hwnd: Option<isize>) -> bool {
        let mut changed = self.active != hwnd;
        self.active = hwnd;
        if let Some(h) = hwnd
            && self.flashing.contains(&h)
        {
            self.flashing.retain(|x| *x != h);
            self.mark_flashing();
            changed = true;
        }
        changed
    }

    pub fn flash(&mut self, hwnd: isize) -> bool {
        if self.flashing.contains(&hwnd) || !self.windows.iter().any(|w| w.hwnd == hwnd) {
            return false;
        }
        self.flashing.push(hwnd);
        self.mark_flashing();
        true
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    /// Every task window.
    pub fn handles(&self) -> impl Iterator<Item = isize> + '_ {
        self.windows.iter().map(|w| w.hwnd)
    }

    /// Compared with the windows that have a button by now: those to add, and
    /// those to take away.
    pub fn differences(&self, now: &[isize]) -> (Vec<isize>, Vec<isize>) {
        let come = now.iter().copied().filter(|h| self.window(*h).is_none()).collect();
        let gone = self.handles().filter(|h| !now.contains(h)).collect();
        (come, gone)
    }

    pub fn window(&self, hwnd: isize) -> Option<&TaskWindow> {
        self.windows.iter().find(|w| w.hwnd == hwnd)
    }

    pub fn active(&self) -> Option<isize> {
        self.active
    }

    /// Puts the unpinned app `key` where `target` is, which makes way.
    pub fn move_group(&mut self, key: &str, target: &str) {
        let keys: Vec<String> = self.groups.iter().filter(|g| g.pin.is_none()).map(|g| g.key.clone()).collect();
        let at = |k: &str| keys.iter().position(|x| x == k);
        if let (Some(from), Some(to)) = (at(key), at(target)) {
            self.order = super::drag::moved(&keys, from, to);
            self.rebuild();
        }
    }

    /// Unpinned apps are about to be dragged: remembers their order.
    pub fn hold_order(&mut self) {
        self.held = Some(self.order.clone());
    }

    /// The drag is over, and they stay where they are.
    pub fn keep_order(&mut self) {
        self.held = None;
    }

    /// It was broken off: those that are still there stand as they did, and what has
    /// come since follows.
    pub fn put_order_back(&mut self) {
        if let Some(was) = self.held.take() {
            self.order = was;
            self.rebuild();
        }
    }

    /// The button of `app`: its pin, or that of its windows.
    pub fn button_of(&self, app: &PinKeys) -> Option<&Group> {
        let pinned = |g: &&Group| g.pin.and_then(|i| self.pins.get(i)).is_some_and(|p| super::pins::same_keys(&p.keys, app));
        let runs = |g: &&Group| g.windows.iter().filter_map(|h| self.window(*h)).any(|w| matches_pin(w, app));
        self.groups.iter().find(pinned).or_else(|| self.groups.iter().find(runs))
    }

    /// The index of the group holding `hwnd`.
    pub fn group_of(&self, hwnd: isize) -> Option<usize> {
        self.groups.iter().position(|g| g.windows.contains(&hwnd))
    }

    fn rebuild(&mut self) {
        let mut groups: Vec<Group> = self
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| Group { key: p.key.clone(), pin: Some(i), windows: Vec::new(), flashing: false })
            .collect();
        for w in &self.windows {
            if let Some(i) = pin_of(w, &self.pins) {
                groups[i].windows.push(w.hwnd);
                continue;
            }
            let key = window_key(w);
            match groups.iter_mut().find(|g| g.pin.is_none() && g.key == key) {
                Some(g) => g.windows.push(w.hwnd),
                None => groups.push(Group { key, pin: None, windows: vec![w.hwnd], flashing: false }),
            }
        }
        self.note_arrivals(&groups);
        let place = |list: &[String], g: &Group| list.iter().position(|k| *k == g.key).unwrap_or(usize::MAX);
        groups.sort_by_key(|g| g.pin.map_or((1, place(&self.order, g), place(&self.arrived, g)), |p| (0, p, 0)));
        self.groups = groups;
        self.mark_flashing();
    }

    /// Keeps `arrived` up to date with the unpinned apps in `groups`.
    fn note_arrivals(&mut self, groups: &[Group]) {
        let now = Instant::now();
        self.forget_gone(now);
        let here = |k: &String| groups.iter().any(|g| g.pin.is_none() && g.key == *k);
        self.gone.retain(|(k, _)| !here(k));
        for k in &self.arrived {
            if !here(k) && !self.gone.iter().any(|(g, _)| g == k) {
                self.gone.push((k.clone(), now));
            }
        }
        for g in groups.iter().filter(|g| g.pin.is_none()) {
            if !self.arrived.contains(&g.key) {
                self.arrived.push(g.key.clone());
            }
        }
    }

    fn mark_flashing(&mut self) {
        for g in &mut self.groups {
            g.flashing = g.windows.iter().any(|h| self.flashing.contains(h));
        }
    }
}

/// `groups` without the apps `hidden` from the dock (their keys). One that calls
/// is there until it was seen: nobody would know otherwise.
pub fn without_hidden(groups: &[Group], hidden: &[String]) -> Vec<Group> {
    groups.iter().filter(|g| g.flashing || !hidden.iter().any(|h| same_button(h, &g.key))).cloned().collect()
}

/// `groups` as the dock of one screen shows them: only windows `here`, and
/// only apps with such a window or, with `pins`, pinned.
pub fn on_screen(groups: &[Group], pins: bool, here: impl Fn(isize) -> bool) -> Vec<Group> {
    groups
        .iter()
        .map(|g| Group { windows: g.windows.iter().copied().filter(|w| here(*w)).collect(), ..g.clone() })
        .filter(|g| (pins && g.pin.is_some()) || !g.windows.is_empty())
        .collect()
}

/// What a left click on an app's button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskClick {
    /// No windows: open the app.
    Launch,
    Activate(isize),
    /// Its only window is in front: minimise it.
    Minimize(isize),
    /// Several windows: let the user pick one.
    Choose,
}

/// A click on an app with several windows brings the one of them that lies in
/// front; the next click the one that lies furthest back, and so on: that goes
/// round all of them. Only a single window goes down to its button. As in Smooth
/// (`click_task` in its shell/src/acts.rs).
///
/// `behind`: windows from the front to the back, those that are minimised last.
/// `minimised` asks Windows: a window can still be marked active after it
/// minimised itself (a fullscreen game losing focus does), and must then come
/// back rather than be minimised again.
pub fn click_action(g: &Group, active: Option<isize>, behind: &[isize], minimised: impl Fn(isize) -> bool, several: Several) -> TaskClick {
    let front = active.filter(|a| g.windows.contains(a) && !minimised(*a));
    match g.windows.as_slice() {
        [] => TaskClick::Launch,
        [only] if Some(*only) == front => TaskClick::Minimize(*only),
        [only] => TaskClick::Activate(*only),
        _ if several == Several::Choose => TaskClick::Choose,
        [first, ..] => {
            let mut its = behind.iter().copied().filter(|w| g.windows.contains(w) && Some(*w) != front);
            let next = if front.is_some() { its.next_back() } else { its.next() };
            TaskClick::Activate(next.unwrap_or(*first))
        }
    }
}

/// What a click with the middle button on an app does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MiddleClick {
    /// Another window of it, as on Windows' taskbar.
    New,
    Close(isize),
    /// Several windows, and none of them in front: show them to choose from.
    Choose,
    Nothing,
}

/// With `closes` it closes the app's window: the only one, or the one in
/// front. It never closes several at once (#403).
pub fn middle_action(g: &Group, active: Option<isize>, closes: bool) -> MiddleClick {
    match g.windows.as_slice() {
        _ if !closes => MiddleClick::New,
        [] => MiddleClick::Nothing,
        [only] => MiddleClick::Close(*only),
        several => active.filter(|a| several.contains(a)).map_or(MiddleClick::Choose, MiddleClick::Close),
    }
}

/// What a shell hook message means for the taskbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellEvent {
    Created(isize),
    Destroyed(isize),
    /// The new foreground window; `None` when it is not a task window.
    Activated(Option<isize>),
    /// Its title or icon changed.
    Redraw(isize),
    Flash(isize),
    /// The keyboard language changed.
    Language,
}

/// Maps a shell hook code (`HSHELL_*`) and its lParam.
pub fn shell_event(code: usize, lparam: isize) -> Option<ShellEvent> {
    const CREATED: usize = 1;
    const DESTROYED: usize = 2;
    const ACTIVATED: usize = 4;
    const REDRAW: usize = 6;
    const LANGUAGE: usize = 8;
    const HIGH_BIT: usize = 0x8000;
    match code {
        CREATED => Some(ShellEvent::Created(lparam)),
        DESTROYED => Some(ShellEvent::Destroyed(lparam)),
        ACTIVATED | 0x8004 => Some(ShellEvent::Activated((lparam != 0).then_some(lparam))),
        REDRAW => Some(ShellEvent::Redraw(lparam)),
        LANGUAGE => Some(ShellEvent::Language),
        c if c == REDRAW | HIGH_BIT => Some(ShellEvent::Flash(lparam)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(h: isize, exe: &str, aumid: Option<&str>) -> TaskWindow {
        TaskWindow { hwnd: h, title: format!("w{h}"), aumid: aumid.map(String::from), exe: exe.into() }
    }

    fn pin_exe(exe: &str) -> PinKeys {
        PinKeys { aumid: None, exe: Some(exe.into()) }
    }

    #[test]
    fn cancel_restores_only_surviving_items() {
        let keys = |t: &TaskList| t.groups().iter().map(|g| g.key.clone()).collect::<Vec<_>>();
        let open = |t: &mut TaskList, all: &[(isize, &str)]| all.iter().for_each(|(h, k)| assert!(t.upsert(w(*h, "", Some(k)))));
        let mut t = TaskList::new();
        open(&mut t, &[(1, "a"), (2, "b"), (3, "c")]);
        t.hold_order();
        t.move_group("a", "b");
        t.move_group("a", "c");
        assert_eq!(keys(&t), ["b", "c", "a"]);
        // One closes meanwhile, and another one opens.
        t.remove(3);
        open(&mut t, &[(4, "d")]);
        t.put_order_back();
        assert_eq!(keys(&t), ["a", "b", "d"]);
        // What the person had put in order before that is the order to go back to, and
        // an app that said its name only now keeps its place.
        t.move_group("d", "a");
        t.hold_order();
        t.move_group("b", "d");
        t.upsert(w(4, "", Some("d.app")));
        t.put_order_back();
        assert_eq!(keys(&t), ["d.app", "a", "b"]);
        // Let go of, they stay, and a late end of the drag changes nothing.
        t.hold_order();
        t.move_group("b", "a");
        t.keep_order();
        t.put_order_back();
        assert_eq!(keys(&t), ["d.app", "b", "a"]);
        // Pins: the list and what is known of each move together.
        t.set_pins(vec![pin_exe("b"), pin_exe("a"), pin_exe("d")], &[]);
        t.order_pins(&super::super::drag::back_in_order(&["a", "b", "c"], &["b", "a", "d"]));
        assert_eq!(keys(&t)[..3], ["a", "b", "d"]);
    }

    #[test]
    fn a_hidden_app_is_off_the_dock_until_it_calls() {
        let g = |key: &str, flashing| Group { key: key.into(), pin: None, windows: vec![1], flashing };
        let all = [g("a", false), g("b", false), g("c", true)];
        let keys = |hidden: &[&str]| without_hidden(&all, &hidden.iter().map(|h| h.to_string()).collect::<Vec<_>>()).into_iter().map(|g| g.key).collect::<Vec<_>>();
        assert_eq!(keys(&[]), ["a", "b", "c"]);
        assert_eq!(keys(&["b", "c", "gone"]), ["a", "c"], "c wants something");
    }

    #[test]
    fn what_was_kept_for_an_app_is_still_its_own_after_it_updated_itself() {
        let zalo = r"c:\users\a\appdata\local\programs\zalo\zalo-26.12.10\zalo.exe";
        assert!(same_button(zalo, &zalo.replace("26.12.10", "26.12.11")));
        // Pinned, its button is known by what its shortcut starts.
        assert!(same_button(zalo, r"c:\users\a\appdata\local\programs\zalo\zalo.exe"));
        assert!(same_button(r"d:\slack\update.exe", r"d:\slack\app-4.41.0\slack.exe") && same_button(r"d:\slack\app-4.41.0\slack.exe", r"d:\slack\update.exe"));
        assert!(!same_button(r"d:\slack\app-4.41.0\slack.exe", r"d:\discord\app-1.0.9\discord.exe"));
        assert!(!same_button(r"c:\a\one.exe", r"c:\a\two.exe"));
        assert!(same_button("made.up_1!chat", "made.up_1!chat") && !same_button("chrome", "chrome._crx_x"));
    }

    #[test]
    fn the_middle_button_closes_one_window_at_most_and_only_when_asked_to() {
        let app = |windows: &[isize]| Group { key: "a".into(), pin: Some(0), windows: windows.to_vec(), flashing: false };
        assert_eq!(middle_action(&app(&[7]), Some(7), false), MiddleClick::New);
        assert_eq!(middle_action(&app(&[]), None, false), MiddleClick::New);
        assert_eq!(middle_action(&app(&[]), Some(7), true), MiddleClick::Nothing, "a pinned app that isn't running");
        assert_eq!(middle_action(&app(&[7]), None, true), MiddleClick::Close(7), "in front or not");
        assert_eq!(middle_action(&app(&[7, 8]), Some(8), true), MiddleClick::Close(8));
        assert_eq!(middle_action(&app(&[7, 8]), Some(9), true), MiddleClick::Choose);
    }

    #[test]
    fn an_app_opened_elsewhere_is_known_by_its_pin_or_its_windows() {
        let mut t = TaskList::new();
        t.set_pins(vec![pin_exe(r"C:\A\a.exe"), PinKeys { aumid: Some("Maker.B".into()), exe: None }], &[]);
        t.upsert(w(1, r"C:\C\c.exe", None));
        let button = |k: PinKeys| t.button_of(&k).map(|g| (g.pin, g.windows.clone()));
        assert_eq!(button(pin_exe(r"c:\a\A.EXE")), Some((Some(0), vec![])));
        assert_eq!(button(PinKeys { aumid: Some("maker.b".into()), exe: Some(r"C:\B\b.exe".into()) }), Some((Some(1), vec![])));
        assert_eq!(button(pin_exe(r"C:\C\c.exe")), Some((None, vec![1])));
        assert_eq!(button(pin_exe(r"C:\D\d.exe")), None, "it has no button yet");
    }

    #[test]
    fn steams_windows_join_steams_pin_and_its_games_do_not() {
        let pin = r"C:\Program Files (x86)\Steam\steam.exe";
        assert!(same_program(pin, r"C:\Program Files (x86)\Steam\bin\cef\cef.win64\steamwebhelper.exe"));
        assert!(same_program(&pin.to_uppercase(), r"c:\program files (x86)\steam\bin\cef\cef.win7\steamwebhelper.exe"));
        // The other way round, a game's own pin has whatever runs from its folder.
        let game = r"C:\Program Files (x86)\Steam\steamapps\common\Game\\".trim_end_matches('\\').to_string() + "\\";
        assert!(same_program(&game, r"c:\program files (x86)\steam\steamapps\common\game\bin\game64.exe"));
        assert!(!same_program(&game, r"C:\Program Files (x86)\Steam\steamapps\common\Game 2\game.exe") && !same_program(&game, pin));
        // A game in Steam's folder, whatever its name, is its own app.
        assert!(!same_program(pin, r"C:\Program Files (x86)\Steam\steamapps\common\Game\game.exe"));
        assert!(!same_program(pin, r"C:\Program Files (x86)\Steam\steamapps\common\SteamWorld\steamworld.exe"));
        // Another program's helper, or one in a folder that only starts alike.
        assert!(!same_program(pin, r"C:\Program Files (x86)\Steam\bin\otherwebhelper.exe"));
        assert!(!same_program(pin, r"C:\Program Files (x86)\Steam2\bin\steamwebhelper.exe"));
    }

    #[test]
    fn a_web_app_gets_its_own_button_beside_its_browser_pin() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let pin = PinKeys { aumid: Some("Chrome".into()), exe: Some(chrome.into()) };
        assert!(matches_pin(&w(1, chrome, Some("Chrome")), &pin));
        assert!(!matches_pin(&w(2, chrome, Some("Chrome._crx_abcdefghijklmnop")), &pin));
        // Edge's web apps too, and a pin with only the program.
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        assert!(!matches_pin(&w(3, edge, Some("MSEdge._crx_abcdefghijklmnop")), &pin_exe(edge)));
        assert!(matches_pin(&w(4, edge, None), &pin_exe(edge)));
        assert!(is_web_app("Chrome._crx_abc") && !is_web_app("Chrome"));
    }

    #[test]
    fn each_pinned_browser_profile_has_its_own_windows() {
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        let pin = |id: &str| PinKeys { aumid: Some(id.into()), exe: Some(edge.into()) };
        let (main, work, home) = ("MSEdge", "MSEdge.UserData.Profile1", "MSEdge.UserData.Profile2");
        let windows = |pins: Vec<PinKeys>| {
            let mut t = TaskList::new();
            t.set_pins(pins, &[]);
            t.upsert(w(1, edge, Some(work)));
            t.upsert(w(2, edge, Some(main)));
            t.upsert(w(3, edge, Some(home)));
            t.groups().iter().map(|g| (g.pin.is_some(), g.windows.clone())).collect::<Vec<_>>()
        };
        assert_eq!(windows(vec![pin(main), pin(work), pin(home)]), [(true, vec![2]), (true, vec![1]), (true, vec![3])]);
        // One profile pinned: the others aren't its windows.
        assert_eq!(windows(vec![pin(work)]), [(true, vec![1]), (false, vec![2]), (false, vec![3])]);
        // Only the browser pinned: the other profiles still have their own (#173).
        assert_eq!(windows(vec![pin(main)]), [(true, vec![2]), (false, vec![1]), (false, vec![3])]);
    }

    #[test]
    fn without_an_app_id_on_both_sides_the_program_groups_them() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let windows = |pin: PinKeys, ids: [Option<&str>; 3]| {
            let mut t = TaskList::new();
            t.set_pins(vec![pin], &[]);
            for (h, id) in (1..).zip(ids) {
                t.upsert(w(h, chrome, id));
            }
            t.groups().iter().map(|g| g.windows.clone()).collect::<Vec<_>>()
        };
        // Pinned as a program, with no profile named: it takes every one's.
        assert_eq!(windows(pin_exe(chrome), [Some("Chrome"), Some("Chrome.UserData.Profile1"), None]), [vec![1, 2, 3]]);
        // Windows that name no app id stay with their program's pin.
        let named = PinKeys { aumid: Some("Chrome".into()), exe: Some(chrome.into()) };
        assert_eq!(windows(named.clone(), [None, None, Some("Chrome")]), [vec![1, 2, 3]]);
        assert_eq!(windows(named, [None, Some(""), Some("Chrome.UserData.Profile1")]), [vec![1, 2], vec![3]]);
    }

    fn keys(t: &TaskList) -> Vec<String> {
        t.groups().iter().map(|g| g.key.clone()).collect()
    }

    #[test]
    fn an_app_keeps_its_place_when_its_first_window_closes() {
        let mut t = TaskList::new();
        t.upsert(w(1, "code.exe", None));
        t.upsert(w(2, "opera.exe", None));
        t.upsert(w(3, "code.exe", None));
        t.remove(1);
        assert_eq!(keys(&t), ["code.exe", "opera.exe"]);
    }

    #[test]
    fn an_app_keeps_its_place_when_its_id_comes_later() {
        let mut t = TaskList::new();
        t.upsert(w(1, "code.exe", None));
        t.upsert(w(2, "opera.exe", None));
        t.upsert(w(1, "code.exe", Some("Microsoft.VSCode")));
        assert_eq!(keys(&t), ["microsoft.vscode", "opera.exe"]);
    }

    #[test]
    fn a_window_hidden_for_a_moment_comes_back_to_its_place() {
        let mut t = TaskList::new();
        t.upsert(w(1, "code.exe", None));
        t.upsert(w(2, "opera.exe", None));
        t.remove(1);
        t.upsert(w(1, "code.exe", None));
        assert_eq!(keys(&t), ["code.exe", "opera.exe"]);
    }

    #[test]
    fn an_app_opened_again_later_goes_last() {
        let mut t = TaskList::new();
        t.upsert(w(1, "code.exe", None));
        t.upsert(w(2, "opera.exe", None));
        t.remove(1);
        t.forget_gone(Instant::now() + KEEP_PLACE + Duration::from_millis(1));
        t.upsert(w(3, "code.exe", None));
        assert_eq!(keys(&t), ["opera.exe", "code.exe"]);
    }

    #[test]
    fn an_app_that_updates_itself_into_version_folders_stays_one_button() {
        let win = |exe: &str| w(1, exe, None);
        let discord = r"C:\Users\u\AppData\Local\Discord\app-1.0.9213\Discord.exe";
        // A shortcut pin points at the app's updater, beside the version folders.
        assert!(matches_pin(&win(discord), &pin_exe(r"C:\Users\u\AppData\Local\Discord\Update.exe")));
        // A pin made from an older version's window.
        assert!(matches_pin(&win(discord), &pin_exe(r"C:\Users\u\AppData\Local\Discord\app-1.0.9100\Discord.exe")));
        // Another app in that folder, or another app's updater, is not it.
        assert!(!matches_pin(&win(discord), &pin_exe(r"C:\Users\u\AppData\Local\Discord\app-1.0.9100\Helper.exe")));
        assert!(!matches_pin(&win(discord), &pin_exe(r"C:\Users\u\AppData\Local\Slack\Update.exe")));
        // A folder merely named like that elsewhere doesn't join apps.
        assert!(!matches_pin(&win(r"C:\Tools\app-1\Discord.exe"), &pin_exe(r"C:\Other\app-2\Discord.exe")));
    }

    #[test]
    fn version_folders_named_after_the_program_join_its_launcher() {
        let win = |exe: &str| w(1, exe, None);
        let zalo = r"C:\Users\u\AppData\Local\Programs\Zalo\Zalo-26.12.10\Zalo.exe";
        // Its shortcut starts a launcher beside the version folders.
        assert!(matches_pin(&win(zalo), &pin_exe(r"C:\Users\u\AppData\Local\Programs\Zalo\Zalo.exe")));
        // A pin made from an older version's window.
        assert!(matches_pin(&win(zalo), &pin_exe(r"C:\Users\u\AppData\Local\Programs\Zalo\Zalo-26.9.10\Zalo.exe")));
        // Another program there, or one of the same name elsewhere, is not it.
        assert!(!matches_pin(&win(zalo), &pin_exe(r"C:\Users\u\AppData\Local\Programs\Zalo\sl.exe")));
        assert!(!matches_pin(&win(zalo), &pin_exe(r"C:\Other\Zalo.exe")));
        // A folder that isn't a version, or is named after something else.
        assert!(!matches_pin(&win(r"C:\Tools\Zalo-old\Zalo.exe"), &pin_exe(r"C:\Tools\Zalo.exe")));
        assert!(!matches_pin(&win(r"C:\Tools\Other-2.0\Zalo.exe"), &pin_exe(r"C:\Tools\Zalo.exe")));
    }

    #[test]
    fn alt_tab_rules_decide_which_windows_are_tasks() {
        let base = WinFacts { visible: true, class: "X".into(), ..WinFacts::default() };
        assert!(counts_as_task(&base));
        assert!(!counts_as_task(&WinFacts { tool: true, ..base.clone() }));
        assert!(counts_as_task(&WinFacts { tool: true, app_window: true, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { owned: true, ..base.clone() }));
        assert!(counts_as_task(&WinFacts { owned: true, app_window: true, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { cloaked: true, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { visible: false, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { no_activate: true, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { deleted: true, app_window: true, ..base.clone() }));
        assert!(!counts_as_task(&WinFacts { class: "Progman".into(), ..base }));
    }

    #[test]
    fn start_and_search_never_get_a_button() {
        // Both uncloak a plain top-level window while Start is open.
        let start = WinFacts { visible: true, class: "Windows.UI.Core.CoreWindow".into(), ..WinFacts::default() };
        assert!(!counts_as_task(&start));
        // Store apps live in this frame, and keep their button.
        assert!(counts_as_task(&WinFacts { class: "ApplicationFrameWindow".into(), ..start }));
    }

    #[test]
    fn windows_of_one_app_share_a_group_and_pins_come_first_in_pin_order() {
        let mut t = TaskList::new();
        t.set_pins(vec![pin_exe("c:\\b.exe"), PinKeys { aumid: Some("App.A".into()), exe: None }], &[]);
        t.upsert(w(1, "C:\\Z.exe", None));
        t.upsert(w(2, "C:\\a.exe", Some("app.a")));
        t.upsert(w(3, "c:\\z.exe", None));
        let keys: Vec<_> = t.groups().iter().map(|g| (g.pin, g.windows.clone())).collect();
        assert_eq!(keys, vec![(Some(0), vec![]), (Some(1), vec![2]), (None, vec![1, 3])]);
    }

    #[test]
    fn a_pin_dragged_along_takes_its_windows_with_it() {
        let mut t = TaskList::new();
        t.set_pins(vec![pin_exe(r"C:\a.exe"), pin_exe(r"C:\b.exe"), pin_exe(r"C:\c.exe")], &[]);
        t.upsert(w(1, r"c:\a.exe", None));
        t.move_pin(0, 2);
        let order: Vec<_> = t.groups().iter().map(|g| (g.pin, g.windows.clone())).collect();
        assert_eq!(order, vec![(Some(0), vec![]), (Some(1), vec![]), (Some(2), vec![1])]);
    }

    #[test]
    fn a_pin_that_names_no_app_keeps_its_key_while_the_program_runs() {
        let opens = |all: &str| all.chars().map(String::from).collect::<Vec<_>>();
        let none = |n: usize| vec![PinKeys::default(); n];
        let mut t = TaskList::new();
        t.set_pins(none(3), &opens("xyz"));
        let first = keys(&t);
        assert_eq!(first, ["pin:0", "pin:1", "pin:2"]);
        assert_eq!(t.groups().iter().map(|g| g.pin).collect::<Vec<_>>(), [Some(0), Some(1), Some(2)]);
        // Read again after others were taken off and put on: x is still x, and what is
        // new has a number of its own.
        t.set_pins(none(3), &opens("wzx"));
        assert_eq!(keys(&t), ["pin:3", first[2].as_str(), first[0].as_str()]);
        // The same thing pinned twice is two buttons.
        t.set_pins(none(2), &opens("ww"));
        assert_eq!(keys(&t), ["pin:3", "pin:4"]);
    }

    #[test]
    fn unpinned_apps_keep_the_order_they_are_dragged_into() {
        let mut t = TaskList::new();
        t.set_pins(vec![pin_exe(r"C:\p.exe")], &[]);
        for (h, exe) in [(1, r"c:\a.exe"), (2, r"c:\b.exe"), (3, r"c:\c.exe")] {
            t.upsert(w(h, exe, None));
        }
        t.move_group(r"c:\c.exe", r"c:\a.exe");
        // A new app comes last, and pins stay in front.
        t.upsert(w(4, r"c:\d.exe", None));
        let order: Vec<_> = t.groups().iter().map(|g| g.windows.clone()).collect();
        assert_eq!(order, vec![vec![], vec![3], vec![1], vec![2], vec![4]]);
    }

    #[test]
    fn a_screens_dock_shows_its_own_windows_and_every_pin() {
        let g = |key: &str, pin, windows: &[isize]| Group { key: key.into(), pin, windows: windows.to_vec(), flashing: false };
        let all = [g("p", Some(0), &[1]), g("a", None, &[2, 3]), g("b", None, &[4])];
        let here = on_screen(&all, true, |w| w == 3);
        assert_eq!(here, vec![g("p", Some(0), &[]), g("a", None, &[3])]);
    }

    #[test]
    fn a_screens_dock_can_leave_out_pins_not_open_there() {
        let g = |key: &str, pin, windows: &[isize]| Group { key: key.into(), pin, windows: windows.to_vec(), flashing: false };
        let all = [g("p", Some(0), &[1]), g("q", Some(1), &[3]), g("r", Some(2), &[]), g("a", None, &[4])];
        assert_eq!(on_screen(&all, false, |w| w == 3), vec![g("q", Some(1), &[3])]);
    }

    #[test]
    fn win_and_a_digit_opens_cycles_and_minimises() {
        let g = |windows: &[isize]| Group { key: "a".into(), pin: None, windows: windows.to_vec(), flashing: false };
        let press = |g: &Group, active, behind: &[isize]| click_action(g, active, behind, |_| false, Several::Next);
        assert_eq!(press(&g(&[]), None, &[]), TaskClick::Launch);
        assert_eq!(press(&g(&[1]), Some(9), &[9, 1]), TaskClick::Activate(1));
        assert_eq!(press(&g(&[1]), Some(1), &[1]), TaskClick::Minimize(1));
        assert_eq!(press(&g(&[1, 2]), Some(2), &[2, 1]), TaskClick::Activate(1));
    }

    #[test]
    fn a_pinned_app_keeps_its_slot_when_its_last_window_closes() {
        let mut t = TaskList::new();
        t.set_pins(vec![pin_exe("C:\\a.exe")], &[]);
        assert!(t.upsert(w(1, "c:\\A.exe", None)));
        assert!(t.remove(1));
        assert_eq!(t.groups().len(), 1);
        assert_eq!((t.groups()[0].pin, t.groups()[0].windows.len()), (Some(0), 0));
    }

    #[test]
    fn an_unpinned_app_disappears_with_its_last_window() {
        let mut t = TaskList::new();
        t.upsert(w(1, "C:\\a.exe", None));
        assert!(t.remove(1));
        assert!(t.groups().is_empty());
        assert!(!t.remove(1));
    }

    #[test]
    fn a_window_that_changes_app_moves_group_and_a_repeat_changes_nothing() {
        let mut t = TaskList::new();
        assert!(t.upsert(w(1, "C:\\a.exe", None)));
        assert!(!t.upsert(w(1, "C:\\a.exe", None)));
        assert!(t.upsert(w(1, "C:\\b.exe", None)));
        assert_eq!(t.groups().len(), 1);
        assert_eq!(t.groups()[0].key, "c:\\b.exe");
    }

    #[test]
    fn a_second_look_finds_what_was_never_reported() {
        let mut t = TaskList::new();
        t.upsert(w(1, r"C:\a.exe", None));
        t.upsert(w(2, r"C:\b.exe", None));
        assert_eq!(t.differences(&[2, 1]), (vec![], vec![]));
        assert_eq!(t.differences(&[3, 2]), (vec![3], vec![1]));
    }

    #[test]
    fn flashing_stops_when_the_window_is_activated() {
        let mut t = TaskList::new();
        t.upsert(w(1, "C:\\a.exe", None));
        assert!(t.flash(1));
        assert!(t.groups()[0].flashing);
        assert!(t.set_active(Some(1)));
        assert!(!t.groups()[0].flashing);
        assert_eq!(t.active(), Some(1));
        assert!(!t.flash(42));
    }

    #[test]
    fn group_key_falls_back_to_the_window_when_the_exe_is_unknown() {
        assert_eq!(window_key(&w(77, "", None)), "hwnd:77");
        assert_eq!(window_key(&w(5, "C:\\X.exe", Some("Pkg!App"))), "pkg!app");
        assert_eq!(window_key(&w(5, "C:\\X.exe", None)), "c:\\x.exe");
    }

    #[test]
    fn pins_match_by_app_id_or_program_ignoring_case() {
        assert!(matches_pin(&w(1, "C:\\X.exe", None), &pin_exe("c:\\x.EXE")));
        assert!(matches_pin(&w(1, "", Some("Pkg!App")), &PinKeys { aumid: Some("pkg!app".into()), exe: None }));
        assert!(!matches_pin(&w(1, "C:\\X.exe", None), &PinKeys::default()));
        assert!(!matches_pin(&w(1, "", None), &PinKeys { aumid: None, exe: Some(String::new()) }));
    }

    #[test]
    fn shell_hook_codes_map_to_events() {
        assert_eq!(shell_event(1, 9), Some(ShellEvent::Created(9)));
        assert_eq!(shell_event(2, 9), Some(ShellEvent::Destroyed(9)));
        assert_eq!(shell_event(4, 9), Some(ShellEvent::Activated(Some(9))));
        assert_eq!(shell_event(0x8004, 0), Some(ShellEvent::Activated(None)));
        assert_eq!(shell_event(6, 9), Some(ShellEvent::Redraw(9)));
        assert_eq!(shell_event(0x8006, 9), Some(ShellEvent::Flash(9)));
        assert_eq!(shell_event(12, 9), None);
        // HSHELL_LANGUAGE: the keyboard language changed.
        assert_eq!(shell_event(8, 9), Some(ShellEvent::Language));
    }

    #[test]
    fn clicking_a_group_launches_activates_minimises_or_offers_a_choice() {
        let g = |w: Vec<isize>| Group { key: "k".into(), pin: Some(0), windows: w, flashing: false };
        let up = |_: isize| false;
        let click = |g: &Group, active, several| click_action(g, active, &[5, 6], up, several);
        for s in [Several::Next, Several::Choose] {
            assert_eq!(click(&g(vec![]), None, s), TaskClick::Launch);
            assert_eq!(click(&g(vec![5]), Some(9), s), TaskClick::Activate(5));
            assert_eq!(click(&g(vec![5]), Some(5), s), TaskClick::Minimize(5));
        }
        assert_eq!(click(&g(vec![5, 6]), Some(5), Several::Choose), TaskClick::Choose);
        assert_eq!(click(&g(vec![5, 6]), None, Several::Choose), TaskClick::Choose);
    }

    #[test]
    fn clicking_an_app_goes_round_all_of_its_windows() {
        let g = Group { key: "k".into(), pin: None, windows: vec![1, 2, 3, 4], flashing: false };
        // 9 is another app's, in front; 2 is minimised and comes last.
        let (mut behind, mut active) = (vec![9, 3, 9, 1, 4, 2], Some(9));
        let mut seen = Vec::new();
        let mut down = 2;
        for _ in 0..5 {
            let TaskClick::Activate(w) = click_action(&g, active, &behind, |w| w == down, Several::Next) else { panic!("nothing comes") };
            seen.push(w);
            if w == down {
                down = 0;
            }
            // It lies in front of all the others now.
            behind.retain(|b| *b != w);
            behind.insert(0, w);
            active = Some(w);
        }
        assert_eq!(seen, [3, 2, 4, 1, 3], "the one in front first, then each once");
        // One that nobody knows the place of yet.
        assert_eq!(click_action(&g, None, &[], |_| false, Several::Next), TaskClick::Activate(1));
    }

    #[test]
    fn a_minimised_window_still_marked_active_is_restored_not_minimised() {
        // A fullscreen game minimises itself when it loses focus, and the
        // foreground may not move to another task window, so it stays marked
        // active. Clicking its button must bring it back.
        let g = Group { key: "k".into(), pin: None, windows: vec![5], flashing: false };
        assert_eq!(click_action(&g, Some(5), &[5], |h| h == 5, Several::Next), TaskClick::Activate(5));
    }

    #[test]
    fn a_window_is_found_in_its_group() {
        let mut t = TaskList::new();
        t.upsert(w(1, "c:\\a.exe", None));
        t.upsert(w(2, "c:\\b.exe", None));
        t.upsert(w(3, "c:\\a.exe", None));
        assert_eq!((t.group_of(3), t.group_of(2), t.group_of(9)), (Some(0), Some(1), None));
    }
}
