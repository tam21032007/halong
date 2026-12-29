//! The rows of Settings about the program itself: its folder, a backup, its
//! version and what is new in it.

use super::view::Hit;
use super::widgets::{self, INSET};
use crate::backup;
use crate::config;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::ui::painter::{Painter, TextStyle};
use crate::update::Status;

/// Between two buttons, and from one line of them to the next.
const GAP: f32 = 8.0;
const LINE: f32 = widgets::BUTTON_H + GAP;
/// Where the buttons begin below a name and a line about it.
const BUTTONS: f32 = 58.0;
const BOTTOM: f32 = 16.0;

fn buttons(p: &mut Painter, r: RectF, y: f32, all: Vec<(&str, Hit)>, hits: &mut Vec<(RectF, Hit)>) {
    let mut x = r.x + INSET;
    for (label, hit) in all {
        let b = widgets::button(p, x, y, label);
        x += b.w + GAP;
        hits.push((b, hit));
    }
}

fn line(p: &mut Painter, r: RectF, y: f32, words: &str) {
    p.text(words, RectF { x: r.x + INSET, y, w: r.w - 2.0 * INSET, h: 18.0 }, &widgets::said(p));
}

pub const DATA_H: f32 = BUTTONS + 26.0 + widgets::BUTTON_H + 26.0 + BOTTOM - 4.0;

pub fn draw_data(p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let mono = TextStyle { mono: true, ..widgets::said(p) };
    p.text(&config::data_dir().to_string_lossy(), RectF { x: r.x + INSET, y: r.y + BUTTONS - 2.0, w: r.w - 2.0 * INSET, h: 18.0 }, &mono);
    buttons(p, r, r.y + BUTTONS + 24.0, vec![(tr("Open data folder"), Hit::OpenData), (tr("Open config file"), Hit::OpenConfig)], hits);
    let ident = if crate::notifications::listener::reads() { tr("Notifications: set up") } else { tr("Notifications: not set up yet: see the Notifications tab") };
    p.text(ident, RectF { x: r.x + INSET, y: r.y + DATA_H - BOTTOM - 16.0, w: r.w - 2.0 * INSET, h: 18.0 }, &widgets::hint(p));
}

fn backup_words(s: &backup::State) -> Option<&'static str> {
    use backup::State;
    match s {
        State::Idle | State::Choosing => None,
        State::Saved => Some(tr("Saved. Anyone who has the file can read the notes in it.")),
        State::Ready => Some(tr("This replaces your settings, notes, tasks and reminders.")),
        State::Trouble(t) => Some(tr(t)),
    }
}

pub fn backup_h() -> f32 {
    BUTTONS + widgets::BUTTON_H + if backup_words(&backup::state()).is_some() { 28.0 } else { 0.0 } + BOTTOM
}

pub fn draw_backup(p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let s = backup::state();
    let all = match s {
        backup::State::Ready => vec![(tr("Restore and restart"), Hit::Restore), (tr("Cancel"), Hit::ForgetBackup)],
        _ => vec![(tr("Export"), Hit::Export), (tr("Restore"), Hit::ChooseBackup)],
    };
    buttons(p, r, r.y + BUTTONS, all, hits);
    if let Some(words) = backup_words(&s) {
        line(p, r, r.y + BUTTONS + widgets::BUTTON_H + 8.0, words);
    }
}

/// Where things stand (if there is anything to say), and what the button is for.
fn update_words(s: &Status) -> (Option<String>, &'static str, Hit) {
    let check = |words: &str| ((!words.is_empty()).then(|| words.to_string()), tr("Check for updates"), Hit::CheckUpdate);
    match s {
        Status::Unknown if crate::store::STORE => check(tr("Updates come from the Microsoft Store")),
        Status::Unknown => check(""),
        Status::Looking => check(tr("Looking…")),
        Status::Latest => check(tr("This is the newest")),
        Status::Trouble => check(tr("GitHub couldn't be asked")),
        Status::Ready(o) => (Some(trf("{} is ready", &[&o.version])), tr("Install and restart"), Hit::InstallUpdate),
    }
}

/// The buttons under the version. Looking for updates is left out of a build
/// that has nowhere to look.
fn update_buttons(status: &Status) -> Vec<(&'static str, Hit)> {
    let (_, label, hit) = update_words(status);
    let looks = crate::update::on() || crate::store::STORE;
    looks.then_some((label, hit)).into_iter().chain([(tr("What's new"), Hit::WhatsNew)]).collect()
}

/// Whose work this is (LICENSE, LICENSES/ and NOTICE.md have the rest).
const COPYRIGHT: &str = "© 2026 Rover1218 (PixelPerch), Smooth contributors (Smooth)";

fn legal() -> String {
    format!("{COPYRIGHT}\n{}", tr("Free software under the GPL 3.0 licence. An independent project, not connected with Microsoft."))
}

const VERSION: f32 = 38.0;

pub fn updates_h(p: &Painter, w: f32) -> f32 {
    VERSION + 26.0 + LINE + widgets::lines_h(p, &legal(), w - 2.0 * INSET, &widgets::hint(p)) + BOTTOM
}

pub fn draw_updates(p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
    let status = crate::update::status();
    let version = format!("{} · {}", crate::NAME, trf("Version {}", &[&env!("CARGO_PKG_VERSION")]));
    let words = match update_words(&status).0 {
        Some(w) => format!("{version} · {w}"),
        None => version,
    };
    line(p, r, r.y + VERSION - 4.0, &words);
    buttons(p, r, r.y + VERSION + 22.0, update_buttons(&status), hits);
    // The licence asks for its notice in the program too.
    let st = widgets::hint(p);
    widgets::lines(p, &legal(), r.x + INSET, r.y + VERSION + 26.0 + LINE, r.w - 2.0 * INSET, &st);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_with_nowhere_to_look_offers_no_look_for_updates() {
        let labels: Vec<&str> = update_buttons(&Status::Unknown).iter().map(|(l, _)| *l).collect();
        let looks = crate::update::on() || crate::store::STORE;
        assert_eq!(labels.contains(&"Check for updates"), looks);
        assert!(labels.contains(&"What's new"));
    }
}
