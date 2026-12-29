//! The menu of an item in the clipboard's list: what can be done with it.

use std::cell::Cell;

use windows::Win32::Foundation::HWND;

use crate::clipboard::panel::ClipAction;
use crate::clipboard::store::{ClipItem, ClipKind};
use crate::config::Theme;
use crate::events::EventSender;
use crate::i18n::{tr, trf};
use crate::ui::menu::{self, Line, Of};

thread_local! {
    /// The item its menu was opened for.
    static ASKED: Cell<Option<u64>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Paste,
    OnlyCopy,
    OpenLink,
    Open,
    DrawOn,
    Reveal,
    Pin,
    Unpin,
    Delete,
    /// Keep no more copies from the app it came from.
    SkipApp,
}

const ALL: [Choice; 10] = [
    Choice::Paste, Choice::OnlyCopy, Choice::OpenLink, Choice::Open, Choice::DrawOn, Choice::Reveal, Choice::Pin, Choice::Unpin, Choice::Delete, Choice::SkipApp,
];

/// The entries, top to bottom; `None` is a line between them.
pub fn entries(i: &ClipItem) -> Vec<Option<Choice>> {
    let mut out = vec![Some(Choice::Paste), Some(Choice::OnlyCopy), None];
    // What it says stays hidden, so there is nothing to open either.
    let more: &[Choice] = match i.kind {
        _ if i.private => &[],
        ClipKind::Link => &[Choice::OpenLink],
        ClipKind::Image => &[Choice::Open, Choice::DrawOn, Choice::Reveal],
        ClipKind::Files if i.picture_among_files().is_some() => &[Choice::Open, Choice::DrawOn, Choice::Reveal],
        ClipKind::Files => &[Choice::Open, Choice::Reveal],
        ClipKind::Text => &[],
    };
    out.extend(more.iter().copied().map(Some));
    if !more.is_empty() {
        out.push(None);
    }
    out.push(Some(if i.pinned { Choice::Unpin } else { Choice::Pin }));
    out.push(Some(Choice::Delete));
    if i.app.is_some() {
        out.extend([None, Some(Choice::SkipApp)]);
    }
    out
}

fn words(c: Choice, app: &str) -> String {
    match c {
        Choice::Paste => tr("Paste").into(),
        Choice::OnlyCopy => tr("Only copy").into(),
        Choice::OpenLink => tr("Open link").into(),
        Choice::Open => tr("Open").into(),
        Choice::DrawOn => tr("Draw on it").into(),
        Choice::Reveal => tr("Show in folder").into(),
        Choice::Pin => tr("Pin").into(),
        Choice::Unpin => tr("Unpin").into(),
        Choice::Delete => tr("Delete").into(),
        Choice::SkipApp => trf("Keep nothing from {}", &[&app]),
    }
}

fn glyph(c: Choice) -> char {
    match c {
        Choice::Paste => '\u{E77F}',
        Choice::OnlyCopy => '\u{E8C8}',
        Choice::OpenLink => '\u{E774}',
        Choice::Open => '\u{E8A7}',
        Choice::DrawOn => '\u{E70F}',
        Choice::Reveal => '\u{E838}',
        Choice::Pin => '\u{E718}',
        Choice::Unpin => '\u{E77A}',
        Choice::Delete => '\u{E74D}',
        Choice::SkipApp => '\u{ED1A}',
    }
}

/// Shows the menu at the cursor, or at `at` (screen px) for the keyboard. What is
/// chosen comes as `Picked` (`answer`).
pub fn show(hwnd: HWND, i: &ClipItem, theme: &Theme, tx: &EventSender, at: Option<(i32, i32)>) {
    ASKED.set(Some(i.id));
    let app = i.app.as_deref().unwrap_or_default();
    let line = |c: Choice| {
        let l = Line::new(c as u32 + 1, glyph(c), words(c, app));
        if c == Choice::Delete { l.bad() } else { l }
    };
    menu::show(hwnd, Of::Clip, entries(i).into_iter().map(|e| e.map(line)).collect(), at, theme, tx);
}

/// What was chosen, and for which item.
pub fn answer(id: u32) -> Option<ClipAction> {
    let item = ASKED.take()?;
    let c = ALL.into_iter().find(|c| *c as u32 + 1 == id)?;
    Some(match c {
        Choice::Paste => ClipAction::Copy(item),
        Choice::OnlyCopy => ClipAction::CopyOnly(item),
        Choice::OpenLink => ClipAction::OpenLink(item),
        Choice::Open => ClipAction::Open(item),
        Choice::DrawOn => ClipAction::Edit(item),
        Choice::Reveal => ClipAction::Reveal(item),
        Choice::Pin => ClipAction::Pin(item, true),
        Choice::Unpin => ClipAction::Pin(item, false),
        Choice::Delete => ClipAction::Delete(item),
        Choice::SkipApp => ClipAction::SkipApp(item),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_item_has_what_makes_sense_for_it() {
        let of = |i: ClipItem| entries(&i).into_iter().flatten().collect::<Vec<_>>();
        let has = |i: ClipItem, c| of(i).contains(&c);
        let kind = |kind| ClipItem { kind, ..ClipItem::default() };
        for k in [ClipKind::Text, ClipKind::Link, ClipKind::Image, ClipKind::Files] {
            assert!(has(kind(k), Choice::Paste) && has(kind(k), Choice::OnlyCopy) && has(kind(k), Choice::Delete), "{k:?}");
            assert_eq!(has(kind(k), Choice::OpenLink), k == ClipKind::Link, "{k:?}");
            assert_eq!(has(kind(k), Choice::Reveal), matches!(k, ClipKind::Image | ClipKind::Files), "{k:?}");
        }
        let files = |f: &str| ClipItem { files: vec![f.into()], ..kind(ClipKind::Files) };
        assert!(has(files("a.png"), Choice::DrawOn) && !has(files("a.pdf"), Choice::DrawOn));
        assert!(has(ClipItem { pinned: true, ..kind(ClipKind::Text) }, Choice::Unpin));
        assert!(has(ClipItem { app: Some("chat.exe".into()), ..kind(ClipKind::Text) }, Choice::SkipApp) && !has(kind(ClipKind::Text), Choice::SkipApp));
        // Nothing gives away what a private one says.
        assert!(!has(ClipItem { private: true, ..kind(ClipKind::Link) }, Choice::OpenLink));
    }

    #[test]
    fn no_line_stands_at_an_end_or_beside_another() {
        for kind in [ClipKind::Text, ClipKind::Link, ClipKind::Image, ClipKind::Files] {
            for app in [None, Some("a.exe".to_string())] {
                let e = entries(&ClipItem { kind, app, ..ClipItem::default() });
                assert!(e.first().is_some_and(Option::is_some) && e.last().is_some_and(Option::is_some));
                assert!(!e.windows(2).any(|w| w[0].is_none() && w[1].is_none()), "{kind:?}");
            }
        }
        assert!(ALL.iter().enumerate().all(|(i, c)| *c as usize == i), "each number is its own");
        ASKED.set(Some(7));
        assert_eq!(answer(Choice::Delete as u32 + 1), Some(ClipAction::Delete(7)));
        assert_eq!(answer(Choice::Delete as u32 + 1), None, "it was answered");
    }
}
