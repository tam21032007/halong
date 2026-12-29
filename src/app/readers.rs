//! The island for screen readers (`access`): what it shows, open and closed.

use super::*;

use crate::access::{self, Act, Node, Role, names};
use crate::ui::hit::is_typing_box;
use crate::ui::painter::Said;

/// The closed island as a whole, or a popup: one button with all its words, or
/// what a click on it does.
fn whole(said: &Said, else_called: &str) -> String {
    let words: Vec<&str> = said.words.iter().map(|(_, s)| s.trim()).filter(|s| !s.is_empty()).collect();
    if words.is_empty() { else_called.into() } else { words.join(", ") }
}

/// What a reader says of a popup as it comes. Not of what a key just did, which
/// readers say themselves.
fn spoken(k: &PopupKind) -> String {
    if k.size() != SizeClass::Popup {
        return String::new();
    }
    let c = popup::popup_content(k);
    [c.title, c.detail].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
}

impl App {
    /// The island as it was just drawn, `width` DIP wide. `typing`: with a cursor
    /// in a box.
    pub(super) fn tell_readers(&self, said: &Said, width: f32, typing: bool) {
        let hwnd = self.hwnd();
        let (s, at) = (self.monitor.scale, island_region(self.target_rect, self.window_rect));
        let px = |r: RectF| {
            let r = if crate::i18n::rtl() { mirror_x(r, width) } else { r };
            RectF { x: at.left as f32 + r.x * s, y: at.top as f32 + r.y * s, w: r.w * s, h: r.h * s }
        };
        let all = RectF { x: at.left as f32, y: at.top as f32, w: at.width() as f32, h: at.height() as f32 };
        let middle = Act::Click(all.x + all.w / 2.0, all.y + all.h / 2.0);
        // Not by a click: closed, the island may let clicks through.
        let toggle = |name: &str| Node { name: name.into(), known: None, role: Role::Button, rect: all, act: Act::Post(WM_HOTKEY, Job::ToggleIsland as usize) };
        // Whoever owns what is drawn has a name for it: Home shows others' things.
        let own = |a: &Action| self.panels.iter().find_map(|p| p.said(a));
        let nodes = if self.size == SizeClass::Expanded {
            let mut nodes = names::nodes(names::island(&self.hits, Some(self.panels[self.active].id()), &own), said, px);
            nodes.push(toggle(tr("Close the island")));
            nodes
        } else if self.size.is_popup() && self.hits.is_empty() {
            let clicks = takes_click(self.popups.showing());
            vec![Node { name: whole(said, ""), known: None, role: if clicks { Role::Button } else { Role::Text }, rect: all, act: if clicks { middle } else { Act::Nothing } }]
        } else if self.size.is_popup() {
            names::nodes(names::island(&self.hits, None, &own), said, px)
        } else if self.idle_hidden() {
            Vec::new()
        } else {
            let says = whole(said, "");
            // The timer's pause.
            let mut nodes = names::nodes(names::island(&self.hits, None, &own), said, px);
            nodes.push(toggle(tr("Open the island")));
            if !says.is_empty() {
                nodes.insert(0, Node { name: says, known: None, role: Role::Text, rect: all, act: Act::Nothing });
            }
            nodes
        };
        access::publish(hwnd, tr("Island"), nodes, self.keyboard_at(typing).map(px));
    }

    /// Where the keyboard is on the open island: the ring, or the box that is
    /// typed into where there is only one.
    fn keyboard_at(&self, typing: bool) -> Option<RectF> {
        let mut boxes = self.hits.iter().filter(|h| typing && is_typing_box(&h.action)).map(|h| h.rect);
        let only = boxes.next().filter(|_| boxes.next().is_none());
        self.ring_at().or(only)
    }

    /// A popup has come: a reader is told, as nobody would find it in time.
    pub(super) fn say_popup(&self, k: &PopupKind) {
        access::announce(self.hwnd(), || spoken(k));
    }

    /// The island stays open though the pointer is elsewhere: for whoever just
    /// opened it with a key, and for a reader that goes through it.
    pub(super) fn stays_open(&self) -> bool {
        held_open(self.held_until, Self::now_ms()) || access::reading(self.hwnd()) || crate::ui::menu::owner() == Some(self.hwnd().0 as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_popup_is_said_whole_and_the_volume_not_at_all() {
        let k = PopupKind::Reminder { what: "Dentist".into(), when: "10:00".into() };
        assert_eq!(spoken(&k), "Dentist, 10:00");
        assert_eq!(spoken(&PopupKind::Volume { level: 0.4, muted: false }), "");
        assert_eq!(spoken(&PopupKind::Caps(true)), "");
    }

    #[test]
    fn the_closed_island_is_called_by_what_stands_on_it() {
        let r = RectF { x: 0.0, y: 0.0, w: 1.0, h: 1.0 };
        let said = Said { words: vec![(r, "14:05".into()), (r, " ".into()), (r, "Mon 3".into())], ..Default::default() };
        assert_eq!((whole(&said, "x"), whole(&Said::default(), "x")), ("14:05, Mon 3".into(), "x".into()));
    }
}
