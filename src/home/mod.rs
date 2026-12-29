//! Home: the first tab, and what grows out of the dock's clock. A greeting, the
//! music, the timer, what was copied last, to-dos, notifications and the day, on
//! one page. It has no data of its own: each part belongs to another tab
//! (`panels::HomePart::owner`), which draws it (`Panel::draw_home`) and does what
//! is clicked there (`owner`). The App lends it those tabs (`app/home.rs`).
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::Cell;

use crate::config::HomeCfg;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{HomePart, Panel, PanelId};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;

pub mod hello;
pub mod panel;
#[cfg(test)]
pub mod shots;

/// What can be clicked that no part of it owns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeAction {
    /// This list, of those that share a place.
    List(HomePart),
    Settings,
}


/// Between two parts, and between the head and the first (DIP).
const GAP: f32 = 10.0;
const HEAD: f32 = 50.0;
const HEAD_GAP: f32 = 12.0;
/// The picker over the lists, and a list: as it should be, where there is little
/// room, and at the very least.
const PICKER: f32 = 36.0;
const LIST: f32 = 186.0;
const LIST_LOW: f32 = 92.0;
const LIST_LEAST: f32 = 62.0;
const GEAR: f32 = 34.0;
const GLYPH_SETTINGS: char = '\u{E713}';

thread_local! {
    /// The list that shows, wherever Home does. It stays the one chosen last.
    static CHOSEN: Cell<HomePart> = const { Cell::new(HomePart::Stash) };
}

/// Which parts are switched on, from the top down.
pub fn shown(cfg: &HomeCfg) -> Vec<HomePart> {
    let on = |p: &HomePart| match p {
        HomePart::Music => cfg.music,
        HomePart::Timer => cfg.timer,
        HomePart::Stash => cfg.stash,
        HomePart::Todo => cfg.todo,
        HomePart::Notifications => cfg.notifications,
        HomePart::Calendar => cfg.calendar,
    };
    HomePart::ALL.into_iter().filter(on).collect()
}

fn is_list(p: HomePart) -> bool {
    matches!(p, HomePart::Stash | HomePart::Todo | HomePart::Notifications)
}

/// The list that shows, of those there are: the chosen one, which may have been
/// switched off since.
pub fn list(shown: &[HomePart]) -> Option<HomePart> {
    let mut all = shown.iter().copied().filter(|p| is_list(*p));
    let chosen = CHOSEN.get();
    if shown.contains(&chosen) { Some(chosen) } else { all.next() }
}

pub fn choose(p: HomePart) {
    if is_list(p) {
        CHOSEN.set(p);
    }
}

/// How high each part is; 0: it isn't there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Heights {
    music: f32,
    timer: f32,
    /// With the picker over it.
    list: f32,
    day: f32,
}

impl Heights {
    fn all(self) -> f32 {
        let parts = [self.music, self.timer, self.list, self.day];
        let n = parts.iter().filter(|h| **h > 0.0).count();
        HEAD + parts.iter().sum::<f32>() + if n > 0 { HEAD_GAP + GAP * (n - 1) as f32 } else { 0.0 }
    }

    /// Less of it for a screen too low for all: a shorter list first, then fewer
    /// entries of the day (down to `day`), an even shorter list, none, and last
    /// the music goes, which the island has a tab for.
    fn fit(self, day: f32, room: f32) -> Heights {
        let mut h = self;
        let over = |h: &Heights| (h.all() - room).max(0.0);
        let list = |h: &mut Heights, least: f32| {
            if h.list > 0.0 {
                h.list = (h.list - over(h)).max(PICKER + GAP + least).min(h.list);
            }
        };
        list(&mut h, LIST_LOW);
        while over(&h) > 0.0 && h.day - ENTRY >= day - 0.5 {
            h.day -= ENTRY;
        }
        list(&mut h, LIST_LEAST);
        if over(&h) > 0.0 {
            h.list = 0.0;
        }
        if over(&h) > 0.0 {
            h.music = 0.0;
        }
        h
    }
}

/// How high an entry of the day is: it goes as a whole.
const ENTRY: f32 = 40.0;

fn heights(shown: &[HomePart], panels: &[Box<dyn Panel>], width: f32, room: f32) -> Heights {
    let of = |part: HomePart, f: &dyn Fn(&dyn Panel) -> f32| {
        let there = shown.contains(&part).then(|| panels.iter().find(|p| p.id() == part.owner())).flatten();
        there.map_or(0.0, |p| f(p.as_ref()))
    };
    let full = |part: HomePart| of(part, &|p| p.home_height(part, width));
    let all = Heights {
        music: full(HomePart::Music),
        timer: full(HomePart::Timer),
        list: if list(shown).is_some() { PICKER + GAP + LIST } else { 0.0 },
        day: full(HomePart::Calendar),
    };
    all.fit(of(HomePart::Calendar, &|p| p.home_least(HomePart::Calendar, width)), room)
}

/// How large the page is with these parts, in at most this `room` (DIP). What is
/// around it is up to whoever shows it. `panels`: the tabs that own the parts.
pub fn size(shown: &[HomePart], panels: &[Box<dyn Panel>], room: (f32, f32)) -> (f32, f32) {
    (room.0, heights(shown, panels, room.0, room.1).all().min(room.1))
}

/// Draws it: for the tab, and for the panel of the dock (which leaves the music
/// out). `panels`: the tabs that own the parts.
pub fn draw(p: &mut Painter, area: RectF, panels: &mut [Box<dyn Panel>], shown: &[HomePart], hits: &mut Vec<HitRegion>) {
    let h = heights(shown, panels, area.w, area.h);
    draw_head(p, RectF { h: HEAD, ..area }, hits);
    let mut y = area.y + HEAD + HEAD_GAP;
    let mut part = |p: &mut Painter, part: HomePart, h: f32, panels: &mut [Box<dyn Panel>], hits: &mut Vec<HitRegion>| {
        if h <= 0.0 {
            return;
        }
        let mut r = RectF { y, h, ..area };
        if is_list(part) {
            draw_picker(p, RectF { h: PICKER, ..r }, panels, shown, part, hits);
            r = RectF { y: r.y + PICKER + GAP, h: h - PICKER - GAP, ..r };
        }
        if let Some(owner) = panels.iter_mut().find(|p| p.id() == part.owner()) {
            owner.draw_home(p, r, part, hits);
        }
        y += h + GAP;
    };
    part(p, HomePart::Music, h.music, panels, hits);
    part(p, HomePart::Timer, h.timer, panels, hits);
    if let Some(on) = list(shown) {
        part(p, on, h.list, panels, hits);
    }
    part(p, HomePart::Calendar, h.day, panels, hits);
}

fn draw_head(p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
    let (ink, dim) = (p.theme.text, p.theme.dim());
    let gear = RectF { x: r.x + r.w - GEAR - 1.0, y: r.y + (r.h - GEAR) / 2.0, w: GEAR, h: GEAR };
    parts::icon_button(p, gear, GLYPH_SETTINGS);
    p.call(gear, tr("Settings"), None);
    hits.push(HitRegion { rect: gear, action: Action::Home(HomeAction::Settings), drag: false });
    let time = crate::taskbar::clock::clock_text().0;
    let st = TextStyle { size: 30.0, weight: 600, color: ink, align: Align::Right, ..TextStyle::default() };
    let w = p.text_width(&time, &st).ceil() + 4.0;
    let clock = RectF { x: gear.x - 4.0 - w, w, ..r };
    p.text(&time, clock, &st);
    let words = RectF { w: (clock.x - 10.0 - r.x).max(0.0), ..r };
    p.text(&hello::greeting(), RectF { y: r.y + 2.0, h: 26.0, ..words }, &TextStyle { size: 19.0, weight: 600, color: ink, ..TextStyle::default() });
    p.text(&hello::today(), RectF { y: r.y + 28.0, h: 18.0, ..words }, &TextStyle { size: 12.5, color: dim, ..TextStyle::default() });
}

fn draw_picker(p: &mut Painter, r: RectF, panels: &[Box<dyn Panel>], shown: &[HomePart], on: HomePart, hits: &mut Vec<HitRegion>) {
    let all: Vec<HomePart> = shown.iter().copied().filter(|p| is_list(*p)).collect();
    let names: Vec<String> = all
        .iter()
        .map(|part| {
            let name = if *part == HomePart::Stash { tr("Stash") } else { tr(part.owner().title()) };
            match panels.iter().find(|p| p.id() == part.owner()).map_or(0, |p| p.home_count()) {
                0 => name.to_string(),
                n => format!("{name}  {n}"),
            }
        })
        .collect();
    let items: Vec<(&str, bool)> = names.iter().zip(&all).map(|(n, p)| (n.as_str(), *p == on)).collect();
    for ((cell, part), (name, chosen)) in parts::segments(p, r, &items).into_iter().zip(&all).zip(&items) {
        p.call(cell, name, Some(*chosen));
        hits.push(HitRegion { rect: cell, action: Action::Home(HomeAction::List(*part)), drag: false });
    }
}

/// What stands in the place of a list with nothing in it: a sign and a kind word,
/// or only that where there is no room for more.
pub fn empty(p: &mut Painter, r: RectF, glyph: char, title: &str, sub: &str) {
    if r.h >= 84.0 {
        return parts::empty(p, r, glyph, title, sub);
    }
    let dim = p.theme.dim();
    p.text(title, r, &TextStyle { size: 13.0, weight: 600, color: dim, align: Align::Center, ..TextStyle::default() });
}

/// The tab that does what is clicked, dragged or typed, on whatever page it
/// stands: `None` for what is the island's own.
pub fn owner(a: &Action) -> Option<PanelId> {
    Some(match a {
        Action::Music(_) | Action::SeekPreview(_) | Action::Listen(_) | Action::OpenPlayer | Action::TogglePinLyrics | Action::VolumeBar | Action::SetVolume(_) | Action::ToggleMute => PanelId::Music,
        Action::Task(_) => PanelId::TaskMgr,
        Action::Clip(_) => PanelId::Clipboard,
        Action::Notif(_) => PanelId::Notifications,
        Action::Ctl(_) => PanelId::Controls,
        Action::Cal(_) => PanelId::Calendar,
        Action::Todo(_) => PanelId::Todo,
        Action::Note(_) => PanelId::Notes,
        Action::Widget(_) => PanelId::Widgets,
        Action::Wall(_) => PanelId::Wallpapers,
        Action::Search(_) => PanelId::Search,
        Action::Tool(_) => PanelId::Tools,
        Action::Shelf(_) => PanelId::Shelf,
        Action::Time(_) => PanelId::ScreenTime,
        Action::Ai(_) | Action::Limits(_) => PanelId::Ai,
        Action::Home(_) => PanelId::Home,
        Action::SelectTab(_) | Action::Update | Action::Start(_) | Action::Shot(_) | Action::Popup(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Heights = Heights { music: 116.0, timer: 52.0, list: PICKER + GAP + LIST, day: 312.0 };

    #[test]
    fn only_the_parts_that_are_on_are_shown_and_in_their_order() {
        assert_eq!(shown(&HomeCfg::default()), HomePart::ALL);
        let c = HomeCfg { music: false, todo: false, ..HomeCfg::default() };
        assert_eq!(shown(&c), [HomePart::Timer, HomePart::Stash, HomePart::Notifications, HomePart::Calendar]);
    }

    #[test]
    fn the_chosen_list_shows_or_the_first_one_that_is_on() {
        choose(HomePart::Todo);
        assert_eq!(list(&HomePart::ALL), Some(HomePart::Todo));
        assert_eq!(list(&[HomePart::Music, HomePart::Stash, HomePart::Notifications]), Some(HomePart::Stash));
        assert_eq!(list(&[HomePart::Music, HomePart::Calendar]), None);
        choose(HomePart::Calendar);
        assert_eq!(list(&HomePart::ALL), Some(HomePart::Todo), "that is no list");
        choose(HomePart::Stash);
    }

    #[test]
    fn all_of_it_is_as_high_as_in_smooth_and_what_is_off_leaves_no_gap() {
        assert_eq!(ALL.all(), 50.0 + 12.0 + 116.0 + 10.0 + 52.0 + 10.0 + 232.0 + 10.0 + 312.0);
        assert_eq!(Heights { music: 0.0, ..ALL }.all(), ALL.all() - 126.0);
        assert_eq!(Heights::default().all(), HEAD);
    }

    #[test]
    fn on_a_low_screen_the_list_gets_shorter_first_then_the_day_then_more_goes() {
        let day = 232.0;
        let fit = |room: f32| ALL.fit(day, room);
        assert_eq!(fit(ALL.all()), ALL);
        let a = fit(ALL.all() - 30.0);
        assert_eq!((a.list, a.day), (ALL.list - 30.0, ALL.day), "no more than it has to");
        let b = fit(ALL.all() - 94.0 - 50.0);
        assert_eq!((b.list, b.day), (PICKER + GAP + LIST_LOW, ALL.day - 2.0 * ENTRY));
        let c = fit(ALL.all() - 94.0 - 80.0 - 30.0);
        assert_eq!((c.list, c.day, c.music), (PICKER + GAP + LIST_LEAST, day, 116.0));
        let d = fit(ALL.all() - 94.0 - 80.0 - 90.0);
        assert_eq!((d.list, d.music), (0.0, 116.0));
        for room in [300.0, 500.0, 640.0, 700.0, 780.0] {
            assert!(fit(room).all() <= room.max(HEAD + HEAD_GAP + 52.0 + GAP + day), "{room}");
        }
    }

    #[test]
    fn a_click_goes_to_the_tab_that_has_the_data() {
        assert_eq!(owner(&Action::Music(crate::music::MusicAction::Next)), Some(PanelId::Music));
        assert_eq!(owner(&Action::SetVolume(0.4)), Some(PanelId::Music));
        assert_eq!(owner(&Action::Home(HomeAction::Settings)), Some(PanelId::Home));
        assert_eq!(owner(&Action::SelectTab(PanelId::Todo)), None);
    }

    /// Home on the island, with and without music, with each list, short on room,
    /// and as the dock's panel; `NP_THEME`, `NP_GLASS`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_home() {
        shots::words();
        let look = |name: &str, on: HomePart, music: bool, width: f32, room: f32| {
            let mut panels = panel::sample(music);
            let parts: Vec<HomePart> = HomePart::ALL.into_iter().filter(|p| music || *p != HomePart::Music).collect();
            choose(on);
            let inner = if width > 500.0 { width - 32.0 } else { width - 36.0 };
            let (_, h) = size(&parts, &panels, (inner, room));
            if width > 500.0 {
                shots::tab(name, PanelId::Home, (width, h + 62.0), |p, area, hits| {
                    panel::dress(p, &mut panels);
                    draw(p, area, &mut panels, &parts, hits);
                });
            } else {
                shots::take(name, (width + 40.0, h + 36.0 + 40.0), |p| {
                    shots::glass(p, RectF { x: 20.0, y: 20.0, w: width, h: h + 36.0 }, 28.0);
                    panel::dress(p, &mut panels);
                    draw(p, RectF { x: 38.0, y: 38.0, w: inner, h }, &mut panels, &parts, &mut Vec::new());
                });
            }
        };
        look("home", HomePart::Stash, true, 560.0, 900.0);
        look("home-quiet", HomePart::Todo, false, 560.0, 900.0);
        look("home-low", HomePart::Notifications, true, 560.0, 640.0);
        look("home-dock", HomePart::Notifications, false, 456.0, 900.0);
        choose(HomePart::Stash);
    }
}
