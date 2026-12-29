//! The dock for screen readers (`access`): each of its parts by name.

use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;

use super::bar::BarHit;
use super::hide::Place;
use super::{Host, clock};
use crate::access::{self, Act, Node, Role};
use crate::i18n::tr;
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

impl Host {
    /// What dock `i` shows, as it was just drawn. Tucked away it shows nothing.
    pub(super) fn tell_readers(&self, i: usize) {
        let Some(bar) = self.bars.get(i) else { return };
        if !access::wanted(bar.hwnd) {
            return;
        }
        let mut origin = POINT::default();
        let _ = unsafe { ClientToScreen(bar.hwnd, &mut origin) };
        let here = bar.hiding.place() == Place::Out;
        let parts = bar.hits.iter().filter(|_| here).filter_map(|(_, part)| {
            let rect = inside(bar.part_on_screen(*part)?, (origin.x, origin.y));
            let name = self.part_name(i, *part);
            let act = Act::Click(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            Some(Node { name, role: Role::Button, rect, act })
        });
        access::publish(bar.hwnd, tr("Taskbar"), parts.collect(), None);
    }

    /// The same words as in its tip, and what only the eye sees else.
    fn part_name(&self, i: usize, part: BarHit) -> String {
        let name = match part {
            BarHit::Task(g) => {
                let name = self.task_tip(i, g);
                let open = self.bar_groups(i).get(g).is_some_and(|g| !g.windows.is_empty());
                if open { format!("{name}, {}", tr("open")) } else { name }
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
}
