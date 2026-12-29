//! Quick Controls: the island's tab, and the state and the actions that the
//! panel above the dock (`quick`) shares with it. In the tab the large tiles
//! stand at the left, brightness, volume and the small tiles at the right, and
//! below them the battery. The work runs on a service thread that exists only
//! while one of the two is open.

use windows::Win32::Foundation::HWND;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::access::AccessItem;
use super::pages::hit;
use super::power::Mode;
use super::project::ProjectMode;
use super::quick::{Tray, draw_tile, draw_wide};
use super::rows;
use super::service::{ControlAction, ControlsState, Service};
use super::system::KEYS_CAST;
pub use super::tiles::TileId;
use super::tiles::{self, flip};
use super::wifi::{Secret, WifiNet};
use crate::config::{AUTO_THEME, Rgba, Theme, daylight};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::panels::{Ctx, DockShows, Panel, PanelId, QuickPage, Tall};
use crate::settings::edit::{save_key, save_keys, toml_array, toml_string};
use crate::taskbar::launcher::power::Power;
use crate::ui::field::{self, Field};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{Room, columns};
use crate::widgets::timer;
use crate::window::tray::TrayCommand;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Volume,
    Brightness,
    /// The level of the app in that row of the apps list.
    App(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub enum CtlAction {
    /// A slider's region; dragging it reports `Slide`.
    Slider(Slider),
    /// Dragged to a fraction of its width; `true` when released.
    Slide(Slider, f32, bool),
    SpeakerMute,
    /// The brightness slider goes on to the next screen.
    SwitchScreen,
    PickOutput(usize),
    /// Opens the page with the apps' own levels, whatever else shows
    /// (Win+Ctrl+V). No redraw: it was open.
    Sound,
    /// Above the dock: the apps' levels in place of the small tiles, or back.
    Mixer,
    /// Mutes or unmutes one app.
    AppMute(usize),
    /// What a press on a tile does.
    Toggle(TileId),
    /// A page behind the tiles of the tab.
    Show(QuickPage),
    /// The panel above the dock goes on to this page.
    Turn(QuickPage),
    /// The small tiles on this page of the tab.
    Page(usize),
    /// Windows' settings, those of its network, and ours.
    Settings,
    NetworkSettings,
    OurSettings,
    Lock,
    /// What the power button offers.
    PowerMenu,
    /// Back from a page to the tiles, or from a password to its list.
    Back,
    Rescan,
    /// Where Windows has more of what the page shows.
    MoreSettings,
    /// The button under an empty page's text (see `rows::help`).
    Help,
    WifiRow(usize),
    /// The box for a network's password, the eye in it, and its button.
    WifiPassword,
    SeePassword,
    WifiJoin,
    BtRow(usize),
    AccessRow(AccessItem),
    ProjectRow(ProjectMode),
    CastRow,
    PowerMode(Mode),
    PowerPlan(u128),
    /// The icon of a program in the background, by its key; `true`: the right
    /// button.
    Tray(String, bool),
    /// Whether that icon stays on the dock.
    KeepIcon(String),
}

impl CtlAction {
    /// A box to type in.
    pub fn is_box(&self) -> bool {
        *self == CtlAction::WifiPassword
    }
}

/// Slider updates go out at most this often while dragging (~30 Hz).
const SEND_EVERY_MS: u64 = 33;
/// A notch of the wheel over a slider.
const WHEEL_STEP: f32 = 0.04;
const GAP: f32 = 8.0;
/// Between the two halves of the tab.
const HALVES: f32 = 12.0;
/// The large tiles: how wide, and how high at least and at most.
const WIDE_SHARE: f32 = 0.35;
const WIDE_W: (f32, f32) = (164.0, 220.0);
const WIDE_LEAST_H: f32 = 52.0;
const SLIDER_H: (f32, f32) = (32.0, 38.0);
/// The small ones: the narrowest and the lowest that can be read.
const SMALL_LEAST: (f32, f32) = (68.0, 52.0);
const DOTS_W: f32 = 14.0;
const FOOT_H: f32 = 26.0;
/// Below this much room for sliders and tiles, the sliders stand side by side.
const STACKED_FROM: f32 = 140.0;
const GLYPH_MUTE: char = '\u{E74F}';
const GLYPH_VOLUME: [char; 4] = ['\u{E992}', '\u{E993}', '\u{E994}', '\u{E995}'];
const GLYPH_SUN: char = '\u{E706}';
const GLYPH_MIXER: char = '\u{E9E9}';
const GLYPH_GEAR: char = '\u{E713}';
const GLYPH_BATTERY_FULL: char = '\u{E83F}';
const GLYPH_BATTERY_0: u32 = 0xE850;
const GLYPH_CHARGING_0: u32 = 0xE85A;
const GLYPH_CHARGING_9: char = '\u{E83E}';
const GLYPH_CHARGING_FULL: char = '\u{EA93}';
/// A charging battery is green, as on a phone; darker on a light theme,
/// where the bright one would be faint.

/// Whether a slider value goes out now: always on release, otherwise at
/// most every `SEND_EVERY_MS`.
pub fn should_send(last: Option<u64>, now: u64, done: bool) -> bool {
    done || last.is_none_or(|t| now.saturating_sub(t) >= SEND_EVERY_MS)
}

/// A fresh state from the service, keeping the value under the pointer so a
/// slider being dragged doesn't jump back.
pub fn merged(mut incoming: ControlsState, dragging: Option<(Slider, f32)>) -> ControlsState {
    match dragging {
        Some((Slider::Volume, v)) => incoming.volume = incoming.volume.map(|(_, m)| (v, m)),
        Some((Slider::Brightness, v)) => incoming.brightness = incoming.brightness.map(|_| v),
        Some((Slider::App(i), v)) => {
            if let Some(a) = incoming.apps.get_mut(i) {
                a.level = v;
            }
        }
        None => {}
    }
    incoming
}


pub(super) fn percent(v: f32) -> String {
    format!("{}%", (v.clamp(0.0, 1.0) * 100.0).round() as i32)
}

pub(crate) fn volume_glyph(level: f32, muted: bool) -> char {
    if muted || level <= 0.0 {
        return GLYPH_MUTE;
    }
    GLYPH_VOLUME[((level * 3.0).ceil() as usize).min(3)]
}

pub(crate) fn battery_glyph(pct: u8, charging: bool) -> char {
    let tenth = ((f32::from(pct) / 10.0).round() as u32).min(10);
    let pick = |base: u32| char::from_u32(base + tenth).unwrap_or(GLYPH_BATTERY_FULL);
    match (charging, tenth) {
        (false, 10) => GLYPH_BATTERY_FULL,
        (false, _) => pick(GLYPH_BATTERY_0),
        (true, 10) => GLYPH_CHARGING_FULL,
        (true, 9) => GLYPH_CHARGING_9,
        (true, _) => pick(GLYPH_CHARGING_0),
    }
}

/// The battery icon's colour: green while it charges, else the text's.
pub(crate) fn battery_color(charging: bool, theme: &Theme) -> Rgba {
    if charging { theme.good() } else { theme.text }
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// The theme for dark or light colours. Where Windows has the same, it is the
/// one that goes on following Windows.
fn theme_for(dark: bool, windows_light: bool) -> &'static str {
    match (dark, windows_light) {
        (true, false) | (false, true) => AUTO_THEME,
        (true, true) => "glass",
        (false, false) => "light",
    }
}

/// How the tab is shared out.
#[derive(Clone, Debug, PartialEq)]
struct TabLayout {
    wide: Vec<RectF>,
    volume: RectF,
    brightness: RectF,
    /// The small tiles, `rows` of `cols` at a time, and the dots beside them.
    tiles: RectF,
    cols: usize,
    rows: usize,
    foot: RectF,
}

impl TabLayout {
    /// `dims`: there is a slider for brightness.
    fn of(area: RectF, dims: bool) -> TabLayout {
        let mut a = Room(area);
        let mut left = Room(a.left((area.w * WIDE_SHARE).clamp(WIDE_W.0, WIDE_W.1).floor()));
        a.left(HALVES);
        // As many of the large ones as there is room for; what the others lead
        // to is reached from the right half too.
        let n = (((area.h + GAP) / (WIDE_LEAST_H + GAP)) as usize).clamp(1, tiles::WIDE.len());
        let gaps = GAP * (n - 1) as f32;
        let h = ((area.h - gaps) / n as f32).min(parts::WIDE_TILE_H);
        // What is left over goes between them, so that both halves end together.
        let gap = if n > 1 { ((area.h - h * n as f32) / (n - 1) as f32).min(GAP * 2.0) } else { 0.0 };
        let wide = (0..n)
            .map(|_| {
                let r = left.top(h);
                left.top(gap);
                r
            })
            .collect();
        let foot = a.bottom(FOOT_H);
        a.bottom(4.0);
        let stacked = dims && a.0.h >= STACKED_FROM;
        let side = |h: f32| h.clamp(SLIDER_H.0, SLIDER_H.1);
        let (volume, brightness) = if stacked {
            let h = side((a.0.h - parts::SMALL_TILE_H - 2.0 * GAP) / 2.0);
            let b = a.top(h);
            a.top(GAP);
            (a.top(h), b)
        } else {
            let row = a.top(side(a.0.h - SMALL_LEAST.1 - GAP));
            let both = columns(row, if dims { 2 } else { 1 }, GAP);
            (both[both.len() - 1], both[0])
        };
        a.top(GAP);
        let grid = RectF { w: (a.0.w - DOTS_W).max(0.0), ..a.0 };
        let cols = (((grid.w + GAP) / (SMALL_LEAST.0 + GAP)) as usize).clamp(3, 6);
        let rows = (((grid.h + GAP) / (parts::SMALL_TILE_H + GAP)) as usize).clamp(1, 3);
        TabLayout { wide, volume, brightness, tiles: a.0, cols, rows, foot }
    }

    /// The places of a page of small tiles.
    fn cells(&self) -> Vec<RectF> {
        let grid = RectF { w: (self.tiles.w - DOTS_W).max(0.0), ..self.tiles };
        let gaps = GAP * (self.rows - 1) as f32;
        let h = ((grid.h - gaps) / self.rows as f32).clamp(0.0, parts::SMALL_TILE_H);
        let mut a = Room(grid);
        let row = |_| {
            let r = a.top(h);
            a.top(GAP);
            columns(r, self.cols, GAP)
        };
        (0..self.rows).flat_map(row).collect()
    }
}

pub struct ControlsPanel {
    service: Option<Service>,
    pub(super) state: Option<ControlsState>,
    dragging: Option<(Slider, f32)>,
    last_send: Option<u64>,
    /// The page of small tiles, and where they are while the wheel glides
    /// between the pages (DIP).
    page: usize,
    page_scroll: Option<f32>,
    /// The page behind the tiles that shows in the tab, and the one above the
    /// dock.
    detail: Option<QuickPage>,
    pub(super) tall: Option<QuickPage>,
    /// How far that page is scrolled.
    pub(super) scroll: f32,
    /// Above the dock the apps' levels are in the place of the small tiles.
    pub(super) mixer: bool,
    /// A network or device being connected (cleared by the next state).
    pub(super) pending: Option<String>,
    /// The network whose password is typed, and the box for it.
    pub(super) ask: Option<WifiNet>,
    pub(super) password: Field,
    /// It was typed, and Windows hasn't said yet whether it is right.
    pub(super) sent: bool,
    /// Where the sliders were last drawn: drags tell only how far along one.
    pub(super) sliders: Vec<(Slider, RectF)>,
    /// Where the small tiles were, and the pointer.
    pub(super) tiles_at: RectF,
    pointer: (f32, f32),
    pub(super) tray: Tray,
    tx: Option<EventSender>,
    window: isize,
}

impl ControlsPanel {
    pub fn new() -> Self {
        ControlsPanel {
            service: None,
            state: None,
            dragging: None,
            last_send: None,
            page: 0,
            page_scroll: None,
            detail: None,
            tall: None,
            scroll: 0.0,
            mixer: false,
            pending: None,
            ask: None,
            password: Field::secret(field::MAX_TEXT),
            sent: false,
            sliders: Vec::new(),
            tiles_at: RectF::default(),
            pointer: (0.0, 0.0),
            tray: Tray::default(),
            tx: None,
            window: 0,
        }
    }

    pub(super) fn window(&self) -> HWND {
        HWND(self.window as *mut _)
    }

    /// A slider was drawn there.
    pub(super) fn has_slider(&mut self, which: Slider, r: RectF) {
        self.sliders.push((which, r));
    }

    fn slider_at(&self, which: Slider) -> Option<RectF> {
        self.sliders.iter().find(|(s, _)| *s == which).map(|(_, r)| *r)
    }

    /// Asks for the password of a network.
    fn ask_for(&mut self, n: WifiNet, ctx: &Ctx) {
        self.ask = Some(n);
        self.forget_password();
        self.password.focus(ctx.hwnd);
    }

    /// Nothing is asked any more, and nothing of it is left.
    pub(super) fn stop_asking(&mut self) {
        if self.ask.take().is_some() {
            self.forget_password();
            self.password.release();
        }
    }

    fn forget_password(&mut self) {
        // Wiped as it goes.
        drop(Secret::new(self.password.take()));
        self.password.shown = false;
        self.sent = false;
    }

    /// Joins the network with what was typed.
    fn join(&mut self) -> bool {
        let Some(n) = self.ask.clone().filter(|_| !self.password.text.is_empty() && !self.sent) else { return false };
        let password = Secret::new(self.password.take());
        self.password.shown = false;
        self.sent = true;
        self.act(ControlAction::WifiJoin(n, password));
        true
    }

    /// A new state: whether the network that was asked for is there now, or the
    /// password was wrong.
    fn follow_join(&mut self) {
        let (Some(n), Some(st)) = (&self.ask, &self.state) else { return };
        if st.networks.iter().any(|m| m.connected && m.ssid == n.ssid && m.secure == n.secure) {
            return self.stop_asking();
        }
        if st.not_joined.as_ref() == Some(&n.ssid) || st.error.is_some() {
            self.sent = false;
        }
    }

    pub(super) fn act(&self, a: ControlAction) {
        if let Some(s) = &self.service {
            s.act(a);
        }
    }

    /// The pointer drags a slider and is `part` along its width.
    fn slide(&mut self, s: Slider, part: f32, done: bool) -> bool {
        let f = match (self.slider_at(s), s) {
            (Some(r), Slider::App(_)) => parts::thin_slid(r, r.x + r.w * part),
            (Some(r), _) => parts::slid(r, r.x + r.w * part),
            (None, _) => part,
        };
        self.set(s, f, done)
    }

    /// Sets what a slider stands for, `done` for good.
    fn set(&mut self, s: Slider, f: f32, done: bool) -> bool {
        let Some(st) = &mut self.state else { return false };
        let action = match s {
            Slider::Volume => match st.volume {
                Some((_, muted)) => {
                    st.volume = Some((f, muted && f <= 0.0));
                    ControlAction::Volume(f)
                }
                None => return false,
            },
            Slider::Brightness if st.brightness.is_none() => return false,
            Slider::Brightness => {
                st.brightness = Some(f);
                ControlAction::Brightness(f)
            }
            Slider::App(i) => {
                let Some(a) = st.apps.get_mut(i) else { return false };
                (a.level, a.muted) = (f, a.muted && f <= 0.0);
                ControlAction::AppVolume(a.key.clone(), f)
            }
        };
        self.dragging = (!done).then_some((s, f));
        let now = tick_ms();
        if should_send(self.last_send, now, done) {
            self.act(action);
            self.last_send = if done { None } else { Some(now) };
        }
        true
    }

    fn pick_output(&mut self, i: usize) -> bool {
        let Some(st) = &mut self.state else { return true };
        let Some(id) = st.outputs.get(i).map(|o| o.id.clone()) else { return true };
        for (n, o) in st.outputs.iter_mut().enumerate() {
            o.default = n == i;
        }
        self.act(ControlAction::OutputDevice(id));
        true
    }

    /// A page behind the tiles of the tab opens.
    fn show(&mut self, page: QuickPage) -> bool {
        self.stop_asking();
        self.detail = Some(page);
        self.scroll = 0.0;
        self.pending = None;
        self.act(ControlAction::Detail(rows::reads(page)));
        true
    }

    fn close_detail(&mut self) -> bool {
        self.stop_asking();
        self.detail = None;
        self.pending = None;
        self.act(ControlAction::Detail(None));
        true
    }

    /// The page that can be seen.
    fn shown(&self) -> Option<QuickPage> {
        self.tall.or(self.detail)
    }

    /// The panel above the dock turns to another page. The dock says to where,
    /// and how large it is then.
    fn turn(&self, page: QuickPage, tx: &EventSender) {
        tx.send(AppEvent::DockPanel { what: DockShows::Tall(Tall::Quick(page)), bar: 0, from: RectI::default(), monitor: String::new() });
    }

    /// What a press on a tile does that isn't for the service.
    fn press(&mut self, id: TileId, ctx: &Ctx) -> bool {
        // Those that need the screen, or change the colours: this goes first.
        let leave = |e: AppEvent| {
            ctx.tx.send(AppEvent::CloseIsland);
            ctx.tx.send(e);
        };
        match id {
            TileId::Focus => {
                let ms = u64::from(ctx.cfg.widgets.focus_minutes) * 60_000;
                ctx.tx.send(if timer::in_focus() { AppEvent::StopTimer } else { AppEvent::StartTimer { ms, focus: true } });
            }
            TileId::Dark => {
                let to = theme_for(!ctx.cfg.active_theme().is_dark(), daylight::is_light());
                if let Err(e) = save_key("", "theme", &toml_string(to)) {
                    log::debug(&e.to_string());
                }
            }
            TileId::Screenshot => leave(AppEvent::Screenshot { whole: false }),
            TileId::Picker => leave(AppEvent::PickColour),
            id => {
                let Some(st) = &mut self.state else { return false };
                let Some(a) = flip(st, id) else { return false };
                self.act(a);
                return true;
            }
        }
        false
    }

    pub(super) fn toggle_app_mute(&mut self, i: usize) -> bool {
        let Some(st) = &mut self.state else { return false };
        let Some(app) = st.apps.get_mut(i) else { return false };
        app.muted = !app.muted;
        let a = ControlAction::AppMute(app.key.clone(), app.muted);
        self.act(a);
        true
    }

    /// A row click on an in-island page.
    fn row_action(&mut self, a: &CtlAction) -> bool {
        let Some(st) = &mut self.state else { return false };
        let out = match a {
            CtlAction::WifiRow(i) => st.networks.get(*i).map(|n| {
                self.pending = Some(n.ssid.clone());
                if n.connected { ControlAction::WifiDisconnect } else { ControlAction::WifiConnect(n.clone()) }
            }),
            CtlAction::BtRow(i) => st.bt_devices.get(*i).filter(|d| d.audio).map(|d| {
                self.pending = Some(d.address.clone());
                ControlAction::BtConnect(d.address.clone(), !d.connected)
            }),
            CtlAction::AccessRow(item) => {
                let a = &mut st.access;
                let slot = match item {
                    AccessItem::Magnifier => &mut a.magnifier,
                    AccessItem::ColorFilters => &mut a.color_filters,
                    AccessItem::Narrator => &mut a.narrator,
                    AccessItem::MonoAudio => &mut a.mono_audio,
                    AccessItem::LiveCaptions => &mut a.live_captions,
                    AccessItem::StickyKeys => &mut a.sticky_keys,
                    AccessItem::VoiceAccess => &mut a.voice_access,
                };
                slot.map(|on| {
                    *slot = Some(!on);
                    ControlAction::Access(*item, !on)
                })
            }
            CtlAction::ProjectRow(m) => {
                st.project = Some(*m);
                Some(ControlAction::Project(*m))
            }
            CtlAction::CastRow => Some(ControlAction::Keys(KEYS_CAST)),
            CtlAction::PowerMode(m) => {
                st.power = Some(*m);
                Some(ControlAction::PowerMode(*m))
            }
            CtlAction::PowerPlan(id) => {
                st.plans.iter_mut().for_each(|p| p.active = p.id == *id);
                Some(ControlAction::PowerPlan(*id))
            }
            _ => None,
        };
        match out {
            Some(c) => {
                self.act(c);
                true
            }
            None => false,
        }
    }

    /// The small tiles of the tab, page below page. The wheel glides between
    /// them; the page lit in the dots is the one that is nearest.
    fn draw_tiles(&mut self, p: &mut Painter, l: &TabLayout, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let dark = p.theme.is_dark();
        let all = tiles::present_first(tiles::IN_TAB.map(|id| tiles::tile(id, st, dark)).to_vec());
        let r = l.tiles;
        let cells = l.cells();
        let n = all.len().div_ceil(cells.len()).max(1);
        // A little more than the page is high: neighbours don't touch.
        let step = r.h + GAP;
        let pos = self.page_scroll.unwrap_or(self.page.min(n - 1) as f32 * step).clamp(0.0, (n - 1) as f32 * step);
        let page = ((pos / step).round() as usize).min(n - 1);
        self.page = page;
        let grid = RectF { w: r.w - DOTS_W, ..r };
        if n > 1 {
            crate::ui::scroll::report_paged(RectF { h: step, ..grid }, pos, n as f32 * step, step);
        }
        let first = hits.len();
        p.push_clip(grid);
        for (k, some) in all.chunks(cells.len()).enumerate() {
            let dy = k as f32 * step - pos;
            if dy.abs() >= step {
                continue;
            }
            for (t, cell) in some.iter().zip(&cells) {
                draw_tile(p, RectF { y: cell.y + dy, ..*cell }, t, CtlAction::Show, hits);
            }
        }
        p.pop_clip();
        clip_hits(hits, first, grid);
        if n < 2 {
            return;
        }
        let x = r.x + r.w - 6.0;
        let top = r.y + r.h / 2.0 - n as f32 * 6.0;
        for i in 0..n {
            let y = top + i as f32 * 12.0 + 6.0;
            let on = i == page;
            let ink = if on { p.theme.text } else { p.theme.faint() };
            p.circle(x, y, if on { 3.0 } else { 2.5 }, ink);
            let around = RectF { x: x - 6.0, y: y - 6.0, w: 12.0, h: 12.0 };
            p.call(around, &trf("Page {}", &[&(i + 1)]), None);
            hits.push(hit(around, CtlAction::Page(i)));
        }
    }

    /// The battery, which leads to the power page, or what went wrong.
    fn draw_foot(&self, p: &mut Painter, r: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let mut a = Room(r);
        let gear = a.right(r.h);
        parts::icon_button(p, gear, GLYPH_GEAR);
        p.call(gear, tr("Settings"), None);
        hits.push(hit(gear, CtlAction::Settings));
        a.right(6.0);
        let power = tiles::wide(TileId::Power, st);
        let (glyph, size, ink, words) = match st.battery {
            Some((pct, charging)) => {
                let left = st.battery_minutes.filter(|_| !charging).map_or(String::new(), |m| format!(" \u{00B7} {}", rows::time_left(m)));
                (battery_glyph(pct, charging), 15.0, battery_color(charging, p.theme), format!("{pct}%{left}"))
            }
            None => (power.glyph, 14.0, p.theme.text, power.sub),
        };
        let t = TextStyle { size: 12.0, weight: 600, color: p.theme.dim(), ..TextStyle::default() };
        let w = (p.text_width(&words, &t).ceil() + 38.0).min(a.0.w * 0.6);
        let chip = a.left(w);
        p.light_as(chip, chip.h / 2.0);
        let mut c = Room(chip);
        c.left(6.0);
        p.icon(glyph, c.left(18.0), size, ink);
        c.left(6.0);
        p.text(&words, c.0, &t);
        p.call(chip, &format!("{}: {words}", tr("Power")), None);
        hits.push(hit(chip, CtlAction::Show(QuickPage::Power)));
        if let Some(e) = &st.error {
            a.left(6.0);
            p.text(tr(e), a.0, &TextStyle { size: 11.5, color: p.theme.bad(), align: Align::Right, ..TextStyle::default() });
        }
    }

    fn draw_tab(&mut self, p: &mut Painter, area: RectF, st: &ControlsState, hits: &mut Vec<HitRegion>) {
        let l = TabLayout::of(area, st.brightness.is_some());
        for (id, r) in tiles::WIDE.into_iter().zip(&l.wide) {
            draw_wide(p, *r, &tiles::wide(id, st), CtlAction::Show, hits);
        }
        if let Some(level) = st.brightness {
            let mut row = Room(l.brightness);
            // With more than one screen a button names the one the slider
            // changes; a click goes on to the next.
            if let Some(s) = st.screen.filter(|_| st.screens > 1) {
                let name = screen_name(s);
                let w = parts::button_width(p, None, &name).min(row.0.w * 0.4);
                let b = row.right(w);
                row.right(6.0);
                parts::button(p, b, Kind::Normal, None, &name);
                hits.push(hit(b, CtlAction::SwitchScreen));
            }
            self.draw_slider(p, row.0, level, GLYPH_SUN, Slider::Brightness, hits);
        }
        let mut row = Room(l.volume);
        let more = row.right(row.0.h);
        row.right(4.0);
        let (level, muted) = st.volume.unwrap_or((0.0, true));
        self.draw_slider(p, row.0, if muted { 0.0 } else { level }, volume_glyph(level, muted), Slider::Volume, hits);
        parts::icon_button(p, more, GLYPH_MIXER);
        p.call(more, tr("Volume per app"), None);
        hits.push(hit(more, CtlAction::Show(QuickPage::Sound)));
        self.draw_tiles(p, &l, st, hits);
        self.draw_foot(p, l.foot, st, hits);
    }
}

/// Clamps scrolled hit regions vertically to `view` and drops any scrolled out
/// of sight, so rows never steal clicks from the header or footer outside it.
pub(super) fn clip_hits(hits: &mut Vec<HitRegion>, from: usize, view: RectF) {
    let tail: Vec<HitRegion> = hits.split_off(from);
    hits.extend(tail.into_iter().filter_map(|mut h| {
        let top = h.rect.y.max(view.y);
        let bot = (h.rect.y + h.rect.h).min(view.y + view.h);
        (bot - top >= 6.0).then(|| {
            h.rect.y = top;
            h.rect.h = bot - top;
            h
        })
    }));
}

/// "Built-in screen", "Screen 1", "Screen 2"...
fn screen_name(s: crate::controls::display::Screen) -> String {
    use crate::controls::display::Screen;
    match s {
        Screen::BuiltIn => tr("Built-in screen").into(),
        Screen::External(i) => trf("Screen {}", &[&(i + 1)]),
    }
}

impl Panel for ControlsPanel {
    fn id(&self) -> PanelId {
        PanelId::Controls
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        (self.tx, self.window) = (Some(ctx.tx.clone()), ctx.hwnd.0 as isize);
        self.tray.look(ctx);
        if self.service.is_none() {
            self.service = Some(Service::start(ctx.tx.clone()));
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.stop_asking();
        // Dropping the service ends its thread. What it said last shows at once
        // the next time, until it is read again.
        self.service = None;
        self.dragging = None;
        self.last_send = None;
        self.detail = None;
        self.tall = None;
        self.mixer = false;
        self.scroll = 0.0;
        self.pending = None;
        self.sliders.clear();
        // Their pictures are read again.
        self.tray = Tray::default();
        if let Some(st) = &mut self.state {
            st.error = None;
        }
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let Some(st) = self.state.clone() else {
            let t = TextStyle { size: 13.0, color: p.theme.dim(), align: Align::Center, ..TextStyle::default() };
            return p.text(tr("Loading controls…"), area, &t);
        };
        self.sliders.clear();
        match self.detail {
            Some(page) => self.draw_page(p, area, page, &st, false, hits),
            None => self.draw_tab(p, area, &st, hits),
        }
    }

    fn tall_size(&self, what: Tall, room: (f32, f32)) -> Option<(f32, f32)> {
        let Tall::Quick(page) = what else { return None };
        Some(self.quick_size(page, room))
    }

    fn draw_tall(&mut self, p: &mut Painter, area: RectF, what: Tall, hits: &mut Vec<HitRegion>) {
        if let Tall::Quick(page) = what {
            self.draw_quick(p, area, page, hits);
        }
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Ctl(a) = a else { return false };
        match a {
            CtlAction::WifiPassword => {
                self.password.focus(ctx.hwnd);
                true
            }
            CtlAction::SeePassword => {
                self.password.shown = !self.password.shown;
                self.password.focus(ctx.hwnd);
                true
            }
            CtlAction::WifiJoin => self.join(),
            CtlAction::WifiRow(i) if self.state.as_ref().and_then(|st| st.networks.get(*i)).is_some_and(|n| n.asks && !n.connected) => {
                if let Some(n) = self.state.as_ref().and_then(|st| st.networks.get(*i)).cloned() {
                    self.ask_for(n, ctx);
                }
                true
            }
            CtlAction::Back if self.ask.is_some() => {
                self.stop_asking();
                true
            }
            CtlAction::Back => self.close_detail(),
            CtlAction::Slider(_) => false,
            CtlAction::Slide(s, f, done) => self.slide(*s, *f, *done),
            CtlAction::Sound => {
                let was = self.detail == Some(QuickPage::Sound);
                if !was {
                    self.show(QuickPage::Sound);
                }
                !was
            }
            CtlAction::Mixer => {
                (self.mixer, self.scroll) = (!self.mixer, 0.0);
                true
            }
            CtlAction::AppMute(i) => self.toggle_app_mute(*i),
            CtlAction::PickOutput(i) => self.pick_output(*i),
            CtlAction::SwitchScreen => {
                self.act(ControlAction::SwitchScreen);
                false
            }
            CtlAction::SpeakerMute => {
                let Some(v) = self.state.as_mut().and_then(|st| st.volume.as_mut()) else { return false };
                v.1 = !v.1;
                let a = ControlAction::SpeakerMute(v.1);
                self.act(a);
                true
            }
            CtlAction::Toggle(id) => self.press(*id, ctx),
            CtlAction::Show(page) => self.show(*page),
            CtlAction::Turn(page) => {
                self.turn(*page, ctx.tx);
                false
            }
            CtlAction::Rescan => {
                self.act(ControlAction::Rescan);
                false
            }
            CtlAction::MoreSettings => {
                if let Some((_, page)) = self.shown().and_then(rows::link) {
                    self.act(ControlAction::Open(page));
                }
                false
            }
            CtlAction::Help => {
                let help = self.shown().zip(self.state.as_ref()).and_then(|(page, st)| rows::help(page, st));
                if let Some((_, page)) = help {
                    self.act(ControlAction::Open(page));
                }
                false
            }
            CtlAction::WifiRow(_) | CtlAction::BtRow(_) | CtlAction::AccessRow(_) | CtlAction::ProjectRow(_) | CtlAction::CastRow | CtlAction::PowerMode(_) | CtlAction::PowerPlan(_) => {
                self.row_action(a)
            }
            CtlAction::Page(i) => {
                self.page = *i;
                self.page_scroll = None;
                true
            }
            CtlAction::Settings => {
                self.act(ControlAction::Open("ms-settings:"));
                false
            }
            CtlAction::NetworkSettings => {
                self.act(ControlAction::Open("ms-settings:network"));
                false
            }
            CtlAction::OurSettings => {
                ctx.tx.send(AppEvent::CloseIsland);
                ctx.tx.send(AppEvent::Run(TrayCommand::OpenSettings));
                false
            }
            CtlAction::Lock => {
                ctx.tx.send(AppEvent::CloseIsland);
                ctx.tx.send(AppEvent::Power(Power::Lock));
                false
            }
            CtlAction::PowerMenu => {
                super::quick::power_menu(ctx);
                false
            }
            CtlAction::Tray(key, right) => {
                crate::taskbar::press_tray(key, *right);
                false
            }
            CtlAction::KeepIcon(key) => {
                let Some((shown, hidden)) = self.tray.turned(key) else { return false };
                if let Err(e) = save_keys("taskbar", &[("tray_shown", &toml_array(&shown)), ("tray_hidden", &toml_array(&hidden))]) {
                    log::debug(&e.to_string());
                }
                true
            }
        }
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.pointer = (x, y);
    }

    fn value_of(&self, a: &Action) -> Option<f32> {
        let Action::Ctl(CtlAction::Slider(which)) = a else { return None };
        let st = self.state.as_ref()?;
        let value = match which {
            Slider::Volume => st.volume.map(|(level, _)| level),
            Slider::Brightness => st.brightness,
            Slider::App(i) => st.apps.get(*i).map(|a| a.level),
        }?;
        let r = self.slider_at(*which)?;
        Some(if matches!(which, Slider::App(_)) { parts::thin_along(r, value) } else { parts::along(r, value) })
    }

    fn field(&mut self) -> Option<&mut Field> {
        self.ask.is_some().then_some(&mut self.password)
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if self.ask.is_none() || !self.password.active() {
            return false;
        }
        match c {
            '\r' => return self.join(),
            '\u{1b}' if self.password.text.is_empty() => self.stop_asking(),
            _ if self.sent => return false,
            c => self.password.on_char(c, ctx.hwnd),
        }
        true
    }

    fn holds_open(&self) -> bool {
        self.ask.is_some() && self.password.has_keyboard()
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        // The mixer is the only list among the tiles.
        if self.detail.is_some() || self.tall.is_some() {
            self.scroll = offset;
        } else {
            self.page_scroll = Some(offset);
        }
    }

    /// Over a slider the wheel moves it, over small tiles it turns their pages,
    /// and anywhere else it scrolls the page.
    fn on_wheel(&mut self, delta: i32) -> bool {
        let notches = delta as f32 / 120.0;
        let (x, y) = self.pointer;
        let under = self.sliders.iter().find(|(s, r)| !matches!(s, Slider::App(_)) && r.contains(x, y)).map(|(s, _)| *s);
        let level = |s: Slider| {
            let st = self.state.as_ref()?;
            if s == Slider::Brightness { st.brightness } else { st.volume.map(|(v, _)| v) }
        };
        if let Some((s, v)) = under.and_then(|s| Some((s, level(s)?))) {
            return self.set(s, (v + notches * WHEEL_STEP).clamp(0.0, 1.0), true);
        }
        let main = matches!(self.tall, Some(QuickPage::Main | QuickPage::More)) && !self.mixer;
        if main {
            let to = if delta < 0 { QuickPage::More } else { QuickPage::Main };
            if self.tiles_at.contains(x, y) && self.tall != Some(to) && let Some(tx) = &self.tx {
                self.turn(to, tx);
            }
            return false;
        }
        if self.detail.is_some() || self.tall.is_some() {
            self.scroll = (self.scroll - notches * 48.0).max(0.0);
            return true;
        }
        // `draw` keeps it among those there are.
        let page = if delta < 0 { self.page + 1 } else { self.page.saturating_sub(1) };
        let changed = page != self.page;
        self.page = page;
        self.page_scroll = None;
        changed
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Controls(s) => {
                if self.service.as_ref().is_some_and(|v| v.is_old(s)) {
                    return false;
                }
                self.pending = None;
                self.state = Some(merged(s.clone(), self.dragging));
                self.follow_join();
                true
            }
            AppEvent::Volume { level, muted, .. } => {
                let Some(st) = &mut self.state else { return false };
                if !matches!(self.dragging, Some((Slider::Volume, _))) {
                    st.volume = Some((*level, *muted));
                }
                true
            }
            AppEvent::MicMuted(m) => {
                let Some(st) = &mut self.state else { return false };
                st.mic_muted = Some(*m);
                true
            }
            AppEvent::Brightness(b) => {
                let Some(st) = &mut self.state else { return false };
                if !matches!(self.dragging, Some((Slider::Brightness, _))) {
                    st.brightness = Some(f32::from(*b) / 100.0);
                }
                true
            }
            // Only while they show.
            AppEvent::TrayChanged => self.service.is_some() && self.tray.look(ctx) && self.tall.is_some(),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::audio::{AppVolume, Output};
    use crate::controls::display::Screen;
    use crate::controls::power::{self, Plan};
    use crate::ui::painter::shot;

    fn state() -> ControlsState {
        ControlsState {
            volume: Some((0.2, false)),
            mic_muted: Some(false),
            brightness: Some(0.5),
            wifi: Some(true),
            wifi_name: Some("Home".into()),
            bluetooth: Some(false),
            quiet: Some(false),
            ..ControlsState::default()
        }
    }

    fn with(st: ControlsState, detail: Option<QuickPage>) -> ControlsPanel {
        let mut c = ControlsPanel::new();
        (c.state, c.detail) = (Some(st), detail);
        c
    }

    /// What can be pressed in a tab this large.
    fn drawn(name: &str, c: &mut ControlsPanel, w: u32, h: u32) -> Vec<HitRegion> {
        let mut hits = Vec::new();
        shot::take(name, w, h, |p| c.draw(p, RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 }, &mut hits));
        for h2 in &hits {
            assert!(h2.rect.x >= -0.01 && h2.rect.x + h2.rect.w <= w as f32 + 0.01 && h2.rect.y + h2.rect.h <= h as f32 + 0.01, "{h2:?}");
        }
        hits
    }

    fn has(hits: &[HitRegion], a: CtlAction) -> bool {
        hits.iter().any(|h| h.action == Action::Ctl(a.clone()))
    }

    #[test]
    fn slider_values_go_out_at_most_every_33ms_but_always_on_release() {
        assert!(should_send(None, 1000, false));
        assert!(!should_send(Some(1000), 1020, false));
        assert!(should_send(Some(1000), 1033, false));
        assert!(should_send(Some(1000), 1001, true));
    }

    #[test]
    fn incoming_state_keeps_the_value_being_dragged() {
        let got = merged(state(), Some((Slider::Volume, 0.8)));
        assert_eq!(got.volume, Some((0.8, false)));
        assert_eq!(got.brightness, Some(0.5));
        let got = merged(state(), Some((Slider::Brightness, 0.1)));
        assert_eq!(got.brightness, Some(0.1));
        assert_eq!(merged(state(), None), state());
        let app = |level| AppVolume { key: "k".into(), name: "App".into(), level, ..Default::default() };
        let incoming = ControlsState { apps: vec![app(0.1)], ..state() };
        assert_eq!(merged(incoming, Some((Slider::App(0), 0.7))).apps[0].level, 0.7);
    }

    #[test]
    fn volume_icon_follows_level_and_mute() {
        assert_eq!(volume_glyph(0.5, true), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.0, false), GLYPH_MUTE);
        assert_eq!(volume_glyph(0.1, false), GLYPH_VOLUME[1]);
        assert_eq!(volume_glyph(1.0, false), GLYPH_VOLUME[3]);
    }

    #[test]
    fn battery_icon_tracks_level_and_charging() {
        assert_eq!(battery_glyph(100, false), GLYPH_BATTERY_FULL);
        assert_eq!(battery_glyph(83, true), char::from_u32(GLYPH_CHARGING_0 + 8).unwrap());
        assert_eq!(battery_glyph(4, false), char::from_u32(GLYPH_BATTERY_0).unwrap());
    }

    #[test]
    fn a_charging_battery_is_green_on_every_theme() {
        let cfg = crate::config::Config::default();
        for (name, theme) in &cfg.themes {
            assert_eq!(battery_color(false, theme), theme.text, "{name}");
            // The automatic one is one of the two.
            assert_eq!(battery_color(true, theme), theme.good(), "{name}");
        }
    }

    #[test]
    fn dark_and_light_are_windows_own_again_where_it_has_the_same() {
        assert_eq!((theme_for(true, true), theme_for(false, true)), ("glass", AUTO_THEME));
        assert_eq!((theme_for(true, false), theme_for(false, false)), (AUTO_THEME, "light"));
        let cfg = crate::config::Config::default();
        assert!(cfg.themes["glass"].is_dark() && !cfg.themes["light"].is_dark());
    }

    #[test]
    fn the_tab_is_shared_out_at_every_size_the_island_can_have() {
        for w in [504.0, 528.0, 640.0, 900.0] {
            for h in (138..=340).step_by(8) {
                for dims in [true, false] {
                    let area = RectF { x: 10.0, y: 20.0, w, h: h as f32 };
                    let l = TabLayout::of(area, dims);
                    let inside = |r: &RectF| r.x >= area.x - 0.01 && r.y >= area.y - 0.01 && r.x + r.w <= area.x + area.w + 0.01 && r.y + r.h <= area.y + area.h + 0.01;
                    let cells = l.cells();
                    assert!(l.wide.iter().chain(&cells).chain([&l.volume, &l.brightness, &l.foot]).all(inside), "{w}x{h}: {l:?}");
                    assert!(l.wide.len() >= 2 && l.wide.iter().all(|r| r.h >= WIDE_LEAST_H - 0.01 && r.w >= WIDE_W.0), "{w}x{h}");
                    assert!(cells.iter().all(|c| c.h >= 48.0 && c.w >= SMALL_LEAST.0 - 0.01), "{w}x{h}: {:?}", cells[0]);
                    assert!(l.volume.h >= SLIDER_H.0 && l.volume.w >= 140.0, "{w}x{h}: {:?}", l.volume);
                    // One above the other, never on top of each other.
                    assert!(cells[cells.len() - 1].y + cells[0].h <= l.foot.y + 0.01, "{w}x{h}");
                    assert!(l.volume.y + l.volume.h <= cells[0].y, "{w}x{h}");
                }
            }
        }
        // The usual island: three large tiles, four small ones beside each other.
        let l = TabLayout::of(RectF { x: 0.0, y: 0.0, w: 528.0, h: 198.0 }, true);
        assert_eq!((l.wide.len(), l.cols, l.rows), (3, 4, 1));
        assert!(l.volume.y > l.brightness.y, "one above the other");
    }

    #[test]
    fn every_tile_and_page_is_in_reach_in_the_tab() {
        let mut c = with(ControlsState { battery: Some((84, false)), airplane: Some(false), hotspot: Some(false), nearby: Some(true), night_light: Some(false), energy_saver: Some(false), ..state() }, None);
        let mut seen = Vec::new();
        for page in 0..3 {
            c.page = page;
            let hits = drawn(&format!("controls-page-{page}"), &mut c, 528, 198);
            assert_eq!(hits.iter().filter(|h| matches!(h.action, Action::Ctl(CtlAction::Page(_)))).count(), 3);
            seen.extend(hits);
        }
        for id in tiles::IN_TAB {
            let page = tiles::tile(id, &state(), true).page;
            assert!(has(&seen, page.map_or(CtlAction::Toggle(id), CtlAction::Show)), "{id:?}");
        }
        for page in [QuickPage::Wifi, QuickPage::Sound, QuickPage::Power] {
            assert!(has(&seen, CtlAction::Show(page)), "{page:?}");
        }
    }

    /// A desktop PC on a cable: no radios, battery, microphone or brightness.
    #[test]
    fn a_pc_without_any_of_it_shows_grey_tiles_that_do_nothing() {
        let mut c = with(ControlsState { volume: Some((0.4, false)), ..ControlsState::default() }, None);
        let hits: Vec<HitRegion> = (0..3)
            .flat_map(|page| {
                c.page = page;
                drawn("controls-bare", &mut c, 528, 202)
            })
            .collect();
        for id in [TileId::Wifi, TileId::Bluetooth, TileId::Airplane, TileId::Mic, TileId::EnergySaver] {
            assert!(!has(&hits, CtlAction::Toggle(id)), "{id:?}");
        }
        // Without an energy saver there still are the power plans.
        assert!(has(&hits, CtlAction::Show(QuickPage::Power)) && has(&hits, CtlAction::NetworkSettings));
        assert!(has(&hits, CtlAction::Toggle(TileId::Focus)));
        assert!(!has(&hits, CtlAction::Slider(Slider::Brightness)), "nothing that can't be moved");
    }

    #[test]
    fn a_low_island_draws_both_sliders_above_the_foot() {
        for h in [142u32, 162, 182, 202] {
            let st = ControlsState { volume: Some((0.0, true)), brightness: Some(1.0), battery: Some((100, true)), screen: Some(Screen::BuiltIn), screens: 2, ..state() };
            let hits = drawn(&format!("controls-low-{h}"), &mut with(st, None), 528, h);
            let sliders: Vec<RectF> = hits.iter().filter(|x| matches!(x.action, Action::Ctl(CtlAction::Slider(_)))).map(|x| x.rect).collect();
            assert_eq!(sliders.len(), 2, "{h}");
            assert!(sliders.iter().all(|s| s.y + s.h <= h as f32 - FOOT_H), "{h}: {sliders:?}");
        }
    }

    #[test]
    fn the_screens_button_shows_only_with_two_screens_and_switches_them() {
        let of = |screen, screens| ControlsState { screen: Some(screen), screens, ..state() };
        assert!(!has(&drawn("controls-one-screen", &mut with(of(Screen::BuiltIn, 1), None), 528, 202), CtlAction::SwitchScreen));
        assert!(has(&drawn("controls-two-screens", &mut with(of(Screen::External(0), 2), None), 528, 202), CtlAction::SwitchScreen));
        assert_eq!(screen_name(Screen::External(1)), "Screen 2");
    }

    #[test]
    fn the_hand_of_a_slider_stays_under_the_pointer() {
        let mut c = with(ControlsState { apps: vec![AppVolume { key: "k".into(), name: "App".into(), level: 0.25, ..Default::default() }], ..state() }, None);
        let hits = drawn("controls-sliders", &mut c, 528, 198);
        let volume = Action::Ctl(CtlAction::Slider(Slider::Volume));
        let r = hits.iter().find(|h| h.action == volume).unwrap().rect;
        // What the keyboard is told leads back to the same value.
        let along = c.value_of(&volume).unwrap();
        assert!((along - (r.h / 2.0 + (r.w - r.h) * 0.2) / r.w).abs() < 1e-4);
        assert!(c.slide(Slider::Volume, along, true) && (c.state.as_ref().unwrap().volume.unwrap().0 - 0.2).abs() < 1e-4);
        assert!(c.slide(Slider::Volume, 1.0, true) && c.state.as_ref().unwrap().volume == Some((1.0, false)));
        // One of the thin ones, on the page with all apps.
        c.detail = Some(QuickPage::Sound);
        drawn("controls-sound", &mut c, 528, 198);
        c.scroll = 500.0;
        drawn("controls-sound", &mut c, 528, 198);
        let app = Action::Ctl(CtlAction::Slider(Slider::App(0)));
        let along = c.value_of(&app).unwrap();
        assert!(c.slide(Slider::App(0), along, false) && (c.state.as_ref().unwrap().apps[0].level - 0.25).abs() < 1e-4);
        assert_eq!(c.dragging.map(|(s, _)| s), Some(Slider::App(0)));
    }

    #[test]
    fn the_wheel_moves_the_slider_under_the_pointer_and_nothing_beside_it() {
        let mut c = with(state(), None);
        let hits = drawn("controls-wheel", &mut c, 528, 198);
        let r = hits.iter().find(|h| h.action == Action::Ctl(CtlAction::Slider(Slider::Brightness))).unwrap().rect;
        c.on_hover(r.x + r.w / 2.0, r.y + 5.0);
        assert!(c.on_wheel(120) && c.on_wheel(120));
        let st = c.state.clone().unwrap();
        assert!((st.brightness.unwrap() - 0.58).abs() < 1e-4 && st.volume == Some((0.2, false)));
        c.on_hover(2.0, 2.0);
        c.on_wheel(-120);
        assert_eq!(c.state.unwrap().brightness, st.brightness, "it only turned the page");
    }

    #[test]
    fn outputs_and_apps_scroll_into_reach_in_the_low_tab() {
        let out = |i| Output { id: format!("id-{i}"), name: format!("Device {i}"), default: i == 6, ..Output::default() };
        let app = |i| AppVolume { key: format!("a{i}.exe"), name: format!("App {i}"), level: 0.6, ..Default::default() };
        let mut c = with(ControlsState { outputs: (0..7).map(out).collect(), apps: (0..2).map(app).collect(), ..state() }, Some(QuickPage::Sound));
        let hits = drawn("controls-outputs", &mut c, 528, 202);
        assert!((0..3).all(|i| has(&hits, CtlAction::PickOutput(i))) && !has(&hits, CtlAction::PickOutput(6)));
        assert!(c.smooth_wheel() && has(&hits, CtlAction::Back));
        c.set_scroll(9000.0);
        let hits = drawn("controls-outputs-end", &mut c, 528, 202);
        assert!(has(&hits, CtlAction::AppMute(1)) && has(&hits, CtlAction::Slider(Slider::App(1))));
        // Muting shows at once, and one that is gone by now does nothing.
        assert!(c.toggle_app_mute(0) && c.state.as_ref().unwrap().apps[0].muted);
        assert!(!c.toggle_app_mute(99));
    }

    fn on_power() -> ControlsState {
        let plan = |id, name: &str, active| Plan { id, name: name.into(), active };
        ControlsState {
            energy_saver: Some(false),
            power: Some(Mode::Balanced),
            plans: vec![plan(1, "Balanced", true), plan(2, "High performance", false), plan(3, "Power saver", false)],
            battery: Some((84, false)),
            battery_minutes: Some(133),
            list_ready: true,
            ..state()
        }
    }

    #[test]
    fn the_power_page_has_the_modes_and_the_plans_one_of_each_marked() {
        let mut c = with(on_power(), Some(QuickPage::Power));
        for h in [138, 202, 300] {
            let hits = drawn("controls-power", &mut c, 528, h);
            assert!(power::MODES.into_iter().all(|m| has(&hits, CtlAction::PowerMode(m))) && has(&hits, CtlAction::Toggle(TileId::EnergySaver)), "{h}");
        }
        let marked = |c: &ControlsPanel| {
            let st = c.state.as_ref().unwrap();
            let plans = rows::detail_rows(QuickPage::Power, st, None).into_iter().filter(|r| r.selected).map(|r| r.title).collect::<Vec<_>>();
            (st.power, plans)
        };
        assert_eq!(marked(&c), (Some(Mode::Balanced), vec!["Balanced".into()]));
        assert!(c.row_action(&CtlAction::PowerMode(Mode::Performance)) && c.row_action(&CtlAction::PowerPlan(3)));
        assert_eq!(marked(&c), (Some(Mode::Performance), vec!["Power saver".into()]), "shown at once");
        // A plan without modes: only the plans.
        c.state = Some(ControlsState { power: None, ..on_power() });
        let hits = drawn("controls-plans", &mut c, 528, 202);
        assert!(!hits.iter().any(|h| matches!(h.action, Action::Ctl(CtlAction::PowerMode(_)))));
        assert_eq!(hits.iter().filter(|h| matches!(h.action, Action::Ctl(CtlAction::PowerPlan(_)))).count(), 3);
    }

    fn cafe() -> WifiNet {
        WifiNet { ssid: "Cafe".into(), bars: 3, secure: true, connected: false, asks: true }
    }

    #[test]
    fn a_password_is_typed_in_the_island_and_gone_from_it_when_sent() {
        let near = ControlsState { networks: vec![cafe()], list_ready: true, ..state() };
        let mut c = with(near.clone(), Some(QuickPage::Wifi));
        c.ask = Some(cafe());
        assert!(c.field().is_some() && !c.join(), "nothing typed yet");
        for h in [138, 202] {
            let hits = drawn("controls-password", &mut c, 528, h);
            assert!([CtlAction::WifiPassword, CtlAction::SeePassword, CtlAction::WifiJoin, CtlAction::Back].into_iter().all(|a| has(&hits, a)), "{h}");
            assert!(!has(&hits, CtlAction::WifiRow(0)), "the list waits");
        }
        c.password.text = "hunter22".into();
        c.password.shown = true;
        assert!(c.join() && c.sent);
        assert!(c.password.text.is_empty() && !c.password.shown);
        assert!(!c.join(), "only once");
        // Wrong: it is asked for again.
        c.state = Some(ControlsState { not_joined: Some("Cafe".into()), ..near.clone() });
        c.follow_join();
        assert!(!c.sent && c.ask.is_some());
        // Right: back to the list.
        c.state = Some(ControlsState { networks: vec![WifiNet { connected: true, ..cafe() }], ..near });
        c.follow_join();
        assert!(c.ask.is_none() && c.field().is_none());
    }

    #[test]
    fn a_look_alike_that_is_joined_is_not_the_network_asked_for() {
        let open = WifiNet { secure: false, asks: false, connected: true, ..cafe() };
        let mut c = with(ControlsState { networks: vec![open, cafe()], ..state() }, None);
        c.ask = Some(cafe());
        c.follow_join();
        assert!(c.ask.is_some());
    }

    #[test]
    fn an_empty_page_offers_a_button_where_one_helps() {
        let off = ControlsState { list_ready: true, error: Some(super::super::wifi::LOCATION_OFF.into()), ..state() };
        for h in [138, 202] {
            assert!(has(&drawn("controls-wifi-location-off", &mut with(off.clone(), Some(QuickPage::Wifi)), 528, h), CtlAction::Help), "{h}");
        }
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything_in_the_tab() {
        use crate::access::{Role, names};
        let read = |c: &mut ControlsPanel| {
            let (mut hits, mut said) = (Vec::new(), None);
            shot::take("controls-read", 528, 202, |p| {
                p.keep_said();
                c.draw(p, RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 }, &mut hits);
                said = p.take_said();
            });
            let nodes = names::nodes(names::island(&hits, None, &|_| None), &said.unwrap(), |r| r);
            assert!(nodes.iter().all(|n| !n.name.trim().is_empty()), "{nodes:?}");
            nodes.into_iter().map(|n| (n.name, n.role)).collect::<Vec<_>>()
        };
        let has = |all: &[(String, Role)], name: &str, role| all.iter().any(|(n, r)| n == name && *r == role);
        let tiles = read(&mut with(on_power(), None));
        assert!(has(&tiles, "Wi-Fi: Home", Role::Switch(true)) && has(&tiles, "Bluetooth: Off", Role::Switch(false)) && has(&tiles, "More: Wi-Fi", Role::Button), "{tiles:?}");
        assert!(has(&tiles, "Volume", Role::Slider(0.2)) && has(&tiles, "Page 2", Role::Button) && has(&tiles, "Do not disturb", Role::Switch(false)));
        for page in [QuickPage::Wifi, QuickPage::Bluetooth, QuickPage::Sound, QuickPage::Cast] {
            let near = ControlsState { networks: vec![cafe()], list_ready: true, ..state() };
            assert!(has(&read(&mut with(near, Some(page))), "Back", Role::Button), "{page:?}");
        }
    }

    /// The tab and its pages, on glass: `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_controls() {
        shot::language();
        let full = super::super::quick::tests::full;
        for page in 0..3 {
            let mut c = with(full(), None);
            c.page = page;
            shot::tab_as(&format!("tab-controls-{page}"), PanelId::Controls, |p, area, hits| c.draw(p, area, hits));
        }
        let near = ControlsState { not_joined: Some("Upstairs".into()), project: Some(ProjectMode::Extend), ..full() };
        for (name, page) in [("wifi", QuickPage::Wifi), ("bluetooth", QuickPage::Bluetooth), ("sound", QuickPage::Sound), ("power", QuickPage::Power), ("access", QuickPage::Accessibility), ("project", QuickPage::Project), ("cast", QuickPage::Cast)] {
            let mut c = with(near.clone(), Some(page));
            shot::tab_as(&format!("tab-controls-{name}"), PanelId::Controls, |p, area, hits| c.draw(p, area, hits));
        }
        let mut c = with(near.clone(), Some(QuickPage::Wifi));
        c.ask = Some(cafe());
        c.password.text = "hunter22".into();
        shot::tab_as("tab-controls-ask", PanelId::Controls, |p, area, hits| c.draw(p, area, hits));
        let two = ControlsState { screen: Some(Screen::External(0)), screens: 2, battery: None, ..near };
        shot::tab_as("tab-controls-two-screens", PanelId::Controls, |p, area, hits| with(two.clone(), None).draw(p, area, hits));
    }
}
