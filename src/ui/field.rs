//! A one-line text field in the island: what is typed, and the keyboard,
//! which it takes when clicked and hands back when done. One for a password
//! (`Field::secret`) shows dots and gives nothing to the clipboard.

use std::cell::Cell;
use std::ops::Range;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::Ime::{HIMC, IACE_DEFAULT, ImmAssociateContextEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

use super::edit::Text;
use super::textbox::{CTRL_A, CTRL_C, CTRL_V, CTRL_X, Clicked};
use crate::clipboard::watch::{self, Payload};
use crate::controls::wifi::wipe_text;
use crate::layout::RectF;
use crate::log;
use crate::ui::painter::{Painter, TextStyle};

pub const MAX_TEXT: usize = 64;
/// What Windows types for Ctrl+Backspace.
const CTRL_BACKSPACE: char = '\u{7f}';
const CARET_H: f32 = 14.0;
/// Text larger than this has a cursor of its own height.
const LARGE_TEXT: f32 = 16.0;
/// In place of each letter of a password.
const DOT: char = '\u{25CF}';

thread_local! {
    /// Whose keyboard the island took last (raw HWND).
    static BEFORE: Cell<isize> = const { Cell::new(0) };
}

/// The window that had the keyboard before the island `hwnd`, which has it now,
/// whoever of the island took it: one box can take it over from another. `None`
/// too when nobody knows: rather nothing than a window from long ago.
pub fn before(hwnd: HWND) -> Option<isize> {
    let had = BEFORE.get();
    (had != 0 && unsafe { GetForegroundWindow() } == hwnd).then_some(had)
}

/// The keyboard while something in the island is typed into.
#[derive(Default)]
pub struct Keyboard {
    active: bool,
    /// The window that had the keyboard before, and the island's own.
    prev: Option<isize>,
    own: isize,
}

impl Keyboard {
    pub fn active(&self) -> bool {
        self.active
    }

    /// Takes the keyboard for the island's window.
    pub fn focus(&mut self, hwnd: HWND) {
        if self.has_keyboard() {
            return;
        }
        self.active = true;
        self.own = hwnd.0 as isize;
        if unsafe { GetForegroundWindow() } != hwnd {
            self.remember();
        }
        // Also after a key that a hook took, not a click here: Windows then
        // thinks another window was used last, and would refuse.
        crate::taskbar::winwatch::come_to_front(hwnd);
    }

    /// Keeps in mind whose the keyboard is, as `focus` does. A window that takes it as
    /// it shows has to ask for this before: afterwards it is in front itself.
    pub fn remember(&mut self) {
        self.prev = crate::taskbar::winwatch::had_keyboard();
        BEFORE.set(self.prev.unwrap_or_default());
    }

    /// Whether what is typed comes here: the user may have clicked into
    /// another window since.
    pub fn has_keyboard(&self) -> bool {
        self.active && unsafe { GetForegroundWindow() }.0 as isize == self.own
    }

    /// Done, with the keyboard about to go elsewhere by itself.
    pub fn let_go(&mut self) {
        self.active = false;
        self.prev = None;
    }

    /// Gives the keyboard back to the window that had it, unless the user
    /// has already moved on to another.
    pub fn release(&mut self) {
        let ours = self.has_keyboard();
        self.active = false;
        if let Some(to) = self.prev.take().filter(|_| ours) {
            BEFORE.set(0);
            unsafe {
                let _ = SetForegroundWindow(HWND(to as *mut _));
            }
        }
    }
}

pub struct Field {
    pub text: String,
    keys: Keyboard,
    /// Bytes behind the caret, and behind where the selection began. Counted
    /// from the end: whoever puts another text in has the caret behind it.
    behind: usize,
    began: usize,
    /// The most characters it takes.
    most: usize,
    /// It is a password.
    secret: bool,
    /// A password that may be seen for now.
    pub shown: bool,
}

impl Default for Field {
    fn default() -> Self {
        Field::with_room(MAX_TEXT)
    }
}

impl Field {
    /// A field for longer texts than usual.
    pub fn with_room(most: usize) -> Field {
        Field { text: String::new(), keys: Keyboard::default(), behind: 0, began: 0, most, secret: false, shown: false }
    }

    /// For a password.
    pub fn secret(most: usize) -> Field {
        Field { secret: true, ..Field::with_room(most) }
    }

    /// What was typed, which is gone from here then.
    pub fn take(&mut self) -> String {
        (self.behind, self.began) = (0, 0);
        std::mem::take(&mut self.text)
    }

    /// Being typed into, for a picture: without a window.
    #[cfg(test)]
    pub fn typed(text: &str) -> Field {
        Field { text: text.into(), keys: Keyboard { active: true, ..Keyboard::default() }, ..Field::default() }
    }

    pub fn active(&self) -> bool {
        self.keys.active()
    }

    pub fn focus(&mut self, hwnd: HWND) {
        self.keys.focus(hwnd);
        self.compose(false);
    }

    /// Keyboards that compose (Vietnamese Telex, Chinese) turn letters into
    /// others, unseen in a password: there they are off. All boxes of the
    /// island share its window, so they are on again after it.
    fn compose(&self, on: bool) {
        if self.secret && self.keys.own != 0 {
            let _ = unsafe { ImmAssociateContextEx(HWND(self.keys.own as *mut _), HIMC::default(), if on { IACE_DEFAULT } else { 0 }) };
        }
    }

    pub fn has_keyboard(&self) -> bool {
        self.keys.has_keyboard()
    }

    pub fn let_go(&mut self) {
        self.compose(true);
        self.keys.let_go();
    }

    pub fn release(&mut self) {
        self.compose(true);
        self.keys.release();
    }

    /// The text with its caret, for `edit`.
    fn lend(&self) -> Text {
        let mut t = if self.secret { Text::secret(&self.text, self.most) } else { Text::new(&self.text) };
        t.go_to(self.text.len().saturating_sub(self.began), false);
        t.go_to(self.text.len().saturating_sub(self.behind), true);
        t
    }

    fn take_back(&mut self, t: Text) {
        let (s, caret, len) = (t.selection(), t.caret(), t.as_str().len());
        self.behind = len - caret;
        self.began = len - if caret == s.start { s.end } else { s.start };
        self.put(t.into_string());
    }

    /// The text is this one now; of a password nothing stays behind in memory.
    fn put(&mut self, text: String) {
        let old = std::mem::replace(&mut self.text, text);
        if self.secret {
            wipe_text(old);
        }
    }

    fn selection(&self) -> Range<usize> {
        self.lend().selection()
    }

    /// An arrow key, Home, End or Delete; false when it means nothing here.
    pub fn on_key(&mut self, key: VIRTUAL_KEY) -> bool {
        let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0.into()) } < 0;
        self.go(key, held(VK_CONTROL), held(VK_SHIFT))
    }

    /// `word`: Ctrl is down; `select`: Shift is.
    fn go(&mut self, key: VIRTUAL_KEY, word: bool, select: bool) -> bool {
        let mut t = self.lend();
        match key {
            VK_LEFT => t.left(word, select),
            VK_RIGHT => t.right(word, select),
            VK_HOME => t.go_to(0, select),
            VK_END => t.go_to(self.text.len(), select),
            VK_DELETE => t.delete(word),
            _ => return false,
        }
        self.take_back(t);
        true
    }

    /// The box `r` it was drawn in was clicked at `x`: the caret goes there;
    /// `select`: what lies between is chosen. `width`: of words, as drawn.
    pub fn click(&mut self, x: f32, r: RectF, select: bool, width: impl Fn(&str) -> f32) {
        let mut t = self.lend();
        // As in `draw_in`: how far a place is from where the line begins, and how
        // much of a long line is left out before it.
        let from_end = crate::i18n::rtl() && !crate::ui::painter::right_to_left(&self.text);
        let along = |at: usize| if from_end { width(&self.text[at..]) } else { width(&self.text[..at]) };
        let over = (along(t.caret()) + 3.0 - r.w).max(0.0);
        let x = x - r.x + over;
        let places = self.text.char_indices().map(|(i, _)| i).chain([self.text.len()]);
        let to = places.min_by(|a, b| (along(*a) - x).abs().total_cmp(&(along(*b) - x).abs())).unwrap_or(0);
        t.go_to(to, select);
        self.take_back(t);
    }

    /// Whether the caret stands behind all of it, with nothing chosen.
    pub fn at_end(&self) -> bool {
        self.behind.min(self.text.len()) == 0 && self.selection().is_empty()
    }

    /// A typed character, or Ctrl and a letter: Ctrl+C, X and V go to the
    /// clipboard and come from it (#393).
    pub fn on_char(&mut self, c: char, hwnd: HWND) {
        let put = |t: &str| watch::write(hwnd, Payload::Text(t), false).inspect_err(|e| log::debug(&format!("copying from a field failed: {e}"))).is_ok();
        self.with_clipboard(c, || watch::read_text(hwnd), put);
    }

    fn with_clipboard(&mut self, c: char, get: impl FnOnce() -> Option<String>, put: impl FnOnce(&str) -> bool) {
        match c {
            CTRL_V => {
                if let Some(t) = get() {
                    self.paste(&t);
                    if self.secret {
                        wipe_text(t);
                    }
                }
            }
            CTRL_C | CTRL_X if self.secret => {}
            // Only what is chosen, and never gone without being copied.
            CTRL_C | CTRL_X => {
                let mut t = self.lend();
                if !t.selected().is_empty() && put(t.selected()) && c == CTRL_X {
                    t.backspace(false);
                    self.take_back(t);
                }
            }
            c => self.type_char(c),
        }
    }

    /// What the right-click menu has to know.
    pub fn clicked(&self) -> Clicked {
        Clicked { selected: !self.selection().is_empty() && !self.secret, any: !self.text.is_empty() }
    }

    fn type_char(&mut self, c: char) {
        let mut t = self.lend();
        match c {
            CTRL_A => t.select_all(),
            '\u{8}' => t.backspace(false),
            CTRL_BACKSPACE => t.backspace(true),
            '\u{1b}' => {
                t.select_all();
                t.backspace(false);
            }
            c if c.is_control() || self.room(&t) == 0 => return,
            c => t.type_char(c),
        }
        self.take_back(t);
    }

    /// Characters that still fit, in place of what is chosen (#39).
    fn room(&self, t: &Text) -> usize {
        self.most.saturating_sub(self.text.chars().count() - t.selected().chars().count())
    }

    /// Adds `text` at the caret, or in place of what is chosen, as one line:
    /// a line break in it never counts as Enter. False when nothing changed.
    pub fn paste(&mut self, text: &str) -> bool {
        let mut t = self.lend();
        let line: String = text.trim().chars().map(|c| if c.is_control() { ' ' } else { c }).take(self.room(&t)).collect();
        if line.is_empty() {
            return false;
        }
        t.insert(&line);
        self.take_back(t);
        if self.secret {
            wipe_text(line);
        }
        true
    }

    /// Whether all of the text is chosen.
    pub fn all_selected(&self) -> bool {
        !self.text.is_empty() && self.selection() == (0..self.text.len())
    }

    /// The text (or `hint` while empty and unused) in `r`, with a caret.
    pub fn draw(&self, p: &mut Painter, r: RectF, hint: &str, size: f32) {
        if self.secret { p.untold(|p| self.draw_in(p, r, hint, size)) } else { self.draw_in(p, r, hint, size) }
    }

    fn draw_in(&self, p: &mut Painter, r: RectF, hint: &str, size: f32) {
        let hinting = self.text.is_empty() && !self.active();
        let dots: String;
        let (text, color, size) = if hinting {
            (hint, p.theme.faint(), size)
        } else if self.secret && !self.shown {
            dots = self.text.chars().map(|_| DOT).collect();
            (dots.as_str(), p.theme.text, size * 0.8)
        } else {
            (self.text.as_str(), p.theme.text, size)
        };
        let st = TextStyle { size, color, ..TextStyle::default() };
        let tw = p.text_width(text, &st).ceil();
        // Mirrored, words that read left to right stand against the box's right
        // end, which is where they are typed.
        let ltr_in_rtl = p.mirrored().is_some() && !crate::ui::painter::right_to_left(text);
        // How far a place in the text is from where its line begins on the box;
        // behind dots it is one of theirs.
        let dotted = self.secret && !self.shown;
        let along = |p: &Painter, at: usize| {
            let at = if dotted { self.text[..at].chars().count() * DOT.len_utf8() } else { at };
            if ltr_in_rtl { p.text_width(&text[at..], &st) } else if at == text.len() { tw } else { p.text_width(&text[..at], &st) }
        };
        let chosen = self.selection();
        let caret = if self.behind <= self.began { chosen.end } else { chosen.start };
        let at = if self.active() && !hinting { along(p, caret) } else { 0.0 };
        // Too long while typing: the part shows where the typing is.
        let over = if self.active() { (at + 3.0 - r.w).max(0.0) } else { 0.0 };
        let caret_h = if size > LARGE_TEXT { size * 1.2 } else { CARET_H };
        if self.active() && !chosen.is_empty() {
            // Marked behind, as Windows' fields do.
            let (from, to) = (along(p, chosen.start), along(p, chosen.end));
            let left = (r.x + from.min(to) - over - 2.0).max(r.x - 2.0);
            let right = (r.x + from.max(to) - over + 2.0).min(r.x + r.w);
            let mark = RectF { x: left, y: r.y + (r.h - caret_h - 4.0) / 2.0, w: (right - left).max(0.0), h: caret_h + 4.0 };
            p.round_rect(mark, 4.0, p.theme.accent.alpha(0.35));
        }
        if self.active() && tw + 3.0 > r.w {
            p.push_clip(r);
            p.text(text, RectF { x: r.x - over, w: tw + 2.0, ..r }, &st);
            p.pop_clip();
        } else {
            p.text(text, r, &st);
        }
        if self.active() {
            // The caret, centred in the box (a typed "|" sits low).
            let x = if ltr_in_rtl { r.x + at - over - 1.0 } else { caret_x(r.x, r.w, at - over) };
            let caret = RectF { x, y: r.y + (r.h - caret_h) / 2.0, w: if size > LARGE_TEXT { 2.0 } else { 1.6 }, h: caret_h };
            p.text_cursor(caret);
        }
    }
}

/// Where the caret goes: just after the typed text, never past the field's end.
fn caret_x(field_x: f32, field_w: f32, text_w: f32) -> f32 {
    field_x + text_w.min(field_w - 2.0) + 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caret_sits_after_the_text_and_never_past_the_field() {
        assert_eq!(caret_x(100.0, 80.0, 0.0), 101.0);
        assert_eq!(caret_x(100.0, 80.0, 30.0), 131.0);
        assert_eq!(caret_x(100.0, 80.0, 500.0), 179.0);
    }

    #[test]
    fn a_click_puts_the_caret_between_the_nearest_letters() {
        let r = RectF { x: 100.0, y: 0.0, w: 60.0, h: 20.0 };
        let ten = |s: &str| s.chars().count() as f32 * 10.0;
        let mut f = Field::typed("đường");
        f.click(116.0, r, false, ten);
        f.type_char('x');
        assert_eq!(f.text, "đưxờng");
        f.click(0.0, r, false, ten);
        f.click(900.0, r, true, ten);
        assert!(f.all_selected());
        // Of a long line the part shows where the caret is.
        let mut f = Field::typed("0123456789");
        f.click(100.0, r, false, ten);
        f.type_char('x');
        assert_eq!(f.text, "0123x456789", "that is where the box begins: 43 are left out");
    }

    #[test]
    fn typing_edits_the_text() {
        let edited = |text: &str, c: char, most: usize| {
            let mut f = Field { text: text.into(), ..Field::with_room(most) };
            f.type_char(c);
            f.text
        };
        assert_eq!(edited("ab", 'c', MAX_TEXT), "abc");
        assert_eq!(edited("abc", '\u{8}', MAX_TEXT), "ab");
        assert_eq!(edited("", '\u{8}', MAX_TEXT), "");
        assert_eq!(edited("abc", '\u{1b}', MAX_TEXT), "");
        assert_eq!(edited("ab", '\r', MAX_TEXT), "ab");
        assert_eq!(edited("ab", 'é', MAX_TEXT), "abé");
        let long = "x".repeat(MAX_TEXT);
        assert_eq!(edited(&long, 'y', MAX_TEXT), long);
    }

    #[test]
    fn what_is_pasted_is_one_line_at_the_end_or_in_place_of_the_chosen() {
        let mut f = Field::typed("a ");
        assert!(f.paste(" b\r\nc\r\n"));
        assert_eq!(f.text, "a b  c");
        f.type_char(CTRL_A);
        assert!(f.paste("new") && !f.all_selected());
        assert_eq!(f.text, "new");
        assert!(!f.paste("\r\n"), "nothing to add");
    }

    #[test]
    fn a_field_takes_no_more_than_it_has_room_for() {
        let mut f = Field::with_room(100);
        assert!(f.paste(&"x".repeat(500)));
        f.type_char('y');
        assert_eq!(f.text, "x".repeat(100));
        assert!(!f.paste("z"));
        let mut usual = Field::default();
        usual.paste(&"x".repeat(500));
        assert_eq!(usual.text.len(), MAX_TEXT);
    }

    #[test]
    fn ctrl_a_selects_everything_and_the_next_key_replaces_it() {
        let mut f = Field::typed("chrome");
        f.type_char(CTRL_A);
        assert!(f.all_selected() && f.text == "chrome");
        f.type_char('x');
        assert!(!f.all_selected());
        assert_eq!(f.text, "x");
        f.type_char(CTRL_A);
        f.type_char('\u{8}');
        assert_eq!(f.text, "", "Backspace clears what is selected");
        // Nothing to select in an empty field.
        f.type_char(CTRL_A);
        assert!(!f.all_selected());
    }

    #[test]
    fn ctrl_c_x_and_v_copy_cut_and_paste() {
        // The clipboard: what is on it, and whether it can be written to.
        let press = |f: &mut Field, c, on: Option<&str>, works: bool| {
            let mut put = None;
            f.with_clipboard(c, || on.map(str::to_string), |t| {
                put = Some(t.to_string());
                works
            });
            put
        };
        let mut f = Field::typed("pay ");
        assert_eq!(press(&mut f, CTRL_V, Some("rent\r\n"), true), None);
        assert_eq!(f.text, "pay rent");
        press(&mut f, CTRL_V, None, true);
        assert_eq!(f.text, "pay rent", "no text to paste");
        // Nothing chosen: nothing to copy or cut.
        assert_eq!((press(&mut f, CTRL_C, None, true), press(&mut f, CTRL_X, None, true)), (None, None));
        press(&mut f, CTRL_A, None, true);
        assert_eq!(press(&mut f, CTRL_C, None, true).as_deref(), Some("pay rent"));
        assert!(f.all_selected() && f.clicked() == Clicked { selected: true, any: true }, "still chosen after copying");
        assert_eq!(press(&mut f, CTRL_X, None, false).as_deref(), Some("pay rent"));
        assert_eq!(f.text, "pay rent", "not copied, so not taken away");
        press(&mut f, CTRL_X, None, true);
        assert_eq!((f.text.as_str(), f.clicked()), ("", Clicked { selected: false, any: false }));
    }

    #[test]
    fn a_password_can_be_pasted_but_never_copied() {
        let mut f = Field { text: "hunter22".into(), ..Field::secret(MAX_TEXT) };
        f.type_char(CTRL_A);
        for c in [CTRL_C, CTRL_X] {
            f.with_clipboard(c, || None, |_| panic!("on the clipboard"));
        }
        assert_eq!((f.text.as_str(), f.clicked()), ("hunter22", Clicked { selected: false, any: true }));
        // Seeing it changes nothing about that.
        f.shown = true;
        f.with_clipboard(CTRL_C, || None, |_| panic!("on the clipboard"));
        f.with_clipboard(CTRL_V, || Some("other".into()), |_| true);
        assert_eq!((f.take().as_str(), f.text.as_str()), ("other", ""));
    }

    #[test]
    fn a_password_is_typed_and_taken_back_as_any_text() {
        let mut f = Field::secret(8);
        for c in "gehéim12".chars() {
            f.type_char(c);
        }
        f.type_char('x');
        assert_eq!(f.text, "gehéim12", "no more than it has room for");
        f.go(VK_LEFT, false, false);
        f.type_char('\u{8}');
        assert_eq!((f.text.as_str(), f.at_end()), ("gehéim2", false));
        f.type_char('\u{1b}');
        assert_eq!((f.text.as_str(), f.at_end()), ("", true));
    }

    #[test]
    fn the_caret_goes_through_the_text_and_typing_follows_it() {
        let mut f = Field::typed("google crome");
        assert!(f.at_end() && f.go(VK_LEFT, true, false));
        assert!(!f.at_end());
        f.go(VK_RIGHT, false, false);
        f.type_char('h');
        assert_eq!(f.text, "google chrome");
        f.go(VK_HOME, false, false);
        f.go(VK_DELETE, true, false);
        assert_eq!(f.text, " chrome");
        // With Shift it chooses, and what is typed takes the place of it.
        f.go(VK_END, false, true);
        assert!(f.all_selected());
        f.paste("été");
        f.go(VK_LEFT, false, true);
        f.go(VK_LEFT, false, true);
        assert!(f.clicked().selected && !f.all_selected());
        f.type_char('\u{8}');
        assert_eq!((f.text.as_str(), f.at_end()), ("é", true));
        assert!(!f.go(windows::Win32::UI::Input::KeyboardAndMouse::VK_UP, false, false), "not its key");
    }

    #[test]
    fn a_text_put_in_by_others_has_the_caret_behind_it() {
        let mut f = Field::typed("a long text");
        f.go(VK_HOME, false, false);
        f.text = "ü".into();
        f.type_char('x');
        assert_eq!(f.text, "xü", "never inside a letter");
        f.text.clear();
        f.type_char('y');
        assert_eq!((f.text.as_str(), f.at_end()), ("y", true));
    }

    #[test]
    fn ctrl_backspace_takes_the_last_word_away() {
        let after = |s: &str| {
            let mut f = Field::typed(s);
            f.type_char(CTRL_BACKSPACE);
            f.text
        };
        assert_eq!(after("open google chrome"), "open google ");
        assert_eq!(after("open google  "), "open ", "with the spaces after it");
        assert_eq!(after("chrome"), "");
        assert_eq!(after("été à Genève"), "été à ");
        assert_eq!(after(""), "");
        let mut f = Field::typed("two words");
        f.type_char(CTRL_A);
        f.type_char(CTRL_BACKSPACE);
        assert_eq!(f.text, "", "all of it when all is selected");
    }
}
