//! What the Settings window shows, and where: the pages at its side, and the
//! rows of the open one in a list that scrolls by itself (`render::list`). It is
//! measured first, drawn then, a part at a time, and each row says as it is drawn
//! what can be pressed in it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;

use super::about;
use super::apps::{self, AppsHit};
use super::calendars::{self, CalHit};
use super::model::{Control, Does, Page, Row, Typed, chosen_language, languages, slider_toml};
use super::more::{Block, Press};
use super::notes::Release;
use super::notes_view::{self, NotesHit};
use super::tray::{self, TrayApp, TrayHit};
use super::widgets::{self, BUTTON_H, INSET, R_CARD};
use crate::access::{Role, names::Place};
use crate::calendar::feeds;
use crate::config::{self, Config, Rgba, Theme};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::PanelId;
use crate::ui::field::Field;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::hover::Shape;

/// The window, and the part of the screen it leaves free where that is small.
pub const SIZE: (f32, f32) = (880.0, 620.0);
pub const LEAVES: (f32, f32) = (24.0, 90.0);
/// The glass's corners.
pub const RADIUS: f32 = 28.0;
/// The side with the pages.
const NAV: f32 = 216.0;
const NAV_IN: (f32, f32) = (12.0, 14.0);
const NAV_TOP: f32 = NAV_IN.1 + 52.0;
const NAV_H: f32 = 40.0;
const R_NAV: f32 = 10.0;
/// The page: from the line beside it, and from the upper and lower edge.
const PAGE_IN: (f32, f32) = (26.0, 16.0);
/// Its title's height, and where the rows begin.
const HEAD_H: f32 = 42.0;
pub const TOP: f32 = PAGE_IN.1 + HEAD_H + 8.0;
/// Room under the last row.
const BOTTOM: f32 = 12.0;

/// A row without a second line, and with one; between two of them.
const ROW_H: f32 = 44.0;
const ROW_SUB_H: f32 = 56.0;
const GAP: f32 = 6.0;
/// One more line of words below its name.
const LINE: f32 = 16.0;
/// A heading, and the room above it.
const SECTION: f32 = 28.0;
const SECTION_GAP: f32 = 8.0;
/// Between a row's words and its control.
const WORDS_GAP: f32 = 14.0;
/// The part of a row a picker may take; a wider one becomes a menu.
const PICKER_MOST: f32 = 0.62;
const MENU_MOST: f32 = 0.5;
const FIELD_PART: f32 = 0.36;
const FIELD_H: f32 = 34.0;
const SLIDER: (f32, f32) = (176.0, 28.0);
const VALUE_W: f32 = 62.0;
/// A town that is offered below the box.
const TOWN_H: f32 = 30.0;
/// Theme cards.
const SWATCH: (f32, f32) = (104.0, 58.0);
const SWATCH_GAP: f32 = 12.0;

/// No font has a sign for the island: it is drawn.
pub const ISLAND: char = '\0';
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_BACK: char = '\u{E72B}';

#[derive(Clone, Debug)]
pub enum Hit {
    Nav(usize),
    Close,
    Toggle(&'static str, &'static str, bool),
    /// The row's switch for other values than true and false.
    Flip(usize, bool),
    Quiet(bool),
    Choice(&'static str, &'static str, &'static str),
    /// Opens the menu with the row's choices.
    Menu(usize),
    Slider(usize, RectF),
    /// Types into the row's box.
    Type(usize),
    Town(String),
    Do(Does),
    Panel(&'static str, bool),
    Theme(String),
    Unmute(String),
    /// Keep the clipboard copies of this app again.
    Unskip(String),
    OpenData,
    OpenConfig,
    /// Save a backup, choose one, put the chosen one in place, or not.
    Export,
    ChooseBackup,
    Restore,
    ForgetBackup,
    CheckUpdate,
    InstallUpdate,
    /// Open What's new, on the newest version.
    WhatsNew,
    Notes(NotesHit),
    /// From What's new back to Data & about.
    NotesBack,
    Cal(CalHit),
    Apps(AppsHit),
    Tray(TrayHit),
    Block(&'static dyn Block, Press),
}

/// Where the keyboard is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// A page at the side.
    Nav(usize),
    /// On the open page: which row, and which of the things to press in it.
    Row(usize, usize),
    /// In What's new.
    Note(usize),
}

/// The box that is typed in.
pub struct Typing {
    pub row: usize,
    pub field: Field,
    /// What a keyboard that composes has typed so far of its word.
    pub ime: String,
}

/// A row in its place in the list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub row: usize,
    pub card: RectF,
    /// How much its words below the name need besides one line.
    more: f32,
    /// Its choices are in a menu.
    menu: bool,
}

/// Where everything of the open page is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    pub rows: Vec<Placed>,
    heads: Vec<(f32, &'static str)>,
    pub total: f32,
}

impl Laid {
}

/// What the window shows, and everything needed to draw it.
pub struct View {
    pub pages: Vec<Page>,
    pub page: usize,
    pub cfg: Config,
    /// Slider being dragged: (row, track, value shown).
    pub drag: Option<(usize, RectF, f32)>,
    /// Whose steps "Your calendars" shows.
    pub provider: usize,
    /// What the last Paste link found wrong.
    pub apps_said: Option<&'static str>,
    /// Why the last change wasn't saved, until one is.
    pub unsaved: Option<String>,
    /// The window in DIPs.
    pub size: (f32, f32),
    /// What's new is open, on this version (its place in `releases`).
    pub notes: Option<usize>,
    /// The versions' notes, read while What's new is open.
    pub releases: Vec<Release>,
    /// The icons by the clock, as last looked at.
    pub tray: Vec<TrayApp>,
    /// Windows' Do not disturb, as last looked at.
    pub quiet: bool,
    pub typing: Option<Typing>,
    /// The places called as was typed, to choose from.
    pub towns: Vec<String>,
    /// What Enter would press, while the keyboard is used.
    pub focus: Option<Spot>,
    pub laid: Laid,
    /// What can be pressed in each row that has been drawn, in the list's own
    /// coordinates; those of What's new count as row 0.
    pub in_rows: RefCell<BTreeMap<usize, Vec<(RectF, Hit)>>>,
    /// The shapes drawn there, for the light under the pointer.
    pub shapes: RefCell<Vec<Shape>>,
    /// The typing's caret as drawn last, as it shows in the list.
    pub caret: Cell<Option<RectF>>,
}

impl View {
    pub fn new(pages: Vec<Page>, cfg: Config, size: (f32, f32)) -> View {
        View {
            pages,
            page: 0,
            cfg,
            drag: None,
            provider: 0,
            apps_said: None,
            unsaved: None,
            size,
            notes: None,
            releases: Vec::new(),
            tray: Vec::new(),
            quiet: false,
            typing: None,
            towns: Vec::new(),
            focus: None,
            laid: Laid::default(),
            in_rows: RefCell::default(),
            shapes: RefCell::default(),
            caret: Cell::new(None),
        }
    }

    pub fn rows(&self) -> &[Row] {
        &self.pages[self.page].rows
    }

    /// Where the list is in the window, before it is mirrored.
    pub fn list_at(&self) -> RectF {
        let x = NAV + PAGE_IN.0;
        RectF { x, y: TOP, w: self.size.0 - x - PAGE_IN.0, h: self.size.1 - TOP - PAGE_IN.1 }
    }

    /// Page `i` at the side: lower where there is less room.
    pub fn nav_rect(&self, i: usize) -> RectF {
        let step = ((self.size.1 - NAV_TOP - NAV_IN.1) / self.pages.len().max(1) as f32).min(NAV_H);
        RectF { x: NAV_IN.0, y: NAV_TOP + i as f32 * step + 2.5, w: NAV - 2.0 * NAV_IN.0, h: (step - 5.0).max(20.0) }
    }

    /// Back from What's new to the page it was opened from.
    pub fn close_notes(&mut self) {
        self.notes = None;
        self.releases = Vec::new();
    }

    // ------------------------------------------------------- its measure

    /// Where everything of the open page goes: once more whenever something on it
    /// is another.
    pub fn measure(&self, p: &Painter) -> Laid {
        let w = self.list_at().w;
        let mut out = Laid::default();
        if let Some(shown) = self.notes {
            out.total = notes_view::height(p, w, &self.releases, shown) + BOTTOM;
            return out;
        }
        let mut y = 0.0;
        for (i, row) in self.rows().iter().enumerate().filter(|(_, r)| r.shows(&self.cfg)) {
            if let Some(s) = row.section {
                y += SECTION_GAP;
                out.heads.push((y, s));
                y += SECTION;
            }
            let (menu, control) = self.control_w(p, row, w);
            let words = w - 2.0 * INSET - if control > 0.0 { control + WORDS_GAP } else { 0.0 };
            let more = if row.desc.is_empty() { 0.0 } else { (widgets::lines_h(p, tr(row.desc), words, &widgets::hint(p)) / LINE).round().max(1.0) * LINE - LINE };
            let h = self.height(p, row, w) + more;
            out.rows.push(Placed { row: i, card: RectF { x: 0.0, y, w, h }, more, menu });
            y += h + GAP;
        }
        out.total = y + BOTTOM - GAP;
        out
    }

    fn height(&self, p: &Painter, row: &Row, w: f32) -> f32 {
        match &row.control {
            Control::Note => widgets::lines_h(p, tr(row.label), w - 8.0, &note_style(p)) + 8.0,
            Control::Themes => 44.0 + self.cfg.themes.len().div_ceil(themes_in_row(w)) as f32 * (SWATCH.1 + SWATCH_GAP) + 4.0,
            Control::AiAssistants => apps::assistants_height(&self.cfg, w),
            Control::AiAdd => apps::add_height(&self.cfg, w),
            Control::Player => apps::player_height(&self.cfg, w),
            Control::Muted => chips_h(p, &self.cfg.notifications.muted_apps, w),
            Control::Skipped => chips_h(p, &self.cfg.clipboard.skip_apps, w),
            Control::DataFolder => about::DATA_H,
            Control::Backup => about::backup_h(),
            Control::Updates => about::updates_h(p, w),
            Control::Calendars => calendars::height(feeds::feeds().len()),
            Control::TrayIcons => tray::height(&self.tray, w),
            Control::Block(b) => b.height(&self.cfg, w),
            Control::Text(Typed::Town) if !self.towns.is_empty() => ROW_SUB_H + self.towns.len() as f32 * TOWN_H + 8.0,
            _ if row.desc.is_empty() => ROW_H,
            _ => ROW_SUB_H,
        }
    }

    /// How wide a row's control is, so its words stop short of it, and whether
    /// its choices need a menu: many of them, or long words, leave no room for the
    /// row's own.
    fn control_w(&self, p: &Painter, row: &Row, w: f32) -> (bool, f32) {
        let inner = w - 2.0 * INSET;
        match &row.control {
            Control::Toggle { .. } | Control::Flip { .. } | Control::Quiet | Control::Panel(_) => (false, parts::SWITCH.0),
            Control::Choice { options, .. } => {
                let names = labels(options);
                let side_by_side = widgets::segments_width(p, &names);
                let name = p.text_width(tr(row.label), &widgets::name(p));
                if side_by_side <= inner * PICKER_MOST && name <= inner - side_by_side - WORDS_GAP {
                    (false, side_by_side)
                } else {
                    (true, widgets::pick_w(p, &names).min(inner * MENU_MOST))
                }
            }
            Control::Language => {
                let names: Vec<&str> = languages().into_iter().map(|(_, n)| tr(n)).collect();
                (true, widgets::pick_w(p, &names).min(inner * MENU_MOST))
            }
            Control::Slider { .. } => (false, SLIDER.0 + VALUE_W),
            Control::Text(_) => (false, inner * FIELD_PART),
            Control::Button { words, .. } => (false, widgets::button_w(p, tr(words))),
            Control::Caps { keys, .. } => (false, caps_w(p, &keys(&self.cfg))),
            _ => (false, 0.0),
        }
    }

    // ------------------------------------------------------- the frame

    /// All but the list: the pages at the side, the title and the cross.
    pub fn draw_frame(&self, p: &mut Painter, hits: &mut Vec<(RectF, Hit)>) {
        let (w, h) = self.size;
        draw_brand(p);
        for (i, page) in self.pages.iter().enumerate() {
            let (r, on) = (self.nav_rect(i), i == self.page);
            if on {
                p.ring(r, R_NAV.min(r.h / 2.0));
            }
            p.light_as(r, R_NAV.min(r.h / 2.0));
            let ink = if on { p.theme.accent } else { p.theme.dim() };
            match page.glyph {
                ISLAND => draw_pill(p, r.x + 20.0, r.y + r.h / 2.0, ink),
                glyph => p.icon(glyph, RectF { x: r.x + 11.0, w: 18.0, ..r }, 15.0, ink),
            }
            let x = r.x + 40.0;
            p.text(tr(page.title), RectF { x, w: r.x + r.w - x - 8.0, ..r }, &widgets::style(13.0, if on { 600 } else { 400 }, p.theme.text));
            hits.push((r, Hit::Nav(i)));
        }
        p.round_rect(RectF { x: NAV, y: 16.0, w: 1.0, h: h - 32.0 }, 0.0, p.theme.line());
        let head = RectF { x: NAV + PAGE_IN.0, y: PAGE_IN.1, w: w - NAV - 2.0 * PAGE_IN.0 - 40.0, h: HEAD_H };
        let title = widgets::style(20.0, 600, p.theme.text);
        let mut x = head.x;
        let words = if self.notes.is_some() {
            let back = RectF { x: x - 6.0, y: head.y + 5.0, w: 32.0, h: 32.0 };
            parts::icon_button(p, back, GLYPH_BACK);
            p.call(back, tr("Back"), None);
            hits.push((back, Hit::NotesBack));
            x += 32.0;
            tr("What's new")
        } else {
            tr(self.pages[self.page].title)
        };
        p.text(words, RectF { x, w: head.x + head.w - x, ..head }, &title);
        if let Some(why) = &self.unsaved {
            let from = x + p.text_width(words, &title).ceil() + 18.0;
            let st = TextStyle { align: Align::Right, ..widgets::style(12.0, 600, p.theme.bad()) };
            p.text(why, RectF { x: from, w: (head.x + head.w - from).max(0.0), ..head }, &st);
        }
        let close = RectF { x: w - PAGE_IN.0 - 33.0, y: head.y + 5.0, w: 32.0, h: 32.0 };
        parts::icon_button(p, close, GLYPH_CLOSE);
        p.call(close, tr("Close"), None);
        hits.push((close, Hit::Close));
    }

    /// Whether the window can be moved by this point: its empty head, and the
    /// place with its name.
    pub fn moves_by(&self, (x, y): (f32, f32), hits: &[(RectF, Hit)]) -> bool {
        y < if x < NAV { NAV_TOP } else { TOP - 6.0 } && !hits.iter().any(|(r, _)| r.contains(x, y))
    }

    // ------------------------------------------------------- the list

    /// The part `range` of the list. What can be pressed in each row it draws is
    /// noted.
    pub fn draw_list(&self, p: &mut Painter, range: Range<f32>) {
        p.keep_shapes();
        if let Some(shown) = self.notes {
            let mut got = Vec::new();
            notes_view::draw(p, 0.0, 0.0, self.list_at().w, &self.releases, shown, &mut got);
            self.in_rows.borrow_mut().insert(0, got.into_iter().map(|(r, h)| (r, Hit::Notes(h))).collect());
        } else {
            for (y, words) in &self.laid.heads {
                if *y < range.end && y + SECTION > range.start {
                    p.text(tr(words), RectF { x: 4.0, y: *y, w: self.list_at().w - 8.0, h: SECTION }, &widgets::style(12.5, 600, p.theme.dim()));
                }
            }
            for at in self.laid.rows.iter().filter(|a| a.card.y < range.end && a.card.y + a.card.h > range.start) {
                if let Some(row) = self.rows().get(at.row) {
                    let mut hits = Vec::new();
                    self.draw_row(p, at, row, &mut hits);
                    self.in_rows.borrow_mut().insert(at.row, hits);
                }
            }
        }
        self.shapes.borrow_mut().extend(p.take_shapes());
    }

    /// Everything is drawn anew after this.
    pub fn forget_drawn(&self) {
        self.in_rows.borrow_mut().clear();
        self.shapes.borrow_mut().clear();
        self.caret.set(None);
    }

    fn draw_row(&self, p: &mut Painter, at: &Placed, row: &Row, hits: &mut Vec<(RectF, Hit)>) {
        let r = at.card;
        if let Control::Note = row.control {
            let st = note_style(p);
            return widgets::lines(p, tr(row.label), r.x + 4.0, r.y + 2.0, r.w - 8.0, &st);
        }
        widgets::card(p, r);
        let control = self.draw_control(p, at, row, hits);
        let faint = matches!(&row.control, Control::Caps { on, .. } if !on(&self.cfg));
        let words = RectF { x: r.x + INSET, w: (r.w - 2.0 * INSET - if control > 0.0 { control + WORDS_GAP } else { 0.0 }).max(0.0), ..r };
        let name = if faint { TextStyle { color: p.theme.faint(), ..widgets::name(p) } } else { widgets::name(p) };
        if row.desc.is_empty() && !row.control.is_block() {
            return p.text(tr(row.label), words, &name);
        }
        p.text(tr(row.label), RectF { y: r.y + 8.0, h: 20.0, ..words }, &name);
        let st = widgets::hint(p);
        if at.more > 0.0 {
            widgets::lines(p, tr(row.desc), words.x, r.y + 29.0, words.w, &st);
        } else if !row.desc.is_empty() {
            p.text(tr(row.desc), RectF { y: r.y + 28.0, h: 18.0, ..words }, &st);
        }
    }

    /// What is at the row's end or below its words. How much of its width that
    /// takes.
    fn draw_control(&self, p: &mut Painter, at: &Placed, row: &Row, hits: &mut Vec<(RectF, Hit)>) -> f32 {
        let r = at.card;
        // One line more of words, and a block begins that much lower.
        let below = RectF { y: r.y + at.more, h: r.h - at.more, ..r };
        let (cy, right) = (r.y + r.h / 2.0, r.x + r.w - INSET);
        let mut switch = |p: &mut Painter, on: bool, hit: Hit| {
            parts::switch(p, right, cy, if on { 1.0 } else { 0.0 });
            hits.push((r, hit));
            parts::SWITCH.0
        };
        match &row.control {
            Control::Toggle { table, key, get } => {
                let on = get(&self.cfg);
                return switch(p, on, Hit::Toggle(table, key, !on));
            }
            Control::Flip { get, .. } => {
                let on = get(&self.cfg);
                return switch(p, on, Hit::Flip(at.row, !on));
            }
            Control::Quiet => return switch(p, self.quiet, Hit::Quiet(!self.quiet)),
            Control::Panel(name) => {
                let on = self.cfg.panels.iter().any(|p| p == name);
                return switch(p, on, Hit::Panel(name, !on));
            }
            Control::Choice { table, key, options, get } => {
                let (names, cur) = (labels(options), get(&self.cfg));
                let chosen = options.iter().position(|(v, _)| *v == cur);
                let (_, w) = self.control_w(p, row, r.w);
                if at.menu {
                    let b = RectF { x: right - w, y: cy - BUTTON_H / 2.0, w, h: BUTTON_H };
                    let label = chosen.map_or("", |i| names[i]);
                    widgets::pick(p, b, label);
                    p.call(b, &format!("{}: {label}", tr(row.label)), None);
                    hits.push((b, Hit::Menu(at.row)));
                } else {
                    let cells = widgets::segments(p, right - w, cy, &names, chosen);
                    for (i, (cell, option)) in cells.iter().zip(&names).enumerate() {
                        p.call(*cell, &format!("{}: {option}", tr(row.label)), Some(chosen == Some(i)));
                    }
                    hits.extend(cells.into_iter().zip(options.iter()).map(|(s, (v, _))| (s, Hit::Choice(table, key, v))));
                }
                return w;
            }
            Control::Language => {
                let (_, w) = self.control_w(p, row, r.w);
                let b = RectF { x: right - w, y: cy - BUTTON_H / 2.0, w, h: BUTTON_H };
                let code = chosen_language(&self.cfg.general.language);
                let label = languages().into_iter().find(|(c, _)| *c == code).map_or("", |(_, n)| tr(n));
                widgets::pick(p, b, label);
                p.call(b, &format!("{}: {label}", tr(row.label)), None);
                hits.push((b, Hit::Menu(at.row)));
                return w;
            }
            Control::Slider { .. } => return self.draw_slider(p, right, cy, at.row, row, hits),
            Control::Text(typed) => return self.draw_text(p, r, right, at, *typed, hits),
            Control::Button { words, does } => {
                let w = widgets::button_w(p, tr(words));
                let b = widgets::button(p, right - w, cy - BUTTON_H / 2.0, tr(words));
                hits.push((b, Hit::Do(*does)));
                return w;
            }
            Control::Caps { keys, on } => return draw_caps(p, right, cy, &keys(&self.cfg), on(&self.cfg)),
            Control::Note => {}
            Control::Themes => self.draw_themes(p, below, hits),
            Control::Muted => {
                let hint = tr("None. Use the bell-off button on a notification to mute its app.");
                draw_chips(p, below, &self.cfg.notifications.muted_apps, hint, Hit::Unmute, hits);
            }
            Control::Skipped => {
                let hint = tr("None. Right-click a clipboard item to skip its app.");
                draw_chips(p, below, &self.cfg.clipboard.skip_apps, hint, Hit::Unskip, hits);
            }
            Control::DataFolder => about::draw_data(p, below, hits),
            Control::Backup => about::draw_backup(p, below, hits),
            Control::Updates => about::draw_updates(p, below, hits),
            Control::Calendars => {
                let mut got = Vec::new();
                calendars::draw(p, below, self.provider, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Cal(h))));
            }
            Control::Block(b) => {
                let mut got = Vec::new();
                b.draw(p, below, &self.cfg, &mut got);
                hits.extend(got.into_iter().map(|(r, what)| (r, Hit::Block(*b, what))));
            }
            Control::TrayIcons => {
                let mut got = Vec::new();
                tray::draw(p, below, &self.tray, &self.cfg.taskbar, &mut got);
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Tray(h))));
            }
            Control::AiAssistants | Control::AiAdd | Control::Player => {
                let mut got = Vec::new();
                match row.control {
                    Control::AiAssistants => apps::draw_assistants(p, below, &self.cfg, &mut got),
                    Control::AiAdd => apps::draw_add(p, below, &self.cfg, self.apps_said.map(tr), &mut got),
                    _ => apps::draw_player(p, below, &self.cfg, &mut got),
                }
                hits.extend(got.into_iter().map(|(r, h)| (r, Hit::Apps(h))));
            }
        }
        0.0
    }

    fn draw_slider(&self, p: &mut Painter, right: f32, cy: f32, i: usize, row: &Row, hits: &mut Vec<(RectF, Hit)>) -> f32 {
        let Control::Slider { min, max, step, unit, get, .. } = &row.control else { return 0.0 };
        let v = match self.drag {
            Some((di, _, dv)) if di == i => dv,
            _ => get(&self.cfg),
        };
        let track = RectF { x: right - SLIDER.0, y: cy - SLIDER.1 / 2.0, w: SLIDER.0, h: SLIDER.1 };
        parts::slider(p, track, (v - min) / (max - min), None);
        let n = slider_toml(v, *step);
        let words = match *unit {
            " min" => format!("{n} {}", tr("min")),
            " s" => trf("{} s", &[&n]),
            // Whole seconds and more are read more easily as such.
            " ms" if *max >= 2000.0 => trf("{} s", &[&(v / 1000.0)]),
            unit => format!("{n}{unit}"),
        };
        let st = TextStyle { align: Align::Right, ..widgets::style(12.5, 400, p.theme.dim()) };
        p.text(&words, RectF { x: track.x - VALUE_W, y: cy - 9.0, w: VALUE_W - 12.0, h: 18.0 }, &st);
        hits.push((track, Hit::Slider(i, track)));
        SLIDER.0 + VALUE_W
    }

    /// What stands in the box of a row while nobody types there.
    pub fn text_of(&self, typed: Typed) -> String {
        match typed {
            Typed::Key { get, .. } => get(&self.cfg).to_string(),
            Typed::Town => self.cfg.widgets.place.clone(),
            Typed::Calendar | Typed::Limits => String::new(),
        }
    }

    fn draw_text(&self, p: &mut Painter, r: RectF, right: f32, at: &Placed, typed: Typed, hits: &mut Vec<(RectF, Hit)>) -> f32 {
        let w = (r.w - 2.0 * INSET) * FIELD_PART;
        let head = ROW_SUB_H + at.more;
        let b = RectF { x: right - w, y: r.y + (head - FIELD_H) / 2.0, w, h: FIELD_H };
        let hint = match typed {
            Typed::Key { hint, .. } => tr(hint),
            Typed::Town => tr("Search for a town"),
            Typed::Calendar => "https://…",
            Typed::Limits => "C:\\…\\limits.json",
        };
        let typing = self.typing.as_ref().filter(|t| t.row == at.row);
        let inside = parts::field_box(p, b, typing.is_some(), None);
        match typing {
            Some(t) => {
                t.field.draw(p, inside, "", 13.0);
                // It goes to the compositor, and Windows is told of it too.
                if let Some(c) = p.take_caret() {
                    self.caret.set(Some(c));
                    p.text_cursor(p.mirrored().map_or(c, |w| crate::ui::painter::mirror_x(c, w)));
                }
            }
            None => {
                let now = self.text_of(typed);
                let (words, ink) = if now.is_empty() { (hint, p.theme.faint()) } else { (now.as_str(), p.theme.text) };
                p.text(words, inside, &widgets::style(13.0, 400, ink));
            }
        }
        hits.push((b, Hit::Type(at.row)));
        if typed_is_town(typed) {
            for (i, town) in self.towns.iter().enumerate() {
                let line = RectF { x: r.x + 6.0, y: r.y + head + i as f32 * TOWN_H, w: r.w - 12.0, h: TOWN_H };
                p.light_as(line, 10.0);
                p.text(town, RectF { x: line.x + 10.0, w: line.w - 20.0, ..line }, &widgets::style(13.0, 400, p.theme.text));
                hits.push((line, Hit::Town(town.clone())));
            }
        }
        w
    }

    fn draw_themes(&self, p: &mut Painter, r: RectF, hits: &mut Vec<(RectF, Hit)>) {
        let in_row = themes_in_row(r.w);
        let step = (r.w - 2.0 * INSET - SWATCH.0) / (in_row.max(2) - 1) as f32;
        for (i, name) in self.cfg.theme_names().into_iter().enumerate() {
            let Some(t) = self.cfg.themes.get(name) else { continue };
            let card = RectF { x: r.x + INSET + (i % in_row) as f32 * step, y: r.y + 40.0 + (i / in_row) as f32 * (SWATCH.1 + SWATCH_GAP), w: SWATCH.0, h: SWATCH.1 };
            let on = *name == self.cfg.theme;
            if on {
                p.ring(card.inset(-3.0), 15.0);
            }
            draw_swatch(p, card, t, &theme_name(name));
            p.call(card, &theme_name(name), Some(on));
            hits.push((card, Hit::Theme(name.to_string())));
        }
    }

    // ------------------------------------------------------- what is there

    /// What can be pressed in this row, as drawn last.
    pub fn in_row(&self, row: usize) -> Vec<(RectF, Hit)> {
        self.in_rows.borrow().get(&row).cloned().unwrap_or_default()
    }

    /// What is under a point of the list.
    pub fn hit_in_list(&self, (x, y): (f32, f32)) -> Option<(RectF, Hit)> {
        self.in_rows.borrow().values().flatten().rev().find(|(r, _)| r.contains(x, y)).cloned()
    }

    /// What Enter would press in the list, if the keyboard is there.
    pub fn ringed(&self) -> Option<(RectF, Hit)> {
        match self.focus? {
            Spot::Nav(_) => None,
            Spot::Note(i) => self.in_row(0).get(i).cloned(),
            Spot::Row(row, nth) => self.in_row(row).get(nth).cloned(),
        }
    }

    pub fn slider_of(&self, i: usize) -> Option<(&'static str, &'static str, f32, f32, f32)> {
        match self.rows().get(i)?.control {
            Control::Slider { table, key, min, max, step, .. } => Some((table, key, min, max, step)),
            _ => None,
        }
    }

    /// What can be pressed, for screen readers: named by the setting it is for,
    /// which stands in another place than its switch.
    pub fn places(&self, hits: &[(RectF, Hit)]) -> Vec<Place> {
        let rows = self.rows();
        let of = |want: &dyn Fn(&Control) -> bool| rows.iter().find(|r| want(&r.control));
        let called = |r: Option<&Row>| r.map(|r| if r.desc.is_empty() { tr(r.label).to_string() } else { format!("{}, {}", tr(r.label), tr(r.desc)) });
        let place = |(rect, hit): &(RectF, Hit)| {
            let (mut rect, mut name) = (*rect, None);
            let role = match hit {
                Hit::Nav(i) => {
                    name = self.pages.get(*i).map(|p| tr(p.title).to_string());
                    Role::Choice(*i == self.page)
                }
                Hit::Toggle(t, k, to) => {
                    name = called(of(&|c| matches!(c, Control::Toggle { table, key, .. } if table == t && key == k)));
                    Role::Switch(!to)
                }
                Hit::Flip(i, to) => {
                    name = called(rows.get(*i));
                    Role::Switch(!to)
                }
                Hit::Quiet(to) => {
                    name = called(of(&|c| matches!(c, Control::Quiet)));
                    Role::Switch(!to)
                }
                Hit::Panel(panel, to) => {
                    name = PanelId::from_config_name(panel).map(|id| tr(id.title()).to_string());
                    Role::Switch(!to)
                }
                Hit::Choice(t, k, v) => {
                    let row = of(&|c| matches!(c, Control::Choice { table, key, .. } if table == t && key == k));
                    let mut on = false;
                    if let Some(Row { label, control: Control::Choice { options, get, .. }, .. }) = row {
                        on = get(&self.cfg) == *v;
                        let option = options.iter().find(|(o, _)| o == v).map_or("", |(_, l)| tr(l));
                        name = Some(format!("{}: {option}", tr(label)));
                    }
                    Role::Choice(on)
                }
                Hit::Theme(theme) => {
                    name = Some(theme_name(theme));
                    Role::Choice(*theme == self.cfg.theme)
                }
                Hit::Type(i) => {
                    name = called(rows.get(*i));
                    Role::Edit { password: false }
                }
                Hit::Slider(i, track) => {
                    rect = *track;
                    name = rows.get(*i).map(|r| tr(r.label).to_string());
                    let at = rows.get(*i).map_or(0.0, |r| match r.control {
                        Control::Slider { min, max, get, .. } => (get(&self.cfg) - min) / (max - min),
                        _ => 0.0,
                    });
                    Role::Slider(at)
                }
                Hit::Unmute(app) | Hit::Unskip(app) => {
                    name = Some(format!("{}, {app}", tr("Delete")));
                    Role::Button
                }
                _ => Role::Button,
            };
            Place { rect, role, name, of_row: false }
        };
        hits.iter().map(place).collect()
    }
}

fn typed_is_town(t: Typed) -> bool {
    matches!(t, Typed::Town)
}

fn note_style(p: &Painter) -> TextStyle {
    widgets::style(12.5, 400, p.theme.dim())
}

/// The words of a choice's options, in the current language.
pub fn labels(options: &[(&'static str, &'static str)]) -> Vec<&'static str> {
    options.iter().map(|(_, l)| tr(l)).collect()
}

/// The program's sign, four drops, over its name.
fn draw_brand(p: &mut Painter) {
    draw_mark(p, RectF { x: NAV_IN.0 + 9.0, y: NAV_IN.1 + 13.0, w: 20.0, h: 20.0 });
    let r = RectF { x: NAV_IN.0 + 40.0, y: NAV_IN.1, w: NAV - NAV_IN.0 - 48.0, h: 46.0 };
    p.text(tr("Settings"), r, &widgets::style(15.0, 600, p.theme.text));
}

/// A small island with something going on in it.
fn draw_pill(p: &mut Painter, cx: f32, cy: f32, ink: Rgba) {
    let r = RectF { x: cx - 8.5, y: cy - 4.5, w: 17.0, h: 9.0 };
    p.round_rect_stroke(r, r.h / 2.0, 1.2, ink);
    p.circle(r.x + r.w - 4.6, cy, 1.5, ink);
}

/// The mark: four drops around a point.
pub fn draw_mark(p: &mut Painter, r: RectF) {
    let (s, gap) = (r.w * 0.46, r.w * 0.08);
    let (a, b) = (p.theme.accent, p.theme.accent.alpha(0.55));
    for (i, c) in [a, b, b, a].into_iter().enumerate() {
        p.round_rect(RectF { x: r.x + (i % 2) as f32 * (s + gap), y: r.y + (i / 2) as f32 * (s + gap), w: s, h: s }, s * 0.38, c);
    }
}

/// How many theme cards fit side by side in a row this wide.
fn themes_in_row(w: f32) -> usize {
    ((w - 2.0 * INSET + SWATCH_GAP) / (SWATCH.0 + SWATCH_GAP)).max(1.0) as usize
}

fn draw_swatch(p: &mut Painter, r: RectF, t: &Theme, name: &str) {
    // As solid as it needs to be to be told from the others here.
    let least = if t.is_dark() { 0xD0 } else { 0xF0 };
    p.round_rect(r, 12.0, Rgba(t.tint.0, t.tint.1, t.tint.2, t.tint.3.max(least)));
    p.round_rect_stroke(r, 12.0, 1.0, p.theme.line());
    p.round_rect(RectF { x: r.x + 12.0, y: r.y + 13.0, w: 40.0, h: 8.0 }, 4.0, t.text.alpha(0.85));
    p.circle(r.x + r.w - 17.0, r.y + 17.0, 4.5, t.accent.alpha(1.0));
    p.text(name, RectF { x: r.x + 12.0, y: r.y + 30.0, w: r.w - 20.0, h: 18.0 }, &widgets::style(12.0, 600, t.text));
}

// ---- apps as chips, each with × to take it off

const CHIP: (f32, f32) = (28.0, 8.0);

/// Each app's chip, as many in a line as fit.
fn chip_places(p: &Painter, list: &[String], w: f32) -> Vec<RectF> {
    let st = widgets::style(12.5, 400, p.theme.text);
    let (mut x, mut y) = (INSET, 0.0);
    list.iter()
        .map(|app| {
            let cw = (p.text_width(app, &st).ceil() + 42.0).min(w - 2.0 * INSET);
            if x > INSET && x + cw > w - INSET {
                (x, y) = (INSET, y + CHIP.0 + CHIP.1);
            }
            let r = RectF { x, y, w: cw, h: CHIP.0 };
            x += cw + CHIP.1;
            r
        })
        .collect()
}

const CHIPS_TOP: f32 = 54.0;

fn chips_h(p: &Painter, list: &[String], w: f32) -> f32 {
    CHIPS_TOP + chip_places(p, list, w).last().map_or(20.0, |r| r.y + r.h) + 14.0
}

fn draw_chips(p: &mut Painter, r: RectF, list: &[String], hint: &str, off: fn(String) -> Hit, hits: &mut Vec<(RectF, Hit)>) {
    if list.is_empty() {
        return p.text(hint, RectF { x: r.x + INSET, y: r.y + CHIPS_TOP, w: r.w - 2.0 * INSET, h: 20.0 }, &widgets::said(p));
    }
    let st = widgets::style(12.5, 400, p.theme.text);
    for (app, at) in list.iter().zip(chip_places(p, list, r.w)) {
        let chip = RectF { x: r.x + at.x, y: r.y + CHIPS_TOP + at.y, ..at };
        p.round_rect(chip, chip.h / 2.0, p.theme.track());
        p.text(app, RectF { x: chip.x + 13.0, w: chip.w - 40.0, ..chip }, &st);
        let cross = RectF { x: chip.x + chip.w - 28.0, w: 26.0, ..chip };
        widgets::cross(p, cross, 9.0);
        hits.push((cross, off(app.clone())));
    }
}

// ---- key caps

const CAP_H: f32 = 24.0;

fn cap_style(p: &Painter) -> TextStyle {
    TextStyle { align: Align::Center, ..widgets::style(12.0, 600, p.theme.dim()) }
}

fn cap_w(p: &Painter, key: &str) -> f32 {
    (p.text_width(key, &cap_style(p)).ceil() + 14.0).max(CAP_H)
}

fn caps_w(p: &Painter, keys: &str) -> f32 {
    keys.split(" + ").map(|k| cap_w(p, k) + 5.0).sum::<f32>() - 5.0
}

/// "Win + V" as two caps; those that aren't ours now are only an outline of one.
fn draw_caps(p: &mut Painter, right: f32, cy: f32, keys: &str, on: bool) -> f32 {
    let w = caps_w(p, keys);
    let mut x = right - w;
    // Keys stand in the same order in every language.
    let all: Vec<&str> = if p.mirrored().is_some() { keys.split(" + ").collect::<Vec<_>>().into_iter().rev().collect() } else { keys.split(" + ").collect() };
    for key in all {
        let r = RectF { x, y: cy - CAP_H / 2.0, w: cap_w(p, key), h: CAP_H };
        let mut st = cap_style(p);
        if on {
            p.round_rect(r, 7.0, p.theme.track());
        } else {
            p.round_rect_stroke(r, 7.0, 1.0, p.theme.line());
            st.color = p.theme.faint();
        }
        p.text(key, r, &st);
        x += r.w + 5.0;
    }
    w
}

/// What a theme card says: the built-in ones in the current language,
/// one of the user's own as it is named.
pub fn theme_name(name: &str) -> String {
    let builtin = match name {
        config::WALLPAPER_THEME => k!("Wallpaper"),
        config::AUTO_THEME => k!("Automatic"),
        "glass" => k!("Dark"),
        "mono" => k!("Mono"),
        "black" => k!("Black"),
        "graphite" => k!("Graphite"),
        "light" => k!("Light"),
        "ocean" => k!("Ocean"),
        "forest" => k!("Forest"),
        "sunset" => k!("Sunset"),
        "rose" => k!("Rose"),
        "violet" => k!("Violet"),
        _ => return capitalise(name),
    };
    tr(builtin).to_string()
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A theme card has a frame of its own already when it is the chosen one.
pub fn is_theme(h: &Hit) -> bool {
    matches!(h, Hit::Theme(_))
}

/// How a light lies on something that can be pressed; none on what shows its own
/// state, or is typed in.
pub fn lights_up(h: &Hit) -> bool {
    !matches!(h, Hit::Slider(..) | Hit::Type(_))
}

/// The corners of the frame around what the keyboard is on.
pub fn focus_radius(h: &Hit, r: RectF) -> f32 {
    match h {
        Hit::Toggle(..) | Hit::Flip(..) | Hit::Quiet(_) | Hit::Panel(..) => R_CARD,
        _ => R_CARD.min(r.h / 2.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::names;
    use crate::i18n::Lang;
    use crate::settings::pages::pages;
    use crate::settings::pictures as looks;
    use crate::ui::painter::shot;

    const LIST: RectF = RectF { x: NAV + PAGE_IN.0, y: TOP, w: SIZE.0 - NAV - 2.0 * PAGE_IN.0, h: SIZE.1 - TOP - PAGE_IN.1 };

    fn view(title: &str) -> View {
        let mut v = View::new(pages(), Config::default(), SIZE);
        v.page = v.pages.iter().position(|p| p.title == title).expect("page");
        v
    }

    /// Measures and draws all of the page's list, and says what can be pressed.
    fn all_of(v: &mut View) -> Vec<(RectF, Hit)> {
        shot::take("settings-any", 640, 200, |p| {
            v.laid = v.measure(p);
            v.forget_drawn();
            v.draw_list(p, 0.0..1.0e6);
        });
        v.in_rows.borrow().values().flatten().cloned().collect()
    }

    /// Draws with a painter of its own, whose mirror and marks end with it.
    fn with_another(p: &mut Painter, f: impl FnOnce(&mut Painter)) {
        use windows::Foundation::Numerics::Matrix3x2;
        let theme = p.theme.clone();
        let mut was = Matrix3x2::default();
        unsafe { p.ctx.GetTransform(&mut was) };
        f(&mut shot::as_if(p, &theme));
        unsafe { p.ctx.SetTransform(&was) };
    }

    /// The window as Windows and the compositor put it together, scrolled so far.
    fn paint(p: &mut Painter, v: &mut View, scrolled: f32) {
        v.laid = v.measure(p);
        let rtl = crate::i18n::rtl();
        looks::glass(p, RectF { x: 0.0, y: 0.0, w: v.size.0, h: v.size.1 }, RADIUS);
        let mut ring = None;
        // Mirrored for a moment only: another painter, on the same picture.
        with_another(p, |p| {
            if rtl {
                p.mirror(v.size.0);
            }
            v.draw_frame(p, &mut Vec::new());
            ring = p.take_ring();
        });
        let accent = p.theme.accent;
        let ring_w = crate::render::marks::RING;
        if let Some((r, q)) = ring {
            p.round_rect_stroke(r, q, ring_w, accent);
        }
        let at = v.list_at();
        let x = if rtl { v.size.0 - at.x - at.w } else { at.x };
        let off = scrolled.min((v.laid.total - at.h).max(0.0));
        p.push_clip(RectF { x, ..at });
        looks::at(p, x, at.y - off, |p| {
            v.forget_drawn();
            let (mut ring, mut caret) = (None, None);
            with_another(p, |p| {
                if rtl {
                    p.mirror(at.w);
                }
                v.draw_list(p, off..off + at.h);
                (ring, caret) = (p.take_ring(), p.take_caret());
            });
            let ink = p.theme.text;
            if let Some((r, q)) = ring {
                p.round_rect_stroke(r, q, ring_w, accent);
            }
            if let Some(c) = caret {
                p.round_rect(c, 0.5, accent);
            }
            if let Some((r, h)) = v.ringed() {
                let r = if rtl { crate::ui::painter::mirror_x(r, at.w) } else { r };
                p.round_rect_stroke(r.inset(-2.0), focus_radius(&h, r) + 2.0, ring_w, ink);
            }
        });
        p.pop_clip();
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything_that_can_be_pressed() {
        for page in pages() {
            let mut v = view(page.title);
            let (mut frame, mut said) = (Vec::new(), Vec::new());
            shot::take("settings-read", 640, 200, |p| {
                v.laid = v.measure(p);
                p.keep_said();
                v.draw_frame(p, &mut frame);
                said.extend(p.take_said());
                p.keep_said();
                v.draw_list(p, 0.0..1.0e6);
                said.extend(p.take_said());
            });
            let rows: Vec<(RectF, Hit)> = v.in_rows.borrow().values().flatten().cloned().collect();
            let mut nodes = names::nodes(v.places(&frame), &said[0], |r| r);
            nodes.extend(names::nodes(v.places(&rows), &said[1], |r| r));
            for n in &nodes {
                assert!(!n.name.is_empty(), "{}: {n:?}", page.title);
            }
            let has = |name: &str, role| nodes.iter().any(|n| n.name == name && n.role == role);
            assert!(has(page.title, Role::Choice(true)), "{}: the page that is open", page.title);
            assert!(has("Close", Role::Button));
            if page.title == "General" {
                assert!(has("Start with Windows, Be there right after signing in", Role::Switch(true)));
                assert!(has("Clock: Automatic", Role::Choice(true)) && has("Clock: 24 h", Role::Choice(false)));
                assert!(nodes.iter().any(|n| n.name.starts_with("What to call you") && matches!(n.role, Role::Edit { password: false })));
            }
            if page.title == "Notifications" {
                assert!(nodes.iter().any(|n| n.name == "Popup time" && matches!(n.role, Role::Slider(v) if v > 0.0 && v < 1.0)));
            }
        }
    }

    #[test]
    fn every_page_lies_inside_the_list_and_no_row_on_another() {
        for page in pages() {
            let mut v = view(page.title);
            let hits = all_of(&mut v);
            assert!(!hits.is_empty(), "{}", page.title);
            for (r, h) in &hits {
                assert!(r.x >= -0.01 && r.x + r.w <= LIST.w + 0.01 && r.y >= 0.0 && r.y + r.h <= v.laid.total, "{}: {h:?} at {r:?}", page.title);
            }
            for w in v.laid.rows.windows(2) {
                assert!(w[1].card.y >= w[0].card.y + w[0].card.h + GAP - 0.01, "{}: {w:?}", page.title);
            }
            // What can be pressed belongs to its own row.
            for at in &v.laid.rows {
                for (r, h) in v.in_row(at.row) {
                    assert!(r.y >= at.card.y - 0.01 && r.y + r.h <= at.card.y + at.card.h + 0.01, "{}: {h:?} at {r:?} beside {:?}", page.title, at.card);
                }
            }
        }
    }

    #[test]
    fn a_row_is_there_only_while_it_means_something() {
        let mut v = view("Appearance");
        let has = |v: &mut View, label: &str| {
            all_of(v);
            v.laid.rows.iter().any(|p| v.rows()[p.row].label == label)
        };
        assert!(!has(&mut v, "Edge like a lens"));
        v.cfg = config::parse("[general]\nglass = \"liquid\"\n").unwrap();
        assert!(has(&mut v, "Edge like a lens") && has(&mut v, "Light follows the pointer"));
    }

    #[test]
    fn a_switch_flips_from_anywhere_on_its_row() {
        let hits = all_of(&mut view("General"));
        let (r, _) = hits.iter().find(|(_, h)| matches!(h, Hit::Toggle("general", "start_with_windows", _))).expect("switch row");
        assert!(r.w == LIST.w && r.h >= ROW_H, "{r:?}");
    }

    #[test]
    fn long_choices_go_into_a_menu_and_short_ones_stand_side_by_side() {
        let mut v = view("Island");
        let hits = all_of(&mut v);
        assert!(hits.iter().any(|(_, h)| matches!(h, Hit::Choice("island", "open_on", "hover"))));
        let idle = v.rows().iter().position(|r| r.label == "When nothing is playing").unwrap();
        assert!(hits.iter().any(|(_, h)| matches!(h, Hit::Menu(i) if *i == idle)), "five of them");
    }

    #[test]
    fn the_window_is_moved_by_its_empty_head_only() {
        let v = view("General");
        let mut hits = Vec::new();
        shot::take("settings-any", 880, 620, |p| v.draw_frame(p, &mut hits));
        assert!(v.moves_by((500.0, 20.0), &hits) && v.moves_by((60.0, 30.0), &hits));
        let close = hits.iter().find(|(_, h)| matches!(h, Hit::Close)).unwrap().0;
        assert!(!v.moves_by((close.x + 5.0, close.y + 5.0), &hits));
        assert!(!v.moves_by((500.0, 300.0), &hits) && !v.moves_by((60.0, 300.0), &hits));
        // All pages fit beside it, on a low screen too.
        let mut low = view("General");
        low.size.1 = 510.0;
        let last = low.nav_rect(low.pages.len() - 1);
        assert!(last.y + last.h <= 510.0 - 8.0 && last.h > 22.0, "{last:?}");
    }

    #[test]
    fn whats_new_shows_one_version_at_a_time_and_goes_back() {
        let mut v = view("Data & about");
        assert!(all_of(&mut v).iter().any(|(_, h)| matches!(h, Hit::WhatsNew)), "the button is in Updates");
        v.releases = super::super::notes::releases();
        v.notes = v.releases.iter().position(|r| r.version == "1.4.2");
        let hits = all_of(&mut v);
        assert_eq!(hits.iter().filter(|(_, h)| matches!(h, Hit::Notes(_))).count(), v.releases.len(), "a chip for every version");
        assert!(v.laid.total > SIZE.1, "longer than the window: {}", v.laid.total);
        v.close_notes();
        assert!(v.notes.is_none() && v.releases.is_empty());
    }

    #[test]
    fn the_icons_by_the_clock_are_ticked_where_they_stay_on_the_dock() {
        use super::super::tray::tests::app;
        let mut v = view("Taskbar");
        let tray = |v: &mut View| all_of(v).into_iter().filter(|(_, h)| matches!(h, Hit::Tray(_))).collect::<Vec<_>>();
        assert!(tray(&mut v).is_empty());
        v.tray = vec![
            app("chat.exe|1", "Chat", None, true),
            app("cloud.exe|1", "Cloud Drive with quite a long name", Some("Up to date"), true),
            app("hw.exe|1", "Sensors", Some("CPU 41 °C"), false),
            app("vpn.exe|1", "VPN", None, false),
        ];
        v.cfg.taskbar.tray_hidden = vec!["chat.exe|1".into()];
        v.cfg.taskbar.tray_shown = vec!["vpn.exe|1".into()];
        let hits = tray(&mut v);
        assert_eq!(hits.len(), 4);
        // A press on Chat brings it back, and nothing is kept for it any more.
        let Hit::Tray(h) = &hits[0].1 else { panic!("{:?}", hits[0].1) };
        assert_eq!(h.lists(&v.cfg.taskbar), (vec!["vpn.exe|1".to_string()], vec![]));
    }

    fn sample(v: &mut View) {
        crate::ai::limits::pretend(vec![crate::ai::limits::samples::claude(), crate::ai::limits::samples::codex()]);
        v.cfg.notifications.muted_apps = vec!["Chat".into(), "A game with a long name".into()];
        v.cfg.widgets.place = "Hà Nội".into();
    }

    /// Every page from top to bottom, on one kind of glass. NP_LOOK and NP_LANG:
    /// on another, in another language. Run alone.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_pages() {
        let code = looks::speak();
        let (look, theme) = looks::themes().into_iter().next().expect("a look");
        for page in pages() {
            let mut v = view(page.title);
            let of = v.cfg.themes.clone();
            v.cfg = config::parse(&format!("theme = \"{}\"\n[general]\nglass = \"{}\"\n", if look.ends_with("light") { "light" } else { "glass" }, if look.starts_with("liquid") { "liquid" } else { "live" })).unwrap();
            assert_eq!(v.cfg.themes.len(), of.len());
            sample(&mut v);
            all_of(&mut v);
            v.size.1 = (v.laid.total + TOP + PAGE_IN.1).max(SIZE.1);
            let name = page.title.to_lowercase().replace([' ', '&'], "-");
            looks::on_desktop(&format!("settings-{code}-{look}-{name}"), v.size, &theme, |p| paint(p, &mut v, 0.0));
        }
        crate::i18n::set(Lang::En);
    }

    /// The page with the button that puts the settings back, before it was pressed
    /// and while it asks. NP_LOOK and NP_LANG as above. Run alone.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_reset() {
        use crate::settings::more::reset;
        let code = looks::speak();
        let (look, theme) = looks::themes().into_iter().next().expect("a look");
        for (name, asks) in [("before", false), ("asks", true)] {
            reset::pretend_asked(asks);
            let mut v = view("Data & about");
            all_of(&mut v);
            v.size.1 = (v.laid.total + TOP + PAGE_IN.1).max(SIZE.1);
            looks::on_desktop(&format!("reset-{code}-{look}-{name}"), v.size, &theme, |p| paint(p, &mut v, 0.0));
        }
        reset::pretend_asked(false);
        crate::i18n::set(Lang::En);
    }

    /// The window itself on every kind of glass, with the keyboard's ring, a box
    /// that is typed in and towns to choose from. Run alone.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_window() {
        let code = looks::speak();
        for (look, theme) in looks::themes() {
            let shot = |name: &str, v: &mut View, off: f32| looks::on_desktop(&format!("window-{code}-{look}-{name}"), SIZE, &theme, |p| paint(p, v, off));
            let mut v = view("Appearance");
            shot("appearance", &mut v, 0.0);
            let mut v = view("Taskbar");
            v.focus = Some(Spot::Row(v.rows().iter().position(|r| r.label == "Processor").unwrap(), 0));
            shot("taskbar-keys", &mut v, 1050.0);
            let mut v = view("Weather and accounts");
            let row = v.rows().iter().position(|r| r.label == "Town").unwrap();
            v.typing = Some(Typing { row, field: Field::typed("Hà Nội"), ime: String::new() });
            v.towns = vec!["Hà Nội, Hanoi, Vietnam".into(), "Hà Nội, Lâm Đồng, Vietnam".into()];
            shot("town", &mut v, 0.0);
            let mut v = view("General");
            v.unsaved = Some(tr("Not saved. There is a mistake in config.toml.").into());
            shot("unsaved", &mut v, 0.0);
        }
        crate::i18n::set(Lang::En);
    }
}
