//! How Start looks: tiles and rows on the bare glass, the results with their
//! card, field and foot. What lies on the list is drawn from its beginning, a
//! strip at a time (`render::list`); the frame around the chosen result, the
//! light under the pointer and the caret belong to the compositor.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::ops::Range;

use super::layout::{self, Head};
use super::{Launcher, Look, StartAction};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::render::sheet::Picture;
use crate::search::panel::{glyph_of, icon_of};
use crate::search::{Found, Target};
use crate::taskbar::peek;
use crate::taskbar::pins;
use crate::ui::hit::Action;
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;

pub const GLYPH_FILE: char = '\u{E8A5}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_SETTINGS: char = '\u{E713}';
const GLYPH_LOCK: char = '\u{E72E}';
const GLYPH_POWER: char = '\u{E7E8}';

/// The words in the field.
pub const FIELD_TEXT: f32 = 15.0;
/// An app's icon on its tile.
pub const TILE_ICON: f32 = 40.0;
/// A window below its app stands in from it.
const BELOW: f32 = 28.0;
/// The picture on the card: of an app, and of what is in a file.
const CARD_ICON: f32 = 58.0;
const CARD_LOOK: (f32, f32) = (110.0, 72.0);

/// Where the words of the field stand in it.
pub fn field_text(field: RectF) -> RectF {
    RectF { x: field.x + 40.0, w: (field.w - 54.0).max(0.0), ..field }
}

fn words(size: f32, weight: u16, color: crate::config::Rgba, align: Align) -> TextStyle {
    TextStyle { size, weight, color, align, ..TextStyle::default() }
}

fn middle(r: RectF, w: f32, h: f32) -> RectF {
    RectF { x: r.x + (r.w - w) / 2.0, y: r.y + (r.h - h) / 2.0, w, h }
}

/// What the keys below the results do with the chosen one.
fn hints(f: Option<&Found>) -> Vec<(&'static str, &'static str)> {
    let other = f.and_then(|f| match &f.target {
        Target::App(id) if pins::can_run_as_admin(&pins::entry_of(id)) => Some(tr("As administrator")),
        Target::File(_) => Some(tr("Show in folder")),
        _ => None,
    });
    let copies = f.is_some_and(|f| matches!(f.target, Target::Answer(_)));
    let mut out = vec![("Enter", if copies { tr("Copy") } else { tr("Open") })];
    out.extend(other.map(|does| ("Ctrl + Enter", does)));
    out.extend([("↑ ↓", tr("Choose")), ("Esc", tr("Close"))]);
    out
}

impl Launcher {
    /// Everything that doesn't scroll.
    pub(super) fn draw_chrome(&mut self, p: &mut Painter) {
        let c = self.chrome();
        self.draw_field(p, c.field);
        if !self.typed {
            return self.draw_foot(p, c.foot);
        }
        self.draw_hints(p, c.foot);
        if self.search.found().is_empty() {
            // Not before it is certain: files are still being looked for.
            if self.search.has_answered() {
                let all = RectF { w: c.foot.w, ..c.list };
                let sub = if self.search.finds_no_files() { tr("Windows' search isn't running, so files are left out").to_string() } else { self.search.typed_text().trim().to_string() };
                parts::empty(p, all, GLYPH_SEARCH, tr("Nothing found"), &sub);
            }
        } else if let Some(card) = c.card {
            self.draw_card(p, card);
        }
    }

    fn draw_field(&mut self, p: &mut Painter, r: RectF) {
        let faint = p.theme.faint();
        let Some(f) = crate::panels::Panel::field(&mut self.search) else { return };
        let room = parts::field_box(p, r, f.active(), Some(GLYPH_SEARCH));
        if f.text.is_empty() {
            p.text(tr("Search apps, files and the web"), room, &words(FIELD_TEXT, 400, faint, Align::Left));
        }
        f.draw(p, room, "", FIELD_TEXT);
    }

    fn draw_foot(&mut self, p: &mut Painter, r: RectF) {
        let (me, round) = layout::foot(r);
        let face = middle(RectF { w: 30.0, ..me }, 30.0, 30.0);
        match &self.picture {
            Some(b) => p.image(b, face, 15.0),
            None => {
                p.circle(face.x + 15.0, face.y + 15.0, 15.0, p.theme.accent);
                let first: String = self.account.name.trim().chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                p.text(&first, face, &words(13.5, 600, p.theme.on_accent(), Align::Center));
            }
        }
        p.text(&self.account.name, RectF { x: face.x + 40.0, w: me.w - 44.0, ..me }, &words(13.0, 600, p.theme.text, Align::Left));
        for (b, glyph) in round.into_iter().zip([GLYPH_SETTINGS, GLYPH_LOCK, GLYPH_POWER]) {
            parts::icon_button(p, b, glyph);
        }
    }

    fn draw_hints(&mut self, p: &mut Painter, r: RectF) {
        let mut x = r.x;
        for (key, does) in hints(self.search.chosen()) {
            x += parts::keycap(p, x, r.y, key) + 7.0;
            let st = words(11.5, 400, p.theme.faint(), Align::Left);
            let w = p.text_width(does, &st).ceil() + 2.0;
            p.text(does, RectF { x, w, ..r }, &st);
            x += w + 16.0;
        }
    }

    // ---- the list ----

    /// What of the list lies within `range`.
    pub(super) fn draw_rows(&mut self, p: &mut Painter, range: &Range<f32>) {
        let shows = |r: RectF| r.y < range.end && r.y + r.h > range.start;
        if self.typed {
            let w = self.chrome().list.w;
            for i in 0..self.search.found().len() {
                let r = layout::found(i, w);
                if shows(r) {
                    self.draw_found(p, r, i);
                }
            }
            return;
        }
        let home = self.home();
        for (head, r) in home.heads().into_iter().filter(|(_, r)| shows(*r)) {
            let name = match head {
                Head::Pinned => tr("Pinned"),
                Head::Recent => tr("Recent"),
                Head::Apps => tr("All apps"),
            };
            p.text(name, r, &words(13.0, 600, p.theme.dim(), Align::Left));
        }
        if self.pins.is_empty() {
            let r = RectF { x: 6.0, w: home.w - 12.0, h: 44.0, ..home.pin(0) };
            p.text(tr("Right-click an app to pin it here"), r, &words(13.0, 400, p.theme.faint(), Align::Left));
        }
        let held = self.drag.as_ref().filter(|d| d.moving).map(|d| d.entry.clone());
        for i in 0..self.pins.len() {
            let r = home.pin(i);
            // The one that is dragged is at the pointer.
            if shows(r) && held.as_ref() != Some(&self.pins[i]) {
                let entry = self.pins[i].clone();
                self.draw_tile(p, r, &entry);
            }
        }
        for i in 0..self.recent.len() {
            let r = home.recent(i);
            if shows(r) {
                self.draw_recent(p, r, i);
            }
        }
        if home.n.apps > 0 {
            for i in 0..self.order.len() {
                let r = home.app(i);
                if shows(r) {
                    let Some(entry) = self.search.apps().get(self.order[i]).map(super::entry_of) else { continue };
                    self.draw_tile(p, r, &entry);
                }
            }
        }
    }

    /// The picture of `of`, or in its place the first letter of `name`, or this
    /// sign.
    fn draw_picture(&mut self, p: &mut Painter, r: RectF, of: Option<&str>, name: &str, glyph: Option<char>) {
        match (of.and_then(|of| self.search.picture(of)), glyph) {
            (Some(b), _) => p.picture(&b, r, false),
            (None, Some(g)) => p.icon(g, r, r.h * 0.56, p.theme.text),
            (None, None) => parts::letter(p, r, name),
        }
    }

    /// An app: its icon on the bare glass, and its name below.
    pub(super) fn draw_tile(&mut self, p: &mut Painter, cell: RectF, entry: &str) {
        let q = layout::lit(cell);
        let name = self.tile_name(entry);
        let icon = RectF { x: q.x + (q.w - TILE_ICON) / 2.0, y: q.y + 12.0, w: TILE_ICON, h: TILE_ICON };
        self.draw_picture(p, icon, Some(entry), &name, None);
        let line = RectF { x: q.x + 5.0, y: q.y + q.h - 28.0, w: q.w - 10.0, h: 20.0 };
        p.text(&name, line, &words(12.0, 400, p.theme.text, Align::Center));
    }

    fn draw_recent(&mut self, p: &mut Painter, r: RectF, i: usize) {
        let Some(t) = self.recent.get(i).cloned() else { return };
        let icon = middle(RectF { x: r.x + 8.0, w: 28.0, ..r }, 26.0, 26.0);
        self.draw_picture(p, icon, t.of.as_deref(), &t.name, Some(t.glyph));
        p.text(&t.name, RectF { x: r.x + 46.0, w: r.w - 54.0, ..r }, &words(12.5, 400, p.theme.text, Align::Left));
    }

    fn draw_found(&mut self, p: &mut Painter, r: RectF, i: usize) {
        let Some(f) = self.search.found().get(i).cloned() else { return };
        let here = i == self.search.chosen_at();
        if here {
            p.ring(r, 13.0);
        }
        let mut a = layout::inset(r, 10.0, 0.0);
        if self.search.is_below(&f) {
            a = RectF { x: a.x + BELOW, w: a.w - BELOW, ..a };
        }
        let of = icon_of(&f.target);
        let sign = if of.is_some() && !matches!(f.target, Target::File(_)) { None } else { Some(glyph_of(&f.target)) };
        let row = self.search.row_of(&f, here);
        self.draw_picture(p, middle(RectF { w: 30.0, ..a }, 28.0, 28.0), of.as_deref(), &row.title, sign);
        a = RectF { x: a.x + 42.0, w: a.w - 42.0, ..a };
        let kind = words(11.5, 400, p.theme.faint(), Align::Right);
        let kind_w = p.text_width(row.kind, &kind).ceil() + 4.0;
        p.text(row.kind, RectF { x: a.x + a.w - kind_w, w: kind_w, ..a }, &kind);
        let a = RectF { w: (a.w - kind_w - 8.0).max(0.0), ..a };
        let title = words(13.5, 600, p.theme.text, Align::Left);
        if row.sub.is_empty() {
            p.text(&row.title, a, &title);
        } else {
            p.text(&row.title, RectF { y: a.y + 5.0, h: 20.0, ..a }, &title);
            p.text(&row.sub, RectF { y: a.y + 24.0, h: 17.0, ..a }, &words(11.5, 400, p.theme.dim(), Align::Left));
        }
    }

    // ---- the card ----

    /// The chosen result, large, and everything that can be done with it.
    fn draw_card(&mut self, p: &mut Painter, r: RectF) {
        let Some(f) = self.search.chosen().cloned() else { return };
        parts::card(p, r);
        let file = matches!(f.target, Target::File(_));
        let c = layout::card(r, file);
        let row = self.search.row_of(&f, true);
        self.draw_look(p, c.picture, &f, &row.title);
        p.text(&row.title, c.title, &words(16.0, 600, p.theme.text, Align::Center));
        p.text(if row.sub.is_empty() { row.kind } else { &row.sub }, c.sub, &words(12.0, 400, p.theme.dim(), Align::Center));
        // What the button does: a command has its own name on it.
        let does = match &f.target {
            Target::Do(_) => f.shown_name().to_string(),
            Target::Answer(_) => tr("Copy").to_string(),
            Target::Web(_) | Target::Site { .. } => tr("Open in the browser").to_string(),
            _ => tr("Open").to_string(),
        };
        parts::button(p, c.button, parts::Kind::Primary, None, &does);
        for (i, cmd) in self.lines.clone().into_iter().enumerate() {
            let Some(line) = c.line(i) else { break };
            let (ink, sign) = if cmd.is_bad() { (p.theme.bad(), p.theme.bad()) } else { (p.theme.text, p.theme.dim()) };
            p.icon(cmd.glyph(), RectF { x: line.x + 10.0, w: 18.0, ..line }, 14.0, sign);
            p.text(tr(cmd.name()), RectF { x: line.x + 38.0, w: line.w - 46.0, ..line }, &words(13.0, 400, ink, Align::Left));
        }
    }

    /// The picture on the card: of what is in a file, which tells two of the same
    /// name apart, or the icon, larger than in the list.
    fn draw_look(&mut self, p: &mut Painter, r: RectF, f: &Found, name: &str) {
        let of = icon_of(&f.target);
        if let Some(of) = &of
            && self.look.as_ref().is_none_or(|l| l.of != *of)
        {
            self.look = Some(Look { of: of.clone(), inside: false, picture: None });
            // A drive on the network could take long.
            let near = !of.starts_with("\\\\");
            if near {
                self.search.ask_look(of, matches!(f.target, Target::File(_)));
            }
        }
        let icon = middle(r, CARD_ICON, CARD_ICON);
        let large = self.look.as_ref().filter(|l| Some(&l.of) == of.as_ref()).and_then(|l| Some((l.picture.clone()?, l.inside)));
        match large {
            Some((b, true)) => {
                let size = unsafe { b.GetSize() };
                let at = peek::fitted((size.width, size.height), middle(r, CARD_LOOK.0, CARD_LOOK.1));
                let q = 9.0_f32.min(at.h / 4.0);
                p.image(&b, at, q);
                p.round_rect_stroke(at, q, 1.0, p.theme.line());
            }
            Some((b, false)) => p.picture(&Picture::from(b), icon, false),
            None => {
                let sign = if matches!(f.target, Target::App(_)) { None } else { Some(glyph_of(&f.target)) };
                self.draw_picture(p, icon, of.as_deref(), name, sign);
            }
        }
    }

    // ---- what it is called ----

    /// The name of what can be pressed, for its tip and for screen readers.
    pub(super) fn called(&self, a: &Action) -> String {
        match a {
            Action::Start(StartAction::Pin(e) | StartAction::File(e)) => self.tile_name(e),
            Action::Start(StartAction::App(i)) => self.search.apps().get(*i).map(|a| a.name.clone()).unwrap_or_default(),
            Action::Start(StartAction::Enter) => tr("Open").into(),
            Action::Start(StartAction::Cmd(c)) => tr(c.name()).into(),
            Action::Start(StartAction::Account) => tr("Account settings").into(),
            Action::Start(StartAction::Settings) => tr("Windows settings").into(),
            Action::Start(StartAction::Lock) => tr("Lock").into(),
            Action::Start(StartAction::Power) => tr("Power").into(),
            Action::Search(crate::search::panel::SearchAction::Open(i)) => {
                let Some(f) = self.search.found().get(*i) else { return String::new() };
                let row = self.search.row_of(f, false);
                [row.title.as_str(), row.sub.as_str(), row.kind].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ")
            }
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_the_field_are_clicked_where_they_are_drawn() {
        use crate::config::Rgba;
        use crate::ui::painter::shot;
        shot::drawn(&shot::device(), (700, 80), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
            let r = RectF { x: 18.0, y: 18.0, w: 604.0, h: 48.0 };
            assert_eq!(parts::field_box(p, r, true, Some(GLYPH_SEARCH)), field_text(r));
        });
    }

    #[test]
    fn the_keys_say_what_they_do_with_the_chosen_one() {
        let of = |target: Target| Found { name: "x".into(), detail: String::new(), target };
        let keys = |t: Target| hints(Some(&of(t))).into_iter().map(|(k, _)| k).collect::<Vec<_>>();
        assert_eq!(keys(Target::App("Chrome".into())), ["Enter", "Ctrl + Enter", "↑ ↓", "Esc"]);
        assert_eq!(keys(Target::App("Maker.Notes_1!App".into())), ["Enter", "↑ ↓", "Esc"], "an app of the Store never runs as administrator");
        assert_eq!(hints(Some(&of(Target::File("D:\\a".into()))))[1].1, tr("Show in folder"));
        assert_eq!(hints(None).len(), 3);
    }
}
