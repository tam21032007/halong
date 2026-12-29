//! The pages behind the tiles of quick settings: Wi-Fi, Bluetooth, sound, power
//! and the rest, drawn the same above the dock and, a little lower, in the
//! island's tab.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::panel::{ControlsPanel, CtlAction, Slider, clip_hits, percent};
use super::power::{self, Mode};
use super::rows::{self, DetailRow, RowControl};
use super::service::ControlsState;
use super::tiles::TileId;
use super::wifi::{WRONG_PASSWORD, WifiNet};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::QuickPage;
use crate::ui::app_icons;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, centred};

/// How high things are, with the gaps that belong to them.
pub(super) struct Sizes {
    head: f32,
    below_head: f32,
    label: f32,
    row: f32,
    /// One of several under each other.
    choice: f32,
    app: f32,
    modes: f32,
    battery: f32,
    gap: f32,
    foot: f32,
    above_foot: f32,
}

/// Above the dock, as in Smooth.
pub(super) const TALL: Sizes = Sizes { head: 36.0, below_head: 12.0, label: 28.0, row: 48.0, choice: 44.0, app: 56.0, modes: 40.0, battery: 76.0, gap: 12.0, foot: 36.0, above_foot: 10.0 };
/// In the tab, which has a third of that height.
const LOW: Sizes = Sizes { head: 30.0, below_head: 8.0, label: 22.0, row: 42.0, choice: 38.0, app: 48.0, modes: 36.0, battery: 0.0, gap: 8.0, foot: 0.0, above_foot: 0.0 };

const GLYPH_BACK: char = '\u{E72B}';
const GLYPH_REFRESH: char = '\u{E72C}';
const GLYPH_OUT: char = '\u{E8A7}';
const GLYPH_EYE: char = '\u{E890}';
const GLYPH_KEY: char = '\u{E8D7}';
/// Below this much charge, without a cable, it is red.
const LOW_BATTERY: u8 = 15;
/// Where a password is typed, and the line below it.
const BOX_H: f32 = 40.0;
const SAID_H: f32 = 18.0;
/// From here on the network itself has room above its box.
const ASK_FULL_H: f32 = 48.0 + 6.0 + BOX_H + 6.0 + SAID_H;

/// One line of a page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Line {
    Label(&'static str),
    Output(usize),
    App(usize),
    Row(usize),
    Battery,
    Modes(Mode),
    /// Words in place of what isn't there.
    None(&'static str),
    /// A program in the background, by its place in `Tray`.
    Icon(usize),
    Gap,
}

fn text(size: f32, weight: u16, color: crate::config::Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

/// The lines of a page, with `rows` among them.
pub(super) fn lines(page: QuickPage, st: &ControlsState, rows: usize, icons: usize, tall: bool) -> Vec<Line> {
    let mut out = Vec::new();
    match page {
        QuickPage::Sound => {
            out.push(Line::Label(tr("Play through")));
            out.extend((0..st.outputs.len()).map(Line::Output));
            if st.outputs.is_empty() {
                out.push(Line::None(tr("No output device")));
            }
            out.extend([Line::Gap, Line::Label(tr("Apps"))]);
            out.extend(app_lines(st));
        }
        QuickPage::Power => {
            if tall && st.battery.is_some() {
                out.push(Line::Battery);
            }
            if let Some(m) = st.power {
                out.extend([Line::Label(tr("Mode")), Line::Modes(m)]);
            }
            if rows > 0 {
                if st.power.is_some() {
                    out.push(Line::Gap);
                }
                out.push(Line::Label(tr("Plan")));
                out.extend((0..rows).map(Line::Row));
            }
        }
        QuickPage::Tray => out.extend((0..icons).map(Line::Icon)),
        _ => out.extend((0..rows).map(Line::Row)),
    }
    out
}

/// Each app that plays something, or that none does.
pub(super) fn app_lines(st: &ControlsState) -> Vec<Line> {
    if st.apps.is_empty() { vec![Line::None(tr("Nothing is playing"))] } else { (0..st.apps.len()).map(Line::App).collect() }
}

pub(super) fn height(l: Line, page: QuickPage, s: &Sizes) -> f32 {
    match l {
        Line::Label(_) => s.label,
        Line::Output(_) => s.choice,
        Line::App(_) => s.app,
        Line::Row(_) if matches!(page, QuickPage::Power | QuickPage::Project) => s.choice,
        Line::Row(_) | Line::Icon(_) => s.row,
        Line::Battery => s.battery,
        Line::Modes(_) => s.modes,
        Line::None(_) => 40.0,
        Line::Gap => s.gap,
    }
}

impl ControlsPanel {
    /// How high a page is above the dock, with all of its lines.
    pub(super) fn page_height(&self, page: QuickPage, pad: f32) -> f32 {
        let least = 440.0;
        let none = ControlsState::default();
        let st = self.state.as_ref().unwrap_or(&none);
        let rows = rows::detail_rows(page, st, None).len();
        let all: f32 = lines(page, st, rows, self.tray.icons.len(), true).into_iter().map(|l| height(l, page, &TALL)).sum();
        let foot = if rows::link(page).is_some() { TALL.foot + TALL.above_foot } else { 0.0 };
        let h = 2.0 * pad + TALL.head + TALL.below_head + all + foot;
        match page {
            // Their lists come and go while they are looked at.
            QuickPage::Wifi | QuickPage::Bluetooth | QuickPage::Cast => least,
            QuickPage::Tray => h.clamp(200.0, 500.0),
            _ => h.clamp(280.0, 620.0),
        }
    }

    /// A page in `area`: above the dock (`tall`), or in the tab.
    pub(super) fn draw_page(&mut self, p: &mut Painter, area: RectF, page: QuickPage, st: &ControlsState, tall: bool, hits: &mut Vec<HitRegion>) {
        let s = if tall { &TALL } else { &LOW };
        let mut a = Room(area);
        let head = a.top(s.head);
        a.top(s.below_head);
        // The empty page says it itself.
        let error = st.error.as_deref().filter(|_| !rows::location_off(page, st));
        let ask = self.ask.clone().filter(|_| page == QuickPage::Wifi);
        self.draw_head(p, head, page, st, error.filter(|_| !tall), tall, hits);
        if tall && let Some((label, _)) = rows::link(page) {
            let mut foot = Room(a.bottom(s.foot));
            a.bottom(s.above_foot);
            if rows::can_look_again(page) && ask.is_none() {
                let w = parts::button_width(p, Some(GLYPH_REFRESH), tr("Refresh")).min(140.0);
                let r = foot.left(w);
                foot.left(8.0);
                parts::button(p, r, Kind::Normal, Some(GLYPH_REFRESH), tr("Refresh"));
                hits.push(hit(r, CtlAction::Rescan));
            }
            parts::button(p, foot.0, Kind::Normal, None, label);
            hits.push(hit(foot.0, CtlAction::MoreSettings));
        }
        if let Some(e) = error.filter(|_| tall) {
            let r = a.bottom(20.0);
            p.text(tr(e), room::inset(r, 4.0, 0.0), &TextStyle { align: Align::Center, ..text(12.0, 400, p.theme.bad()) });
        }
        if let Some(n) = ask {
            return self.draw_ask(p, a.0, &n, st, hits);
        }
        let rows = rows::detail_rows(page, st, self.pending.as_deref());
        let lines = lines(page, st, rows.len(), self.tray.icons.len(), tall);
        if lines.is_empty() {
            return draw_empty(p, a.0, page, st, hits);
        }
        self.draw_lines(p, a.0, &lines, page, &rows, st, s, hits);
    }

    /// The way back, what the page is, and whether it is on.
    #[allow(clippy::too_many_arguments)]
    fn draw_head(&self, p: &mut Painter, r: RectF, page: QuickPage, st: &ControlsState, error: Option<&str>, tall: bool, hits: &mut Vec<HitRegion>) {
        let mut a = Room(r);
        let side = r.h.min(32.0);
        let back = centred(a.left(side + 2.0), side, side);
        parts::icon_button(p, back, GLYPH_BACK);
        p.call(back, tr("Back"), None);
        // Asked for a password, back is to the list.
        let to = if tall && self.ask.is_none() { CtlAction::Turn(QuickPage::Main) } else { CtlAction::Back };
        hits.push(hit(back, to));
        a.left(8.0);
        let switch = match page {
            QuickPage::Wifi => Some((TileId::Wifi, st.wifi, None)),
            QuickPage::Bluetooth => Some((TileId::Bluetooth, st.bluetooth, None)),
            QuickPage::Power => Some((TileId::EnergySaver, st.energy_saver, Some(tr("Energy saver")))),
            _ => None,
        };
        if let Some((id, Some(on), name)) = switch {
            let sw = a.right(parts::SWITCH.0);
            let mut all = RectF { x: sw.x - 4.0, w: sw.w + 4.0, ..sw };
            if let Some(name) = name {
                let t = TextStyle { align: Align::Right, ..text(12.5, 400, p.theme.dim()) };
                let w = (p.text_width(name, &t).ceil() + 1.0).min(a.0.w * 0.55);
                a.right(9.0);
                let words = a.right(w);
                p.text(name, words, &t);
                all = RectF { x: words.x - 4.0, w: sw.x + sw.w - words.x + 4.0, ..r };
            }
            parts::switch(p, sw.x + sw.w, r.y + r.h / 2.0, if on { 1.0 } else { 0.0 });
            p.light_as(RectF { x: sw.x, y: r.y + (r.h - parts::SWITCH.1) / 2.0, w: sw.w, h: parts::SWITCH.1 }, parts::SWITCH.1 / 2.0);
            p.call(all, name.unwrap_or(rows::title(page)), Some(on));
            hits.push(hit(all, CtlAction::Toggle(id)));
            a.right(8.0);
        }
        if !tall {
            // No room for a foot there: its buttons are signs here.
            if let Some((label, _)) = rows::link(page) {
                self.head_sign(p, a.right(side), GLYPH_OUT, label, CtlAction::MoreSettings, hits);
            }
            if rows::can_look_again(page) && self.ask.is_none() {
                self.head_sign(p, a.right(side), GLYPH_REFRESH, tr("Refresh"), CtlAction::Rescan, hits);
            }
            a.right(6.0);
        }
        let mut st_title = text(if tall { 15.0 } else { 14.0 }, 600, p.theme.text);
        let title = rows::title(page);
        let words = match error {
            Some(e) => Some((tr(e).to_string(), p.theme.bad())),
            None if !tall && page == QuickPage::Power => rows::battery_words(st).map(|w| (w, p.theme.dim())),
            None => None,
        };
        let Some((words, ink)) = words else { return p.text(title, a.0, &st_title) };
        let w = p.text_width(title, &st_title).ceil() + 1.0;
        p.text(title, a.left(w), &st_title);
        a.left(12.0);
        (st_title.size, st_title.weight, st_title.color) = (12.0, 400, ink);
        p.text(&words, a.0, &st_title);
    }

    fn head_sign(&self, p: &mut Painter, r: RectF, glyph: char, name: &str, a: CtlAction, hits: &mut Vec<HitRegion>) {
        let r = centred(r, r.h.min(r.w), r.h.min(r.w));
        parts::icon_button(p, r, glyph);
        p.call(r, name, None);
        hits.push(hit(r, a));
    }

    /// `lines` in `view`, scrolled as far as they are.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_lines(&mut self, p: &mut Painter, view: RectF, lines: &[Line], page: QuickPage, rows: &[DetailRow], st: &ControlsState, s: &Sizes, hits: &mut Vec<HitRegion>) {
        let total: f32 = lines.iter().map(|l| height(*l, page, s)).sum();
        self.scroll = self.scroll.clamp(0.0, (total - view.h).max(0.0));
        crate::ui::scroll::report(view, self.scroll, total, false, s.row);
        let first = hits.len();
        p.push_clip(view);
        let mut y = view.y - self.scroll;
        for l in lines {
            let r = RectF { y, h: height(*l, page, s), ..view };
            y += r.h;
            if r.y + r.h <= view.y || r.y >= view.y + view.h {
                continue;
            }
            match *l {
                Line::Label(words) => parts::label(p, r, words),
                Line::Output(i) => draw_output(p, r, i, st, hits),
                Line::App(i) => self.draw_app(p, r, i, st, hits),
                Line::Row(i) => {
                    if let Some(row) = rows.get(i) {
                        draw_row(p, room::inset(r, 0.0, 2.0), row, hits);
                    }
                }
                Line::Battery => draw_battery(p, RectF { h: r.h - 12.0, ..r }, st),
                Line::Modes(now) => draw_modes(p, r, now, hits),
                Line::None(words) => p.text(words, room::inset(r, 4.0, 0.0), &text(13.0, 400, p.theme.faint())),
                Line::Icon(i) => self.tray.draw_line(p, room::inset(r, 0.0, 2.0), i, hits),
                Line::Gap => {}
            }
        }
        p.pop_clip();
        // Rows scrolled out of view must not take clicks.
        clip_hits(hits, first, view);
    }

    /// An app that plays something: its picture mutes it.
    fn draw_app(&mut self, p: &mut Painter, r: RectF, i: usize, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let Some(app) = st.apps.get(i) else { return };
        let mut a = Room(room::inset(r, 4.0, 2.0));
        let icon = centred(a.left(32.0), 30.0, 30.0);
        p.moved(if app.muted { 0.45 } else { 1.0 }, (0.0, 0.0), |p| match app_icons::get(&app.key) {
            Some(b) => p.scaled_image(&b, icon),
            None => parts::letter(p, icon, &app.name),
        });
        p.light_as(icon, 9.0);
        p.call(icon, &format!("{}: {}", tr("Mute"), app.name), Some(app.muted));
        hits.push(hit(icon, CtlAction::AppMute(i)));
        a.left(12.0);
        let line = a.bottom(18.0);
        let words = if app.muted { tr("Muted").to_string() } else { percent(app.level) };
        let t = TextStyle { align: Align::Right, ..text(11.5, 400, p.theme.dim()) };
        let w = p.text_width(&words, &t).ceil() + 1.0;
        p.text(&words, a.right(w), &t);
        a.right(8.0);
        p.text(&app.name, a.0, &text(12.5, 600, p.theme.text));
        parts::thin_slider(p, line, if app.muted { 0.0 } else { app.level });
        p.call(line, &format!("{}: {}", tr("Volume"), app.name), None);
        self.has_slider(Slider::App(i), line);
        hits.push(HitRegion { rect: line, action: Action::Ctl(CtlAction::Slider(Slider::App(i))), drag: true });
    }

    /// In place of the list: the network, the box for its password, and how it
    /// goes. The list would move under what is typed.
    fn draw_ask(&self, p: &mut Painter, r: RectF, n: &WifiNet, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let full = r.h >= ASK_FULL_H;
        let mut a = Room(r);
        // In the low tab it stands in the middle, above the dock at the top.
        if r.h < 220.0 {
            let h = if full { ASK_FULL_H } else { BOX_H + 6.0 + SAID_H };
            a.top(((r.h - h) / 2.0).max(0.0).floor());
        }
        if full {
            let row = a.top(48.0);
            let of = DetailRow { sub: Some(tr("Secured").into()), selected: true, action: None, ..network_row(n) };
            draw_row(p, room::inset(row, 0.0, 2.0), &of, hits);
            a.top(6.0);
        }
        let mut line = Room(a.top(BOX_H));
        let ready = !self.password.text.is_empty() && !self.sent;
        let word = tr("Connect");
        let go = line.right(parts::button_width(p, None, word).max(90.0).min(r.w * 0.45));
        line.right(8.0);
        parts::button(p, go, if ready { Kind::Primary } else { Kind::Normal }, None, word);
        hits.push(hit(go, CtlAction::WifiJoin));
        let field = line.0;
        let mut inner = Room(parts::field_box(p, field, self.password.active(), Some(GLYPH_KEY)));
        hits.push(hit(field, CtlAction::WifiPassword));
        let eye = centred(inner.right(28.0), 28.0, 28.0);
        self.password.draw(p, inner.0, tr("Password"), 13.0);
        p.light_as(eye, 14.0);
        let ink = if self.password.shown { p.theme.accent } else { p.theme.dim() };
        p.icon(GLYPH_EYE, eye, 14.0, ink);
        hits.push(hit(eye, CtlAction::SeePassword));

        let wrong = !self.sent && st.not_joined.as_ref() == Some(&n.ssid);
        let (words, ink) = match () {
            _ if self.sent => (tr("Working on it…"), p.theme.text),
            _ if wrong => (tr(WRONG_PASSWORD), p.theme.bad()),
            _ => (tr("Windows keeps the password, Halong doesn't"), p.theme.dim()),
        };
        a.top(6.0);
        p.text(words, room::inset(a.top(SAID_H), 4.0, 0.0), &text(12.0, 400, ink));
    }
}

pub(super) fn hit(rect: RectF, a: CtlAction) -> HitRegion {
    HitRegion { rect, action: Action::Ctl(a), drag: false }
}

fn network_row(n: &WifiNet) -> DetailRow {
    let one = ControlsState { networks: vec![WifiNet { connected: false, ..n.clone() }], ..ControlsState::default() };
    rows::detail_rows(QuickPage::Wifi, &one, None).remove(0)
}

fn draw_output(p: &mut Painter, r: RectF, i: usize, st: &ControlsState, hits: &mut Vec<HitRegion>) {
    let Some(o) = st.outputs.get(i) else { return };
    let r = room::inset(r, 0.0, 2.0);
    parts::choice(p, r, &o.name, o.default);
    hits.push(hit(r, CtlAction::PickOutput(i)));
}

/// How full the battery is, large.
fn draw_battery(p: &mut Painter, r: RectF, st: &ControlsState) {
    let Some((pct, plugged)) = st.battery else { return };
    parts::card(p, r);
    let mut a = Room(room::inset(r, 16.0, 0.0));
    let ring = a.left(44.0);
    let ink = if pct <= LOW_BATTERY && !plugged { p.theme.bad() } else { p.theme.good() };
    parts::dial(p, ring, 18.0, 4.5, f32::from(pct) / 100.0, ink, p.theme.track());
    a.left(12.0);
    let mid = r.y + r.h / 2.0;
    p.text(&format!("{pct}%"), RectF { y: mid - 21.0, h: 22.0, ..a.0 }, &text(17.0, 600, p.theme.text));
    p.text(&rows::battery_state(st), RectF { y: mid + 2.0, h: 18.0, ..a.0 }, &text(12.5, 400, p.theme.dim()));
}

/// The power modes side by side, the one in use marked.
fn draw_modes(p: &mut Painter, r: RectF, now: Mode, hits: &mut Vec<HitRegion>) {
    let all = power::MODES.map(|m| (power::label(m), m == now));
    for (cell, m) in parts::segments(p, r, &all).into_iter().zip(power::MODES) {
        p.call(cell, power::label(m), Some(m == now));
        hits.push(hit(cell, CtlAction::PowerMode(m)));
    }
}

/// A network, a device, a switch, one of several.
fn draw_row(p: &mut Painter, r: RectF, row: &DetailRow, hits: &mut Vec<HitRegion>) {
    if row.is_choice() {
        parts::choice(p, r, &row.title, row.selected);
        hits.extend(row.action.clone().map(|a| hit(r, a)));
        return;
    }
    let is_switch = matches!(row.control, RowControl::Switch(_));
    if is_switch {
        p.round_rect(r, parts::ROW, p.theme.card());
    }
    let mut a = Room(room::inset(r, 12.0, 0.0));
    let ink = if row.selected { p.theme.accent } else { p.theme.text };
    p.icon(row.glyph, a.left(20.0), 16.0, ink);
    a.left(12.0);
    let mut press = r;
    match &row.control {
        RowControl::None => {}
        RowControl::Switch(on) => {
            let sw = a.right(parts::SWITCH.0);
            parts::switch(p, sw.x + sw.w, r.y + r.h / 2.0, if *on { 1.0 } else { 0.0 });
            a.right(8.0);
        }
        RowControl::Sign(g) => {
            p.icon(*g, a.right(16.0), 11.0, p.theme.faint());
            a.right(8.0);
        }

        RowControl::Button(label) => {
            let w = parts::button_width(p, None, label).min(r.w * 0.45);
            press = centred(a.right(w), w, 30.0);
            parts::button(p, press, Kind::Normal, None, label);
            a.right(8.0);
        }
    }
    let title = text(13.0, if row.selected || row.sub.is_some() { 600 } else { 400 }, p.theme.text);
    match &row.sub {
        Some(sub) => {
            let mid = r.y + r.h / 2.0;
            p.text(&row.title, RectF { y: mid - 18.0, h: 19.0, ..a.0 }, &title);
            let ink = if row.warns { p.theme.warn() } else { p.theme.dim() };
            p.text(sub, RectF { y: mid, h: 17.0, ..a.0 }, &text(11.5, 400, ink));
        }
        None => p.text(&row.title, a.0, &title),
    }
    let Some(action) = &row.action else { return };
    if press == r {
        p.light_as(r, parts::ROW);
    }
    // "Connect" or "Disconnect" would be on every row.
    match (&row.control, row.does) {
        (RowControl::Switch(on), _) => p.call(press, &row.title, Some(*on)),
        (RowControl::Button(does), _) => p.call(press, &format!("{does}: {}", row.title), None),
        (_, Some(does)) => p.call(press, &format!("{does}: {}", row.title), None),
        _ => {}
    }
    hits.push(hit(press, action.clone()));
}

/// Nothing is there, and why.
fn draw_empty(p: &mut Painter, r: RectF, page: QuickPage, st: &ControlsState, hits: &mut Vec<HitRegion>) {
    let (glyph, title, sub) = rows::empty(page, st);
    let Some((label, _)) = rows::help(page, st) else { return parts::empty(p, r, glyph, title, sub) };
    let w = parts::button_width(p, None, label).max(120.0).min(r.w);
    let mut a = Room(r);
    // Close below the words, not at the far end.
    let spare = (r.h - 170.0).max(0.0) / 2.0;
    a.top(spare);
    a.bottom(spare);
    let b = centred(a.bottom(34.0), w, 34.0_f32.min(r.h * 0.3));
    parts::empty(p, a.0, glyph, title, sub);
    parts::button(p, b, Kind::Normal, None, label);
    hits.push(hit(b, CtlAction::Help));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::audio::{AppVolume, Output};

    #[test]
    fn sound_has_where_it_comes_out_and_how_loud_each_app_is_on_one_page() {
        let none = ControlsState::default();
        assert_eq!(lines(QuickPage::Sound, &none, 0, 0, true).len(), 5, "says that there is neither");
        let st = ControlsState { outputs: vec![Output::default(); 2], apps: vec![AppVolume::default(); 3], ..none };
        let all = lines(QuickPage::Sound, &st, 0, 0, true);
        assert_eq!(all.iter().filter(|l| matches!(l, Line::Output(_))).count(), 2);
        assert_eq!(all.last(), Some(&Line::App(2)));
        let h = |s: &Sizes| all.iter().map(|l| height(*l, QuickPage::Sound, s)).sum::<f32>();
        assert_eq!(h(&TALL), 28.0 + 2.0 * 44.0 + 12.0 + 28.0 + 3.0 * 56.0);
        assert!(h(&LOW) < h(&TALL));
    }

    #[test]
    fn power_shows_the_battery_large_only_where_there_is_room() {
        let st = ControlsState { battery: Some((60, false)), power: Some(Mode::Balanced), ..ControlsState::default() };
        assert_eq!(lines(QuickPage::Power, &st, 2, 0, true)[0], Line::Battery);
        assert_eq!(lines(QuickPage::Power, &st, 2, 0, false)[1], Line::Modes(Mode::Balanced));
        // A plan without modes: only the plans.
        let plain = ControlsState { power: None, battery: None, ..st };
        assert_eq!(lines(QuickPage::Power, &plain, 2, 0, true).len(), 3);
        assert!(lines(QuickPage::Power, &plain, 0, 0, true).is_empty());
    }
}
