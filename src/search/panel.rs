//! The Search tab: a field, and what it finds below.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetDoubleClickTime, GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

use super::index::Files;
use super::recent::Recent;
use super::shell::{Shell, show_in_folder};
use super::running::{Open, Opening, app_keys, launch_in_background, opening, windows_of};
use super::words::Command;
use super::{AppItem, Found, News, Offers, Target, Tell, pages, rank_with, steam, with_windows};
use crate::clipboard::watch::{Payload, write};
use crate::config::{Config, Engine, data_dir};
use crate::controls::system;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::net::url_encode;
use crate::panels::{Ctx, Panel, PanelId, panel_order};
use crate::render::device::RenderDevice;
use crate::render::sheet::{Picture, together};
use crate::taskbar::icons::Pixels;
use crate::taskbar::launcher::power;
use crate::taskbar::{pins, winwatch};
use crate::ui::field::Field;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::widgets::timer;

const FIELD_H: f32 = 38.0;
const FIELD_GAP: f32 = 8.0;
const ROW_H: f32 = 30.0;
/// What was opened before, in two columns.
const RECENT_HEAD: f32 = 22.0;
/// The shortest a recent row gets; rows grow from it to fill the list.
const RECENT_ROW: f32 = 26.0;
const COLUMNS: usize = 2;
const COLUMN_GAP: f32 = 12.0;
const FORGET_W: f32 = 24.0;
const ICON: f32 = 18.0;
/// The corners of a row of the island's list.
const ROW_R: f32 = 8.5;
/// Icons are kept at this size (px) and drawn smaller; the dock's Start
/// draws them larger too.
const ICON_PX: i32 = 32;
const DOCK_ICON_PX: i32 = 64;
const MOST_ICONS: usize = 300;
/// "All apps" in Start shows every one.
const DOCK_MOST_ICONS: usize = 1500;
const DETAIL_W: f32 = 190.0;
const SHOW_W: f32 = 26.0;
/// Room in the field for a long path.
const MOST_TYPED: usize = 1024;

const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_APP: char = '\u{ECAA}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_FILE: char = '\u{E8A5}';
const GLYPH_WEB: char = '\u{E774}';
const GLYPH_FORGET: char = '\u{E711}';
const GLYPH_FOLDER: char = '\u{E838}';
const GLYPH_SUM: char = '\u{E8EF}';
const GLYPH_WINDOW: char = '\u{E737}';
const GLYPH_NEW: char = '\u{E710}';
/// Rows Page Up and Page Down go by in Start.
const DOCK_PAGE: usize = 6;
/// This long a question waits for files that are still on their way.
const FILES_IN: Duration = Duration::from_millis(300);
/// An app's windows stand in from it.
const WINDOW_IN: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub enum SearchAction {
    /// Type here.
    Focus,
    Open(usize),
    /// Open the folder a file is in, or a new window of an app.
    Show(usize),
    /// Take one, or all, off what was opened before.
    Forget(usize),
    ForgetAll,
}

/// What Enter is to do with the chosen result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Enter {
    Open,
    /// With Ctrl: an app as administrator, or a new window of one that can't be;
    /// a file's folder.
    Other,
}

/// What a row of Start says about a result.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub title: String,
    /// Below it: the folder it is in, or what there is to say now. Often nothing.
    pub sub: String,
    /// At its other end.
    pub kind: &'static str,
}

/// What a result is, in English.
fn kind_of(t: &Target, folder: bool) -> &'static str {
    match t {
        Target::App(id) => super::kind_of_app(id),
        Target::File(_) if folder => k!("Folder"),
        Target::File(_) => k!("File"),
        Target::Page(_) => k!("Settings"),
        Target::Web(_) | Target::Site { .. } => k!("Web"),
        Target::Answer(_) => k!("Result"),
        Target::Window(_) => k!("Open window"),
        Target::Do(_) => k!("Command"),
    }
}

/// Where a Search is. The island's and the dock's are apart: each has its own
/// history, and hears only the answers to its own questions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Place {
    #[default]
    Island,
    Dock,
}

impl Place {
    fn tell(self) -> Tell {
        match self {
            Place::Island => AppEvent::Search,
            Place::Dock => AppEvent::DockSearch,
        }
    }

    /// The file its history is in.
    fn history(self) -> &'static str {
        match self {
            Place::Island => "search.json",
            Place::Dock => "dock-search.json",
        }
    }

    fn most_icons(self) -> usize {
        match self {
            Place::Island => MOST_ICONS,
            Place::Dock => DOCK_MOST_ICONS,
        }
    }

    fn icon_px(self) -> i32 {
        match self {
            Place::Island => ICON_PX,
            Place::Dock => DOCK_ICON_PX,
        }
    }

    /// Something was opened, or Esc was pressed.
    fn done(self) -> AppEvent {
        match self {
            Place::Island => AppEvent::CloseIsland,
            Place::Dock => AppEvent::CloseDockSearch,
        }
    }
}

/// Something that wants to be asked for twice was asked for once.
#[derive(Clone, Copy, Debug)]
struct Armed {
    what: Command,
    /// Which press of Enter it was (`enter_press`); none: a click.
    press: Option<bool>,
    at: Instant,
}

impl Armed {
    /// Whether this is the second time: not the same press of Enter held down,
    /// nor the second half of a double click.
    fn again(&self, what: Command, press: Option<bool>, now: Instant, double: Duration) -> bool {
        let another = match (self.press, press) {
            (Some(a), Some(b)) => a != b,
            _ => now.duration_since(self.at) > double,
        };
        self.what == what && another
    }
}

/// Windows turns this around with each press of Enter, and not while it is held.
fn enter_press() -> bool {
    unsafe { GetKeyState(i32::from(VK_RETURN.0)) & 1 != 0 }
}

fn is_down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(k.0)) < 0 }
}

/// What this PC and the settings let Search offer besides apps and files.
fn offers(cfg: &Config) -> Offers {
    let tabs = panel_order(&cfg.panels);
    Offers {
        commands: true,
        can: power::can(),
        focus_ms: u64::from(cfg.widgets.focus_minutes) * 60_000,
        timer: timer::current().left(timer::now_ms()).is_some(),
        tabs: tabs.into_iter().filter(|t| *t != PanelId::Search).collect(),
        engine: cfg.search.engine,
        titles: Vec::new(),
        near: HashSet::new(),
    }
}

#[derive(Default)]
pub struct SearchPanel {
    place: Place,
    offers: Offers,
    /// Between `on_open` and `on_close`: what comes later is out of date.
    is_on: bool,
    armed: Option<Armed>,
    /// Enter did something as a key: a character that comes with it does nothing.
    done_as_key: bool,
    field: Field,
    apps: Vec<AppItem>,
    /// The files for what is typed (or was, until new ones come).
    files: Vec<String>,
    /// Those of them that are folders.
    folders: HashSet<String>,
    /// Windows' search can't be asked.
    no_files: bool,
    /// The number of the last question for files, and of the last answer.
    asked: u64,
    answered: u64,
    /// Files are looked for at all.
    wants_files: bool,
    /// Enter was pressed on a question for the web while files were still on
    /// their way: it goes there with this answer, or a moment later.
    hurried: Option<u64>,
    found: Vec<Found>,
    /// What was opened before; it stands in `found` while nothing is typed.
    recent: Recent,
    selected: usize,
    /// The web row was gone to on purpose: Enter may send the words there.
    web_meant: bool,
    /// The selected result couldn't be opened.
    failed: bool,
    /// How far the list is scrolled (DIP), the room it has, and the row that
    /// was selected when it was last drawn.
    scroll: f32,
    room: f32,
    seen: usize,
    rows: usize,
    icons: HashMap<String, Picture>,
    icons_asked: HashSet<String>,
    /// For Start: what its icons are made of. They themselves go with its graphics
    /// device when it has been closed for a while (`put_away`), and nobody is to see
    /// letters in their places the next time.
    pixels: HashMap<String, Pixels>,
    is_away: bool,
    /// The open windows of the apps found, by app id, while Search is open.
    windows: HashMap<String, Open>,
    windows_asked: HashSet<String>,
    /// Programs the settings file adds to those with many windows.
    many: Vec<String>,
    /// Icons that were chosen for apps on the dock.
    own_icons: HashMap<String, String>,
    shell: Option<Shell>,
    index: Option<Files>,
}

/// How many recent rows fit in `room`, and how tall each is so that
/// they fill it with no gap under the last one.
fn recent_fit(room: f32) -> (usize, f32) {
    let rows = ((room / RECENT_ROW).floor() as usize).max(1);
    (rows, room.max(RECENT_ROW) / rows as f32)
}

/// The scroll (DIP) that shows row `selected` whole among `room`, moving the
/// list no further than it must.
fn scroll_to_show(scroll: f32, selected: usize, room: f32, row: f32) -> f32 {
    let (top, bottom) = (selected as f32 * row, (selected + 1) as f32 * row);
    if top < scroll {
        top
    } else if bottom > scroll + room {
        bottom - room
    } else {
        scroll
    }
}

/// The rows that show whole at `scroll`, as first and last.
fn whole_rows(scroll: f32, room: f32, row: f32) -> (usize, usize) {
    // The list stops at whole pixels, half a pixel off a row at most: no more
    // than this is missing of a row then.
    const HARDLY: f32 = 0.75;
    let first = ((scroll - HARDLY) / row).ceil().max(0.0) as usize;
    let end = ((scroll + room + HARDLY) / row).floor() as usize;
    (first, end.saturating_sub(1).max(first))
}

/// Where an arrow or page key moves the selection.
fn moved(selected: usize, key: VIRTUAL_KEY, rows: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    Some(match key {
        VK_DOWN => (selected + 1).min(last),
        VK_UP => selected.saturating_sub(1),
        VK_NEXT => (selected + rows.max(1)).min(last),
        VK_PRIOR => selected.saturating_sub(rows.max(1)),
        _ => return None,
    })
}

/// The same in Start, where the first follows on the last.
fn moved_round(selected: usize, key: VIRTUAL_KEY, rows: usize, count: usize) -> Option<usize> {
    match key {
        VK_UP if selected == 0 => count.checked_sub(1),
        VK_DOWN if count > 0 && selected + 1 >= count => Some(0),
        _ => moved(selected, key, rows, count),
    }
}

/// The same among columns of `rows`, with the keys for left and right.
fn moved_across(selected: usize, key: VIRTUAL_KEY, rows: usize, count: usize) -> Option<usize> {
    match key {
        VK_RIGHT => Some(if selected + rows < count { selected + rows } else { selected }),
        VK_LEFT => Some(if selected >= rows { selected - rows } else { selected }),
        _ => moved(selected, key, rows, count),
    }
}

/// Whose icon a result shows; settings, the web and commands have a glyph.
pub fn icon_of(t: &Target) -> Option<String> {
    match t {
        Target::App(id) => Some(pins::entry_of(id)),
        Target::File(path) => Some(path.clone()),
        Target::Page(_) | Target::Web(_) | Target::Answer(_) | Target::Window(_) | Target::Site { .. } | Target::Do(_) => None,
    }
}

/// Whether `f` is a window listed below its app: it stands in from it. One
/// found by its title says what it is.
fn is_below(f: &Found) -> bool {
    matches!(f.target, Target::Window(_)) && f.detail.is_empty()
}

pub fn glyph_of(t: &Target) -> char {
    match t {
        Target::App(_) => GLYPH_APP,
        Target::Page(address) => pages::at(address).map_or(GLYPH_SETTINGS, |p| p.glyph),
        Target::File(path) if path.starts_with("shell:") => GLYPH_FOLDER,
        Target::File(_) => GLYPH_FILE,
        Target::Web(_) | Target::Site { .. } => GLYPH_WEB,
        Target::Do(c) => c.glyph(),
        Target::Answer(_) => GLYPH_SUM,
        Target::Window(_) => GLYPH_WINDOW,
    }
}

/// Brings an already-running window of `id` to the front, or launches it
/// when it isn't running, is an app of many windows, or a `new` one is asked
/// for; all on a worker thread so pressing Enter never blocks the UI thread.
pub fn open_app(id: &str, name: &str, new: bool, many: &[String]) -> bool {
    if !pins::valid_app_id(id) && steam::game_of(id).is_none() {
        return false;
    }
    let (id, name, many) = (id.to_string(), name.to_string(), many.to_vec());
    launch_in_background(move || {
        let running = if new { Vec::new() } else { winwatch::enum_tasks() };
        match opening(&windows_of(&running, &app_keys(&id), &name), new, &many) {
            Opening::Activate(hwnd) => winwatch::activate(hwnd),
            Opening::Launch if !pins::launch_app(&id) => log::debug(&format!("search app launch failed: {id}")),
            Opening::Launch => {}
        }
    })
}

/// False when it couldn't be opened.
fn open(t: &Target, name: &str, new: bool, many: &[String], engine: Engine) -> bool {
    unsafe {
        // What opens may come to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    match t {
        Target::App(id) => return open_app(id, name, new, many),
        Target::Window(h) => {
            // It may have closed since it was listed.
            if !winwatch::is_open(*h) {
                return false;
            }
            winwatch::activate(*h);
        }
        Target::File(path) => return pins::launch(path),
        Target::Page(address) => system::open(&pages::tool_path(address).unwrap_or_else(|| address.to_string())),
        Target::Web(words) => system::open(&format!("{}{}", engine.page(), url_encode(words))),
        Target::Site { address, .. } => system::open(address),
        // Copied or done by `run`, which has what is needed for it.
        Target::Answer(_) | Target::Do(_) => return false,
    }
    true
}

/// False when the clipboard couldn't be had.
fn copy_answer(answer: &str, hwnd: windows::Win32::Foundation::HWND) -> bool {
    match write(hwnd, Payload::Text(answer), false) {
        Ok(()) => true,
        Err(e) => {
            log::debug(&format!("copying the answer failed: {e}"));
            false
        }
    }
}

impl SearchPanel {
    pub fn new() -> Self {
        Self { field: Field::with_room(MOST_TYPED), wants_files: true, ..Self::default() }
    }

    /// The dock's own Search, also behind its Start.
    pub fn on_the_dock() -> Self {
        Self { place: Place::Dock, ..Self::new() }
    }

    /// Something is typed: results show, not what was opened before.
    pub fn is_typed(&self) -> bool {
        !self.shows_recent()
    }

    /// Nothing at all is in the field, not even a space.
    pub fn is_blank(&self) -> bool {
        self.field.text.is_empty()
    }

    pub fn typed_text(&self) -> &str {
        &self.field.text
    }

    /// Whether the files for what is typed have come: nothing more will.
    pub fn has_answered(&self) -> bool {
        self.answered == self.asked
    }

    /// Windows' search isn't there to be asked.
    pub fn finds_no_files(&self) -> bool {
        self.no_files
    }

    /// The apps that come first among equals (`Offers::near`).
    pub fn set_near(&mut self, near: HashSet<String>) {
        self.offers.near = near;
        self.refresh();
    }

    /// Icons chosen for the dock, by the keys of its buttons: sources, as
    /// `icon_pixels` reads them.
    pub fn set_own_icons(&mut self, all: HashMap<String, String>) {
        if all != self.own_icons {
            self.own_icons = all;
            if let Some(shell) = &self.shell {
                shell.own_icons(self.own_icons.clone());
            }
            self.forget_icons();
        }
    }

    fn forget_icons(&mut self) {
        self.icons.clear();
        self.pixels.clear();
        self.icons_asked.clear();
    }

    /// The device its icons were made with goes.
    pub fn put_away(&mut self) {
        self.icons.clear();
        self.is_away = true;
    }

    pub fn is_away(&self) -> bool {
        self.is_away
    }

    /// There is a new one: all of them on one sheet, before anything is drawn.
    pub fn bring_back(&mut self, dev: &RenderDevice) {
        self.is_away = false;
        self.icons.clear();
        if self.pixels.is_empty() {
            return;
        }
        let all: Vec<_> = self.pixels.values().map(|(w, h, px)| (*w, *h, px.as_slice())).collect();
        match together(dev, &all) {
            Ok(pics) => self.icons = self.pixels.keys().cloned().zip(pics).collect(),
            Err(e) => {
                log::debug(&format!("search icons are read again: {e}"));
                self.forget_icons();
            }
        }
    }

    /// When number `i` of what was opened before was (seconds since 1970).
    pub fn opened_at(&self, i: usize) -> u64 {
        self.recent.at(i)
    }

    /// Whether `f` is a window listed below its app.
    pub fn is_below(&self, f: &Found) -> bool {
        is_below(f)
    }

    /// How `f` reads in Start; `here`: it is the chosen one.
    pub fn row_of(&self, f: &Found, here: bool) -> Row {
        let folder = matches!(&f.target, Target::File(p) if self.folders.contains(p) || p.starts_with("shell:"));
        let kind = tr(kind_of(&f.target, folder));
        let (title, sub) = match &f.target {
            // A sum has its answer on top.
            Target::Answer(_) => (f.name.trim_start_matches("= ").to_string(), self.field.text.trim().to_string()),
            Target::Web(words) => (words.clone(), trf("Search with {}", &[&self.offers.engine.name()])),
            Target::Site { .. } => (f.shown_name().to_string(), tr("Open in the browser").to_string()),
            Target::Page(_) if f.detail == "Settings" => (f.shown_name().to_string(), tr("Windows settings").to_string()),
            Target::Page(_) | Target::File(_) => (f.shown_name().to_string(), f.shown_detail().to_string()),
            Target::Do(Command::Tab(_)) => (f.shown_name().to_string(), f.shown_detail().to_string()),
            Target::App(_) | Target::Window(_) | Target::Do(_) => (f.shown_name().to_string(), String::new()),
        };
        // What there is to say about it now.
        let said = match f.target {
            Target::Do(c) if here && self.armed.is_some_and(|a| a.what == c) => Some(tr("Press again to confirm")),
            _ if here && self.failed => Some(tr("Couldn't be opened")),
            _ => None,
        };
        Row { title, sub: said.map_or(sub, String::from), kind }
    }

    /// Everything Windows' Applications folder has; empty until it is read.
    pub fn apps(&self) -> &[AppItem] {
        &self.apps
    }

    pub fn recent(&self) -> &[Found] {
        self.recent.list()
    }

    /// The picture of an app or a file; asked for the first time, it comes
    /// a moment later as news.
    pub fn picture(&mut self, of: &str) -> Option<Picture> {
        if let Some(b) = self.icons.get(of) {
            return Some(b.clone());
        }
        if let Some(shell) = &self.shell
            && self.icons_asked.insert(of.to_string())
        {
            shell.icon(of, self.place.icon_px());
        }
        None
    }

    /// For pictures of the dock's Start: what the background would say.
    #[cfg(test)]
    pub fn filled(&mut self, apps: Vec<AppItem>, icons: Vec<(String, impl Into<Picture>)>, opened: &[Found]) {
        self.apps = apps;
        self.icons.extend(icons.into_iter().map(|(of, p)| (of, p.into())));
        opened.iter().rev().for_each(|f| self.recent.add(f));
        self.refresh();
    }

    /// The files Windows' search would find.
    #[cfg(test)]
    pub fn files_found(&mut self, paths: &[&str]) {
        self.files = paths.iter().map(|p| p.to_string()).collect();
    }

    /// The same for what else it can find.
    #[cfg(test)]
    pub fn offered(&mut self, offers: Offers) {
        self.offers = offers;
        self.refresh();
    }

    /// Nothing more comes for what is typed.
    #[cfg(test)]
    pub fn answered_now(&mut self) {
        self.answered = self.asked;
    }

    #[cfg(test)]
    pub fn typed(&mut self, text: &str) {
        self.field = Field::typed(text);
        self.look();
    }

    /// Asks what Start calls these pins (`News::Names`).
    pub fn ask_names(&self, of: Vec<String>) {
        if let Some(shell) = &self.shell {
            shell.names(of);
        }
    }

    /// Reads the apps again: one has just gone.
    pub fn read_apps(&self) {
        if let Some(shell) = &self.shell {
            shell.apps();
        }
    }

    /// Asks for a large picture (`News::Look`): of what is in a file, if there is
    /// one, or of its icon.
    pub fn ask_look(&self, of: &str, file: bool) {
        if let Some(shell) = &self.shell {
            shell.look(of, file);
        }
    }

    /// The app `id` is gone from this PC.
    pub fn forget_app(&mut self, id: &str) {
        self.apps.retain(|a| a.id != id);
        self.recent.forget(&Target::App(id.into()));
        self.refresh();
    }

    /// Keeps `f` as opened, for the next time.
    pub fn note_opened(&mut self, f: &Found) {
        self.recent.add(f);
        self.refresh();
    }

    pub fn forget_all(&mut self) {
        self.recent.clear();
        self.refresh();
    }

    pub fn forget_recent(&mut self, i: usize) {
        if let Some(f) = self.recent.list().get(i) {
            let target = f.target.clone();
            self.recent.forget(&target);
            self.refresh();
        }
    }

    /// What is typed goes into the field from now on.
    pub fn take_keyboard(&mut self, hwnd: windows::Win32::Foundation::HWND) {
        self.field.focus(hwnd);
    }

    /// Everything on show, and which of it Enter opens.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    pub fn chosen(&self) -> Option<&Found> {
        self.found.get(self.selected).filter(|_| self.is_typed())
    }

    pub fn chosen_at(&self) -> usize {
        self.selected
    }

    /// Whether the chosen app has a window already.
    pub fn is_open(&self, t: &Target) -> bool {
        self.is_running(t)
    }

    /// What stands behind a result's name.
    fn detail_of<'a>(&self, f: &'a Found, here: bool) -> &'a str {
        match f.target {
            Target::Do(c) if here && self.armed.is_some_and(|a| a.what == c) => tr("Press again to confirm"),
            _ if here && self.failed => tr("Couldn't be opened"),
            _ => f.shown_detail(),
        }
    }

    /// Empties the field: back to what was there before typing.
    pub fn clear_typed(&mut self) {
        self.field.text.clear();
        self.look();
    }

    /// The island shows what was opened before in two columns; Start has a list of
    /// its own.
    fn in_columns(&self) -> bool {
        self.place == Place::Island && self.shows_recent()
    }

    fn draw_field(&self, p: &mut Painter, bar: RectF, hits: &mut Vec<HitRegion>) {
        let inside = parts::field_box(p, bar, self.field.active(), Some(GLYPH_SEARCH));
        self.field.draw(p, inside, tr("Search apps, files and the web"), 14.0);
        hits.push(HitRegion { rect: bar, action: Action::Search(SearchAction::Focus), drag: false });
    }

    /// What was found, or opened before, in `list`.
    fn draw_list(&mut self, p: &mut Painter, list: RectF, hits: &mut Vec<HitRegion>) {
        if self.in_columns() && !self.found.is_empty() {
            self.rows = recent_fit(list.h - RECENT_HEAD).0;
            self.draw_recent(p, list, hits);
            return;
        }
        let row = ROW_H;
        self.rows = ((list.h / row).floor() as usize).max(1);
        if self.found.is_empty() {
            self.draw_hint(p, list);
            return;
        }
        let content = self.found.len() as f32 * row;
        self.room = list.h;
        if self.seen != self.selected {
            self.scroll = scroll_to_show(self.scroll, self.selected, list.h, row);
            self.seen = self.selected;
        }
        self.scroll = self.scroll.clamp(0.0, (content - list.h).max(0.0));
        crate::ui::scroll::report(list, self.scroll, content, false, 2.0 * row);
        let first = (self.scroll / row) as usize;
        let into = self.scroll - first as f32 * row;
        // A row half scrolled out is drawn and clicked only where it shows.
        p.push_clip(list);
        for (k, i) in (first..self.found.len()).take(self.rows + 2).enumerate() {
            let at = RectF { y: list.y + k as f32 * row - into, h: row, ..list };
            let before = hits.len();
            self.draw_row(p, at, i, hits);
            for h in &mut hits[before..] {
                let (top, bottom) = (h.rect.y.max(list.y), (h.rect.y + h.rect.h).min(list.y + list.h));
                h.rect = RectF { y: top, h: (bottom - top).max(0.0), ..h.rect };
            }
        }
        p.pop_clip();
    }

    /// Looks for what is typed now.
    pub fn look(&mut self) {
        self.asked += 1;
        self.hurried = None;
        // A path that is typed whole is looked at in any case.
        if self.wants_files || super::typed_path(&self.field.text).is_some() {
            if let Some(i) = &self.index {
                i.ask(self.asked, &self.field.text);
            }
        } else {
            self.answered = self.asked;
        }
        // Until the new files are there, the old ones that still fit stay.
        let text = self.field.text.clone();
        self.files.retain(|p| super::score(super::split_path(p).0, &text).is_some());
        self.selected = 0;
        self.web_meant = false;
        self.armed = None;
        self.refresh();
    }

    fn refresh(&mut self) {
        self.failed = false;
        // The same result stays selected when better ones come in above it: one
        // that was gone to, or that is about to be asked for the second time.
        let was = self.found.get(self.selected).filter(|_| self.selected > 0 || self.armed.is_some()).cloned();
        self.found = if self.shows_recent() { self.recent.list().to_vec() } else { self.results() };
        self.selected = was.and_then(|w| self.found.iter().position(|f| *f == w)).unwrap_or(0);
        // Draw brings the selected one into view.
        self.seen = usize::MAX;
        self.want_windows();
        self.want_icons();
    }

    fn results(&self) -> Vec<Found> {
        with_windows(rank_with(&self.apps, &self.files, &self.field.text, &self.offers, crate::i18n::current()), &self.windows)
    }

    /// Asks which windows the apps found have open, once for each app while
    /// Search is open.
    fn want_windows(&mut self) {
        let Some(shell) = self.shell.as_ref().filter(|_| !self.shows_recent()) else { return };
        let mut ask = Vec::new();
        for f in &self.found {
            if let Target::App(id) = &f.target
                && self.windows_asked.insert(id.clone())
            {
                ask.push(AppItem { name: f.name.clone(), id: id.clone() });
            }
        }
        if !ask.is_empty() {
            shell.windows(ask, &self.many);
        }
    }

    fn forget_windows(&mut self) {
        self.windows.clear();
        self.windows_asked.clear();
    }

    fn is_running(&self, t: &Target) -> bool {
        matches!(t, Target::App(id) if self.windows.get(id).is_some_and(|o| o.running))
    }

    /// Nothing is typed.
    fn shows_recent(&self) -> bool {
        self.field.text.trim().is_empty()
    }

    fn want_icons(&mut self) {
        if self.icons.len() > self.place.most_icons() {
            self.forget_icons();
        }
        let Some(shell) = &self.shell else { return };
        for of in self.found.iter().filter_map(|f| icon_of(&f.target)) {
            if self.icons_asked.insert(of.clone()) {
                shell.icon(&of, self.place.icon_px());
            }
        }
    }

    /// Opens or does result `i`. `press`: which press of Enter asks for it, none
    /// for a click.
    fn run(&mut self, i: usize, show: bool, press: Option<bool>, ctx: &Ctx) {
        let Some(f) = self.found.get(i).cloned() else { return };
        if let Target::Do(c) = f.target {
            return self.command(i, c, press, ctx.tx);
        }
        let opened = match &f.target {
            Target::File(path) if show => {
                show_in_folder(path);
                true
            }
            Target::Answer(answer) => copy_answer(answer, ctx.hwnd),
            t => open(t, &f.name, show, &self.many, self.offers.engine),
        };
        self.selected = i;
        self.failed = !opened;
        if opened {
            // A window is gone by the next time: its app is kept.
            if let Some(kept) = self.found[..=i].iter().rev().find(|f| !is_below(f)).cloned() {
                self.recent.add(&kept);
            }
            self.leave(&f.target, ctx.tx);
        }
    }

    /// `opened` is on its way: Search closes, and the keyboard goes there, not
    /// back to the window before.
    fn leave(&mut self, opened: &Target, tx: &EventSender) {
        self.field.let_go();
        if !matches!(opened, Target::Answer(_)) {
            tx.send(AppEvent::Opening { app: matches!(opened, Target::App(_)).then(|| icon_of(opened)).flatten() });
        }
        tx.send(self.place.done());
    }

    /// Does `c`, or marks it when it has to be asked for twice.
    fn command(&mut self, i: usize, c: Command, press: Option<bool>, tx: &EventSender) {
        self.selected = i;
        let now = Instant::now();
        let double = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let sure = self.armed.take().is_some_and(|a| a.again(c, press, now, double));
        if c.asks_twice() && !sure {
            // Pressed in the middle of a double click, it is still the first time.
            self.armed = Some(Armed { what: c, press, at: now });
            return;
        }
        // Settings has the keyboard from now on; otherwise it goes back.
        if c == Command::Settings {
            self.field.let_go();
        }
        for e in c.events(self.place.done()) {
            tx.send(e);
        }
    }

    /// The chosen app as administrator, with what its shortcut gives it; false
    /// when that isn't possible.
    fn run_as_admin(&mut self, ctx: &Ctx) -> bool {
        let Some(f) = self.found.get(self.selected).cloned() else { return false };
        let Some(entry) = icon_of(&f.target).filter(|e| matches!(f.target, Target::App(_)) && pins::can_run_as_admin(e)) else { return false };
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        pins::launch_as_admin(&entry);
        self.recent.add(&f);
        self.leave(&f.target, ctx.tx);
        true
    }

    /// Enter: the selected result. The web row only when it was gone to: it
    /// may be there alone because the files haven't come yet, and a file's
    /// name is nobody else's business.
    fn enter(&mut self, show: bool, ctx: &Ctx) {
        if self.waits_for_word() {
            self.web_meant = true;
        } else {
            self.run(self.selected, show, Some(enter_press()), ctx);
        }
    }

    /// Enter in Start: what is framed opens at once. Only a question for the web
    /// waits a moment, as long as a file may still come that was meant.
    pub fn press_enter(&mut self, how: Enter, ctx: &Ctx) {
        let on_the_web = matches!(self.chosen().map(|f| &f.target), Some(Target::Web(_)));
        if on_the_web && !self.has_answered() && self.index.is_some() {
            let asked = self.asked;
            self.hurried = Some(asked);
            let tx = ctx.tx.clone();
            std::thread::spawn(move || {
                std::thread::sleep(FILES_IN);
                tx.send(AppEvent::DockSearch(News::Waited(asked)));
            });
            return;
        }
        match how {
            Enter::Other if self.run_as_admin(ctx) => {}
            how => self.run(self.selected, how == Enter::Other, Some(enter_press()), ctx),
        }
    }

    /// Files have come for question `asked`, or it has waited long enough: Enter
    /// means what is on top now.
    fn answer_enter(&mut self, asked: u64, ctx: &Ctx) {
        if self.hurried.take_if(|h| *h == asked).is_some() {
            self.run(self.selected, false, None, ctx);
        }
    }

    /// The web row (or a page that may not be meant) is selected only for want
    /// of others.
    fn waits_for_word(&self) -> bool {
        !self.web_meant && self.found.get(self.selected).is_some_and(|f| matches!(f.target, Target::Web(_) | Target::Site { sure: false, .. }))
    }

    /// How a row lights up, and the frame around the one Enter is for, which glides
    /// from one to the next.
    fn mark_row(&self, p: &mut Painter, r: RectF, here: bool) {
        let place = RectF { y: r.y + 1.5, h: (r.h - 3.0).max(1.0), ..r };
        p.light_as(place, ROW_R);
        if here {
            p.ring(place, ROW_R);
        }
    }

    fn draw_row(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let f = &self.found[i];
        let here = i == self.selected && !self.waits_for_word();
        self.mark_row(p, r, here);
        let inner = if is_below(f) { RectF { x: r.x + WINDOW_IN, w: r.w - WINDOW_IN, ..r } } else { r };
        let x = self.draw_icon(p, inner, f);
        hits.push(HitRegion { rect: r, action: Action::Search(SearchAction::Open(i)), drag: false });
        let mut right = r.x + r.w - 10.0;
        let button = match f.target {
            Target::File(_) if here => Some((GLYPH_FOLDER, 13.0)),
            _ => self.is_running(&f.target).then_some((GLYPH_NEW, 11.0)),
        };
        if let Some((glyph, size)) = button {
            let b = RectF { x: right - SHOW_W + 4.0, y: r.y, w: SHOW_W, h: r.h };
            p.light_as(RectF { y: b.y + (b.h - b.w) / 2.0, h: b.w, ..b }, b.w / 2.0);
            p.icon(glyph, b, size, theme.dim());
            hits.push(HitRegion { rect: b, action: Action::Search(SearchAction::Show(i)), drag: false });
            right = b.x - 4.0;
        }
        let name_st = TextStyle { size: 13.0, weight: if here { 600 } else { 400 }, color: theme.text, ..TextStyle::default() };
        let detail = self.detail_of(f, here);
        let st = TextStyle { size: 11.5, color: theme.dim(), align: Align::Right, ..TextStyle::default() };
        // A folder may be cut; what a thing is reads whole.
        let kept = if matches!(f.target, Target::File(_)) { 60.0 } else { p.text_width(detail, &st).ceil().min(DETAIL_W) + 14.0 };
        let name_w = if f.detail.is_empty() { right - x } else { (right - x - DETAIL_W).max(120.0).max((p.text_width(f.shown_name(), &name_st) + 2.0).min(right - x - kept)) };
        p.text(f.shown_name(), RectF { x, y: r.y, w: name_w, h: r.h }, &name_st);
        let dx = x + name_w + 10.0;
        if !detail.is_empty() && right > dx {
            p.text(detail, RectF { x: dx, y: r.y, w: right - dx, h: r.h }, &st);
        }
    }

    fn draw_recent(&self, p: &mut Painter, list: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let head = RectF { x: list.x + 9.0, w: list.w - 18.0, h: RECENT_HEAD, ..list };
        let st = TextStyle { size: 11.5, weight: 600, color: theme.dim(), ..TextStyle::default() };
        p.text(tr("Recent"), head, &st);
        p.text(tr("Clear"), head, &TextStyle { align: Align::Right, ..st });
        let clear_w = p.text_width(tr("Clear"), &st).ceil() + 18.0;
        let clear = RectF { x: head.x + head.w - clear_w + 9.0, w: clear_w, ..head };
        hits.push(HitRegion { rect: clear, action: Action::Search(SearchAction::ForgetAll), drag: false });
        let w = (list.w - COLUMN_GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
        let (_, row_h) = recent_fit(list.h - RECENT_HEAD);
        for i in 0..self.found.len().min(self.rows * COLUMNS) {
            let (column, row) = (i / self.rows, i % self.rows);
            let r = RectF { x: list.x + column as f32 * (w + COLUMN_GAP), y: list.y + RECENT_HEAD + row as f32 * row_h, w, h: row_h };
            self.draw_recent_row(p, r, i, hits);
        }
    }

    fn draw_recent_row(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let f = &self.found[i];
        let here = i == self.selected && !self.waits_for_word();
        self.mark_row(p, r, here);
        let x = self.draw_icon(p, r, f);
        let forget = RectF { x: r.x + r.w - FORGET_W - 4.0, w: FORGET_W, ..r };
        p.icon(GLYPH_FORGET, forget, 9.0, theme.dim());
        let st = TextStyle { size: 13.0, color: theme.text, ..TextStyle::default() };
        let name = if here && self.failed { tr("Couldn't be opened") } else { f.shown_name() };
        p.text(name, RectF { x, w: forget.x - x - 4.0, ..r }, &st);
        hits.push(HitRegion { rect: r, action: Action::Search(SearchAction::Open(i)), drag: false });
        hits.push(HitRegion { rect: forget, action: Action::Search(SearchAction::Forget(i)), drag: false });
    }

    /// Draws a row's icon; where its name starts.
    fn draw_icon(&self, p: &mut Painter, r: RectF, f: &Found) -> f32 {
        let icon = RectF { x: r.x + 9.0, y: r.y + (r.h - ICON) / 2.0, w: ICON, h: ICON };
        let color = p.theme.dim();
        match icon_of(&f.target).and_then(|of| self.icons.get(&of)) {
            Some(pic) => p.picture(pic, icon, false),
            None if matches!(f.target, Target::App(_)) => parts::letter(p, icon, f.shown_name()),
            None => p.icon(glyph_of(&f.target), icon, 14.0, color),
        }
        icon.x + ICON + 10.0
    }

    fn draw_hint(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let st = TextStyle { size: 12.5, color: theme.dim(), align: Align::Center, ..TextStyle::default() };
        let y = r.y + r.h / 2.0 - 22.0;
        p.text(tr("Apps, Windows settings and your files, by name"), RectF { y, h: 20.0, ..r }, &st);
        let keys = if self.no_files { tr("Windows' search isn't running, so files are left out") } else { tr("Enter opens  ·  Ctrl+Enter shows the folder  ·  Esc closes") };
        p.text(keys, RectF { y: y + 22.0, h: 20.0, ..r }, &TextStyle { size: 11.5, ..st });
    }
}

impl Panel for SearchPanel {
    fn id(&self) -> PanelId {
        PanelId::Search
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let new = self.shell.is_none();
        let shell = self.shell.get_or_insert_with(|| Shell::start(ctx.tx.clone(), self.place.tell()));
        if new && !self.own_icons.is_empty() {
            shell.own_icons(self.own_icons.clone());
        }
        // Apps may have been installed since; the old list serves meanwhile.
        shell.apps();
        shell.titles();
        self.is_on = true;
        self.armed = None;
        self.offers = offers(ctx.cfg);
        self.many = ctx.cfg.search.new_window.clone();
        self.wants_files = ctx.cfg.search.files;
        self.forget_windows();
        self.index.get_or_insert_with(|| Files::start(ctx.tx.clone(), self.place.tell()));
        if !self.recent.is_loaded() {
            self.recent = Recent::load(data_dir().join(self.place.history()));
        }
        self.refresh();
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.field.release();
        self.field.text.clear();
        self.hurried = None;
        self.files.clear();
        self.folders.clear();
        self.found.clear();
        self.forget_windows();
        // The titles say what somebody works on: they don't stay.
        self.offers.titles = Vec::new();
        self.offers.near = HashSet::new();
        self.is_on = false;
        self.armed = None;
        self.selected = 0;
        self.scroll = 0.0;
        self.seen = 0;
        // Answers still on their way are for a search that is over.
        self.asked += 1;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.draw_field(p, RectF { h: FIELD_H, ..area }, hits);
        self.draw_list(p, RectF { y: area.y + FIELD_H + FIELD_GAP, h: area.h - FIELD_H - FIELD_GAP, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Search(a) = a else { return false };
        match a {
            SearchAction::Focus => self.field.focus(ctx.hwnd),
            SearchAction::Open(i) => self.run(*i, false, None, ctx),
            SearchAction::Show(i) => self.run(*i, true, None, ctx),
            SearchAction::Forget(i) => {
                if let Some(f) = self.found.get(*i) {
                    self.recent.forget(&f.target);
                    self.refresh();
                }
            }
            SearchAction::ForgetAll => {
                self.recent.clear();
                self.refresh();
            }
        }
        true
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.field)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if std::mem::take(&mut self.done_as_key) && matches!(c, '\r' | '\n') {
            return false;
        }
        match c {
            '\r' => self.enter(false, ctx),
            // Ctrl+Enter.
            '\n' => self.enter(true, ctx),
            '\u{1b}' if self.field.text.is_empty() => ctx.tx.send(self.place.done()),
            _ => {
                let (before, chosen) = (self.field.text.clone(), self.field.all_selected());
                self.field.on_char(c, ctx.hwnd);
                if self.field.text == before {
                    // Ctrl+A only marks the text: a redraw, no new search.
                    return self.field.all_selected() != chosen;
                }
                self.look();
            }
        }
        true
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        // Ctrl+Shift+Enter gives no character, on most keyboards.
        self.done_as_key = key == VK_RETURN && is_down(VK_CONTROL) && is_down(VK_SHIFT);
        if self.done_as_key {
            return self.run_as_admin(ctx);
        }
        // Mirrored, the next column is to the left.
        let key = match key {
            VK_LEFT if crate::i18n::rtl() => VK_RIGHT,
            VK_RIGHT if crate::i18n::rtl() => VK_LEFT,
            other => other,
        };
        if self.place == Place::Dock {
            let Some(to) = moved_round(self.selected, key, DOCK_PAGE, self.found.len()) else { return false };
            self.selected = to;
            (self.failed, self.armed) = (false, None);
            return true;
        }
        let to = if self.in_columns() { moved_across(self.selected, key, self.rows, self.found.len()) } else { moved(self.selected, key, self.rows, self.found.len()) };
        let Some(to) = to else { return false };
        self.selected = to;
        (self.web_meant, self.failed, self.armed) = (true, false, None);
        true
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn soft_ends(&self) -> bool {
        true
    }

    /// The list glides, and the selection stays among the rows on view.
    fn set_scroll(&mut self, offset: f32) {
        self.scroll = offset;
        if self.found.is_empty() {
            return;
        }
        let (first, last) = whole_rows(offset, self.room, ROW_H);
        let to = self.selected.clamp(first, last.min(self.found.len() - 1));
        if to != self.selected {
            self.selected = to;
            (self.web_meant, self.failed) = (true, false);
        }
        self.seen = self.selected;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        // Without animations the wheel moves the selection, a row a notch.
        let key = if delta > 0 { VK_UP } else { VK_DOWN };
        let to = moved(self.selected, key, self.rows, self.found.len());
        let changed = to.is_some_and(|t| t != self.selected);
        self.selected = to.unwrap_or(self.selected);
        if changed {
            (self.web_meant, self.failed) = (true, false);
        }
        changed
    }

    fn holds_open(&self) -> bool {
        self.field.has_keyboard()
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let news = match (self.place, e) {
            (Place::Island, AppEvent::Search(n)) | (Place::Dock, AppEvent::DockSearch(n)) => n,
            _ => return false,
        };
        match news {
            News::Apps(list) => {
                self.apps = list.clone();
                self.refresh();
            }
            News::Files { asked, paths, folders } => {
                if *asked != self.asked {
                    return false;
                }
                self.answered = *asked;
                self.no_files = paths.is_none();
                self.files = paths.clone().unwrap_or_default();
                self.folders = folders.iter().cloned().collect();
                self.refresh();
                self.answer_enter(*asked, ctx);
            }
            News::Waited(asked) => self.answer_enter(*asked, ctx),
            News::Windows(list) => {
                // Ones asked for before Search closed are out of date.
                self.windows.extend(list.iter().filter(|(id, _)| self.windows_asked.contains(id)).cloned());
                self.refresh();
            }
            // For Start, which asked.
            News::Names(_) | News::Account { .. } | News::Look { .. } | News::Documents(_) | News::Removal { .. } | News::Stays(_) => return false,
            News::Titles(list) => {
                if !self.is_on {
                    return false;
                }
                self.offers.titles = list.clone();
                self.refresh();
            }
            News::Icons(all) => {
                if self.place == Place::Dock {
                    self.pixels.extend(all.iter().map(|i| (i.of.clone(), (i.size.0, i.size.1, i.pixels.clone()))));
                }
                // They came late: the next time they are there (`bring_back`).
                if self.is_away {
                    return false;
                }
                let pixels: Vec<_> = all.iter().map(|i| (i.size.0, i.size.1, i.pixels.as_slice())).collect();
                match together(ctx.dev, &pixels) {
                    Ok(pics) => self.icons.extend(all.iter().map(|i| i.of.clone()).zip(pics)),
                    Err(e) => log::debug(&format!("search icons failed: {e}")),
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_of_start_come_back_with_another_device_and_none_is_missing() {
        use windows::Win32::Foundation::HWND;
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let (tx, _rx) = EventSender::new(HWND::default());
        let cfg = crate::config::Config::default();
        let mut s = SearchPanel::on_the_dock();
        let news = |s: &mut SearchPanel, dev: &RenderDevice, of: &str, side: u32| {
            let icon = super::super::IconRead { of: of.into(), size: (side, side), pixels: vec![7; (side * side * 4) as usize] };
            let e = s.place.tell()(News::Icons(vec![icon]));
            s.on_event(&e, &mut Ctx { cfg: &cfg, tx: &tx, hwnd: HWND::default(), dev })
        };
        let first = dev.own();
        s.bring_back(&first);
        assert!(s.icons.is_empty() && news(&mut s, &first, "a", 64) && news(&mut s, &first, "b", 48));
        s.put_away();
        drop(first);
        assert!(s.icons.is_empty());
        assert!(!news(&mut s, &dev, "late", 64), "nothing is made with the dock's device");
        assert!(s.icons.is_empty());
        let next = dev.own();
        s.bring_back(&next);
        let size = |of: &str| s.icons[of].at.map(|r| (r.w, r.h));
        assert_eq!((s.icons.len(), size("a"), size("b"), size("late")), (3, Some((64.0, 64.0)), Some((48.0, 48.0)), Some((64.0, 64.0))));
        assert!(s.icons["a"].on == s.icons["late"].on, "one sheet for all");
        // The island's own has none to bring back.
        let mut island = SearchPanel::new();
        news(&mut island, &dev, "a", 32);
        assert!(island.pixels.is_empty() && island.icons.len() == 1);
    }

    #[test]
    fn the_docks_search_has_a_history_of_its_own() {
        assert_ne!(Place::Island.history(), Place::Dock.history());
        assert!(matches!(Place::Island.tell()(News::Apps(Vec::new())), AppEvent::Search(_)));
        assert!(matches!(Place::Dock.tell()(News::Apps(Vec::new())), AppEvent::DockSearch(_)));
        assert!(matches!(Place::Dock.done(), AppEvent::CloseDockSearch));
        assert!(matches!(Place::Island.done(), AppEvent::CloseIsland));
    }

    #[test]
    fn a_long_path_fits_in_the_field_whole() {
        let path = format!("C:/{}report.pdf", "a long folder name/".repeat(12));
        let mut s = SearchPanel::new();
        assert!(s.field.paste(&path));
        assert_eq!(s.field.text, path);
    }

    #[test]
    fn recent_fits_five_rows_at_the_default_height_and_fills_the_list() {
        // The island's default open height (260) less the tabs, margins,
        // search field and the "Recent" line.
        let room = 260.0 - 40.0 - 6.0 - 16.0 - FIELD_H - FIELD_GAP - RECENT_HEAD;
        let (rows, h) = recent_fit(room);
        assert_eq!(rows, 5);
        assert!((rows as f32 * h - room).abs() < 0.01, "no gap under the last row");
        assert_eq!(recent_fit(10.0).0, 1, "always one row");
    }

    #[test]
    fn the_selected_row_is_always_on_view() {
        // Rows are 30 high and the list shows 90 (three rows).
        assert_eq!(scroll_to_show(0.0, 0, 90.0, 30.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 2, 90.0, 30.0), 0.0);
        assert_eq!(scroll_to_show(0.0, 5, 90.0, 30.0), 90.0);
        assert_eq!(scroll_to_show(120.0, 1, 90.0, 30.0), 30.0);
        assert_eq!(scroll_to_show(30.0, 2, 90.0, 30.0), 30.0);
        assert_eq!(whole_rows(0.0, 90.0, 30.0), (0, 2));
        assert_eq!(whole_rows(45.0, 90.0, 30.0), (2, 3));
        // The dock's rows are taller.
        assert_eq!(whole_rows(46.0, 92.0, 46.0), (1, 2));
        // At 125% a row is 57.5 pixels, and the list stops at the 58th.
        assert_eq!(whole_rows(46.4, 92.0, 46.0), (1, 2));
        assert_eq!(whole_rows(45.6, 92.0, 46.0), (1, 2));
    }

    #[test]
    fn keys_move_the_selection_and_stop_at_the_ends() {
        assert_eq!(moved(0, VK_DOWN, 5, 3), Some(1));
        assert_eq!(moved(2, VK_DOWN, 5, 3), Some(2));
        assert_eq!(moved(0, VK_UP, 5, 3), Some(0));
        assert_eq!(moved(1, VK_NEXT, 5, 12), Some(6));
        assert_eq!(moved(0, VK_DOWN, 5, 0), None);
        assert_eq!(moved(0, VIRTUAL_KEY(0x41), 5, 3), None);
        // In Start they go round, but a page stops there.
        assert_eq!((moved_round(0, VK_UP, 5, 3), moved_round(2, VK_DOWN, 5, 3)), (Some(2), Some(0)));
        assert_eq!((moved_round(1, VK_UP, 5, 3), moved_round(1, VK_NEXT, 5, 3), moved_round(0, VK_PRIOR, 5, 3)), (Some(0), Some(2), Some(0)));
        assert_eq!((moved_round(0, VK_UP, 5, 0), moved_round(0, VK_DOWN, 5, 0)), (None, None));
    }

    #[test]
    fn left_and_right_go_to_the_other_column_if_there_is_a_row() {
        assert_eq!(moved_across(1, VK_RIGHT, 5, 10), Some(6));
        assert_eq!(moved_across(6, VK_LEFT, 5, 10), Some(1));
        assert_eq!(moved_across(3, VK_RIGHT, 5, 7), Some(3));
        assert_eq!(moved_across(1, VK_LEFT, 5, 7), Some(1));
        assert_eq!(moved_across(4, VK_DOWN, 5, 7), Some(5));
    }

    fn opened(names: &[&str]) -> SearchPanel {
        let mut s = SearchPanel::new();
        for n in names.iter().rev() {
            s.recent.add(&Found { name: n.to_string(), detail: String::new(), target: Target::File(format!("D:\\{n}")) });
        }
        s.refresh();
        s
    }

    #[test]
    fn what_was_opened_shows_until_something_is_typed() {
        let mut s = opened(&["b.txt", "a.txt"]);
        assert_eq!(s.found.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b.txt", "a.txt"]);
        s.field.text = "bluetooth".into();
        s.look();
        assert!(s.found.iter().all(|f| f.name != "b.txt"));
        s.field.text.clear();
        s.look();
        assert_eq!(s.found.len(), 2);
    }

    /// Run with NP_SHOTS set to look at it.
    #[test]
    fn ten_fit_and_each_can_be_opened_or_taken_off() {
        let names = ["Holiday plan.docx", "A file with quite a long name that has to be cut somewhere.pdf", "Budget.xlsx", "Photos", "Song.mp3", "Notes.txt", "Invoice.pdf", "Report.docx", "Slides.pptx", "Plan.png"];
        let mut s = opened(&names);
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("search-recent", 528, 198, |p| s.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 }, &mut hits));
        let has = |a: SearchAction| hits.iter().any(|h| matches!(&h.action, Action::Search(b) if *b == a));
        assert!(has(SearchAction::Open(9)) && has(SearchAction::Forget(9)) && has(SearchAction::ForgetAll));
        assert!(hits.iter().all(|h| h.rect.y + h.rect.h <= 198.0));
    }

    #[test]
    fn the_web_row_is_only_meant_when_gone_to() {
        let mut s = SearchPanel::new();
        s.field.text = "my salary".into();
        s.look();
        assert!(s.found.len() == 1 && s.waits_for_word());
        s.web_meant = true;
        assert!(!s.waits_for_word());
        // Typing on takes it back; a file needs no second word.
        s.look();
        assert!(s.waits_for_word());
        s.files = vec!["D:\\my salary.xlsx".into()];
        s.refresh();
        assert!(!s.waits_for_word());
    }

    /// What a panel would be told, without a program that does it.
    fn events() -> (EventSender, std::sync::mpsc::Receiver<AppEvent>) {
        EventSender::new(windows::Win32::Foundation::HWND::default())
    }

    fn with_commands(text: &str) -> SearchPanel {
        let mut s = SearchPanel::on_the_dock();
        s.offered(Offers { commands: true, can: power::Can { sleep: true, standby: false, hibernate: false }, tabs: vec![PanelId::Notes], timer: true, focus_ms: 1_500_000, ..Offers::default() });
        s.typed(text);
        s
    }

    #[test]
    fn shutting_down_wants_enter_twice() {
        use power::Power;
        let (tx, rx) = events();
        let mut s = with_commands("shut down");
        let c = Command::Power(Power::ShutDown);
        assert_eq!(s.found[0].target, Target::Do(c));
        s.command(0, c, Some(true), &tx);
        assert!(rx.try_recv().is_err(), "the first only marks it");
        assert_eq!(s.detail_of(&s.found[0], true), "Press again to confirm");
        // Enter held down is still the same press.
        s.command(0, c, Some(true), &tx);
        assert!(rx.try_recv().is_err());
        s.command(0, c, Some(false), &tx);
        assert!(matches!(rx.try_recv(), Ok(AppEvent::CloseDockSearch)));
        assert!(matches!(rx.try_recv(), Ok(AppEvent::Power(Power::ShutDown))), "only told: nothing here does it");
        // What comes in above it meanwhile isn't what the second Enter means.
        s.command(0, c, Some(true), &tx);
        s.apps = vec![AppItem { name: "Shut down".into(), id: "x".into() }];
        s.refresh();
        assert!(matches!(s.found[0].target, Target::App(_)) && s.chosen().is_some_and(|f| f.target == Target::Do(c)));
        s.apps.clear();
        // Something else typed, or gone to, and it has to be said anew.
        s.command(0, c, Some(true), &tx);
        s.typed("restart");
        s.command(0, Command::Power(Power::Restart), Some(false), &tx);
        assert!(rx.try_recv().is_err());
        s.armed = None;
        s.command(0, c, None, &tx);
        s.command(0, c, None, &tx);
        assert!(rx.try_recv().is_err(), "a double click is one click");
    }

    #[test]
    fn what_loses_nothing_is_done_at_once() {
        let (tx, rx) = events();
        let mut s = with_commands("timer 10");
        s.command(0, Command::Timer(600_000), Some(true), &tx);
        assert!(matches!(rx.try_recv(), Ok(AppEvent::CloseDockSearch)));
        assert!(matches!(rx.try_recv(), Ok(AppEvent::StartTimer { ms: 600_000, focus: false })));
        assert!(s.recent.list().is_empty());
    }

    #[test]
    fn a_page_that_may_not_be_meant_has_to_be_gone_to() {
        let mut s = SearchPanel::new();
        s.typed("main.rs");
        assert!(matches!(s.found[..], [Found { target: Target::Web(_), .. }, Found { target: Target::Site { sure: false, .. }, .. }]) && s.waits_for_word());
        s.selected = 1;
        assert!(s.waits_for_word(), "it is gone to with the arrow keys only");
        s.typed("docs.rs/windows");
        assert!(matches!(s.found[0].target, Target::Site { sure: true, .. }) && !s.waits_for_word());
    }

    #[test]
    fn a_question_waits_for_files_that_are_still_on_their_way() {
        let dev = {
            let _queue = crate::ui_thread().unwrap();
            crate::render::device::RenderDevice::new().unwrap()
        };
        let (tx, _rx) = events();
        let cfg = Config::default();
        let ctx = Ctx { cfg: &cfg, tx: &tx, hwnd: windows::Win32::Foundation::HWND::default(), dev: &dev };
        let mut s = SearchPanel::on_the_dock();
        // Nobody looks for files in a test: the question is only noted.
        s.hurried = Some(7);
        s.answer_enter(6, &ctx);
        assert_eq!(s.hurried, Some(7), "an answer to what was typed before");
        s.typed("my salary");
        assert_eq!(s.hurried, None, "typing on takes Enter back");
        assert!(!s.has_answered());
        // Without the index there is nothing to wait for.
        s.wants_files = false;
        s.typed("my salary 2");
        assert!(s.has_answered());
        s.typed("C:\\my salary.txt");
        assert!(!s.has_answered(), "a path is looked at all the same");
    }

    #[test]
    fn a_row_says_what_it_is_and_where() {
        let mut s = with_commands("2+3");
        let row = |s: &SearchPanel, i: usize| s.row_of(&s.found[i], true);
        assert_eq!(row(&s, 0), Row { title: "5".into(), sub: "2+3".into(), kind: "Result" });
        s.typed("lofi beats");
        assert_eq!(row(&s, 0), Row { title: "lofi beats".into(), sub: trf("Search with {}", &[&s.offers.engine.name()]), kind: "Web" });
        s.apps = vec![AppItem { name: "Notes".into(), id: "Maker.Notes_1!App".into() }];
        s.files = vec!["D:\\Papers\\notes".into(), "D:\\Papers\\notes.txt".into()];
        s.folders = ["D:\\Papers\\notes".to_string()].into();
        s.field = Field::typed("notes");
        s.refresh();
        let of = |s: &SearchPanel, t: &str| s.found.iter().map(|f| s.row_of(f, false)).filter(|r| r.kind == t).map(|r| (r.title, r.sub)).collect::<Vec<_>>();
        assert_eq!(of(&s, "App"), [("Notes".to_string(), String::new())]);
        assert_eq!(of(&s, "Folder"), [("notes".to_string(), "D:\\Papers".to_string())]);
        assert_eq!(of(&s, "File"), [("notes.txt".to_string(), "D:\\Papers".to_string())]);
        assert_eq!(of(&s, "Command"), [("Notes".to_string(), "Tab on the island".to_string())]);
        // What was asked for once says so where it stands.
        s.typed("shut down");
        s.command(0, Command::Power(power::Power::ShutDown), Some(true), &events().0);
        assert_eq!(row(&s, 0).sub, "Press again to confirm");
    }

    #[test]
    fn titles_of_windows_are_kept_only_while_search_is_open() {
        let mut s = SearchPanel::new();
        s.offers.titles = vec![(7, "Budget 2026 - Excel".into())];
        s.typed("budget");
        assert_eq!(s.found[0].target, Target::Window(7));
        assert!(!is_below(&s.found[0]), "it has a row of its own");
        assert!(!s.is_on, "a late answer finds it closed");
    }

    #[test]
    fn typing_finds_at_once_and_late_answers_are_dropped() {
        let mut s = SearchPanel::new();
        s.apps = vec![AppItem { name: "Notepad".into(), id: "n".into() }];
        s.field.text = "note".into();
        s.look();
        assert_eq!(s.found[0].name, "Notepad");
        s.files = vec!["D:\\notes.txt".into(), "D:\\other.txt".into()];
        s.look();
        assert_eq!(s.files, ["D:\\notes.txt"]);
        assert_eq!(s.asked, 2);
    }

    /// Run with NP_SHOTS set to look at it.
    #[test]
    fn a_running_app_lists_its_windows_and_offers_a_new_one() {
        let mut s = SearchPanel::new();
        s.apps = vec![AppItem { name: "Visual Studio Code".into(), id: "code".into() }, AppItem { name: "Visual Studio".into(), id: "vs".into() }];
        s.windows.insert("code".into(), Open { running: true, listed: vec![(7, "main.rs - Halong".into()), (8, String::new())] });
        s.field.text = "visual".into();
        s.look();
        let at = s.found.iter().position(|f| f.target == Target::App("code".into())).unwrap();
        assert_eq!(s.found[at + 1].target, Target::Window(7));
        assert_eq!((s.selected, s.found.len()), (0, 5), "two apps, two windows and the web");
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("search-windows", 528, 198, |p| s.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 }, &mut hits));
        let plus = |i| hits.iter().any(|h| matches!(h.action, Action::Search(SearchAction::Show(n)) if n == i));
        assert!(plus(at) && !plus(at + 1) && !plus(if at == 0 { 3 } else { 0 }), "only the app that runs");
    }

    /// The island's rows are narrow: what is new in them, in both themes and in
    /// Vietnamese.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_search_on_the_island() {
        use crate::i18n::{Lang, set};
        set(Lang::Vi);
        for theme in ["glass", "light"] {
            for (name, text) in [("again", "tat may"), ("timer", "hen gio 1 tieng ruoi"), ("window", "budget"), ("tab", "ghi chu"), ("file", "main.rs")] {
                let mut s = with_commands(text);
                s.place = Place::Island;
                s.offers.titles = vec![(7, "Budget 2026 with a title that goes on and on for quite a while - Excel".into())];
                s.apps = vec![AppItem { name: "Budget Hero".into(), id: "steam://rungameid/400".into() }];
                s.typed(text);
                if let Target::Do(c) = s.found[0].target {
                    s.command(0, c, None, &events().0);
                }
                let looks: &'static crate::config::Theme = Box::leak(Box::new(Config::default().themes[theme].clone()));
                crate::ui::painter::shot::take(&format!("island-{name}-{theme}"), 528, 198, |p| {
                    p.theme = looks;
                    let all = RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 };
                    p.round_rect(all, 0.0, crate::config::Rgba(looks.tint.0, looks.tint.1, looks.tint.2, 0xFF));
                    s.draw(p, all.inset(8.0), &mut Vec::new());
                    if let Some((r, q)) = p.take_ring() {
                        p.round_rect_stroke(r, q, crate::render::marks::RING, looks.accent);
                    }
                });
            }
        }
        set(Lang::En);
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_search() {
        let mut s = opened(&["Holiday plan.docx", "Budget.xlsx", "Photos", "Evening.mp3", "Notes.txt", "Invoice.pdf", "Report.docx", "Slides.pptx"]);
        crate::ui::painter::shot::tab(PanelId::Search, |p, area, hits| s.draw(p, area, hits));
    }
}
