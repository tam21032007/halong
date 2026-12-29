//! The dock's own Start, which is Search too: one sheet of glass with a field,
//! the pins, what was opened lately and all apps, and a foot. Typing turns it
//! into the results. This file knows what is in it and what a click or a key
//! does; `layout` says where everything is, `draw` paints it, `sheet` puts it on
//! the glass, and `host` opens its window and does what is asked for (`Todo`).
//!
//! Its search is a second `SearchPanel`, with its own history, apart from the
//! island's.
//!
//! From Smooth (GPL-3.0-only), changed since.

pub mod account;
mod apps;
mod documents;
mod draw;
mod host;
pub mod layout;
mod menus;
pub mod power;
pub mod scenery;
mod sheet;
#[cfg(test)]
mod tests;
mod uninstall;

pub use documents::Document;
pub use host::{Key, Place, ours};

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use smooth_core::removal::Remove;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_APPS, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F10, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, DefWindowProcW, WM_CAPTURECHANGED, WM_CHAR, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_REQUEST, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SYSKEYDOWN,
};

use self::account::Account;
use self::layout::{Counts, Home, Way};
use self::menus::{AppCmd, Menu};
use self::power::Power;
use super::pins::{self, PinTarget};
use super::tasks::PinKeys;
use crate::app::{ime_steps, ime_string, joined};
use crate::config::Config;
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::panels::{Ctx, Panel};
use crate::render::device::RenderDevice;
use crate::render::list::NOTCH;
use crate::search::panel::{Enter, SearchAction, SearchPanel, glyph_of, icon_of, open_app};
use crate::search::{AppItem, Found, News, Target, kind_of_app};
use crate::ui::hit::Action;
use crate::ui::menu::{Lines, Of};
use crate::ui::painter::TextCache;

/// Windows' own pages for the account, and for everything.
const ACCOUNT_PAGE: &str = "ms-settings:yourinfo";
const SETTINGS_PAGE: &str = "ms-settings:";

#[derive(Clone, Debug, PartialEq)]
pub enum StartAction {
    /// A pinned app, by its entry.
    Pin(String),
    /// A document opened elsewhere, by its path.
    File(String),
    /// An app of "All apps", by its place in the list Windows gave.
    App(usize),
    /// What Enter does with the chosen result.
    Enter,
    /// A line on its card.
    Cmd(AppCmd),
    Account,
    Settings,
    Lock,
    /// The menu with sleep, restart and the like.
    Power,
}

/// Something that can be pressed, and how it lights up.
#[derive(Clone, Debug, PartialEq)]
struct Spot {
    /// From the corner of the glass, or of the list if it is `listed`.
    rect: RectF,
    radius: f32,
    action: Action,
    /// It scrolls with the list.
    listed: bool,
}

/// What the dock has to do for it.
#[derive(Clone, Debug, PartialEq)]
pub enum Todo {
    Close,
    /// Something was opened: what comes gets the keyboard. With the app it was,
    /// as an entry of the pins, its icon on the dock hops.
    Opened(Option<String>),
    SavePins(Vec<String>),
    /// Puts this entry on the dock, or takes it off.
    Dock(String, bool),
    Power(Power),
    /// Opens a menu with its corner at this point of the glass (DIP).
    Menu(Of, Lines, (f32, f32)),
}

/// What came of a message.
#[derive(Default)]
pub struct Reply {
    pub result: Option<LRESULT>,
    /// Something is other than it shows (`sheet` finds out what).
    pub redraw: bool,
    pub todo: Option<Todo>,
}

impl Reply {
    fn done(redraw: bool) -> Reply {
        Reply { result: Some(LRESULT(0)), redraw, todo: None }
    }

    fn asks(t: Todo) -> Reply {
        Reply { result: Some(LRESULT(0)), redraw: true, todo: Some(t) }
    }
}

/// A pin held down, or dragged to another place.
struct Drag {
    entry: String,
    /// The place it had.
    place: Option<usize>,
    /// Where it was pressed, and where the pointer is.
    from: (f32, f32),
    at: (f32, f32),
    moving: bool,
}

/// How far a held pin moves before it is dragged (DIP).
const DRAG_FROM: f32 = 6.0;

/// The picture for the card: whose it is, whether it is of what is in a file,
/// and the picture once it is there.
struct Look {
    of: String,
    inside: bool,
    picture: Option<ID2D1Bitmap1>,
}

/// One line of "Recent".
#[derive(Clone, Debug, PartialEq)]
struct Thing {
    name: String,
    /// Where its picture comes from; a sign stands in for one without.
    of: Option<String>,
    glyph: char,
    action: Action,
}

/// What the button and the compositor are still to be told.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Touch {
    Down(f32, f32),
    Up,
}

/// Where the list is to go.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scroll {
    By(f32),
    Show(RectF),
}

pub struct Launcher {
    cfg: Config,
    tx: EventSender,
    search: SearchPanel,
    /// Something is typed: results show.
    typed: bool,
    pins: Vec<String>,
    /// The dock's own pins.
    dock: Vec<String>,
    /// What pins are called.
    names: HashMap<String, String>,
    /// Which programs entries stand for: asked for once.
    known: pins::Known<fn(&str) -> PinKeys>,
    /// Whether it is known where an app is.
    placed: HashMap<String, bool>,
    documents: Vec<Document>,
    /// "All apps" in their order, as places in `search.apps()`.
    order: Vec<usize>,
    recent: Vec<Thing>,
    look: Option<Look>,
    /// What else can be done with the chosen result.
    lines: Vec<AppCmd>,
    /// The menu that is open, or was last, and where.
    menu: Option<(Menu, (f32, f32))>,
    /// The app whose uninstaller is looked for.
    wanted_gone: Option<String>,
    /// The apps Windows is taking off just now (entries).
    going: Vec<String>,
    account: Account,
    /// The account's, and what it is made of.
    picture: Option<ID2D1Bitmap1>,
    pixels: Option<account::Picture>,
    can: power::Can,
    /// The room there is on the screen, and the glass in it (DIP).
    room: (f32, f32),
    size: (f32, f32),
    spots: Vec<Spot>,
    /// How far the list is scrolled.
    at: f32,
    scroll: Option<Scroll>,
    /// What doesn't scroll, and the list, have to be drawn again.
    chrome_old: bool,
    rows_old: bool,
    pointer: Option<(f32, f32)>,
    hover: Option<Spot>,
    pressed: Option<Spot>,
    touch: Option<Touch>,
    /// What the arrow keys are on; none: the field.
    focus: Option<Spot>,
    drag: Option<Drag>,
    /// The words in the field are being chosen with the pointer.
    choosing: bool,
    cursor: crate::ui::ime::Cursor,
    half: Option<u16>,
    /// Enter or Esc did something as a key: its character does nothing more.
    done_as_key: bool,
    composed: String,
    sheet: sheet::Sheet,
}

/// The result an entry of the pins would be.
fn found_for(name: &str, entry: &str) -> Found {
    let (detail, target) = match pins::pin_target(entry) {
        PinTarget::App(id) => (kind_of_app(&id).to_string(), Target::App(id)),
        PinTarget::Path(p) => (crate::search::split_path(&p).1.to_string(), Target::File(p.clone())),
    };
    Found { name: name.to_string(), detail, target }
}

/// The entry of an app from the list.
fn entry_of(app: &AppItem) -> String {
    pins::entry_of(&app.id)
}

/// `list` with the entry at `from` moved to `to`.
fn moved(list: &[String], from: usize, to: usize) -> Vec<String> {
    let mut out = list.to_vec();
    if from < out.len() {
        let e = out.remove(from);
        out.insert(to.min(out.len()), e);
    }
    out
}

/// Whether the pin with the keys `pin` is the app `gone`. Not by its program
/// alone when one of them has a name of its own: a web page made an app runs
/// from its browser, and the browser stays.
fn goes_too(pin: (&str, &PinKeys), gone: (&str, &PinKeys)) -> bool {
    let same = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if !a.is_empty() && a.eq_ignore_ascii_case(b));
    let named = pin.1.aumid.is_some() || gone.1.aumid.is_some();
    pin.0.eq_ignore_ascii_case(gone.0) || if named { same(&pin.1.aumid, &gone.1.aumid) } else { same(&pin.1.exe, &gone.1.exe) }
}

/// What happens once it is known how an app is taken off.
#[derive(Debug, PartialEq)]
enum Next {
    /// The question first.
    Ask,
    /// Steam asks by itself.
    Begin,
    /// Windows' own list, where it can be done.
    Page,
}

fn next_for(how: &Remove) -> Next {
    match how {
        Remove::Package(_) | Remove::Entry(_) => Next::Ask,
        Remove::Steam(_) => Next::Begin,
        Remove::No | Remove::List => Next::Page,
    }
}

/// What was opened here (`own`, with its time) and elsewhere (`documents`),
/// together, the last first and each once; as many as are shown. What is
/// `pinned` stands above them already.
fn recent_things(own: &[(Found, u64)], documents: &[Document], pinned: impl Fn(&str) -> bool) -> Vec<Thing> {
    let mut all: Vec<(u64, Thing)> = Vec::new();
    for (i, (f, at)) in own.iter().enumerate() {
        let of = icon_of(&f.target);
        if !of.as_deref().is_some_and(&pinned) {
            all.push((*at, Thing { name: f.shown_name().into(), of, glyph: glyph_of(&f.target), action: Action::Search(SearchAction::Open(i)) }));
        }
    }
    let here = |path: &str| own.iter().any(|(f, _)| matches!(&f.target, Target::File(p) if p.eq_ignore_ascii_case(path)));
    for d in documents.iter().filter(|d| !here(&d.path) && !pinned(&d.path)) {
        all.push((d.at, Thing { name: d.name.clone(), of: Some(d.path.clone()), glyph: draw::GLYPH_FILE, action: Action::Start(StartAction::File(d.path.clone())) }));
    }
    // Those of the same time stay as they are.
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    all.into_iter().take(layout::MOST_RECENT).map(|(_, t)| t).collect()
}

fn key_down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(i32::from(k.0)) < 0 }
}

/// What opens now may come to the front.
fn let_come_forward() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

impl Launcher {
    pub fn new(cfg: &Config, tx: &EventSender) -> Launcher {
        Launcher {
            cfg: cfg.clone(),
            tx: tx.clone(),
            search: SearchPanel::on_the_dock(),
            typed: false,
            pins: Vec::new(),
            dock: Vec::new(),
            names: HashMap::new(),
            known: pins::Known::new(pins::keys_for),
            placed: HashMap::new(),
            documents: Vec::new(),
            order: Vec::new(),
            recent: Vec::new(),
            look: None,
            lines: Vec::new(),
            menu: None,
            wanted_gone: None,
            going: Vec::new(),
            account: Account::default(),
            picture: None,
            pixels: None,
            can: power::Can::default(),
            room: (0.0, 0.0),
            size: (0.0, 0.0),
            spots: Vec::new(),
            at: 0.0,
            scroll: None,
            chrome_old: true,
            rows_old: true,
            pointer: None,
            hover: None,
            pressed: None,
            touch: None,
            focus: None,
            drag: None,
            choosing: false,
            cursor: crate::ui::ime::Cursor::default(),
            half: None,
            done_as_key: false,
            composed: String::new(),
            sheet: sheet::Sheet::default(),
        }
    }

    pub fn set_config(&mut self, cfg: &Config) {
        self.cfg = cfg.clone();
        self.lay();
    }

    /// Runs `f` on the search with what a panel may use.
    fn with_search<R>(&mut self, dev: &RenderDevice, hwnd: HWND, f: impl FnOnce(&mut SearchPanel, &mut Ctx) -> R) -> R {
        let mut ctx = Ctx { cfg: &self.cfg, tx: &self.tx, hwnd, dev };
        f(&mut self.search, &mut ctx)
    }

    /// Gets ready to open: Start's own pins (`None`: never changed, so the
    /// dock's), the dock's, and which apps are open (see `Offers::near`).
    pub fn prepare(&mut self, dev: &RenderDevice, own: Option<&[String]>, dock: &[String], open: HashSet<String>) {
        self.dock = dock.to_vec();
        self.pins = own.unwrap_or(dock).to_vec();
        self.typed = false;
        self.menu = None;
        self.wanted_gone = None;
        self.drag = None;
        self.choosing = false;
        self.focus = None;
        self.hover = None;
        self.pressed = None;
        self.touch = None;
        self.pointer = None;
        self.scroll = None;
        self.at = 0.0;
        self.can = power::can();
        self.sheet = sheet::Sheet::default();
        self.chosen_icons();
        // No window yet: opening Search needs none.
        self.with_search(dev, HWND::default(), |s, ctx| s.on_open(ctx));
        self.search.set_near(self.near(open));
        self.ask_names();
        self.stale();
        let tx = self.tx.clone();
        let wanted = self.cfg.taskbar.start_recent;
        std::thread::spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            }
            if wanted {
                tx.send(AppEvent::DockSearch(News::Documents(documents::read())));
            }
            let (account, picture) = account::read();
            tx.send(AppEvent::DockSearch(News::Account { account, picture }));
        });
    }

    /// What is on the dock or open, by the ids and programs of the apps.
    fn near(&self, open: HashSet<String>) -> HashSet<String> {
        let pinned = self.dock.iter().filter_map(|e| if let PinTarget::App(id) = pins::pin_target(e) { Some(id.to_lowercase()) } else { None });
        pinned.chain(open.into_iter().map(|key| key.rsplit_once('\\').map_or(key.clone(), |(_, file)| file.to_string()))).collect()
    }

    /// Icons that were chosen for the dock show here too.
    fn chosen_icons(&mut self) {
        let all = self.cfg.taskbar.app_icons.iter().map(|(app, file)| (app.clone(), super::choose_icon::source(file))).collect();
        self.search.set_own_icons(all);
    }

    fn ask_names(&mut self) {
        let missing: Vec<String> = self.pins.iter().chain(&self.dock).filter(|e| !self.names.contains_key(*e)).cloned().collect();
        if !missing.is_empty() {
            self.search.ask_names(missing);
        }
    }

    /// Its window is there: the room on the screen (DIP).
    pub fn opened(&mut self, room: (f32, f32)) {
        self.room = room;
        self.lay();
    }

    /// Its glass is a drop at `at` (px in the window) before anything is drawn.
    pub fn grows_from(&mut self, at: RectF) {
        self.sheet = sheet::Sheet::from_drop(at);
    }

    /// How large the glass is to be (DIP).
    pub fn size(&self) -> (f32, f32) {
        self.size
    }

    /// Its window goes.
    pub fn closed(&mut self, dev: &RenderDevice, hwnd: HWND) {
        self.drag = None;
        self.composed.clear();
        self.cursor.lost_keyboard(hwnd);
        self.with_search(dev, hwnd, |s, ctx| s.on_close(ctx));
        self.typed = false;
        self.spots.clear();
        // Large, and soon out of date.
        self.look = None;
        self.wanted_gone = None;
        self.menu = None;
        self.sheet = sheet::Sheet::default();
        crate::access::forget(hwnd);
    }

    /// It has been closed for a while, and the device it was drawn with goes. What
    /// its pictures are made of stays: that is small, and reading it again is work.
    pub fn slim(&mut self) {
        self.placed.clear();
        self.known = pins::Known::new(pins::keys_for);
        self.search.put_away();
        self.picture = None;
        self.look = None;
    }

    /// From now on it is drawn with `dev`: its pictures are there before the first
    /// drawing.
    pub fn bring_back(&mut self, dev: &RenderDevice) {
        self.search.bring_back(dev);
        self.picture = self.pixels.as_ref().and_then(|p| made(dev, p));
    }

    /// Everything has to be drawn again.
    fn stale(&mut self) {
        (self.chrome_old, self.rows_old) = (true, true);
    }

    // ---- what is where ----

    fn counts(&self) -> Counts {
        let t = &self.cfg.taskbar;
        // Until Windows' list is there its place is kept: the glass would grow
        // right after it has opened.
        let apps = if !t.start_all_apps { 0 } else if self.search.apps().is_empty() { 1 } else { self.order.len() };
        Counts { pins: self.pins.len(), recent: self.recent.len(), apps }
    }

    /// The list while nothing is typed.
    fn home(&self) -> Home {
        Home { w: self.chrome().list.w, n: self.counts() }
    }

    fn chrome(&self) -> layout::Chrome {
        layout::chrome(self.size, self.typed)
    }

    /// How high the list is.
    fn total(&self) -> f32 {
        if self.typed { self.search.found().len() as f32 * layout::FOUND_H } else { self.home().total() }
    }

    fn card(&self) -> Option<layout::Card> {
        let r = self.chrome().card?;
        let file = matches!(self.search.chosen()?.target, Target::File(_));
        Some(layout::card(r, file))
    }

    /// Works out how large the glass is, and what can be pressed where.
    fn lay(&mut self) {
        let typed = self.search.is_typed();
        if typed != self.typed {
            // The other page begins at its top.
            self.typed = typed;
            self.at = 0.0;
            (self.scroll, self.focus, self.pressed) = (None, None, None);
            self.stale();
        }
        let mut spots = if typed { self.lay_found() } else { self.lay_home() };
        let field = self.chrome().field;
        spots.push(Spot { rect: field, radius: 0.0, action: Action::Search(SearchAction::Focus), listed: false });
        self.spots = spots;
        // What had the keyboard may be gone, or elsewhere.
        if let Some(f) = self.focus.take() {
            self.focus = self.spots.iter().find(|s| s.action == f.action).cloned();
        }
        self.find_hover();
    }

    fn lay_home(&mut self) -> Vec<Spot> {
        let own: Vec<(Found, u64)> = self.search.recent().iter().cloned().enumerate().map(|(i, f)| (f, self.search.opened_at(i))).collect();
        let pinned = |of: &str| self.pins.iter().any(|p| p.eq_ignore_ascii_case(of));
        self.recent = if self.cfg.taskbar.start_recent { recent_things(&own, &self.documents, pinned) } else { Vec::new() };
        self.size = layout::home_size(self.counts(), self.room);
        let home = self.home();
        let listed = |rect: RectF, radius: f32, action: Action| Spot { rect, radius, action, listed: true };
        let tile = |cell: RectF, a: StartAction| listed(layout::lit(cell), 16.0, Action::Start(a));
        let mut out: Vec<Spot> = self.pins.iter().enumerate().map(|(i, e)| tile(home.pin(i), StartAction::Pin(e.clone()))).collect();
        out.extend(self.recent.iter().enumerate().map(|(i, t)| listed(home.recent(i), 12.0, t.action.clone())));
        if home.n.apps > 0 {
            out.extend(self.order.iter().enumerate().map(|(i, k)| tile(home.app(i), StartAction::App(*k))));
        }
        let (me, round) = layout::foot(self.chrome().foot);
        let fixed = |rect: RectF, radius: f32, a: StartAction| Spot { rect, radius, action: Action::Start(a), listed: false };
        out.push(fixed(RectF { x: me.x - 4.0, y: me.y + 1.0, w: me.w + 8.0, h: me.h - 2.0 }, 16.0, StartAction::Account));
        out.extend(round.into_iter().zip([StartAction::Settings, StartAction::Lock, StartAction::Power]).map(|(r, a)| fixed(r, r.h / 2.0, a)));
        out
    }

    fn lay_found(&mut self) -> Vec<Spot> {
        let found = self.search.found();
        let most = found.iter().take(layout::FOUND_ROWS).map(|f| menus::most_lines(&f.target)).max().unwrap_or(0);
        self.size = layout::found_size(found.len(), most, self.room);
        let w = self.chrome().list.w;
        let row = |i: usize| Spot { rect: layout::found(i, w), radius: 13.0, action: Action::Search(SearchAction::Open(i)), listed: true };
        let mut out: Vec<Spot> = (0..found.len()).map(row).collect();
        self.lines = self.search.chosen().cloned().map(|f| self.lines_for(&f)).unwrap_or_default();
        if let Some(card) = self.card() {
            let on = |rect: RectF, radius: f32, a: StartAction| Spot { rect, radius, action: Action::Start(a), listed: false };
            out.push(on(card.button, crate::ui::parts::round(card.button.h), StartAction::Enter));
            out.extend(self.lines.iter().enumerate().filter_map(|(i, c)| Some(on(card.line(i)?, 10.0, StartAction::Cmd(*c)))));
        }
        out
    }

    /// A point of the glass as one of the list, if it shows there.
    fn in_list(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let view = self.chrome().list;
        view.contains(x, y).then_some((x - view.x, y - view.y + self.at))
    }

    /// Where something is on the glass now.
    fn shown(&self, s: &Spot) -> RectF {
        let view = self.chrome().list;
        if s.listed { RectF { x: s.rect.x + view.x, y: s.rect.y + view.y - self.at, ..s.rect } } else { s.rect }
    }

    fn under(&self, x: f32, y: f32) -> Option<&Spot> {
        let list = self.in_list(x, y);
        self.spots.iter().rev().find(|s| if s.listed { list.is_some_and(|(x, y)| s.rect.contains(x, y)) } else { s.rect.contains(x, y) })
    }

    /// What is under the pointer now; true when that is something else.
    fn find_hover(&mut self) -> bool {
        let now = self.pointer.and_then(|(x, y)| self.under(x, y)).cloned();
        let other = now != self.hover;
        self.hover = now;
        other
    }

    /// The name of the round button the pointer rests on, and where that is.
    pub fn tip(&self) -> Option<(String, RectF)> {
        let s = self.hover.as_ref().filter(|_| self.pressed.is_none())?;
        matches!(s.action, Action::Start(StartAction::Settings | StartAction::Lock | StartAction::Power)).then(|| (self.called(&s.action), s.rect))
    }

    // ---- news ----

    /// News from the background; true: something looks other than before.
    pub fn on_news(&mut self, news: News, dev: &RenderDevice, hwnd: HWND) -> bool {
        let changed = self.take_news(news, dev, hwnd);
        if changed {
            self.lay();
        }
        changed
    }

    fn take_news(&mut self, news: News, dev: &RenderDevice, hwnd: HWND) -> bool {
        match news {
            News::Names(list) => {
                self.names.extend(list);
                self.rows_old = true;
            }
            News::Documents(list) => {
                self.rows_old |= !self.typed && self.documents != list;
                self.documents = list;
            }
            News::Look { of, inside, size: (w, h), pixels } => {
                // One that came too late belongs to what isn't chosen any more.
                let Some(l) = self.look.as_mut().filter(|l| l.of == of) else { return false };
                l.picture = crate::render::image::upload_pbgra(dev, w, h, &pixels).ok();
                l.inside = inside;
                self.chrome_old = true;
            }
            News::Removal { entry, name, how } => return self.on_removal(entry, name, how),
            News::Stays(entry) => {
                self.going.retain(|e| *e != entry);
                self.rows_old = true;
            }
            News::Account { account, picture } => {
                self.account = account;
                // Too late, it is only kept, for `bring_back`.
                self.picture = picture.as_ref().filter(|_| !self.search.is_away()).and_then(|p| made(dev, p));
                self.pixels = picture;
                self.chrome_old = true;
            }
            other => {
                let (apps, icons) = (matches!(other, News::Apps(_)), matches!(other, News::Icons(_)));
                let before = (self.search.found().to_vec(), self.search.chosen_at());
                if !self.with_search(dev, hwnd, |s, ctx| s.on_event(&AppEvent::DockSearch(other), ctx)) {
                    return false;
                }
                if apps {
                    self.order = apps::by_name(self.search.apps());
                    self.rows_old |= !self.typed;
                }
                if icons || (before.0.as_slice(), before.1) != (self.search.found(), self.search.chosen_at()) {
                    self.rows_old = true;
                }
                // The card shows the chosen one's icon until its picture is there.
                self.chrome_old |= self.typed;
            }
        }
        true
    }

    fn name_of(&self, entry: &str) -> String {
        // A document is called by its whole name, with its ending.
        if let Some(n) = self.names.get(entry).or_else(|| self.documents.iter().find(|d| d.path == entry).map(|d| &d.name)) {
            return n.clone();
        }
        match pins::pin_target(entry) {
            PinTarget::App(id) => self.search.apps().iter().find(|a| a.id == id).map(|a| a.name.clone()).unwrap_or_default(),
            PinTarget::Path(p) => std::path::Path::new(&p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    // ---- messages ----

    /// Messages of its window. `at`: the pointer from the corner of the glass
    /// (DIP), for those of the mouse.
    pub fn on_message(&mut self, dev: &RenderDevice, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, at: impl Fn(LPARAM) -> (f32, f32)) -> Reply {
        match msg {
            WM_MOUSEMOVE => self.on_move(at(lp), dev),
            super::WM_MOUSELEAVE => {
                self.pointer = None;
                Reply::done(self.find_hover())
            }
            WM_LBUTTONDOWN => self.on_press(at(lp), dev, hwnd),
            WM_LBUTTONUP => self.on_release(dev, hwnd, at(lp)),
            WM_CAPTURECHANGED => {
                // Taken away in the middle of something: nothing comes of it.
                (self.pressed, self.choosing) = (None, false);
                self.touch = Some(Touch::Up);
                self.rows_old |= self.drag.take().is_some_and(|d| d.moving);
                Reply::done(true)
            }
            WM_RBUTTONUP => self.on_right_click(at(lp)),
            WM_MOUSEWHEEL => {
                let turned = f32::from(((wp.0 >> 16) & 0xFFFF) as i16) / 120.0;
                self.scroll = Some(Scroll::By(-turned * NOTCH));
                Reply::done(true)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => self.on_key(dev, hwnd, VIRTUAL_KEY(wp.0 as u16), msg == WM_SYSKEYDOWN),
            WM_CHAR => match joined(&mut self.half, wp.0 as u16) {
                Some(c) => Reply::done(self.on_char(c, dev, hwnd)),
                None => Reply::done(false),
            },
            _ => self.on_composing(dev, hwnd, msg, wp, lp),
        }
    }

    /// A keyboard that composes (Chinese, Japanese, Korean), as on the island.
    fn on_composing(&mut self, dev: &RenderDevice, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Reply {
        match msg {
            WM_IME_SETCONTEXT => {
                let lp = LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                Reply { result: Some(unsafe { DefWindowProcW(hwnd, msg, wp, lp) }), ..Reply::default() }
            }
            WM_IME_STARTCOMPOSITION => {
                self.composed.clear();
                self.cursor.composing(hwnd, true);
                Reply::done(false)
            }
            WM_IME_COMPOSITION => {
                let flags = lp.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0 {
                    self.retype(&ime_string(hwnd, GCS_RESULTSTR), dev, hwnd);
                    self.composed.clear();
                    self.cursor.composing(hwnd, false);
                    self.cursor.composing(hwnd, true);
                }
                if flags & GCS_COMPSTR.0 != 0 || flags & GCS_RESULTSTR.0 == 0 {
                    let now = if flags & GCS_COMPSTR.0 != 0 { ime_string(hwnd, GCS_COMPSTR) } else { String::new() };
                    self.retype(&now, dev, hwnd);
                }
                Reply::done(true)
            }
            WM_IME_ENDCOMPOSITION => {
                self.retype("", dev, hwnd);
                self.cursor.composing(hwnd, false);
                Reply::done(true)
            }
            WM_IME_REQUEST if self.cursor.answer(hwnd, wp.0, lp) => Reply { result: Some(LRESULT(1)), ..Reply::default() },
            WM_KILLFOCUS => {
                self.cursor.lost_keyboard(hwnd);
                Reply::default()
            }
            _ => Reply::default(),
        }
    }

    fn retype(&mut self, want: &str, dev: &RenderDevice, hwnd: HWND) {
        let (back, then) = ime_steps(&self.composed, want);
        for _ in 0..back {
            self.on_char('\u{8}', dev, hwnd);
        }
        for c in then.chars() {
            self.on_char(c, dev, hwnd);
        }
        self.composed = want.to_string();
    }

    /// Typing searches, whatever the arrow keys are on. Enter, Esc and Tab come
    /// as keys.
    fn on_char(&mut self, c: char, dev: &RenderDevice, hwnd: HWND) -> bool {
        const ESC: char = '\u{1b}';
        if std::mem::take(&mut self.done_as_key) || matches!(c, ESC | '\r' | '\n' | '\t') {
            return false;
        }
        if !self.with_search(dev, hwnd, |s, ctx| s.on_char(c, ctx)) {
            return false;
        }
        self.focus = None;
        self.edited();
        true
    }

    /// Something else is in the field, or the caret is elsewhere.
    fn edited(&mut self) {
        self.chrome_old = true;
        self.rows_old |= self.typed;
        if self.typed {
            self.scroll = Some(Scroll::Show(layout::found(self.search.chosen_at(), 1.0)));
        }
        self.lay();
    }

    fn on_key(&mut self, dev: &RenderDevice, hwnd: HWND, key: VIRTUAL_KEY, alt: bool) -> Reply {
        self.done_as_key = false;
        if alt && key != VK_F10 {
            // Alt+F4 and the like stay Windows'.
            return Reply::default();
        }
        let (ctrl, shift) = (key_down(VK_CONTROL), key_down(VK_SHIFT));
        // Mirrored, left is right.
        let sideways = |left: bool| if left != crate::i18n::rtl() { Way::Left } else { Way::Right };
        self.done_as_key = matches!(key, VK_ESCAPE | VK_RETURN | VK_TAB);
        match key {
            VK_ESCAPE => self.back(dev, hwnd),
            VK_RETURN => self.on_enter(ctrl, dev, hwnd),
            VK_TAB => Reply::done(self.next_focus(shift)),
            VK_APPS => self.menu_by_key(),
            VK_F10 if shift => self.menu_by_key(),
            VK_UP | VK_DOWN | VK_NEXT | VK_PRIOR if self.typed && self.focus.is_none() => {
                let changed = self.with_search(dev, hwnd, |s, ctx| s.on_key(key, ctx));
                if changed {
                    self.go_to_chosen();
                }
                Reply::done(changed)
            }
            VK_UP => Reply::done(self.arrow(Way::Up)),
            VK_DOWN => Reply::done(self.arrow(Way::Down)),
            VK_LEFT | VK_RIGHT if self.focus.is_some() => Reply::done(self.arrow(sideways(key == VK_LEFT))),
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END | VK_DELETE => {
                let before = self.search.typed_text().to_string();
                let moved = self.search.field().is_some_and(|f| f.on_key(key));
                if self.search.typed_text() != before {
                    self.search.look();
                }
                self.focus = None;
                self.edited();
                Reply::done(moved)
            }
            VK_NEXT | VK_PRIOR => {
                let page = (self.chrome().list.h - NOTCH).max(NOTCH);
                self.scroll = Some(Scroll::By(if key == VK_NEXT { page } else { -page }));
                Reply::done(true)
            }
            _ => Reply::default(),
        }
    }

    /// Another result is the chosen one: only the frame moves, and the card shows
    /// what that one is.
    fn go_to_chosen(&mut self) {
        self.scroll = Some(Scroll::Show(layout::found(self.search.chosen_at(), 1.0)));
        self.chrome_old = true;
        self.lay();
    }

    /// Esc: what is typed goes first, then it closes.
    fn back(&mut self, dev: &RenderDevice, hwnd: HWND) -> Reply {
        if !self.search.is_blank() {
            self.with_search(dev, hwnd, |s, _| s.clear_typed());
            self.focus = None;
            self.edited();
            return Reply::done(true);
        }
        Reply::asks(Todo::Close)
    }

    /// Enter, with Ctrl or without.
    fn on_enter(&mut self, ctrl: bool, dev: &RenderDevice, hwnd: HWND) -> Reply {
        if let Some(on) = self.focus.clone() {
            return match self.entry_behind(&on.action).filter(|_| ctrl) {
                Some(entry) if pins::can_run_as_admin(&entry) => self.as_admin(entry),
                Some(_) => Reply::done(false),
                None => self.act(&on.action, dev, hwnd),
            };
        }
        if !self.typed {
            return Reply::done(false);
        }
        self.with_search(dev, hwnd, |s, ctx| s.press_enter(if ctrl { Enter::Other } else { Enter::Open }, ctx));
        // It may say that it couldn't, or want to be asked again.
        self.chrome_old = true;
        self.rows_old = true;
        self.lay();
        Reply::done(true)
    }

    fn as_admin(&mut self, entry: String) -> Reply {
        let_come_forward();
        pins::launch_as_admin(&entry);
        Reply::asks(Todo::Opened(Some(entry)))
    }

    // ---- the pointer ----

    fn on_move(&mut self, at: (f32, f32), dev: &RenderDevice) -> Reply {
        self.pointer = Some(at);
        if self.choosing {
            self.click_field(at.0, true, dev);
            return Reply::done(true);
        }
        if let Some(d) = &mut self.drag {
            d.at = at;
            let was = d.moving;
            d.moving |= (at.0 - d.from.0).abs().max((at.1 - d.from.1).abs()) > DRAG_FROM;
            if d.moving {
                self.pressed = None;
                if !was {
                    self.touch = Some(Touch::Up);
                    self.rows_old = true;
                }
                self.follow_drag();
                self.hover = None;
                return Reply::done(true);
            }
        }
        Reply::done(self.find_hover())
    }

    /// The pins make room where one is dragged.
    fn follow_drag(&mut self) {
        let Some(d) = self.drag.as_ref().filter(|d| d.moving) else { return };
        let view = self.chrome().list;
        let to = self.home().place_at(d.at.0 - view.x, d.at.1 - view.y + self.at);
        if let Some(from) = self.pins.iter().position(|e| *e == d.entry)
            && from != to
        {
            self.pins = moved(&self.pins, from, to);
            self.rows_old = true;
            self.lay();
        }
    }

    /// Puts the caret where the field was clicked; `select`: the words up to
    /// there are chosen.
    fn click_field(&mut self, x: f32, select: bool, dev: &RenderDevice) {
        let r = draw::field_text(self.chrome().field);
        let cache = TextCache::default();
        if let Some(f) = self.search.field() {
            f.click(x, r, select, |s| cache.width(&dev.dwrite, s, draw::FIELD_TEXT, 400));
        }
        self.chrome_old = true;
    }

    fn on_press(&mut self, at: (f32, f32), dev: &RenderDevice, hwnd: HWND) -> Reply {
        self.pointer = Some(at);
        self.find_hover();
        self.focus = None;
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(hwnd);
        }
        self.pressed = self.hover.clone();
        match self.pressed.as_ref().map(|s| s.action.clone()) {
            Some(Action::Search(SearchAction::Focus)) => {
                self.search.take_keyboard(hwnd);
                self.choosing = true;
                self.click_field(at.0, key_down(VK_SHIFT), dev);
            }
            Some(Action::Start(StartAction::Pin(entry))) => {
                self.touch = Some(Touch::Down(at.0, at.1));
                self.drag = Some(Drag { place: self.pins.iter().position(|p| *p == entry), entry, from: at, at, moving: false });
            }
            _ => self.touch = Some(Touch::Down(at.0, at.1)),
        }
        Reply::done(true)
    }

    fn on_release(&mut self, dev: &RenderDevice, hwnd: HWND, at: (f32, f32)) -> Reply {
        let (pressed, drag) = (self.pressed.take(), self.drag.take().filter(|d| d.moving));
        self.choosing = false;
        unsafe {
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        self.pointer = Some(at);
        self.touch = Some(Touch::Up);
        self.find_hover();
        if let Some(d) = drag {
            self.rows_old = true;
            // The end of a drag isn't a click; dropped where it was, the pins
            // go on being the dock's.
            let stays = self.pins.iter().position(|p| *p == d.entry) == d.place;
            return if stays { Reply::done(true) } else { Reply::asks(Todo::SavePins(self.pins.clone())) };
        }
        match self.hover.clone() {
            Some(s) if pressed.as_ref() == Some(&s) => self.act(&s.action, dev, hwnd),
            _ => Reply::done(true),
        }
    }

    fn on_right_click(&mut self, at: (f32, f32)) -> Reply {
        self.pointer = Some(at);
        self.find_hover();
        match self.hover.clone() {
            // Cut, copy and paste.
            Some(s) if s.action == Action::Search(SearchAction::Focus) => {
                let Some(on) = self.search.field().map(|f| f.clicked()) else { return Reply::done(false) };
                Reply::asks(Todo::Menu(Of::Text, crate::window::text_menu::lines(on, crate::clipboard::watch::has_text()), at))
            }
            Some(s) => self.menu_of(&s.action, at),
            None => Reply::done(false),
        }
    }

    /// The menu of what the keyboard is on, where that is.
    fn menu_by_key(&mut self) -> Reply {
        let on = match &self.focus {
            Some(f) => Some(f.clone()),
            None if self.typed => self.spots.iter().find(|s| s.action == Action::Search(SearchAction::Open(self.search.chosen_at()))).cloned(),
            None => None,
        };
        let Some(s) = on else { return Reply::done(false) };
        let r = self.shown(&s);
        self.menu_of(&s.action, (r.x + r.w / 2.0, r.y + r.h / 2.0))
    }

    // ---- the keyboard ----

    /// What the arrow keys can go to, and where it is on the glass.
    fn reachable(&self) -> Vec<(RectF, &Spot)> {
        self.spots.iter().filter(|s| s.action != Action::Search(SearchAction::Focus)).map(|s| (self.shown(s), s)).collect()
    }

    fn arrow(&mut self, way: Way) -> bool {
        let all = self.reachable();
        let rects: Vec<RectF> = all.iter().map(|(r, _)| *r).collect();
        let to = match &self.focus {
            Some(f) => layout::nearest(&rects, self.shown(f), way),
            None if way == Way::Up => rects.len().checked_sub(1),
            None => (!rects.is_empty()).then_some(0),
        };
        match to.map(|i| all[i].1.clone()) {
            Some(s) => self.put_focus(s),
            // Above the first row is the field.
            None if way == Way::Up => self.focus = None,
            None => return false,
        }
        true
    }

    fn put_focus(&mut self, s: Spot) {
        if s.listed {
            self.scroll = Some(Scroll::Show(s.rect));
        }
        self.focus = Some(s);
    }

    fn next_focus(&mut self, back: bool) -> bool {
        let all: Vec<Spot> = self.reachable().into_iter().map(|(_, s)| s.clone()).collect();
        let at = self.focus.as_ref().and_then(|f| all.iter().position(|s| s == f));
        // The field has its turn between the last and the first.
        let to = match (at, back) {
            (None, false) => Some(0),
            (None, true) => all.len().checked_sub(1),
            (Some(i), false) => Some(i + 1),
            (Some(i), true) => i.checked_sub(1),
        };
        match to.and_then(|i| all.get(i).cloned()) {
            Some(s) => self.put_focus(s),
            None => self.focus = None,
        }
        true
    }

    // ---- doing it ----

    fn act(&mut self, a: &Action, dev: &RenderDevice, hwnd: HWND) -> Reply {
        let Action::Start(a) = a else {
            let changed = self.with_search(dev, hwnd, |s, ctx| s.on_action(a, ctx));
            self.stale();
            self.lay();
            return Reply::done(changed);
        };
        match a {
            // It is on its way out.
            StartAction::Pin(entry) if self.going.contains(entry) => Reply::done(false),
            StartAction::Pin(entry) | StartAction::File(entry) => {
                let name = self.name_of(entry);
                self.open(entry, &name)
            }
            StartAction::App(i) => match self.search.apps().get(*i).cloned() {
                Some(app) => self.open(&entry_of(&app), &app.name),
                None => Reply::done(false),
            },
            StartAction::Enter => {
                let chosen = Action::Search(SearchAction::Open(self.search.chosen_at()));
                self.act(&chosen, dev, hwnd)
            }
            StartAction::Cmd(c) => {
                let Some(entry) = self.search.chosen().and_then(|f| icon_of(&f.target)) else { return Reply::done(false) };
                let name = self.search.chosen().map(|f| f.shown_name().to_string()).unwrap_or_default();
                let at = self.spots.iter().find(|s| s.action == Action::Start(StartAction::Cmd(*c))).map_or((0.0, 0.0), |s| (s.rect.x, s.rect.y + s.rect.h));
                self.menu = Some((Menu::Thing { entry: entry.clone(), name: name.clone(), cmds: Vec::new(), own: None }, at));
                self.command(*c, entry, name, None, hwnd)
            }
            StartAction::Account => self.page(ACCOUNT_PAGE),
            StartAction::Settings => self.page(SETTINGS_PAGE),
            StartAction::Lock => Reply::asks(Todo::Power(Power::Lock)),
            StartAction::Power => {
                let r = self.spots.iter().find(|s| s.action == Action::Start(StartAction::Power)).map_or(RectF::default(), |s| s.rect);
                Reply::asks(Todo::Menu(Of::Power, crate::ui::menu::power_lines(self.can), (r.x, r.y)))
            }
        }
    }

    fn page(&mut self, address: &str) -> Reply {
        let_come_forward();
        crate::controls::system::open(address);
        Reply::asks(Todo::Opened(None))
    }

    /// Opens an app, always anew, as Windows' Start does.
    fn open(&mut self, entry: &str, name: &str) -> Reply {
        let_come_forward();
        let opened = match pins::pin_target(entry) {
            PinTarget::App(id) => open_app(&id, name, true, &[]),
            PinTarget::Path(p) => pins::launch(&p),
        };
        if !opened {
            return Reply::done(true);
        }
        if !name.is_empty() {
            self.search.note_opened(&found_for(name, entry));
        }
        Reply::asks(Todo::Opened(Some(entry.into())))
    }

    /// The app `entry` is gone from this PC.
    pub fn gone(&mut self, entry: &str) {
        let known = pins::Known::new(pins::keys_for);
        let is_it = |p: &String| goes_too((p, &known.keys(p)), (entry, &known.keys(entry)));
        self.pins.retain(|p| !is_it(p));
        self.dock.retain(|p| !is_it(p));
        self.going.retain(|e| e != entry);
        if let PinTarget::App(id) = pins::pin_target(entry) {
            self.search.forget_app(&id);
        }
        self.order = apps::by_name(self.search.apps());
        self.search.read_apps();
        self.stale();
        self.lay();
    }
}

fn made(dev: &RenderDevice, (w, h, px): &account::Picture) -> Option<ID2D1Bitmap1> {
    crate::render::image::upload_pbgra(dev, *w, *h, px).ok()
}

/// Since when a question stands there, and whether it can be answered yet: not by
/// the second half of a double click, which was meant for the menu before.
fn may_answer(since: Instant) -> bool {
    since.elapsed().as_millis() > u128::from(unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() })
}
