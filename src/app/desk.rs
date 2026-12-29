//! What the dock opens (`AppEvent::DockPanel`): Home out of its clock, quick
//! settings out of its signs, small panels above its gauges. The island's tabs
//! own what is shown there (`Panel::draw_tall`, `home::draw`), so it is the
//! island's program that opens them, in a window of the dock's
//! (`taskbar::grow`), and everything that happens there goes to the tab that
//! has the data, as on the island.
//!
//! One tab has one state: while its page is open here, the island is closed.
//! What a tab has no such page for (`tall_size` is `None`) opens on the island.
//!
//! A page that leads to another one (from quick settings to the networks) says so
//! with `DockPanel` and `bar: 0`: the same glass turns to it.

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_SPACE, VK_TAB};
use windows::Win32::UI::WindowsAndMessaging::{WM_ACTIVATE, WM_LBUTTONDBLCLK, WM_MBUTTONUP};

use super::*;
use crate::panels::{DockShows, HomePart, Open, QuickPage, Tall, set_open};
use crate::taskbar::grow::{self, Grown, Letter, Rise, Spot, TIMER_GONE};
use crate::ui::field::Keyboard;
use crate::ui::focus;
use crate::ui::hover::{Hover, animations_on};
use crate::ui::scroll::ScrollInfo;

/// Timers of the panel's own window (`TIMER_GONE` is 1).
const TIMER_SETS_OUT: usize = 2;
const TIMER_LAST: usize = 3;
const TIMER_MENU: usize = 4;
const TIMER_MOVES: usize = 5;
/// The window is on the screen before anything in it moves.
const SETS_OUT_MS: u32 = 12;
/// The island is on the screen again before its double goes.
const LAST_MS: u32 = 40;
/// How often to look whether the menu of a tray icon has gone.
const MENU_MS: u32 = 250;
/// Home is this wide, as in Smooth, with this much around what stands on it.
const HOME_W: f32 = 456.0;
const HOME_PAD: f32 = 18.0;

/// What is open, and what is on its way back.
#[derive(Default)]
pub(super) struct State {
    open: Option<Desk>,
    going: Vec<Desk>,
    /// A tab that is switched off on the island, but has a page here.
    own: Option<Box<dyn Panel>>,
}

impl State {
    /// The tab that is there for the dock alone hears what the others do.
    pub(super) fn own(&mut self) -> std::option::IterMut<'_, Box<dyn Panel>> {
        self.own.iter_mut()
    }
}

struct Desk {
    g: Grown,
    spot: Spot,
    what: DockShows,
    /// How large its page is (DIP).
    size: (f32, f32),
    /// It has set out: before that nothing of it was seen.
    out: bool,
    keyboard: Keyboard,
    hits: Vec<HitRegion>,
    hover: Hover,
    /// The ring around what Enter would click.
    ring: Option<HitRegion>,
    /// The ring goes to the first thing as soon as there is one.
    first: bool,
    /// The last key did something: what it types isn't meant.
    used: bool,
    dragging: Option<(RectF, Action)>,
    press: Option<(f32, f32, Action)>,
    pressed_in: bool,
    scroll: Option<ScrollInfo>,
    bar_drag: Option<f32>,
    bar_shown: Option<RectF>,
    glide: crate::ui::glide::Glide,
    frames: Option<crate::ui::glide::Frames>,
    last_frame: Option<std::time::Instant>,
    glide_drawn: f32,
    half_char: Option<u16>,
    composed: String,
    cursor: crate::ui::ime::Cursor,
    tracking: bool,
}

impl Desk {
    /// Where a point of the window (px) is on the page (DIP), as what is drawn
    /// counts it.
    fn dip(&self, lp: isize) -> (f32, f32) {
        let (x, y) = ((lp & 0xFFFF) as i16 as f32, ((lp >> 16) & 0xFFFF) as i16 as f32);
        let (o, s) = (self.g.corner(), self.g.scale());
        let x = (x - o.0 as f32) / s;
        (if crate::i18n::rtl() { self.size.0 - x } else { x }, (y - o.1 as f32) / s)
    }

    /// The same for a point of the screen: only the wheel tells that.
    fn dip_on_screen(&self, lp: isize) -> (f32, f32) {
        let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
        let (r, s) = (self.g.rect(), self.g.scale());
        let x = (x - r.left) as f32 / s;
        (if crate::i18n::rtl() { self.size.0 - x } else { x }, (y - r.top) as f32 / s)
    }

    /// Where something of the page is, for the compositor (px from its corner).
    fn px(&self, r: RectF) -> RectF {
        let (r, s) = (if crate::i18n::rtl() { mirror_x(r, self.size.0) } else { r }, self.g.scale());
        RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(Some(self.g.hwnd), id, ms, None);
        }
    }

    fn no_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.g.hwnd), id);
        }
    }
}

/// The tab that shows the same.
fn tab_for(what: DockShows) -> PanelId {
    match what {
        DockShows::Tall(t) => t.owner(),
        DockShows::Home => PanelId::Home,
    }
}

/// The tabs whose things are on it. The music lives on the island alone, and the
/// files on the shelf lie above what was copied.
fn owners(cfg: &Config, what: DockShows) -> Vec<PanelId> {
    match what {
        DockShows::Tall(t) => vec![t.owner()],
        DockShows::Home => {
            let mut all: Vec<PanelId> = Vec::new();
            for part in crate::home::shown(&cfg.home).into_iter().filter(|p| *p != HomePart::Music) {
                let shelf = (part == HomePart::Stash).then_some(PanelId::Shelf);
                for id in [Some(part.owner()), shelf].into_iter().flatten() {
                    if !all.contains(&id) {
                        all.push(id);
                    }
                }
            }
            all
        }
    }
}

/// Whether the two are pages of one panel, so that asking for one while the other
/// is open closes it.
fn one_panel(a: DockShows, b: DockShows) -> bool {
    matches!((a, b), (DockShows::Tall(Tall::Quick(_)), DockShows::Tall(Tall::Quick(_)))) || a == b
}

/// What a request from the dock does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Does {
    Opens,
    /// The same glass goes there.
    Turns,
    /// The old one goes as the new one comes.
    Changes,
    Closes,
}

/// `now`: what is open, whether on the same dock, and whether it grew out of the
/// same island or both float.
fn does(what: DockShows, now: Option<(DockShows, bool, bool)>) -> Does {
    match now {
        None => Does::Opens,
        Some((open, true, _)) if one_panel(open, what) => Does::Closes,
        Some((_, true, true)) => Does::Turns,
        Some(_) => Does::Changes,
    }
}

/// What a key means here.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Meant {
    Step(isize),
    Go((f32, f32)),
    Click,
    Close,
    Theirs,
}

/// `typing`: a box has the cursor.
fn meant(key: VIRTUAL_KEY, ring: bool, typing: bool, shift: bool, mirrored: bool) -> Meant {
    match key {
        VK_TAB => Meant::Step(if shift { -1 } else { 1 }),
        VK_ESCAPE if !typing => Meant::Close,
        VK_RETURN | VK_SPACE if ring => Meant::Click,
        VK_DOWN if typing && !ring => Meant::Step(1),
        _ => match focus::arrow(key, mirrored) {
            Some(way) if ring => Meant::Go(way),
            Some(_) if !typing => Meant::Step(1),
            _ => Meant::Theirs,
        },
    }
}

fn size_px(size: (f32, f32), s: f32) -> (i32, i32) {
    ((size.0 * s).round() as i32, (size.1 * s).round() as i32)
}

impl App {
    /// `bar`: the dock's window, or 0 when the page that is open asks for another.
    pub(super) fn on_dock_panel(&mut self, what: DockShows, bar: isize, from: RectI, _monitor: &str) {
        if bar == 0 {
            return self.turn_desk(what, None);
        }
        let spot = grow::spot(bar, what);
        if !self.ask_desk(what, spot) {
            self.close_desk();
            match what {
                DockShows::Tall(Tall::Limits) => self.open_limits(),
                _ => self.open_tab_or_windows(tab_for(what)),
            }
            return;
        }
        // Asked for with a key.
        if from.width() == 0
            && let Some(d) = self.desk.open.as_mut()
        {
            d.first = true;
            if d.out {
                self.draw_desk();
            }
        }
    }

    /// Opens `what` at `spot`, turns to it or closes it. False: it has no page here,
    /// or no place.
    fn ask_desk(&mut self, what: DockShows, spot: Option<Spot>) -> bool {
        let Some(spot) = spot else { return false };
        if self.size_of(what, spot.room()).is_none() {
            return false;
        }
        let floats = |r: Rise| matches!(r, Rise::Above { .. });
        let now = self.desk.open.as_ref().map(|d| (d.what, d.spot.bar == spot.bar, if floats(spot.rise) { floats(d.spot.rise) } else { !floats(d.spot.rise) && d.spot.same_island(&spot) }));
        match does(what, now) {
            Does::Closes => self.close_desk(),
            Does::Turns => self.turn_desk(what, Some(spot)),
            Does::Changes => {
                self.close_desk();
                self.open_desk(what, spot);
            }
            Does::Opens => self.open_desk(what, spot),
        }
        true
    }

    /// One of Windows' keys that open something of ours: here, when a dock with a
    /// place for it is out on the screen the island is on. Whether it did.
    pub(super) fn desk_takes(&mut self, ask: taskbar::numkeys::Ask) -> bool {
        use taskbar::numkeys::Ask;
        let what = match ask {
            Ask::Quick => DockShows::Tall(Tall::Quick(QuickPage::Main)),
            Ask::Notes => DockShows::Home,
            Ask::Sound => DockShows::Tall(Tall::Quick(QuickPage::Sound)),
            Ask::Clips | Ask::Tray | Ask::Settings => return false,
        };
        // The messages of others are what that key is for.
        if ask == Ask::Notes && self.home_parts(false).contains(&HomePart::Notifications) {
            if self.desk.open.as_ref().is_some_and(|d| d.what == what) && self.desk_page() != Some(PanelId::Notifications) {
                self.desk_action(&Action::Home(crate::home::HomeAction::List(HomePart::Notifications)));
                return true;
            }
            crate::home::choose(HomePart::Notifications);
        }
        // From one page of quick settings to another it turns, and doesn't close.
        if let Some(d) = &self.desk.open
            && d.what != what
            && one_panel(d.what, what)
        {
            self.turn_desk(what, None);
            return true;
        }
        let spot = grow::spot_on(&self.monitor.id, what);
        self.ask_desk(what, spot)
    }

    /// The tab `id`: one of the island's, or one that is there for the dock alone.
    fn desk_panel(&mut self, id: PanelId) -> &mut Box<dyn Panel> {
        if let Some(i) = self.panels.iter().position(|p| p.id() == id) {
            return &mut self.panels[i];
        }
        if self.desk.own.as_ref().is_none_or(|p| p.id() != id) {
            self.desk.own = Some(make_panel(id, &self.tx));
        }
        self.desk.own.get_or_insert_with(|| make_panel(id, &self.tx))
    }

    /// How large the page of `what` is in at most this `room` (DIP).
    fn size_of(&mut self, what: DockShows, room: (f32, f32)) -> Option<(f32, f32)> {
        let (w, h) = match what {
            DockShows::Home => {
                let w = HOME_W.min(room.0);
                let (_, h) = crate::home::size(&self.home_parts(false), &self.panels, (w - 2.0 * HOME_PAD, room.1 - 2.0 * HOME_PAD));
                (w, h + 2.0 * HOME_PAD)
            }
            DockShows::Tall(t) => self.desk_panel(t.owner()).tall_size(t, room)?,
        };
        Some((w.min(room.0).max(1.0), h.min(room.1).max(1.0)))
    }

    fn open_desk(&mut self, what: DockShows, spot: Spot) {
        // It may still be on its way back into this very island.
        if let Some(i) = self.desk.going.iter().position(|d| d.out && !matches!(d.spot.rise, Rise::Above { .. }) && d.spot.same_island(&spot)) {
            let d = self.desk.going.remove(i);
            self.collapse();
            self.desk.open = Some(d);
            self.wake_desk(what);
            self.go_desk();
            // On its way back it had given the keyboard away.
            if let Some(d) = self.desk.open.as_mut() {
                d.keyboard.focus(d.g.hwnd);
            }
            return;
        }
        self.collapse();
        let Some(size) = self.size_of(what, spot.room()) else { return };
        let theme = self.cfg.current.active_theme().clone();
        let g = match Grown::new(&self.dev, &theme, self.hwnd().0 as isize, &spot, spot.rise, size_px(size, spot.monitor.scale)) {
            Ok(g) => g,
            Err(e) => return log::debug(&format!("a panel of the dock doesn't open: {e}")),
        };
        let out = matches!(spot.rise, Rise::Above { .. });
        self.desk.open = Some(Desk {
            g,
            spot,
            what,
            size,
            out,
            keyboard: Keyboard::default(),
            hits: Vec::new(),
            hover: Hover::default(),
            ring: None,
            first: false,
            used: false,
            dragging: None,
            press: None,
            pressed_in: false,
            scroll: None,
            bar_drag: None,
            bar_shown: None,
            glide: Default::default(),
            frames: None,
            last_frame: None,
            glide_drawn: 0.0,
            half_char: None,
            composed: String::new(),
            cursor: Default::default(),
            tracking: false,
        });
        self.wake_desk(what);
        if out {
            // What it needs may only be known now that its tab has been told.
            self.fit_desk(false);
            self.draw_desk();
        }
        let Some(d) = self.desk.open.as_mut() else { return };
        if !out {
            grow::copy(&d.spot, d.g.dev(), &self.text, &theme, d.g.surface());
        }
        // The dock stays out for it from now on, also when it came for Start, which
        // goes as this comes.
        grow::float_over(d.spot.bar, d.g.hwnd);
        d.keyboard.remember();
        d.g.show();
        d.keyboard.focus(d.g.hwnd);
        if !out {
            d.timer(TIMER_SETS_OUT, SETS_OUT_MS);
        }
    }

    /// The tabs whose things show are told, as on the island.
    fn wake_desk(&mut self, what: DockShows) {
        let Some(d) = self.desk.open.as_mut() else { return };
        d.what = what;
        d.ring = None;
        d.scroll = None;
        d.glide = Default::default();
        (d.dragging, d.press, d.pressed_in, d.bar_drag) = (None, None, false, None);
        let monitor = d.spot.monitor.id.clone();
        self.tell_desk(true);
        set_open(Open::DockPanel, Some(&monitor));
    }

    /// What is open begins to read what it needs, or ends that.
    fn tell_desk(&mut self, open: bool) {
        match self.desk.open.as_ref().map(|d| d.what) {
            Some(DockShows::Home) => {
                let parts = self.home_parts(false);
                self.tell_home(&parts, open);
            }
            Some(DockShows::Tall(t)) => {
                self.on_desk_tab(t.owner(), |p, ctx| if open { p.on_open(ctx) } else { p.on_close(ctx) });
            }
            None => {}
        }
    }

    /// The panel's window is there: now it takes the place of the island, and grows.
    fn sets_out(&mut self) {
        let Some(d) = self.desk.open.as_mut().filter(|d| !d.out) else { return };
        d.no_timer(TIMER_SETS_OUT);
        d.out = true;
        d.g.appears();
        grow::lend(&d.spot, d.g.hwnd, true);
        self.go_desk();
    }

    /// The page of `what` is drawn as a new one, and the glass goes where that
    /// belongs.
    fn go_desk(&mut self) {
        let Some((what, room)) = self.desk.open.as_ref().map(|d| (d.what, d.spot.room())) else { return };
        let Some(size) = self.size_of(what, room) else { return self.close_desk() };
        let Some(d) = self.desk.open.as_mut() else { return };
        d.size = size;
        let px = size_px(size, d.g.scale());
        if let Err(e) = d.g.turn(px) {
            log::debug(&format!("a panel's page doesn't turn: {e}"));
        }
        self.place_desk(px);
        self.draw_desk();
    }

    /// The glass springs to where a page this large (px) belongs.
    fn place_desk(&mut self, px: (i32, i32)) {
        let Some(d) = self.desk.open.as_mut() else { return };
        if matches!(d.g.rise(), Rise::Above { .. }) {
            grow::float_over(d.spot.bar, d.g.hwnd);
            return d.g.float_to(d.spot.from, px);
        }
        let mut at = d.g.sized(px);
        if let Some((left, right)) = grow::take_room(&d.spot, d.g.hwnd, px.0) {
            (at.left, at.right) = (left, right);
        }
        d.g.go(at);
    }

    /// What is drawn has become larger or smaller: so does the glass. `moves`: it
    /// is seen already.
    fn fit_desk(&mut self, moves: bool) {
        let Some((what, room, was)) = self.desk.open.as_ref().map(|d| (d.what, d.spot.room(), d.size)) else { return };
        let Some(size) = self.size_of(what, room) else { return };
        if (size.0 - was.0).abs() < 0.5 && (size.1 - was.1).abs() < 0.5 {
            return;
        }
        let Some(d) = self.desk.open.as_mut() else { return };
        d.size = size;
        let px = size_px(size, d.g.scale());
        if let Err(e) = d.g.stretch(px) {
            log::debug(&format!("a panel's page doesn't fit: {e}"));
        }
        if moves {
            self.place_desk(px);
        } else {
            d.g.stands(px);
        }
    }

    /// The glass that is open goes on to another page, and to another place.
    fn turn_desk(&mut self, what: DockShows, spot: Option<Spot>) {
        let Some(old) = self.desk.open.as_ref().map(|d| d.what) else { return };
        if old == what || self.size_of(what, spot.as_ref().map_or_else(|| self.desk.open.as_ref().map_or((0.0, 0.0), |d| d.spot.room()), Spot::room)).is_none() {
            return;
        }
        if owners(&self.cfg.current, old) != owners(&self.cfg.current, what) {
            self.point_desk(None);
            self.tell_desk(false);
            self.wake_desk(what);
        } else if let Some(d) = self.desk.open.as_mut() {
            d.what = what;
            (d.ring, d.scroll) = (None, None);
        }
        if let (Some(d), Some(spot)) = (self.desk.open.as_mut(), spot) {
            d.spot = spot;
        }
        // Not to be seen yet: it goes there straight away.
        if self.desk.open.as_ref().is_some_and(|d| d.out) {
            self.go_desk();
        }
    }

    /// It goes back to where it came out of, and whoever had the keyboard has it
    /// again.
    pub(super) fn close_desk(&mut self) {
        if self.desk.open.is_none() {
            return;
        }
        self.point_desk(None);
        self.tell_desk(false);
        set_open(Open::DockPanel, None);
        let Some(mut d) = self.desk.open.take() else { return };
        crate::ui::menu::close_of(d.g.hwnd);
        d.keyboard.release();
        d.frames = None;
        for t in [TIMER_SETS_OUT, TIMER_TICK, TIMER_MENU, TIMER_MOVES] {
            d.no_timer(t);
        }
        crate::access::publish(d.g.hwnd, "", Vec::new(), None);
        self.rest_later();
        if !d.out {
            // Nobody has seen anything of it.
            return grow::lend(&d.spot, d.g.hwnd, false);
        }
        let theme = self.cfg.current.active_theme().clone();
        let mut home = d.spot.from;
        if !matches!(d.g.rise(), Rise::Above { .. }) {
            home = grow::give_back(&d.spot).unwrap_or(home);
            match d.g.turn((home.width(), home.height())) {
                Ok(()) => grow::copy(&d.spot, d.g.dev(), &self.text, &theme, d.g.surface()),
                Err(e) => log::debug(&format!("a panel's page doesn't turn back: {e}")),
            }
        }
        d.g.leave(home);
        self.desk.going.push(d);
    }

    /// All of it is gone at once: the screens are others.
    pub(super) fn drop_desk(&mut self) {
        self.close_desk();
        for d in self.desk.going.drain(..) {
            grow::lend(&d.spot, d.g.hwnd, false);
        }
        self.desk.own = None;
    }

    /// The colours are others.
    pub(super) fn theme_desk(&mut self) {
        if self.desk.open.is_none() && self.desk.going.is_empty() {
            return;
        }
        let theme = self.cfg.current.active_theme().clone();
        for d in self.desk.open.iter_mut().chain(&mut self.desk.going) {
            if let Err(e) = d.g.visual.set_theme(&theme) {
                log::debug(&format!("a panel's theme failed: {e}"));
            }
        }
        self.redraw_desk();
    }

    /// Before the island's program does what `e` asks for: the panel makes way for
    /// what comes, and isn't in a picture of the screen.
    pub(super) fn desk_hears(&mut self, e: &AppEvent) {
        if matches!(e, AppEvent::CloseIsland | AppEvent::Screenshot { .. } | AppEvent::PickColour | AppEvent::OpenTab(_) | AppEvent::OpenLimits | AppEvent::OpenControls) {
            self.close_desk();
        }
    }

    /// The window of the tab `id`, if its page is open here: what it does with the
    /// keyboard it does there.
    pub(super) fn desk_shows(&self) -> Option<(HWND, Vec<PanelId>)> {
        let d = self.desk.open.as_ref()?;
        Some((d.g.hwnd, owners(&self.cfg.current, d.what)))
    }

    /// What was chosen in a menu is done where that was opened: on the page here, or
    /// else on the island's tab. The menu for text types.
    pub(super) fn desk_picks(&mut self, a: Option<Action>, types: Option<char>) {
        if self.desk.open.is_some() {
            a.into_iter().for_each(|a| self.desk_action(&a));
            types.into_iter().for_each(|c| self.desk_typed(c));
            return;
        }
        a.into_iter().for_each(|a| self.panel_action(&a));
        let i = self.typist();
        if let Some(c) = types
            && self.with_panel(i, |p, ctx| p.on_char(c, ctx))
        {
            self.redraw();
        }
    }

    /// Something of it has changed.
    pub(super) fn redraw_desk(&mut self) {
        if self.desk.open.as_ref().is_none_or(|d| !d.out) {
            return;
        }
        self.fit_desk(true);
        self.draw_desk();
    }

    fn draw_desk(&mut self) {
        let Some(what) = self.desk.open.as_ref().map(|d| d.what) else { return };
        let theme = self.cfg.current.active_theme().clone();
        let shown = self.home_parts(false);
        let soft = self.desk_page().and_then(|id| self.panels.iter().find(|p| p.id() == id)).is_some_and(|p| p.soft_ends());
        let Some(d) = self.desk.open.as_mut() else { return };
        let (w, h) = d.size;
        let area = RectF { x: 0.0, y: 0.0, w, h };
        let reads = crate::access::wanted(d.g.hwnd);
        let (panels, own) = (&mut self.panels, &mut self.desk.own);
        let mut hits = Vec::new();
        let (mut shapes, mut caret, mut chosen, mut switches, mut said) = (Vec::new(), None, None, Vec::new(), None);
        let res = draw_on(d.g.surface(), &d.g.dev().dwrite, &self.text, &theme, d.g.scale(), |p| {
            if crate::i18n::rtl() {
                p.mirror(w);
            }
            if reads {
                p.keep_said();
            }
            p.keep_shapes();
            p.keep_switches();
            match what {
                DockShows::Home => crate::home::draw(p, area.inset(HOME_PAD), panels, &shown, &mut hits),
                DockShows::Tall(t) => {
                    if let Some(panel) = panels.iter_mut().chain(own.iter_mut()).find(|p| p.id() == t.owner()) {
                        panel.draw_tall(p, area, t, &mut hits);
                    }
                }
            }
            shapes = p.take_shapes();
            (caret, chosen, switches) = (p.take_caret(), p.take_ring(), p.take_switches());
            said = p.take_said();
        });
        if let Err(e) = res {
            log::debug(&format!("a panel of the dock isn't drawn: {e}"));
        }
        let seen = crate::ui::scroll::take();
        let ring = d.ring.take().and_then(|was| {
            let now: Vec<(RectF, &Action)> = hits.iter().map(|h| (h.rect, &h.action)).collect();
            focus::again(&now, &(was.rect, &was.action)).map(|i| hits[i].clone())
        });
        d.ring = ring;
        d.hits = hits;
        if std::mem::take(&mut d.first) && !d.hits.is_empty() {
            return self.step_desk(1);
        }
        let s = d.g.scale();
        // These are told as they show, mirrored already.
        let px = |r: RectF| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s };
        let switches: Vec<_> = switches.into_iter().map(|(r, on)| (px(r), on)).collect();
        let focus = d.ring.as_ref().map(|h| crate::ui::hover::look(h.rect, &shapes)).map(|(r, q)| (d.px(r), q * s));
        // A list fades out at an end that has more.
        let ends = seen.filter(|i| soft && i.bar && !i.horizontal && i.max() > 0.0).map(|i| {
            let r = d.px(i.view);
            (RectF { x: r.x.round(), y: r.y.round(), w: r.w.round(), h: r.h.round() }, i.offset * s, (i.max() - i.offset).max(0.0) * s)
        });
        let v = &mut d.g.visual;
        let marks = v
            .set_caret(caret.map(px), theme.accent)
            .and_then(|()| v.set_ring(chosen.map(|(r, q)| (px(r), q * s)), theme.accent))
            .and_then(|()| v.set_focus(focus, theme.text))
            .and_then(|()| v.set_switches(&switches, &theme))
            .and_then(|()| v.soft_ends(ends));
        if let Err(e) = marks {
            log::debug(&format!("the caret, the ring or the switches of a panel failed: {e}"));
        }
        d.cursor.drawn(d.g.hwnd, caret.map(|c| crate::ui::ime::in_window(c, s, d.g.corner())));
        d.hover.set_shapes(shapes);
        d.hover.set_area(area);
        if let Some(i) = seen {
            d.glide.limit(i.max());
            if !d.glide.moving() {
                d.glide.jump(i.offset);
            }
        }
        if let Some(said) = said {
            self.tell_desk_readers(&said, caret.is_some());
        }
        self.light_desk(false);
        self.scroll_desk(seen, false);
        self.tick_desk();
    }

    /// It is drawn again as often as its tab asks for.
    fn tick_desk(&self) {
        let Some(d) = &self.desk.open else { return };
        let ms = match d.what {
            DockShows::Home => self.home_tick(&self.home_parts(false)),
            DockShows::Tall(t) => self.panels.iter().chain(&self.desk.own).find(|p| p.id() == t.owner()).and_then(|p| p.tick_ms()),
        };
        match ms {
            Some(ms) => d.timer(TIMER_MOVES, ms),
            None => d.no_timer(TIMER_MOVES),
        }
    }

    fn tell_desk_readers(&self, said: &crate::ui::painter::Said, typing: bool) {
        use crate::access::{self, names};
        let Some(d) = &self.desk.open else { return };
        let o = d.g.corner();
        let px = |r: RectF| {
            let r = d.px(r);
            RectF { x: r.x + o.0 as f32, y: r.y + o.1 as f32, ..r }
        };
        let own = |a: &Action| self.panels.iter().chain(&self.desk.own).find_map(|p| p.said(a));
        let boxed = || d.hits.iter().find(|h| typing && is_typing_box(&h.action)).map(|h| h.rect);
        let at = d.ring.as_ref().map(|h| h.rect).or_else(boxed);
        let title = match d.what {
            DockShows::Home => PanelId::Home,
            DockShows::Tall(t) => t.owner(),
        };
        access::publish(d.g.hwnd, tr(title.title()), names::nodes(names::island(&d.hits, None, &own), said, px), at.map(px));
    }

    /// The light under the pointer.
    fn light_desk(&mut self, moved: bool) {
        let Some(d) = self.desk.open.as_mut() else { return };
        if !d.hover.sync(&d.hits) {
            return;
        }
        let s = d.g.scale();
        let (r, q) = d.hover.lit().map(|(r, q)| (d.px(r), q * s)).unzip();
        let glide = moved && d.hover.glides();
        if let Err(e) = d.g.visual.set_hover(r, q.unwrap_or(0.0), self.cfg.current.active_theme().glow(), glide, animations_on()) {
            log::debug(&format!("the light on a panel failed: {e}"));
        }
    }

    /// The scrollbar goes where the page has been scrolled to.
    fn scroll_desk(&mut self, now: Option<ScrollInfo>, wake: bool) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let was = std::mem::replace(&mut d.scroll, now);
        let thumb = now.and_then(|i| i.thumb());
        let wake = thumb.is_some() && (wake || d.bar_drag.is_some() || was.zip(now).is_some_and(|(a, b)| a.offset != b.offset || a.view != b.view));
        if thumb == d.bar_shown && !wake {
            return;
        }
        d.bar_shown = thumb;
        let (s, t) = (d.g.scale(), self.cfg.current.active_theme().dim());
        if let Err(e) = d.g.visual.set_scrollbar(thumb.map(|t| d.px(t)), crate::ui::scroll::THICK / 2.0 * s, t, wake, animations_on()) {
            log::debug(&format!("a panel's scrollbar failed: {e}"));
        }
    }

    /// The tab whose page it is, which scrolls and is pressed: on Home the one its
    /// list belongs to.
    fn desk_page(&self) -> Option<PanelId> {
        match self.desk.open.as_ref()?.what {
            DockShows::Tall(t) => Some(t.owner()),
            DockShows::Home => crate::home::list(&self.home_parts(false)).map(HomePart::owner),
        }
    }

    /// Runs `f` on the tab that does `a`, or on that of the whole page.
    fn with_desk<R>(&mut self, a: Option<&Action>, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> Option<R> {
        let id = a.and_then(|a| self.desk_owner(a)).or_else(|| self.desk_page())?;
        self.on_desk_tab(id, f)
    }

    /// On Home an action says whose it is; elsewhere it is the page's.
    fn desk_owner(&self, a: &Action) -> Option<PanelId> {
        (self.desk.open.as_ref()?.what == DockShows::Home).then(|| crate::home::owner(a)).flatten()
    }

    /// The pointer is here on the page (DIP), or nowhere on it. Whether that shows.
    fn point_desk(&mut self, at: Option<(f32, f32)>) -> bool {
        let Some(what) = self.desk.open.as_ref().map(|d| d.what) else { return false };
        let all = owners(&self.cfg.current, what);
        self.panels.iter_mut().chain(self.desk.own.iter_mut()).filter(|p| all.contains(&p.id())).fold(false, |changed, p| p.pointed(at) | changed)
    }

    fn on_desk_tab<R>(&mut self, id: PanelId, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> Option<R> {
        let hwnd = self.desk.open.as_ref()?.g.hwnd;
        let p = self.panels.iter_mut().chain(self.desk.own.iter_mut()).find(|p| p.id() == id)?;
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        Some(f(p.as_mut(), &mut ctx))
    }

    /// The tab whose box is typed into, or that has the page to itself.
    fn typing_tab(&mut self) -> Option<PanelId> {
        let what = self.desk.open.as_ref()?.what;
        let all = owners(&self.cfg.current, what);
        let typed = self.panels.iter_mut().chain(self.desk.own.iter_mut()).filter(|p| all.contains(&p.id())).find_map(|p| (p.field().is_some_and(|f| f.active()) || p.holds_open()).then(|| p.id()));
        typed.or(match what {
            DockShows::Tall(t) => Some(t.owner()),
            DockShows::Home => None,
        })
    }

    fn desk_types(&mut self) -> bool {
        let Some(id) = self.typing_tab() else { return false };
        self.on_desk_tab(id, |p, _| p.field().is_some_and(|f| f.active())).unwrap_or(false)
    }

    fn desk_action(&mut self, a: &Action) {
        match a {
            // What the page has no room for is on the island.
            Action::SelectTab(id) => {
                let id = *id;
                self.close_desk();
                return self.open_tab_or_windows(id);
            }
            Action::Limits(crate::ai::limits::LimitsAction::Settings) => {
                self.close_desk();
                return self.open_settings_on("AI");
            }
            Action::Home(crate::home::HomeAction::Settings) => {
                self.close_desk();
                return self.open_settings();
            }
            Action::Home(crate::home::HomeAction::List(part)) => {
                if self.show_list(*part, false) {
                    if let Some(d) = self.desk.open.as_mut() {
                        (d.glide, d.frames, d.scroll) = (Default::default(), None, None);
                    }
                    self.redraw_desk();
                }
                return;
            }
            Action::Update | Action::Start(_) | Action::Shot(_) => return,
            _ => {}
        }
        if is_typing_box(a) {
            // One box takes the keyboard over from another.
            let to = self.desk_owner(a).or_else(|| self.desk_page());
            for f in self.panels.iter_mut().filter(|p| Some(p.id()) != to).filter_map(|p| p.field()).filter(|f| f.active()) {
                f.let_go();
            }
        }
        if self.with_desk(Some(a), |p, ctx| p.on_action(a, ctx)) == Some(true) {
            self.redraw_desk();
        }
        // A click that scrolls (the month's buttons) glides there.
        use crate::ui::glide::Request;
        let Some(asked) = self.with_desk(Some(a), |p, _| p.glide_request()).flatten() else { return };
        let Some(d) = self.desk.open.as_mut() else { return };
        let info = match (asked, d.scroll) {
            (Request::Stop, _) => {
                d.glide = Default::default();
                return;
            }
            (_, None) => return,
            (_, Some(info)) => info,
        };
        if !d.glide.moving() {
            d.glide.jump(info.offset);
        }
        match asked {
            Request::By(by) => d.glide.shift(by, info.max()),
            Request::To(to) if animations_on() => d.glide.aim(to.clamp(0.0, info.max())),
            Request::To(to) => {
                let to = to.clamp(0.0, info.max());
                d.glide.jump(to);
                self.with_desk(Some(a), |p, _| p.set_scroll(to));
                return self.redraw_desk();
            }
            Request::Stop => {}
        }
        self.start_desk_glide();
    }

    fn drag_desk(&mut self, x: f32, done: bool) {
        let Some((r, base)) = self.desk.open.as_ref().and_then(|d| d.dragging.clone()) else { return };
        self.desk_action(&drag_action(&base, ((x - r.x) / r.w).clamp(0.0, 1.0), done));
    }

    fn start_desk_glide(&mut self) {
        let Some(d) = self.desk.open.as_mut().filter(|d| d.frames.is_none()) else { return };
        d.glide_drawn = d.glide.pos();
        d.last_frame = Some(std::time::Instant::now());
        d.frames = Some(crate::ui::glide::Frames::start(d.g.hwnd.0 as isize, WM_APP_FRAME));
    }

    fn desk_frame(&mut self) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let now = std::time::Instant::now();
        let dt = d.last_frame.replace(now).map_or(0.016, |t| now.duration_since(t).as_secs_f32());
        if !d.glide.moving() {
            d.frames = None;
            return;
        }
        let (at, s) = (d.glide.step(dt), d.g.scale());
        if !d.glide.moving() || (at - d.glide_drawn).abs() * s >= 0.5 {
            d.glide_drawn = at;
            self.with_desk(None, |p, _| p.set_scroll(crate::ui::glide::on_pixel(at, s)));
            self.draw_desk();
        }
        if let Some(d) = self.desk.open.as_mut() {
            match &d.frames {
                Some(f) if d.glide.moving() => f.done(),
                _ => d.frames = None,
            }
        }
    }

    /// Everything that has happened to the windows of the dock's panels.
    pub(super) fn read_letters(&mut self) {
        while let Some(l) = grow::next_letter() {
            if self.desk.open.as_ref().is_some_and(|d| d.g.hwnd.0 as isize == l.hwnd) {
                self.desk_letter(&l);
            } else if let Some(i) = self.desk.going.iter().position(|d| d.g.hwnd.0 as isize == l.hwnd) {
                self.going_letter(i, &l);
            }
        }
    }

    /// One that goes: it has arrived, or is to be gone.
    fn going_letter(&mut self, i: usize, l: &Letter) {
        let d = &mut self.desk.going[i];
        let home = match l.msg {
            WM_APP_ANIM_DONE => d.g.arrived(),
            WM_TIMER => l.wp == TIMER_GONE,
            _ => false,
        };
        if home {
            d.no_timer(TIMER_GONE);
            // The island is there again as its double goes.
            grow::lend(&d.spot, d.g.hwnd, false);
            let _ = d.g.visual.set_visible(false);
            // Nobody sees it any more: a click now opens another (`open_desk`).
            d.out = false;
            d.timer(TIMER_LAST, LAST_MS);
        } else if l.msg == WM_TIMER && l.wp == TIMER_LAST {
            self.desk.going.remove(i);
            if self.desk.open.is_none() && self.desk.going.is_empty() {
                self.desk.own = None;
            }
        }
    }

    fn desk_letter(&mut self, l: &Letter) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let hwnd = d.g.hwnd;
        match l.msg {
            WM_APP_ANIM_DONE => {
                d.g.arrived();
            }
            WM_APP_FRAME => self.desk_frame(),
            WM_TIMER => match l.wp {
                TIMER_SETS_OUT => self.sets_out(),
                TIMER_MOVES => self.redraw_desk(),
                TIMER_MENU => self.desk_left(),
                _ => {}
            },
            WM_GETOBJECT => self.draw_desk(),
            WM_CLOSE => self.close_desk(),
            WM_ACTIVATE => {
                d.cursor.lost_keyboard(hwnd);
                self.desk_left();
            }
            WM_MOUSEMOVE => self.desk_moved(l.lp),
            WM_MOUSELEAVE => {
                d.tracking = false;
                d.hover.set_pointer(None);
                self.light_desk(false);
                if self.point_desk(None) {
                    self.redraw_desk();
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.desk_pressed(l.lp),
            WM_LBUTTONUP => self.desk_released(l.lp),
            WM_CAPTURECHANGED => {
                (d.dragging, d.press, d.bar_drag) = (None, None, None);
                let _ = d.g.visual.release();
                if std::mem::take(&mut d.pressed_in) && self.with_desk(None, |p, ctx| p.on_press_end(false, ctx)) == Some(true) {
                    self.redraw_desk();
                }
            }
            WM_RBUTTONUP => self.desk_menu(l.lp),
            WM_MBUTTONUP => {}
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => self.desk_wheel(l),
            WM_KEYDOWN | WM_SYSKEYDOWN => self.desk_key(if l.msg == WM_SYSKEYDOWN { VK_APPS } else { VIRTUAL_KEY(l.wp as u16) }),
            WM_CHAR => {
                let used = std::mem::take(&mut d.used);
                if let Some(c) = joined(&mut d.half_char, l.wp as u16).filter(|_| !used) {
                    self.desk_typed(c);
                }
            }
            WM_IME_STARTCOMPOSITION => {
                d.composed.clear();
                d.cursor.composing(hwnd, true);
            }
            WM_IME_COMPOSITION => {
                if let Some(done) = &l.typed.0 {
                    self.desk_retype(done);
                    if let Some(d) = self.desk.open.as_mut() {
                        d.composed.clear();
                    }
                }
                if l.typed.0.is_none() || l.typed.1.is_some() {
                    self.desk_retype(l.typed.1.as_deref().unwrap_or_default());
                }
            }
            WM_IME_ENDCOMPOSITION => {
                self.desk_retype("");
                if let Some(d) = self.desk.open.as_mut() {
                    d.cursor.composing(hwnd, false);
                }
            }
            _ => {}
        }
    }

    /// Another window has the keyboard: it closes, unless that is the menu of a
    /// tray icon in it.
    fn desk_left(&mut self) {
        let Some(d) = self.desk.open.as_ref() else { return };
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == d.g.hwnd {
            return d.no_timer(TIMER_MENU);
        }
        if grow::waits_for_menu(d.spot.bar, d.g.rect()) {
            return d.timer(TIMER_MENU, MENU_MS);
        }
        self.close_desk();
    }

    fn desk_moved(&mut self, lp: isize) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let (x, y) = d.dip(lp);
        if let Some((info, into)) = d.scroll.zip(d.bar_drag) {
            let to = crate::ui::glide::on_pixel(info.offset_for(info.along(x, y) - into), d.g.scale());
            d.glide.jump(to);
            self.with_desk(None, |p, _| p.set_scroll(to));
            return self.draw_desk();
        }
        if d.dragging.is_some() {
            return self.drag_desk(x, false);
        }
        if d.pressed_in {
            self.with_desk(None, |p, _| p.on_press_move(x, y));
            return self.redraw_desk();
        }
        if let Some((_, _, a)) = d.press.take_if(|(px, py, _)| (x - *px).hypot(y - *py) >= DRAG_START_DIP) {
            return self.desk_action(&a);
        }
        if !d.tracking {
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: d.g.hwnd, dwHoverTime: 0 };
            d.tracking = unsafe { TrackMouseEvent(&mut t).is_ok() };
        }
        d.hover.set_pointer(Some((x, y)));
        self.light_desk(true);
        if self.point_desk(Some((x, y))) {
            self.redraw_desk();
        }
    }

    fn desk_pressed(&mut self, lp: isize) {
        let light = crate::render::play::light_on(self.cfg.current.active_theme());
        let Some(d) = self.desk.open.as_mut() else { return };
        let (x, y) = d.dip(lp);
        let (hwnd, s, at) = (d.g.hwnd, d.g.scale(), if crate::i18n::rtl() { d.size.0 - x } else { x });
        let hold = || unsafe {
            SetCapture(hwnd);
        };
        d.g.visual.press((at * s, y * s), s, light).unwrap_or_else(|e| log::debug(&format!("the light of a click failed: {e}")));
        if d.ring.take().is_some() {
            self.draw_desk();
        }
        let Some(d) = self.desk.open.as_mut() else { return };
        if let Some(i) = d.scroll.filter(|i| i.grabs(x, y)) {
            d.bar_drag = Some(i.along(x, y) - i.thumb_start());
            return hold();
        }
        let hit = hit_test(&d.hits, x, y).cloned();
        d.press = hit.as_ref().and_then(|h| drag_out(&h.action)).map(|a| (x, y, a));
        if let Some(h) = hit.filter(|h| h.drag && drag_out(&h.action).is_none()) {
            d.dragging = Some((h.rect, h.action));
            hold();
            return self.drag_desk(x, false);
        }
        if self.with_desk(None, |p, ctx| p.on_press(x, y, ctx)) == Some(true) {
            if let Some(d) = self.desk.open.as_mut() {
                d.pressed_in = true;
            }
            hold();
            self.redraw_desk();
        }
    }

    fn desk_released(&mut self, lp: isize) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let (x, y) = d.dip(lp);
        let _ = d.g.visual.release();
        let hit = hit_test(&d.hits, x, y).map(|h| h.action.clone());
        let let_go = || unsafe {
            let _ = ReleaseCapture();
        };
        d.press = None;
        if d.bar_drag.take().is_some() {
            return let_go();
        }
        if d.dragging.is_some() {
            // Before letting go: that drops the drag.
            self.drag_desk(x, true);
            if let Some(d) = self.desk.open.as_mut() {
                d.dragging = None;
            }
            return let_go();
        }
        if std::mem::take(&mut d.pressed_in) {
            let again = self.with_desk(None, |p, ctx| p.on_press_end(true, ctx)) == Some(true);
            let_go();
            if again {
                self.redraw_desk();
            }
            return;
        }
        if let Some(a) = hit {
            self.desk_action(&a);
        }
    }

    /// A right click: what can be done with something that was copied, or with the
    /// text in a box.
    fn desk_menu(&mut self, lp: isize) {
        use crate::clipboard::panel::ClipAction;
        let Some(d) = self.desk.open.as_ref() else { return };
        let ((x, y), hwnd) = (d.dip(lp), d.g.hwnd);
        let under = hit_test(&d.hits, x, y).map(|h| h.action.clone());
        // An icon of the tray is its app's.
        if let Some(a) = under.as_ref().and_then(crate::ui::hit::right_click) {
            return self.desk_action(&a);
        }
        match under {
            Some(Action::Clip(ClipAction::Copy(id))) => self.desk_action(&Action::Clip(ClipAction::Menu(id))),
            Some(a) if is_typing_box(&a) => {
                self.desk_action(&a);
                let Some(on) = self.with_desk(Some(&a), |p, _| p.field().map(|f| f.clicked())).flatten() else { return };
                // What is chosen is done as its keys would do it (`app::picked`).
                crate::window::text_menu::show(hwnd, on, crate::clipboard::watch::has_text(), self.cfg.current.active_theme(), &self.tx);
            }
            _ => {}
        }
    }

    fn desk_wheel(&mut self, l: &Letter) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let delta = ((l.wp >> 16) & 0xFFFF) as i16 as i32;
        let delta = if l.msg == WM_MOUSEHWHEEL { -delta } else { delta };
        let (x, y) = d.dip_on_screen(l.lp);
        let under = hit_test(&d.hits, x, y).map(|h| h.action.clone());
        let info = d.scroll.filter(|i| i.over(x, y) && animations_on());
        self.with_desk(under.as_ref(), |p, _| p.on_hover(x, y));
        if let Some(info) = info
            && self.with_desk(None, |p, _| p.smooth_wheel()) == Some(true)
            && let Some(d) = self.desk.open.as_mut()
        {
            if !d.glide.moving() {
                d.glide.jump(info.offset);
            }
            if info.bar {
                d.glide.wheel(delta, info.step * crate::ui::glide::BOOST, info.max());
            } else {
                d.glide.wheel_pages(delta, info.step, info.max(), crate::ui::glide::now_ms());
            }
            return self.start_desk_glide();
        }
        if self.with_desk(under.as_ref(), |p, _| p.on_wheel(delta)) == Some(true) {
            self.redraw_desk();
        }
    }

    fn desk_key(&mut self, key: VIRTUAL_KEY) {
        let typing = self.desk_types();
        let Some(d) = self.desk.open.as_mut() else { return };
        let does = meant(key, d.ring.is_some(), typing, focus::is_held(VK_SHIFT), crate::i18n::rtl());
        d.used = !matches!(does, Meant::Theirs);
        match does {
            Meant::Close => self.close_desk(),
            Meant::Step(by) => self.step_desk(by),
            Meant::Go(way) => self.move_desk(way),
            Meant::Click => {
                let Some(h) = d.ring.clone().filter(|h| !h.drag || drag_out(&h.action).is_some()) else { return };
                self.desk_action(&h.action);
            }
            Meant::Theirs => {
                let Some(id) = self.typing_tab() else { return };
                let took = self.on_desk_tab(id, |p, ctx| p.on_key(key, ctx) || p.field().is_some_and(|f| f.active() && f.on_key(key)));
                if took == Some(true) {
                    self.redraw_desk();
                }
            }
        }
    }

    fn desk_typed(&mut self, c: char) {
        let Some(id) = self.typing_tab() else { return };
        if self.on_desk_tab(id, |p, ctx| p.on_char(c, ctx)) == Some(true) {
            if let Some(d) = self.desk.open.as_mut() {
                d.ring = None;
            }
            self.redraw_desk();
        }
    }

    /// What is composed is typed into the box as it changes.
    fn desk_retype(&mut self, want: &str) {
        let Some(id) = self.typing_tab() else { return };
        let Some(d) = self.desk.open.as_mut() else { return };
        let (back, add) = ime_steps(&d.composed, want);
        d.composed = want.to_string();
        let changed = self.on_desk_tab(id, |p, ctx| {
            let mut changed = false;
            for _ in 0..back {
                changed |= p.on_key(VK_BACK, ctx);
                changed |= p.on_char('\u{8}', ctx);
            }
            add.chars().fold(changed, |all, c| p.on_char(c, ctx) | all)
        });
        if changed == Some(true) {
            self.redraw_desk();
        }
    }

    /// Tab: the ring goes to the next thing that can be clicked.
    fn step_desk(&mut self, by: isize) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let rects: Vec<RectF> = d.hits.iter().map(|h| h.rect).collect();
        let all = focus::uncovered(&rects);
        let now = d.ring.as_ref().and_then(|r| all.iter().position(|&i| d.hits[i] == *r));
        let Some(next) = focus::step(now, by, all.len()).map(|n| d.hits[all[n]].clone()) else { return };
        self.ring_desk(next);
    }

    /// An arrow: a slider moves, or the ring goes to the nearest thing that way.
    fn move_desk(&mut self, way: (f32, f32)) {
        let Some(ring) = self.desk.open.as_ref().and_then(|d| d.ring.clone()) else { return };
        if way.0 != 0.0
            && ring.drag
            && drag_out(&ring.action).is_none()
            && let Some(Some(v)) = self.with_desk(Some(&ring.action), |p, _| p.value_of(&ring.action))
        {
            return self.desk_action(&drag_action(&ring.action, (v + way.0 * focus::NUDGE).clamp(0.0, 1.0), true));
        }
        let Some(d) = self.desk.open.as_ref() else { return };
        let rects: Vec<RectF> = d.hits.iter().map(|h| h.rect).collect();
        let all = focus::uncovered(&rects);
        let to = focus::go(&all.iter().map(|&i| rects[i]).collect::<Vec<_>>(), ring.rect, way).map(|n| d.hits[all[n]].clone());
        if let Some(h) = to {
            self.ring_desk(h);
        }
    }

    /// Puts the ring around `h`, all of which comes into sight.
    fn ring_desk(&mut self, h: HitRegion) {
        let Some(d) = self.desk.open.as_mut() else { return };
        let (x, y) = (h.rect.x + h.rect.w / 2.0, h.rect.y + h.rect.h / 2.0);
        let info = d.scroll.filter(|i| i.bar && i.over(x, y));
        let by = info.map_or(0.0, |i| focus::reveal((h.rect.y, h.rect.h), (i.view.y, i.view.h)));
        d.ring = Some(h);
        if let Some(i) = info.filter(|_| by.abs() > 0.5) {
            let to = crate::ui::glide::on_pixel((i.offset + by).clamp(0.0, i.max()), d.g.scale());
            d.glide.jump(to);
            self.with_desk(None, |p, _| p.set_scroll(to));
        }
        self.draw_desk();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panels::Load;

    const QUICK: DockShows = DockShows::Tall(Tall::Quick(QuickPage::Main));
    const WIFI: DockShows = DockShows::Tall(Tall::Quick(QuickPage::Wifi));
    const CPU: DockShows = DockShows::Tall(Tall::Load(Load::Cpu));
    const MEMORY: DockShows = DockShows::Tall(Tall::Load(Load::Memory));

    #[test]
    fn everything_the_dock_can_open_has_a_tab_too() {
        assert_eq!((tab_for(WIFI), tab_for(DockShows::Home), tab_for(CPU)), (PanelId::Controls, PanelId::Home, PanelId::TaskMgr));
    }

    #[test]
    fn asked_for_again_it_closes_and_the_same_glass_goes_on_to_a_neighbour() {
        assert_eq!(does(QUICK, None), Does::Opens);
        // On whatever page it is.
        assert_eq!(does(QUICK, Some((WIFI, true, true))), Does::Closes);
        // The clock is on the same island as the signs, the memory floats as the processor does.
        assert_eq!(does(DockShows::Home, Some((QUICK, true, true))), Does::Turns);
        assert_eq!(does(MEMORY, Some((CPU, true, true))), Does::Turns);
        // From one that floats to one that grows, or on another screen's dock.
        assert_eq!(does(QUICK, Some((CPU, true, false))), Does::Changes);
        assert_eq!(does(CPU, Some((CPU, false, true))), Does::Changes);
    }

    #[test]
    fn home_at_the_dock_leaves_the_music_on_the_island() {
        let c = Config::default();
        let all = owners(&c, DockShows::Home);
        assert!(!all.contains(&PanelId::Music) && all.contains(&PanelId::Todo) && all.contains(&PanelId::Widgets));
        // What lies on the shelf is above what was copied, and changes too.
        assert!(all.contains(&PanelId::Clipboard) && all.contains(&PanelId::Shelf));
        assert_eq!(owners(&c, CPU), [PanelId::TaskMgr]);
    }

    #[test]
    fn keys_go_through_the_page_and_into_its_boxes() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_UP};
        let key = |k, ring, typing| meant(k, ring, typing, false, false);
        assert_eq!(key(VK_ESCAPE, true, false), Meant::Close);
        assert_eq!(key(VK_ESCAPE, false, true), Meant::Theirs, "it leaves the box first");
        assert_eq!((key(VK_TAB, false, true), meant(VK_TAB, true, false, true, false)), (Meant::Step(1), Meant::Step(-1)));
        assert_eq!((key(VK_RETURN, true, false), key(VK_RETURN, false, true)), (Meant::Click, Meant::Theirs));
        assert_eq!((key(VK_DOWN, false, true), key(VK_LEFT, false, true)), (Meant::Step(1), Meant::Theirs), "the cursor's in a box, but down leaves it");
        assert_eq!((key(VK_UP, true, false), key(VK_LEFT, true, false)), (Meant::Go((0.0, -1.0)), Meant::Go((-1.0, 0.0))));
    }
}
