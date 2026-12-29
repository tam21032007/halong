//! Screen time in a small panel above its gauge on the dock
//! (`Tall::ScreenTime`): one day, the week it is in as bars, and the apps used
//! the longest. The tab has months, years and the time in the background too.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::panel::{GLYPH_BACK, GLYPH_ON, OTHERS, TimeAction, TimePanel};
use super::{Used, short_time_text, time_text};
use crate::calendar::dates::Day;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::room::{Room, centred, columns};

const W: f32 = 350.0;
const PAD: f32 = 18.0;
const HEAD_H: f32 = 34.0;
const TOTAL_H: f32 = 60.0;
const CHART_H: f32 = 118.0;
const ROW_H: f32 = 38.0;
const TOP: usize = 6;
/// Nothing is as good as an hour: a few minutes don't fill a bar.
const LEAST_MOST: u64 = 3_600_000;

/// How large it is, in at most this `room`.
pub fn size(room: (f32, f32)) -> (f32, f32) {
    let h = 2.0 * PAD + HEAD_H + 6.0 + TOTAL_H + CHART_H + 8.0 + TOP as f32 * ROW_H;
    (W.min(room.0), h.min(room.1))
}

fn text(size: f32, weight: u16, color: crate::config::Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

impl TimePanel {
    pub(super) fn draw_above(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.see();
        let press = |rect: RectF, a: TimeAction| HitRegion { rect, action: Action::Time(a), drag: false };
        let mut a = Room(area.inset(PAD));
        let mut head = Room(a.top(HEAD_H));
        a.top(6.0);
        for (glyph, by, name) in [(GLYPH_ON, 1, tr("Next")), (GLYPH_BACK, -1, tr("Previous"))] {
            let r = centred(head.right(30.0), 28.0, 28.0);
            if self.span.can_move(by, self.first, self.today) {
                parts::icon_button(p, r, glyph);
                p.call(r, name, None);
                hits.push(press(r, TimeAction::Move(by)));
            }
        }
        p.text(tr("Screen time"), head.0, &text(15.0, 600, p.theme.text));
        let days = self.span.days(self.today);
        let mut total = Room(a.top(TOTAL_H));
        // Older days are still being read: their sum would pass for all of it.
        let words = if self.waiting() { "\u{2026}".into() } else { short_time_text(self.history.total(days.clone())) };
        // Higher than its line: letters reach below it in some languages.
        let line = total.top(34.0);
        p.text(&words, RectF { y: line.y - 4.0, h: line.h + 8.0, ..line }, &text(28.0, 600, p.theme.text));
        total.top(1.0);
        p.text(&self.span.text(self.today), total.top(18.0), &text(12.5, 400, p.theme.dim()));

        let chart = a.top(CHART_H);
        a.top(8.0);
        let week: Vec<i64> = self.span.chart().collect();
        let of = |d: i64| self.history.total(d..=d);
        let most = week.iter().map(|d| of(*d)).max().unwrap_or(0).max(LEAST_MOST) as f32;
        for (d, r) in week.iter().copied().zip(columns(chart, week.len(), 8.0)) {
            let on = days.contains(&d);
            let bar = RectF { x: r.x + 4.0, w: r.w - 8.0, h: r.h - 24.0, ..r };
            p.round_rect(bar, 8.0, p.theme.card());
            let part = of(d) as f32 / most;
            if part > 0.0 {
                let h = (bar.h * part).max(8.0);
                let ink = if on { p.theme.accent } else { p.theme.accent.alpha(OTHERS) };
                p.round_rect(RectF { y: bar.y + bar.h - h, h, ..bar }, 8.0, ink);
            }
            let (weight, ink) = if on { (600, p.theme.text) } else { (400, p.theme.faint()) };
            let name = Day::from_number(d).text("ddd");
            p.text(name.trim_end_matches('.'), RectF { x: r.x - 4.0, y: r.y + r.h - 19.0, w: r.w + 8.0, h: 16.0 }, &TextStyle { align: Align::Center, ..text(11.0, weight, ink) });
            p.light_as(r, 9.0);
            p.call(r, &format!("{}: {}", Day::from_number(d).text("dddd"), time_text(of(d))), Some(on));
            hits.push(press(r, TimeAction::Day(d)));
        }
        if self.waiting() {
            return;
        }
        let apps = self.history.apps(days);
        if apps.is_empty() {
            return p.text(tr("Nothing recorded that day"), a.top(ROW_H), &text(13.0, 400, p.theme.faint()));
        }
        for Used { name, front, .. } in apps.iter().take(TOP) {
            let mut r = Room(a.top(ROW_H));
            if r.0.h < ROW_H - 0.5 {
                break;
            }
            self.draw_icon(p, centred(r.left(26.0), 24.0, 24.0), name);
            r.left(10.0);
            let time = TextStyle { align: Align::Right, ..text(12.5, 600, p.theme.text) };
            let words = time_text(*front);
            let w = p.text_width(&words, &time).ceil() + 1.0;
            p.text(&words, r.right(w), &time);
            r.right(8.0);
            p.text(name, r.0, &text(13.0, 400, p.theme.text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::panel::tests::filled;
    use super::*;
    use crate::panels::{Panel, Tall};
    use crate::ui::painter::shot;

    #[test]
    fn it_is_as_large_as_smooths() {
        assert_eq!(size((1920.0, 1000.0)), (350.0, 490.0));
        assert_eq!(size((1280.0, 300.0)).1, 300.0);
    }

    #[test]
    fn each_day_of_the_week_can_be_looked_at() {
        let mut hits = Vec::new();
        let mut today = 0;
        shot::take("tall-screentime", 350, 490, |p| {
            let mut t = filled(p);
            today = t.today;
            t.draw_tall(p, RectF { x: 0.0, y: 0.0, w: 350.0, h: 490.0 }, Tall::ScreenTime, &mut hits);
        });
        let acts: Vec<TimeAction> = hits.iter().filter_map(|h| if let Action::Time(a) = &h.action { Some(a.clone()) } else { None }).collect();
        assert!(acts.contains(&TimeAction::Move(-1)) && !acts.contains(&TimeAction::Move(1)), "there is no day after today");
        assert_eq!(acts.iter().filter(|a| matches!(a, TimeAction::Day(_))).count(), 7);
        assert!(acts.contains(&TimeAction::Day(today)) && hits.iter().all(|h| h.rect.x >= 0.0 && h.rect.x + h.rect.w <= 350.0));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_tall_screentime() {
        shot::language();
        let (w, h) = size((1920.0, 1000.0));
        for (name, back) in [("today", 0), ("before", 2)] {
            shot::tall(&format!("tall-screentime-{name}"), w, h, |p, area| {
                let mut t = filled(p);
                if back > 0 {
                    t.span = t.span.picked(t.today - back);
                }
                t.draw_tall(p, area, Tall::ScreenTime, &mut Vec::new());
            });
        }
    }
}
