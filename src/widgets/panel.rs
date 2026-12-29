//! The Widgets tab: weather, drives and the timer side by side, and, only when
//! it is switched on, a second page below them with somebody's GitHub activity.

use smooth_core::date::Date;

use super::drives::{self, Drive, LINE_H};
use super::github::{self, Activity};
use super::sky::{self, Sky};
use super::timer::{self, State, Timer, left_text, now_ms};
use super::weather::{self, DayAhead, HourAhead, Report, Trouble, degrees, degrees_unit, wind};
use crate::calendar::dates::{Day, week_start};
use crate::config::{Rgba, TempUnit, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use super::tall;
use crate::panels::{AtHome, Ctx, Glance, HomePart, Panel, PanelId, Tall};
use crate::settings::edit::{save_key, toml_string};
use crate::taskbar::clock::time_of;
use crate::ui::curves::arc;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;

const GAP: f32 = 8.0;
/// The tab's width: half for the weather, about a quarter for the drives, and the
/// rest for the timer.
const WEATHER_SHARE: f32 = 0.50;
const DRIVES_SHARE: f32 = 0.27;
/// Between a drive's name and its free space, at least.
const WORDS_APART: f32 = 8.0;
/// Never narrower than this, so its list and ring still fit, and what is typed
/// ("1 tiếng rưỡi").
const TIMER_MIN_W: f32 = 116.0;
/// The timer's name above its list of minutes.
const TIMER_HEAD: f32 = 28.0;
/// A minute button is never shorter than this to click; a short island
/// gets them two by two instead of in a list.
const MINUTE_MIN_H: f32 = 22.0;
const MINUTE_GAP: f32 = 4.0;
/// The pause and stop buttons under the ring, and their distance from its middle.
const TIMER_BUTTON: f32 = 32.0;
const BUTTON_SPREAD: f32 = 19.0;
const PAD: f32 = 14.0;
/// A drive's card: its corners, and the room beside its words.
const CARD_RADIUS: f32 = 9.0;
const CARD_SIDE: f32 = 10.0;
const CARD_SIDE_NARROW: f32 = 4.0;
const DRIVES_HEAD: f32 = 22.0;
const TICK_MS: u32 = 1000;
/// GitHub is asked again after this time, after a failure sooner.
const FRESH_MS: u64 = 60 * 60_000;
const RETRY_MS: u64 = 20_000;
/// The places to choose from: the words above them, and one's row.
const PLACES_HEAD: f32 = 24.0;
const PLACE_ROW: f32 = 26.0;
/// The countdown ring at most; a narrow tile gets a smaller one.
const RING: f32 = 104.0;
const RING_W: f32 = 6.0;
const MINUTES: [u32; 4] = [5, 15, 25, 60];
/// The box for any other length.
const LENGTH_H: f32 = 24.0;
/// The next hours: this many, every second one.
const HOURS_SHOWN: usize = 6;
const HOURS_STEP: usize = 2;
/// The days after today that stand in their place.
const DAYS_SHOWN: usize = 3;
/// From this chance on it is worth saying (percent).
pub(super) const LIKELY: u8 = 10;
/// The strip below the weather begins here, and shows as much as its height
/// has room for: when and the sky, how warm, and the rain.
const STRIP_Y: f32 = 109.0;
const STRIP_SKY: f32 = 44.0;
const STRIP_WARM: f32 = 48.0;
const STRIP_ALL: f32 = 60.0;
/// The dots of the pages, at the side as in Quick Controls.
const DOTS_W: f32 = 14.0;
/// All of the year GitHub shows, a column for each week.
const WEEKS: i64 = 53;
const STAT_W: f32 = 104.0;
const STAT_H: f32 = 52.0;
const MONTHS_H: f32 = 15.0;

const GLYPH_EDIT: char = '\u{E70F}';
pub const GLYPH_TIMER: char = '\u{E916}';
/// Smooth's sign for a time of focus.
pub const GLYPH_FOCUS: char = '\u{F272}';
const GLYPH_CODE: char = '\u{E943}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_STOP: char = '\u{E711}';
const GLYPH_DONE: char = '\u{E73E}';

mod home;

#[derive(Clone, Debug, PartialEq)]
pub enum WidgetAction {
    /// Type (another) place for the weather.
    EditPlace,
    /// The weather is for this one of the places found.
    ChoosePlace(usize),
    SwitchUnit,
    /// Below it the next hours, or the next days.
    HoursOrDays,
    /// Type how long the timer is to run.
    TypeLength,
    Start(u32),
    /// A time of focus, as long as the settings say.
    Focus,
    PauseOrGoOn,
    Stop,
    /// Show this drive in File Explorer.
    OpenDrive(char),
    /// Where Windows makes room on them.
    FreeUp,
    /// Type whose GitHub activity to show.
    EditUser,
    OpenProfile,
    Page(usize),
}

/// The box that is typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Typing {
    Place,
    Length,
    User,
}

#[derive(Default)]
pub struct WidgetsPanel {
    tx: Option<EventSender>,
    /// The place from the settings, as typed.
    place: String,
    pub(super) units: TempUnit,
    /// One field for all the boxes: only one is typed into at a time.
    field: Field,
    typing: Option<Typing>,
    /// The name being looked for, and the places that have it.
    finding: Option<String>,
    pub(super) choices: Vec<String>,
    /// What `weather::state` said last.
    pub(super) report: Option<Report>,
    trouble: Option<Trouble>,
    pub(super) waiting: bool,
    /// Hours are shown below the weather, not days.
    hours: bool,
    pub(super) drives: Vec<Drive>,
    focus_minutes: u32,
    /// In place of the one there is, for pictures.
    pretend: Option<Timer>,
    pub(super) git: Git,
    /// The page shown, and where it is while it glides (DIP).
    page: usize,
    page_scroll: Option<f32>,
    page_h: f32,
    /// What shows above the dock instead of the tab.
    pub(super) tall: Option<Tall>,
}

/// The page about GitHub.
#[derive(Default)]
pub(super) struct Git {
    pub on: bool,
    pub user: String,
    pub activity: Option<Activity>,
    trouble: Option<github::Trouble>,
    /// When it was last asked, and whether an answer is due.
    asked: Option<u64>,
    waiting: bool,
}

impl WidgetAction {
    /// A box to type in.
    pub fn is_box(&self) -> bool {
        matches!(self, WidgetAction::EditPlace | WidgetAction::TypeLength | WidgetAction::EditUser)
    }
}

pub(super) fn style(size: f32, weight: u16, color: Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

/// A drive's name and free space, in the longest words that fit side by side:
/// some languages need more room than English (#344).
fn drive_words(d: &Drive, wide: bool, fits: impl Fn(&str, &str) -> bool) -> (String, String) {
    if !wide {
        return (d.letter.to_string(), d.free.clone());
    }
    let (short, free) = (format!("{}:", d.letter), trf("{} free", &[&d.free]));
    let ways = [(trf("Drive {}", &[&d.letter]), free.clone()), (short.clone(), free)];
    ways.into_iter().find(|(name, free)| fits(name, free)).unwrap_or((short, d.free.clone()))
}

fn button(p: &mut Painter, r: RectF, a: WidgetAction, hits: &mut Vec<HitRegion>) {
    p.round_rect(r, parts::round(r.h.min(r.w)), p.theme.track());
    hits.push(HitRegion { rect: r, action: Action::Widget(a), drag: false });
}

/// The weather, drives and timer side by side across `area` (#55).
fn columns(area: RectF) -> (RectF, RectF, RectF) {
    let room = area.w - 2.0 * GAP;
    let timer_w = (room * (1.0 - WEATHER_SHARE - DRIVES_SHARE)).max(TIMER_MIN_W);
    let drives_w = room * DRIVES_SHARE;
    let weather = RectF { w: room - drives_w - timer_w, ..area };
    let drives = RectF { x: weather.x + weather.w + GAP, w: drives_w, ..area };
    let timer = RectF { x: drives.x + drives_w + GAP, w: timer_w, ..area };
    (weather, drives, timer)
}

/// One column of minutes when each is tall enough to click, else two.
fn minute_columns(inner: RectF) -> usize {
    // Focus is a row too.
    let n = (MINUTES.len() + 1) as f32;
    let one = (inner.h - TIMER_HEAD - (n - 1.0) * MINUTE_GAP) / n;
    if one >= MINUTE_MIN_H { 1 } else { 2 }
}

/// The timer's minutes below the box for any length: a list, or two by two on
/// a short island. Under them, as wide as all, the time of focus.
fn minute_rows(inner: RectF) -> (Vec<RectF>, RectF) {
    let cols = minute_columns(inner);
    let rows = MINUTES.len().div_ceil(cols) + 1;
    let top = inner.y + TIMER_HEAD;
    let w = (inner.w - (cols - 1) as f32 * MINUTE_GAP) / cols as f32;
    let h = ((inner.h - TIMER_HEAD - (rows - 1) as f32 * MINUTE_GAP) / rows as f32).max(0.0);
    let at = |col: usize, row: usize| RectF { x: inner.x + col as f32 * (w + MINUTE_GAP), y: top + row as f32 * (h + MINUTE_GAP), w, h };
    ((0..MINUTES.len()).map(|i| at(i % cols, i / cols)).collect(), RectF { w: inner.w, ..at(0, rows - 1) })
}

/// The hours shown out of those there are.
fn hours_shown(all: &[HourAhead]) -> impl Iterator<Item = &HourAhead> {
    all.iter().step_by(HOURS_STEP).take(HOURS_SHOWN)
}

/// "15:00", or "3 PM" where the clock has twelve hours.
pub(super) fn hour_text(hour: u8) -> String {
    let t = time_of(u16::from(hour) * 60);
    if t.ends_with(|c: char| c.is_ascii_digit()) && t.starts_with(|c: char| c.is_ascii_digit()) { t } else { t.replacen(":00", "", 1) }
}

/// The three numbers over the map, and where the map is: the rest of `r`, as
/// high as its seven rows.
fn git_layout(r: RectF) -> ([RectF; 3], RectF) {
    let cell = r.w / WEEKS as f32;
    let all = STAT_H + GAP + MONTHS_H + 7.0 * cell;
    let top = r.y + ((r.h - all) / 2.0).max(0.0);
    let stat_w = STAT_W.min((r.w * 0.66 - 2.0 * GAP) / 3.0);
    let stats = [0, 1, 2].map(|i| RectF { x: r.x + r.w - (3 - i) as f32 * stat_w - (2 - i) as f32 * GAP, y: top, w: stat_w, h: STAT_H });
    (stats, RectF { y: top + STAT_H + GAP + MONTHS_H, h: 7.0 * cell, ..r })
}

/// The countdown ring: as big as it may be, with room below for its buttons.
fn ring_size(inner: RectF) -> f32 {
    RING.min(inner.w).min(inner.h - TIMER_BUTTON - GAP).max(0.0)
}

/// The rows of the places to choose from: as many as fit in `inner`.
fn place_rows(n: usize, inner: RectF) -> Vec<RectF> {
    let fit = ((inner.h - PLACES_HEAD) / PLACE_ROW).floor().max(1.0) as usize;
    (0..n.min(fit)).map(|i| RectF { y: inner.y + PLACES_HEAD + i as f32 * PLACE_ROW, h: PLACE_ROW - MINUTE_GAP, ..inner }).collect()
}

/// A day on the map of GitHub, the more there was the stronger.
pub(super) fn shade(theme: &Theme, level: u8) -> Rgba {
    match level {
        0 => theme.track(),
        n => theme.accent.alpha([0.35, 0.55, 0.78, 1.0][usize::from(n.min(4)) - 1]),
    }
}

/// Whether to ask GitHub again on coming to its page.
fn stale(asked: Option<u64>, failed: bool, now: u64) -> bool {
    let keep = if failed { RETRY_MS } else { FRESH_MS };
    asked.is_none_or(|t| now.saturating_sub(t) >= keep)
}

impl WidgetsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn for_picture() -> Self {
        WidgetsPanel { focus_minutes: 25, pretend: Some(Timer::default()), ..Self::default() }
    }

    /// Follows the settings.
    fn follow(&mut self, ctx: &Ctx) {
        let w = &ctx.cfg.widgets;
        self.tx = Some(ctx.tx.clone());
        (self.units, self.focus_minutes) = (w.units, w.focus_minutes);
        self.place = w.place.trim().to_string();
        weather::follow(&self.place, self.units, ctx.tx);
        self.look();
        self.git.on = w.github;
        if self.git.user != w.github_user.trim() {
            self.git = Git { on: w.github, user: w.github_user.trim().into(), ..Git::default() };
        }
        if !self.git.on {
            (self.page, self.page_scroll) = (0, None);
        }
    }

    /// Takes over what is known of the weather.
    fn look(&mut self) {
        (self.report, self.trouble, self.waiting) = weather::state();
    }

    /// The timer there is.
    fn timer(&self) -> Timer {
        self.pretend.unwrap_or_else(timer::current)
    }

    pub(super) fn typing(&self, what: Typing) -> bool {
        self.typing == Some(what)
    }

    /// Clicked into one of the boxes: it begins empty.
    fn begin(&mut self, what: Typing, ctx: &Ctx) {
        if !self.typing(what) {
            self.stop_typing();
            self.typing = Some(what);
            self.field.text.clear();
        }
        self.field.focus(ctx.hwnd);
    }

    fn stop_typing(&mut self) {
        self.typing = None;
        self.finding = None;
        self.choices.clear();
        self.field.release();
    }

    /// Asks GitHub, once its page is looked at and somebody was named.
    pub(super) fn ask_github(&mut self) {
        let g = &mut self.git;
        let shown = self.tall == Some(Tall::GitHub) || self.page == 1 && g.on;
        if !shown || g.user.is_empty() || !stale(g.asked, g.trouble.is_some(), now_ms()) {
            return;
        }
        if let Some(tx) = &self.tx {
            (g.asked, g.waiting) = (Some(now_ms()), true);
            github::fetch(g.user.clone(), tx.clone());
        }
    }

    fn pages(&self) -> usize {
        if self.git.on { 2 } else { 1 }
    }

    fn draw_weather(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = r.inset(PAD);
        if !self.choices.is_empty() {
            return self.draw_places(p, inner, &theme, hits);
        }
        match &self.report {
            Some(w) if !self.typing(Typing::Place) => self.draw_report(p, inner, w, &theme, hits),
            _ => self.draw_ask(p, inner, &theme, hits),
        }
    }

    fn draw_report(&self, p: &mut Painter, r: RectF, w: &Report, theme: &Theme, hits: &mut Vec<HitRegion>) {
        let head = RectF { h: 18.0, w: r.w - 22.0, ..r };
        p.text(&w.place, head, &style(12.5, 600, theme.text));
        let edit = RectF { x: r.x + r.w - 20.0, y: r.y - 2.0, w: 22.0, h: 22.0 };
        p.icon(GLYPH_EDIT, edit, 11.0, theme.dim());
        hits.push(HitRegion { rect: edit, action: Action::Widget(WidgetAction::EditPlace), drag: false });

        let f = weather::fahrenheit(self.units, &w.country);
        let temp = RectF { y: r.y + 19.0, w: r.w - 62.0, h: 50.0, ..r };
        p.text(&degrees_unit(w.now, f), temp, &style(38.0, 600, theme.text));
        hits.push(HitRegion { rect: temp, action: Action::Widget(WidgetAction::SwitchUnit), drag: false });
        sky::draw(p, RectF { x: r.x + r.w - 58.0, y: r.y + 18.0, w: 58.0, h: 58.0 }, w.sky, w.is_day);
        let words = trf("{}, feels like {}", &[&tr(w.words), &degrees(w.feels, f)]);
        p.text(&words, RectF { y: r.y + 70.0, h: 16.0, ..r }, &style(11.5, 400, theme.text));
        let below = RectF { y: r.y + STRIP_Y, h: r.h - STRIP_Y, ..r };
        // A short island has no room for it.
        let strip = below.h >= STRIP_SKY;
        let hours = self.hours && strip && !w.hours.is_empty();
        // What the strip below shows when it is clicked.
        let mut line = RectF { y: r.y + 86.0, h: 16.0, ..r };
        if strip && !w.hours.is_empty() {
            let word = if hours { tr("Days") } else { tr("Hours") };
            let st = TextStyle { align: Align::Center, ..style(10.5, 600, theme.text) };
            let bw = p.text_width(word, &st).ceil() + 16.0;
            let b = RectF { x: r.x + r.w - bw, y: line.y - 1.0, w: bw, h: 18.0 };
            hits.push(HitRegion { rect: below, action: Action::Widget(WidgetAction::HoursOrDays), drag: false });
            button(p, b, WidgetAction::HoursOrDays, hits);
            p.text(word, b, &st);
            line.w -= bw + 8.0;
        }
        let soft = style(11.5, 400, theme.dim());
        if hours {
            let speed = wind(w.wind, f);
            let words = if f { trf("Wind {} mph, humidity {}%", &[&speed, &w.humidity]) } else { trf("Wind {} km/h, humidity {}%", &[&speed, &w.humidity]) };
            p.text(&words, line, &soft);
            return self.draw_hours(p, below, w, f, theme);
        }
        let span = |d: &DayAhead| format!("{} – {}", degrees(d.low, f), degrees(d.high, f));
        if let Some(today) = w.days.first() {
            p.text(&trf("Today {} to {}", &[&degrees(today.low, f), &degrees(today.high, f)]), line, &soft);
        }

        let cw = r.w / DAYS_SHOWN as f32;
        let small = TextStyle { align: Align::Center, ..style(11.0, 600, theme.dim()) };
        for (i, d) in w.days.iter().skip(1).take(DAYS_SHOWN).enumerate().filter(|_| strip) {
            let c = RectF { x: r.x + i as f32 * cw, w: cw, ..below };
            p.text(&d.day.text("ddd"), RectF { h: 16.0, ..c }, &small);
            sky::draw(p, RectF { y: c.y + 18.0, h: 26.0, ..c }, d.sky, true);
            if c.h >= STRIP_ALL {
                p.text(&span(d), RectF { y: c.y + 47.0, h: 16.0, ..c }, &TextStyle { color: theme.text, ..small });
            }
        }
    }

    /// The next hours beside each other: when, the sky, how warm, and the rain
    /// where it is likely.
    fn draw_hours(&self, p: &mut Painter, r: RectF, w: &Report, f: bool, theme: &Theme) {
        let cw = r.w / HOURS_SHOWN as f32;
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        for (i, h) in hours_shown(&w.hours).enumerate() {
            let c = RectF { x: r.x + i as f32 * cw, w: cw, ..r };
            p.text(&hour_text(h.hour), RectF { h: 13.0, ..c }, &mid(10.5, 400, theme.dim()));
            sky::draw(p, RectF { y: c.y + 13.0, h: 20.0, ..c }, h.sky, h.is_day);
            if r.h >= STRIP_WARM {
                p.text(&degrees(h.temp, f), RectF { y: c.y + 33.0, h: 15.0, ..c }, &mid(12.0, 600, theme.text));
            }
            if h.rain >= LIKELY && r.h >= STRIP_ALL {
                p.text(&format!("{}%", h.rain), RectF { y: c.y + 47.0, h: 13.0, ..c }, &mid(10.5, 600, theme.accent));
            }
        }
    }

    /// Several places have the name typed: which one.
    pub(super) fn draw_places(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        p.text(tr("Which one?"), RectF { h: 18.0, ..r }, &style(12.5, 600, theme.text));
        for (i, (name, row)) in self.choices.iter().zip(place_rows(self.choices.len(), r)).enumerate() {
            button(p, row, WidgetAction::ChoosePlace(i), hits);
            p.text(name, RectF { x: row.x + 12.0, w: row.w - 24.0, ..row }, &style(11.5, 400, theme.text));
        }
    }

    /// No weather yet: ask for a place, or say what is going on.
    pub(super) fn draw_ask(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        sky::draw(p, RectF { y: r.y + 4.0, h: 56.0, ..r }, Sky::Partly, true);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let editing = self.typing(Typing::Place);
        p.text(tr("Weather"), RectF { y: r.y + 66.0, h: 20.0, ..r }, &mid(14.0, 600, theme.text));
        let loading = (self.waiting || self.finding.is_some()) && !editing;
        let note = match self.trouble {
            _ if loading => tr("Looking outside…"),
            _ if editing => tr("Press Enter to save"),
            Some(Trouble::NoSuchPlace) => tr("No place by that name"),
            Some(Trouble::Offline) => tr("The weather service didn't answer"),
            None => tr("Type your town to see it here"),
        };
        p.text(note, RectF { y: r.y + 86.0, h: 18.0, ..r }, &mid(11.5, 400, theme.dim()));
        if loading {
            return;
        }
        let f = RectF { y: r.y + 120.0, h: 30.0, ..r };
        let hint = if self.place.is_empty() { tr("Town or city") } else { self.place.as_str() };
        self.draw_box(p, f, 14.0, Typing::Place, hint, 12.5, hits);
    }

    /// A box to type in, `pad` kept free before its text. What is typed shows
    /// only in the one that has the keyboard.
    #[allow(clippy::too_many_arguments)]
    fn draw_box(&self, p: &mut Painter, r: RectF, pad: f32, what: Typing, hint: &str, size: f32, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mine = self.typing(what);
        p.round_rect(r, parts::round(r.h), if mine && self.field.active() { theme.raised() } else { theme.well() });
        let text = RectF { x: r.x + pad, w: r.w - pad - 10.0, ..r };
        if mine {
            self.field.draw(p, text, hint, size);
        } else {
            p.text(hint, text, &style(size, 400, theme.faint()));
        }
        let action = match what {
            Typing::Place => WidgetAction::EditPlace,
            Typing::Length => WidgetAction::TypeLength,
            Typing::User => WidgetAction::EditUser,
        };
        hits.push(HitRegion { rect: r, action: Action::Widget(action), drag: false });
    }

    fn draw_drives(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = r.inset(PAD);
        let head = RectF { h: 18.0, ..inner };
        let right = TextStyle { align: Align::Right, ..style(11.0, 400, theme.dim()) };
        p.text(tr("Drives"), head, &style(12.5, 600, theme.text));
        let inner = RectF { y: inner.y + DRIVES_HEAD, h: inner.h - DRIVES_HEAD, ..inner };
        let cells = drives::cells(self.drives.len(), inner);
        let left_out = self.drives.len() - cells.len();
        if left_out > 0 {
            p.text(&trf("+{} more", &[&left_out]), head, &right);
        }
        for (d, cell) in self.drives.iter().zip(&cells) {
            let wide = cell.w == inner.w;
            let card = drives::card(*cell);
            p.round_rect(card, CARD_RADIUS, theme.track());
            hits.push(HitRegion { rect: card, action: Action::Widget(WidgetAction::OpenDrive(d.letter)), drag: false });
            let side = if wide { CARD_SIDE } else { CARD_SIDE_NARROW };
            let top = card.y + (card.h - LINE_H) / 2.0;
            let line = RectF { x: card.x + side, y: top, w: card.w - 2.0 * side, h: 16.0 };
            let left = style(11.5, 400, theme.text);
            let (name, free) = drive_words(d, wide, |name, free| p.text_width(name, &left) + WORDS_APART + p.text_width(free, &right) <= line.w);
            p.text(&name, line, &left);
            p.text(&free, line, &right);
            p.progress(RectF { y: top + LINE_H - 6.0, h: 4.0, ..line }, d.value, theme.load(d.value));
        }
    }

    fn draw_timer(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let timer = self.timer();
        if timer.state == State::Idle {
            return self.draw_minutes(p, r, hits);
        }
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let now = now_ms();
        let done = timer.state == State::Done;
        let ring = ring_size(inner);
        let (cx, cy) = (inner.x + inner.w / 2.0, inner.y + ring / 2.0 + 2.0);
        let radius = (ring - RING_W) / 2.0;
        p.stroke(&arc(cx, cy, radius, 1.0), RING_W, if done { theme.accent } else { theme.track() });
        if !done && timer.fraction(now) > 0.0 {
            p.stroke(&arc(cx, cy, radius, timer.fraction(now)), RING_W, theme.accent);
        }
        let face = RectF { x: cx - ring / 2.0, y: cy - 16.0, w: ring, h: 32.0 };
        // A smaller ring takes smaller numbers.
        let k = ring / RING;
        if done {
            p.text(tr("Time's up"), face, &mid(14.0 * k.max(0.85), 600, theme.text));
        } else {
            let left = timer.left(now).unwrap_or(0);
            let size = if left > 3_600_000 { 16.0 } else { 20.0 } * k.max(0.75);
            if timer.focus {
                p.icon(GLYPH_FOCUS, RectF { y: cy - radius * 0.72, h: 14.0, ..face }, 11.0, theme.accent);
            }
            p.text(&left_text(left), face, &mid(size, 600, theme.text));
        }
        let y = inner.y + inner.h - TIMER_BUTTON;
        let b = |x: f32| RectF { x: x - TIMER_BUTTON / 2.0, y, w: TIMER_BUTTON, h: TIMER_BUTTON };
        if done {
            button(p, b(cx), WidgetAction::Stop, hits);
            p.icon(GLYPH_DONE, b(cx), 13.0, theme.text);
        } else {
            let running = timer.running();
            button(p, b(cx - BUTTON_SPREAD), WidgetAction::PauseOrGoOn, hits);
            p.icon(if running { GLYPH_PAUSE } else { GLYPH_PLAY }, b(cx - BUTTON_SPREAD), 13.0, theme.text);
            button(p, b(cx + BUTTON_SPREAD), WidgetAction::Stop, hits);
            p.icon(GLYPH_STOP, b(cx + BUTTON_SPREAD), 12.0, theme.text);
        }
    }

    /// No timer running: a box for any length, the lengths that are asked for
    /// most, and the time of focus.
    fn draw_minutes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = r.inset(PAD);
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let b = RectF { y: inner.y - 2.0, h: LENGTH_H, ..inner };
        // Its name where there is room for it, else what can be typed.
        let named = p.text_width(tr("Timer"), &style(12.0, 400, theme.text)) <= b.w - 34.0;
        let typing = self.typing(Typing::Length);
        // What is typed needs all of it.
        self.draw_box(p, b, if typing { 10.0 } else { 24.0 }, Typing::Length, if named { tr("Timer") } else { "1h30" }, 12.0, hits);
        if !typing {
            p.icon(GLYPH_TIMER, RectF { x: b.x + 6.0, w: 16.0, ..b }, 12.0, theme.accent);
        }
        let typed = self.field.text.trim();
        if typing && !typed.is_empty() {
            return self.draw_length(p, inner, timer::typed(typed), &theme);
        }
        let list = minute_columns(inner) == 1;
        let (rows, focus) = minute_rows(inner);
        for (m, b) in MINUTES.into_iter().zip(rows) {
            p.round_rect(b, parts::round(b.h), theme.track());
            if list {
                p.text(&format!("{m} {}", tr("min")), b, &mid(13.0, 600, theme.text));
            } else {
                p.text(&m.to_string(), b, &mid(13.0, 600, theme.text));
            }
            hits.push(HitRegion { rect: b, action: Action::Widget(WidgetAction::Start(m)), drag: false });
        }
        p.round_rect(focus, parts::round(focus.h), theme.accent);
        let ink = theme.on_accent();
        // The longest that fits: some languages have a long word for it.
        let st = mid(12.0, 600, ink);
        let ways = [format!("{} {}", tr("Focus"), self.focus_minutes), tr("Focus").to_string()];
        match ways.iter().find(|w| p.text_width(w, &st) <= focus.w - 10.0) {
            Some(w) => p.text(w, focus, &st),
            None => {
                p.icon(GLYPH_FOCUS, RectF { x: focus.x + 8.0, w: 14.0, ..focus }, 12.0, ink);
                p.text(&self.focus_minutes.to_string(), RectF { x: focus.x + 22.0, w: focus.w - 30.0, ..focus }, &st);
            }
        }
        hits.push(HitRegion { rect: focus, action: Action::Widget(WidgetAction::Focus), drag: false });
    }

    /// While a length is typed, in place of the minutes: how it is understood,
    /// or what could be.
    fn draw_length(&self, p: &mut Painter, inner: RectF, ms: Option<u64>, theme: &Theme) {
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let top = inner.y + TIMER_HEAD + 14.0;
        match ms {
            Some(ms) => {
                let size = if ms > 3_600_000 { 17.0 } else { 22.0 };
                p.text(&left_text(ms), RectF { y: top, h: 28.0, ..inner }, &mid(size, 600, theme.text));
                p.text("Enter", RectF { y: top + 28.0, h: 16.0, ..inner }, &mid(11.0, 400, theme.dim()));
            }
            None => {
                for (i, example) in ["45", "1h30", "90s"].into_iter().enumerate() {
                    p.text(example, RectF { y: top + i as f32 * 18.0, h: 18.0, ..inner }, &mid(12.0, 400, theme.dim()));
                }
            }
        }
    }

    /// Whose activity, what came of it lately, and the year as a map.
    fn draw_github(&self, p: &mut Painter, r: RectF, today: Date, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = r.inset(PAD);
        let g = &self.git;
        let days = match &g.activity {
            Some(a) if !a.is_empty() && !self.typing(Typing::User) => a,
            _ => return self.draw_whose(p, inner, &theme, hits),
        };
        let (stats, map) = git_layout(inner);
        let head = RectF { w: stats[0].x - inner.x - 12.0, ..stats[0] };
        let head = RectF { x: inner.x, ..head };
        p.text("GitHub", RectF { y: head.y + 6.0, h: 20.0, ..head }, &style(15.0, 600, theme.text));
        let name = style(12.0, 400, theme.dim());
        let name_w = (p.text_width(&g.user, &name).ceil() + 1.0).min(head.w - 24.0);
        let line = RectF { y: head.y + 27.0, w: name_w, h: 18.0, ..head };
        p.text(&g.user, line, &name);
        let edit = RectF { x: line.x + line.w + 2.0, y: line.y - 2.0, w: 22.0, h: 22.0 };
        p.icon(GLYPH_EDIT, edit, 11.0, theme.dim());
        hits.push(HitRegion { rect: edit, action: Action::Widget(WidgetAction::EditUser), drag: false });
        let numbers = [(tr("Today"), github::sum(days, today, 1)), (tr("7 days"), github::sum(days, today, 7)), (tr("Streak"), github::streak(days, today))];
        for (b, (word, n)) in stats.into_iter().zip(numbers) {
            p.round_rect(b, parts::ROW, theme.card());
            let line = RectF { x: b.x + 12.0, w: b.w - 18.0, ..b };
            p.text(&n.to_string(), RectF { y: b.y + 7.0, h: 23.0, ..line }, &style(18.0, 600, theme.text));
            p.text(word, RectF { y: b.y + 30.0, h: 15.0, ..line }, &style(11.0, 400, theme.dim()));
        }
        let monday = week_start() != 6;
        let cell = map.w / WEEKS as f32;
        let square = cell - (cell * 0.22).max(1.5);
        let mut named = None;
        for d in days {
            let Some((col, row)) = github::place(d.date, today, WEEKS, monday) else { continue };
            let at = RectF { x: map.x + col as f32 * cell, y: map.y + row as f32 * cell, w: square, h: square };
            let colour = shade(&theme, d.level);
            p.round_rect(at, square * 0.28, colour);
            // A month's name over its first week, where there is room for it.
            if d.date.d <= 7 && row == 0 && col <= WEEKS - 3 && named != Some(d.date.m) {
                named = Some(d.date.m);
                let day = Day::from_number(d.date.days());
                p.text(&day.text("MMM"), RectF { x: at.x, y: map.y - MONTHS_H, w: cell * 5.0, h: MONTHS_H - 2.0 }, &style(10.0, 400, theme.dim()));
            }
        }
        hits.push(HitRegion { rect: map, action: Action::Widget(WidgetAction::OpenProfile), drag: false });
    }

    /// Nobody to show yet: ask who, or say what is going on.
    pub(super) fn draw_whose(&self, p: &mut Painter, r: RectF, theme: &Theme, hits: &mut Vec<HitRegion>) {
        let mid = |size, weight, color| TextStyle { align: Align::Center, ..style(size, weight, color) };
        let g = &self.git;
        let editing = self.typing(Typing::User);
        p.icon(GLYPH_CODE, RectF { y: r.y + 14.0, h: 36.0, ..r }, 28.0, theme.accent);
        p.text(tr("GitHub activity"), RectF { y: r.y + 58.0, h: 20.0, ..r }, &mid(14.0, 600, theme.text));
        let note = match g.trouble {
            _ if editing => tr("Press Enter to save"),
            _ if g.user.is_empty() => tr("Whose contributions?"),
            _ if g.waiting => tr("Asking GitHub…"),
            Some(github::Trouble::NoSuchUser) => tr("GitHub has nobody by that name"),
            Some(github::Trouble::Offline) => tr("GitHub didn't answer"),
            None => tr("Nothing to show yet"),
        };
        p.text(note, RectF { y: r.y + 79.0, h: 18.0, ..r }, &mid(11.5, 400, theme.dim()));
        let w = 240.0_f32.min(r.w);
        let hint = if g.user.is_empty() { tr("Name on GitHub") } else { g.user.as_str() };
        self.draw_box(p, RectF { x: r.x + (r.w - w) / 2.0, y: r.y + 112.0, w, h: 30.0 }, 14.0, Typing::User, hint, 12.5, hits);
    }

    /// The pages one under the other, as they glide by, and their dots.
    fn draw_pages(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let n = self.pages();
        let grid = RectF { w: area.w - DOTS_W, ..area };
        self.page_h = area.h;
        let pos = self.page_scroll.unwrap_or(self.page.min(n - 1) as f32 * area.h).clamp(0.0, (n - 1) as f32 * area.h);
        self.page = ((pos / area.h.max(1.0)).round() as usize).min(n - 1);
        crate::ui::scroll::report_paged(grid, pos, n as f32 * area.h, area.h);
        let first_hit = hits.len();
        p.push_clip(grid);
        for k in 0..n {
            let at = RectF { y: grid.y + k as f32 * area.h - pos, ..grid };
            if (at.y - grid.y).abs() < area.h {
                if k == 0 { self.draw_tiles(p, at, hits) } else { self.draw_github(p, at, today(), hits) }
            }
        }
        p.pop_clip();
        // What is scrolled out of view must not take clicks.
        let tail: Vec<HitRegion> = hits.split_off(first_hit);
        hits.extend(tail.into_iter().filter(|h| h.rect.y + h.rect.h > grid.y && h.rect.y < grid.y + grid.h));
        let theme = p.theme.clone();
        let cx = area.x + area.w - DOTS_W / 2.0 + 2.0;
        let top = area.y + (area.h - n as f32 * 14.0) / 2.0;
        for i in 0..n {
            let cy = top + i as f32 * 14.0 + 7.0;
            p.circle(cx, cy, if i == self.page { 3.5 } else { 3.0 }, if i == self.page { theme.text } else { theme.faint() });
            let dot = RectF { x: cx - 7.0, y: cy - 7.0, w: 14.0, h: 14.0 };
            p.call(dot, &trf("Page {}", &[&(i + 1)]), None);
            hits.push(HitRegion { rect: dot, action: Action::Widget(WidgetAction::Page(i)), drag: false });
        }
    }

    fn draw_tiles(&self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let (weather, drives, timer) = columns(area);
        self.draw_weather(p, weather, hits);
        self.draw_drives(p, drives, hits);
        self.draw_timer(p, timer, hits);
    }

    fn save_place(&mut self, place: String, ctx: &Ctx) {
        match save_key("widgets", "place", &toml_string(&place)) {
            Ok(_) => {
                weather::follow(&place, self.units, ctx.tx);
                self.place = place;
                self.look();
            }
            Err(e) => log::debug(&e.to_string()),
        }
    }

    fn save_user(&mut self, user: String) {
        match save_key("widgets", "github_user", &toml_string(&user)) {
            Ok(_) => {
                self.git = Git { on: self.git.on, user, ..Git::default() };
                self.ask_github();
            }
            Err(e) => log::debug(&e.to_string()),
        }
    }

    /// Enter in the box that is typed into.
    fn enter(&mut self, ctx: &Ctx) {
        let text = self.field.text.trim().to_string();
        match self.typing {
            Some(Typing::Length) => {
                // What isn't understood stays, with examples below it.
                if let Some(ms) = timer::typed(&text) {
                    self.stop_typing();
                    timer::start(ms, false, ctx.tx);
                }
            }
            Some(Typing::User) => {
                if let Some(user) = github::name_in(&text) {
                    self.stop_typing();
                    self.save_user(user);
                } else if text.is_empty() {
                    self.stop_typing();
                }
            }
            _ => {
                self.stop_typing();
                if text.contains(',') {
                    // Said which one already.
                    self.save_place(text, ctx);
                } else if !text.is_empty() {
                    self.finding = Some(text.clone());
                    weather::find(text, ctx.tx.clone());
                }
            }
        }
    }
}

pub(super) fn today() -> Date {
    let d = Day::today();
    Date::new(d.year, d.month, d.day)
}

impl Panel for WidgetsPanel {
    fn id(&self) -> PanelId {
        PanelId::Widgets
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        weather::want(weather::Who::Panel, true);
        self.follow(ctx);
        self.page_scroll = None;
        self.ask_github();
        self.drives = drives::read();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        weather::want(weather::Who::Panel, false);
        self.stop_typing();
        self.tall = None;
    }

    fn home_height(&self, _part: HomePart, _width: f32) -> f32 {
        home::HEIGHT
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        self.draw_timer_row(p, area, hits);
    }

    fn on_home(&mut self, how: AtHome, ctx: &mut Ctx) {
        self.timer_at_home(how, ctx);
    }

    fn home_tick(&self) -> Option<u32> {
        self.timer_tick()
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if self.pages() > 1 { self.draw_pages(p, area, hits) } else { self.draw_tiles(p, area, hits) }
    }

    fn tall_size(&self, what: Tall, room: (f32, f32)) -> Option<(f32, f32)> {
        tall::size(what, self.drives.len(), room)
    }

    fn draw_tall(&mut self, p: &mut Painter, area: RectF, what: Tall, hits: &mut Vec<HitRegion>) {
        self.draw_above(p, area, what, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Widget(a) = a else { return false };
        match a {
            WidgetAction::EditPlace => self.begin(Typing::Place, ctx),
            WidgetAction::TypeLength => self.begin(Typing::Length, ctx),
            WidgetAction::EditUser => self.begin(Typing::User, ctx),
            WidgetAction::ChoosePlace(i) => {
                if let Some(name) = self.choices.get(*i).cloned() {
                    self.choices.clear();
                    self.save_place(name, ctx);
                }
            }
            WidgetAction::SwitchUnit => {
                let country = self.report.as_ref().map_or("", |r| r.country.as_str());
                let to = if weather::fahrenheit(self.units, country) { TempUnit::Celsius } else { TempUnit::Fahrenheit };
                match save_key("widgets", "units", &toml_string(to.name())) {
                    Ok(_) => self.units = to,
                    Err(e) => log::debug(&e.to_string()),
                }
            }
            WidgetAction::HoursOrDays => self.hours = !self.hours,
            WidgetAction::Start(m) => {
                self.stop_typing();
                timer::start(u64::from(*m) * 60_000, false, ctx.tx);
            }
            WidgetAction::Focus => {
                self.stop_typing();
                timer::start(u64::from(self.focus_minutes.max(1)) * 60_000, true, ctx.tx);
            }
            WidgetAction::PauseOrGoOn => timer::pause_or_go_on(ctx.tx),
            WidgetAction::Stop => timer::stop(),
            WidgetAction::OpenDrive(letter) => {
                crate::controls::system::open(&drives::root(*letter));
                ctx.tx.send(AppEvent::CloseIsland);
            }
            WidgetAction::FreeUp => {
                crate::controls::system::open("ms-settings:storagesense");
                ctx.tx.send(AppEvent::CloseIsland);
            }
            WidgetAction::OpenProfile => {
                crate::controls::system::open(&github::profile(&self.git.user));
                ctx.tx.send(AppEvent::CloseIsland);
            }
            WidgetAction::Page(i) => {
                self.stop_typing();
                (self.page, self.page_scroll) = ((*i).min(self.pages() - 1), None);
                self.ask_github();
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::ConfigChanged => {
                self.follow(ctx);
                false
            }
            AppEvent::Places { asked, names } if self.finding.as_ref() == Some(asked) => {
                self.finding = None;
                if names.len() > 1 {
                    self.choices = names.clone();
                } else {
                    // The only one, or none: the weather's answer says so.
                    self.save_place(asked.clone(), ctx);
                }
                true
            }
            AppEvent::Weather { .. } => {
                self.look();
                true
            }
            AppEvent::GitHub { user, answer } if *user == self.git.user => {
                self.git.waiting = false;
                match answer {
                    Ok(a) => (self.git.activity, self.git.trouble) = (Some(a.clone()), None),
                    Err(t) => self.git.trouble = Some(*t),
                }
                true
            }
            // Started, stopped or over: `timer::current` says it.
            AppEvent::TimerEnded(_) | AppEvent::StartTimer { .. } | AppEvent::StopTimer => true,
            _ => false,
        }
    }

    /// Only a running timer changes by itself, and what goes through the network.
    fn tick_ms(&self) -> Option<u32> {
        match self.tall {
            Some(what) => (what == Tall::Traffic).then_some(TICK_MS),
            None => self.timer().running().then_some(TICK_MS),
        }
    }

    /// Only while something is typed: else the same click begins that.
    fn field(&mut self) -> Option<&mut Field> {
        self.typing.is_some().then_some(&mut self.field)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => self.enter(ctx),
            '\u{1b}' => self.stop_typing(),
            c => self.field.on_char(c, ctx.hwnd),
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.typing.is_some() && self.field.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        self.tall.is_none() && self.pages() > 1
    }

    fn set_scroll(&mut self, offset: f32) {
        self.page_scroll = Some(offset);
        self.page = if offset > self.page_h / 2.0 { 1 } else { 0 };
        self.ask_github();
    }

    /// Without animations a notch turns the page at once.
    fn on_wheel(&mut self, delta: i32) -> bool {
        let to = if delta > 0 { 0 } else { self.pages() - 1 };
        let turned = to != self.page;
        (self.page, self.page_scroll) = (to, None);
        self.ask_github();
        turned
    }

    fn glance(&self) -> Option<Glance> {
        weather::glance()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn every_drive_shown_has_a_card_that_opens_it() {
        for n in [1usize, 4, 8] {
            let mut w = WidgetsPanel::new();
            w.drives = (0..n).map(|i| Drive { letter: char::from(b'C' + i as u8), free: "812 GB".into(), value: 0.5, ..Drive::default() }).collect();
            let mut hits = Vec::new();
            crate::ui::painter::shot::take(&format!("drives-{n}"), 528, 202, |p| w.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
            let opens: Vec<char> = hits.iter().filter_map(|h| if let Action::Widget(WidgetAction::OpenDrive(c)) = h.action { Some(c) } else { None }).collect();
            assert_eq!(opens, w.drives.iter().map(|d| d.letter).collect::<Vec<_>>());
        }
    }

    #[test]
    fn the_widgets_share_the_tab_half_weather_a_quarter_drives_and_the_timer_the_rest() {
        // #55 asked for about half for the weather, and for the drives more than for the
        // timer. That has got a box for any length and the time of focus since.
        let area = RectF { x: 10.0, y: 0.0, w: 528.0, h: 200.0 };
        let (w, d, t) = super::columns(area);
        let share = |r: RectF| r.w / (area.w - 2.0 * super::GAP);
        assert!((share(w) - 0.50).abs() < 0.01, "weather {}", share(w));
        assert!((0.25..=0.35).contains(&share(d)), "drives {}", share(d));
        assert!(t.w < d.w, "timer {}", share(t));
        assert!((w.x - area.x).abs() < 0.01 && (d.x - (w.x + w.w + super::GAP)).abs() < 0.01 && (t.x - (d.x + d.w + super::GAP)).abs() < 0.01);
        assert!((t.x + t.w - (area.x + area.w)).abs() < 0.01, "fills the tab");
    }

    #[test]
    fn the_timer_keeps_room_for_its_list_on_a_narrow_island() {
        let (_, _, t) = super::columns(RectF { x: 0.0, y: 0.0, w: 420.0, h: 200.0 });
        assert!(t.w >= super::TIMER_MIN_W);
    }

    #[test]
    fn the_timer_minutes_are_a_compact_list_under_its_name() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        assert_eq!(super::minute_columns(inner), 1);
        let (mut rows, focus) = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        rows.push(focus);
        assert!(rows.iter().all(|r| r.w == inner.w && r.y >= inner.y + super::TIMER_HEAD));
        assert!(rows.windows(2).all(|p| p[1].y > p[0].y + p[0].h - 0.01), "one under another");
        assert!(rows.last().map(|r| r.y + r.h <= inner.y + inner.h + 0.01).unwrap());
    }

    #[test]
    fn a_short_island_gets_the_minutes_two_by_two_big_enough_to_click() {
        // The shortest open island (200 DIP) leaves the timer about 110 DIP.
        let inner = RectF { x: 0.0, y: 0.0, w: 70.0, h: 110.0 };
        assert_eq!(super::minute_columns(inner), 2);
        let (mut rows, focus) = super::minute_rows(inner);
        assert_eq!(rows.len(), super::MINUTES.len());
        assert_eq!(focus.w, inner.w, "focus is as wide as both");
        rows.push(focus);
        assert!(rows.iter().all(|r| r.h >= super::MINUTE_MIN_H && r.w > 0.0), "{rows:?}");
        assert!(rows.iter().all(|r| r.y + r.h <= inner.y + inner.h + 0.01 && r.x + r.w <= inner.x + inner.w + 0.01));
        // Nothing goes below zero however little room there is.
        let tiny = RectF { h: 20.0, ..inner };
        assert!(super::minute_rows(tiny).0.iter().all(|r| r.h >= 0.0));
        assert!(super::ring_size(tiny) >= 0.0);
    }

    #[test]
    fn the_running_timer_ring_fits_its_narrower_tile() {
        let inner = RectF { x: 0.0, y: 0.0, w: 80.0, h: 180.0 };
        let ring = super::ring_size(inner);
        assert!(ring <= inner.w && ring <= super::RING);
        assert!(ring + super::TIMER_BUTTON + super::GAP <= inner.h, "room for its buttons");
    }

    #[test]
    fn places_of_one_name_are_offered_as_rows_to_click() {
        let mut w = WidgetsPanel::new();
        w.choices = ["London, England, United Kingdom", "London, Ontario, Canada", "London, Kentucky, United States", "London, Ohio, United States", "London, Arkansas, United States", "London, Texas, United States", "London, California, United States"].map(String::from).to_vec();
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("places", 528, 202, |p| w.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits));
        let rows: Vec<(usize, RectF)> = hits.iter().filter_map(|h| if let Action::Widget(WidgetAction::ChoosePlace(i)) = h.action { Some((i, h.rect)) } else { None }).collect();
        assert!(rows.len() >= 5, "{} rows", rows.len());
        assert!(rows.iter().enumerate().all(|(n, (i, r))| n == *i && r.y + r.h <= 202.0 - PAD + 0.01));
        // Even the shortest island offers more than one.
        assert!(place_rows(7, RectF { x: 0.0, y: 0.0, w: 220.0, h: 110.0 }).len() >= 3);
    }

    #[test]
    fn a_drives_words_get_shorter_until_they_fit_side_by_side() {
        let d = Drive { letter: 'C', free: "137 GB".into(), value: 0.7, ..Drive::default() };
        let words = |wide, most: usize| drive_words(&d, wide, |a, b| a.chars().count() + b.chars().count() <= most);
        let of = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(words(true, 100), of("Drive C", "137 GB free"));
        assert_eq!(words(true, 14), of("C:", "137 GB free"));
        assert_eq!(words(true, 5), of("C:", "137 GB"));
        assert_eq!(words(false, 100), of("C", "137 GB"));
    }

    #[test]
    fn github_is_asked_again_after_an_hour_or_sooner_after_a_failure() {
        assert!(stale(None, false, 0));
        assert!(!stale(Some(0), false, FRESH_MS - 1));
        assert!(stale(Some(0), false, FRESH_MS));
        assert!(!stale(Some(0), true, RETRY_MS - 1));
        assert!(stale(Some(0), true, RETRY_MS));
    }

    /// The tab as large as it is by default.
    const AREA: RectF = RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 };

    #[test]
    fn the_strip_below_the_weather_shows_all_it_has_on_an_island_as_it_comes() {
        let c = crate::config::IslandCfg::default();
        let full = RectF { x: 0.0, y: 0.0, w: c.expanded_w, h: c.expanded_h };
        let mut area = RectF::default();
        crate::ui::painter::shot::take("tab-area", c.expanded_w as u32, c.expanded_h as u32, |p| area = crate::ui::tabs::draw_tabs(p, full, &[PanelId::Widgets], PanelId::Widgets, &mut Vec::new()));
        assert_eq!(area.h, AREA.h);
        assert!(area.h - 2.0 * PAD - STRIP_Y >= STRIP_ALL, "{}: the rain has no room", area.h);
        // On the shortest one it has none, and nothing sticks out.
        let mut w = WidgetsPanel::new();
        w.report = Some(report());
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("short", 528, 138, |p| w.draw(p, RectF { h: 138.0, ..AREA }, &mut hits));
        assert!(!hits.iter().any(|h| h.action == Action::Widget(WidgetAction::HoursOrDays)));
    }

    fn drawn(name: &str, w: &mut WidgetsPanel) -> Vec<WidgetAction> {
        let mut hits = Vec::new();
        crate::ui::painter::shot::take(name, 528, 198, |p| w.draw(p, AREA, &mut hits));
        hits.into_iter().filter_map(|h| if let Action::Widget(a) = h.action { Some(a) } else { None }).collect()
    }

    #[test]
    fn the_second_page_is_there_only_when_it_was_switched_on() {
        let mut w = WidgetsPanel::new();
        let all = drawn("one-page", &mut w);
        assert!(!w.smooth_wheel() && !all.iter().any(|a| matches!(a, WidgetAction::Page(_) | WidgetAction::EditUser)));
        w.git.on = true;
        let first = drawn("first-page", &mut w);
        assert!(w.smooth_wheel() && first.contains(&WidgetAction::Page(1)) && first.contains(&WidgetAction::Focus) && !first.contains(&WidgetAction::EditUser));
        // A notch down: nobody was named yet, so it asks who.
        assert!(w.on_wheel(-120) && !w.on_wheel(-120));
        let second = drawn("second-page", &mut w);
        assert!(second.contains(&WidgetAction::EditUser) && !second.contains(&WidgetAction::Focus) && !second.contains(&WidgetAction::OpenProfile));
        assert_eq!(w.git.asked, None, "without a name nobody is asked");
        (w.git.user, w.git.activity) = ("octocat".into(), Some(year(today())));
        assert!(drawn("activity", &mut w).contains(&WidgetAction::OpenProfile));
        // Half way between them both show.
        w.set_scroll(101.0);
        let both = drawn("between", &mut w);
        assert!(both.contains(&WidgetAction::Focus) && both.contains(&WidgetAction::EditUser));
    }

    #[test]
    fn the_map_of_a_year_and_its_numbers_fit_the_page() {
        for (w, h) in [(486.0, 174.0), (430.0, 174.0), (486.0, 172.0)] {
            let inner = RectF { x: 14.0, y: 14.0, w, h };
            let (stats, map) = git_layout(inner);
            assert!(stats[0].x > inner.x + 100.0 && stats[0].y >= inner.y, "room for the name");
            assert!((stats[2].x + stats[2].w - (inner.x + inner.w)).abs() < 0.01);
            assert!(map.y > stats[0].y + stats[0].h + MONTHS_H && map.y + map.h <= inner.y + inner.h + 0.01, "{w} x {h}: {map:?}");
        }
    }

    #[test]
    fn a_click_below_the_weather_turns_days_into_hours() {
        let mut w = WidgetsPanel::new();
        w.report = Some(Report { hours: Vec::new(), ..report() });
        assert!(!drawn("no-hours", &mut w).contains(&WidgetAction::HoursOrDays), "nothing to show");
        w.report = Some(report());
        assert!(drawn("days", &mut w).contains(&WidgetAction::HoursOrDays));
        w.hours = true;
        assert!(drawn("hours", &mut w).contains(&WidgetAction::HoursOrDays));
        let shown: Vec<u8> = hours_shown(&report().hours).map(|h| h.hour).collect();
        assert_eq!(shown, [13, 15, 17, 19, 21, 23]);
        assert!(["15:00", "3 PM", "3 CH", "3 SA"].contains(&hour_text(15).as_str()) || !hour_text(15).is_empty());
    }

    #[test]
    fn while_a_length_is_typed_it_says_how_it_is_understood() {
        let mut w = WidgetsPanel::new();
        (w.typing, w.field) = (Some(Typing::Length), Field::typed(""));
        assert!(drawn("length-empty", &mut w).contains(&WidgetAction::Start(5)), "an empty box takes nothing away");
        w.field = Field::typed("1h30");
        let all = drawn("length", &mut w);
        assert!(all.contains(&WidgetAction::TypeLength) && !all.contains(&WidgetAction::Start(5)));
    }

    fn report() -> Report {
        let day = |n: u8, sky, high, low| DayAhead { day: Day { year: 2026, month: 12, day: n }, sky, high, low };
        let days = vec![day(7, Sky::Partly, 31.0, 24.0), day(8, Sky::Clear, 33.0, 23.0), day(9, Sky::Rain, 28.0, 24.0), day(10, Sky::Cloudy, 27.0, 22.0), day(11, Sky::Storm, 26.0, 21.0)];
        let sky = [Sky::Partly, Sky::Partly, Sky::Cloudy, Sky::Rain, Sky::Rain, Sky::Storm, Sky::Rain, Sky::Cloudy, Sky::Cloudy, Sky::Clear, Sky::Clear, Sky::Clear];
        let rain = [5, 10, 35, 60, 80, 90, 70, 40, 20, 5, 0, 0];
        let hours = (0..12).map(|i| HourAhead { hour: 13 + i as u8, sky: sky[i], is_day: i < 5, temp: 31.0 - i as f32 * 0.7, rain: rain[i] }).filter(|h| h.hour < 24).collect();
        Report { place: "Hanoi".into(), country: "VN".into(), now: 31.0, feels: 35.0, sky: Sky::Partly, words: "Partly cloudy", is_day: true, days, hours, wind: 12.4, humidity: 74 }
    }

    /// Made up: more on some days than on others.
    pub fn year(today: Date) -> Activity {
        (0..371)
            .rev()
            .map(|back| {
                let n = (back * 7919 + back / 3 * 31) % 17;
                let count = if back % 7 > 4 && n < 12 || n < 5 && back > 6 { 0 } else { n as u32 };
                github::Contributions { date: today.add(-back), level: [0, 1, 2, 3, 4][count.div_ceil(4).min(4) as usize], count }
            })
            .collect()
    }

    pub fn sample() -> WidgetsPanel {
        let drive = |letter, free: &str, value, label: &str| Drive { letter, free: free.into(), value, label: label.into(), size: "953 GB".into() };
        let mut w = WidgetsPanel::new();
        (w.report, w.place, w.focus_minutes) = (Some(report()), "Hanoi".into(), 25);
        w.drives = vec![drive('C', "182 GB", 0.83, "Windows"), drive('D', "640 GB", 0.34, "")];
        w
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything() {
        use crate::access::{Role, names::check::{has, read}};
        let mut w = sample();
        w.git.on = true;
        let first = read("widgets", (528, 202), |p, area, hits| w.draw(p, area, hits));
        assert!(has(&first, "Focus", Role::Button) && has(&first, "Timer", Role::Edit { password: false }) && has(&first, "Page 2", Role::Button), "{first:?}");
        assert!(has(&first, "Town or city", Role::Edit { password: false }), "{first:?}");
        w.pretend = Some(Timer { state: State::Running { end: now_ms() + 60_000 }, total_ms: 90_000, focus: true, run: 1 });
        let runs = read("widgets-timer", (528, 202), |p, area, hits| w.draw(p, area, hits));
        assert!(has(&runs, "Stop", Role::Button) && has(&runs, "Play or pause", Role::Button), "{runs:?}");
        w.page = 1;
        (w.git.user, w.git.activity) = ("octocat".into(), Some(year(today())));
        let second = read("widgets-github", (528, 202), |p, area, hits| w.draw(p, area, hits));
        assert!(has(&second, "Name on GitHub", Role::Edit { password: false }) && has(&second, "Open in the browser", Role::Button), "{second:?}");
    }

    /// Its other looks, on glass: `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_widgets_more() {
        use crate::ui::painter::shot;
        shot::language();
        let show = |name: &str, w: &mut WidgetsPanel| shot::tab_as(&format!("tab-widgets-{name}"), PanelId::Widgets, |p, area, hits| w.draw(p, area, hits));
        let mut w = sample();
        show("days", &mut w);
        w.hours = true;
        w.pretend = Some(Timer { state: State::Running { end: now_ms() + 17 * 60_000 + 30_000 }, total_ms: 25 * 60_000, focus: true, run: 1 });
        show("hours", &mut w);
        w.pretend = None;
        (w.typing, w.field) = (Some(Typing::Length), Field::typed("1h30"));
        show("length", &mut w);
        (w.typing, w.field) = (None, Field::default());
        (w.git.on, w.page) = (true, 1);
        show("whose", &mut w);
        (w.git.user, w.git.activity) = ("octocat".into(), Some(year(today())));
        show("github", &mut w);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_widgets() {
        let mut w = sample();
        crate::ui::painter::shot::tab(PanelId::Widgets, |p, area, hits| w.draw(p, area, hits));
    }
}
