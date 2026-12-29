//! The task manager panel: machine totals with sparklines, the top apps,
//! and End task (polite close first, force only when offered).

use std::collections::{HashMap, VecDeque};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::calc::{AppRow, ProcId};
use super::endtask::{self, EndEvent, EndState, FORCE_AFTER_MS, end_step};
use super::sampler::{Sampler, SystemSample};
use super::tall;
use crate::config::{Rgba, SortBy, Theme};
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Load, Panel, PanelId, Tall};
use crate::render::image::exe_icon;
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, centred};
use crate::i18n::tr;

#[derive(Clone, Debug, PartialEq)]
pub enum TaskAction {
    SortBy(SortBy),
    End(String),
    ConfirmEnd,
    ForceEnd,
    Cancel,
    OpenTaskManager,
    /// The search box was clicked.
    Find,
    /// Above the dock: the tab with all of them.
    All,
}

pub const MIB: u64 = 1024 * 1024;
pub(super) const HISTORY: usize = 60;
const TILE_H: f32 = 52.0;
const TILE_RADIUS: f32 = 13.0;
const GAP: f32 = 6.0;
const LIST_HEAD_H: f32 = 24.0;
const ROW_H: f32 = 22.0;
const ICON: f32 = 16.0;
/// Rates below this scale as if they were this (keeps idle sparklines flat).
const RATE_FLOOR: f32 = 256.0 * 1024.0;

/// An app that keeps this much of the processor busy stands out (per cent).
const HOT: f32 = 50.0;
const TILE_VALUE: f32 = 12.5;
const GLYPH_CLOSE: char = '\u{E711}';
/// It runs as an administrator, and only one can end it.
const GLYPH_ADMIN: char = '\u{EA18}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_FIND: char = '\u{E721}';
/// The search box in the list's head (DIP).
const FIND_W: f32 = 170.0;

pub fn fmt_mem(bytes: u64) -> String {
    if bytes < 1024 * MIB {
        format!("{} MB", bytes / MIB)
    } else {
        format!("{:.1} GB", bytes as f64 / (1024 * MIB) as f64)
    }
}

pub fn fmt_rate(bps: u64) -> String {
    if bps < MIB {
        format!("{} KB/s", bps / 1024)
    } else if bps < 1024 * MIB {
        format!("{:.1} MB/s", bps as f64 / MIB as f64)
    } else {
        format!("{:.1} GB/s", bps as f64 / (1024 * MIB) as f64)
    }
}

/// The last 60 readings of one metric, for a sparkline.
#[derive(Default)]
pub struct History(VecDeque<f32>);

impl History {
    /// Adds a reading. The first one fills the whole history, so the graph
    /// spans its tile from the moment the panel opens.
    pub fn push(&mut self, v: f32) {
        if self.0.is_empty() {
            self.0.extend(std::iter::repeat_n(v, HISTORY - 1));
        }
        if self.0.len() == HISTORY {
            self.0.pop_front();
        }
        self.0.push_back(v);
    }

    /// Points in 0..=1, scaled to the larger of the peak and `floor`.
    pub fn points(&self, floor: f32) -> Vec<f32> {
        let peak = self.0.iter().copied().fold(floor, f32::max);
        self.0.iter().map(|v| v / peak).collect()
    }
}

/// A notch of the wheel: two rows.
const WHEEL_STEP: f32 = ROW_H * 2.0;

/// The first row to draw and how far into it the list is scrolled, for a
/// scroll of `scroll` DIP (kept between 0 and the end, which is returned too).
pub fn rows_from(scroll: f32, total: usize, visible: usize) -> (usize, f32, f32) {
    let end = (total.saturating_sub(visible)) as f32 * ROW_H;
    let scroll = scroll.clamp(0.0, end);
    let first = (scroll / ROW_H) as usize;
    (first, scroll - first as f32 * ROW_H, scroll)
}

pub fn rows_that_fit(height: f32, cap: usize) -> usize {
    ((height / ROW_H).floor().max(0.0) as usize).min(cap)
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

#[derive(Default)]
pub(super) struct Histories {
    pub cpu: History,
    mem: History,
    gpu: History,
    npu: History,
    disk: History,
    net: History,
}

impl Histories {
    /// One step on every graph, for a timed reading only.
    fn record(&mut self, s: &SystemSample) {
        if !s.reading {
            return;
        }
        self.cpu.push(s.cpu);
        let mem = if s.mem_total > 0 { s.mem_used as f32 * 100.0 / s.mem_total as f32 } else { 0.0 };
        self.mem.push(mem);
        self.gpu.push(s.gpu.unwrap_or(0.0));
        self.npu.push(s.npu.unwrap_or(0.0));
        self.disk.push(s.disk_bps as f32);
        self.net.push(s.net_bps as f32);
    }
}

pub struct TaskPanel {
    sampler: Option<Sampler>,
    pub(super) sample: Option<SystemSample>,
    pub(super) hist: Histories,
    sort: Option<SortBy>,
    /// What shows above the dock, whose apps are in an order of their own.
    pub(super) tall: Option<Load>,
    icons: HashMap<String, Option<ID2D1Bitmap1>>,
    pub(super) end: EndState,
    end_procs: Vec<ProcId>,
    /// How far the list is scrolled (DIP): the wheel scrolls it when it is
    /// longer than the island.
    scroll: f32,
    /// Typed to find an app among all of them, not only the top ones (#22).
    find: Field,
}

impl TaskPanel {
    pub fn new() -> TaskPanel {
        TaskPanel {
            sampler: None,
            sample: None,
            hist: Histories::default(),
            sort: None,
            tall: None,
            icons: HashMap::new(),
            end: EndState::Idle,
            end_procs: Vec::new(),
            scroll: 0.0,
            find: Field::default(),
        }
    }

    fn take_sample(&mut self, s: &SystemSample, ctx: &Ctx) {
        self.hist.record(s);
        for path in s.apps.iter().filter_map(|r| r.exe_path.as_ref()) {
            if !self.icons.contains_key(path) {
                self.icons.insert(path.clone(), exe_icon(ctx.dev, path).ok());
            }
        }
        self.sample = Some(s.clone());
        self.advance_end();
    }

    /// Moves End task along once per sample: finished, or time to offer force.
    fn advance_end(&mut self) {
        let ev = match &self.end {
            EndState::Closing { .. } | EndState::OfferForce { .. } if !endtask::any_alive(&self.end_procs) => {
                EndEvent::AllExited
            }
            _ => EndEvent::Tick,
        };
        self.end = end_step(&self.end, ev, now_ms());
    }

    fn row(&self, key: &str) -> Option<&AppRow> {
        self.sample.as_ref()?.apps.iter().find(|r| r.key == key)
    }

    fn act(&mut self, a: &TaskAction) {
        let now = now_ms();
        match a {
            TaskAction::SortBy(s) => {
                self.sort = Some(*s);
                if let Some(smp) = &self.sampler {
                    smp.set_sort(*s);
                }
            }
            TaskAction::End(key) => {
                self.end_procs = self.row(key).map(|r| r.procs.clone()).unwrap_or_default();
                self.end = end_step(&self.end, EndEvent::Request(key.clone()), now);
            }
            TaskAction::ConfirmEnd => {
                self.end = end_step(&self.end, EndEvent::Confirm, now);
                if endtask::polite_close(&self.end_procs) == 0 {
                    // No window to ask: offer Force end straight away.
                    self.end = end_step(&self.end, EndEvent::Tick, now + FORCE_AFTER_MS);
                }
            }
            TaskAction::ForceEnd => {
                endtask::force_end(&self.end_procs);
                self.end = end_step(&self.end, EndEvent::Force, now);
            }
            TaskAction::Cancel => self.end = end_step(&self.end, EndEvent::Cancel, now),
            TaskAction::OpenTaskManager => endtask::open_task_manager(),
            TaskAction::Find | TaskAction::All => {}
        }
    }

    /// Another gauge's panel shows: its own apps come first in it, and in the tab
    /// they stand as they did.
    pub(super) fn turned_to(&mut self, load: Load) {
        if self.tall.replace(load) == Some(load) {
            return;
        }
        if let Some(s) = &self.sampler {
            s.set_sort(if load == Load::Cpu { SortBy::Cpu } else { SortBy::Memory });
        }
    }

    /// The search changed: the sampler looks again.
    fn search(&mut self) {
        self.scroll = 0.0;
        if let Some(s) = &self.sampler {
            s.find(&self.find.text);
        }
    }
}

struct Tile<'a> {
    label: &'a str,
    value: String,
    points: Vec<f32>,
    color: Rgba,
}

/// The text size for a value `w` wide at `TILE_VALUE`, to fit into `room`.
fn value_size(w: f32, room: f32) -> f32 {
    if w <= room { TILE_VALUE } else { TILE_VALUE * room / w }
}

fn draw_tile(p: &mut Painter, r: RectF, t: &Tile) {
    p.round_rect(r, TILE_RADIUS, p.theme.card());
    let line = RectF { x: r.x + 10.0, y: r.y + 5.0, w: r.w - 20.0, h: 16.0 };
    let label = TextStyle { size: 11.0, weight: 600, color: p.theme.dim(), ..TextStyle::default() };
    p.text(t.label, line, &label);
    let value = TextStyle { size: TILE_VALUE, weight: 600, color: p.theme.text, align: Align::Right, ..TextStyle::default() };
    let room = line.w - p.text_width(t.label, &label) - 5.0;
    let size = value_size(p.text_width(&t.value, &value), room);
    p.text(&t.value, line, &TextStyle { size, ..value });
    let spark = RectF { x: r.x + 8.0, y: r.y + 24.0, w: r.w - 16.0, h: r.h - 30.0 };
    p.area_chart(&t.points, HISTORY, spark, t.color);
}

impl TaskPanel {
    /// Each in the accent, until it is nearly full.
    fn tiles(&self, s: &SystemSample, theme: &Theme) -> Vec<Tile<'static>> {
        let load = |v: f32| theme.load(v / 100.0);
        let accent = theme.accent;
        let h = &self.hist;
        let gpu = match (s.gpu, s.gpu_temp_c) {
            (Some(g), Some(t)) => format!("{g:.0}% {t}°"),
            (Some(g), None) => format!("{g:.0}%"),
            (None, _) => "—".into(),
        };
        let mem_pct = if s.mem_total > 0 { s.mem_used * 100 / s.mem_total } else { 0 };
        let mut tiles = vec![
            Tile { label: tr("CPU"), value: format!("{:.0}%", s.cpu), points: h.cpu.points(100.0), color: load(s.cpu) },
            Tile { label: tr("RAM"), value: format!("{mem_pct}%"), points: h.mem.points(100.0), color: load(mem_pct as f32) },
            Tile { label: tr("GPU"), value: gpu, points: h.gpu.points(100.0), color: load(s.gpu.unwrap_or(0.0)) },
        ];
        if s.npu.is_some() {
            tiles.push(Tile { label: tr("NPU"), value: format!("{:.0}%", s.npu.unwrap_or(0.0)), points: h.npu.points(100.0), color: load(s.npu.unwrap_or(0.0)) });
        }
        tiles.push(Tile { label: tr("DISK"), value: fmt_rate(s.disk_bps), points: h.disk.points(RATE_FLOOR), color: accent });
        tiles.push(Tile { label: tr("NET"), value: fmt_rate(s.net_bps), points: h.net.points(RATE_FLOOR), color: accent });
        tiles
    }

    fn draw_list_head(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let mut a = Room(r);
        let find = a.left(FIND_W);
        let inner = parts::field_box(p, find, self.find.active(), Some(GLYPH_FIND));
        self.find.draw(p, inner, tr("Find an app"), 12.0);
        hits.push(HitRegion { rect: find, action: Action::Task(TaskAction::Find), drag: false });
        let open = a.right(r.h);
        parts::icon_button(p, open, GLYPH_OPEN);
        p.call(open, tr("Task Manager"), None);
        hits.push(HitRegion { rect: open, action: Action::Task(TaskAction::OpenTaskManager), drag: false });
        a.right(6.0);
        let sort = self.sort.unwrap_or_default();
        let all = [(tr("CPU"), SortBy::Cpu), (tr("Memory"), SortBy::Memory)];
        let st = TextStyle { size: 12.5, weight: 600, ..TextStyle::default() };
        let widest = all.iter().map(|(l, _)| p.text_width(l, &st)).fold(0.0, f32::max).ceil();
        let picker = a.right((2.0 * (widest + 20.0) + 9.0).min(a.0.w));
        for (cell, (label, by)) in parts::segments(p, picker, &all.map(|(l, by)| (l, by == sort))).into_iter().zip(all) {
            p.call(cell, label, Some(by == sort));
            hits.push(HitRegion { rect: cell, action: Action::Task(TaskAction::SortBy(by)), drag: false });
        }
    }

    /// The app's picture, or the first letter of its name.
    pub(super) fn draw_picture(&self, p: &mut Painter, r: RectF, row: &AppRow) {
        match row.exe_path.as_ref().and_then(|p| self.icons.get(p)).and_then(Option::as_ref) {
            Some(bmp) => p.image(bmp, r, 3.0),
            None => parts::letter(p, r, &row.display),
        }
    }

    fn draw_row(&self, p: &mut Painter, r: RectF, row: &AppRow, hits: &mut Vec<HitRegion>) {
        let ending = endtask::target(&self.end) == Some(row.key.as_str());
        if ending {
            p.round_rect(r, 8.0, p.theme.bad().alpha(0.14));
        }
        let mut a = Room(room::inset(r, 4.0, 0.0));
        self.draw_picture(p, centred(a.left(ICON), ICON, ICON), row);
        a.left(8.0);
        let name = TextStyle { size: 12.5, color: p.theme.text, ..TextStyle::default() };
        if ending {
            self.draw_end_controls(p, &mut a, r.h - 2.0, hits);
            return p.text(&row.display, a.0, &name);
        }
        let end = centred(a.right(26.0), 22.0, r.h);
        a.right(4.0);
        let num = |color| TextStyle { size: 12.0, color, align: Align::Right, ..TextStyle::default() };
        p.text(&fmt_mem(row.mem), a.right(62.0), &num(p.theme.dim()));
        let hot = if row.cpu >= HOT { p.theme.warn() } else { p.theme.text };
        p.text(&format!("{:.1}%", row.cpu), a.right(48.0), &num(hot));
        a.right(6.0);
        p.text(&row.display, a.0, &name);
        self.draw_end(p, end, row, hits);
    }

    /// The sign that ends an app, where it can be ended from here.
    pub(super) fn draw_end(&self, p: &mut Painter, r: RectF, row: &AppRow, hits: &mut Vec<HitRegion>) {
        if row.admin {
            p.icon(GLYPH_ADMIN, r, 11.0, p.theme.faint());
            p.say(r, tr("admin"));
        } else if !row.protected {
            p.light_as(r, r.h / 2.0);
            p.icon(GLYPH_CLOSE, r, 9.0, p.theme.faint());
            p.call(r, &format!("{}: {}", tr("End"), row.display), None);
            hits.push(HitRegion { rect: r, action: Action::Task(TaskAction::End(row.key.clone())), drag: false });
        }
    }

    /// End / Closing… / Force end, and Cancel, cut off the right end of `a`.
    pub(super) fn draw_end_controls(&self, p: &mut Painter, a: &mut Room, h: f32, hits: &mut Vec<HitRegion>) {
        let mut press = |p: &mut Painter, a: &mut Room, kind: Kind, label: &str, does: TaskAction| {
            let st = TextStyle { size: 13.0, weight: 600, ..TextStyle::default() };
            let w = (p.text_width(label, &st).ceil() + 22.0).max(52.0);
            let r = centred(a.right(w), w, h);
            a.right(6.0);
            parts::button(p, r, kind, None, label);
            hits.push(HitRegion { rect: r, action: Action::Task(does), drag: false });
        };
        press(p, a, Kind::Normal, tr("Cancel"), TaskAction::Cancel);
        match &self.end {
            EndState::Confirm { .. } => press(p, a, Kind::Bad, tr("End"), TaskAction::ConfirmEnd),
            EndState::OfferForce { .. } => press(p, a, Kind::Bad, tr("Force end"), TaskAction::ForceEnd),
            _ => {
                let st = TextStyle { size: 11.5, color: p.theme.dim(), align: Align::Right, ..TextStyle::default() };
                let w = p.text_width(tr("Closing…"), &st).ceil() + 1.0;
                p.text(tr("Closing…"), a.right(w), &st);
                a.right(6.0);
            }
        }
    }
}

impl Panel for TaskPanel {
    fn id(&self) -> PanelId {
        PanelId::TaskMgr
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let cfg = &ctx.cfg.taskmgr;
        let sort = *self.sort.get_or_insert(cfg.sort);
        if self.sampler.is_none() {
            self.sampler = Some(Sampler::start(ctx.tx.clone(), cfg.rows.max(1), sort));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.find.release();
        self.find.text.clear();
        if let Some(s) = self.sampler.take() {
            s.stop();
        }
        if !matches!(self.end, EndState::Closing { .. }) {
            self.end = EndState::Idle;
        }
        self.tall = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let quiet = TextStyle { size: 13.0, color: p.theme.dim(), align: Align::Center, ..TextStyle::default() };
        let Some(s) = self.sample.clone() else { return p.text(tr("Measuring…"), area, &quiet) };
        let tiles = self.tiles(&s, p.theme);
        let tw = (area.w - GAP * (tiles.len() - 1) as f32) / tiles.len() as f32;
        for (i, t) in tiles.iter().enumerate() {
            let r = RectF { x: area.x + i as f32 * (tw + GAP), y: area.y, w: tw, h: TILE_H };
            draw_tile(p, r, t);
        }
        let head = RectF { x: area.x, y: area.y + TILE_H + GAP, w: area.w, h: LIST_HEAD_H };
        self.draw_list_head(p, head, hits);
        let top = head.y + LIST_HEAD_H + 4.0;
        if s.apps.is_empty() && !self.find.text.trim().is_empty() {
            p.text(tr("No app matches"), RectF { y: top, h: ROW_H * 2.0, ..area }, &quiet);
        }
        let n = rows_that_fit(area.y + area.h - top, s.apps.len());
        let list = RectF { x: area.x - 4.0, y: top, w: area.w + 8.0, h: n as f32 * ROW_H };
        let (first, into, scroll) = rows_from(self.scroll, s.apps.len(), n);
        self.scroll = scroll;
        crate::ui::scroll::report(list, scroll, s.apps.len() as f32 * ROW_H, false, WHEEL_STEP);
        // A row that is half scrolled out is drawn and clicked only where it shows.
        p.push_clip(list);
        for (i, row) in s.apps.iter().skip(first).take(n + 1).enumerate() {
            let r = RectF { y: top + i as f32 * ROW_H - into, h: ROW_H, ..list };
            let before = hits.len();
            self.draw_row(p, r, row, hits);
            for h in &mut hits[before..] {
                let (top, bottom) = (h.rect.y.max(list.y), (h.rect.y + h.rect.h).min(list.y + list.h));
                h.rect = RectF { y: top, h: (bottom - top).max(0.0), ..h.rect };
            }
        }
        p.pop_clip();
    }

    fn tall_size(&self, what: Tall, room: (f32, f32)) -> Option<(f32, f32)> {
        matches!(what, Tall::Load(_)).then(|| tall::size(room))
    }

    fn draw_tall(&mut self, p: &mut Painter, area: RectF, what: Tall, hits: &mut Vec<HitRegion>) {
        if let Tall::Load(load) = what {
            self.draw_load(p, area, load, hits);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        match a {
            // The tab has all of them, and a box to find one.
            Action::Task(TaskAction::All) => {
                ctx.tx.send(AppEvent::OpenTab(PanelId::TaskMgr));
                false
            }
            Action::Task(TaskAction::Find) => {
                self.find.focus(ctx.hwnd);
                true
            }
            Action::Task(t) => {
                self.act(t);
                true
            }
            _ => false,
        }
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.find)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.find.active() {
            return false;
        }
        match c {
            // Esc empties the box, then lets go of it.
            '\u{1b}' if self.find.text.is_empty() => self.find.release(),
            '\u{1b}' => self.find.text.clear(),
            '\r' => {}
            c => self.find.on_char(c, ctx.hwnd),
        }
        self.search();
        true
    }

    fn holds_open(&self) -> bool {
        self.find.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        self.scroll = offset;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        // `draw` keeps it inside the list.
        self.scroll = (self.scroll - delta as f32 / 120.0 * WHEEL_STEP).max(0.0);
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::TaskSample(s) if self.sampler.is_some() => {
                self.take_sample(s, ctx);
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn memory_reads_like_task_manager() {
        assert_eq!(fmt_mem(0), "0 MB");
        assert_eq!(fmt_mem(350 * MIB), "350 MB");
        assert_eq!(fmt_mem(1536 * MIB), "1.5 GB");
    }

    #[test]
    fn rates_pick_a_unit() {
        assert_eq!(fmt_rate(0), "0 KB/s");
        assert_eq!(fmt_rate(500 * 1024), "500 KB/s");
        assert_eq!(fmt_rate(12 * MIB + MIB / 2), "12.5 MB/s");
    }

    #[test]
    fn a_long_value_gets_smaller_instead_of_running_into_its_label() {
        assert_eq!(value_size(40.0, 50.0), TILE_VALUE);
        assert_eq!(value_size(60.0, 50.0), TILE_VALUE * 50.0 / 60.0);
        assert_eq!(value_size(0.0, 50.0), TILE_VALUE);
    }

    #[test]
    fn history_keeps_sixty_points() {
        let mut h = History::default();
        for i in 0..70 {
            h.push(i as f32);
        }
        let pts = h.points(100.0);
        assert_eq!(pts.len(), 60);
        assert_eq!(pts[0], 0.10);
        assert_eq!(pts[59], 0.69);
    }

    #[test]
    fn rows_sent_again_for_a_search_never_move_the_graphs() {
        let mut h = Histories::default();
        let reading = |cpu: f32| SystemSample { cpu, reading: true, ..SystemSample::default() };
        h.record(&reading(10.0));
        h.record(&reading(20.0));
        // Typing in the search box: the same totals with other rows (#39).
        for _ in 0..5 {
            h.record(&SystemSample { cpu: 20.0, reading: false, ..SystemSample::default() });
        }
        let pts = h.cpu.points(100.0);
        assert_eq!(pts[58], 0.10, "the graph didn't step on");
        assert_eq!(pts[59], 0.20);
    }

    #[test]
    fn first_reading_fills_the_whole_graph() {
        let mut h = History::default();
        h.push(42.0);
        let pts = h.points(100.0);
        assert_eq!(pts.len(), 60);
        assert!(pts.iter().all(|&p| p == 0.42));
    }

    #[test]
    fn rate_history_scales_to_its_peak_with_a_floor() {
        let mut h = History::default();
        h.push(0.0);
        h.push(10.0);
        assert_eq!(h.points(100.0)[58..], [0.0, 0.1], "peak below the floor uses the floor");
        h.push(400.0);
        assert_eq!(h.points(100.0)[57..], [0.0, 0.025, 1.0]);
    }

    #[test]
    fn the_list_scrolls_by_the_pixel_and_stops_at_the_ends() {
        // 12 rows, room for 5: at most 7 rows of scrolling.
        assert_eq!(rows_from(0.0, 12, 5), (0, 0.0, 0.0));
        assert_eq!(rows_from(ROW_H * 2.5, 12, 5), (2, ROW_H * 0.5, ROW_H * 2.5));
        assert_eq!(rows_from(-30.0, 12, 5), (0, 0.0, 0.0));
        assert_eq!(rows_from(ROW_H * 99.0, 12, 5), (7, 0.0, ROW_H * 7.0));
        // A list that fits doesn't move.
        assert_eq!(rows_from(ROW_H * 3.0, 4, 5), (0, 0.0, 0.0));
    }

    #[test]
    fn rows_fit_the_space_and_respect_the_cap() {
        assert_eq!(rows_that_fit(6.0 * ROW_H, 8), 6);
        assert_eq!(rows_that_fit(6.0 * ROW_H, 3), 3);
        assert_eq!(rows_that_fit(10.0, 8), 0);
    }

    /// Made-up apps and a minute of readings, for pictures.
    pub fn made_up() -> TaskPanel {
        let row = |i: u32, name: &str, cpu, mem: u64| AppRow {
            key: name.to_lowercase(),
            display: name.into(),
            exe_path: Some(name.into()),
            procs: vec![ProcId { pid: i, create_time: 0 }],
            cpu,
            mem: mem * MIB,
            protected: i == 6,
            admin: i == 5,
        };
        let apps = vec![row(1, "Browser", 6.2, 1240), row(2, "Photo editor", 3.8, 910), row(3, "Music", 0.9, 310), row(4, "Mail", 0.4, 220), row(5, "Notes", 0.1, 84), row(6, "System", 0.1, 60), row(7, "Terminal", 0.0, 42)];
        let mut t = TaskPanel::new();
        for i in 0..60 {
            let w = |k: f32, base: f32, swing: f32| base + swing * ((i as f32 * k).sin() + (i as f32 * k * 2.3).sin());
            t.hist.cpu.push(w(0.31, 22.0, 8.0));
            t.hist.mem.push(w(0.05, 84.0, 1.5));
            t.hist.gpu.push(w(0.22, 18.0, 7.0));
            t.hist.disk.push(w(0.9, 3.0e6, 1.4e6));
            t.hist.net.push(w(0.6, 2.0e6, 0.9e6));
        }
        t.sample = Some(SystemSample { cpu: 23.0, mem_used: 13800 * MIB, mem_total: 16384 * MIB, gpu: Some(17.0), gpu_temp_c: Some(51), npu: None, disk_bps: 3 * MIB, net_bps: 2 * MIB, apps, reading: true });
        t
    }

    /// Pictures for them; the last ones have none.
    pub fn dress(t: &mut TaskPanel, p: &mut Painter) {
        for (name, glyph, c) in [
            ("Browser", '\u{E774}', Rgba(0x3B, 0x82, 0xF6, 0xFF)),
            ("Photo editor", '\u{E91B}', Rgba(0xA8, 0x55, 0xF7, 0xFF)),
            ("Music", '\u{E8D6}', Rgba(0xF9, 0x73, 0x55, 0xFF)),
            ("Mail", '\u{E715}', Rgba(0x0E, 0xA5, 0xA5, 0xFF)),
            ("Notes", '\u{E70B}', Rgba(0xEA, 0xB3, 0x08, 0xFF)),
        ] {
            t.icons.insert(name.into(), Some(crate::ui::painter::shot::app_icon(p, 48, glyph, c)));
        }
    }

    /// The tab, on glass: `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_tasks() {
        use crate::ui::painter::shot;
        shot::language();
        let mut t = made_up();
        shot::tab(PanelId::TaskMgr, |p, area, hits| {
            dress(&mut t, p);
            t.draw(p, area, hits);
        });
        t.end = end_step(&t.end, EndEvent::Request("music".into()), 0);
        shot::tab_as("tab-taskmgr-end", PanelId::TaskMgr, |p, area, hits| {
            dress(&mut t, p);
            t.draw(p, area, hits);
        });
    }
}
