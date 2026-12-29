//! What screen readers (Narrator, NVDA) get to know of the island, the dock and
//! Settings, which Windows sees as empty windows, as we draw all of it.
//!
//! While somebody reads, a drawing also notes its words (`Painter::keep_said`).
//! From them and from what can be clicked, `names` makes a list of buttons,
//! switches, sliders, boxes and texts; `provider` hands it to Windows' UI
//! Automation. A question is answered from that list alone, never from the
//! App or the dock, which may be in the middle of something. What a reader
//! presses is pressed by a click at that place, as if with the mouse.
//!
//! Without a reader nothing is noted, kept or loaded: Windows' part of it
//! (uiautomationcore.dll) comes with the first question.
//!
//! The provider is from Smooth (GPL-3.0-only), changed since.

pub mod names;
mod provider;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW};
use windows::core::BOOL;

use crate::layout::RectF;

/// What something is, and how it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    Button,
    /// One of several, and whether it is the chosen one.
    Choice(bool),
    Switch(bool),
    /// 0..=1.
    Slider(f32),
    /// A box to type in. What is in a password's is never told.
    Edit { password: bool },
    Text,
}

/// What pressing it does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Nothing,
    /// A click at this point (pixels in the window).
    Click(f32, f32),
    /// This message, with its wParam.
    Post(u32, usize),
}

/// One thing in a window.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: String,
    /// What it goes by where its name says how it stands, and so changes: a reader
    /// comes back to the same thing. `None`: by its name.
    pub known: Option<String>,
    pub role: Role,
    /// In pixels of the window.
    pub rect: RectF,
    pub act: Act,
}

/// A window as it was last drawn.
#[derive(Default)]
struct Snap {
    title: String,
    nodes: Vec<(i32, Node)>,
    /// The one the keyboard is on.
    focus: Option<i32>,
}

impl Snap {
    fn node(&self, id: i32) -> Option<&Node> {
        self.nodes.iter().find(|(i, _)| *i == id).map(|(_, n)| n)
    }

    fn at(&self, id: i32) -> Option<usize> {
        self.nodes.iter().position(|(i, _)| *i == id)
    }

    fn ids(&self) -> impl Iterator<Item = i32> {
        self.nodes.iter().map(|(i, _)| *i)
    }
}

thread_local! {
    static SNAPS: RefCell<HashMap<isize, Rc<Snap>>> = RefCell::default();
    /// When each window was last asked about.
    static ASKED: RefCell<HashMap<isize, Instant>> = RefCell::default();
}

/// Who hasn't asked for this long has gone. (Some tools ask only once.)
const GONE: Duration = Duration::from_secs(60);
/// A reader is still busy with a window this long after a question.
const READS: Duration = Duration::from_secs(30);

fn key(h: HWND) -> isize {
    h.0 as isize
}

fn asked_within(win: isize, time: Duration) -> bool {
    ASKED.with_borrow(|a| a.get(&win).is_some_and(|t| t.elapsed() < time))
}

fn note_question(win: isize) {
    ASKED.with_borrow_mut(|a| a.insert(win, Instant::now()));
}

fn snap(win: isize) -> Rc<Snap> {
    SNAPS.with_borrow(|s| s.get(&win).cloned().unwrap_or_default())
}

/// Whether a screen reader has told Windows that it runs.
fn reader_runs() -> bool {
    let mut on = BOOL(0);
    let r = unsafe { SystemParametersInfoW(SPI_GETSCREENREADER, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    r.is_ok() && on.as_bool()
}

/// Whether what this window shows is to be noted while it is drawn. If not,
/// what was noted before goes.
pub fn wanted(h: HWND) -> bool {
    let yes = asked_within(key(h), GONE) || reader_runs();
    if !yes {
        SNAPS.with_borrow_mut(|s| s.remove(&key(h)));
    }
    yes
}

/// A reader is going through this window: it stays as it is, though no pointer
/// is on it.
pub fn reading(h: HWND) -> bool {
    asked_within(key(h), READS) && reader_runs()
}

/// What the window shows now. `title`: what it is called itself; `ring`: where
/// the keyboard is (pixels in the window), so that a reader says what is there.
pub fn publish(h: HWND, title: &str, nodes: Vec<Node>, ring: Option<RectF>) {
    let nodes = numbered(nodes);
    let focus = ring.and_then(|r| at_ring(&nodes, r));
    let new = Rc::new(Snap { title: title.into(), nodes, focus });
    let old = SNAPS.with_borrow_mut(|s| s.insert(key(h), new.clone()));
    if !asked_within(key(h), GONE) {
        return;
    }
    // Whoever has just asked for the first time gets all of it anyway.
    if old.as_ref().is_some_and(|o| !o.ids().eq(new.ids())) {
        provider::changed(key(h));
    }
    if let Some(id) = new.focus.filter(|id| old.is_none_or(|o| o.focus != Some(*id))) {
        provider::focused(key(h), id);
    }
}

/// The thing the ring is around: its place is that of what can be pressed.
fn at_ring(nodes: &[(i32, Node)], ring: RectF) -> Option<i32> {
    let near = |a: f32, b: f32| (a - b).abs() < 1.5;
    let is = |n: &Node| n.role != Role::Text && near(n.rect.x, ring.x) && near(n.rect.y, ring.y) && near(n.rect.w, ring.w) && near(n.rect.h, ring.h);
    nodes.iter().rfind(|(_, n)| is(n)).map(|(i, _)| *i)
}

/// Gives each thing a number that it keeps as long as it is there, also while
/// it moves: a reader comes back with it.
fn numbered(nodes: Vec<Node>) -> Vec<(i32, Node)> {
    let mut out: Vec<(i32, Node)> = Vec::with_capacity(nodes.len());
    for n in nodes {
        let mut id = number_of(&n);
        while out.iter().any(|(i, _)| *i == id) {
            id = id % i32::MAX + 1;
        }
        out.push((id, n));
    }
    out
}

fn number_of(n: &Node) -> i32 {
    // FNV-1a. A text is known by its place: the time and the song's position
    // are others every second, and still the same thing.
    let mut h: u32 = 0x811C_9DC5;
    let mut eat = |b: u8| h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    match n.role {
        Role::Text => [1u8].into_iter().chain((n.rect.x as i32).to_le_bytes()).chain((n.rect.y as i32).to_le_bytes()).for_each(&mut eat),
        _ if let Some(known) = &n.known => [4u8].into_iter().chain(known.bytes()).for_each(&mut eat),
        Role::Slider(_) | Role::Edit { .. } => [2u8].into_iter().chain(n.name.bytes()).for_each(&mut eat),
        Role::Button | Role::Choice(_) | Role::Switch(_) => [3u8].into_iter().chain(n.name.bytes()).for_each(&mut eat),
    }
    (h >> 1).max(1) as i32
}

/// WM_GETOBJECT, asked by UI Automation: whether the window has to be drawn
/// once more before there is anything to answer with.
pub fn comes(h: HWND, lp: LPARAM) -> bool {
    if !provider::is_question(lp) {
        return false;
    }
    let new = SNAPS.with_borrow(|s| !s.contains_key(&key(h)));
    note_question(key(h));
    new
}

/// The answer to WM_GETOBJECT; `None`: Windows' own.
pub fn answer(h: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !provider::is_question(lp) {
        return None;
    }
    note_question(key(h));
    provider::answer(h, wp, lp)
}

/// Says something that nobody would come upon in time, such as a popup.
pub fn announce(h: HWND, words: impl FnOnce() -> String) {
    if reader_runs() {
        let words = words();
        if !words.is_empty() {
            provider::announce(key(h), &words);
        }
    }
}

/// What a window tells, for tests: the numbers and the names. Nothing, if nobody has
/// asked.
#[cfg(test)]
pub fn told(h: HWND) -> Vec<(i32, String)> {
    snap(key(h)).nodes.iter().map(|(i, n)| (*i, n.name.clone())).collect()
}

/// Somebody asks, for tests.
#[cfg(test)]
pub fn ask(h: HWND) {
    note_question(key(h));
}

/// The window is about to go.
pub fn forget(h: HWND) {
    let known = SNAPS.with_borrow_mut(|s| s.remove(&key(h))).is_some() | ASKED.with_borrow_mut(|a| a.remove(&key(h))).is_some();
    if known {
        provider::forget(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, role: Role, x: f32) -> Node {
        Node { name: name.into(), known: None, role, rect: RectF { x, y: 0.0, w: 10.0, h: 10.0 }, act: Act::Nothing }
    }

    #[test]
    fn a_thing_keeps_its_number_while_it_moves_or_is_switched() {
        let ids = |nodes: Vec<Node>| numbered(nodes).into_iter().map(|(i, _)| i).collect::<Vec<_>>();
        let first = ids(vec![node("Wi-Fi", Role::Switch(true), 0.0), node("Next", Role::Button, 20.0)]);
        let later = ids(vec![node("New", Role::Button, 0.0), node("Next", Role::Button, 60.0), node("Wi-Fi", Role::Switch(false), 90.0)]);
        assert_eq!((later[1], later[2]), (first[1], first[0]));
        // Two of the same name are still two, and none is the window itself.
        let twins = ids(vec![node("Remove", Role::Button, 0.0), node("Remove", Role::Button, 0.0)]);
        assert!(twins[0] != twins[1] && twins.iter().all(|i| *i > 0));
        // A clock goes on without being another thing every time.
        assert_eq!(ids(vec![node("8:45", Role::Text, 5.0)]), ids(vec![node("8:46", Role::Text, 5.0)]));
        // Nor a button whose name says how it stands.
        let mail = |name: &str, x| Node { known: Some("mail".into()), ..node(name, Role::Button, x) };
        assert_eq!(ids(vec![mail("Mail, open", 5.0)]), ids(vec![mail("Mail, 3 unread, open", 9.0)]));
        assert_ne!(ids(vec![mail("Mail", 5.0)]), ids(vec![node("mail", Role::Button, 5.0)]));
    }

    #[test]
    fn the_keyboard_is_on_what_the_ring_is_around_and_on_no_text() {
        let nodes = numbered(vec![node("Next", Role::Button, 0.0), node("8:45", Role::Text, 20.0), node("Volume", Role::Slider(0.5), 40.0)]);
        let at = |x: f32| at_ring(&nodes, RectF { x, y: 0.0, w: 10.0, h: 10.0 });
        assert_eq!((at(0.4), at(20.0), at(40.0), at(70.0)), (Some(nodes[0].0), None, Some(nodes[2].0), None));
    }

    #[test]
    fn without_a_question_nothing_is_kept() {
        let h = HWND(0x7777 as *mut _);
        if reader_runs() {
            return eprintln!("a screen reader runs here");
        }
        assert!(!wanted(h));
        // A question that isn't UI Automation's (older tools ask all windows).
        assert!(!comes(h, LPARAM(-4)) && answer(h, WPARAM(0), LPARAM(-4)).is_none() && !wanted(h));
        assert!(comes(h, LPARAM(-25)), "nothing is known yet");
        assert!(wanted(h));
        publish(h, "Island", vec![node("Next", Role::Button, 0.0)], None);
        assert!(!comes(h, LPARAM(-25)) && snap(key(h)).nodes.len() == 1);
        // Nobody has asked for long.
        ASKED.with_borrow_mut(|a| a.clear());
        assert!(!wanted(h) && snap(key(h)).nodes.is_empty());
    }
}
