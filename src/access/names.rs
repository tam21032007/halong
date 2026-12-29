//! Makes the list for screen readers out of a drawing: what can be clicked
//! takes the words that stand on it, signs without words have theirs here, and
//! what is left over is text.

use super::{Act, Node, Role};
use crate::calendar::panel::CalAction;
use crate::clipboard::panel::ClipAction;
use crate::controls::panel::{CtlAction, Slider};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::music::MusicAction;
use crate::notes::panel::NoteAction;
use crate::notifications::panel::NotifAction;
use crate::screentime::panel::TimeAction;
use crate::search::panel::SearchAction;
use crate::shelf::panel::ShelfAction;
use crate::taskmgr::panel::TaskAction;
use crate::todo::panel::TodoAction;
use crate::tools::panel::ToolAction;
use crate::tools::waiting::ShotAction;
use crate::ui::hit::{Action, HitRegion, is_typing_box};
use crate::ui::painter::Said;
use crate::wallpaper::panel::WallAction;
use crate::wallpaper::sources::Section;
use crate::widgets::panel::WidgetAction;

/// Something that can be clicked, in the drawing's own coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub rect: RectF,
    pub role: Role,
    /// What it is called; the words on it when this is `None`.
    pub name: Option<String>,
    /// The name says what it does, not to what: the row it stands in does.
    pub of_row: bool,
}

/// More things than anybody goes through one by one.
const MOST: usize = 400;

/// A sign's name, and whether it needs its row's to make sense. `None`: its
/// words stand on it.
fn name_of(a: &Action) -> Option<(&'static str, bool)> {
    let alone = |s| Some((s, false));
    let of_row = |s| Some((s, true));
    match a {
        Action::SelectTab(id) => alone(tr(id.title())),
        Action::Music(MusicAction::PlayPause) => alone(tr("Play or pause")),
        Action::Music(MusicAction::Next) => alone(tr("Next")),
        Action::Music(MusicAction::Prev) => alone(tr("Previous")),
        Action::Music(MusicAction::Seek(_)) => alone(tr("Position in the song")),
        Action::Music(MusicAction::Switch) => alone(tr("Another player")),
        Action::OpenPlayer => alone(tr("Open the player")),
        Action::TogglePinLyrics => alone(tr("Pin lyrics")),
        Action::VolumeBar => alone(tr("Volume")),
        Action::ToggleMute => alone(tr("Mute")),
        Action::Clip(ClipAction::FocusSearch) | Action::Search(SearchAction::Focus) => alone(tr("Search")),
        Action::Clip(ClipAction::Pin(_, on)) => of_row(if *on { tr("Pin") } else { tr("Unpin") }),
        Action::Clip(ClipAction::Delete(_)) | Action::Shot(ShotAction::Delete) | Action::Note(NoteAction::Delete) => of_row(tr("Delete")),
        Action::Clip(ClipAction::SkipApp(_)) => of_row(tr("Keep no copies of this app")),
        Action::Clip(ClipAction::CopyOnly(_)) => of_row(tr("Only copy")),
        Action::Clip(ClipAction::OpenLink(_)) => of_row(tr("Open link")),
        Action::Clip(ClipAction::Open(_)) => of_row(tr("Open")),
        Action::Clip(ClipAction::Reveal(_)) => of_row(tr("Show in folder")),
        Action::Clip(ClipAction::Edit(_)) => of_row(tr("Draw on it")),
        Action::Notif(NotifAction::Mute(_)) => of_row(tr("Mute this app")),
        Action::Notif(NotifAction::Dismiss(_)) => of_row(tr("Close")),
        Action::Todo(TodoAction::Remove(_)) | Action::Shelf(ShelfAction::Remove(_)) | Action::Search(SearchAction::Forget(_)) | Action::Cal(CalAction::Remove(..)) => of_row(tr("Delete")),
        Action::Cal(CalAction::Move(by)) => alone(if *by > 0 { tr("Next month") } else { tr("Previous month") }),
        Action::Time(TimeAction::Move(by)) => alone(if *by > 0 { tr("Next") } else { tr("Previous") }),
        Action::Search(SearchAction::Show(_)) => of_row(tr("Show in folder")),
        Action::Shot(ShotAction::Reveal) => alone(tr("Show in folder")),
        Action::Shot(ShotAction::Pin) => alone(tr("Pin")),
        Action::Shot(ShotAction::Edit) | Action::Tool(ToolAction::EditShot(_)) => alone(tr("Draw on it")),
        Action::Note(NoteAction::New) => alone(tr("New note")),
        Action::Tool(ToolAction::Folder) => alone(tr("Folder")),
        Action::Tool(ToolAction::Colour) => alone(tr("Colour picker")),
        Action::Tool(ToolAction::OpenShot(_)) => alone(tr("Screenshot")),
        Action::Widget(WidgetAction::PauseOrGoOn) => alone(tr("Play or pause")),
        Action::Widget(WidgetAction::Stop) => alone(tr("Stop")),
        Action::Widget(WidgetAction::EditPlace) => alone(tr("Town or city")),
        Action::Widget(WidgetAction::TypeLength) => alone(tr("Timer")),
        Action::Widget(WidgetAction::Focus) => alone(tr("Focus")),
        Action::Widget(WidgetAction::EditUser) => alone(tr("Name on GitHub")),
        Action::Widget(WidgetAction::OpenProfile) => alone(tr("Open in the browser")),
        Action::Wall(WallAction::Section(Section::Folder)) => alone(tr("On this PC")),
        Action::Wall(WallAction::Choose(_)) => alone(tr("Wallpaper")),
        Action::Ctl(CtlAction::Slider(Slider::Volume)) => alone(tr("Volume")),
        Action::Ctl(CtlAction::Slider(Slider::Brightness)) => alone(tr("Brightness")),
        Action::Ctl(CtlAction::Slider(Slider::App(_))) => of_row(tr("Volume")),
        Action::Ctl(CtlAction::SpeakerMute) => alone(tr("Mute")),
        Action::Ctl(CtlAction::AppMute(_)) => of_row(tr("Mute")),
        Action::Ctl(CtlAction::Settings) => alone(tr("Settings")),
        Action::Ctl(CtlAction::Back) => alone(tr("Back")),
        Action::Ctl(CtlAction::WifiPassword) => alone(tr("Password")),
        Action::Ctl(CtlAction::SeePassword) => alone(tr("Show password")),
        _ => None,
    }
}

/// The island's: what can be clicked in the open tab. `open`: that tab. `own`:
/// what the tabs themselves call something (`Panel::said`), before the names
/// that stand here.
pub fn island(hits: &[HitRegion], open: Option<crate::panels::PanelId>, own: &dyn Fn(&Action) -> Option<(String, bool)>) -> Vec<Place> {
    let place = |h: &HitRegion| {
        let role = match &h.action {
            Action::SelectTab(id) => Role::Choice(open == Some(*id)),
            Action::Ctl(CtlAction::WifiPassword) => Role::Edit { password: true },
            a if is_typing_box(a) => Role::Edit { password: false },
            // Their drawing says which of them is chosen (`Painter::call`).
            Action::Task(TaskAction::SortBy(_)) | Action::Ctl(CtlAction::PickOutput(_) | CtlAction::ProjectRow(_) | CtlAction::PowerMode(_) | CtlAction::PowerPlan(_)) | Action::Wall(WallAction::Section(_)) | Action::Clip(ClipAction::Tab(_)) => Role::Choice(false),
            Action::VolumeBar | Action::Ctl(CtlAction::Slider(_)) | Action::Music(MusicAction::Seek(_)) if h.drag => Role::Slider(0.0),
            _ => Role::Button,
        };
        let name = own(&h.action).or_else(|| name_of(&h.action).map(|(n, row)| (n.into(), row)));
        Place { rect: h.rect, role, of_row: name.as_ref().is_some_and(|(_, row)| *row), name: name.map(|(n, _)| n) }
    };
    hits.iter().map(place).collect()
}

fn middle(r: RectF) -> (f32, f32) {
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn same(a: RectF, b: RectF) -> bool {
    (a.x - b.x).abs() < 0.6 && (a.y - b.y).abs() < 0.6 && (a.w - b.w).abs() < 0.6 && (a.h - b.h).abs() < 0.6
}

/// The words `all`, each once, with commas between them.
fn joined<'a>(all: impl Iterator<Item = &'a str>) -> String {
    let mut out: Vec<&str> = Vec::new();
    for s in all.map(str::trim).filter(|s| !s.is_empty()) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out.join(", ")
}

/// Where to click on a place so that it isn't on something that lies on it, in
/// its own middle if it can be.
fn free_point(i: usize, places: &[Place]) -> (f32, f32) {
    let r = places[i].rect;
    let covered = |(x, y): (f32, f32)| places[i + 1..].iter().any(|p| p.rect.contains(x, y));
    let y = r.y + r.h / 2.0;
    [0.5, 0.25, 0.1, 0.75, 0.9].map(|t| (r.x + r.w * t, y)).into_iter().find(|p| !covered(*p)).unwrap_or((r.x + r.w / 2.0, y))
}

/// All there is in a drawing, in the order it is read. `px`: from the drawing's
/// coordinates to pixels in the window.
pub fn nodes(places: Vec<Place>, said: &Said, px: impl Fn(RectF) -> RectF) -> Vec<Node> {
    // Each word goes to the topmost place it stands on.
    let on = |r: &RectF| {
        let (x, y) = middle(*r);
        places.iter().rposition(|p| p.rect.contains(x, y))
    };
    let of: Vec<Option<usize>> = said.words.iter().map(|(r, _)| on(r)).collect();
    let words_on = |i: usize| joined(said.words.iter().zip(&of).filter(|(_, o)| **o == Some(i)).map(|((_, s), _)| s.as_str()));
    // The words of the row a place stands in: on the place beside it, or beside it.
    let row_of = |i: usize| {
        let (_, y) = middle(places[i].rect);
        let x = places[i].rect.x;
        let near = said.words.iter().zip(&of).filter(|((r, _), o)| **o != Some(i) && r.x < x && y >= r.y - 6.0 && y <= r.y + r.h + 6.0);
        near.min_by(|((a, _), _), ((b, _), _)| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap_or(std::cmp::Ordering::Equal)).map(|((_, s), _)| s.trim().to_string())
    };
    let mut out: Vec<(RectF, Node)> = Vec::new();
    for (i, p) in places.iter().enumerate() {
        let told = said.names.iter().rev().find(|(r, ..)| same(*r, p.rect));
        let mut name = match (told, &p.name) {
            (Some((_, n, _)), _) => n.clone(),
            (None, Some(n)) => n.clone(),
            (None, None) => words_on(i),
        };
        // A sign nobody has a name for has its row's at least.
        if (p.of_row && told.is_none()) || name.is_empty() {
            let row = row_of(i);
            name = joined([name.as_str(), row.as_deref().unwrap_or("")].into_iter());
        }
        // A switch on it says how it stands, where nobody said more.
        let stands = || said.switches.iter().find(|(r, _)| on(r) == Some(i)).map(|(_, on)| *on);
        let role = match (p.role, told.and_then(|(.., on)| *on).or_else(stands)) {
            (Role::Button, Some(on)) => Role::Switch(on),
            (Role::Choice(_), Some(on)) => Role::Choice(on),
            (Role::Slider(known), _) => {
                let there = said.levels.iter().find(|(r, _)| p.rect.contains(middle(*r).0, middle(*r).1));
                Role::Slider(there.map_or(known, |(_, v)| *v))
            }
            (role, _) => role,
        };
        let (x, y) = free_point(i, &places);
        let at = px(RectF { x, y, w: 0.0, h: 0.0 });
        out.push((p.rect, Node { name, known: None, role, rect: px(p.rect), act: Act::Click(at.x, at.y) }));
    }
    let left = said.words.iter().zip(&of).filter(|(_, o)| o.is_none()).map(|(w, _)| w);
    out.extend(left.map(|(r, s)| (*r, Node { name: s.trim().into(), known: None, role: Role::Text, rect: px(*r), act: Act::Nothing })));
    // From the top down, and along a line as it is read.
    let line = |r: &RectF| (middle(*r).1 / LINE).round() as i32;
    out.sort_by(|(a, _), (b, _)| line(a).cmp(&line(b)).then(a.x.total_cmp(&b.x)));
    out.truncate(MOST);
    out.into_iter().map(|(_, n)| n).collect()
}

/// Things whose middles are this little apart stand on one line.
const LINE: f32 = 12.0;

/// For the tests of the tabs: whether a reader has a name for everything.
#[cfg(test)]
pub mod check {
    use super::*;
    use crate::ui::painter::{Painter, shot};

    /// What a reader finds of what `draw` draws on `w` by `h` DIP. Nothing that
    /// can be pressed may be without a name.
    pub fn read(name: &str, (w, h): (u32, u32), draw: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) -> Vec<(String, Role)> {
        let (mut hits, mut said) = (Vec::new(), None);
        shot::take(&format!("read-{name}"), w, h, |p| {
            p.keep_said();
            draw(p, RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 }, &mut hits);
            said = p.take_said();
        });
        let nodes = nodes(island(&hits, None, &|_| None), &said.unwrap(), |r| r);
        assert!(nodes.iter().all(|n| !n.name.trim().is_empty()), "{name}: {nodes:?}");
        nodes.into_iter().map(|n| (n.name, n.role)).collect()
    }

    pub fn has(all: &[(String, Role)], name: &str, role: Role) -> bool {
        all.iter().any(|(n, r)| n == name && *r == role)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::store::Key;
    use crate::panels::PanelId;

    fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    fn hit(rect: RectF, action: Action) -> HitRegion {
        HitRegion { rect, action, drag: false }
    }

    fn listed(nodes: &[Node]) -> Vec<(&str, Role)> {
        nodes.iter().map(|n| (n.name.as_str(), n.role)).collect()
    }

    #[test]
    fn words_name_what_they_stand_on_and_signs_have_names_of_their_own() {
        let hits = [
            hit(r(0.0, 0.0, 30.0, 30.0), Action::SelectTab(PanelId::Todo)),
            hit(r(30.0, 0.0, 30.0, 30.0), Action::SelectTab(PanelId::Music)),
            // A task, and its cross on the same line.
            hit(r(0.0, 40.0, 200.0, 20.0), Action::Todo(TodoAction::Toggle(0))),
            hit(r(200.0, 40.0, 20.0, 20.0), Action::Todo(TodoAction::Remove(0))),
        ];
        let said = Said { words: vec![(r(10.0, 40.0, 150.0, 20.0), "Buy milk".into()), (r(120.0, 40.0, 60.0, 20.0), "today".into()), (r(0.0, 80.0, 90.0, 20.0), "Nothing else".into())], ..Default::default() };
        let nodes = nodes(island(&hits, Some(PanelId::Todo), &|_| None), &said, |r| r);
        assert_eq!(
            listed(&nodes),
            [
                (PanelId::Todo.title(), Role::Choice(true)),
                (PanelId::Music.title(), Role::Choice(false)),
                ("Buy milk, today", Role::Button),
                ("Delete, Buy milk", Role::Button),
                ("Nothing else", Role::Text),
            ]
        );
        assert_eq!((nodes[3].act, nodes[4].act), (Act::Click(210.0, 50.0), Act::Nothing));
    }

    #[test]
    fn what_the_drawing_says_of_a_place_counts_most() {
        let (tile, more) = (r(0.0, 0.0, 60.0, 40.0), r(60.0, 0.0, 40.0, 40.0));
        let hits = [hit(tile, Action::Ctl(CtlAction::Toggle(crate::controls::panel::TileId::Wifi))), hit(more, Action::Ctl(CtlAction::Show(crate::panels::QuickPage::Wifi)))];
        let said = Said { names: vec![(tile, "Home".into(), Some(true)), (more, "More: Home".into(), None)], words: vec![(r(0.0, 42.0, 100.0, 18.0), "Home".into())], ..Default::default() };
        assert_eq!(listed(&nodes(island(&hits, None, &|_| None), &said, |r| r)), [("Home", Role::Switch(true)), ("More: Home", Role::Button), ("Home", Role::Text)]);
    }

    #[test]
    fn what_a_tab_calls_its_own_comes_before_the_names_that_stand_here() {
        let hits = [hit(r(0.0, 0.0, 60.0, 20.0), Action::Tool(ToolAction::Folder)), hit(r(100.0, 0.0, 60.0, 20.0), Action::Tool(ToolAction::Colour))];
        let own = |a: &Action| matches!(a, Action::Tool(ToolAction::Colour)).then(|| ("Pick".to_string(), true));
        let said = Said { words: vec![(r(70.0, 0.0, 20.0, 20.0), "Blue".into())], ..Default::default() };
        let all = nodes(island(&hits, None, &own), &said, |r| r);
        assert_eq!(listed(&all), [(tr("Folder"), Role::Button), ("Blue", Role::Text), ("Pick, Blue", Role::Button)]);
    }

    #[test]
    fn a_slider_says_its_level_and_a_box_not_its_password() {
        let bar = r(10.0, 0.0, 100.0, 28.0);
        let hits = [
            HitRegion { drag: true, ..hit(bar, Action::Ctl(CtlAction::Slider(Slider::Volume))) },
            hit(r(0.0, 40.0, 100.0, 34.0), Action::Ctl(CtlAction::WifiPassword)),
        ];
        let said = Said { levels: vec![(r(10.0, 6.0, 100.0, 16.0), 0.62)], words: vec![(r(20.0, 40.0, 60.0, 34.0), "hunter22".into())], ..Default::default() };
        let all = nodes(island(&hits, None, &|_| None), &said, |r| r);
        assert_eq!(listed(&all), [("Volume", Role::Slider(0.62)), ("Password", Role::Edit { password: true })]);
        assert!(!format!("{all:?}").contains("hunter"));
    }

    #[test]
    fn a_click_on_a_row_misses_the_button_on_it() {
        let hits = [hit(r(0.0, 0.0, 100.0, 20.0), Action::Notif(NotifAction::Open(Key::nth(1)))), hit(r(40.0, 0.0, 60.0, 20.0), Action::Notif(NotifAction::Dismiss(Key::nth(1))))];
        let all = nodes(island(&hits, None, &|_| None), &Said::default(), |r| RectF { x: r.x * 2.0, y: r.y * 2.0, w: r.w * 2.0, h: r.h * 2.0 });
        assert_eq!((all[0].act, all[1].act), (Act::Click(50.0, 20.0), Act::Click(140.0, 20.0)), "in pixels");
    }
}
