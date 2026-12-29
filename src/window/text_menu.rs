//! The right-click menu of a place for text: Cut, Copy, Paste, Select all.

use windows::Win32::Foundation::HWND;

use crate::config::Theme;
use crate::events::EventSender;
use crate::i18n::tr;
use crate::ui::menu::{self, Line, Lines, Of};
use crate::ui::textbox::{CTRL_A, CTRL_C, CTRL_V, CTRL_X, Clicked};

/// The entries, top to bottom: what the keys would type, the words, and
/// whether it can be chosen now. `None` is a line between them.
fn entries(on: Clicked, can_paste: bool) -> [Option<(char, &'static str, bool)>; 5] {
    [
        Some((CTRL_X, tr("Cut"), on.selected)),
        Some((CTRL_C, tr("Copy"), on.selected)),
        Some((CTRL_V, tr("Paste"), can_paste)),
        None,
        Some((CTRL_A, tr("Select all"), on.any)),
    ]
}

fn glyph_of(c: char) -> Option<char> {
    Some(match c {
        CTRL_X => '\u{E8C6}',
        CTRL_C => '\u{E8C8}',
        CTRL_V => '\u{E77F}',
        CTRL_A => '\u{E8B3}',
        _ => return None,
    })
}

/// Its lines. What is chosen comes as `Picked`, whose number is what its keys would
/// type (`typed`).
pub fn lines(on: Clicked, can_paste: bool) -> Lines {
    let line = |(c, words, can): (char, &'static str, bool)| Line::new(c as u32, glyph_of(c), words).only_if(can);
    entries(on, can_paste).into_iter().map(|e| e.map(line)).collect()
}

/// Shows the menu at the cursor.
pub fn show(hwnd: HWND, on: Clicked, can_paste: bool, theme: &Theme, tx: &EventSender) {
    menu::show(hwnd, Of::Text, lines(on, can_paste), None, theme, tx);
}

/// What was chosen, as its keys would type it.
pub fn typed(id: u32) -> Option<char> {
    char::from_u32(id).filter(|c| [CTRL_X, CTRL_C, CTRL_V, CTRL_A].contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_can_be_done_now_can_be_chosen() {
        let can = |on, paste| entries(on, paste).into_iter().flatten().filter(|e| e.2).map(|e| e.0).collect::<Vec<_>>();
        assert_eq!(can(Clicked { selected: false, any: false }, false), []);
        assert_eq!(can(Clicked { selected: false, any: true }, true), [CTRL_V, CTRL_A]);
        assert_eq!(can(Clicked { selected: true, any: true }, false), [CTRL_X, CTRL_C, CTRL_A]);
        for (c, ..) in entries(Clicked { selected: true, any: true }, true).into_iter().flatten() {
            assert!(typed(c as u32) == Some(c) && glyph_of(c).is_some());
        }
        assert_eq!((typed(0), typed(65)), (None, None));
    }
}
