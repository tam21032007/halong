//! The Calendar tab: the picked day and what is on it at the left, its month at
//! the right. Home has the same as one column (`home`).

use crate::i18n::{tr, trf};
use windows::Win32::Graphics::DirectWrite::{DWRITE_TEXT_METRICS, IDWriteTextLayout};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION;

use super::dates::{Day, Month, distance, week_start};
use super::feeds;
use super::ics::Event;
use super::remind::{self, Reminders, when_text};
use super::typed;
use super::words::{self, DAY_MIN, Why};
use crate::config::{Rgba, WeekStart, data_dir};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::home::hello::{capital, month_name};
use crate::panels::{ClosedLine, Ctx, HomePart, Panel, PanelId, StripIndicator};
use crate::popups::PopupKind;
use crate::taskbar::clock::time_of;
use crate::ui::field::Field;
use crate::ui::glide::Request;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::pointed::Pointed;

mod home;

/// The day's column, and the space between it and the month (DIP).
const DAY_W: f32 = 208.0;
const GAP: f32 = 18.0;
const HEAD_H: f32 = 28.0;
const NAMES_H: f32 = 18.0;
const BUTTON: f32 = 28.0;
/// The mark on the closed island for one that was missed.
const MISSED: Rgba = Rgba(0xFF, 0xC4, 0x4D, 0xFF);
/// An event is said on the closed island from an hour before it starts until a
/// little after (minutes).
const SOON: i64 = 60;
const STILL: i64 = 5;
const GLYPH_CALENDAR: char = '\u{E787}';
/// The square on today and on the picked day at most, and its corners.
const MARK: f32 = 30.0;
const MARK_CORNER: f32 = 0.34;
const WHEEL_NOTCH: i32 = 120;
/// The months the wheel glides through, counted from year 0.
const FIRST_MONTH: i32 = 1990 * 12;
const LAST_MONTH: i32 = 2060 * 12 + 11;

fn month_number(m: Month) -> i32 {
    m.year * 12 + i32::from(m.month) - 1
}

fn month_from(n: i32) -> Month {
    Month { year: n.div_euclid(12), month: n.rem_euclid(12) as u8 + 1 }
}
/// Whichever comes first: the event of a followed calendar, or a reminder
/// within the hour. With the time it is at.
fn next_event(now: i64, followed: Option<(i64, std::sync::Arc<str>, Rgba)>, reminders: impl Iterator<Item = (i64, String)>) -> Option<(i64, String, Option<Rgba>)> {
    let own = reminders.filter(|(at, _)| (now..=now + SOON).contains(at)).min_by_key(|(at, _)| *at);
    match (followed, own) {
        (Some((at, title, colour)), own) if own.as_ref().is_none_or(|o| at <= o.0) => Some((at, title.to_string(), Some(colour))),
        // One's own belong to no calendar with a colour.
        (_, own) => own.map(|(at, what)| (at, what, None)),
    }
}

/// How long until then, in words.
fn until(at: i64, now: i64) -> String {
    if at > now { trf("in {} min", &[&(at - now)]) } else { tr("starting now").into() }
}

/// The day itself, a row of its list, and the box to write one in.
const DAY_H: f32 = 46.0;
const ROW_H: f32 = 36.0;
const WRITE_H: f32 = 36.0;
/// Inside a row's card: the bar in the calendar's colour, and the words.
const BAR_X: f32 = 7.0;
const TEXT_X: f32 = 18.0;
/// Kept free at the end of a row for its remove button.
const REMOVE_W: f32 = 30.0;
/// An event's place goes beside its title where it has at least this much
/// room, else below it.
const PLACE_W: f32 = 84.0;
const PLACE_H: f32 = 15.0;
/// Four lines of a long one, and the line saying there are more.
const WORDS_MOST: f32 = 64.0;
const MORE_H: f32 = 15.0;

const GLYPH_BELL: char = '\u{EA8F}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_ADD: char = '\u{E710}';
const GLYPH_BACK: char = '\u{E76B}';
const GLYPH_ON: char = '\u{E76C}';

#[derive(Clone, Debug, PartialEq)]
pub enum CalAction {
    /// Months forward (or back).
    Move(i32),
    Pick(Day),
    Today,
    /// Into the box for a new reminder.
    Write,
    /// The one at this time, with these words.
    Remove(i64, String),
    /// On Home: a week on (or back), or a month while all of it shows.
    Step(i32),
    /// On Home: all of the month, or only the week.
    Unfold,
}

pub struct CalendarPanel {
    month: Month,
    picked: Day,
    week_starts: u8,
    /// Wheel movement not yet worth a month.
    wheel: i32,
    /// Where the months are scrolled to while they glide (a month number with
    /// a fraction), the height of one month as drawn, and what a click asks
    /// of the glide.
    month_pos: Option<f32>,
    grid_h: f32,
    request: Option<Request>,
    reminders: Reminders,
    field: Field,
    /// Rows of the day's reminders scrolled past, and whether the wheel is
    /// over them.
    first: usize,
    over_day: bool,
    /// The day's column as drawn last.
    day_area: RectF,
    popups: Vec<PopupKind>,
    /// All of the month shows on Home.
    unfolded: bool,
    /// The row the pointer is on has a cross.
    pointed: Pointed,
}

impl CalendarPanel {
    /// Without reminders.
    fn bare() -> Self {
        let today = Day::today();
        CalendarPanel {
            month: Month::of(today),
            picked: today,
            week_starts: 0,
            wheel: 0,
            month_pos: None,
            grid_h: 0.0,
            request: None,
            reminders: Reminders::default(),
            field: Field::default(),
            first: 0,
            over_day: false,
            day_area: RectF::default(),
            popups: Vec::new(),
            unfolded: false,
            pointed: Pointed::default(),
        }
    }

    /// With something made up in it.
    #[cfg(test)]
    pub fn for_picture(vi: bool) -> Self {
        let mut c = Self::bare();
        let today = Day::today().number() * DAY_MIN;
        let one = |en: &'static str, there: &'static str| if vi { there } else { en };
        c.reminders.add(one("Stand-up", "Họp nhanh"), today + 1);
        c.reminders.add(one("Dentist", "Khám răng"), today + 23 * 60 + 30);
        c.reminders.add_to_day(one("Pay rent", "Trả tiền nhà"), Day::today());
        c.reminders.add(one("Film night", "Xem phim"), today + DAY_MIN + 1200);
        c
    }

    /// They are waited for from the start, whether the tab is opened or not.
    pub fn new(tx: &EventSender) -> Self {
        feeds::start(tx.clone());
        CalendarPanel { reminders: Reminders::load(data_dir().join("reminders.json"), Some(tx.clone())), ..Self::bare() }
    }

    /// Enter: the reminder is set, and its day shown. Without a time it stands on
    /// the picked day. With one that is over the words stay.
    fn set_reminder(&mut self, now: i64) {
        let (what, at) = match words::read(&self.field.text, self.picked, now) {
            Ok(read) => read,
            Err(Why::NoTime) => {
                let what = self.field.text.trim().to_string();
                if !what.is_empty() && self.reminders.add_to_day(&what, self.picked) {
                    self.field.text.clear();
                }
                return;
            }
            Err(Why::Past) => return,
        };
        if self.reminders.add(&what, at) {
            self.field.text.clear();
            let day = Day::from_number(at.div_euclid(DAY_MIN));
            self.go_to(day);
            let mine = self.reminders.on(day).iter().position(|r| r.at == at && r.what == what).unwrap_or(0);
            self.first = mine;
        }
    }

    fn say_due(&mut self, now: i64) -> bool {
        let due = self.reminders.take_due(now);
        if due.is_empty() {
            return false;
        }
        self.popups.extend(due.iter().map(|r| PopupKind::Reminder { what: r.what.clone(), when: when_text(r.at, now) }));
        unsafe {
            let _ = MessageBeep(MB_ICONINFORMATION);
        }
        true
    }

    fn go_to(&mut self, d: Day) {
        self.picked = d;
        self.month = Month::of(d);
        self.month_pos = None;
        self.request = Some(Request::Stop);
        // Those still to come are what matters (events come first).
        let events = feeds::on(d).len();
        self.first = if events > 0 { 0 } else { self.reminders.on(d).iter().position(|r| !r.said).unwrap_or(0) };
    }

    fn draw_day(&self, p: &mut Painter, r: RectF, today: Day) {
        let (ink, dim) = (p.theme.text, p.theme.dim());
        let d = self.picked;
        let line = |size: f32, weight: u16, color: Rgba| TextStyle { size, weight, color, ..TextStyle::default() };
        let number = line(30.0, 600, ink);
        let nw = p.text_width(&d.day.to_string(), &number).ceil() + 2.0;
        p.text(&d.day.to_string(), RectF { w: nw, h: 40.0, ..r }, &number);
        let side = RectF { x: r.x + nw + 10.0, w: r.w - nw - 10.0, ..r };
        p.text(&capital(&d.text("dddd")), RectF { y: r.y + 2.0, h: 20.0, ..side }, &line(14.0, 600, ink));
        p.text(&format!("{}  ·  {}", distance(d, today), trf("W{}", &[&d.week()])), RectF { y: r.y + 21.0, h: 17.0, ..side }, &line(12.0, 400, dim));
    }

    /// What is on a day: what lasts all of it first, then by time.
    fn entries(&self, day: Day) -> Vec<Entry> {
        let (now, today) = (remind::now(), Day::today());
        let of = |e: Event, colour| Entry {
            order: (!e.all_day, e.start),
            when: event_time(&e, day),
            past: if e.all_day { day.number() < today.number() } else { e.end.max(e.start) < now },
            bar: Some(colour),
            title: e.title.to_string(),
            place: e.place.as_deref().unwrap_or_default().to_string(),
            own: None,
        };
        let mut all: Vec<Entry> = feeds::on(day).into_iter().map(|(colour, e)| of(e, colour)).collect();
        all.extend(self.reminders.on(day).into_iter().map(|r| Entry {
            order: (!r.whole_day(), r.at),
            when: if r.whole_day() { tr("All day").into() } else { time_of(r.at.rem_euclid(DAY_MIN) as u16) },
            past: if r.whole_day() { day.number() < today.number() } else { r.at < now },
            bar: None,
            title: r.what.clone(),
            place: String::new(),
            own: Some((r.at, r.what.clone())),
        }));
        all.sort_by_key(|e| e.order);
        all
    }

    fn draw_reminders(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let entries = self.entries(self.picked);
        self.pointed.begin();
        if entries.is_empty() {
            let (ink, dim, faint) = (p.theme.text, p.theme.dim(), p.theme.faint());
            let st = TextStyle { size: 12.5, color: dim, ..TextStyle::default() };
            let next = self.reminders.next().next().map(|n| (when_text(n.at, remind::now()), n.what.clone()));
            p.text(tr("Nothing planned"), RectF { h: 22.0, ..r }, &st);
            if let Some((when, what)) = next {
                p.text(&trf("Next: {}", &[&when]), RectF { y: r.y + 28.0, h: 17.0, ..r }, &TextStyle { size: 12.0, color: faint, ..st });
                p.text(&what, RectF { y: r.y + 45.0, h: 18.0, ..r }, &TextStyle { color: ink, ..st });
            }
            return;
        }
        let time_w = time_width(p, &entries);
        let rows: Vec<Fit> = entries.iter().map(|e| Fit::of(p, e, r.w, time_w)).collect();
        let heights: Vec<f32> = rows.iter().map(|w| w.h).collect();
        let (first, shown) = fitting(&heights, self.first, r.h, MORE_H);
        self.first = first;
        let mut y = r.y;
        for ((e, row), h) in entries.iter().zip(&rows).zip(&heights).skip(first).take(shown) {
            let card = RectF { y: y + 1.0, h: (h - 2.0).min(r.y + r.h - y - 1.0), ..r };
            let on = self.pointed.row(card);
            draw_entry(p, card, e, Some(row), time_w, on, 0, hits);
            y += h;
        }
        let hidden = entries.len() - shown;
        if hidden > 0 {
            let faint = p.theme.faint();
            p.text(&trf("{} more, scroll here", &[&hidden]), RectF { x: r.x + TEXT_X, y, w: r.w - TEXT_X, h: MORE_H }, &TextStyle { size: 11.0, color: faint, ..TextStyle::default() });
        }
    }

    /// The box for a new one, with what is understood so far at its end where
    /// there is room for that.
    fn draw_write(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let words = parts::field_box(p, r, self.field.active(), Some(GLYPH_ADD));
        let mut room = words;
        if r.w > 2.0 * DAY_W * 0.8
            && let Some((says, good)) = self.understood(remind::now())
        {
            let st = TextStyle { size: 11.5, color: if good { p.theme.accent } else { p.theme.warn() }, align: Align::Right, ..TextStyle::default() };
            let w = (p.text_width(&says, &st).ceil() + 10.0).min(words.w * 0.6);
            p.text(&says, RectF { x: words.x + words.w - w, w, ..words }, &st);
            room.w -= w;
        }
        let hint = if self.picked == Day::today() { tr("Add to today: lunch 13:00") } else { tr("Add to this day: lunch 13:00") };
        // Short of room the example goes, not the end of it.
        let fits = p.text_width(hint, &TextStyle { size: 13.0, ..TextStyle::default() }) <= room.w;
        let hint = if fits { hint } else { hint.split([':', '\u{ff1a}']).next().unwrap_or(hint) };
        self.field.draw(p, room, hint, 13.0);
        hits.push(HitRegion { rect: r, action: Action::Cal(CalAction::Write), drag: false });
    }

    /// What Enter would do with what is typed, and whether it does anything.
    fn understood(&self, now: i64) -> Option<(String, bool)> {
        if !self.field.active() || self.field.text.trim().is_empty() {
            return None;
        }
        Some(match words::read(&self.field.text, self.picked, now) {
            Ok((_, at)) => (format!("{}  ·  Enter", when_text(at, now)), true),
            Err(Why::NoTime) => (format!("{}, {}  ·  Enter", self.picked.text("d MMM"), tr("All day")), true),
            Err(Why::Past) => (tr("That time is over").into(), false),
        })
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let ink = p.theme.text;
        let title = TextStyle { size: 14.0, weight: 600, color: ink, ..TextStyle::default() };
        p.text(&month_name(self.month), RectF { x: r.x + 12.0, w: r.w - 150.0, ..r }, &title);
        let on = RectF { x: r.x + r.w - BUTTON, w: BUTTON, ..r };
        let back = RectF { x: on.x - BUTTON, ..on };
        for (cell, glyph, by) in [(back, GLYPH_BACK, -1), (on, GLYPH_ON, 1)] {
            parts::icon_button(p, cell, glyph);
            hits.push(HitRegion { rect: cell, action: Action::Cal(CalAction::Move(by)), drag: false });
        }
        if self.month != Month::of(today) || self.picked != today {
            let w = parts::button_width(p, None, tr("Today")) - 6.0;
            let b = RectF { x: back.x - 4.0 - w, w, ..r };
            parts::button(p, b, parts::Kind::Normal, None, tr("Today"));
            hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Today), drag: false });
        }
    }

    fn draw_month(&self, p: &mut Painter, r: RectF, today: Day, hits: &mut Vec<HitRegion>) {
        let cw = r.w / 7.0;
        let name = TextStyle { size: 11.0, color: p.theme.faint(), align: Align::Center, ..TextStyle::default() };
        for (i, d) in self.month.grid(self.week_starts)[..7].iter().enumerate() {
            p.text(&d.text("ddd"), RectF { x: r.x + i as f32 * cw, y: r.y, w: cw, h: NAMES_H }, &name);
        }
        // The months lie one under the other; the wheel glides along them and
        // the one that is nearest is the one the title names.
        let grid = RectF { y: r.y + NAMES_H, h: r.h - NAMES_H, ..r };
        let at = self.month_pos.unwrap_or(month_number(self.month) as f32);
        if (FIRST_MONTH..=LAST_MONTH).contains(&(at.round() as i32)) {
            let months = (LAST_MONTH - FIRST_MONTH + 1) as f32;
            crate::ui::scroll::report_paged(grid, (at - FIRST_MONTH as f32) * grid.h, months * grid.h, grid.h);
        }
        let first_hit = hits.len();
        p.push_clip(grid);
        let base = at.floor() as i32;
        for n in base..=base + 1 {
            let dy = (n as f32 - at) * grid.h;
            if dy.abs() < grid.h {
                self.draw_grid(p, grid, month_from(n), dy, today, hits);
            }
        }
        p.pop_clip();
        // Days scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        let (top, bottom) = (grid.y, grid.y + grid.h);
        hits.extend(tail.into_iter().filter_map(|h| {
            let (y0, y1) = (h.rect.y.max(top), (h.rect.y + h.rect.h).min(bottom));
            (y1 - y0 > 1.0).then_some(HitRegion { rect: RectF { y: y0, h: y1 - y0, ..h.rect }, ..h })
        }));
    }

    /// The six weeks of `month`, `dy` lower than `grid`'s top.
    fn draw_grid(&self, p: &mut Painter, grid: RectF, month: Month, dy: f32, today: Day, hits: &mut Vec<HitRegion>) {
        let days = month.grid(self.week_starts);
        let (cw, ch) = (grid.w / 7.0, grid.h / 6.0);
        let side = MARK.min(ch - 1.0).min(cw - 2.0).floor();
        for (i, d) in days.iter().enumerate() {
            let cell = RectF { x: grid.x + (i % 7) as f32 * cw, y: grid.y + dy + (i / 7) as f32 * ch, w: cw, h: ch };
            let mark = RectF { x: cell.x + (cw - side) / 2.0, y: cell.y + (ch - side) / 2.0, w: side, h: side };
            self.draw_cell(p, mark, side * MARK_CORNER, 12.0, *d, today, Month::of(*d) == month, hits);
        }
    }

    /// A day: filled when it is the picked one, outlined when it is today, with a
    /// dot for each calendar that has something then. `ours`: of the month that
    /// shows.
    #[allow(clippy::too_many_arguments)]
    fn draw_cell(&self, p: &mut Painter, mark: RectF, corner: f32, size: f32, d: Day, today: Day, ours: bool, hits: &mut Vec<HitRegion>) {
        let (accent, on_accent) = (p.theme.accent, p.theme.on_accent());
        let on = d == self.picked;
        p.light_as(mark, corner);
        if on {
            p.round_rect(mark, corner, accent);
        } else if d == today {
            p.round_rect_stroke(mark.inset(0.75), corner, 1.5, accent);
        }
        let color = if on { on_accent } else if ours { p.theme.text } else { p.theme.faint() };
        let mine = self.reminders.on(d).iter().any(|r| !r.said || r.whole_day()).then_some(accent);
        let dots: Vec<Rgba> = mine.into_iter().chain(feeds::colours_on(d)).take(MOST_DOTS).collect();
        // The number makes room for its dots.
        let up = if dots.is_empty() { 0.0 } else if size < 13.0 { 2.0 } else { 3.0 };
        let gap = size * 0.37;
        for (k, c) in dots.iter().enumerate() {
            let x = mark.x + mark.w / 2.0 + (k as f32 - (dots.len() as f32 - 1.0) / 2.0) * gap;
            p.circle(x, mark.y + mark.h - if size < 13.0 { 3.5 } else { 6.5 }, if size < 13.0 { 1.4 } else { 1.7 }, if on { on_accent } else { *c });
        }
        p.text(&d.day.to_string(), RectF { y: mark.y - up, ..mark }, &TextStyle { size, weight: if on || d == today { 600 } else { 400 }, color, align: Align::Center, ..TextStyle::default() });
        hits.push(HitRegion { rect: mark.inset(-1.0), action: Action::Cal(CalAction::Pick(d)), drag: false });
    }
}

/// The most dots under a day: a reminder's, then one per calendar.
const MOST_DOTS: usize = 3;

/// Something on a day.
struct Entry {
    order: (bool, i64),
    when: String,
    title: String,
    place: String,
    /// Its calendar's colour; one's own have none.
    bar: Option<Rgba>,
    past: bool,
    /// One's own can be taken away: when it is, and what.
    own: Option<(i64, String)>,
}

/// The column of times is as wide as the widest, within reason.
fn time_width(p: &Painter, all: &[Entry]) -> f32 {
    let st = TextStyle { size: 12.5, weight: 600, ..TextStyle::default() };
    all.iter().map(|e| p.text_width(&e.when, &st).ceil() + 1.0).fold(36.0, f32::max).min(74.0)
}

/// How an entry stands in a row: beside its time, or with its words below.
struct Fit {
    h: f32,
    lines: Option<IDWriteTextLayout>,
    /// Its place has a line of its own.
    below: bool,
}

impl Fit {
    fn of(p: &Painter, e: &Entry, w: f32, time_w: f32) -> Fit {
        let title = TextStyle { size: 13.0, ..TextStyle::default() };
        let room = w - TEXT_X - time_w - 8.0 - if e.own.is_some() { REMOVE_W } else { 8.0 };
        let need = p.text_width(&e.title, &title).ceil() + 1.0;
        let lines = (need > room).then(|| p.lines(&e.title, w - TEXT_X - 10.0, &title)).flatten();
        let place = if e.place.is_empty() { 0.0 } else { p.text_width(&e.place, &place_style(p)).ceil() };
        let below = place > 0.0 && (lines.is_some() || room - need - 8.0 < PLACE_W.min(place));
        let more = if below { PLACE_H } else { 0.0 };
        let mut m = DWRITE_TEXT_METRICS::default();
        match lines {
            Some(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => Fit { h: ROW_H + m.height.min(WORDS_MOST) + 2.0 + more, lines: Some(l), below },
            _ => Fit { h: ROW_H + more, lines: None, below },
        }
    }
}

fn place_style(p: &Painter) -> TextStyle {
    TextStyle { size: 12.0, color: p.theme.faint(), ..TextStyle::default() }
}

/// An entry on a card. `fit`: how it stands there, or all on one line. `on`: with
/// its cross. `more`: so many aren't shown below it.
#[allow(clippy::too_many_arguments)]
fn draw_entry(p: &mut Painter, r: RectF, e: &Entry, fit: Option<&Fit>, time_w: f32, on: bool, more: usize, hits: &mut Vec<HitRegion>) {
    let (text, dim, faint, accent) = (p.theme.text, p.theme.dim(), p.theme.faint(), p.theme.accent);
    p.round_rect(r, parts::ROW - 1.0, p.theme.card());
    p.round_rect(RectF { x: r.x + BAR_X, y: r.y + 8.0, w: 3.0, h: r.h - 16.0 }, 1.5, if e.past { faint } else { e.bar.unwrap_or(accent) });
    let line = RectF { h: if fit.is_some() { ROW_H - 2.0 } else { r.h }, ..r };
    let x = r.x + TEXT_X;
    p.text(&e.when, RectF { x, w: time_w, ..line }, &TextStyle { size: 12.5, weight: 600, color: if e.past { faint } else { dim }, ..TextStyle::default() });
    let mut end = r.x + r.w - 8.0;
    if let Some((at, what)) = &e.own {
        let b = RectF { x: r.x + r.w - REMOVE_W, y: line.y + (line.h - 26.0) / 2.0, w: 26.0, h: 26.0 };
        if on {
            parts::icon_button(p, b, GLYPH_REMOVE);
        }
        hits.push(HitRegion { rect: b, action: Action::Cal(CalAction::Remove(*at, what.clone())), drag: false });
        end = b.x - 4.0;
    }
    if more > 0 {
        let st = TextStyle { size: 12.0, weight: 600, color: dim, align: Align::Right, ..TextStyle::default() };
        p.text(&format!("+{more}"), RectF { x: end - 30.0, w: 28.0, ..line }, &st);
        end -= 34.0;
    }
    let title = TextStyle { size: 13.0, color: if e.past { dim } else { text }, ..TextStyle::default() };
    let from = x + time_w + 8.0;
    let soft = place_style(p);
    let mut below = r.y + ROW_H - 6.0;
    match fit.and_then(|f| f.lines.as_ref()) {
        Some(l) => {
            let h = (r.y + r.h - below - if fit.is_some_and(|f| f.below) { PLACE_H + 4.0 } else { 4.0 }).max(0.0);
            p.push_clip(RectF { x, y: below, w: r.x + r.w - x, h });
            p.draw_lines(l, x, below, title.color);
            p.pop_clip();
            p.say(r, &e.title);
            below += h;
        }
        None => {
            let w = (p.text_width(&e.title, &title).ceil() + 1.0).min((end - from).max(0.0));
            p.text(&e.title, RectF { x: from, w, ..line }, &title);
            let beside = from + w + 8.0;
            if !e.place.is_empty() && !fit.is_some_and(|f| f.below) && end - beside > 40.0 {
                p.text(&e.place, RectF { x: beside, w: end - beside, ..line }, &soft);
            }
        }
    }
    if fit.is_some_and(|f| f.below) {
        p.text(&e.place, RectF { x, y: below - 1.0, w: r.x + r.w - 8.0 - x, h: PLACE_H }, &soft);
    }
}

/// When an event is, as the day's list says it.
fn event_time(e: &Event, day: Day) -> String {
    let midnight = day.number() * DAY_MIN;
    match () {
        _ if e.all_day => tr("All day").into(),
        _ if e.start < midnight => trf("Until {}", &[&time_of((e.end - midnight).clamp(0, DAY_MIN - 1) as u16)]),
        _ => time_of((e.start - midnight) as u16),
    }
}

/// Which of the rows show from `first` on in `room`, as (first, how many).
/// When not all do, `more` is kept free for saying so.
fn fitting(heights: &[f32], first: usize, room: f32, more: f32) -> (usize, usize) {
    if heights.iter().sum::<f32>() <= room {
        return (0, heights.len());
    }
    let fits = |h: &mut f32, row: &f32| {
        *h += row;
        (*h <= room - more).then_some(())
    };
    // The last page is full.
    let last = heights.iter().rev().scan(0.0, fits).count().max(1);
    let first = first.min(heights.len() - last);
    (first, heights[first..].iter().scan(0.0, fits).count().max(1))
}

/// The first day of a week, 0 for Monday, as it was chosen (`[general] week`).
fn first_day(w: WeekStart) -> u8 {
    match w {
        WeekStart::Auto => week_start(),
        WeekStart::Monday => 0,
        WeekStart::Sunday => 6,
    }
}

impl Panel for CalendarPanel {
    fn id(&self) -> PanelId {
        PanelId::Calendar
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        typed::look();
        self.week_starts = first_day(ctx.cfg.general.week);
        self.wheel = 0;
        self.go_to(Day::today());
        self.reminders.see();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.reminders.see();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let today = Day::today();
        let left = RectF { w: DAY_W, ..area };
        self.day_area = left;
        self.draw_day(p, RectF { h: DAY_H, ..left }, today);
        let write = RectF { y: left.y + left.h - WRITE_H, h: WRITE_H, ..left };
        let mut list = RectF { y: left.y + DAY_H, h: left.h - DAY_H - WRITE_H - 6.0, ..left };
        let says = self.understood(remind::now());
        if says.is_some() {
            list.h -= 18.0;
        }
        self.draw_reminders(p, list, hits);
        if let Some((words, good)) = says {
            let color = if good { p.theme.accent } else { p.theme.warn() };
            p.text(&words, RectF { x: list.x + 4.0, y: write.y - 21.0, w: list.w - 4.0, h: 18.0 }, &TextStyle { size: 11.5, color, ..TextStyle::default() });
        }
        self.draw_write(p, write, hits);
        let right = RectF { x: area.x + DAY_W + GAP, w: area.w - DAY_W - GAP, ..area };
        self.grid_h = (right.h - HEAD_H - 2.0 - NAMES_H).max(1.0);
        if let Some(at) = self.month_pos {
            self.month = month_from(at.round() as i32);
        }
        self.draw_head(p, RectF { h: HEAD_H, ..right }, today, hits);
        self.draw_month(p, RectF { y: right.y + HEAD_H + 2.0, h: right.h - HEAD_H - 2.0, ..right }, today, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Cal(a) = a else { return false };
        match a {
            CalAction::Move(by) => {
                let slides = (FIRST_MONTH..=LAST_MONTH).contains(&month_number(self.month.moved(*by)));
                if slides && self.grid_h > 1.0 && crate::ui::hover::animations_on() {
                    // Glides there; a second press goes on from where the first is going.
                    self.request = Some(Request::By(*by as f32 * self.grid_h));
                } else {
                    self.month = self.month.moved(*by);
                    self.month_pos = None;
                    self.request = Some(Request::Stop);
                }
            }
            CalAction::Pick(d) => self.go_to(*d),
            CalAction::Today => self.go_to(Day::today()),
            CalAction::Write => self.field.focus(ctx.hwnd),
            CalAction::Remove(at, what) => self.reminders.remove(*at, what),
            CalAction::Step(by) => self.go_to(home::step(self.picked, *by, self.unfolded)),
            CalAction::Unfold => self.unfolded = !self.unfolded,
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, _ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::ReminderDue => self.say_due(remind::now()),
            AppEvent::CalendarsChanged => true,
            AppEvent::EventSoon { what, at } => {
                self.popups.push(PopupKind::Reminder { what: what.clone(), when: when_text(*at, remind::now()) });
                true
            }
            _ => false,
        }
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.field)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => self.set_reminder(remind::now()),
            '\u{1b}' if self.field.text.is_empty() => self.field.release(),
            c => self.field.on_char(c, ctx.hwnd),
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.field.has_keyboard()
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    /// The next event, own reminders included, within the hour.
    fn closed_line(&self) -> Option<ClosedLine> {
        let now = remind::now();
        let own = self.reminders.next().map(|r| (r.at, r.what.clone()));
        let (at, title, color) = next_event(now, feeds::first_in(now - STILL..=now + SOON), own)?;
        Some(ClosedLine { glyph: GLYPH_CALENDAR, title, detail: until(at, now), color })
    }

    /// One was said that the user may have missed.
    fn strip_indicator(&self) -> Option<StripIndicator> {
        self.reminders.unseen().then_some(StripIndicator { glyph: GLYPH_BELL, color: MISSED, badge: None })
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_day = self.day_area.contains(x, y);
    }

    fn home_height(&self, _part: HomePart, _width: f32) -> f32 {
        self.full_height()
    }

    fn home_least(&self, _part: HomePart, _width: f32) -> f32 {
        self.least_height()
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        self.draw_at_home(p, area, hits);
    }

    fn pointed(&mut self, at: Option<(f32, f32)>) -> bool {
        self.pointed.go(at)
    }

    /// With the minute: then something may be over.
    fn tick_ms(&self) -> Option<u32> {
        Some(crate::taskbar::clock::delay_now())
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        if self.grid_h > 0.0 {
            self.month_pos = Some(FIRST_MONTH as f32 + offset / self.grid_h);
        }
    }

    fn glide_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    /// One notch, one month; touchpads send notches in small pieces. (Over the
    /// months the wheel glides instead, unless animations are off.)
    fn on_wheel(&mut self, delta: i32) -> bool {
        self.wheel += delta;
        let notches = self.wheel / WHEEL_NOTCH;
        self.wheel -= notches * WHEEL_NOTCH;
        if self.over_day {
            self.first = self.first.saturating_add_signed(-notches as isize);
            return notches != 0;
        }
        self.month = self.month.moved(-notches);
        self.month_pos = None;
        notches != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_says_when_it_is_on_the_day_shown() {
        let d = Day { year: 2026, month: 12, day: 10 };
        let midnight = d.number() * DAY_MIN;
        let ev = |start: i64, end: i64, all_day| Event { title: "".into(), start, end, all_day, place: None };
        assert_eq!(event_time(&ev(midnight, midnight + DAY_MIN, true), d), "All day");
        assert_eq!(event_time(&ev(midnight + 570, midnight + 600, false), d), time_of(570));
        assert_eq!(event_time(&ev(midnight - 60, midnight + 90, false), d), format!("Until {}", time_of(90)));
    }

    #[test]
    fn the_next_event_is_said_within_the_hour_whoevers_it_is() {
        const NOW: i64 = 20_000 * DAY_MIN + 14 * 60 + 30;
        let own = |all: &[(i64, &str)]| all.iter().map(|(at, w)| (NOW + at, w.to_string())).collect::<Vec<_>>().into_iter();
        let call = |at: i64| Some((NOW + at, std::sync::Arc::from("Call"), MISSED));
        let said = |followed, reminders: &[(i64, &str)]| next_event(NOW, followed, own(reminders)).map(|(at, what, _)| (at - NOW, what));
        assert_eq!(said(None, &[(90, "Later"), (30, "Dentist")]), Some((30, "Dentist".into())));
        assert_eq!(said(call(15), &[(30, "Dentist")]), Some((15, "Call".into())));
        assert_eq!(said(call(45), &[(30, "Dentist")]), Some((30, "Dentist".into())));
        assert_eq!(said(call(-5), &[]), Some((-5, "Call".into())), "just begun");
        assert_eq!(said(None, &[(61, "Later"), (-1, "Said already")]), None);
        assert_eq!((until(NOW + 12, NOW), until(NOW, NOW), until(NOW - 3, NOW)), ("in 12 min".into(), "starting now".into(), "starting now".into()));
    }

    #[test]
    fn a_long_event_title_goes_on_below_its_time() {
        let e = |title: &str, place: &str| Entry { order: (true, 0), when: "10:00".into(), title: title.into(), place: place.into(), bar: None, past: false, own: None };
        let mut heights = Vec::new();
        let long = "Assignment 2: compare two sorting algorithms";
        crate::ui::painter::shot::take("event-rows", 208, 60, |p| {
            heights = [("Stand-up", ""), (long, ""), ("Sync", "Room 5"), ("Stand-up", "Main building, the large room"), (long, "Room 5")].map(|(t, place)| Fit::of(p, &e(t, place), DAY_W, 40.0).h).to_vec();
        });
        assert_eq!(heights[0], ROW_H);
        assert!(heights[1] > ROW_H + 20.0, "{heights:?}");
        // Its place beside it while there is room, else on a line of its own.
        assert_eq!((heights[2], heights[3], heights[4]), (ROW_H, ROW_H + PLACE_H, heights[1] + PLACE_H), "{heights:?}");
    }

    #[test]
    fn a_day_begins_with_what_lasts_all_of_it() {
        let mut c = CalendarPanel::bare();
        let day = Day { year: 2031, month: 5, day: 6 };
        c.reminders.add("Tea", day.number() * DAY_MIN + 900);
        c.reminders.add("Swim", day.number() * DAY_MIN + 480);
        c.reminders.add_to_day("Bake a cake", day);
        let all = c.entries(day);
        assert_eq!(all.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Bake a cake", "Swim", "Tea"]);
        assert_eq!((all[0].when.as_str(), all[1].past, all.iter().all(|e| e.own.is_some())), ("All day", false, true));
        assert_eq!((first_day(WeekStart::Monday), first_day(WeekStart::Sunday)), (0, 6));
    }

    #[test]
    fn the_wheel_moves_whole_months_and_collects_small_steps() {
        let mut c = CalendarPanel::bare();
        c.month = Month { year: 2026, month: 12 };
        assert!(c.on_wheel(-120));
        assert_eq!(c.month, Month { year: 2027, month: 1 });
        assert!(!c.on_wheel(60));
        assert!(c.on_wheel(60));
        assert_eq!(c.month, Month { year: 2026, month: 12 });
    }

    #[test]
    fn months_are_counted_and_named_back() {
        for (y, m) in [(1990, 1), (2026, 12), (2060, 12)] {
            let month = Month { year: y, month: m };
            assert_eq!(month_from(month_number(month)), month);
        }
        assert_eq!(month_number(Month { year: 2027, month: 1 }), month_number(Month { year: 2026, month: 12 }) + 1);
    }

    #[test]
    fn a_month_that_glides_is_named_by_the_nearest() {
        let mut c = CalendarPanel::bare();
        c.grid_h = 100.0;
        c.set_scroll((month_number(Month { year: 2026, month: 12 }) - FIRST_MONTH) as f32 * 100.0 + 60.0);
        assert_eq!(month_from(c.month_pos.unwrap().round() as i32), Month { year: 2027, month: 1 });
    }

    #[test]
    fn picking_a_neighbouring_months_day_goes_there() {
        let mut c = CalendarPanel::bare();
        c.go_to(Day { year: 2027, month: 1, day: 2 });
        assert_eq!((c.month, c.picked.day), (Month { year: 2027, month: 1 }, 2));
    }

    #[test]
    fn a_reminder_goes_to_its_day_and_words_without_a_time_to_the_picked_one() {
        let now = 20_794 * DAY_MIN + 14 * 60;
        let mut c = CalendarPanel::bare();
        c.picked = Day::from_number(20_794);
        c.field.text = "call mum".into();
        c.set_reminder(now);
        assert_eq!((c.field.text.as_str(), c.reminders.on(c.picked)[0].whole_day()), ("", true));
        c.field.text = "call mum tomorrow 6pm".into();
        c.set_reminder(now);
        assert_eq!((c.field.text.as_str(), c.picked.number()), ("", 20_795));
        assert_eq!(c.reminders.on(c.picked).len(), 1);
        c.field.text = "call mum today 6am".into();
        c.set_reminder(now);
        assert_eq!(c.field.text, "call mum today 6am", "that time is over");
    }

    #[test]
    fn a_full_day_scrolls_to_its_last_reminder_and_no_further() {
        assert_eq!(fitting(&[25.0, 25.0], 5, 100.0, 15.0), (0, 2));
        let many = [25.0; 7];
        assert_eq!(fitting(&many, 0, 100.0, 15.0), (0, 3));
        assert_eq!(fitting(&many, 2, 100.0, 15.0), (2, 3));
        assert_eq!(fitting(&many, 99, 100.0, 15.0), (4, 3));
        // Long ones: at least one always shows.
        assert_eq!(fitting(&[25.0, 89.0, 25.0], 1, 80.0, 15.0), (1, 1));
    }

    /// A day with events of two calendars and one's own; `NP_THEME`, `NP_GLASS`,
    /// `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_calendar() {
        use crate::home::shots;
        shots::words();
        let mut c = CalendarPanel::bare();
        let today = Day::today().number() * DAY_MIN;
        let ev = |title: &str, start: i64, len: i64, all_day| Event { title: title.into(), start, end: start + len, all_day, place: None };
        let at = |e: Event, place: &str| Event { place: Some(place.into()), ..e };
        feeds::pretend(
            &["Work", "Todoist"],
            vec![
                (0, at(ev("Stand-up", today + 9 * 60 + 30, 15, false), "Room 5")),
                (0, at(ev("Design review with the whole team", today + 23 * 60, 30, false), "Main building, 2nd floor")),
                (1, ev("Pay rent", today, DAY_MIN, true)),
                (0, ev("Sync", today + 3 * DAY_MIN + 600, 30, false)),
                (1, ev("Groceries", today + 3 * DAY_MIN, DAY_MIN, true)),
            ],
        );
        c.reminders.add("Call Mum", today + 23 * 60 + 30);
        let size = (560.0, 260.0);
        // From the first one on, and scrolled to the long one.
        for (part, first) in [("", 0), ("-long", 2)] {
            c.first = first;
            shots::tab(&format!("calendar{part}"), PanelId::Calendar, size, |p, area, hits| c.draw(p, area, hits));
        }
        c.go_to(Day::from_number(Day::today().number() + 1));
        let vi = crate::i18n::current() == crate::i18n::Lang::Vi;
        if vi {
            smooth_core::words::set_language("vi");
        }
        for (name, text) in [("empty", ""), ("typed", if vi { "Họp nhóm 3h chiều mai" } else { "call mum tomorrow 6pm" }), ("day", if vi { "Nướng bánh" } else { "bake a cake" })] {
            if !text.is_empty() {
                c.field = Field::typed(text);
            }
            shots::tab(&format!("calendar-{name}"), PanelId::Calendar, size, |p, area, hits| c.draw(p, area, hits));
        }
    }
}
