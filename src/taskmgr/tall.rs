//! What takes the processor's time and the memory, in a small panel above their
//! gauges on the dock (`Tall::Load`): how much in all, and the programs that
//! take the most. What is ended here is ended as in the tab.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::calc::AppRow;
use super::endtask;
use super::panel::{HISTORY, TaskAction, TaskPanel, fmt_mem};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::Load;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, centred};

const W: f32 = 340.0;
const PAD: f32 = 18.0;
const TITLE_H: f32 = 24.0;
const CARD_H: f32 = 80.0;
const HEAD_H: f32 = 28.0;
const ROW_H: f32 = 38.0;
/// How many programs.
const TOP: usize = 6;

/// How large it is, in at most this `room`.
pub fn size(room: (f32, f32)) -> (f32, f32) {
    let h = 2.0 * PAD + TITLE_H + 6.0 + CARD_H + 12.0 + HEAD_H + 6.0 + TOP as f32 * ROW_H;
    (W.min(room.0), h.min(room.1))
}

/// A small share with a digit after the point, or everything would be 0 %.
fn share(percent: f32) -> String {
    if percent < 9.95 { format!("{percent:.1}%") } else { format!("{percent:.0}%") }
}

fn text(size: f32, weight: u16, color: crate::config::Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

impl TaskPanel {
    pub(super) fn draw_load(&mut self, p: &mut Painter, area: RectF, load: Load, hits: &mut Vec<HitRegion>) {
        self.turned_to(load);
        let mut a = Room(area.inset(PAD));
        let (used, all, cpu) = self.sample.as_ref().map_or((0, 0, 0.0), |s| (s.mem_used, s.mem_total, s.cpu));
        let title = a.top(TITLE_H);
        a.top(6.0);
        let card = a.top(CARD_H);
        a.top(12.0);
        parts::card(p, card);
        match load {
            Load::Memory => {
                let words = if all > 0 { format!("{} / {}", fmt_mem(used), fmt_mem(all)) } else { String::new() };
                parts::title(p, title, tr("Memory"), &words);
                let v = if all > 0 { used as f32 / all as f32 } else { 0.0 };
                let mut c = Room(room::inset(card, 16.0, 0.0));
                parts::dial(p, c.left(56.0), 24.0, 6.0, v, p.theme.load(v), p.theme.load_track(v));
                c.left(16.0);
                let mid = card.y + card.h / 2.0;
                p.text(&format!("{:.0}%", v * 100.0), RectF { y: mid - 25.0, h: 32.0, ..c.0 }, &text(26.0, 600, p.theme.text));
                p.text(tr("in use"), RectF { y: mid + 7.0, h: 18.0, ..c.0 }, &text(12.5, 400, p.theme.dim()));
            }
            Load::Cpu => {
                parts::title(p, title, tr("Processor"), "");
                let mut c = Room(room::inset(card, 14.0, 12.0));
                p.text(&format!("{cpu:.0}%"), c.left(86.0), &text(26.0, 600, p.theme.text));
                p.area_chart(&self.hist.cpu.points(100.0), HISTORY, RectF { w: c.0.w - 3.0, ..c.0 }, p.theme.load(cpu / 100.0));
            }
        }
        let mut head = Room(a.top(HEAD_H));
        a.top(6.0);
        let word = tr("Task Manager");
        let w = parts::button_width(p, None, word).min(area.w * 0.5);
        let all = head.right(w);
        parts::button(p, all, Kind::Quiet, None, word);
        hits.push(HitRegion { rect: all, action: Action::Task(TaskAction::All), drag: false });
        p.text(if load == Load::Cpu { tr("Works the hardest") } else { tr("Takes the most memory") }, head.0, &text(12.5, 600, p.theme.dim()));
        let Some(s) = self.sample.as_ref() else {
            return p.text(tr("Measuring\u{2026}"), a.top(ROW_H), &text(13.0, 400, p.theme.faint()));
        };
        for row in s.apps.iter().take(TOP) {
            let r = a.top(ROW_H);
            if r.h >= ROW_H {
                self.draw_app(p, r, row, load, hits);
            }
        }
    }

    fn draw_app(&self, p: &mut Painter, r: RectF, row: &AppRow, load: Load, hits: &mut Vec<HitRegion>) {
        let mut a = Room(r);
        self.draw_picture(p, centred(a.left(26.0), 24.0, 24.0), row);
        a.left(10.0);
        let name = text(13.0, 400, p.theme.text);
        if endtask::target(&self.end) == Some(row.key.as_str()) {
            self.draw_end_controls(p, &mut a, 30.0, hits);
            return p.text(&row.display, a.0, &name);
        }
        // The sign stands at the edge of what is above it, its light a little over.
        let end = centred(a.right(20.0), 26.0, 26.0);
        a.right(6.0);
        let value = if load == Load::Cpu { share(row.cpu) } else { fmt_mem(row.mem) };
        p.text(&value, a.right(70.0), &TextStyle { align: Align::Right, ..text(12.5, 600, p.theme.text) });
        a.right(6.0);
        p.text(&row.display, a.0, &name);
        self.draw_end(p, end, row, hits);
    }
}

#[cfg(test)]
mod tests {
    use super::super::endtask::{EndEvent, end_step};
    use super::super::panel::tests::{dress, made_up};
    use super::*;
    use crate::panels::{Panel, Tall};
    use crate::ui::painter::shot;

    #[test]
    fn it_is_as_large_as_smooths_and_never_higher_than_the_screen() {
        assert_eq!(size((1920.0, 1000.0)), (340.0, 420.0));
        assert_eq!(size((300.0, 260.0)), (300.0, 260.0));
        assert_eq!((share(0.04), share(6.24), share(9.96), share(83.4)), ("0.0%".into(), "6.2%".into(), "10%".into(), "83%".into()));
    }

    #[test]
    fn the_programs_can_be_ended_from_here_after_a_question() {
        let mut t = made_up();
        let draw = |t: &mut TaskPanel, load| {
            let mut hits = Vec::new();
            shot::take("tall-load", 340, 420, |p| t.draw_tall(p, RectF { x: 0.0, y: 0.0, w: 340.0, h: 420.0 }, Tall::Load(load), &mut hits));
            assert!(hits.iter().all(|h| h.rect.x >= 0.0 && h.rect.x + h.rect.w <= 340.0 && h.rect.y + h.rect.h <= 420.0));
            hits.into_iter().map(|h| h.action).collect::<Vec<_>>()
        };
        let all = draw(&mut t, Load::Cpu);
        let ends = all.iter().filter(|a| matches!(a, Action::Task(TaskAction::End(_)))).count();
        assert_eq!(ends, 4, "six programs, one an administrator's and one Windows' own");
        assert!(all.contains(&Action::Task(TaskAction::All)));
        t.end = end_step(&t.end, EndEvent::Request("music".into()), 0);
        let asked = draw(&mut t, Load::Memory);
        assert!(asked.contains(&Action::Task(TaskAction::ConfirmEnd)) && asked.contains(&Action::Task(TaskAction::Cancel)));
        assert_eq!(t.tall, Some(Load::Memory));
        // Before the first reading there is nothing to end.
        let none = draw(&mut TaskPanel::new(), Load::Cpu);
        assert_eq!(none, [Action::Task(TaskAction::All)]);
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_tall_load() {
        shot::language();
        for (name, load, ends) in [("cpu", Load::Cpu, false), ("memory", Load::Memory, false), ("memory-end", Load::Memory, true)] {
            let mut t = made_up();
            if ends {
                t.end = end_step(&t.end, EndEvent::Request("music".into()), 0);
            }
            let (w, h) = t.tall_size(Tall::Load(load), (1920.0, 1000.0)).unwrap();
            shot::tall(&format!("tall-{name}"), w, h, |p, area| {
                dress(&mut t, p);
                t.draw_tall(p, area, Tall::Load(load), &mut Vec::new());
            });
        }
    }
}
