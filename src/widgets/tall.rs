//! What the Widgets tab knows, in small panels above the dock's gauges
//! (`Tall::{Weather, Drives, Traffic, GitHub}`).
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::drives::Drive;
use super::github;
use super::panel::{LIKELY, Typing, WidgetAction, WidgetsPanel, hour_text, shade, style, today};
use super::sky;
use super::traffic::{self, POINTS};
use super::weather::{self, Report, degrees, wind};
use crate::calendar::dates::week_start;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::Tall;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, columns};

const PAD: f32 = 18.0;
const TITLE_H: f32 = 24.0;
/// A drive, with the gap to the next, and the button below them.
const DRIVE_H: f32 = 72.0;
/// The days shown, today among them, and the steps of two hours.
const DAYS: usize = 5;
const HOURS: usize = 7;
/// As many weeks of GitHub as fit.
const WEEKS: i64 = 24;
const CELL_GAP: f32 = 3.0;

const GLYPH_EDIT: char = '\u{E70F}';

/// How large the panel of `what` is, in at most this `room`; `None`: that is none
/// of these.
pub fn size(what: Tall, drives: usize, room: (f32, f32)) -> Option<(f32, f32)> {
    let (w, h) = match what {
        Tall::Weather => (400.0, 376.0),
        Tall::Drives => (330.0, 2.0 * PAD + TITLE_H + 10.0 + drives.max(1) as f32 * DRIVE_H + 40.0),
        Tall::Traffic => (340.0, 282.0),
        Tall::GitHub => (400.0, 260.0),
        _ => return None,
    };
    Some((f32::min(w, room.0), f32::min(h, room.1)))
}

fn press(rect: RectF, a: WidgetAction) -> HitRegion {
    HitRegion { rect, action: Action::Widget(a), drag: false }
}

fn right(st: TextStyle) -> TextStyle {
    TextStyle { align: Align::Right, ..st }
}

fn mid(st: TextStyle) -> TextStyle {
    TextStyle { align: Align::Center, ..st }
}

impl WidgetsPanel {
    pub(super) fn draw_above(&mut self, p: &mut Painter, area: RectF, what: Tall, hits: &mut Vec<HitRegion>) {
        if self.tall.replace(what) != Some(what) {
            self.ask_github();
        }
        let a = area.inset(PAD);
        match what {
            Tall::Weather => self.draw_forecast(p, a, hits),
            Tall::Drives => draw_drives(p, a, &self.drives, hits),
            Tall::Traffic => draw_traffic(p, a, &traffic::look()),
            Tall::GitHub => self.draw_weeks(p, a, hits),
            _ => {}
        }
    }

    fn draw_forecast(&self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if !self.choices.is_empty() {
            return self.draw_places(p, area, p.theme, hits);
        }
        let Some(w) = self.report.as_ref().filter(|_| !self.typing(Typing::Place)) else {
            // In its middle, with a box for the town.
            let h = 150.0;
            return self.draw_ask(p, RectF { y: area.y + (area.h - h) / 2.0, h, ..area }, p.theme, hits);
        };
        self.draw_report_above(p, area, w, hits);
    }

    fn draw_report_above(&self, p: &mut Painter, area: RectF, w: &Report, hits: &mut Vec<HitRegion>) {
        let f = weather::fahrenheit(self.units, &w.country);
        let mut a = Room(area);
        let mut head = Room(a.top(64.0));
        sky::draw(p, head.left(60.0), w.sky, w.is_day);
        head.left(8.0);
        let now = degrees(w.now, f);
        let large = style(38.0, 600, p.theme.text);
        let temp = head.left(p.text_width(&now, &large).ceil() + 4.0);
        p.text(&now, temp, &large);
        hits.push(press(temp, WidgetAction::SwitchUnit));
        head.left(10.0);
        // The town is what is changed most, so it can be pressed itself.
        let town = right(style(15.0, 600, p.theme.text));
        let r = RectF { y: head.0.y + 9.0, h: 24.0, ..head.0 };
        let width = (p.text_width(&w.place, &town).ceil() + 1.0).min(r.w - 24.0);
        let edit = RectF { x: r.x + r.w - width - 24.0, w: 22.0, ..r };
        p.text(&w.place, RectF { x: r.x + r.w - width, w: width, ..r }, &town);
        p.icon(GLYPH_EDIT, edit, 11.0, p.theme.faint());
        let place = RectF { x: edit.x - 4.0, w: r.x + r.w - edit.x + 8.0, ..r };
        p.light_as(place, 9.0);
        hits.push(press(place, WidgetAction::EditPlace));
        p.text(tr(w.words), RectF { y: head.0.y + 33.0, h: 18.0, ..head.0 }, &right(style(12.5, 400, p.theme.dim())));
        a.top(8.0);
        let speed = wind(w.wind, f);
        let speed = if f { trf("{} mph", &[&speed]) } else { trf("{} km/h", &[&speed]) };
        let three = [(tr("Feels like"), degrees(w.feels, f)), (tr("Wind"), speed), (tr("Humidity"), format!("{}%", w.humidity))];
        for (r, (word, value)) in columns(a.top(24.0), 3, 4.0).into_iter().zip(three) {
            let st = style(12.0, 400, p.theme.faint());
            let lw = (p.text_width(word, &st).ceil() + 5.0).min(r.w * 0.7);
            p.text(word, RectF { w: lw, ..r }, &st);
            p.text(&value, RectF { x: r.x + lw, w: r.w - lw, ..r }, &style(12.0, 600, p.theme.dim()));
        }
        a.top(10.0);
        if !w.hours.is_empty() {
            let card = a.top(92.0);
            parts::card(p, card);
            for (r, h) in columns(card.inset(8.0), HOURS, 0.0).into_iter().zip(w.hours.iter().step_by(2)) {
                p.text(&hour_text(h.hour), RectF { h: 16.0, ..r }, &mid(style(10.8, 400, p.theme.faint())));
                sky::draw(p, RectF { y: r.y + 19.0, h: 22.0, ..r }, h.sky, h.is_day);
                p.text(&degrees(h.temp, f), RectF { y: r.y + 43.0, h: 18.0, ..r }, &mid(style(13.0, 600, p.theme.text)));
                if h.rain >= LIKELY {
                    p.text(&format!("{}%", h.rain), RectF { y: r.y + 61.0, h: 14.0, ..r }, &mid(style(10.5, 400, p.theme.accent)));
                }
            }
            a.top(10.0);
        }
        let days = &w.days[..w.days.len().min(DAYS)];
        let (low, high) = days.iter().fold((f32::MAX, f32::MIN), |m, d| (m.0.min(d.low), m.1.max(d.high)));
        let spread = (high - low).max(1.0);
        // They share the height there is, and don't stand further apart than this.
        let step = (a.0.h / days.len().max(1) as f32).min(32.0);
        for (i, d) in days.iter().enumerate() {
            let mut r = Room(a.top(step));
            let name = if i == 0 { tr("Today").to_string() } else { capital(&d.day.text("dddd")) };
            p.text(&name, r.left(108.0), &style(13.0, 400, p.theme.text));
            let s = r.left(34.0);
            sky::draw(p, room::centred(s, 20.0, 20.0), d.sky, true);
            p.text(&degrees(d.low, f), r.left(38.0), &right(style(12.5, 400, p.theme.dim())));
            p.text(&degrees(d.high, f), r.right(36.0), &right(style(12.5, 600, p.theme.text)));
            let b = RectF { x: r.0.x + 10.0, y: r.0.y + r.0.h / 2.0 - 2.5, w: (r.0.w - 14.0).max(5.0), h: 5.0 };
            p.round_rect(b, 2.5, p.theme.track());
            let part = RectF { x: b.x + b.w * (d.low - low) / spread, w: (b.w * (d.high - d.low) / spread).max(5.0), ..b };
            let (cool, warm) = (p.theme.accent, p.theme.warn());
            p.wash(part, 2.5, cool, warm, (part.x, part.y), (part.x + part.w, part.y));
        }
    }

    /// What somebody did on GitHub in the last weeks.
    fn draw_weeks(&self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let mut a = Room(area);
        let days = match &self.git.activity {
            Some(all) if !all.is_empty() && !self.typing(Typing::User) => all,
            _ => {
                let h = 142.0;
                return self.draw_whose(p, RectF { y: area.y + ((area.h - h) / 2.0).max(0.0), h, ..area }, p.theme, hits);
            }
        };
        let head = a.top(TITLE_H);
        a.top(6.0);
        parts::title(p, head, "GitHub", &self.git.user);
        let user = style(12.5, 400, p.theme.dim());
        let w = (p.text_width(&self.git.user, &user).ceil() + 16.0).min(head.w * 0.6 + 16.0);
        let whose = RectF { x: head.x + head.w - w + 8.0, w, ..head };
        p.light_as(whose, 9.0);
        hits.push(press(whose, WidgetAction::EditUser));
        let now = today();
        let numbers = [(tr("Today"), github::sum(days, now, 1)), (tr("7 days"), github::sum(days, now, 7)), (tr("Streak"), github::streak(days, now))];
        for (r, (word, n)) in columns(a.top(56.0), 3, 8.0).into_iter().zip(numbers) {
            parts::card(p, r);
            let line = RectF { x: r.x + 13.0, w: r.w - 20.0, ..r };
            p.text(&n.to_string(), RectF { y: r.y + 7.0, h: 24.0, ..line }, &style(18.0, 600, p.theme.text));
            p.text(word, RectF { y: r.y + 32.0, h: 16.0, ..line }, &style(11.5, 400, p.theme.dim()));
        }
        a.top(12.0);
        let monday = week_start() != 6;
        let cell = (a.0.w + CELL_GAP) / WEEKS as f32;
        let side = cell - CELL_GAP;
        for d in days {
            if let Some((col, row)) = github::place(d.date, now, WEEKS, monday) {
                let ink = shade(p.theme, d.level);
                p.round_rect(RectF { x: a.0.x + col as f32 * cell, y: a.0.y + row as f32 * cell, w: side, h: side }, 3.4, ink);
            }
        }
        hits.push(press(RectF { h: (7.0 * cell).min(a.0.h), ..a.0 }, WidgetAction::OpenProfile));
    }
}

/// Names of days are written small in many languages, but not at the beginning of
/// a line.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}

fn draw_drives(p: &mut Painter, area: RectF, all: &[Drive], hits: &mut Vec<HitRegion>) {
    let mut a = Room(area);
    parts::title(p, a.top(TITLE_H), tr("Drives"), "");
    a.top(10.0);
    let foot = a.bottom(34.0);
    a.bottom(6.0);
    for d in all {
        // A screen too low for all of them shows the first ones.
        if a.0.h < DRIVE_H - 1.0 {
            break;
        }
        let r = room::inset(a.top(DRIVE_H), 0.0, 4.0);
        parts::card(p, r);
        let mut q = Room(room::inset(r, 14.0, 11.0));
        let mut line = Room(q.top(20.0));
        let words = trf("{0} free of {1}", &[&d.free, &d.size]);
        let st = right(style(12.0, 400, p.theme.dim()));
        let w = (p.text_width(&words, &st).ceil() + 1.0).min(line.0.w * 0.65);
        p.text(&words, line.right(w), &st);
        line.right(8.0);
        let name = if d.label.is_empty() { trf("Drive {}", &[&d.letter]) } else { format!("{} ({}:)", d.label, d.letter) };
        p.text(&name, line.0, &style(13.0, 600, p.theme.text));
        let bar = q.bottom(8.0);
        parts::bar(p, RectF { h: 7.0, ..bar }, d.value, p.theme.load(d.value));
        hits.push(press(r, WidgetAction::OpenDrive(d.letter)));
    }
    parts::button(p, foot, Kind::Normal, None, tr("Free up space"));
    hits.push(press(foot, WidgetAction::FreeUp));
}

fn draw_traffic(p: &mut Painter, area: RectF, t: &traffic::Traffic) {
    let mut a = Room(area);
    parts::title(p, a.top(TITLE_H), tr("Network"), "");
    a.top(6.0);
    let chart = a.top(138.0);
    a.top(12.0);
    parts::card(p, chart);
    let (down, up) = (p.theme.accent, p.theme.good());
    let inner = RectF { w: chart.w - 27.0, ..room::inset(chart, 12.0, 16.0) };
    p.area_chart(&t.line(false), POINTS, inner, down);
    p.area_chart(&t.line(true), POINTS, inner, up);
    p.text(&traffic::speed(t.peak()), RectF { x: chart.x, y: chart.y + 5.0, w: chart.w - 10.0, h: 14.0 }, &right(style(10.5, 400, p.theme.faint())));
    let now = t.now();
    for (r, (word, value, ink)) in columns(a.0, 2, 10.0).into_iter().zip([(tr("Download"), now.0, down), (tr("Upload"), now.1, up)]) {
        parts::card(p, r);
        p.circle(r.x + 17.0, r.y + 21.0, 4.0, ink);
        p.text(word, RectF { x: r.x + 28.0, y: r.y + 12.0, w: r.w - 34.0, h: 18.0 }, &style(12.0, 400, p.theme.dim()));
        p.text(&traffic::speed(value), RectF { x: r.x + 14.0, y: r.y + 32.0, w: r.w - 20.0, h: 22.0 }, &style(15.0, 600, p.theme.text));
    }
}

#[cfg(test)]
mod tests {
    use super::super::panel::tests::{sample, year};
    use super::*;
    use crate::panels::Panel;
    use crate::ui::painter::shot;

    const ROOM: (f32, f32) = (1920.0, 1000.0);
    const ALL: [Tall; 4] = [Tall::Weather, Tall::Drives, Tall::Traffic, Tall::GitHub];

    fn drawn(w: &mut WidgetsPanel, what: Tall, room: (f32, f32)) -> Vec<WidgetAction> {
        let (width, h) = w.tall_size(what, room).unwrap();
        let mut hits = Vec::new();
        shot::take("tall-widgets", width as u32, h as u32, |p| w.draw_tall(p, RectF { x: 0.0, y: 0.0, w: width, h }, what, &mut hits));
        assert!(hits.iter().all(|r| r.rect.x >= 0.0 && r.rect.x + r.rect.w <= width + 0.01 && r.rect.y >= 0.0 && r.rect.y + r.rect.h <= h + 0.01), "{what:?} {hits:?}");
        hits.into_iter().filter_map(|h| if let Action::Widget(a) = h.action { Some(a) } else { None }).collect()
    }

    #[test]
    fn they_are_as_large_as_smooths_and_never_larger_than_the_screen() {
        assert_eq!(size(Tall::Weather, 0, ROOM), Some((400.0, 376.0)));
        assert_eq!(size(Tall::Drives, 2, ROOM), Some((330.0, 254.0)));
        assert_eq!(size(Tall::Drives, 0, ROOM), size(Tall::Drives, 1, ROOM));
        assert_eq!(size(Tall::Traffic, 0, (300.0, 200.0)), Some((300.0, 200.0)));
        assert_eq!(size(Tall::Limits, 0, ROOM), None, "another tab's");
    }

    #[test]
    fn each_leads_to_what_belongs_to_it() {
        let mut w = sample();
        let sky = drawn(&mut w, Tall::Weather, ROOM);
        assert!(sky.contains(&WidgetAction::EditPlace) && sky.contains(&WidgetAction::SwitchUnit));
        let drives = drawn(&mut w, Tall::Drives, ROOM);
        assert_eq!(drives, [WidgetAction::OpenDrive('C'), WidgetAction::OpenDrive('D'), WidgetAction::FreeUp]);
        // On a screen without room for both the button stays.
        assert_eq!(drawn(&mut w, Tall::Drives, (330.0, 190.0)), [WidgetAction::OpenDrive('C'), WidgetAction::FreeUp]);
        assert_eq!(drawn(&mut w, Tall::GitHub, ROOM), [WidgetAction::EditUser], "nobody was named");
        (w.git.user, w.git.activity) = ("octocat".into(), Some(year(today())));
        assert_eq!(drawn(&mut w, Tall::GitHub, ROOM), [WidgetAction::EditUser, WidgetAction::OpenProfile]);
        // Without a town the same panel asks for one.
        w.report = None;
        assert_eq!(drawn(&mut w, Tall::Weather, ROOM), [WidgetAction::EditPlace]);
    }

    #[test]
    fn only_the_network_is_looked_at_each_second() {
        let mut w = sample();
        for what in ALL {
            drawn(&mut w, what, ROOM);
            assert_eq!(w.tick_ms().is_some(), what == Tall::Traffic, "{what:?}");
            assert!(!w.smooth_wheel());
        }
    }

    #[test]
    fn a_day_begins_a_line_with_a_large_letter() {
        assert_eq!((capital("thứ hai"), capital("środa"), capital("")), ("Thứ hai".into(), "Środa".into(), String::new()));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_tall_widgets() {
        shot::language();
        let mut w = sample();
        let show = |name: &str, w: &mut WidgetsPanel, what| {
            let (width, h) = w.tall_size(what, ROOM).unwrap();
            shot::tall(&format!("tall-{name}"), width, h, |p, area| w.draw_tall(p, area, what, &mut Vec::new()));
        };
        show("weather", &mut w, Tall::Weather);
        show("drives", &mut w, Tall::Drives);
        show("whose", &mut w, Tall::GitHub);
        (w.git.user, w.git.activity) = ("octocat".into(), Some(year(today())));
        show("github", &mut w, Tall::GitHub);
        w.report = None;
        show("no-town", &mut w, Tall::Weather);
        // Made up, as this PC's would be another picture each time.
        let wave = |i: usize, k: f32| ((i as f32 * k).sin() + (i as f32 * k * 2.3).sin()).abs();
        let t = traffic::Traffic { points: (0..POINTS).map(|i| (wave(i, 0.21) * 2.4e6, wave(i, 0.37) * 4.0e5)).collect() };
        let (width, h) = size(Tall::Traffic, 0, ROOM).unwrap();
        shot::tall("tall-traffic", width, h, |p, area| draw_traffic(p, area.inset(PAD), &t));
    }
}
