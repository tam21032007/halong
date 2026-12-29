//! The dock for screen readers (`access`): each of its parts by name, and an app's with
//! what its button shows else. A part keeps its number for them as long as it is there,
//! whatever its name says meanwhile, and nothing is said unasked.

use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;

use super::bar::{BarHit, TaskCell};
use super::hide::Place;
use super::{Host, clock};
use crate::access::{self, Act, Node, Role};
use crate::i18n::{tr, trf};
use crate::layout::{RectF, RectI};

/// One line of what a tip has on several, or nothing.
fn line(words: &str) -> String {
    words.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(", ")
}

/// A part on the screen in the window's own pixels, `origin` being where that
/// starts.
fn inside(r: RectI, origin: (i32, i32)) -> RectF {
    RectF { x: (r.left - origin.0) as f32, y: (r.top - origin.1) as f32, w: r.width() as f32, h: r.height() as f32 }
}

/// What an app's button shows beside its icon, in words: the number on it, or else that
/// it is lit because something wants to be looked at, and whether the app is open or in
/// front. Where the keyboard is, is something else (`publish`'s ring).
fn stands(t: &TaskCell) -> Vec<String> {
    let mut out = Vec::new();
    match &t.badge {
        Some(n) => out.push(trf("{} unread", &[n])),
        // It may be anything: a message, a question, an agent that waits.
        None if t.flashing => out.push(tr("wants attention").into()),
        None => {}
    }
    if t.active {
        out.push(tr("in front").into());
    } else if t.running {
        out.push(tr("open").into());
    }
    out
}

/// A window's parts for whoever asks. One that is out of sight has none: they can't be
/// pressed there. `ring`: where the keyboard is.
fn publish(hwnd: HWND, out: bool, parts: impl FnOnce() -> Vec<Node>, ring: Option<RectF>) {
    if access::wanted(hwnd) {
        access::publish(hwnd, tr("Taskbar"), if out { parts() } else { Vec::new() }, ring);
    }
}

impl Host {
    /// What dock `i` shows, as it was just drawn. Tucked away it shows nothing.
    pub(super) fn tell_readers(&self, i: usize) {
        let Some(bar) = self.bars.get(i) else { return };
        let mut origin = POINT::default();
        let _ = unsafe { ClientToScreen(bar.hwnd, &mut origin) };
        let place = |part: BarHit| Some(inside(bar.part_on_screen(part)?, (origin.x, origin.y)));
        let parts = || {
            let node = |(_, part): &(RectF, BarHit)| {
                let rect = place(*part)?;
                let (name, known) = (self.part_name(i, *part), Some(format!("{:?}", self.name_of(i, Some(*part)))));
                Some(Node { name, known, role: Role::Button, rect, act: Act::Click(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0) })
            };
            bar.hits.iter().filter_map(node).collect()
        };
        publish(bar.hwnd, bar.hiding.place() == Place::Out, parts, self.ringed(i).and_then(place));
    }

    /// The same words as in its tip, and what only the eye sees else.
    fn part_name(&self, i: usize, part: BarHit) -> String {
        let name = match part {
            BarHit::Task(g) => {
                let cell = self.bars[i].scene.as_ref().and_then(|s| s.tasks.get(g));
                std::iter::once(self.task_tip(i, g)).chain(cell.map(stands).unwrap_or_default()).collect::<Vec<_>>().join(", ")
            }
            BarHit::Tray(k) => self.tray_view.shown.get(k).map(|ic| line(&ic.tip)).unwrap_or_default(),
            BarHit::Start => tr("Start").into(),
            BarHit::Search => tr("Search").into(),
            BarHit::Chevron | BarHit::TrayMore => tr("Show hidden icons").into(),
            BarHit::More => tr("More apps").into(),
            BarHit::Bin => tr("Recycle Bin").into(),
            BarHit::Mic if self.mic == Some(true) => tr("Microphone is muted").into(),
            BarHit::Mic => tr("Microphone").into(),
            BarHit::Lang => format!("{}, {}", tr("Keyboard language"), self.lang.as_ref().map(|l| l.lang.clone()).unwrap_or_default()),
            BarHit::Battery => match self.battery {
                Some((pct, plugged)) => format!("{} {pct}%, {}", tr("Battery"), if plugged { tr("Plugged in") } else { tr("On battery") }),
                None => tr("Battery").into(),
            },
            BarHit::Net => line(&self.speed_tip(None)),
            BarHit::Sound => tr("Sound").into(),
            BarHit::Quick => tr("Quick settings").into(),
            BarHit::Clock => format!("{}, {}", clock::clock_text().0, clock::long_date()),
            BarHit::Desktop => tr("Show desktop").into(),
            BarHit::Gauge(g) => line(&self.gauge_tip(g)),
            BarHit::Camera => tr("Camera").into(),
        };
        // An app that gave its icon no tip is still something.
        if name.is_empty() { tr("Icon by the clock").into() } else { name }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_is_where_the_window_sees_it_and_its_tip_on_one_line() {
        let r = inside(RectI { left: 900, top: 1030, right: 940, bottom: 1070 }, (800, 1020));
        assert_eq!(r, RectF { x: 100.0, y: 10.0, w: 40.0, h: 40.0 });
        assert_eq!((line("Memory\n 7.1 / 15.7 GB\n").as_str(), line("").as_str()), ("Memory, 7.1 / 15.7 GB", ""));
    }

    fn cell(badge: Option<&str>, flashing: bool) -> TaskCell {
        TaskCell { badge: badge.map(Into::into), flashing, running: true, ..TaskCell::default() }
    }

    fn mail(t: &TaskCell) -> Node {
        let name = std::iter::once("Mail".to_string()).chain(stands(t)).collect::<Vec<_>>().join(", ");
        Node { name, known: Some("App(mail)".into()), role: Role::Button, rect: RectF { x: 5.0, y: 0.0, w: 40.0, h: 40.0 }, act: Act::Nothing }
    }

    /// What readers get for each of these, one after the other.
    fn told(win: isize, all: &[TaskCell]) -> Vec<(i32, String)> {
        let h = HWND(win as *mut _);
        access::ask(h);
        all.iter()
            .map(|t| {
                publish(h, true, || vec![mail(t)], None);
                access::told(h).remove(0)
            })
            .collect()
    }

    #[test]
    fn a_badge_change_keeps_the_same_accessible_app() {
        // The last one: badges are off, and so there is none on the button.
        let all = told(0x6001, &[cell(Some("1"), false), cell(Some("99+"), true), cell(None, false)]);
        assert_eq!(all.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(), ["Mail, 1 unread, open", "Mail, 99+ unread, open", "Mail, open"]);
        assert!(all.iter().all(|(id, _)| *id == all[0].0), "one and the same button: {all:?}");
        let front = TaskCell { active: true, ..cell(None, false) };
        assert_eq!((stands(&front), stands(&TaskCell::default())), (vec!["in front".to_string()], vec![]));
    }

    #[test]
    fn attention_is_read_without_a_numeric_badge() {
        let all = told(0x6002, &[cell(None, true), cell(None, false)]);
        assert_eq!((all[0].1.as_str(), all[1].1.as_str(), all[0].0), ("Mail, wants attention, open", "Mail, open", all[1].0));
    }

    #[test]
    fn tucking_clears_published_buttons() {
        let h = HWND(0x6003 as *mut _);
        access::ask(h);
        let shows = |out: bool| {
            publish(h, out, || vec![mail(&cell(None, false))], None);
            access::told(h)
        };
        let before = shows(true);
        assert_eq!((before.len(), shows(false).len()), (1, 0));
        assert_eq!(shows(true), before, "the same button is back");
    }
}
