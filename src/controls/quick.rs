//! Quick settings as a panel above the dock (`Tall::Quick`): the large tiles,
//! brightness and volume, two pages of small tiles, the programs in the
//! background, and the foot with the battery. The island's tab has the same
//! state, service and actions.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::HashSet;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};

use super::pages::{self, hit};
use super::panel::{ControlsPanel, CtlAction, Slider, battery_color, battery_glyph, volume_glyph};
use super::rows;
use super::service::{ControlAction, ControlsState};
use super::tiles::{self, Press, TileSpec, TileState, WideSpec};
use super::{in_use, system};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::panels::{Ctx, QuickPage};
use crate::render::image::sign_bitmap;
use crate::taskbar::tray::{chosen, on_dock};
use crate::taskbar::{TrayChoice, icons, tray_choices};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Painter, TextStyle};
use crate::ui::parts::{self, Kind, Wide};
use crate::ui::room::{self, Room, centred, columns};

pub(super) const W: f32 = 384.0;
const PAD: f32 = 16.0;
const GAP: f32 = 8.0;
/// Between two groups.
const APART: f32 = 12.0;
const SLIDER_H: f32 = 38.0;
const SLIDER_GAP: f32 = 10.0;
/// The strip with a dot for each page of small tiles.
const DOTS_H: f32 = 19.0;
/// Two rows of small tiles, and the dots of their pages below.
const TILES_H: f32 = 2.0 * parts::SMALL_TILE_H + GAP + DOTS_H;
const TRAY_HEAD: f32 = 28.0;
const TRAY_ROW: f32 = 42.0;
const TRAY_COLS: usize = 8;
const TRAY_CELL: f32 = 36.0;
const TRAY_ICON: f32 = 16.0;
const TRAY_PAD_X: f32 = 10.0;
const TRAY_PAD_Y: f32 = 8.0;
const TRAY_HEAD_GAP: f32 = 6.0;
const FOOT_H: f32 = 36.0;
const FOOT_BTN: f32 = 32.0;
const FOOT_GAP: f32 = 6.0;
/// More of them than anybody has would leave no room for the rest.
const TRAY_ROWS_MOST: usize = 4;

const GLYPH_SUN: char = '\u{E706}';
const GLYPH_DOWN: char = '\u{E70D}';
const GLYPH_UP: char = '\u{E70E}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_POWER: char = '\u{E7E8}';
const GLYPH_GEAR: char = '\u{E713}';
const GLYPH_MIC: char = '\u{E720}';

/// The programs in the background, as the dock knows them.
#[derive(Default)]
pub(super) struct Tray {
    pub icons: Vec<(TrayChoice, Option<ID2D1Bitmap1>)>,
    /// `[taskbar] tray_shown` and `tray_hidden`.
    lists: (Vec<String>, Vec<String>),
}

impl Tray {
    /// Looks at them again; whether anything has changed.
    pub fn look(&mut self, ctx: &Ctx) -> bool {
        // The dock is too busy to say: as they were.
        let Some(all) = tray_choices() else { return false };
        let mut seen = HashSet::new();
        let all: Vec<TrayChoice> = all.into_iter().filter(|c| seen.insert(c.key.clone())).collect();
        let picture = |c: &TrayChoice| c.picture.as_ref().map(|p| p.handle().0 as isize);
        let same = |(a, _): &(TrayChoice, _), b: &TrayChoice| a.key == b.key && a.tip == b.tip && a.windows == b.windows && picture(a) == picture(b);
        let cfg = &ctx.cfg.taskbar;
        let lists = (cfg.tray_shown.clone(), cfg.tray_hidden.clone());
        if lists == self.lists && self.icons.len() == all.len() && self.icons.iter().zip(&all).all(|(a, b)| same(a, b)) {
            return false;
        }
        self.lists = lists;
        let scale = crate::monitors::info_for(unsafe { MonitorFromWindow(ctx.hwnd, MONITOR_DEFAULTTONEAREST) }).map_or(1.0, |m| m.scale);
        let (px, dark) = (icons::native_icon_px(TRAY_ICON, scale).max(1) as u32, ctx.cfg.active_theme().is_dark());
        let draw = |c: &TrayChoice| c.picture.as_ref().and_then(|p| sign_bitmap(ctx.dev, p.handle(), px, dark).ok());
        self.icons = all.into_iter().map(|c| (draw(&c), c)).map(|(b, c)| (c, b)).collect();
        true
    }

    fn is_on_dock(&self, c: &TrayChoice) -> bool {
        on_dock(&c.key, &self.lists.0, &self.lists.1, c.windows)
    }

    /// The two lists once the icon `key` is on the dock, or no longer.
    pub fn turned(&mut self, key: &str) -> Option<(Vec<String>, Vec<String>)> {
        let (c, _) = self.icons.iter().find(|(c, _)| c.key == key)?;
        self.lists = chosen(key, !self.is_on_dock(c), c.windows, &self.lists.0, &self.lists.1);
        Some(self.lists.clone())
    }

    /// A program with a switch: whether its icon stays on the dock.
    pub fn draw_line(&self, p: &mut Painter, r: RectF, i: usize, hits: &mut Vec<HitRegion>) {
        let Some((c, picture)) = self.icons.get(i) else { return };
        p.round_rect(r, 13.0, p.theme.card());
        let mut a = Room(room::inset(r, 12.0, 0.0));
        let name = words_of(c);
        draw_icon(p, a.left(22.0), picture.as_ref(), &name);
        a.left(10.0);
        let sw = a.right(parts::SWITCH.0);
        let on = self.is_on_dock(c);
        parts::switch(p, sw.x + sw.w, r.y + r.h / 2.0, if on { 1.0 } else { 0.0 });
        a.right(10.0);
        p.text(&name, a.0, &TextStyle { size: 13.0, color: p.theme.text, ..TextStyle::default() });
        p.call(r, &name, Some(on));
        hits.push(hit(r, CtlAction::KeepIcon(c.key.clone())));
    }
}

/// What an icon says of itself, on one line, or what its program is called.
fn words_of(c: &TrayChoice) -> String {
    let tip = c.tip.split(['\r', '\n']).map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    match (tip.is_empty(), c.exe.is_empty()) {
        (false, _) => tip,
        (true, false) => crate::music::panel::app_name(&c.exe),
        (true, true) => tr("App in the background").into(),
    }
}

fn draw_icon(p: &mut Painter, r: RectF, picture: Option<&ID2D1Bitmap1>, name: &str) {
    match picture {
        Some(b) => p.crisp_image(b, centred(r, TRAY_ICON, TRAY_ICON)),
        None => parts::letter(p, centred(r, 18.0, 18.0), name),
    }
}

/// How many rows the icons take.
fn tray_rows(n: usize) -> usize {
    n.div_ceil(TRAY_COLS).min(TRAY_ROWS_MOST)
}

/// How high all of it is, with so many sliders and icons.
fn main_height(sliders: usize, icons: usize) -> f32 {
    let tiles = 2.0 * parts::WIDE_TILE_H + GAP + APART;
    let tray = if icons > 0 { 2.0 * TRAY_PAD_Y + TRAY_HEAD + TRAY_HEAD_GAP + tray_rows(icons) as f32 * TRAY_ROW + GAP } else { 0.0 };
    2.0 * PAD + tiles + sliders as f32 * (SLIDER_H + SLIDER_GAP) + TILES_H + tray + FOOT_H
}

impl ControlsPanel {
    /// How large a page is, in at most this `room`.
    pub(super) fn quick_size(&self, page: QuickPage, room: (f32, f32)) -> (f32, f32) {
        let h = match page {
            QuickPage::Main | QuickPage::More => {
                // Before anything is known: a laptop's own screen can be dimmed.
                let dims = self.state.as_ref().map_or_else(|| system::battery().is_some(), |st| st.brightness.is_some());
                main_height(1 + usize::from(dims), self.tray.icons.len())
            }
            _ => self.page_height(page, PAD),
        };
        (W.min(room.0), h.min(room.1))
    }

    /// Another page shows, or the first one: what it lists is read from now on.
    fn turned_to(&mut self, page: QuickPage) {
        if self.tall == Some(page) {
            return;
        }
        if self.tall.is_none() {
            let screen = crate::monitors::info_for(unsafe { MonitorFromWindow(self.window(), MONITOR_DEFAULTTONEAREST) });
            self.act(ControlAction::OnScreen(screen.map(|m| m.id)));
        }
        self.stop_asking();
        self.tall = Some(page);
        self.scroll = 0.0;
        self.pending = None;
        self.mixer &= page == QuickPage::Main;
        self.act(ControlAction::Detail(rows::reads(page)));
    }

    pub(super) fn draw_quick(&mut self, p: &mut Painter, area: RectF, page: QuickPage, hits: &mut Vec<HitRegion>) {
        self.turned_to(page);
        self.sliders.clear();
        let known = self.state.is_some();
        let st = self.state.clone().unwrap_or_default();
        let a = area.inset(PAD);
        match page {
            QuickPage::Main | QuickPage::More => self.draw_main(p, a, page, &st, known, hits),
            _ => self.draw_page(p, a, page, &st, true, hits),
        }
    }

    fn draw_main(&mut self, p: &mut Painter, area: RectF, page: QuickPage, st: &ControlsState, known: bool, hits: &mut Vec<HitRegion>) {
        let mut a = Room(area);
        for pair in tiles::WIDE.chunks(2) {
            for (id, r) in pair.iter().zip(columns(a.top(parts::WIDE_TILE_H), 2, GAP)) {
                let mut t = tiles::wide(*id, st);
                if !known {
                    // It is being read: nothing is said that may be wrong.
                    (t.sub, t.on, t.press) = ("\u{2026}".into(), false, None);
                }
                draw_wide(p, r, &t, CtlAction::Turn, hits);
            }
            a.top(GAP);
        }
        a.top(APART - GAP);
        if let Some(level) = st.brightness {
            let r = a.top(SLIDER_H);
            self.draw_slider(p, r, level, GLYPH_SUN, Slider::Brightness, hits);
            a.top(SLIDER_GAP);
        }
        let mut row = Room(a.top(SLIDER_H));
        a.top(SLIDER_GAP);
        let more = row.right(SLIDER_H);
        row.right(6.0);
        let (level, muted) = st.volume.unwrap_or((0.0, true));
        self.draw_slider(p, row.0, if muted { 0.0 } else { level }, volume_glyph(level, muted), Slider::Volume, hits);
        parts::icon_button(p, more, if self.mixer { GLYPH_UP } else { GLYPH_DOWN });
        p.call(more, tr("Volume mixer"), Some(self.mixer));
        hits.push(hit(more, CtlAction::Mixer));

        // In the place of the tiles, so that nothing moves away under the pointer.
        let tiles = a.top(TILES_H);
        self.tiles_at = tiles;
        if self.mixer {
            self.draw_mixer(p, tiles, st, hits);
        } else {
            draw_small(p, tiles, page, st, hits);
        }
        if !self.tray.icons.is_empty() {
            self.draw_tray(p, &mut a, hits);
        }
        draw_foot(p, a.bottom(FOOT_H), st, hits);
    }

    /// How loud each app is.
    fn draw_mixer(&mut self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let mut a = Room(r);
        parts::label(p, a.top(TRAY_HEAD), tr("Volume mixer"));
        a.bottom(APART);
        let lines = pages::app_lines(st);
        self.draw_lines(p, a.0, &lines, QuickPage::Sound, &[], st, &pages::TALL, hits);
    }

    fn draw_tray(&self, p: &mut Painter, a: &mut Room, hits: &mut Vec<HitRegion>) {
        let rows = tray_rows(self.tray.icons.len());
        let card_h = 2.0 * TRAY_PAD_Y + TRAY_HEAD + TRAY_HEAD_GAP + rows as f32 * TRAY_ROW;
        let card = a.top(card_h);
        a.top(GAP);
        // Frame the background tray apps clearly so running tasks stand out from the footer.
        p.round_rect(card, parts::CARD, p.theme.card());
        p.round_rect_stroke(card, parts::CARD, 1.0, p.theme.line());
        let mut inner = Room(room::inset(card, TRAY_PAD_X, TRAY_PAD_Y));
        let mut head = Room(inner.top(TRAY_HEAD));
        let word = tr("Pin icons");
        let b = head.right(parts::button_width(p, Some(GLYPH_PIN), word).min(W * 0.5));
        parts::button(p, b, Kind::Normal, Some(GLYPH_PIN), word);
        hits.push(hit(b, CtlAction::Turn(QuickPage::Tray)));
        parts::label(p, head.0, tr("In the background"));
        inner.top(TRAY_HEAD_GAP / 2.0);
        p.round_rect(RectF { x: inner.0.x, y: inner.0.y, w: inner.0.w, h: 1.0 }, 0.0, p.theme.line());
        inner.top(TRAY_HEAD_GAP / 2.0);
        for row in self.tray.icons.chunks(TRAY_COLS).take(TRAY_ROWS_MOST) {
            for ((c, picture), cell) in row.iter().zip(columns(inner.top(TRAY_ROW), TRAY_COLS, 0.0)) {
                let cell = centred(cell, TRAY_CELL, TRAY_CELL);
                let name = words_of(c);
                p.round_rect(cell, 10.0, p.theme.well());
                p.light_as(cell, 10.0);
                draw_icon(p, cell, picture.as_ref(), &name);
                p.call(cell, &name, None);
                hits.push(hit(cell, CtlAction::Tray(c.key.clone(), false)));
            }
        }
    }

    /// A thick slider, and where it is.
    pub(super) fn draw_slider(&mut self, p: &mut Painter, r: RectF, value: f32, glyph: char, which: Slider, hits: &mut Vec<HitRegion>) {
        parts::slider(p, r, value, Some(glyph));
        self.has_slider(which, r);
        hits.push(HitRegion { rect: r, action: Action::Ctl(CtlAction::Slider(which)), drag: true });
    }
}

/// What the power button offers, in the menu of the whole program; the answer
/// comes as `AppEvent::Picked` with `Of::Power` (`App::on_picked`).
pub(super) fn power_menu(ctx: &Ctx) {
    use crate::taskbar::launcher::power;
    use crate::ui::menu::{self, Of};
    menu::show(ctx.hwnd, Of::Power, menu::power_lines(power::can()), None, ctx.cfg.active_theme(), ctx.tx);
}

/// A wide tile; `to` leads to a page.
pub(super) fn draw_wide(p: &mut Painter, r: RectF, t: &WideSpec, to: fn(QuickPage) -> CtlAction, hits: &mut Vec<HitRegion>) {
    let more = t.page.is_some();
    let arrow = parts::wide_tile(p, r, &Wide { glyph: t.glyph, title: t.title, sub: &t.sub, on: t.on, more });
    let press = t.press.clone().map(|press| match press {
        Press::Do(a) => (a, true),
        Press::Page(page) => (to(page), false),
    });
    let Some((action, switches)) = press else { return };
    let name = if t.sub.is_empty() { t.title.to_string() } else { format!("{}: {}", t.title, t.sub) };
    p.call(r, &name, switches.then_some(t.on));
    hits.push(hit(r, action));
    // Where the tile itself leads to the page there is nothing more to press.
    if let (Some(arrow), Some(page), true) = (arrow, t.page, switches) {
        p.light_as(arrow, parts::WIDE_TILE);
        p.call(arrow, &format!("{}: {}", tr("More"), t.title), None);
        hits.push(hit(arrow, to(page)));
    }
}

/// A small tile; `to` leads to a page.
pub(super) fn draw_tile(p: &mut Painter, r: RectF, t: &TileSpec, to: fn(QuickPage) -> CtlAction, hits: &mut Vec<HitRegion>) {
    let there = t.state != TileState::Missing;
    p.moved(if there { 1.0 } else { 0.45 }, (0.0, 0.0), |p| parts::small_tile(p, r, t.glyph, t.word, t.state == TileState::On));
    if !there {
        return;
    }
    p.call(r, t.name, t.on());
    hits.push(hit(r, t.page.map_or(CtlAction::Toggle(t.id), to)));
}

/// One of the two pages of small tiles, and a dot for each.
fn draw_small(p: &mut Painter, r: RectF, page: QuickPage, st: &ControlsState, hits: &mut Vec<HitRegion>) {
    let now = usize::from(page == QuickPage::More);
    let all = tiles::present_first(tiles::ABOVE_DOCK[now].map(|id| tiles::tile(id, st, p.theme.is_dark())).to_vec());
    let mut a = Room(r);
    for row in all.chunks(4) {
        for (t, cell) in row.iter().zip(columns(a.top(parts::SMALL_TILE_H), 4, GAP)) {
            draw_tile(p, cell, t, CtlAction::Turn, hits);
        }
        a.top(GAP);
    }
    let mid = r.x + r.w / 2.0;
    let y = r.y + r.h - DOTS_H / 2.0;
    for (i, to) in [QuickPage::Main, QuickPage::More].into_iter().enumerate() {
        let x = mid + if i == 0 { -6.0 } else { 6.0 };
        let ink = if i == now { p.theme.text } else { p.theme.faint() };
        p.circle(x, y, if i == now { 3.0 } else { 2.5 }, ink);
        let around = RectF { x: x - 6.0, y: y - 6.0, w: 12.0, h: 12.0 };
        p.call(around, &trf("Page {}", &[&(i + 1)]), None);
        hits.push(hit(around, CtlAction::Turn(to)));
    }
}

/// The battery, or who listens; and what one leaves for.
fn draw_foot(p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
    let mut a = Room(r);
    let foot_btn = |p: &mut Painter, slot: RectF, glyph: char, name: &str, action: CtlAction, hits: &mut Vec<HitRegion>| {
        let b = centred(slot, FOOT_BTN, FOOT_BTN);
        p.round_rect(b, FOOT_BTN / 2.0, p.theme.card());
        p.round_rect_stroke(b, FOOT_BTN / 2.0, 1.0, p.theme.line());
        p.light_as(b, FOOT_BTN / 2.0);
        p.icon(glyph, b, 14.5, p.theme.text);
        p.call(b, name, None);
        hits.push(hit(b, action));
    };
    // Session actions (Power, Lock) grouped on the right, separated cleanly from app Settings.
    foot_btn(p, a.right(FOOT_BTN), GLYPH_POWER, tr("Power"), CtlAction::PowerMenu, hits);
    a.right(FOOT_GAP);
    foot_btn(p, a.right(FOOT_BTN), rows::GLYPH_LOCK, tr("Lock"), CtlAction::Lock, hits);
    a.right(8.0);
    let div = a.right(1.0);
    p.round_rect(RectF { x: div.x, y: div.y + (div.h - 18.0) / 2.0, w: 1.0, h: 18.0 }, 0.5, p.theme.line());
    a.right(8.0);
    foot_btn(p, a.right(FOOT_BTN), GLYPH_GEAR, tr("Settings"), CtlAction::OurSettings, hits);
    a.right(8.0);
    let dim = TextStyle { size: 12.5, color: p.theme.dim(), ..TextStyle::default() };
    if let Some(e) = &st.error {
        a.left(4.0);
        return p.text(tr(e), a.0, &TextStyle { size: 12.0, color: p.theme.bad(), ..dim });
    }
    if let Some((pct, charging)) = st.battery {
        let ink = battery_color(charging, p.theme);
        p.icon(battery_glyph(pct, charging), a.left(24.0), 18.0, ink);
        a.left(6.0);
        let left = st.battery_minutes.filter(|_| !charging).map_or(String::new(), |m| format!(" \u{00B7} {}", rows::time_left(m)));
        return p.text(&format!("{pct}%{left}"), a.0, &dim);
    }
    if let Some(who) = in_use::now().microphone.first().filter(|w| !w.is_empty()) {
        p.icon(GLYPH_MIC, a.left(20.0), 14.0, p.theme.warn());
        a.left(6.0);
        p.text(&trf("{} is listening", &[who]), a.0, &dim);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::controls::audio::{AppVolume, Output};
    use crate::controls::power::{Mode, Plan};
    use crate::controls::tiles::TileId;
    use crate::controls::wifi::WifiNet;
    use crate::controls::bluetooth::BtDevice;
    use crate::panels::{Panel, Tall};
    use crate::ui::painter::shot;

    /// More than any screen has.
    const ROOM: (f32, f32) = (1920.0, 1000.0);

    pub fn full() -> ControlsState {
        let app = |name: &str, level, muted| AppVolume { key: format!(r"C:\{name}.exe"), name: name.into(), level, muted, active: true, ..AppVolume::default() };
        let out = |name: &str, default, headphones| Output { id: name.into(), name: name.into(), default, headphones };
        let net = |ssid: &str, bars, secure, connected| WifiNet { ssid: ssid.into(), bars, secure, connected, asks: secure && !connected };
        let dev = |name: &str, connected, audio| BtDevice { address: name.into(), name: name.into(), connected, audio };
        let mut st = ControlsState {
            volume: Some((0.62, false)),
            outputs: vec![out("Headphones", true, true), out("Speakers", false, false)],
            apps: vec![app("Music", 0.8, false), app("Browser", 0.45, false), app("Game", 0.6, true)],
            mic_muted: Some(false),
            brightness: Some(0.7),
            wifi: Some(true),
            wifi_name: Some("Lighthouse".into()),
            network: Some("Lighthouse".into()),
            bluetooth: Some(true),
            bt_connected: Some(("Headphones".into(), Some(80))),
            airplane: Some(false),
            energy_saver: Some(false),
            night_light: Some(false),
            hotspot: Some(false),
            nearby: None,
            quiet: Some(false),
            hdr: Some(false),
            battery: Some((78, false)),
            battery_minutes: Some(312),
            power: Some(Mode::Balanced),
            plans: vec![Plan { id: 1, name: "Balanced".into(), active: true }, Plan { id: 2, name: "High performance".into(), active: false }],
            networks: vec![net("Lighthouse", 4, true, true), net("Harbour", 3, true, false), net("Cafe", 2, false, false), net("Upstairs", 1, true, false)],
            bt_devices: vec![dev("Headphones", true, true), dev("Speaker", false, true), dev("Mouse", true, false)],
            list_ready: true,
            ..ControlsState::default()
        };
        (st.access.magnifier, st.access.live_captions, st.access.sticky_keys) = (Some(false), Some(true), Some(false));
        st
    }

    fn panel(st: Option<ControlsState>, icons: usize) -> ControlsPanel {
        let mut c = ControlsPanel::new();
        c.state = st;
        let one = |i: usize| TrayChoice { key: format!("app{i}.exe|1"), exe: format!(r"C:\app{i}.exe"), tip: ["Backup", "Sync", "Mail", "Printer", "Keys"][i % 5].into(), windows: i.is_multiple_of(3), picture: None };
        c.tray.icons = (0..icons).map(|i| (one(i), None)).collect();
        c
    }

    #[test]
    fn it_is_as_high_as_smooths_but_for_the_dots_of_the_pages() {
        // docs/images/dark.jpg: with brightness, without icons. It has no pages.
        let dots = DOTS_H - APART;
        assert_eq!(main_height(2, 0), 460.0 + dots);
        assert_eq!(main_height(1, 0), 412.0 + dots);
        assert_eq!(main_height(2, 9) - main_height(2, 8), TRAY_ROW);
        assert_eq!(main_height(2, 500), main_height(2, 32), "never higher than the screen");
        let c = panel(Some(full()), 5);
        let size = |page, room| c.tall_size(Tall::Quick(page), room).unwrap();
        assert_eq!(size(QuickPage::Main, ROOM), size(QuickPage::More, ROOM), "the second tiles take their place");
        assert_eq!(size(QuickPage::Main, (1280.0, 400.0)).1, 400.0);
        assert_eq!(size(QuickPage::Wifi, ROOM), (W, 440.0));
        assert!(size(QuickPage::Sound, ROOM).1 <= 620.0);
    }

    #[test]
    fn the_mixer_takes_the_place_of_the_tiles_and_nothing_else_moves() {
        let mut c = panel(Some(full()), 5);
        let closed = c.tall_size(Tall::Quick(QuickPage::Main), ROOM);
        let at = |c: &mut ControlsPanel, want: &CtlAction| {
            let hits = draw(c, "quick-mixer", QuickPage::Main);
            hits.iter().find(|h| h.action == Action::Ctl(want.clone())).map(|h| h.rect)
        };
        let tray = CtlAction::Tray("app0.exe|1".into(), false);
        let volume = CtlAction::Slider(Slider::Volume);
        let before = (at(&mut c, &tray), at(&mut c, &volume));
        assert!(before.0.is_some() && at(&mut c, &CtlAction::Toggle(TileId::Quiet)).is_some());
        c.mixer = true;
        assert_eq!(c.tall_size(Tall::Quick(QuickPage::Main), ROOM), closed);
        assert_eq!((at(&mut c, &tray), at(&mut c, &volume)), before);
        assert!(at(&mut c, &CtlAction::Toggle(TileId::Quiet)).is_none() && at(&mut c, &CtlAction::AppMute(0)).is_some());
    }

    /// What can be pressed on a page, all of it inside.
    fn draw(c: &mut ControlsPanel, name: &str, page: QuickPage) -> Vec<HitRegion> {
        let (w, h) = c.tall_size(Tall::Quick(page), ROOM).unwrap();
        let mut hits = Vec::new();
        shot::take(name, w as u32, h as u32, |p| c.draw_tall(p, RectF { x: 0.0, y: 0.0, w, h }, Tall::Quick(page), &mut hits));
        for h2 in &hits {
            assert!(h2.rect.x >= -0.01 && h2.rect.x + h2.rect.w <= w + 0.01 && h2.rect.y >= 0.0 && h2.rect.y + h2.rect.h <= h + 0.01, "{page:?}: {h2:?}");
        }
        hits
    }

    #[test]
    fn every_page_leads_back_and_every_tile_somewhere() {
        let mut c = panel(Some(full()), 5);
        let has = |hits: &[HitRegion], a: CtlAction| hits.iter().any(|h| h.action == Action::Ctl(a.clone()));
        let main = draw(&mut c, "quick", QuickPage::Main);
        for page in [QuickPage::Wifi, QuickPage::Bluetooth, QuickPage::Sound, QuickPage::Power, QuickPage::More, QuickPage::Tray, QuickPage::Cast, QuickPage::Accessibility] {
            assert!(has(&main, CtlAction::Turn(page)), "{page:?}");
        }
        assert!(has(&main, CtlAction::Lock) && has(&main, CtlAction::PowerMenu) && has(&main, CtlAction::OurSettings));
        let more = draw(&mut c, "quick-more", QuickPage::More);
        assert!(has(&more, CtlAction::Turn(QuickPage::Project)) && has(&more, CtlAction::Toggle(TileId::Hdr)));
        assert!(!has(&more, CtlAction::Toggle(TileId::Nearby)), "this PC hasn't got it");
        for page in [QuickPage::Wifi, QuickPage::Bluetooth, QuickPage::Sound, QuickPage::Power, QuickPage::Tray, QuickPage::Cast, QuickPage::Accessibility, QuickPage::Project] {
            let hits = draw(&mut c, "quick-page", page);
            assert!(has(&hits, CtlAction::Turn(QuickPage::Main)), "{page:?}");
            assert_eq!(c.tall, Some(page));
        }
    }

    #[test]
    fn a_right_click_on_an_icon_is_its_apps_and_a_switch_keeps_it_on_the_dock() {
        let mut c = panel(Some(full()), 3);
        let hits = draw(&mut c, "quick-tray", QuickPage::Main);
        let icon = hits.iter().find(|h| matches!(&h.action, Action::Ctl(CtlAction::Tray(..)))).unwrap();
        assert_eq!(crate::ui::hit::right_click(&icon.action), Some(Action::Ctl(CtlAction::Tray("app0.exe|1".into(), true))));
        // Windows has the first one on the dock already, the second not.
        assert_eq!(c.tray.turned("app0.exe|1"), Some((vec![], vec!["app0.exe|1".into()])));
        assert_eq!(c.tray.turned("app1.exe|1"), Some((vec!["app1.exe|1".into()], vec!["app0.exe|1".into()])));
        assert_eq!(c.tray.turned("app0.exe|1"), Some((vec!["app1.exe|1".into()], vec![])));
        assert_eq!(c.tray.turned("gone"), None);
    }

    #[test]
    fn it_opens_before_anything_is_known() {
        let mut c = panel(None, 0);
        let hits = draw(&mut c, "quick-first", QuickPage::Main);
        assert!(!hits.iter().any(|h| matches!(h.action, Action::Ctl(CtlAction::Toggle(TileId::Wifi)))), "nothing is switched that isn't known");
        assert!(hits.iter().any(|h| h.action == Action::Ctl(CtlAction::Lock)));
        for page in [QuickPage::Wifi, QuickPage::Sound, QuickPage::Power, QuickPage::Tray] {
            draw(&mut c, "quick-first", page);
        }
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything_and_never_the_password() {
        use crate::access::{Role, names};
        let read = |c: &mut ControlsPanel, page| {
            let (w, h) = c.tall_size(Tall::Quick(page), ROOM).unwrap();
            let (mut hits, mut said) = (Vec::new(), None);
            shot::take("quick-read", w as u32, h as u32, |p| {
                p.keep_said();
                c.draw_tall(p, RectF { x: 0.0, y: 0.0, w, h }, Tall::Quick(page), &mut hits);
                said = p.take_said();
            });
            let nodes = names::nodes(names::island(&hits, None, &|a| c.said(a)), &said.unwrap(), |r| r);
            assert!(nodes.iter().all(|n| !n.name.trim().is_empty()), "{nodes:?}");
            nodes.into_iter().map(|n| (n.name, n.role)).collect::<Vec<_>>()
        };
        let has = |all: &[(String, Role)], name: &str, role: Role| all.iter().any(|(n, r)| n == name && *r == role);
        let mut c = panel(Some(full()), 3);
        let main = read(&mut c, QuickPage::Main);
        assert!(has(&main, "Wi-Fi: Lighthouse", Role::Switch(true)) && has(&main, "More: Wi-Fi", Role::Button), "{main:?}");
        assert!(has(&main, "Power: Balanced", Role::Button) && has(&main, "Screenshot", Role::Button) && has(&main, "Do not disturb", Role::Switch(false)));
        assert!(has(&main, "Volume", Role::Slider(0.62)) && has(&main, "Brightness", Role::Slider(0.7)) && has(&main, "Backup", Role::Button));
        let power = read(&mut c, QuickPage::Power);
        assert!(has(&power, "Balanced", Role::Choice(true)) && has(&power, "Efficiency", Role::Choice(false)) && has(&power, "Energy saver", Role::Switch(false)), "{power:?}");
        let sound = read(&mut c, QuickPage::Sound);
        assert!(has(&sound, "Headphones", Role::Choice(true)) && has(&sound, "Mute: Game", Role::Switch(true)), "{sound:?}");
        assert!(has(&read(&mut c, QuickPage::Wifi), "Connect: Harbour", Role::Button));
        c.ask = Some(WifiNet { ssid: "Harbour".into(), bars: 3, secure: true, connected: false, asks: true });
        (c.password.text, c.password.shown) = ("hunter22".into(), true);
        let ask = read(&mut c, QuickPage::Wifi);
        assert!(has(&ask, "Password", Role::Edit { password: true }) && !format!("{ask:?}").contains("hunter"), "{ask:?}");
    }

    /// Every page, on glass: `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_quick_pages() {
        shot::language();
        let icons = |p: &mut Painter| {
            let of = |p: &mut Painter, i: usize| shot::app_icon(p, 32, ['\u{E753}', '\u{E895}', '\u{E715}', '\u{E749}', '\u{E8D7}'][i], crate::config::Rgba([0x3B, 0xF9, 0x0E, 0xA8, 0xEA][i], [0x82, 0x73, 0xA5, 0x55, 0xB3][i], [0xF6, 0x55, 0xA5, 0xF7, 0x08][i], 0xFF));
            (0..5).map(|i| of(p, i)).collect::<Vec<_>>()
        };
        let show = |name: &str, c: &mut ControlsPanel, page| {
            let (w, h) = c.tall_size(Tall::Quick(page), ROOM).unwrap();
            shot::tall(&format!("quick-{name}"), w, h, |p, area| {
                let all = icons(p);
                for (i, (_, b)) in c.tray.icons.iter_mut().enumerate() {
                    *b = Some(all[i % all.len()].clone());
                }
                c.draw_tall(p, area, Tall::Quick(page), &mut Vec::new());
            });
        };
        show("main", &mut panel(Some(full()), 5), QuickPage::Main);
        show("main-plain", &mut panel(Some(full()), 0), QuickPage::Main);
        show("more", &mut panel(Some(full()), 5), QuickPage::More);
        let mut c = panel(Some(full()), 5);
        draw(&mut c, "quick-mixer", QuickPage::Main);
        c.mixer = true;
        show("mixer", &mut c, QuickPage::Main);
        for (name, page) in [("wifi", QuickPage::Wifi), ("bluetooth", QuickPage::Bluetooth), ("sound", QuickPage::Sound), ("power", QuickPage::Power), ("tray", QuickPage::Tray), ("cast", QuickPage::Cast), ("access", QuickPage::Accessibility), ("project", QuickPage::Project)] {
            let mut st = full();
            (st.project, st.not_joined) = (Some(crate::controls::project::ProjectMode::Extend), Some("Upstairs".into()));
            show(name, &mut panel(Some(st), 5), page);
        }
        let mut c = panel(Some(full()), 0);
        draw(&mut c, "quick-ask", QuickPage::Wifi);
        c.ask = Some(WifiNet { ssid: "Harbour".into(), bars: 3, secure: true, connected: false, asks: true });
        c.password.text = "hunter22".into();
        show("ask", &mut c, QuickPage::Wifi);
        let desktop = ControlsState { wifi: None, bluetooth: None, brightness: None, battery: None, network: Some("Ethernet".into()), hotspot: None, ..full() };
        show("desktop", &mut panel(Some(desktop), 0), QuickPage::Main);
    }
}
