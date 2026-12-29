//! The day on Home: the week, or the whole month once its name was clicked, what
//! is on the chosen day, and a box to add to it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::*;
use crate::ui::parts::{self, Kind};

const HEAD: f32 = 34.0;
const NAMES: f32 = 22.0;
const WEEK: f32 = 40.0;
/// Between the days and the day's list, and between that and the box.
const FREE: f32 = 8.0;
const ENTRY: f32 = 40.0;
const FIELD: f32 = 40.0;
/// At most so many entries, and so many where there is little room.
const MOST: usize = 4;
const LEAST: usize = 2;
const DAY: f32 = 36.0;
const DAY_CORNER: f32 = 12.0;
const KEY: f32 = 28.0;
const GLYPH_UNFOLD: char = '\u{E70D}';
const GLYPH_FOLD: char = '\u{E70E}';

/// The weeks that show, each with its seven days: that of `picked`, or all of its
/// month.
pub(super) fn weeks(picked: Day, starts: u8, unfolded: bool) -> Vec<[Day; 7]> {
    let month = Month::of(picked);
    let all = month.grid(starts);
    let rows = all.chunks_exact(7).map(|w| std::array::from_fn(|i| w[i]));
    if unfolded { rows.filter(|w: &[Day; 7]| w.iter().any(|d| Month::of(*d) == month)).collect() } else { rows.filter(|w: &[Day; 7]| w.contains(&picked)).take(1).collect() }
}

/// The day a click on an arrow goes to: a week on, or with the month open the
/// same day of the next one, or its last.
pub(super) fn step(picked: Day, by: i32, unfolded: bool) -> Day {
    if !unfolded {
        return Day::from_number(picked.number() + 7 * i64::from(by));
    }
    let to = Month::of(picked).moved(by);
    let last = Day::from_number(to.moved(1).first().number() - 1).day;
    if to == Month::of(picked) { picked } else { Day { day: picked.day.min(last), ..to.first() } }
}

/// How high the list of a day with `n` entries is, of which no more than `most`
/// show. An empty one says so.
fn list_height(n: usize, most: usize) -> f32 {
    n.clamp(1, most) as f32 * ENTRY
}

impl CalendarPanel {
    pub(super) fn height_at_home(&self, most: usize) -> f32 {
        let rows = weeks(self.picked, self.week_starts, self.unfolded).len();
        HEAD + NAMES + rows as f32 * WEEK + FREE + list_height(self.entries(self.picked).len(), most) + FREE + FIELD
    }

    pub(super) fn full_height(&self) -> f32 {
        self.height_at_home(MOST)
    }

    pub(super) fn least_height(&self) -> f32 {
        self.height_at_home(LEAST)
    }

    pub(super) fn draw_at_home(&mut self, p: &mut Painter, a: RectF, hits: &mut Vec<HitRegion>) {
        let today = Day::today();
        let mut y = a.y;
        self.draw_title(p, RectF { h: HEAD, ..a }, today, hits);
        y += HEAD;
        let weeks = weeks(self.picked, self.week_starts, self.unfolded);
        let cell = |i: usize, y: f32, h: f32| RectF { x: a.x + i as f32 * a.w / 7.0, y, w: a.w / 7.0, h };
        let faint = p.theme.faint();
        for (i, d) in weeks.first().iter().flat_map(|w| w.iter().enumerate()) {
            p.text(d.text("ddd").trim_end_matches('.'), cell(i, y, NAMES), &TextStyle { size: 11.5, color: faint, align: Align::Center, ..TextStyle::default() });
        }
        y += NAMES;
        for week in &weeks {
            for (i, d) in week.iter().enumerate() {
                let c = cell(i, y, WEEK);
                let mark = RectF { x: (c.x + (c.w - DAY) / 2.0).round(), y: y + (WEEK - DAY) / 2.0, w: DAY, h: DAY };
                self.draw_cell(p, mark, DAY_CORNER, 13.5, *d, today, !self.unfolded || Month::of(*d) == Month::of(self.picked), hits);
                let on = Some(*d == self.picked);
                p.call(mark, &d.text("dddd d MMMM"), on);
            }
            y += WEEK;
        }
        y += FREE;
        let foot = RectF { y: a.y + a.h - FIELD, h: FIELD, ..a };
        let entries = self.entries(self.picked);
        let rows = (((foot.y - FREE - y) / ENTRY).round() as usize).max(1);
        self.pointed.begin();
        if entries.is_empty() {
            let dim = p.theme.dim();
            p.text(tr("Nothing planned"), RectF { x: a.x + 4.0, y, w: a.w - 8.0, h: ENTRY }, &TextStyle { size: 13.0, color: dim, ..TextStyle::default() });
        }
        let time_w = time_width(p, &entries);
        for (i, e) in entries.iter().take(rows).enumerate() {
            let r = RectF { y: y + 2.0 + i as f32 * ENTRY, h: ENTRY - 4.0, ..a };
            let on = self.pointed.row(r);
            let more = entries.len() - rows.min(entries.len());
            draw_entry(p, r, e, None, time_w, on, if i + 1 == rows { more } else { 0 }, hits);
        }
        self.draw_write(p, foot, hits);
    }

    fn draw_title(&self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let (ink, dim) = (p.theme.text, p.theme.dim());
        let mut end = r.x + r.w;
        for (glyph, by) in [(GLYPH_ON, 1), (GLYPH_BACK, -1)] {
            end -= 30.0;
            let b = RectF { x: end + 1.0, y: r.y + (r.h - KEY) / 2.0, w: KEY, h: KEY };
            parts::icon_button(p, b, glyph);
            p.call(b, if by > 0 { tr("Later") } else { tr("Earlier") }, None);
            hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Step(by)), drag: false });
        }
        if self.picked != today {
            let w = parts::button_width(p, None, tr("Today")) - 6.0;
            end -= w + 4.0;
            let b = RectF { x: end, y: r.y + 3.0, w, h: r.h - 6.0 };
            parts::button(p, b, Kind::Normal, None, tr("Today"));
            hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Today), drag: false });
        }
        let st = TextStyle { size: 14.0, weight: 600, color: ink, ..TextStyle::default() };
        let name = crate::home::hello::month_name(Month::of(self.picked));
        let w = (p.text_width(&name, &st).ceil() + 1.0).min(end - r.x - 34.0);
        let b = RectF { x: r.x - 4.0, y: r.y + 3.0, w: w + 32.0, h: r.h - 6.0 };
        p.light_as(b, 9.0);
        p.text(&name, RectF { w, ..r }, &st);
        p.icon(if self.unfolded { GLYPH_FOLD } else { GLYPH_UNFOLD }, RectF { x: r.x + w + 6.0, w: 14.0, ..r }, 10.0, dim);
        p.call(b, tr("Whole month"), Some(self.unfolded));
        hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Unfold), drag: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: Day = Day { year: 2026, month: 12, day: 29 };

    #[test]
    fn the_week_of_the_day_shows_or_all_weeks_of_its_month() {
        let one = weeks(D, 0, false);
        assert_eq!((one.len(), one[0][0], one[0][6]), (1, Day { day: 28, ..D }, Day { year: 2027, month: 1, day: 3 }));
        assert_eq!(weeks(D, 0, true).len(), 5);
        assert_eq!(weeks(Day { year: 2027, month: 2, day: 1 }, 0, true).len(), 4, "a February that begins on a Monday");
        assert_eq!(weeks(Day { year: 2027, month: 5, day: 9 }, 0, true).len(), 6);
        // Weeks from Sunday on.
        assert_eq!(weeks(D, 6, false)[0][0], Day { day: 27, ..D });
    }

    #[test]
    fn an_arrow_goes_a_week_or_a_month_and_never_past_its_end() {
        assert_eq!(step(D, 1, false), Day { year: 2027, month: 1, day: 5 });
        assert_eq!(step(D, -1, false), Day { day: 22, ..D });
        assert_eq!(step(Day { day: 31, ..D }, 2, true), Day { year: 2027, month: 2, day: 28 });
        assert_eq!(step(D, -1, true), Day { month: 11, ..D });
    }

    #[test]
    fn a_full_day_shows_four_and_says_how_many_more() {
        let mut c = CalendarPanel::bare();
        c.picked = D;
        assert_eq!(c.full_height(), 34.0 + 22.0 + 40.0 + 8.0 + 40.0 + 8.0 + 40.0);
        for i in 0..6 {
            c.reminders.add("Tea", D.number() * DAY_MIN + 600 + i);
        }
        assert_eq!(c.full_height() - c.least_height(), 80.0);
        c.unfolded = true;
        assert_eq!(c.full_height(), 34.0 + 22.0 + 200.0 + 8.0 + 160.0 + 8.0 + 40.0);
        crate::ui::painter::shot::take("calendar-home", 420, 500, |p| {
            let mut hits = Vec::new();
            c.draw_at_home(p, RectF { x: 0.0, y: 0.0, w: 420.0, h: c.full_height() }, &mut hits);
            let n = |f: &dyn Fn(&CalAction) -> bool| hits.iter().filter(|h| matches!(&h.action, Action::Cal(a) if f(a))).count();
            assert_eq!((n(&|a| matches!(a, CalAction::Pick(_))), n(&|a| matches!(a, CalAction::Remove(..)))), (35, 4));
            assert!(hits.iter().all(|h| h.rect.y + h.rect.h <= c.full_height() + 0.01));
        });
    }
}
