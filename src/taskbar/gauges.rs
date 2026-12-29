//! What the dock measures: processor, memory, the drive, the network, the weather,
//! the screen time, GitHub and what is left of the AI plans, each a picture with a
//! word or two beside it, and the desktop's picture. They are read only while a
//! dock is out, and drawn again only when their words change.
//! The sign of a camera in use is here too.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};

use smooth_core::config::{Ai, Detail, Seat};
use smooth_core::usage::{Plan, Window, seats};

use super::Host;
use super::hide::Place;
use super::islands::{Flow, Shades, Width};
use super::layout::{GAUGES, Gauge};
use crate::ai::limits;
use crate::config::BarDisk;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::screentime;
use crate::taskmgr::panel::fmt_mem;
use crate::taskmgr::sys;
use crate::ui::curves::arc;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::widgets::{github, weather};
use windows::Foundation::Numerics::Vector2;

/// The next look at what changes all the time, on the first bar.
pub(super) const TIMER_GAUGES: usize = 22;
const LOOK_MS: u32 = 2000;
/// The processor's load needs two looks: the second comes soon.
const SOON_MS: u32 = 250;
/// How many looks the processor's line shows: a minute.
const POINTS: usize = 30;

/// Over the first a gauge warns, over the second it is nearly at its end.
const HIGH: f32 = 0.8;
const FULL: f32 = 0.92;

const GLYPH_CPU: char = '\u{E950}';
const GLYPH_MEMORY: char = '\u{EEA0}';
const GLYPH_DISK: char = '\u{EDA2}';
/// The sign of its tab.
const GLYPH_TIME: char = '\u{E823}';
/// That of GitHub, as in its tab.
const GLYPH_CODE: char = '\u{E943}';

/// Room for this much text, so that the dock doesn't twitch with every digit.
const LIKE: &str = "88%";
const NUMBER: (f32, u16) = (13.0, 600);
const WORD: (f32, u16) = (12.5, 400);
const RING: f32 = 24.0;
const CHART_W: f32 = 52.0;
const CHART_H: f32 = 18.0;
/// A speed is never longer than this for long.
const LIKE_SPEED: &str = "88.8 MB/s";
/// One day on GitHub, the days that show, and how often it is asked.
const DAY: f32 = 10.0;
const DAYS: usize = 7;
const GITHUB_AGAIN: Duration = Duration::from_secs(3600);
/// The desktop's picture: how wide, how far from the glass's sides, and how many
/// pixels it is kept with.
const PICTURE_W: f32 = 74.0;
const PICTURE_INSET: f32 = 5.0;
const PICTURE_PX: u32 = 168;
/// Down a side dock: the picture, and the line under it.
const SIDE_LINE: f32 = 14.0;
const SIDE_TEXT: f32 = 11.0;
const SIDE_PAD: f32 = 4.0;

/// A plan's one number: how much of it is used, how much of the ring is drawn
/// for that, and whose it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub used: f32,
    pub shown: f32,
    pub name: String,
}

/// What a gauge shows. Numbers go from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub enum Face {
    /// A glyph, a number and its last minute as a line.
    Chart { load: f32, points: Vec<f32> },
    /// A ring round a glyph, a number, and more in quieter words; `like` is as
    /// long as those can get.
    Ring { load: f32, glyph: char, text: String, more: String, like: String },
    Sky { sky: crate::widgets::sky::Sky, day: bool, text: String },
    /// A glyph and words; `short` for a dock down a side.
    Words { glyph: char, text: String, short: String },
    Plans { list: Vec<Share>, detail: Detail },
    /// There is nothing to measure yet; a click says why.
    Quiet { glyph: char, text: String },
    /// Down and up.
    Speeds { down: String, up: String },
    /// How much today, and how dark each of the last days is, today last.
    Days { count: String, levels: [u8; DAYS] },
    Picture(Option<ID2D1Bitmap1>),
}

/// Where a gauge stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// On an island of its own.
    Island,
    /// Among others in one long dock.
    Long,
    /// Down a side: what it says is under its picture.
    Side,
}

pub(super) fn percent(v: f32) -> String {
    format!("{}%", (v.clamp(0.0, 1.0) * 100.0).round() as u32)
}

/// How bad it is: 0 fine, 1 high, 2 nearly full.
fn level(v: f32) -> u8 {
    u8::from(v > HIGH) + u8::from(v > FULL)
}

impl Face {
    /// Whether anybody could tell the two apart by what they say: the line of
    /// the processor alone is no reason to draw the dock again.
    fn says(&self, other: &Face) -> bool {
        match (self, other) {
            (Face::Chart { load: a, .. }, Face::Chart { load: b, .. }) => (percent(*a), level(*a)) == (percent(*b), level(*b)),
            (Face::Ring { load: a, text: t, more: m, .. }, Face::Ring { load: b, text: u, more: n, .. }) => (t, m, level(*a)) == (u, n, level(*b)),
            _ => self == other,
        }
    }

    /// How long it is (DIP) with its icons `k` times as large as usual.
    pub(super) fn len(&self, how: How, k: f32, width: Width) -> f32 {
        let round = matches!(self, Face::Plans { detail: Detail::Rings, .. });
        match how {
            How::Side if round => (RING + 2.0 * SIDE_PAD) * k,
            How::Side => (RING + SIDE_LINE + 2.0 * SIDE_PAD) * k,
            _ => {
                let mut f = Flow::measuring(width, k);
                self.flow(&mut f, how, &Shades::default());
                f.x.ceil()
            }
        }
    }

    pub(super) fn draw(&self, p: &mut Painter, cell: RectF, how: How, k: f32, c: &Shades, width: Width) {
        if how == How::Side {
            return self.stacked(p, cell, k, c);
        }
        let round = matches!(self, Face::Plans { detail: Detail::Rings, .. });
        // What is alone on a round island stands in its middle.
        let x = if round { cell.x + (cell.w - RING * k) / 2.0 } else { cell.x };
        let mut f = Flow::drawing(p, width, k, RectF { x, ..cell });
        if round {
            return self.picture(&mut f, c);
        }
        self.flow(&mut f, how, c);
    }

    /// Its ring, or its glyph.
    fn picture(&self, f: &mut Flow, c: &Shades) {
        let k = f.k;
        match self {
            Face::Chart { .. } => f.icon(GLYPH_CPU, 15.0, c.dim),
            Face::Ring { load, glyph, .. } => f.add(RING, |p, r| {
                ring(p, r, 11.0 * k, 2.4 * k, *load, c.load(*load), c.track);
                p.icon(*glyph, r, 10.0 * k, c.dim);
            }),
            Face::Words { glyph, .. } => f.icon(*glyph, 15.0, c.dim),
            Face::Quiet { glyph, .. } => f.icon(*glyph, 14.0, c.dim),
            Face::Speeds { .. } => f.icon('\u{E896}', 14.0, c.accent),
            Face::Days { .. } => f.icon(GLYPH_CODE, 14.0, c.dim),
            Face::Picture(b) => f.add(PICTURE_W, |p, r| {
                let h = (r.h - 2.0 * PICTURE_INSET * k).max(0.0);
                let r = RectF { y: r.y + (r.h - h) / 2.0, h, ..r };
                match b {
                    Some(b) => p.image(b, r, h.min(r.w) / 2.0),
                    None => p.round_rect(r, h.min(r.w) / 2.0, c.track),
                }
            }),
            Face::Sky { sky, day, .. } => f.add(18.0, |p, r| {
                let side = 18.0 * k;
                crate::widgets::sky::draw(p, RectF { y: r.y + (r.h - side) / 2.0, h: side, ..r }, *sky, *day);
            }),
            // One small thing, quiet until a plan is nearly used up.
            Face::Plans { list, .. } => f.add(RING, |p, r| {
                for (i, s) in list.iter().take(3).enumerate() {
                    let colour = if s.used > HIGH { c.load(s.used) } else { c.dim };
                    ring(p, r, (10.6 - 3.7 * i as f32) * k, 2.3 * k, s.shown, colour, c.load_track(s.used));
                }
            }),
        }
    }

    /// All of it from left to right.
    fn flow(&self, f: &mut Flow, how: How, c: &Shades) {
        let (before, after) = match (how, self) {
            (How::Island, Face::Plans { detail: Detail::Rings, .. }) => (0.0, 0.0),
            (_, Face::Picture(_)) => (PICTURE_INSET, PICTURE_INSET),
            // It shares the island of Windows' signs.
            (How::Island, Face::Sky { .. }) => (6.0, 7.0),
            (How::Island, _) => (10.0, 14.0),
            (_, Face::Plans { detail: Detail::Rings, .. }) => (4.0, 4.0),
            _ => (6.0, 7.0),
        };
        f.gap(before);
        match self {
            Face::Chart { load, points } => {
                self.picture(f, c);
                f.gap(7.0);
                f.sized(&percent(*load), LIKE, NUMBER, c.text);
                f.gap(8.0);
                let k = f.k;
                f.add(CHART_W, |p, r| {
                    let h = CHART_H * k;
                    chart(p, RectF { y: r.y + (r.h - h) / 2.0, h, ..r }, points, 1.6 * k, c.load(*load));
                });
            }
            Face::Ring { text, more, like, .. } => {
                self.picture(f, c);
                f.gap(8.0);
                f.sized(text, LIKE, NUMBER, c.text);
                if !like.is_empty() {
                    f.gap(6.0);
                    f.sized(more, like, WORD, c.dim);
                }
            }
            Face::Sky { text, .. } | Face::Words { text, .. } => {
                self.picture(f, c);
                f.gap(6.0);
                f.sized(text, text, NUMBER, c.text);
            }
            Face::Quiet { text, .. } => {
                self.picture(f, c);
                f.gap(7.0);
                f.sized(text, text, WORD, c.dim);
            }
            Face::Speeds { down, up } => {
                for (arrow, v, before) in [("\u{2193}", down, 0.0), ("\u{2191}", up, 8.0)] {
                    f.gap(before);
                    f.sized(arrow, arrow, NUMBER, c.accent);
                    f.gap(3.0);
                    f.sized(v, LIKE_SPEED, WORD, c.text);
                }
            }
            Face::Days { count, levels } => {
                self.picture(f, c);
                f.gap(8.0);
                f.sized(count, "88", NUMBER, c.text);
                f.gap(5.0);
                f.sized(tr("today"), tr("today"), WORD, c.dim);
                f.gap(9.0);
                let k = f.k;
                for (i, level) in levels.iter().enumerate() {
                    f.gap(if i > 0 { 3.0 } else { 0.0 });
                    f.add(DAY, |p, r| {
                        let side = DAY * k;
                        p.round_rect(RectF { y: r.y + (r.h - side) / 2.0, h: side, ..r }, 3.0 * k, shade_of(*level, c));
                    });
                }
            }
            Face::Picture(_) | Face::Plans { detail: Detail::Rings, .. } => self.picture(f, c),
            Face::Plans { list, detail } => {
                let k = f.k;
                for (i, s) in list.iter().enumerate() {
                    f.gap(if i > 0 { 12.0 } else { 0.0 });
                    f.add(20.0, |p, r| ring(p, r, 8.5 * k, 3.0 * k, s.shown, c.load(s.used), c.load_track(s.used)));
                    f.gap(7.0);
                    if *detail == Detail::Names {
                        f.sized(&s.name, &s.name, WORD, c.dim);
                        f.gap(5.0);
                    }
                    f.sized(&percent(s.shown), LIKE, NUMBER, c.text);
                }
            }
        }
        f.gap(after);
    }

    /// Down a side: the picture with one number under it.
    fn stacked(&self, p: &mut Painter, cell: RectF, k: f32, c: &Shades) {
        let text = match self {
            Face::Chart { load, .. } => percent(*load),
            Face::Ring { text, .. } | Face::Sky { text, .. } | Face::Words { short: text, .. } => text.clone(),
            Face::Speeds { down, .. } => down.clone(),
            Face::Days { count, .. } => count.clone(),
            Face::Quiet { .. } | Face::Picture(_) | Face::Plans { detail: Detail::Rings, .. } => String::new(),
            Face::Plans { list, .. } => list.first().map_or(String::new(), |s| percent(s.shown)),
        };
        let line = if text.is_empty() { 0.0 } else { SIDE_LINE * k };
        let wide = match self {
            Face::Chart { .. } | Face::Words { .. } => 17.0,
            Face::Quiet { .. } | Face::Speeds { .. } | Face::Days { .. } => 16.0,
            Face::Sky { .. } => 18.0,
            Face::Picture(_) => {
                // As much of it as the dock is wide.
                let r = cell.inset(SIDE_PAD * k);
                return match self {
                    Face::Picture(Some(b)) => p.image(b, r, 8.0 * k),
                    _ => p.round_rect(r, 8.0 * k, c.track),
                };
            }
            _ => RING,
        } * k;
        let top = cell.y + (cell.h - RING * k - line) / 2.0;
        let none = |_: &str, _: f32, _: u16| 0.0;
        self.picture(&mut Flow::drawing(p, &none, k, RectF { x: cell.x + (cell.w - wide) / 2.0, y: top, w: wide, h: RING * k }), c);
        let st = TextStyle { size: SIDE_TEXT * k, weight: 600, color: c.text, align: Align::Center, ..TextStyle::default() };
        p.text(&text, RectF { y: top + RING * k, h: line, ..cell }, &st);
    }
}

/// The colour of a day on GitHub: the darker, the more was done.
fn shade_of(level: u8, c: &Shades) -> crate::config::Rgba {
    const LEVELS: [f32; 4] = [0.35, 0.55, 0.78, 1.0];
    level.checked_sub(1).map_or(c.track, |l| c.accent.alpha(LEVELS[usize::from(l).min(3)]))
}

fn ring(p: &mut Painter, r: RectF, radius: f32, width: f32, part: f32, colour: crate::config::Rgba, track: crate::config::Rgba) {
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    p.stroke(&arc(x, y, radius, 1.0), width, track);
    // Even a round end would show as a dot.
    if part > 0.005 {
        p.stroke(&arc(x, y, radius, part), width, colour);
    }
}

/// A soft line through `values`, level at each of them, with a little of its
/// colour below.
fn chart(p: &mut Painter, r: RectF, values: &[f32], width: f32, colour: crate::config::Rgba) {
    let line = curve(r, values);
    let (Some(first), Some(last)) = (line.first(), line.last()) else { return };
    let mut under = vec![Vector2 { x: first.x, y: r.y + r.h }];
    under.extend_from_slice(&line);
    under.push(Vector2 { x: last.x, y: r.y + r.h });
    // It dies away towards the bottom, in steps too fine to be seen.
    const STRIPS: usize = 6;
    for i in 0..STRIPS {
        let h = r.h / STRIPS as f32;
        p.push_clip(RectF { y: r.y + i as f32 * h, h, ..r });
        p.fill_polygon(&under, crate::config::Rgba(colour.0, colour.1, colour.2, (0x48 * (STRIPS - i) / STRIPS) as u8));
        p.pop_clip();
    }
    p.stroke(&line, width, colour);
}

fn curve(r: RectF, values: &[f32]) -> Vec<Vector2> {
    const STEPS: usize = 4;
    if values.len() < 2 {
        return Vec::new();
    }
    let step = r.w / (values.len() - 1) as f32;
    let at = |i: usize| (r.x + i as f32 * step, r.y + r.h - values[i].clamp(0.0, 1.0) * r.h);
    let mut out = Vec::with_capacity((values.len() - 1) * STEPS + 1);
    for i in 1..values.len() {
        let (a, b) = (at(i - 1), at(i));
        for j in 0..STEPS {
            let t = j as f32 / STEPS as f32;
            let n = 1.0 - t;
            // A Bézier curve whose handles lie level, half a step out.
            let x = 1.5 * n * t + t * t * t;
            let y = 3.0 * n * t * t + t * t * t;
            out.push(Vector2 { x: a.0 + (b.0 - a.0) * x, y: a.1 + (b.1 - a.1) * y });
        }
    }
    let (x, y) = at(values.len() - 1);
    out.push(Vector2 { x, y });
    out
}

/// The plans that belong on the dock, each with the limit that stands for it.
fn on_dock<'a>(ai: &Ai, plans: &'a [Plan], now: i64) -> impl Iterator<Item = (&'a Plan, Window)> {
    let number = ai.number;
    plans.iter().zip(seats(ai, plans)).filter(|(_, seat)| *seat == Seat::Bar).filter_map(move |(p, _)| Some((p, p.main(number, now)?)))
}

fn shares(ai: &Ai, plans: &[Plan], now: i64) -> Vec<Share> {
    on_dock(ai, plans, now)
        .map(|(p, w)| {
            let used = (w.used / 100.0).clamp(0.0, 1.0);
            Share { used, shown: ai.shown(used), name: p.name.clone() }
        })
        .collect()
}

/// What was last read.
pub(super) struct Gauges {
    /// The processor's load at each look, the last one last.
    cpu: VecDeque<f32>,
    times: Option<(u64, u64)>,
    memory: (u64, u64),
    /// Free and all of the drive Windows is on, and how busy it is.
    disk: Option<(u64, u64, Option<f32>)>,
    /// What had gone through the network at the last look, when that was, and how
    /// fast it was then (bytes a second, down and up).
    traffic: Option<((u64, u64), Instant)>,
    rates: (f64, f64),
    /// Today's number and the last days on GitHub, and when it was asked for whom.
    github: Option<(u32, [u8; DAYS])>,
    asked: Option<(String, Instant)>,
    /// The desktop's picture, small.
    picture: Option<ID2D1Bitmap1>,
    /// As the docks show them.
    shown: Vec<(Gauge, Face)>,
    /// Nobody can see them: nothing is read.
    asleep: bool,
}

impl Default for Gauges {
    fn default() -> Self {
        Gauges { cpu: VecDeque::new(), times: sys::system_times(), memory: sys::memory(), disk: None, traffic: None, rates: (0.0, 0.0), github: None, asked: None, picture: None, shown: Vec::new(), asleep: false }
    }
}

impl Gauges {
    fn look(&mut self) {
        self.memory = sys::memory();
        let now = sys::system_times();
        if let (Some(was), Some(now)) = (self.times, now) {
            if self.cpu.len() >= POINTS {
                self.cpu.pop_front();
            }
            self.cpu.push_back(sys::system_cpu(was, now) / 100.0);
        }
        self.times = now;
    }

    /// Another look at what has gone through the network.
    fn look_at_traffic(&mut self) {
        let now = sys::net_octets_each_way();
        if let Some((was, at)) = self.traffic {
            let secs = at.elapsed().as_secs_f64();
            self.rates = (super::net::per_second(was.0, now.0, secs), super::net::per_second(was.1, now.1, secs));
        }
        self.traffic = Some((now, Instant::now()));
    }

    /// The processor's line, flat before the first look.
    fn line(&self) -> Vec<f32> {
        let missing = POINTS.saturating_sub(self.cpu.len());
        std::iter::repeat_n(0.0, missing).chain(self.cpu.iter().copied()).collect()
    }
}

/// The gauge's own length for each that shows (`Contents::gauges`).
pub(super) fn lengths(faces: &[(Gauge, Face)], how: How, k: f32, width: Width) -> [f32; GAUGES] {
    let mut out = [0.0; GAUGES];
    for (g, f) in faces {
        out[*g as usize] = f.len(how, k, width);
    }
    out
}

/// Where a click on a gauge leads.
pub(super) fn click(g: Gauge, tx: &EventSender) {
    tx.send(match g {
        Gauge::Cpu | Gauge::Memory => AppEvent::OpenTab(PanelId::TaskMgr),
        Gauge::Disk | Gauge::Weather | Gauge::GitHub => AppEvent::OpenTab(PanelId::Widgets),
        Gauge::Traffic => AppEvent::OpenControls,
        Gauge::Wallpaper => AppEvent::OpenTab(PanelId::Wallpapers),
        Gauge::Screentime => AppEvent::OpenTab(PanelId::ScreenTime),
        Gauge::Limits => AppEvent::OpenLimits,
    });
}

/// What a tip says about the plans, a line each: which limit it is, how it is
/// with it, and when it starts over.
fn plans_tip(ai: &Ai, plans: &[Plan], now: i64) -> String {
    let line = |(p, w): (&Plan, Window)| {
        let line = format!("{}  {}: {}", p.name, limits::window_name(&w), limits::percent(ai, w.used));
        if w.resets_at > now { format!("{line}, {}", trf("resets in {}", &[&limits::span(w.resets_at - now)])) } else { line }
    };
    on_dock(ai, plans, now).map(line).collect::<Vec<_>>().join("\n")
}

impl Host {
    /// What the gauges that are on say now.
    pub(super) fn gauge_faces(&self) -> Vec<(Gauge, Face)> {
        let (c, g) = (&self.cfg, &self.gauges);
        let mut out = Vec::new();
        if c.cpu {
            out.push((Gauge::Cpu, Face::Chart { load: g.cpu.back().copied().unwrap_or(0.0), points: g.line() }));
        }
        if c.memory && g.memory.1 > 0 {
            let (used, all) = g.memory;
            let load = used as f32 / all as f32;
            out.push((Gauge::Memory, Face::Ring { load, glyph: GLYPH_MEMORY, text: percent(load), more: fmt_mem(used), like: fmt_mem(all) }));
        }
        if c.disk
            && let Some((free, all, busy)) = g.disk
        {
            out.push((Gauge::Disk, disk_face(free, all, busy.filter(|_| c.disk_shows == BarDisk::Activity))));
        }
        if c.weather
            && let Some(r) = weather::latest()
        {
            let text = weather::degrees(r.now, weather::fahrenheit(self.whole.widgets.units, &r.country));
            out.push((Gauge::Weather, Face::Sky { sky: r.sky, day: r.is_day, text }));
        }
        if c.screentime
            && let Some(ms) = screentime::watch::today_ms()
        {
            out.push((Gauge::Screentime, time_face(ms)));
        }
        if c.limits {
            // A PC without a plan has no ring for one, nor an island for that.
            let list = shares(&self.whole.limits, &limits::plans(), limits::now());
            if !list.is_empty() {
                out.push((Gauge::Limits, Face::Plans { list, detail: self.whole.limits.detail }));
            }
        }
        if c.traffic {
            let fast = |v: f64| crate::taskmgr::panel::fmt_rate(v as u64);
            out.push((Gauge::Traffic, Face::Speeds { down: fast(g.rates.0), up: fast(g.rates.1) }));
        }
        if c.github {
            out.push((Gauge::GitHub, g.github.map_or(Face::Quiet { glyph: GLYPH_CODE, text: "GitHub".into() }, |(count, levels)| Face::Days { count: count.to_string(), levels })));
        }
        if c.wallpaper {
            out.push((Gauge::Wallpaper, Face::Picture(g.picture.clone())));
        }
        out
    }

    /// The settings or the bars are others: measures what is on the dock now.
    pub(super) fn arm_gauges(&mut self) {
        weather::want(weather::Who::Dock, self.cfg.weather);
        let Some(b) = self.bars.first() else { return };
        let hwnd = Some(b.hwnd);
        self.gauges.asleep = false;
        unsafe {
            if self.cfg.cpu || self.cfg.memory || self.cfg.disk || self.cfg.traffic {
                // Again each time: a new first dock needs the timer too.
                SetTimer(hwnd, TIMER_GAUGES, if self.gauges.cpu.is_empty() { SOON_MS } else { LOOK_MS }, None);
            } else {
                let _ = KillTimer(hwnd, TIMER_GAUGES);
            }
        }
        self.read_disk();
        self.ask_github();
        // Read again only when Windows says that it is another.
        if !self.cfg.wallpaper || self.gauges.picture.is_none() {
            self.on_wallpaper();
        }
    }

    /// GitHub is asked while its gauge is there and somebody's name is known, and
    /// once an hour at the most.
    fn ask_github(&mut self) {
        let user = self.whole.widgets.github_user.clone();
        if !self.cfg.github || user.is_empty() {
            (self.gauges.github, self.gauges.asked) = (None, None);
            return;
        }
        if self.gauges.asked.as_ref().is_some_and(|(who, at)| *who == user && at.elapsed() < GITHUB_AGAIN) {
            return;
        }
        if self.gauges.asked.as_ref().is_some_and(|(who, _)| *who != user) {
            self.gauges.github = None;
        }
        self.gauges.asked = Some((user.clone(), Instant::now()));
        github::fetch(user, self.tx.clone());
    }

    /// What `user` did there, as it was just read.
    pub(super) fn on_github(&mut self, user: &str, all: &[github::Contributions]) {
        if self.gauges.asked.as_ref().is_some_and(|(who, _)| who == user) {
            self.gauges.github = Some(last_days(all, {
            let d = crate::calendar::dates::Day::today();
            smooth_core::date::Date::new(d.year, d.month, d.day)
        }));
            self.show_gauges();
        }
    }

    /// The desktop may have another picture: it is made small, if it shows.
    pub(super) fn on_wallpaper(&mut self) {
        if !self.cfg.wallpaper {
            self.gauges.picture = None;
            return;
        }
        // A test reads nothing of this PC.
        if cfg!(test) {
            return;
        }
        let tx = self.tx.clone();
        crate::net::spawn("dock picture", move || {
            let Some(path) = crate::wallpaper::desk::now().unwrap_or_default().into_iter().map(|s| s.path).find(|p| !p.is_empty()) else { return };
            match std::fs::read(&path).map_err(windows::core::Error::from).and_then(|b| crate::render::image::decode_pixels(&b, PICTURE_PX)) {
                Ok((w, h, px)) => tx.send(AppEvent::DockPicture(std::sync::Arc::new(crate::wallpaper::Pixels { w, h, px }))),
                Err(e) => crate::log::debug(&format!("taskbar: the desktop's picture can't be read: {e}")),
            }
        });
    }

    pub(super) fn on_picture(&mut self, p: &crate::wallpaper::Pixels) {
        match crate::render::image::upload_pbgra(&self.dev, p.w, p.h, &p.px) {
            Ok(b) => self.gauges.picture = Some(b).filter(|_| self.cfg.wallpaper),
            Err(e) => crate::log::debug(&format!("taskbar: the desktop's picture failed: {e}")),
        }
        self.show_gauges();
    }

    /// A dock has come out: what it shows may be old.
    pub(super) fn wake_gauges(&mut self) {
        if std::mem::take(&mut self.gauges.asleep)
            && let Some(b) = self.bars.first()
        {
            self.gauges.times = sys::system_times();
            // Not how fast it was on average while nobody looked.
            self.gauges.traffic = None;
            unsafe {
                SetTimer(Some(b.hwnd), TIMER_GAUGES, SOON_MS, None);
            }
        }
    }

    pub(super) fn on_gauge_timer(&mut self) {
        let Some(hwnd) = self.bars.first().map(|b| b.hwnd) else { return };
        if !self.bars.iter().any(|b| b.hiding.place() == Place::Out) {
            // Until one is out again.
            self.gauges.asleep = true;
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_GAUGES);
            }
            return;
        }
        unsafe {
            SetTimer(Some(hwnd), TIMER_GAUGES, LOOK_MS, None);
        }
        self.gauges.look();
        if self.cfg.traffic {
            self.gauges.look_at_traffic();
        }
        if self.cfg.disk && self.cfg.disk_shows == BarDisk::Activity {
            self.read_disk();
        }
        self.show_gauges();
    }

    /// Draws them again if they say something else.
    fn show_gauges(&mut self) {
        let now = self.gauge_faces();
        let was = &self.gauges.shown;
        if now.len() == was.len() && now.iter().zip(was).all(|(a, b)| a.0 == b.0 && a.1.says(&b.1)) {
            return;
        }
        let same = now.iter().map(|g| g.0).eq(was.iter().map(|g| g.0));
        self.gauges.shown.clone_from(&now);
        if !same {
            // One came or went: the others make room.
            return self.redraw_all();
        }
        for i in 0..self.bars.len() {
            if self.bars[i].hiding.place() == Place::Out {
                let moved = self.bars[i].set_gauges(&self.dev, &self.text, &self.theme, &now);
                self.after_layout(i, moved);
            }
        }
    }

    /// Each minute, with the clock (before the dock is drawn again).
    pub(super) fn gauges_tick(&mut self) {
        self.read_disk();
        if self.bars.iter().any(|b| b.hiding.place() == Place::Out) {
            self.ask_github();
        }
    }

    fn read_disk(&self) {
        if self.cfg.disk {
            super::disks::read(self.cfg.disk_shows == BarDisk::Activity, &self.tx);
        }
    }

    /// `ai::limits::plans` are others.
    pub(super) fn on_limits(&mut self) {
        if self.cfg.limits {
            self.show_gauges();
        }
    }

    /// `widgets::weather::latest` is another.
    pub(super) fn on_weather(&mut self) {
        if self.cfg.weather {
            self.show_gauges();
        }
    }

    /// The drive Windows is on, in bytes, and how busy it is (0..=1).
    pub(super) fn on_disk(&mut self, free: u64, total: u64, busy: Option<f32>) {
        self.gauges.disk = Some((free, total, busy));
        if self.cfg.disk {
            self.show_gauges();
        }
    }

    /// `controls::in_use::now` is another.
    pub(super) fn on_in_use(&mut self) {
        if self.cfg.camera {
            self.redraw_all();
        }
    }

    pub(super) fn gauge_tip(&self, g: Gauge) -> String {
        match g {
            Gauge::Cpu => format!("{}  {}", tr("Processor"), percent(self.gauges.cpu.back().copied().unwrap_or(0.0))),
            Gauge::Memory => format!("{}\n{} / {}", tr("Memory"), fmt_mem(self.gauges.memory.0), fmt_mem(self.gauges.memory.1)),
            Gauge::Disk => self.gauges.disk.map_or(String::new(), |(free, _, busy)| {
                let room = format!("{}:  {}", super::disks::letter(), trf("{} free", &[&fmt_mem(free)]));
                match busy {
                    Some(b) => format!("{room}\n{}", trf("{} active", &[&percent(b)])),
                    None => room,
                }
            }),
            Gauge::Weather => weather::latest().map_or(String::new(), |r| {
                let now = weather::degrees_unit(r.now, weather::fahrenheit(self.whole.widgets.units, &r.country));
                format!("{}\n{now}  {}", r.place, tr(r.words))
            }),
            Gauge::Limits => Some(plans_tip(&self.whole.limits, &limits::plans(), limits::now())).filter(|s| !s.is_empty()).unwrap_or_else(|| tr("AI limits").into()),
            Gauge::Traffic => self.speed_tip(None),
            Gauge::GitHub => self.gauges.github.map_or("GitHub".into(), |(n, _)| format!("GitHub\n{n} {}", tr("today"))),
            Gauge::Wallpaper => tr("Wallpaper").into(),
            Gauge::Screentime => screentime::watch::today_ms().map_or(String::new(), |ms| format!("{}\n{}  {}", tr("Screen time"), tr("Today"), screentime::time_text(ms))),
        }
    }
}

/// How much was done `today`, and how dark GitHub paints the last days, today last.
fn last_days(all: &[github::Contributions], today: smooth_core::date::Date) -> (u32, [u8; DAYS]) {
    let day = |back: usize| all.iter().find(|c| c.date == today.add(-(back as i64)));
    (day(0).map_or(0, |c| c.count), std::array::from_fn(|i| day(DAYS - 1 - i).map_or(0, |c| c.level)))
}

/// How long the PC was used today.
fn time_face(ms: u64) -> Face {
    let minutes = ms / 60_000;
    Face::Words { glyph: GLYPH_TIME, text: screentime::short_time_text(ms), short: format!("{}:{:02}", minutes / 60, minutes % 60) }
}

/// How full the drive is with how much is free, or how busy it is.
fn disk_face(free: u64, all: u64, busy: Option<f32>) -> Face {
    match busy {
        Some(b) => Face::Ring { load: b, glyph: GLYPH_DISK, text: percent(b), more: String::new(), like: String::new() },
        None => {
            let load = if all > 0 { 1.0 - free as f32 / all as f32 } else { 0.0 };
            Face::Ring { load, glyph: GLYPH_DISK, text: fmt_mem(free), more: tr("free").into(), like: tr("free").into() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::Count;

    /// Every letter 7 wide.
    fn width(s: &str, _: f32, _: u16) -> f32 {
        s.chars().count() as f32 * 7.0
    }

    fn chart_of(load: f32) -> Face {
        Face::Chart { load, points: vec![load; POINTS] }
    }

    fn memory(load: f32) -> Face {
        Face::Ring { load, glyph: GLYPH_MEMORY, text: percent(load), more: "9.9 GB".into(), like: "31.8 GB".into() }
    }

    #[test]
    fn a_gauge_keeps_its_length_while_its_digits_change() {
        for how in [How::Island, How::Long, How::Side] {
            for k in [1.0, 1.2] {
                assert_eq!(chart_of(0.03).len(how, k, &width), chart_of(0.97).len(how, k, &width), "{how:?}");
                assert_eq!(memory(0.03).len(how, k, &width), memory(0.97).len(how, k, &width), "{how:?}");
            }
        }
        // All of three digits is worth a little more room.
        assert!(chart_of(1.0).len(How::Island, 1.0, &width) > chart_of(0.99).len(How::Island, 1.0, &width));
    }

    #[test]
    fn rings_alone_are_as_long_as_one_ring_and_grow_with_the_icons() {
        let plans = |detail| Face::Plans { list: vec![Share { used: 0.5, shown: 0.5, name: "Claude".into() }; 3], detail };
        assert_eq!(plans(Detail::Rings).len(How::Island, 1.0, &width), RING);
        assert_eq!(plans(Detail::Rings).len(How::Island, 1.5, &width), RING * 1.5);
        assert!(plans(Detail::Names).len(How::Island, 1.0, &width) > plans(Detail::Numbers).len(How::Island, 1.0, &width));
        assert!(plans(Detail::Numbers).len(How::Island, 1.0, &width) > 3.0 * RING);
        // Down a side all of them fit their thickness; the number is under the picture.
        assert!(memory(0.5).len(How::Side, 1.0, &width) > plans(Detail::Rings).len(How::Side, 1.0, &width));
    }

    #[test]
    fn only_other_words_or_another_colour_are_worth_drawing() {
        assert!(chart_of(0.231).says(&chart_of(0.234)), "the line alone waits for the next number");
        assert!(!chart_of(0.23).says(&chart_of(0.24)));
        assert!(!memory(0.801).says(&memory(0.799)), "from fine to high");
        let other = Face::Ring { load: 0.5, glyph: GLYPH_MEMORY, text: percent(0.5), more: "9.8 GB".into(), like: "31.8 GB".into() };
        assert!(!memory(0.5).says(&other));
        assert!(!memory(0.5).says(&chart_of(0.5)));
    }

    #[test]
    fn high_and_nearly_full_have_their_own_colours() {
        assert_eq!([0.0, 0.8, 0.81, 0.92, 0.93, 1.0].map(level), [0, 0, 1, 1, 2, 2]);
    }

    fn plan(id: &str, maker: &str, used: f32) -> Plan {
        let week = Window { label: String::new(), used, resets_at: 0, length: 7 * 86_400 };
        Plan { id: id.into(), name: id.into(), maker: maker.into(), windows: vec![week], ..Plan::default() }
    }

    #[test]
    fn a_ring_empties_as_its_plan_is_used_and_only_those_for_the_dock_are_there() {
        let plans = [plan("Claude", "Claude", 30.0), plan("Second", "Claude", 10.0), plan("Codex", "OpenAI", 85.0), plan("Broken", "X", 250.0)];
        let ai = Ai::default();
        let list = shares(&ai, &plans, 0);
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Claude", "Codex", "Broken"], "one account of each service");
        assert!((list[0].shown - 0.7).abs() < 1e-5 && (list[1].used - 0.85).abs() < 1e-5);
        assert_eq!((list[2].used, list[2].shown), (1.0, 0.0), "never past its end");
        let used = Ai { count: Count::Used, ..Ai::default() };
        assert!((shares(&used, &plans, 0)[0].shown - 0.3).abs() < 1e-5);
        assert!(shares(&ai, &[], 0).is_empty());
    }

    #[test]
    fn a_tip_names_the_limit_as_the_ai_tab_does_and_when_it_starts_over() {
        let mut plans = [plan("Claude", "Claude", 30.0), plan("Codex", "OpenAI", 85.0)];
        plans[0].windows[0].resets_at = 2 * 3600 + 13 * 60;
        assert_eq!(plans_tip(&Ai::default(), &plans, 0), "Claude  Week: 70% left, resets in 2 h 13 min\nCodex  Week: 15% left");
        let used = Ai { count: Count::Used, ..Ai::default() };
        assert_eq!(plans_tip(&used, &plans[1..], 0), "Codex  Week: 85% used");
        assert_eq!(plans_tip(&used, &[], 0), "");
    }

    #[test]
    fn the_screen_time_is_words_on_a_long_dock_and_short_down_a_side() {
        let minute = 60_000;
        let Face::Words { text, short, .. } = time_face(125 * minute + 59_000) else { panic!() };
        assert_eq!((text.as_str(), short.as_str()), ("2 h 5 min", "2:05"));
        assert!(time_face(125 * minute).says(&time_face(125 * minute + 5_000)), "only a new minute is worth drawing");
        assert!(!time_face(125 * minute).says(&time_face(126 * minute)));
        for how in [How::Island, How::Long, How::Side] {
            assert!(time_face(0).len(how, 1.0, &width) > 20.0, "{how:?}");
        }
        assert_eq!(time_face(0).len(How::Side, 1.0, &width), time_face(700 * minute).len(How::Side, 1.0, &width));
    }

    /// The screen time on an island and down a side, in English and Vietnamese.
    /// Run: NP_SHOTS=<folder> cargo test picture_screen_time -- --ignored --test-threads=1
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_screen_time_on_the_dock() {
        use super::super::peek::pictures;
        use crate::i18n::{Lang, set};
        use crate::ui::painter::{TextCache, shot};
        use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        let cache = TextCache::default();
        let width = |s: &str, size: f32, weight: u16| cache.width(&dwrite, s, size, weight);
        for (lang, code) in [(Lang::En, "en"), (Lang::Vi, "vi")] {
            set(lang);
            for (name, theme) in pictures::themes() {
                let face = time_face(155 * 60_000);
                for (how, shape) in [(How::Island, "island"), (How::Side, "side")] {
                    let len = face.len(how, 1.0, &width);
                    let (w, h) = if how == How::Side { (48.0, len) } else { (len, 40.0) };
                    shot::take(&format!("time-{shape}-{code}-{name}"), w.ceil() as u32, h.ceil() as u32, |p| {
                        let p = &mut shot::as_if(p, &theme);
                        let all = RectF { x: 0.0, y: 0.0, w, h };
                        pictures::glass(p, all, w.min(h) / 2.0);
                        face.draw(p, all, how, 1.0, &Shades::of(&theme), &width);
                    });
                }
            }
        }
        set(Lang::En);
    }

    #[test]
    fn the_last_seven_days_on_github_end_with_today() {
        use smooth_core::date::Date;
        let today = Date::new(2026, 12, 29);
        let day = |back: i64, count: u32| github::Contributions { date: today.add(-back), level: count.min(4) as u8, count };
        assert_eq!(last_days(&[day(8, 9), day(6, 1), day(1, 3), day(0, 12)], today), (12, [1, 0, 0, 0, 0, 3, 4]));
        assert_eq!(last_days(&[], today), (0, [0; DAYS]));
    }

    #[test]
    fn speeds_keep_their_length_and_a_picture_is_as_wide_as_smooths() {
        let speeds = |down: &str| Face::Speeds { down: down.into(), up: "0 KB/s".into() };
        assert_eq!(speeds("0 KB/s").len(How::Island, 1.0, &width), speeds("12.4 MB/s").len(How::Island, 1.0, &width));
        assert_eq!(Face::Picture(None).len(How::Island, 1.0, &width), 84.0);
        assert!(!speeds("0 KB/s").says(&speeds("1 KB/s")));
    }

    #[test]
    fn the_processors_line_is_always_a_minute_long() {
        let mut g = Gauges { times: Some((0, 0)), ..Gauges::default() };
        assert_eq!(g.line(), [0.0; POINTS]);
        g.cpu.extend([0.5, 0.25]);
        assert_eq!(g.line().len(), POINTS);
        assert_eq!(&g.line()[POINTS - 3..], [0.0, 0.5, 0.25]);
        for _ in 0..POINTS + 5 {
            g.look();
        }
        assert_eq!((g.cpu.len(), g.line().len()), (POINTS, POINTS));
    }

    #[test]
    fn the_line_goes_through_every_value_and_never_past_them() {
        let r = RectF { x: 10.0, y: 5.0, w: 60.0, h: 20.0 };
        let pts = curve(r, &[0.0, 1.0, 0.5, 2.0]);
        assert_eq!((pts[0], pts[pts.len() - 1]), (Vector2 { x: 10.0, y: 25.0 }, Vector2 { x: 70.0, y: 5.0 }));
        assert_eq!(pts[4], Vector2 { x: 30.0, y: 5.0 });
        assert!(pts.windows(2).all(|p| p[1].x > p[0].x) && pts.iter().all(|p| p.y >= 5.0 && p.y <= 25.0));
        assert!(curve(r, &[0.5]).is_empty());
    }

    #[test]
    fn the_drive_tells_its_room_or_how_busy_it_is() {
        let Face::Ring { load, text, more, .. } = disk_face(100 << 30, 400 << 30, None) else { panic!() };
        assert_eq!((load, text.as_str(), more.as_str()), (0.75, "100.0 GB", "free"));
        let Face::Ring { load, text, more, .. } = disk_face(100 << 30, 400 << 30, Some(0.07)) else { panic!() };
        assert_eq!((load, text.as_str(), more.as_str()), (0.07, "7%", ""));
        assert!(matches!(disk_face(0, 0, None), Face::Ring { load, .. } if load == 0.0), "a drive that says nothing");
    }
}
