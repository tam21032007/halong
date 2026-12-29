//! The notes at the left, the open one at the right, ready to write in.

use std::path::PathBuf;

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::{MOST, Note, tidied};
use crate::clipboard::panel::{clear_confirmed, now_unix_ms, relative_time, tick_ms};
use crate::config::data_dir;
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::kept;
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::textbox::{Clicked, TextBox};

const LIST_W: f32 = 158.0;
const GAP: f32 = 10.0;
const ROW_H: f32 = 34.0;
const ROW_GAP: f32 = 2.0;
const PAD: f32 = 12.0;
const FOOT_H: f32 = 22.0;
const TEXT: f32 = 13.5;
const WHEEL_STEP: f32 = ROW_H + ROW_GAP;
/// What was written is kept this long after at the latest.
const SAVE_MS: u64 = 1000;

const GLYPH_NEW: char = '\u{E710}';
const GLYPH_DELETE: char = '\u{E74D}';

#[derive(Clone, Debug, PartialEq)]
pub enum NoteAction {
    New,
    Open(usize),
    /// The open one; only the second click does it.
    Delete,
}

#[derive(Default)]
pub struct NotesPanel {
    notes: Vec<Note>,
    open: usize,
    text: TextBox,
    /// Where they are kept, once read.
    file: Option<PathBuf>,
    /// Written in since the last save began.
    dirty: bool,
    saved_at: u64,
    saver: kept::Saver,
    delete_armed: Option<u64>,
    scroll: f32,
    /// The list as drawn last, to know what the wheel is over.
    list: RectF,
    over_list: bool,
}

impl NotesPanel {
    pub fn new() -> Self {
        Self::default()
    }

    fn load(&mut self, file: PathBuf) {
        self.notes = tidied(&kept::load::<Vec<Note>>(&file));
        self.file = Some(file);
        self.open_note(0);
    }

    /// There always is an open one: a blank one when there are none.
    fn open_note(&mut self, i: usize) {
        if self.notes.is_empty() {
            self.notes.push(Note { text: String::new(), at_ms: now_unix_ms() });
        }
        self.open = i.min(self.notes.len() - 1);
        self.text.set(&self.notes[self.open].text);
        self.delete_armed = None;
    }

    /// Takes what is in the text box over into the open note.
    fn written(&mut self) {
        let Some(n) = self.notes.get_mut(self.open) else { return };
        if n.text != self.text.text() {
            *n = Note { text: self.text.text().to_string(), at_ms: now_unix_ms() };
            self.dirty = true;
        }
    }

    /// Keeps what was written: now and then in the background, or `at_once`
    /// before going on.
    fn save(&mut self, at_once: bool) {
        let last = if at_once { self.saver.wait() } else { self.saver.result() };
        self.saved(last);
        if !self.dirty || (!at_once && (self.saver.busy() || tick_ms().saturating_sub(self.saved_at) < SAVE_MS)) {
            return;
        }
        let Some(file) = self.file.clone() else { return };
        self.saved_at = tick_ms();
        self.dirty = false;
        let notes = self.notes.clone();
        let save = move || kept::save_through(&file, &tidied(&notes));
        let begun = if at_once { save() } else { self.saver.start(save) };
        self.saved(begun);
    }

    /// What couldn't be saved is still to be.
    fn saved(&mut self, how: std::io::Result<()>) {
        if let Err(e) = how {
            self.dirty = true;
            log::debug(&format!("keeping the notes failed: {e}"));
        }
    }

    /// Whether something written isn't on the disk yet.
    fn unsaved(&self) -> bool {
        self.dirty || self.saver.busy()
    }

    fn new_note(&mut self) {
        if self.notes.iter().filter(|n| !n.is_blank()).count() >= MOST {
            return;
        }
        self.notes.retain(|n| !n.is_blank());
        self.notes.insert(0, Note { text: String::new(), at_ms: now_unix_ms() });
        self.scroll = 0.0;
        self.open_note(0);
    }

    fn delete(&mut self) {
        if !clear_confirmed(self.delete_armed, tick_ms()) {
            self.delete_armed = Some(tick_ms());
            return;
        }
        self.notes.remove(self.open);
        self.dirty = true;
        self.open_note(self.open);
        self.save(true);
    }

    fn draw_list(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let (ink, dim) = (p.theme.text, p.theme.dim());
        let new = RectF { h: ROW_H, ..r };
        let full = self.notes.iter().filter(|n| !n.is_blank()).count() >= MOST;
        parts::button(p, new, parts::Kind::Normal, Some(GLYPH_NEW), if full { tr("No more fit") } else { tr("New note") });
        hits.push(HitRegion { rect: new, action: Action::Note(NoteAction::New), drag: false });

        let list = RectF { y: r.y + ROW_H + 6.0, h: r.h - ROW_H - 6.0, ..r };
        self.list = list;
        let all = self.notes.len() as f32 * (ROW_H + ROW_GAP) - ROW_GAP;
        self.scroll = self.scroll.min(all - list.h).max(0.0);
        crate::ui::scroll::report(list, self.scroll, all, false, WHEEL_STEP);
        let track = p.theme.track();
        p.push_clip(list);
        for (i, n) in self.notes.iter().enumerate() {
            let row = RectF { y: list.y + i as f32 * (ROW_H + ROW_GAP) - self.scroll, h: ROW_H, ..list };
            if row.y + row.h <= list.y || row.y >= list.y + list.h {
                continue;
            }
            let on = i == self.open;
            p.light_as(row, parts::ROW);
            if on {
                p.round_rect(row, parts::ROW, track);
            }
            p.text(n.title(), RectF { x: row.x + 12.0, w: row.w - 20.0, ..row }, &TextStyle { size: 13.0, weight: if on { 600 } else { 400 }, color: if on { ink } else { dim }, ..TextStyle::default() });
            let top = row.y.max(list.y);
            let seen = RectF { y: top, h: (row.y + row.h).min(list.y + list.h) - top, ..row };
            hits.push(HitRegion { rect: seen, action: Action::Note(NoteAction::Open(i)), drag: false });
        }
        p.pop_clip();
    }

    fn draw_note(&mut self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        parts::card(p, r);
        let foot = RectF { x: r.x + PAD, y: r.y + r.h - FOOT_H - 6.0, w: r.w - 2.0 * PAD, h: FOOT_H };
        let area = RectF { x: r.x + PAD, y: r.y + PAD - 2.0, w: r.w - 2.0 * PAD, h: foot.y - r.y - PAD - 2.0 };
        self.text.draw(p, area, tr("Write something down…"), TEXT);
        let Some(n) = self.notes.get(self.open).filter(|n| !n.is_blank()) else { return };
        let small = TextStyle { size: 11.5, color: p.theme.faint(), ..TextStyle::default() };
        let now = now_unix_ms();
        let words = if now - n.at_ms < 60_000 { tr("Saved just now").to_string() } else { trf("Saved {} ago", &[&relative_time(now, n.at_ms)]) };
        p.text(if self.unsaved() { "…" } else { &words }, RectF { w: foot.w - 110.0, ..foot }, &small);
        let bin = if clear_confirmed(self.delete_armed, tick_ms()) {
            let bad = p.theme.bad();
            let st = TextStyle { size: 12.0, weight: 600, color: bad, align: Align::Center, ..TextStyle::default() };
            let w = p.text_width(tr("Delete it?"), &st).ceil() + 24.0;
            let b = RectF { x: foot.x + foot.w + 4.0 - w, w, ..foot };
            p.round_rect(b, parts::round(b.h), bad.alpha(0.18));
            p.text(tr("Delete it?"), b, &st);
            b
        } else {
            let b = RectF { x: foot.x + foot.w - 22.0, y: foot.y - 2.0, w: 26.0, h: 26.0 };
            parts::icon_button(p, b, GLYPH_DELETE);
            b
        };
        hits.push(HitRegion { rect: bin, action: Action::Note(NoteAction::Delete), drag: false });
    }
}

impl Panel for NotesPanel {
    fn id(&self) -> PanelId {
        PanelId::Notes
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        if self.file.is_none() {
            self.load(data_dir().join("notes.json"));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.text.keys.release();
        self.written();
        self.save(true);
        // In order again next time, with the same one open.
        let same = self.notes.get(self.open).cloned();
        self.notes = tidied(&self.notes);
        self.open = same.and_then(|s| self.notes.iter().position(|n| *n == s)).unwrap_or(0);
        self.open_note(self.open);
        self.scroll = 0.0;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.save(false);
        self.delete_armed = self.delete_armed.filter(|t| clear_confirmed(Some(*t), tick_ms()));
        self.draw_list(p, RectF { w: LIST_W, ..area }, hits);
        self.draw_note(p, RectF { x: area.x + LIST_W + GAP, w: area.w - LIST_W - GAP, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Note(a) = a else { return false };
        self.written();
        match a {
            NoteAction::New => {
                self.new_note();
                self.text.keys.focus(ctx.hwnd);
            }
            NoteAction::Open(i) => {
                self.open_note(*i);
                // Chosen with a key, it is written on with keys.
                if crate::taskbar::winwatch::foreground() == Some(ctx.hwnd.0 as isize) {
                    self.text.keys.focus(ctx.hwnd);
                }
            }
            NoteAction::Delete => self.delete(),
        }
        true
    }

    fn on_event(&mut self, _e: &AppEvent, _ctx: &mut Ctx) -> bool {
        false
    }

    /// Only until what was written is kept, or the question is gone.
    fn tick_ms(&self) -> Option<u32> {
        (self.unsaved() || self.delete_armed.is_some()).then_some(500)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.text.keys.active() {
            return false;
        }
        if c == '\u{1b}' {
            self.text.keys.release();
            return true;
        }
        self.text.on_char(c, ctx.hwnd);
        self.written();
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        let meant = self.text.keys.active() && self.text.on_key(key);
        self.written();
        meant
    }

    fn on_press(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> bool {
        if !self.text.press(x, y) {
            return false;
        }
        self.text.keys.focus(ctx.hwnd);
        true
    }

    /// Cut, Copy and Paste with the mouse (#393).
    fn on_right_click(&mut self, x: f32, y: f32, ctx: &mut Ctx) -> Option<Clicked> {
        let on = self.text.right_click(x, y)?;
        self.text.keys.focus(ctx.hwnd);
        Some(on)
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        self.text.drag(x, y);
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_list = self.list.contains(x, y);
    }

    fn holds_open(&self) -> bool {
        self.text.keys.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.over_list {
            self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        } else {
            self.text.on_wheel(delta);
        }
        true
    }
}

impl Drop for NotesPanel {
    fn drop(&mut self) {
        self.written();
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    fn panel(name: &str) -> NotesPanel {
        let mut n = NotesPanel::new();
        n.load(kept::test_file(name));
        n
    }

    fn write(n: &mut NotesPanel, s: &str) {
        s.chars().for_each(|c| n.text.on_char(c, HWND::default()));
        n.written();
    }

    fn titles(n: &NotesPanel) -> Vec<&str> {
        n.notes.iter().map(Note::title).collect()
    }

    #[test]
    fn what_is_written_is_there_again_next_time() {
        let mut n = panel("notes-again");
        write(&mut n, "Milk");
        n.new_note();
        write(&mut n, "Call\nthe bank");
        drop(n);
        let n = panel("notes-again");
        assert_eq!(titles(&n).len(), 2);
        assert!(titles(&n).contains(&"Call") && titles(&n).contains(&"Milk"));
        std::fs::remove_file(kept::test_file("notes-again")).unwrap();
    }

    #[test]
    fn typing_goes_on_while_the_notes_are_saved_and_all_of_it_is_kept() {
        let mut n = panel("notes-background");
        // A disk that takes until told.
        let (go, wait) = std::sync::mpsc::channel::<()>();
        n.saver.start(move || wait.recv().map_err(std::io::Error::other)).unwrap();
        write(&mut n, "Mil");
        n.save(false);
        assert!(n.dirty && n.unsaved(), "one at a time");
        write(&mut n, "k");
        go.send(()).unwrap();
        n.save(true);
        assert!(!n.unsaved());
        assert_eq!(kept::load::<Vec<Note>>(&kept::test_file("notes-background"))[0].text, "Milk");
        std::fs::remove_file(kept::test_file("notes-background")).unwrap();
    }

    #[test]
    fn a_save_that_failed_is_tried_again() {
        let mut n = panel("notes-failed");
        write(&mut n, "a");
        n.dirty = false;
        n.saver.start(|| Err(std::io::Error::other("full"))).unwrap();
        while n.saver.busy() {
            std::thread::yield_now();
        }
        n.saved_at = tick_ms();
        n.save(false);
        assert!(n.dirty);
        n.save(true);
        assert!(!n.unsaved());
        std::fs::remove_file(kept::test_file("notes-failed")).unwrap();
    }

    #[test]
    fn new_ones_dont_pile_up_while_blank() {
        let mut n = panel("notes-blank");
        n.new_note();
        n.new_note();
        assert_eq!(n.notes.len(), 1);
        write(&mut n, "a");
        n.new_note();
        assert_eq!((n.notes.len(), n.open), (2, 0));
        n.dirty = false;
    }

    #[test]
    fn deleting_asks_first_and_opens_the_next() {
        let mut n = panel("notes-delete");
        write(&mut n, "a");
        n.new_note();
        write(&mut n, "b");
        n.delete();
        assert_eq!(n.notes.len(), 2);
        n.delete();
        assert_eq!((titles(&n), n.text.text()), (vec!["a"], "a"));
        n.delete();
        n.delete();
        assert_eq!((n.notes.len(), n.text.text()), (1, ""));
        std::fs::remove_file(kept::test_file("notes-delete")).unwrap();
    }

    /// Some notes, and none yet; `NP_THEME`, `NP_GLASS`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_notes() {
        use crate::home::shots;
        shots::words();
        let vi = crate::i18n::current() == crate::i18n::Lang::Vi;
        let ago = |en: &str, there: &str, m: i64| Note { text: if vi { there } else { en }.into(), at_ms: now_unix_ms() - m * 60_000 };
        let mut n = NotesPanel::new();
        n.notes = vec![
            ago("Trip to the hills\n\nTickets: coach B, seats 14 and 15\nTake: torch, rain jacket, charger\n\nAsk Mira about the guest house", "Đi Đà Lạt\n\nVé: toa B, ghế 14 và 15\nMang theo: đèn pin, áo mưa, sạc\n\nHỏi Mai về nhà nghỉ", 2),
            ago("Shopping", "Đi chợ", 90),
            ago("Books to read", "Sách cần đọc", 60 * 26),
            ago("Wi-Fi at the café is slow before noon", "Wi-Fi ở quán cà phê chậm vào buổi sáng", 60 * 50),
        ];
        n.open_note(0);
        let size = (560.0, 260.0);
        shots::tab("notes", PanelId::Notes, size, |p, area, hits| n.draw(p, area, hits));
        n.delete_armed = Some(tick_ms());
        shots::tab("notes-asks", PanelId::Notes, size, |p, area, hits| n.draw(p, area, hits));
        let mut none = NotesPanel::new();
        none.open_note(0);
        shots::tab("notes-none", PanelId::Notes, size, |p, area, hits| none.draw(p, area, hits));
    }
}
