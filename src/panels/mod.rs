//! Panels shown in the expanded island, and their order from config.

use std::cell::RefCell;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use crate::config::{Config, Rgba};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::render::device::RenderDevice;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum PanelId {
    Home,
    Music,
    Ai,
    Calendar,
    Todo,
    Notes,
    Widgets,
    Wallpapers,
    Search,
    Tools,
    Shelf,
    TaskMgr,
    ScreenTime,
    Clipboard,
    Notifications,
    Controls,
}

impl PanelId {
    pub fn config_name(self) -> &'static str {
        match self {
            PanelId::Home => "home",
            PanelId::Music => "music",
            PanelId::Ai => "ai",
            PanelId::Calendar => "calendar",
            PanelId::Todo => "todo",
            PanelId::Notes => "notes",
            PanelId::Widgets => "widgets",
            PanelId::Wallpapers => "wallpapers",
            PanelId::Search => "search",
            PanelId::Tools => "tools",
            PanelId::Shelf => "shelf",
            PanelId::TaskMgr => "taskmgr",
            PanelId::ScreenTime => "screentime",
            PanelId::Clipboard => "clipboard",
            PanelId::Notifications => "notifications",
            PanelId::Controls => "controls",
        }
    }

    pub fn from_config_name(s: &str) -> Option<PanelId> {
        match s.to_ascii_lowercase().as_str() {
            "home" => Some(PanelId::Home),
            "music" => Some(PanelId::Music),
            "ai" => Some(PanelId::Ai),
            "calendar" => Some(PanelId::Calendar),
            "todo" => Some(PanelId::Todo),
            "notes" => Some(PanelId::Notes),
            "widgets" => Some(PanelId::Widgets),
            "wallpapers" => Some(PanelId::Wallpapers),
            "search" => Some(PanelId::Search),
            "tools" => Some(PanelId::Tools),
            "shelf" => Some(PanelId::Shelf),
            "taskmgr" => Some(PanelId::TaskMgr),
            "screentime" => Some(PanelId::ScreenTime),
            "clipboard" => Some(PanelId::Clipboard),
            "notifications" => Some(PanelId::Notifications),
            "controls" => Some(PanelId::Controls),
            _ => None,
        }
    }

    /// The tab's name, in English: translate it with `tr` where it is shown.
    pub fn title(self) -> &'static str {
        match self {
            PanelId::Home => k!("Home"),
            PanelId::Music => k!("Music"),
            PanelId::Ai => k!("AI"),
            PanelId::Calendar => k!("Calendar"),
            PanelId::Todo => k!("Todo"),
            PanelId::Notes => k!("Notes"),
            PanelId::Widgets => k!("Widgets"),
            PanelId::Wallpapers => k!("Wallpapers"),
            PanelId::Search => k!("Search"),
            PanelId::Tools => k!("Tools"),
            PanelId::Shelf => k!("File shelf"),
            PanelId::TaskMgr => k!("Task Manager"),
            PanelId::ScreenTime => k!("Screen time"),
            PanelId::Clipboard => k!("Clipboard"),
            PanelId::Notifications => k!("Notifications"),
            PanelId::Controls => k!("Quick Controls"),
        }
    }

    /// Segoe Fluent Icons glyph for the tab.
    pub fn glyph(self) -> char {
        match self {
            PanelId::Home => '\u{E80F}',
            PanelId::Music => '\u{E8D6}',
            PanelId::Ai => '\u{E99A}',
            PanelId::Calendar => '\u{E787}',
            PanelId::Todo => '\u{E73A}',
            PanelId::Notes => '\u{E70B}',
            PanelId::Widgets => '\u{ECA5}',
            PanelId::Wallpapers => '\u{E91B}',
            PanelId::Search => '\u{E721}',
            PanelId::Tools => '\u{E90F}',
            PanelId::Shelf => '\u{E7B8}',
            PanelId::TaskMgr => '\u{E9D9}',
            PanelId::ScreenTime => '\u{E823}',
            PanelId::Clipboard => '\u{E77F}',
            PanelId::Notifications => '\u{EA8F}',
            // Not a gear: that is Settings, right beside it on Home.
            PanelId::Controls => '\u{E9E9}',
        }
    }
}


/// The parts of Home, from the top down (`[home]` switches each).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum HomePart {
    Music,
    Timer,
    /// What was copied last, and the files on the shelf.
    Stash,
    Todo,
    Notifications,
    /// The days, and what is on the one that is chosen.
    Calendar,
}

impl HomePart {
    pub const ALL: [HomePart; 6] = [HomePart::Music, HomePart::Timer, HomePart::Stash, HomePart::Todo, HomePart::Notifications, HomePart::Calendar];

    /// The tab that has its data and does what is clicked there.
    pub fn owner(self) -> PanelId {
        match self {
            HomePart::Music => PanelId::Music,
            HomePart::Timer => PanelId::Widgets,
            HomePart::Stash => PanelId::Clipboard,
            HomePart::Todo => PanelId::Todo,
            HomePart::Notifications => PanelId::Notifications,
            HomePart::Calendar => PanelId::Calendar,
        }
    }
}

/// How much of a tab Home shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum AtHome {
    /// Nothing any more: Home was closed, or shows another list.
    Gone,
    /// How many there are, beside the name of its list.
    Counted,
    /// Its part.
    Seen,
}

/// A page of quick settings.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum QuickPage {
    Main,
    /// The second page of switches.
    More,
    Wifi,
    Bluetooth,
    /// Where sound comes out, and how loud each app is.
    Sound,
    Power,
    /// The icons of programs in the background: which of them stay on the dock.
    Tray,
    Accessibility,
    Project,
    Cast,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Load {
    Cpu,
    Memory,
}

/// What a panel can show in a tall panel of its own, above the dock.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Tall {
    Quick(QuickPage),
    Load(Load),
    Limits,
    Weather,
    Drives,
    Traffic,
    GitHub,
    ScreenTime,
    Wallpapers,
}

impl Tall {
    /// The tab that has its data, draws it and does what is clicked there.
    pub fn owner(self) -> PanelId {
        match self {
            Tall::Quick(_) => PanelId::Controls,
            Tall::Load(_) => PanelId::TaskMgr,
            Tall::Limits => PanelId::Ai,
            Tall::Weather | Tall::Drives | Tall::Traffic | Tall::GitHub => PanelId::Widgets,
            Tall::ScreenTime => PanelId::ScreenTime,
            Tall::Wallpapers => PanelId::Wallpapers,
        }
    }
}

/// What grows out of an island of the dock, or floats above it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum DockShows {
    Home,
    Tall(Tall),
}

/// What of ours can be open on a screen, that which lies in front first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub enum Open {
    Menu,
    Start,
    /// What the dock opens above itself.
    DockPanel,
    /// The island at the top.
    Island,
}

thread_local! {
    /// What is open, and on which screen (`MonitorInfo::id`).
    static OPEN: RefCell<Vec<(Open, String)>> = const { RefCell::new(Vec::new()) };
}

/// Whoever opens and closes something says so here: `monitor` is the screen it is
/// open on now, `None` that it is closed. On the UI thread.
pub fn set_open(what: Open, monitor: Option<&str>) {
    // The dock says it for the last time as the program ends, when this may be
    // gone already.
    let _ = OPEN.try_with(|all| {
        let Ok(mut all) = all.try_borrow_mut() else { return };
        all.retain(|(w, _)| *w != what);
        all.extend(monitor.map(|m| (what, m.to_string())));
        all.sort();
    });
}

/// What is open on this screen, that which lies in front first: the Windows key
/// closes it before it opens Start.
pub fn open_here(monitor: &str) -> Vec<Open> {
    OPEN.with_borrow(|all| all.iter().filter(|(_, m)| m == monitor).map(|(w, _)| *w).collect())
}

/// Panels in config order; unknown names and duplicates are dropped.
pub fn panel_order(names: &[String]) -> Vec<PanelId> {
    let mut out = Vec::new();
    for id in names.iter().filter_map(|n| PanelId::from_config_name(n)) {
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// `names` with the tabs in `shown` put in that order; the others (hidden on
/// this PC, unknown) stay where they are.
pub fn reordered(names: &[String], shown: &[PanelId]) -> Vec<String> {
    let mut next = shown.iter().map(|id| id.config_name().to_string());
    let mut out = Vec::new();
    for name in names {
        match PanelId::from_config_name(name) {
            Some(id) if shown.contains(&id) => out.extend(next.next()),
            _ => out.push(name.clone()),
        }
    }
    out.extend(next);
    out
}

/// What a panel may use while handling input or events.
pub struct Ctx<'a> {
    pub cfg: &'a Config,
    pub tx: &'a EventSender,
    pub hwnd: HWND,
    pub dev: &'a RenderDevice,
}

/// A small live indicator shown on the collapsed strip (music playing, unread dot).
#[derive(Clone, Debug, PartialEq)]
pub struct StripIndicator {
    pub glyph: char,
    pub color: Rgba,
    /// A small count in the accent colour, drawn in place of the glyph (#73).
    pub badge: Option<String>,
}

/// One tab of the expanded island. Bool returns mean "needs redraw".
pub trait Panel {
    fn id(&self) -> PanelId;
    fn on_open(&mut self, ctx: &mut Ctx);
    fn on_close(&mut self, ctx: &mut Ctx);
    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>);
    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool;
    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool;
    fn strip_indicator(&self) -> Option<StripIndicator> {
        None
    }
    /// How often the open panel needs redrawing (e.g. a moving seek wave);
    /// `None` when it only changes on events.
    fn tick_ms(&self) -> Option<u32> {
        None
    }
    /// A typed character while the panel has keyboard focus.
    fn on_char(&mut self, _c: char, _ctx: &mut Ctx) -> bool {
        false
    }
    /// A key that types nothing (arrows) while the panel has the keyboard.
    fn on_key(&mut self, _key: VIRTUAL_KEY, _ctx: &mut Ctx) -> bool {
        false
    }
    /// Something of the tab's own is gone through with Tab, the arrows and the
    /// menu key (the clipboard's list): there is no ring then, unless it has no
    /// use for a key.
    fn own_keys(&self) -> bool {
        false
    }
    /// How far along a slider or seek bar is (0..=1), by the action of its
    /// region: the arrow keys move it on from there. `None`: they can't.
    fn value_of(&self, _a: &Action) -> Option<f32> {
        None
    }
    /// The mouse button went down at a point of the island; true: the panel
    /// wants to know where it goes (`on_press_move`) until it is up.
    fn on_press(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> bool {
        false
    }
    fn on_press_move(&mut self, _x: f32, _y: f32) {}
    /// A right click at a point of the island: what the menu for text has to
    /// know. `None`: not on text, so Halong's own menu shows.
    fn on_right_click(&mut self, _x: f32, _y: f32, _ctx: &mut Ctx) -> Option<crate::ui::textbox::Clicked> {
        None
    }
    /// The one-line box that is typed into, if there is one now.
    fn field(&mut self) -> Option<&mut crate::ui::field::Field> {
        None
    }
    /// The press `on_press` took is over: let go (`let_go`), or lost to
    /// another window. True: draw again.
    fn on_press_end(&mut self, _let_go: bool, _ctx: &mut Ctx) -> bool {
        false
    }
    /// Where the pointer is (before a wheel turn).
    fn on_hover(&mut self, _x: f32, _y: f32) {}
    /// In use though the pointer is elsewhere: the island stays open.
    fn holds_open(&self) -> bool {
        false
    }
    /// The wheel scrolls smoothly here (a list or strip with a pixel offset
    /// that `on_wheel` may be given in small steps). Such a panel also
    /// reports its extent while drawing (`ui::scroll::report`) and takes
    /// `set_scroll` from the scrollbar.
    fn smooth_wheel(&self) -> bool {
        false
    }
    /// The scrollbar was dragged, or the glide moved: the offset it asks for.
    fn set_scroll(&mut self, _offset: f32) {}
    /// What a click asks of the glide (a month button takes it on), once.
    fn glide_request(&mut self) -> Option<crate::ui::glide::Request> {
        None
    }
    /// Mouse wheel over the open panel (120 per notch, positive = away).
    fn on_wheel(&mut self, _delta: i32) -> bool {
        false
    }
    /// The island was shown or hidden (fullscreen app, paused).
    fn on_visibility(&mut self, _visible: bool) {}
    /// Popups the panel wants shown (new notifications).
    fn take_popups(&mut self) -> Vec<crate::popups::PopupKind> {
        Vec::new()
    }
    /// What became of one of its popups, now that it has heard something new.
    fn fate(&self, _popup: &crate::popups::PopupKind) -> crate::popups::Fate {
        crate::popups::Fate::Same
    }
    /// Whether nobody has seen this message of its yet.
    fn is_unread(&self, _message: crate::notifications::store::Key) -> bool {
        true
    }
    /// What comes next, for the closed island while nothing plays.
    fn closed_line(&self) -> Option<ClosedLine> {
        None
    }
    /// How long that stays (ms), when it doesn't go with a minute of the clock.
    fn closed_line_ms(&self) -> Option<u32> {
        None
    }
    /// The weather in short, beside the closed island's clock.
    fn glance(&self) -> Option<Glance> {
        None
    }
    /// Something live to show on the closed island (music playing).
    fn live(&self) -> Option<Live> {
        None
    }

    // From here on: what the tab gives to others.
    /// How large (DIP) the island has to be for this tab, without the row of
    /// tabs. `None`: as large as it usually is.
    fn wants(&self) -> Option<(f32, f32)> {
        None
    }
    /// How high its `part` of Home is in this width; 0: there is nothing of it.
    fn home_height(&self, _part: HomePart, _width: f32) -> f32 {
        0.0
    }
    /// The same with fewer rows, for a screen that is too low for all of it.
    fn home_least(&self, part: HomePart, width: f32) -> f32 {
        self.home_height(part, width)
    }
    /// Draws it into `area`; a list scrolls there as on its own tab.
    fn draw_home(&mut self, _p: &mut Painter, _area: RectF, _part: HomePart, _hits: &mut Vec<HitRegion>) {}
    /// Home begins to show something of this tab, or ends it.
    fn on_home(&mut self, how: AtHome, ctx: &mut Ctx) {
        match how {
            AtHome::Seen => self.on_open(ctx),
            AtHome::Gone => self.on_close(ctx),
            AtHome::Counted => {}
        }
    }
    /// The number beside the name of its list on Home.
    fn home_count(&self) -> usize {
        0
    }
    /// As `tick_ms`, for its part of Home.
    fn home_tick(&self) -> Option<u32> {
        None
    }
    /// The pointer is at a point of the island, or has left it; true: something
    /// looks different for that (the buttons of the row it is on).
    fn pointed(&mut self, _at: Option<(f32, f32)>) -> bool {
        false
    }
    /// Its list fades out at an end that has more. Not for one on a card.
    fn soft_ends(&self) -> bool {
        false
    }
    /// How large it is as a panel of the dock, in at most this `room` (DIP);
    /// `None`: it has no such panel. What it shows is only read while it does:
    /// `on_open` and `on_close` are called for it as for the tab.
    fn tall_size(&self, _what: Tall, _room: (f32, f32)) -> Option<(f32, f32)> {
        None
    }
    fn draw_tall(&mut self, _p: &mut Painter, _area: RectF, _what: Tall, _hits: &mut Vec<HitRegion>) {}
    /// What something that can be clicked is called, for screen readers, when no
    /// words stand on it; and whether that says what it does but not to what, so
    /// that the row it stands in has to say the rest.
    fn said(&self, _a: &Action) -> Option<(String, bool)> {
        None
    }
}

/// One line on the closed island: "Dentist · in 25 min".
#[derive(Clone, Debug, PartialEq)]
pub struct ClosedLine {
    pub glyph: char,
    /// Cut short where there is no room.
    pub title: String,
    pub detail: String,
    /// Of its sign; `None`: the accent.
    pub color: Option<Rgba>,
}

/// The weather in short.
#[derive(Clone, Debug, PartialEq)]
pub struct Glance {
    pub sky: crate::widgets::sky::Sky,
    pub is_day: bool,
    /// "12°"
    pub text: String,
}

/// What the closed island shows for a live activity.
pub struct Live {
    /// The player, as Windows' media controls name it (empty: not known).
    pub app: String,
    pub art: Option<windows::Win32::Graphics::Direct2D::ID2D1Bitmap1>,
    pub color: crate::config::Rgba,
    pub playing: bool,
    /// The song and who sings it, for the wider closed island.
    pub title: String,
    pub artist: String,
    /// Current synced lyric line for the closed island, when enabled.
    pub lyric: Option<String>,
    /// Synced lyrics are available for the closed island, even between lines.
    pub has_lyrics: bool,
    /// Delay until the next lyric timestamp (ms), for a one-shot redraw.
    pub next_lyric_ms: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_order_keeps_config_order_drops_unknown_and_dupes() {
        let names = ["clipboard", "bogus", "music", "clipboard"].map(String::from);
        assert_eq!(panel_order(&names), [PanelId::Clipboard, PanelId::Music]);
    }

    #[test]
    fn reordering_leaves_tabs_not_shown_in_place() {
        let names = ["music", "controls", "notes"].map(String::from);
        assert_eq!(reordered(&names, &[PanelId::Notes, PanelId::Music]), ["notes", "controls", "music"]);
    }

    #[test]
    fn what_is_open_is_told_for_each_screen_the_front_most_first() {
        let (a, b) = (r"\\.\DISPLAY1", r"\\.\DISPLAY2");
        assert!(open_here(a).is_empty());
        set_open(Open::Island, Some(a));
        set_open(Open::Start, Some(a));
        set_open(Open::DockPanel, Some(b));
        assert_eq!((open_here(a), open_here(b)), (vec![Open::Start, Open::Island], vec![Open::DockPanel]));
        // It goes to another screen; it closes.
        set_open(Open::Island, Some(b));
        set_open(Open::Start, None);
        assert_eq!((open_here(a), open_here(b)), (vec![], vec![Open::DockPanel, Open::Island]));
        set_open(Open::Island, None);
        set_open(Open::DockPanel, None);
        assert!(open_here(b).is_empty());
    }

    #[test]
    fn every_part_of_another_tab_belongs_to_one_there_is() {
        // Every part of Home and every panel of the dock belongs to a tab there is.
        let talls = [Tall::Quick(QuickPage::Main), Tall::Load(Load::Cpu), Tall::Limits, Tall::Weather, Tall::Drives, Tall::Traffic, Tall::GitHub, Tall::ScreenTime, Tall::Wallpapers];
        assert!(HomePart::ALL.map(HomePart::owner).into_iter().chain(talls.map(Tall::owner)).all(|id| crate::config::PANELS.contains(&id.config_name())));
    }

    #[test]
    fn config_names_round_trip() {
        let names = crate::config::Config::default().panels;
        let order = panel_order(&names);
        assert_eq!(order.len(), names.len());
        assert_eq!(order.iter().map(|id| id.config_name()).collect::<Vec<_>>(), names);
        assert_eq!(PanelId::from_config_name("MUSIC"), Some(PanelId::Music));
    }
}