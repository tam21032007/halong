//! The Todo tab: the tasks, and under them a line to write another one in. Done
//! ones fold away under "3 done". Home shows the same.

use std::path::PathBuf;

use super::{MOST, Todo, ordered, overdue, parse};
use crate::calendar::remind::{self, when_text};
use crate::clipboard::panel::now_unix_ms;
use crate::config::data_dir;
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::panels::{AtHome, Ctx, HomePart, Panel, PanelId};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::pointed::Pointed;

const WRITE_H: f32 = 36.0;
const GAP: f32 = 6.0;
const ROW_H: f32 = 36.0;
/// Before a row's box, the box itself, and the cross at its end.
const PAD: f32 = 8.0;
const BOX_W: f32 = 20.0;
const REMOVE: f32 = 26.0;
const DUE_W: f32 = 150.0;
const WHEEL_STEP: f32 = ROW_H;

const GLYPH_ADD: char = '\u{E710}';
const GLYPH_TICKED: char = '\u{E73A}';
const GLYPH_REMOVE: char = '\u{E711}';
const GLYPH_FOLDED: char = '\u{E76C}';
const GLYPH_UNFOLDED: char = '\u{E70D}';

#[derive(Clone, Debug, PartialEq)]
pub enum TodoAction {
    /// Type a new one.
    Write,
    /// Tick a task off, or open it again (its place in the list).
    Toggle(usize),
    Remove(usize),
    /// Fold or unfold the done ones.
    ShowDone,
    ClearDone,
}

#[derive(Default)]
pub struct TodoPanel {
    /// Always in the order shown (`ordered`), so a row's number is its place.
    items: Vec<Todo>,
    /// Where they are kept, once read.
    file: Option<PathBuf>,
    field: Field,
    show_done: bool,
    scroll: f32,
    /// The list as drawn last, to know what the wheel is over.
    list: RectF,
    over_list: bool,
    /// The row the pointer is on has a cross.
    pointed: Pointed,
}

impl TodoPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// With something made up in it.
    #[cfg(test)]
    pub fn for_picture(vi: bool) -> Self {
        let now = remind::now();
        let one = |en: &str, there: &str, due: Option<i64>, done| Todo { text: if vi { there } else { en }.into(), due: due.map(|h| now + h * 60), done, added_ms: 0 };
        let items = [
            one("Pay rent", "Trả tiền nhà", Some(48), false),
            one("Call the dentist", "Gọi nha sĩ", Some(-1), false),
            one("A birthday present for Mira", "Mua quà sinh nhật cho Mai", None, false),
            one("Water the plants", "Tưới cây", None, true),
        ];
        TodoPanel { items: ordered(&items), ..Self::default() }
    }

    fn load(&mut self, file: PathBuf) {
        self.items = ordered(&kept::load::<Vec<Todo>>(&file));
        self.file = Some(file);
    }

    fn changed(&mut self) {
        self.items = ordered(&self.items);
        let Some(file) = &self.file else { return };
        if let Err(e) = kept::save_through(file, &self.items) {
            log::debug(&format!("keeping the tasks failed: {e}"));
        }
    }

    /// False when nothing was typed, or no more fit.
    fn add(&mut self, text: &str, now: i64) -> bool {
        let Some((text, due)) = parse(text, now).filter(|_| self.items.len() < MOST) else { return false };
        // The newest wins ties, also when added within the same millisecond.
        let added_ms = (now_unix_ms() as u64).max(self.items.iter().map(|t| t.added_ms + 1).max().unwrap_or(0));
        self.items.push(Todo { text, due, done: false, added_ms });
        self.changed();
        true
    }

    fn toggle(&mut self, i: usize) {
        let Some(t) = self.items.get_mut(i) else { return };
        t.done = !t.done;
        self.changed();
    }

    fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
            self.changed();
        }
    }

    fn clear_done(&mut self) {
        self.items.retain(|t| !t.done);
        self.show_done = false;
        self.changed();
    }

    fn open_count(&self) -> usize {
        self.items.iter().filter(|t| !t.done).count()
    }

    fn draw_write(&self, p: &mut Painter, r: RectF, now: i64, hits: &mut Vec<HitRegion>) {
        let words = parts::field_box(p, r, self.field.active(), Some(GLYPH_ADD));
        // While typing, the day that is understood shows at the end.
        let when = parse(&self.field.text, now).and_then(|(_, due)| due).filter(|_| self.field.active()).map(|at| format!("{}  ·  Enter", when_text(at, now)));
        let st = TextStyle { size: 11.5, color: p.theme.accent, align: Align::Right, ..TextStyle::default() };
        let when_w = when.as_ref().map_or(0.0, |w| p.text_width(w, &st).ceil() + 12.0);
        self.field.draw(p, RectF { w: (words.w - when_w).max(0.0), ..words }, tr("Add a task, e.g. Pay rent friday"), 13.0);
        if let Some(w) = &when {
            p.text(w, RectF { x: words.x + words.w - when_w, w: when_w, ..r }, &st);
        }
        hits.push(HitRegion { rect: r, action: Action::Todo(TodoAction::Write), drag: false });
    }

    fn draw_task(&self, p: &mut Painter, row: RectF, seen: RectF, on: bool, i: usize, now: i64, hits: &mut Vec<HitRegion>) {
        let t = &self.items[i];
        let light = row.inset(1.0);
        p.light_as(RectF { x: row.x, w: row.w, ..light }, parts::ROW);
        parts::check(p, RectF { x: row.x + PAD, w: BOX_W, ..row }, t.done);
        let remove = RectF { x: row.x + row.w - REMOVE - 4.0, y: row.y + (row.h - REMOVE) / 2.0, w: REMOVE, h: REMOVE };
        if on {
            parts::icon_button(p, remove, GLYPH_REMOVE);
        }
        let late = overdue(t, now);
        let due = t.due.filter(|_| !t.done).map(|at| when_text(at, now));
        let due_st = TextStyle { size: 11.5, color: if late { p.theme.bad() } else { p.theme.faint() }, align: Align::Right, ..TextStyle::default() };
        let due_w = due.as_ref().map_or(0.0, |d| (p.text_width(d, &due_st).ceil() + 8.0).min(DUE_W));
        let x = row.x + PAD + BOX_W + 10.0;
        let st = TextStyle { size: 13.0, color: if t.done { p.theme.faint() } else { p.theme.text }, ..TextStyle::default() };
        p.text(&t.text, RectF { x, w: (remove.x - 6.0 - due_w - x).max(0.0), ..row }, &st);
        if let Some(d) = &due {
            p.text(d, RectF { x: remove.x - due_w - 4.0, w: due_w, ..row }, &due_st);
        }
        // The text and the box both tick; only the parts on view are clickable.
        hits.push(HitRegion { rect: RectF { w: remove.x - row.x, ..seen }, action: Action::Todo(TodoAction::Toggle(i)), drag: false });
        hits.push(HitRegion { rect: RectF { x: remove.x, w: row.x + row.w - remove.x, ..seen }, action: Action::Todo(TodoAction::Remove(i)), drag: false });
    }

    fn draw_done_line(&self, p: &mut Painter, row: RectF, seen: RectF, hits: &mut Vec<HitRegion>) {
        let done = self.items.len() - self.open_count();
        let dim = p.theme.dim();
        p.icon(if self.show_done { GLYPH_UNFOLDED } else { GLYPH_FOLDED }, RectF { x: row.x + PAD, w: BOX_W, ..row }, 10.0, dim);
        let label = tr("Clear");
        let w = parts::button_width(p, None, label);
        let x = row.x + PAD + BOX_W + 10.0;
        let end = row.x + row.w - if self.show_done { w + 8.0 } else { 0.0 };
        p.text(&trf("{} done", &[&done]), RectF { x, w: end - x, ..row }, &TextStyle { size: 12.0, weight: 600, color: dim, ..TextStyle::default() });
        p.light_as(RectF { w: end - row.x, y: row.y + 1.0, h: row.h - 2.0, ..row }, parts::ROW);
        hits.push(HitRegion { rect: RectF { w: end - row.x, ..seen }, action: Action::Todo(TodoAction::ShowDone), drag: false });
        if self.show_done {
            let b = RectF { x: row.x + row.w - w - 4.0, y: row.y + 4.0, w, h: row.h - 8.0 };
            parts::button(p, b, parts::Kind::Quiet, None, label);
            hits.push(HitRegion { rect: RectF { x: b.x, w: b.w, ..seen }, action: Action::Todo(TodoAction::ClearDone), drag: false });
        }
    }

    fn draw_list(&mut self, p: &mut Painter, list: RectF, now: i64, hits: &mut Vec<HitRegion>) {
        self.list = list;
        self.pointed.begin();
        if self.items.is_empty() {
            return crate::home::empty(p, list, GLYPH_TICKED, tr("All done"), tr("Write down what you must not forget"));
        }
        let open = self.open_count();
        let done = self.items.len() - open;
        // The open tasks, the "done" line, and the done tasks while unfolded.
        let rows: Vec<Option<usize>> = (0..open).map(Some).chain((done > 0).then_some(None)).chain((open..self.items.len()).filter(|_| self.show_done).map(Some)).collect();
        let all = rows.len() as f32 * ROW_H;
        self.scroll = self.scroll.min(all - list.h).max(0.0);
        crate::ui::scroll::report(list, self.scroll, all, false, WHEEL_STEP);
        p.push_clip(list);
        for (k, what) in rows.iter().enumerate() {
            let row = RectF { y: list.y + k as f32 * ROW_H - self.scroll, h: ROW_H, ..list };
            if row.y + row.h <= list.y || row.y >= list.y + list.h {
                continue;
            }
            let top = row.y.max(list.y);
            let seen = RectF { y: top, h: (row.y + row.h).min(list.y + list.h) - top, ..row };
            let on = self.pointed.row(seen);
            match what {
                Some(i) => self.draw_task(p, row, seen, on, *i, now, hits),
                None => self.draw_done_line(p, row, seen, hits),
            }
        }
        p.pop_clip();
    }

    fn load_once(&mut self) {
        if self.file.is_none() {
            self.load(data_dir().join("todos.json"));
        }
    }
}

impl Panel for TodoPanel {
    fn id(&self) -> PanelId {
        PanelId::Todo
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        crate::calendar::typed::look();
        self.load_once();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.scroll = 0.0;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let now = remind::now();
        self.draw_list(p, RectF { h: (area.h - WRITE_H - GAP).max(0.0), ..area }, now, hits);
        self.draw_write(p, RectF { y: area.y + area.h - WRITE_H, h: WRITE_H, ..area }, now, hits);
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        self.draw(p, area, hits);
    }

    fn on_home(&mut self, how: AtHome, ctx: &mut Ctx) {
        match how {
            AtHome::Seen => self.on_open(ctx),
            AtHome::Counted => self.load_once(),
            AtHome::Gone => self.on_close(ctx),
        }
    }

    fn home_count(&self) -> usize {
        self.open_count()
    }

    fn pointed(&mut self, at: Option<(f32, f32)>) -> bool {
        self.pointed.go(at)
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Todo(a) = a else { return false };
        match a {
            TodoAction::Write => self.field.focus(ctx.hwnd),
            TodoAction::Toggle(i) => self.toggle(*i),
            TodoAction::Remove(i) => self.remove(*i),
            TodoAction::ShowDone => self.show_done = !self.show_done,
            TodoAction::ClearDone => self.clear_done(),
        }
        true
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.field)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.field.active() {
            return false;
        }
        match c {
            '\r' => {
                let text = self.field.text.clone();
                if self.add(&text, remind::now()) {
                    self.field.text.clear();
                }
            }
            '\u{1b}' if self.field.text.is_empty() => self.field.release(),
            c => self.field.on_char(c, ctx.hwnd),
        }
        true
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_list = self.list.contains(x, y);
    }

    fn holds_open(&self) -> bool {
        self.field.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_list {
            return false;
        }
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::words::DAY_MIN;

    /// A Monday, 14:05, in minutes of local time.
    const NOW: i64 = 20_794 * DAY_MIN + 14 * 60 + 5;

    fn panel(name: &str) -> TodoPanel {
        let mut t = TodoPanel::new();
        t.load(kept::test_file(name));
        t
    }

    fn texts(t: &TodoPanel) -> Vec<(&str, bool)> {
        t.items.iter().map(|i| (i.text.as_str(), i.done)).collect()
    }

    #[test]
    fn what_is_added_is_there_next_time() {
        let mut t = panel("todo-again");
        assert!(t.add("buy milk", NOW));
        assert!(t.add("pay rent friday", NOW));
        assert!(!t.add("   ", NOW));
        drop(t);
        let t = panel("todo-again");
        assert_eq!(texts(&t), [("Pay rent", false), ("buy milk", false)]);
        std::fs::remove_file(kept::test_file("todo-again")).unwrap();
    }

    #[test]
    fn ticking_moves_a_task_to_done_and_back() {
        let mut t = panel("todo-tick");
        t.add("a", NOW);
        t.add("b", NOW);
        // "b" is the newest, so it is first.
        t.toggle(0);
        assert_eq!(texts(&t), [("a", false), ("b", true)]);
        t.toggle(1);
        assert_eq!(texts(&t), [("b", false), ("a", false)]);
        t.toggle(9);
        assert_eq!(t.items.len(), 2);
        std::fs::remove_file(kept::test_file("todo-tick")).unwrap();
    }

    #[test]
    fn clearing_removes_only_done_tasks() {
        let mut t = panel("todo-clear");
        for s in ["a", "b", "c"] {
            t.add(s, NOW);
        }
        t.toggle(0);
        t.toggle(0);
        t.clear_done();
        assert_eq!(texts(&t), [("a", false)]);
        t.remove(0);
        t.remove(0);
        assert!(t.items.is_empty());
        std::fs::remove_file(kept::test_file("todo-clear")).unwrap();
    }

    #[test]
    fn no_more_than_the_most_are_taken() {
        let mut t = TodoPanel::new();
        t.items = (0..MOST).map(|i| Todo { text: i.to_string(), due: None, done: false, added_ms: 0 }).collect();
        assert!(!t.add("one too many", NOW));
    }

    /// Some tasks, and one that is late.
    fn sample() -> TodoPanel {
        let (now, ms) = (remind::now(), now_unix_ms() as u64);
        let one = |text: &str, due, done| Todo { text: text.into(), due, done, added_ms: ms };
        let mut t = TodoPanel::new();
        t.items = ordered(&[
            one("Pay rent", Some(now + 3 * DAY_MIN), false),
            one("Call the dentist", Some(now - 60), false),
            one("Buy a birthday present for Mira, and wrap it, and write the card that goes with it", None, false),
            one("Water the plants", None, true),
            one("Send the report", None, true),
        ]);
        t
    }

    #[test]
    fn a_cross_shows_only_on_the_row_pointed_at_but_can_always_be_reached() {
        let mut t = sample();
        crate::ui::painter::shot::take("todo-rows", 400, 260, |p| {
            let area = RectF { x: 0.0, y: 0.0, w: 400.0, h: 260.0 };
            let mut hits = Vec::new();
            t.draw(p, area, &mut hits);
            assert_eq!(hits.iter().filter(|h| matches!(h.action, Action::Todo(TodoAction::Remove(_)))).count(), 3);
            assert!(t.pointed(Some((20.0, 50.0))));
            t.draw(p, area, &mut Vec::new());
            assert!(!t.pointed(Some((90.0, 50.0))) && t.pointed(Some((90.0, 90.0))), "drawn anew only for another row");
        });
        assert_eq!(t.home_count(), 3);
    }

    /// Tasks with one row pointed at, one being typed, and none; `NP_THEME`,
    /// `NP_GLASS`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_todo() {
        use crate::home::shots;
        shots::words();
        let mut t = sample();
        t.show_done = true;
        let size = (560.0, 260.0);
        shots::tab("todo", PanelId::Todo, size, |p, area, hits| {
            t.pointed(Some((area.x + 60.0, area.y + 50.0)));
            t.draw(p, area, hits);
        });
        if crate::i18n::current() == crate::i18n::Lang::Vi {
            smooth_core::words::set_language("vi");
            t.items = [("Trả tiền nhà", 3), ("Mua sách Giải tích", 30)].map(|(what, hours)| Todo { text: what.into(), due: Some(remind::now() + hours * 60), done: false, added_ms: 0 }).to_vec();
            t.field = Field::typed("Nộp báo cáo thứ sáu 17h");
        } else {
            t.field = Field::typed("Hand in the report friday 5pm");
        }
        shots::tab("todo-typed", PanelId::Todo, size, |p, area, hits| t.draw(p, area, hits));
        let mut none = TodoPanel::new();
        shots::tab("todo-empty", PanelId::Todo, size, |p, area, hits| none.draw(p, area, hits));
    }
}
