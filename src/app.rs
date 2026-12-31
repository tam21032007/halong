//! App: owns config, devices, the island visual, panels and the tray; reacts
//! to window messages and `AppEvent`s on the UI thread.
//!
//! The closed island opens when the pointer rests on it, or only on a click; a
//! click always opens it. What it is about to show melts into what it showed
//! (`turn_to`), and each thing it says is as wide as it needs. The cursor poll
//! follows the pointer between monitors.

mod alerts;
mod closed;
mod desk;
mod edge;
mod home;
mod keys;
mod limits;
mod picked;
mod readers;
mod shot;
mod song;
mod widgets;

use std::io;
use std::path::Path;
use std::sync::mpsc::Receiver;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::Ime::{GCS_COMPSTR, GCS_RESULTSTR, IME_COMPOSITION_STRING, ISC_SHOWUICOMPOSITIONWINDOW, ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY, VK_APPS, VK_BACK, VK_LWIN};

use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, HWND_TOPMOST, KillTimer, PostMessageW, RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE,
    SPI_SETDESKWALLPAPER, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowPos, ShowWindow, WM_CAPTURECHANGED, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_SETTINGCHANGE, WM_LBUTTONDOWN,
    WM_LBUTTONUP,
    DefWindowProcW, WM_CHAR, WM_CLIPBOARDUPDATE, WM_GETOBJECT, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_REQUEST, WM_IME_SETCONTEXT, WM_KILLFOCUS, WM_IME_STARTCOMPOSITION, WM_CLOSE, WM_HOTKEY, WM_KEYDOWN, WM_MOUSEMOVE, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_MOUSEWHEEL, WM_MOUSEHWHEEL, WM_RBUTTONUP, WM_TIMER,
};
use windows::core::{Result, w};

use crate::i18n::{tr, trf};
use crate::config::{self, ClockDate, Config, ConfigHolder, Dodge};
use crate::events::{
    AppEvent, EventSender, WM_APP_ANIM_DONE, WM_APP_EVENT, WM_APP_FOREGROUND, WM_APP_FRAME, WM_APP_FRONT, WM_APP_GPU_LOST, WM_APP_PICKER, WM_APP_PREVIEW, WM_APP_QUIT, WM_APP_SHOW, WM_APP_TRAY,
};
use crate::ui::painter::mirror_x;
use crate::layout::{RectF, RectI, SizeClass, corner_radius, frame_rect, island_size_dip, open_room, open_size, placed};
use crate::log;
use crate::monitors::{self, MonitorInfo};

use crate::music::panel::MusicPanel;
use crate::notifications::{banner, windows_settings};
use crate::panels::{Ctx, Panel, PanelId, panel_order};
use crate::popups::sources::{self, AudioWatch, BluetoothWatch, WifiWatch};
use crate::popups::volume_keys::{self, VolumeKeys};
use crate::setup::identity::Outcome;
use crate::popups::{self as popup, PopupKind, PopupQueue};
use crate::preview::{Preview, Signal};
use crate::presence::{HoverDwell, Presence, ToggleDecision, catch_zone, closed_click_through, hover_zone, line_zone, opens_on_hover, presence, rest_size_for, should_pin_lyrics, toggle_action, unseen, with_line};
use crate::render::device::{NEXT_REST_MS, RESTS, RenderDevice};
use crate::render::island::IslandVisual;
use crate::search::panel::SearchAction;
use crate::taskbar::{self, clock};
use crate::tools::{self, News, capture, picker::{self, Picked, Picker}};
use crate::ui::hit::{Action, HitRegion, drag_action, drag_out, hit_test, is_typing_box};
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};
use crate::ui::tabs::{TAB_ROW_HEIGHT, TabWheel, draw_tabs, draw_update, step_tab, tab_dot_rect};
use crate::ui::touch::{self, Lift, TouchDrag};
use crate::update::{self, Finished, Status};
use crate::window::tray::{Tray, TrayCommand};
use crate::window::hotkeys::{Hotkeys, JOBS, Job, Refused};
use crate::window::{foreground, overlay};

use alerts::{popup_allowed, tab_on_open, takes_click, windows_says};
use closed::closed_lyric_delay;

const TIMER_COLLAPSE: usize = 1;
const TIMER_POLL: usize = 2;
const TIMER_POPUP: usize = 3;
/// Twice a second while the open panel shows something that moves (seek bar, lyrics).
const TIMER_TICK: usize = 4;
/// Waits after a clipboard change before reading it, so the copying app
/// can finish writing (reading at once makes its write fail).
const TIMER_CLIP: usize = 5;
const CLIP_SETTLE_MS: u32 = 150;
/// Windows' volume popup can come a little after ours.
const OSD_AWAY_MS: u64 = 2500;
/// The idle island's clock moves on.
const TIMER_IDLE: usize = 6;
/// Now and then, with "Change every day" on: is there a new wallpaper?
const TIMER_DAILY: usize = 7;
/// The file preview follows the selection.
const TIMER_PREVIEW: usize = 8;
/// The island closes before a screenshot asked for in it.
const TIMER_SHOT: usize = 9;
const SHOT_WAIT_MS: u32 = 450;
const GLYPH_UPDATE: char = '\u{E896}';
const GLYPH_BELL_OFF: char = '\u{E7ED}';
/// Windows have settled after another one came to the front.
const TIMER_SETTLE: usize = 11;
const SETTLE_MS: u32 = 400;
/// A browser can finish going fullscreen late: look again a few times after
/// each window event, then rest.
const TIMER_RECHECK: usize = 12;
const RECHECK_MS: u32 = 500;
const RECHECK_LOOKS: u32 = 6;
/// Asks again for keys another program had.
const TIMER_KEYS: usize = 10;
/// A second look at the work area: Windows can finish moving it a little later.
const TIMER_AREA: usize = 13;
/// Windows has changed its colours: a look at the accent once they have settled.
const TIMER_ACCENT: usize = 15;
/// The graphics device is gone: starts again once there is one (#189).
const TIMER_GPU: usize = 17;
const GPU_CHECK_MS: u32 = 2000;
/// The island has been closed for a while: spare memory goes back.
const TIMER_REST: usize = 16;
/// How long after it closes (and after the start).
const REST_MS: u32 = 15_000;
const ACCENT_WAIT_MS: u32 = 300;
/// One-shot timer for the next synced lyric line on the closed island.
const TIMER_LYRIC: usize = 18;
/// config.toml couldn't be read: another look soon, as Windows says nothing
/// when it can be.
const TIMER_CONFIG: usize = 20;
const CONFIG_AGAIN_MS: u32 = 2000;
/// The pointer moving over a scrolling tab wakes its bar this often at most (ms).
const BAR_WAKE_MS: u64 = 500;
const AREA_AGAIN_MS: u32 = 400;
/// Room between a bar along the top and the island below it (DIP): more
/// than a dock grows under the pointer.
const BAR_CLEAR_DIP: f32 = 6.0;
/// How far below such a bar the closed island catches the pointer (DIP).
const BAR_CATCH_DIP: f32 = 30.0;
/// How near the top edge the pointer makes a hidden island look again (DIP).
const HIDDEN_RECHECK_BAND_DIP: f32 = 40.0;
const DAILY_MS: u32 = 30 * 60_000;
/// Pointer travel (DIP) with the button down that turns a click into a drag.
const DRAG_START_DIP: f32 = 6.0;
const WM_INPUT: u32 = 0x00FF;
const WM_POWERBROADCAST: u32 = 0x0218;
/// Cursor poll while the island is visible: hover dwell and monitor follow.
const POLL_MS: u32 = 100;
/// From Win32_UI_Controls; defined here to avoid pulling in that whole feature.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// One wheel notch: a finger's swipe turns the tabs by this much.
const WHEEL_NOTCH: i32 = 120;

pub struct App {
    pub cfg: ConfigHolder,
    started: std::time::Instant,
    /// The graphics device is gone, and a new start waits for one.
    gpu_lost: bool,
    /// The text the settings came from. None when it couldn't be read at the
    /// start: whatever is read next counts as new.
    config_text: Option<String>,
    /// config.toml isn't text any more, and that was said.
    config_bad: bool,
    tx: EventSender,
    rx: Receiver<AppEvent>,
    dev: RenderDevice,
    /// The pages of the open island are drawn on surfaces apart, which go with them
    /// once it has been closed for a while.
    open_dev: Option<RenderDevice>,
    /// How often memory is still to be given back.
    rests_left: std::cell::Cell<u32>,
    visual: IslandVisual,
    /// The music's colour the island is tinted with, while it plays.
    tinted: Option<crate::config::Rgba>,
    /// Whether the island is solid now (see `solid_closed`).
    solid_now: bool,
    text: TextCache,
    monitor: MonitorInfo,
    monitor_count: usize,
    size: SizeClass,
    presence: Presence,
    dwell: HoverDwell,
    /// A window is being moved: the island is the thin line meanwhile, and
    /// leaves the upper edge to the places Windows offers there.
    aside: bool,
    /// Where the window currently is (physical px).
    window_rect: RectI,
    /// Where the island is heading (physical px).
    target_rect: RectI,
    /// How large it is then (DIP), and how large it wanted to be: whole pixels
    /// are not whole DIPs.
    dip: (f32, f32),
    wanted: (f32, f32),
    /// The popup that is drawn, to know one that only says another number.
    popup_drawn: Option<PopupKind>,
    /// An interrupted spring also posts a completion. Only the last one counts.
    shape_animations: usize,
    /// Where the island may sit: the screen less any bar along its top.
    area: RectI,
    /// The strip Windows keeps free for the island, when it does (#28).
    reserved: Option<RectI>,
    paused: bool,
    polling: bool,
    /// Whether it is on the screen, or over its edge.
    edge: edge::Edge,
    tracking_leave: bool,
    collapse_pending: bool,
    panels: Vec<Box<dyn Panel>>,
    active: usize,
    hits: Vec<HitRegion>,
    /// What the pointer is over in the open island, lit by the compositor.
    hover: crate::ui::hover::Hover,
    /// Where the wheel is taking the open tab's scroll, and the display's beat
    /// that moves it (only while it moves).
    glide: crate::ui::glide::Glide,
    frames: Option<crate::ui::glide::Frames>,
    last_frame: Option<std::time::Instant>,
    /// Where the glide was when the tab was last drawn.
    glide_drawn: f32,
    /// How the open tab scrolls, from its last drawing, and where its bar is.
    scroll: Option<crate::ui::scroll::ScrollInfo>,
    /// The bar being dragged: how far into the thumb it was taken.
    bar_drag: Option<f32>,
    bar_shown: Option<RectF>,
    /// When the bar last woke (ms): moving over the tab wakes it at most this often.
    bar_woke: u64,
    /// The seek bar being dragged (DIP rect), while the button is down.
    /// A slider or seek bar being dragged: its rect and its action.
    dragging: Option<(RectF, Action)>,
    /// Looks left before the re-check timer stops.
    recheck_looks: u32,
    /// A tab pressed in the top row: which, where, and whether it has moved.
    tab_drag: Option<(PanelId, f32, bool)>,
    /// Something that can be dragged out is pressed (DIP point): moving
    /// 6 DIP does this.
    press: Option<(f32, f32, Action)>,
    /// The wheel over the tabs (or sideways) going from tab to tab.
    tab_wheel: TabWheel,
    /// Another tab was opened: its dot slides there with the next redraw.
    slide_tab_dot: bool,
    /// A finger on the open island, from touch-down to lift.
    touch: Option<TouchDrag>,
    /// The active panel follows the pointer until the button is up.
    pressed_in: bool,
    /// The first half of a character that comes in two.
    half_char: Option<u16>,
    /// What a keyboard that composes (Vietnamese Telex, Chinese, Japanese) is
    /// still putting together, as typed into the field so far.
    ime_typed: String,
    /// Where the box that is typed in has its cursor, for Windows.
    text_cursor: crate::ui::ime::Cursor,
    popups: PopupQueue,
    /// Popups that wait until the island can show them.
    waiting: popup::Later,
    audio: Option<AudioWatch>,
    bluetooth: Option<BluetoothWatch>,
    /// Wi-Fi networks joined and left, while their popup is on (#74).
    wifi: Option<WifiWatch>,
    /// Holds the volume keys so only the notch shows the volume popup.
    volume_keys: Option<VolumeKeys>,
    /// Opened from elsewhere: give the pointer until this tick (ms) to arrive.
    held_until: Option<u64>,
    brightness: Option<windows::Win32::System::Power::HPOWERNOTIFY>,
    /// The first brightness broadcast after registering is the current value.
    brightness_primed: bool,
    caps_registered: bool,
    hotkeys: Hotkeys,
    refused: Refused,
    preview: Option<Preview>,
    picker: Option<Picker>,
    /// What each part of this module (`src/app/`) keeps for itself.
    alerts: alerts::State,
    closed: closed::State,
    keys: keys::State,

    shot: shot::State,
    /// What is open at the dock.
    desk: desk::State,
    /// The wallpaper section a new picture comes from every day.
    daily_from: Option<crate::wallpaper::sources::Section>,
    tray: Tray,
    taskbar_created: u32,
    /// Single-instance mutex; released early on Restart.
    mutex: HANDLE,
}

/// Corner radius (px), whether the top is flush with the screen edge, and
/// shoulder width (px) for a state.
/// Whether an event that changed the panels needs the island redrawn. The slim
/// line only shows the music colour, so it redraws just when that changes.
fn needs_redraw(size: SizeClass, changed: bool, before: Option<crate::config::Rgba>, after: Option<crate::config::Rgba>) -> bool {
    changed && (size != SizeClass::Slim || before != after)
}

fn shape_of(island: &crate::config::IslandCfg, size: SizeClass, h: f32, scale: f32) -> (f32, Option<crate::render::shoulder::Edge>, f32) {
    let hang = island.shape == crate::config::Shape::Hanging || size == SizeClass::Slim;
    let edge = hang.then_some(crate::render::shoulder::Edge::Top);
    (corner_radius(island, size, h, scale), edge, crate::layout::shoulder_dip(island, size) * scale)
}

/// Whether the island brings its window in front of other topmost windows
/// at `size`: open or with a popup, a top bar shown since (a dock sliding
/// out, Windows' taskbar) would cover it, but never over a game (#37).
fn comes_to_front(size: SizeClass, game_holds_screen: bool) -> bool {
    !game_holds_screen && (size == SizeClass::Expanded || size.is_popup())
}

fn make_panel(id: PanelId, tx: &EventSender) -> Box<dyn Panel> {
    match id {
        PanelId::Home => Box::new(crate::home::panel::HomePanel::default()),
        PanelId::Music => Box::new(MusicPanel::new(tx.clone())),
        PanelId::Ai => Box::new(crate::ai::panel::AiPanel::default()),
        PanelId::Calendar => Box::new(crate::calendar::panel::CalendarPanel::new(tx)),
        PanelId::Todo => Box::new(crate::todo::panel::TodoPanel::new()),
        PanelId::Notes => Box::new(crate::notes::panel::NotesPanel::new()),
        PanelId::Shelf => Box::new(crate::shelf::panel::ShelfPanel::new()),
        PanelId::ScreenTime => Box::new(crate::screentime::panel::TimePanel::new()),
        PanelId::Widgets => Box::new(crate::widgets::panel::WidgetsPanel::new()),
        PanelId::Wallpapers => Box::new(crate::wallpaper::panel::WallPanel::new()),
        PanelId::Search => Box::new(crate::search::panel::SearchPanel::new()),
        PanelId::Tools => Box::new(tools::panel::ToolsPanel::new()),
        PanelId::TaskMgr => Box::new(crate::taskmgr::panel::TaskPanel::new()),
        PanelId::Clipboard => Box::new(crate::clipboard::panel::ClipPanel::new()),
        PanelId::Notifications => Box::new(crate::notifications::panel::NotifPanel::new(tx)),
        PanelId::Controls => Box::new(crate::controls::panel::ControlsPanel::new()),
    }
}

fn panel_ids(cfg: &Config) -> Vec<PanelId> {
    // The dock's battery opens Windows' quick settings instead.
    let windows_quick = cfg.taskbar.enabled && cfg.taskbar.battery == crate::config::BatteryOpens::Windows;
    let order: Vec<PanelId> = panel_order(&cfg.panels).into_iter().filter(|id| !(windows_quick && *id == PanelId::Controls)).collect();
    if order.is_empty() { vec![PanelId::Music] } else { order }
}

/// Whether the tray icon shows: the setting, or the dock is off. With the
/// dock off there is no other menu, so the icon is the way to Settings,
/// Pause, Restart and Quit. A preview dock counts as on: its menu is there.
/// Without it, a right-click on the island (or the dock) has its menu.
fn tray_visible(cfg: &Config) -> bool {
    cfg.general.show_tray_icon
}

/// Builds panels in config order, reusing existing ones (they keep their
/// state and background services).
fn arrange_panels(ids: &[PanelId], mut old: Vec<Box<dyn Panel>>, tx: &EventSender) -> Vec<Box<dyn Panel>> {
    ids.iter()
        .map(|id| match old.iter().position(|p| p.id() == *id) {
            Some(i) => old.swap_remove(i),
            None => make_panel(*id, tx),
        })
        .collect()
}

/// The text of config.toml. Only a missing one is empty.
fn read_config_text(path: &Path) -> io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    }
}

fn unread(e: &io::Error) -> config::ConfigError {
    config::ConfigError { line: None, message: format!("can't be read: {e}") }
}

/// Takes over what was `read` of config.toml. True when it differs from the
/// text `known`; on an error the last good settings stay. One that isn't text
/// stays so until someone saves it anew: `bad` once it was said.
fn take_config(cfg: &mut ConfigHolder, known: &mut Option<String>, bad: &mut bool, read: io::Result<String>) -> std::result::Result<bool, config::ConfigError> {
    let text = match read {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::InvalidData && !std::mem::replace(bad, true) => return Err(unread(&e)),
        Err(_) => return Ok(false),
    };
    // After one that wasn't text, the same mistake is said again.
    let again = std::mem::take(bad);
    if !again && known.as_ref() == Some(&text) {
        return Ok(false);
    }
    let before = known.replace(text).filter(|_| !again).unwrap_or_default();
    cfg.reload(known.as_deref().unwrap_or_default(), &before).map(|()| true)
}

impl App {
    /// `config_text` is what `cfg` was read from.
    pub fn new(cfg: Config, config_text: Option<String>, tx: EventSender, rx: Receiver<AppEvent>, mutex: HANDLE) -> Result<Self> {
        let hwnd = tx.hwnd();
        let dev = RenderDevice::new()?;
        let mut visual = IslandVisual::new(&dev, hwnd)?;
        visual.content_from_island();
        crate::render::liquid::follow_pointer(cfg.general.light_follows());
        visual.set_theme(cfg.active_theme())?;
        monitors::set_size(cfg.general.size);
        crate::taskbar::clock::follow(&cfg.general);
        let monitor = choose_monitor(&cfg).unwrap_or(MonitorInfo {
            id: String::new(),
            rect: RectI { left: 0, top: 0, right: 1920, bottom: 1080 },
            scale: 1.0,
            primary: true,
        });
        let tray = Tray::add(hwnd, tray_visible(&cfg));
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        crate::calendar::feeds::set_notes(cfg.calendar.notes);
        crate::music::session::set_player(&cfg.music.player);
        crate::screentime::watch::set_keep(cfg.screentime.keep.days());
        let panels = arrange_panels(&panel_ids(&cfg), Vec::new(), &tx);
        config::watch::spawn(config::data_dir(), tx.clone());
        crate::render::lost::tell(hwnd);
        let mut app = App {
            started: std::time::Instant::now(),
            gpu_lost: false,
            cfg: ConfigHolder { current: cfg },
            config_bad: false,
            config_text,
            tx,
            rx,
            dev,
            open_dev: None,
            rests_left: Default::default(),
            visual,
            tinted: None,
            solid_now: false,
            text: TextCache::default(),
            monitor,
            monitor_count: monitors::enumerate().len(),
            size: SizeClass::Collapsed,
            presence: Presence::Normal,
            dwell: HoverDwell::default(),
            aside: false,
            window_rect: RectI::default(),
            target_rect: RectI::default(),
            dip: (0.0, 0.0),
            wanted: (0.0, 0.0),
            popup_drawn: None,
            shape_animations: 0,
            area: RectI::default(),
            reserved: None,
            paused: false,
            polling: false,
            edge: Default::default(),
            tracking_leave: false,
            collapse_pending: false,
            panels,
            active: 0,
            hits: Vec::new(),
            hover: Default::default(),
            glide: Default::default(),
            frames: None,
            last_frame: None,
            glide_drawn: 0.0,
            scroll: None,
            bar_drag: None,
            bar_shown: None,
            bar_woke: 0,
            dragging: None,
            recheck_looks: 0,
            tab_drag: None,
            press: None,
            tab_wheel: TabWheel::default(),
            slide_tab_dot: false,
            touch: None,
            pressed_in: false,
            half_char: None,
            ime_typed: String::new(),
            text_cursor: Default::default(),
            popups: PopupQueue::default(),
            waiting: popup::Later::default(),
            audio: None,
            bluetooth: None,
            wifi: None,
            volume_keys: None,
            held_until: None,
            brightness: None,
            brightness_primed: false,
            caps_registered: false,
            hotkeys: Hotkeys::default(),
            refused: Refused::default(),
            preview: None,
            picker: None,
            alerts: Default::default(),
            closed: Default::default(),
            keys: Default::default(),

            shot: Default::default(),
            desk: Default::default(),
            daily_from: None,
            tray,
            taskbar_created,
            mutex,
        };
        app.set_movement();
        crate::ui::painter::set_font(&app.dev.dwrite, &app.cfg.current.general.font);
        crate::ui::menu::ready(&app.dev);
        taskbar::sync(&app.cfg.current, &app.dev, &app.tx);
        app.sync_switcher();
        app.update_foreground_watch();
        app.presence = app.compute_presence();
        app.place(app.rest_size(), false)?;
        app.redraw();
        app.apply_visibility();
        app.come_after_dock();
        app.update_sources();
        popup::osd::watch();
        app.tell_tabs();
        crate::shelf::drop::accept(hwnd, app.tx.clone());
        if let Err(e) = crate::clipboard::watch::listen(hwnd) {
            log::debug(&format!("clipboard listener failed: {e}"));
        }
        app.apply_autostart();
        app.look_at_wallpaper(false);
        crate::home::hello::follow(&app.cfg.current.general.name);
        crate::home::hello::ask(app.tx.clone());
        crate::welcome::offer(&app.cfg.current, &app.dev, &app.tx);
        if app.config_text.is_none() {
            app.tx.send(AppEvent::ConfigChanged);
        }
        match update::finish() {
            Some(Finished::New) => app.note(GLYPH_UPDATE, tr("Updated"), &trf("This is Halong {}", &[&env!("CARGO_PKG_VERSION")])),
            Some(Finished::Not) => app.push_popup(PopupKind::Error(tr("The update couldn't be put in place. Nothing has changed.").into())),
            None => {}
        }
        Ok(app)
    }

    /// Starts/stops popup sources to match `popups.*` flags.
    fn update_sources(&mut self) {
        let p = self.cfg.current.popups.clone();
        let hwnd = self.hwnd();
        let t = &self.cfg.current.taskbar;
        if p.volume || p.mic || (t.enabled && t.mic) {
            if self.audio.is_none() {
                self.audio = AudioWatch::new(self.tx.clone())
                    .inspect_err(|e| log::debug(&format!("audio watch failed: {e}")))
                    .ok();
            }
        } else {
            self.audio = None;
        }
        self.update_caps_lock();
        if p.brightness && self.brightness.is_none() {
            self.brightness_primed = false;
            self.brightness = sources::register_brightness(hwnd);
        } else if !p.brightness {
            if let Some(h) = self.brightness.take() {
                sources::unregister_brightness(h);
            }
        }
        if p.bluetooth || p.bluetooth_gone {
            if self.bluetooth.is_none() {
                self.bluetooth = BluetoothWatch::new(self.tx.clone())
                    .inspect_err(|e| log::debug(&format!("bluetooth watch failed: {e}")))
                    .ok();
            }
        } else {
            self.bluetooth = None;
        }
        if p.wifi {
            if self.wifi.is_none() {
                self.wifi = WifiWatch::new(self.tx.clone()).inspect_err(|e| log::debug(&format!("wifi watch failed: {e}"))).ok();
            }
        } else {
            self.wifi = None;
        }
        // A copy for trying things takes no keys.
        let keys = !crate::trial::on();
        if p.volume && keys {
            if self.volume_keys.is_none() {
                self.volume_keys = VolumeKeys::start().inspect_err(|e| log::debug(e)).ok();
            }
        } else {
            self.volume_keys = None;
        }
        self.update_volume_keys();
        banner::sync(self.cfg.current.notifications.enabled && self.cfg.current.notifications.once, &self.tx);
        self.update_daily();
        self.rest_later();
        update::sync(self.cfg.current.general.updates, &self.tx);
        self.sync_keys();
        self.sync_alerts();
        self.sync_limits();
        self.sync_shots();
        self.sync_widgets();
        if !self.cfg.current.preview.enabled || !keys {
            self.preview = None;
        } else if self.preview.is_none() {
            self.preview = Some(Preview::start(self.tx.clone(), TIMER_PREVIEW));
        }
    }

    fn note(&mut self, glyph: char, title: &str, detail: &str) {
        self.push_popup(PopupKind::Note { glyph, title: title.into(), detail: detail.into() });
    }

    /// News for the Tools tab: what the island itself does about it.
    fn on_tool(&mut self, n: &News) {
        match n {
            News::DragIn => {
                self.select_tab(PanelId::Tools);
            }
            News::Files(_) => {
                if self.show_tab(PanelId::Tools) {
                    self.held_until = Some(Self::now_ms() + DOCK_HOLD_MS);
                }
            }
            News::Shot(Ok(s)) => self.on_shot(s),
            News::Seen(_) | News::Board(_) | News::BoardGone | News::Drawn { .. } => self.on_shot_news(n),
            News::Shot(Err(e)) => {
                log::debug(&format!("screenshot not kept: {e}"));
                self.note(tools::panel::GLYPH_TROUBLE, tr("No screenshot"), tr("It couldn't be saved"));
            }
            News::Shots(_) | News::Progress { .. } | News::Converted { .. } => {}
        }
    }

    /// Files dragged over the island: the shelf shows where to drop them.
    fn on_shelf(&mut self, n: &crate::shelf::News) {
        use crate::shelf::News;
        let (News::Over { x, y, .. } | News::Dropped { x, y, .. }) = n else { return };
        if !self.show_tab(PanelId::Shelf) {
            return;
        }
        if matches!(n, News::Dropped { .. }) {
            self.held_until = Some(Self::now_ms() + DOCK_HOLD_MS);
        }
        let s = self.monitor.scale;
        let (x, y) = ((x - self.target_rect.left) as f32 / s, (y - self.target_rect.top) as f32 / s);
        self.with_active(|p, _| p.on_hover(x, y));
    }

    /// Looks for the picture of the day now and then while that is on.
    fn update_daily(&mut self) {
        let from = self.cfg.current.wallpapers.section();
        if from == self.daily_from {
            return;
        }
        self.daily_from = from;
        unsafe {
            if from.is_some() {
                SetTimer(Some(self.hwnd()), TIMER_DAILY, DAILY_MS, None);
                self.tx.send(AppEvent::DailyWallpaper);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_DAILY);
            }
        }
    }

    /// The volume keys are ours exactly while the notch would show their
    /// popup; otherwise Windows handles them and shows its own.
    fn update_volume_keys(&self) {
        let shows = self.cfg.current.popups.volume
            && allows_island_action(self.paused, self.presence)
            && self.size != SizeClass::Expanded;
        volume_keys::set_taking(shows && self.volume_keys.is_some());
        // And whether a message is said on the island, not in Windows' corner:
        // not in a time of focus, when none is. While the island is open one
        // waits until it is closed (`let_wait`).
        let says = self.cfg.current.popups.notifications && !crate::widgets::timer::focusing();
        banner::set_taking(says && allows_island_action(self.paused, self.presence));
    }

    fn now_ms() -> u64 {
        unsafe { GetTickCount64() }
    }

    /// Queues a popup and shows it unless the island is open, hidden or paused.
    fn push_popup(&mut self, k: PopupKind) {
        if !self.before_popup(&k) || !popup_allowed(&k, windows_settings::popups_suppressed_now) {
            return;
        }
        if !allows_island_action(self.paused, self.presence) || self.size == SizeClass::Expanded {
            if k.can_wait() || k.is_words() && allows_island_action(self.paused, self.presence) {
                self.let_wait(vec![k]);
            } else if matches!(k, PopupKind::Shot { .. }) {
                // It is saved; only its picture here is of no use any more.
                tools::waiting::forget();
            }
            return;
        }
        if windows_says(&k) {
            return;
        }
        let dur = k.configured(&self.cfg.current.popups);
        if k.doubles_windows() {
            popup::osd::keep_away(dur.max(OSD_AWAY_MS));
        }
        self.say_popup(&k);
        self.popups.push(k, Self::now_ms(), dur);
        self.show_current_popup();
        self.shot_takes_off();
    }

    /// The island is open, or just opens: these are said once it is closed. One in
    /// the list that is open now can be read there.
    fn let_wait(&mut self, all: Vec<PopupKind>) {
        for k in all {
            if let Some(key) = k.message() {
                // So Windows needn't say it.
                banner::shown(key);
                if self.shows_tab(PanelId::Notifications) {
                    continue;
                }
            }
            self.waiting.push(k, Self::now_ms());
        }
    }

    /// The island can be seen again, closed: what has waited for that. A message
    /// that was read meanwhile, or is gone, is no news; it says what it says by now.
    fn show_waiting(&mut self) {
        for k in self.waiting.take(Self::now_ms()) {
            let tab = self.panels.iter().find(|p| p.id() == PanelId::Notifications);
            let Some(k) = (match (k.message(), tab) {
                (Some(key), Some(tab)) if tab.is_unread(key) => match tab.fate(&k) {
                    popup::Fate::Same => Some(k),
                    popup::Fate::Now(now) => Some(now),
                    popup::Fate::Gone => None,
                },
                (Some(_), _) => None,
                (None, _) => Some(k),
            }) else {
                continue;
            };
            self.push_popup(k);
        }
    }

    /// The popup to show at `now`, checking Do Not Disturb, and whether Windows
    /// has said it meanwhile, before a waiting notification starts showing (the
    /// Notifications tab keeps it).
    fn current_popup(&mut self, now: u64) -> Option<&PopupKind> {
        let before = self.popups.deadline();
        let mut quiet = None;
        self.popups.current_allowed(now, |k| {
            popup_allowed(k, || *quiet.get_or_insert_with(windows_settings::popups_suppressed_now)) && !windows_says(k)
        });
        if before.is_some() && self.popups.deadline() != before {
            unsafe {
                SetTimer(Some(self.hwnd()), TIMER_POPUP, 1, None);
            }
        }
        self.popups.showing()
    }

    /// Shows the current popup (growing into popup size if needed) or, when
    /// none is left, returns to the closed island (or opens it if hovered).
    fn show_current_popup(&mut self) {
        let now = Self::now_ms();
        let showing = self.current_popup(now).cloned();
        let Some(k) = showing else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
            }
            if self.size.is_popup() {
                if opens_on_hover(self.cfg.current.island.open_on) && !self.dwell.is_blocked() && self.cursor_inside() {
                    self.expand();
                } else {
                    self.close_popup();
                }
            }
            return;
        };
        if let Some(key) = k.message() {
            banner::shown(key);
        }
        if self.size == k.size() && self.popup_drawn.as_ref().is_some_and(|d| k.same_page(d)) {
            self.sync_closed_input();
            self.redraw();
        } else {
            self.turn_to(k.size(), true, false);
        }
        self.wait_for_popup(now);
    }

    /// Looks again when the popup that shows is over.
    fn wait_for_popup(&self, now: u64) {
        if let Some(deadline) = self.popups.deadline() {
            let wait = deadline.saturating_sub(now).max(1) as u32;
            unsafe {
                SetTimer(Some(self.hwnd()), TIMER_POPUP, wait, None);
            }
        }
    }

    /// Back to the closed island from a popup.
    fn close_popup(&mut self) {
        self.turn_to(self.rest_size(), true, false);
    }

    fn hwnd(&self) -> HWND {
        self.tx.hwnd()
    }

    /// Whether something (music, also paused) is going on.
    fn is_live(&self) -> bool {
        self.live().is_some()
    }

    /// Whether the closed island should be another one now: something started or
    /// ended, says more or less than before, or is to be seen or not.
    fn rest_changed(&self) -> bool {
        let closed = self.size != SizeClass::Expanded && !self.size.is_popup();
        let rest = self.rest_size();
        let seen = !unseen(rest, self.is_live(), self.cfg.current.island.idle);
        closed && !self.paused && self.presence != Presence::Hidden && self.edge != edge::Edge::Going && (self.size != rest || self.visual.is_seen() != seen || self.outgrown())
    }

    /// The closed island takes its new size.
    fn refresh_rest(&mut self) {
        if self.rest_changed() {
            self.turn_to(self.rest_size(), true, false);
        }
    }

    /// How large the island is at `size` for what it says now (DIP).
    fn island_size(&self, size: SizeClass) -> (f32, f32) {
        let island = &self.cfg.current.island;
        let shoulders = 2.0 * crate::layout::shoulder_dip(island, size);
        match size {
            SizeClass::Slim => island_size_dip(island, size),
            SizeClass::Idle | SizeClass::Collapsed | SizeClass::Music => self.closed_size(size),
            SizeClass::Level | SizeClass::Popup | SizeClass::Shot => {
                let Some(k) = self.popups.showing() else { return island_size_dip(island, size) };
                let on = |s: &str, size: f32, weight: u16| self.text.width(&self.dev.dwrite, s, size, weight);
                let (w, h) = popup::size(k, &on);
                ((w + shoulders).min(island.expanded_w.max(crate::layout::OPEN_WIDTH_MIN)), h)
            }
            SizeClass::Expanded => self.open_size_of(self.active),
        }
    }

    /// How much there is on this screen for the open island (DIP).
    fn open_room(&self) -> (f32, f32) {
        let island = &self.cfg.current.island;
        open_room(self.island_area(), monitors::work_area(self.monitor.rect), taskbar::lies_on(self.monitor.rect), self.monitor.scale, island)
    }

    /// How large the island is, open on the tab `i`.
    fn open_size_of(&self, i: usize) -> (f32, f32) {
        let wants = self.panels.get(i).and_then(|p| if p.id() == PanelId::Home { Some(self.home_wants()) } else { p.wants() });
        open_size(&self.cfg.current.island, wants, self.open_room())
    }

    /// The most any tab takes: the window has room for it.
    fn most_open(&self) -> (f32, f32) {
        let most = (0..self.panels.len()).map(|i| self.open_size_of(i)).fold((0.0, 0.0), |a: (f32, f32), b| (a.0.max(b.0), a.1.max(b.1)));
        // Home grows and shrinks with the day: the window has room for all of it.
        if self.panels.iter().any(|p| p.id() == PanelId::Home) { (most.0, most.1.max(self.open_room().1)) } else { most }
    }

    /// Whether what it says needs another size by now.
    fn outgrown(&self) -> bool {
        if self.paused || self.size.is_popup() && self.popups.showing().is_none() || self.wanted == (0.0, 0.0) {
            return false;
        }
        let (w, h) = self.island_size(self.size);
        (w - self.wanted.0).abs() >= 1.0 || (h - self.wanted.1).abs() >= 1.0
    }

    /// The island becomes `size`, and what it shows then comes in as the glass
    /// springs there, while what it showed goes out where it stands. `tabs`: the
    /// row of tabs stays as it is.
    fn turn_to(&mut self, size: SizeClass, animate: bool, tabs: bool) {
        self.turn_to_slide(size, animate, tabs, 0.0);
    }

    fn turn_to_slide(&mut self, size: SizeClass, animate: bool, tabs: bool, slide_px: f32) {
        if let Err(e) = self.place_below(size, animate, tabs, slide_px) {
            return log::debug(&format!("place failed: {e}"));
        }
        self.draw_now();
        self.update_bars();
    }

    /// Moves/resizes the island to `size` on the current monitor, with a new page
    /// to draw on: `draw_now` is to follow.
    ///
    /// The window stays where it is (`frame_rect`, room for every size) and
    /// the island springs to its new size and place inside it. The window
    /// moves only for another monitor or island settings.
    pub fn place(&mut self, size: SizeClass, animate: bool) -> Result<()> {
        self.place_below(size, animate, false, 0.0)
    }

    fn place_below(&mut self, size: SizeClass, animate: bool, tabs: bool, slide_px: f32) -> Result<()> {
        let wanted = self.island_size(size);
        let most = self.most_open();
        let island = &self.cfg.current.island;
        let scale = self.monitor.scale;
        let area = self.island_area();
        let target = placed(area, scale, island, size, wanted);
        let (radius, hang, shoulder) = shape_of(island, size, wanted.1, scale);
        let seen = !unseen(size, self.is_live(), island.idle);
        let tsize = Vector2 { x: target.width() as f32, y: target.height() as f32 };
        let frame = frame_rect(area, scale, island, most);
        let moved = self.window_rect != frame;
        if moved {
            self.move_window(frame)?;
        } else if comes_to_front(size, crate::monitors::game_holds_screen()) || self.presence == Presence::FullscreenClock {
            self.come_to_front();
        }
        let offset = Vector2 { x: (target.left - frame.left) as f32, y: (target.top - frame.top) as f32 };
        let animate = animate && !moved;
        let dev = if size == SizeClass::Expanded { &*self.open_dev.get_or_insert_with(|| self.dev.apart()) } else { &self.dev };
        if animate {
            // The tabs stand elsewhere on a wider island.
            let stay = tabs && self.size == SizeClass::Expanded && target.width() == self.target_rect.width();
            if stay {
                self.visual.turn_page_below(dev, (TAB_ROW_HEIGHT * scale).round(), tsize.x, tsize.y, slide_px)?;
            } else {
                self.visual.turn_page(dev, tsize.x, tsize.y)?;
            }
            // The title that passed by went with its page.
            self.forget_passing();
        } else {
            self.visual.resize_content(dev, tsize.x, tsize.y)?;
        }
        self.visual.set_shape(tsize, offset, radius, hang, shoulder, animate)?;
        if animate {
            self.shape_animations += 1;
        }
        self.visual.set_seen(seen, animate)?;
        self.wanted = wanted;
        self.dip = (tsize.x / scale, tsize.y / scale);
        let turned = std::mem::replace(&mut self.size, size) != size;
        crate::panels::set_open(crate::panels::Open::Island, (size == SizeClass::Expanded).then_some(self.monitor.id.as_str()));
        self.target_rect = target;
        self.area = area;
        if turned {
            self.give_way(false);
        }
        if size == SizeClass::Expanded || self.presence.blocks_island() {
            self.lift(false);
        }
        self.sync_closed_input();
        self.keep_room();
        self.update_volume_keys();
        self.update_caps_lock();
        Ok(())
    }

    /// The screen less any bar along its top (#18).
    fn island_area(&self) -> RectI {
        let screen = self.monitor.rect;
        let clear = (BAR_CLEAR_DIP * self.monitor.scale).round() as i32;
        crate::layout::island_space(screen, crate::monitors::work_area(screen), clear, self.cfg.current.island.reserve)
    }

    /// Has Windows keep the strip above the closed island free, or stop (#28).
    fn keep_room(&mut self) {
        let island = &self.cfg.current.island;
        let want = island.reserve.then(|| crate::layout::reserved_strip(self.monitor.rect, self.monitor.scale, island));
        self.reserved = taskbar::appbar::apply(self.hwnd(), taskbar::geometry::Side::Top, self.reserved, want);
        if want.is_some() && self.reserved.is_none() {
            log::debug("island: Windows wouldn't keep room for it");
        }
    }

    /// A bar came, went or moved: the island goes below it, or back up.
    fn follow_work_area(&mut self) {
        let frame = frame_rect(self.island_area(), self.monitor.scale, &self.cfg.current.island, self.most_open());
        if frame != self.window_rect {
            self.turn_to(self.size, false, false);
        }
    }

    /// In front of other topmost windows, where it is.
    fn come_to_front(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd(), Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    /// Another program can take the mark off that keeps the island over all
    /// windows: every one then covers it (#416). Showing the desktop doesn't,
    /// so this never raises it in the middle of that (#194).
    fn stay_on_top(&self) {
        if !taskbar::is_topmost(self.hwnd().0 as isize) {
            log::debug("the island had lost its place on top");
            self.come_to_front();
        }
    }

    fn move_window(&mut self, r: RectI) -> Result<()> {
        unsafe {
            SetWindowPos(self.hwnd(), Some(HWND_TOPMOST), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE)?;
        }
        self.window_rect = r;
        Ok(())
    }

    fn idle_hidden(&self) -> bool {
        !allows_island_action(self.paused, self.presence) || unseen(self.size, self.is_live(), self.cfg.current.island.idle)
    }

    /// Whether a click on the closed island or the popup does something.
    fn takes_clicks(&mut self) -> bool {
        if self.size.is_popup() {
            takes_click(self.current_popup(Self::now_ms()))
        } else {
            !closed_click_through(self.size, self.idle_hidden())
        }
    }

    /// The window has room for the largest tab. Only the island catches clicks:
    /// what is drawn is in a window of its own (`render/stage.rs`), so nothing is
    /// cut off while it springs there.
    fn sync_closed_input(&mut self) {
        let hwnd = self.hwnd();
        let through = self.size != SizeClass::Expanded && !self.takes_clicks();
        // Nearer to the pointer, it isn't cut off below.
        let lifted = self.visual.lifted() as i32;
        let region = (!through).then(|| island_region(self.target_rect, self.window_rect)).map(|r| RectI { bottom: r.bottom + lifted, ..r });
        overlay::set_click_through(hwnd, through);
        overlay::set_region(hwnd, region);
    }

    /// The glass has arrived where it was going.
    fn glass_arrived(&mut self) {
        self.shape_animations = self.shape_animations.saturating_sub(1);
        if self.shape_animations != 0 {
            return;
        }
        if let Err(e) = self.visual.arrived() {
            log::debug(&format!("shadow failed: {e}"));
        }
    }

    /// Draws again what the island shows, which springs to another size when that
    /// needs it.
    fn redraw(&mut self) {
        if self.outgrown() { self.turn_to(self.size, true, self.size == SizeClass::Expanded) } else { self.draw_now() }
    }

    /// Redraws the content surface for the current state.
    fn draw_now(&mut self) {
        let theme = self.cfg.current.active_theme().clone();
        let (cw, ch) = self.dip;
        // Draw inside the body: a hanging notch's shoulders take the outer columns.
        let sh = crate::layout::shoulder_dip(&self.cfg.current.island, self.size);
        let full = RectF { x: sh, y: 0.0, w: cw - 2.0 * sh, h: ch };
        let size = self.size;
        let active = self.active;
        let order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let popup_kind = self.current_popup(Self::now_ms()).cloned();
        let shown = self.closed_now(size);
        // Without a picture there is no colour of its own to take.
        self.follow_music_colour(shown.live.as_ref().filter(|l| l.playing && l.art.is_some()).map(|l| l.color));
        let mut ring = self.take_ring();
        let parts = self.home_parts(true);
        let reads = crate::access::wanted(self.hwnd());
        let panels = &mut self.panels;
        let mut hits = Vec::new();
        let mut shapes = Vec::new();
        let (mut cursor, mut chosen, mut switches) = (None, None, Vec::new());
        let mut focus = None;
        let mut passing = None;
        let mut said = None;
        let res = draw_on(self.visual.content_surface(), &self.dev.dwrite, &self.text, &theme, self.monitor.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(cw);
            }
            if reads {
                p.keep_said();
            }
            match size {
                SizeClass::Expanded => {
                    p.keep_shapes();
                    let area = draw_tabs(p, full, &order, order[active], &mut hits);
                    if matches!(update::status(), Status::Ready(_)) {
                        draw_update(p, full, order.len(), &mut hits);
                    }
                    p.keep_switches();
                    if order[active] == PanelId::Home {
                        crate::home::draw(p, area, panels, &parts, &mut hits);
                    } else {
                        panels[active].draw(p, area, &mut hits);
                    }
                    shapes = p.take_shapes();
                    (cursor, chosen, switches) = (p.take_caret(), p.take_ring(), p.take_switches());
                    focus = keys::Ring::settle(&mut ring, &hits, &shapes).map(|(r, q)| (p.mirrored().map_or(r, |all| mirror_x(r, all)), q));
                }
                SizeClass::Level | SizeClass::Popup | SizeClass::Shot => {
                    // A popup on its way out has nothing left to show.
                    if let Some(k) = &popup_kind {
                        popup::draw(p, full, k, &mut hits);
                    }
                }
                SizeClass::Slim | SizeClass::Idle | SizeClass::Collapsed | SizeClass::Music => {
                    passing = closed::draw(p, full, size, &shown, &mut hits);
                }
            }
            said = p.take_said();
        });
        if let Err(e) = res {
            log::debug(&format!("redraw failed: {e}"));
        }
        self.keep_ring(ring);
        self.popup_drawn = popup_kind.filter(|_| size.is_popup());
        self.pass_by(passing);
        let seen = crate::ui::scroll::take();
        self.hits = hits;
        self.show_marks(cursor, chosen, &switches, &theme);
        self.show_focus(focus, &theme);
        self.show_ends(seen);
        if let Some(said) = said {
            self.tell_readers(&said, cw, cursor.is_some());
        }
        let island = island_region(self.target_rect, self.window_rect);
        let cursor = cursor.map(|c| crate::ui::ime::in_window(c, self.monitor.scale, (island.left, island.top)));
        self.text_cursor.drawn(self.hwnd(), cursor);
        let slide = std::mem::take(&mut self.slide_tab_dot);
        let dot = (size == SizeClass::Expanded).then(|| tab_dot_rect(full, order.len(), active, crate::i18n::rtl().then_some(cw)));
        self.sync_tab_dot(dot, theme.text, slide);
        self.hover.set_shapes(shapes);
        // What is under a pointer that stands still may have changed.
        self.apply_hover(false);
        self.sync_scrollbar(seen, false);
        if let Some(i) = seen {
            self.glide.limit(i.max());
            if !self.glide.moving() {
                self.glide.jump(i.offset);
            }
        }
        self.update_tick();
    }

    /// The caret, the frame around what is chosen and the switches (DIP, as they
    /// show), which the compositor keeps on top of the drawing.
    fn show_marks(&mut self, caret: Option<RectF>, chosen: Option<(RectF, f32)>, switches: &[(RectF, bool)], t: &config::Theme) {
        let s = self.monitor.scale;
        let px = |r: RectF| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s };
        let switches: Vec<_> = switches.iter().map(|(r, on)| (px(*r), *on)).collect();
        let v = &mut self.visual;
        let shown = v.set_caret(caret.map(px), t.accent).and_then(|()| v.set_ring(chosen.map(|(r, q)| (px(r), q * s)), t.accent)).and_then(|()| v.set_switches(&switches, t));
        if let Err(e) = shown {
            log::debug(&format!("caret, ring or switches failed: {e}"));
        }
    }

    /// The ring around where the keyboard is, just outside of that. Not while the
    /// tab glides: it would trail behind.
    fn show_focus(&mut self, at: Option<(RectF, f32)>, t: &config::Theme) {
        let s = self.monitor.scale;
        let out = crate::ui::focus::LINE;
        let at = at.filter(|_| !self.glide.moving()).map(|(r, q)| {
            let r = r.inset(-out);
            (RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }, (q + out) * s)
        });
        if let Err(e) = self.visual.set_focus(at, t.text) {
            log::debug(&format!("the keyboard's ring failed: {e}"));
        }
    }

    /// A list fades out at an end that has more.
    fn show_ends(&mut self, seen: Option<crate::ui::scroll::ScrollInfo>) {
        let s = self.monitor.scale;
        let soft = self.size == SizeClass::Expanded && self.panels[self.handles()].soft_ends();
        let view = seen.filter(|i| soft && i.bar && !i.horizontal && i.max() > 0.0).map(|i| {
            let r = if crate::i18n::rtl() { mirror_x(i.view, self.dip.0) } else { i.view };
            (RectF { x: (r.x * s).round(), y: (r.y * s).round(), w: (r.w * s).round(), h: (r.h * s).round() }, i.offset * s, (i.max() - i.offset).max(0.0) * s)
        });
        if let Err(e) = self.visual.soft_ends(view) {
            log::debug(&format!("soft ends failed: {e}"));
        }
    }

    /// Moves the scrollbar to the tab's thumb. It shows when the tab has been
    /// scrolled (by anything), or the pointer is over the part that scrolls.
    fn sync_scrollbar(&mut self, now: Option<crate::ui::scroll::ScrollInfo>, hovered: bool) {
        let before = self.scroll;
        self.scroll = now;
        let thumb = now.and_then(|i| i.thumb());
        let moved = before.zip(now).is_some_and(|(a, b)| a.offset != b.offset || a.view != b.view);
        let near = now.zip(self.hover.pointer()).is_some_and(|(i, (x, y))| i.over(x, y));
        let wake = thumb.is_some() && (moved || hovered || near || self.bar_drag.is_some());
        if thumb == self.bar_shown && !wake {
            return;
        }
        if wake {
            self.bar_woke = Self::now_ms();
        }
        self.bar_shown = thumb;
        let s = self.monitor.scale;
        let width = self.dip.0;
        let px = thumb.map(|t| if crate::i18n::rtl() { mirror_x(t, width) } else { t }).map(|t| RectF { x: t.x * s, y: t.y * s, w: t.w * s, h: t.h * s });
        let col = self.cfg.current.active_theme().faint();
        if let Err(e) = self.visual.set_scrollbar(px, crate::ui::scroll::THICK / 2.0 * s, col, wake, crate::ui::hover::animations_on()) {
            log::debug(&format!("scrollbar failed: {e}"));
        }
    }

    /// The display's beat starts, if it isn't running: the glide moves on each frame.
    fn start_glide(&mut self) {
        if self.frames.is_none() {
            self.glide_drawn = self.glide.pos();
            self.last_frame = Some(std::time::Instant::now());
            self.frames = Some(crate::ui::glide::Frames::start(self.hwnd().0 as isize, WM_APP_FRAME));
        }
    }

    /// Nothing glides any more (or the tab changed): the beat ends.
    fn stop_glide(&mut self) {
        self.frames = None;
        self.last_frame = None;
    }

    /// One frame of the glide: the tab is scrolled to where it has got.
    fn glide_frame(&mut self) {
        let now = std::time::Instant::now();
        let dt = self.last_frame.map_or(0.016, |t| now.duration_since(t).as_secs_f32());
        self.last_frame = Some(now);
        if self.size != SizeClass::Expanded || !self.glide.moving() {
            self.glide = Default::default();
            return self.stop_glide();
        }
        let at = self.glide.step(dt);
        // Text sits at whole pixels: a move of less than half of one shows
        // nothing, so the tab isn't drawn again for it.
        if self.glide.moving() && (at - self.glide_drawn).abs() * self.monitor.scale < 0.5 {
            if let Some(f) = &self.frames {
                f.done();
            }
            return;
        }
        self.glide_drawn = at;
        let to = crate::ui::glide::on_pixel(at, self.monitor.scale);
        let i = self.handles();
        self.panels[i].set_scroll(to);
        self.redraw();
        match &self.frames {
            Some(f) if self.glide.moving() => f.done(),
            _ => self.stop_glide(),
        }
    }

    /// A press on the scrollbar's thumb starts dragging it.
    fn grab_bar(&mut self, lparam: LPARAM) -> bool {
        let (x, y) = self.dip_from_lparam(lparam);
        let Some(info) = self.scroll.filter(|i| i.grabs(x, y)) else { return false };
        self.bar_drag = Some(info.along(x, y) - info.thumb_start());
        self.press = None;
        self.touch = None;
        unsafe {
            SetCapture(self.hwnd());
        }
        true
    }

    /// The thumb follows the pointer, and so does the tab.
    fn drag_bar(&mut self, x: f32, y: f32) {
        let (Some(info), Some(into)) = (self.scroll, self.bar_drag) else { return };
        let to = crate::ui::glide::on_pixel(info.offset_for(info.along(x, y) - into), self.monitor.scale);
        let i = self.handles();
        self.panels[i].set_scroll(to);
        self.glide.jump(to);
        self.redraw();
    }

    /// Lights what the pointer is over (or puts the light out), from the hit
    /// regions of the last drawing. `moved`: the pointer did, not what is
    /// under it, so the light may go over to a neighbour.
    fn apply_hover(&mut self, moved: bool) {
        if self.size != SizeClass::Expanded {
            self.hover.set_pointer(None);
        }
        let (cw, ch) = self.dip;
        self.hover.set_area(RectF { x: 0.0, y: 0.0, w: cw, h: ch });
        if !self.hover.sync(&self.hits) {
            return;
        }
        let s = self.monitor.scale;
        let glow = self.cfg.current.active_theme().glow();
        let lit = self.hover.lit().map(|(r, radius)| {
            let r = if crate::i18n::rtl() { mirror_x(r, cw) } else { r };
            (RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }, radius * s)
        });
        let (r, radius) = lit.unzip();
        let glide = moved && self.hover.glides();
        if let Err(e) = self.visual.set_hover(r, radius.unwrap_or(0.0), glow, glide, crate::ui::hover::animations_on()) {
            log::debug(&format!("hover failed: {e}"));
        }
    }

    /// The open panel is redrawn as often as it asks for.
    fn update_tick(&self) {
        let want = if self.size == SizeClass::Expanded { self.open_tick() } else { None };
        unsafe {
            if let Some(ms) = want {
                SetTimer(Some(self.hwnd()), TIMER_TICK, ms, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_TICK);
            }
            // Nobody sees it behind a game: a timer there would draw it each second.
            if self.shows_clock() && !self.paused && self.presence != Presence::Hidden {
                SetTimer(Some(self.hwnd()), TIMER_IDLE, self.idle_wait(), None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_IDLE);
            }
            let live = (self.size == SizeClass::Music && allows_island_action(self.paused, self.presence))
                .then(|| self.live())
                .flatten();
            if let Some(ms) = closed_lyric_delay(self.size, self.paused, self.presence, live.as_ref()) {
                SetTimer(Some(self.hwnd()), TIMER_LYRIC, ms, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_LYRIC);
            }
        }
    }

    /// Whether the tab `id` is open, on the island or at the dock.
    fn shows_tab(&self, id: PanelId) -> bool {
        self.size == SizeClass::Expanded && self.panels.get(self.active).is_some_and(|p| p.id() == id) || self.desk_shows().is_some_and(|(_, all)| all.contains(&id))
    }

    /// Gives an event to every panel; redraws if any of them changed.
    fn route_to_panels(&mut self, e: &AppEvent) {
        let hwnd = self.tx.hwnd();
        let before = self.live().map(|l| l.color);
        let song = self.song();
        let mut changed = false;
        // Those with a page open at the dock have their window there.
        let (at_dock, mut there) = (self.desk_shows(), false);
        for p in self.panels.iter_mut().chain(self.desk.own()) {
            let own = at_dock.as_ref().filter(|(_, all)| all.contains(&p.id())).map(|(h, _)| *h);
            let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd: own.unwrap_or(hwnd), dev: &self.dev };
            let now = p.on_event(e, &mut ctx);
            there |= now && own.is_some();
            changed |= now;
        }
        if there {
            self.redraw_desk();
        }
        let after = self.live().map(|l| l.color);
        self.show_new_song(&song);
        // About to change size: drawn again once it has.
        if !self.rest_changed() {
            if needs_redraw(self.size, changed, before, after) && !self.turn_song(&song) {
                self.redraw();
            }
            self.update_bars();
        }
        self.refresh_rest();
        let list = matches!(e, AppEvent::Notifications(_));
        if list {
            self.revise_popups();
        }
        let popups: Vec<PopupKind> = self.panels.iter_mut().flat_map(|p| p.take_popups()).collect();
        for k in popups {
            self.push_popup(k);
        }
        if list {
            banner::check();
        }
    }

    fn open_from_closed(&mut self) {
        self.pick_first_tab();
        let ids: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let active = self.tab_of_code().unwrap_or(self.active);
        self.active = tab_on_open(self.current_popup(Self::now_ms()), &ids, active);
        self.expand();
    }

    fn expand(&mut self) {
        if !allows_island_action(self.paused, self.presence) || self.size == SizeClass::Expanded {
            return;
        }
        // One tab is open in one place.
        self.close_desk();
        // Those behind the one showing come once it is closed again.
        let behind = self.popups.clear();
        self.let_wait(behind);
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
        }
        // First: how large a tab is depends on what it has to show.
        self.tell_open(true);
        let mut pt = POINT::default();
        let inside = unsafe { GetCursorPos(&mut pt) }.is_ok() && self.hot_zone().contains(pt.x, pt.y);
        self.turn_to(SizeClass::Expanded, true, false);
        if inside {
            // Rows show their buttons only under it.
            let (x, y) = ((pt.x - self.target_rect.left) as f32 / self.monitor.scale, (pt.y - self.target_rect.top) as f32 / self.monitor.scale);
            self.point(Some((x, y)));
        }
        self.look_at_wallpaper(false);
    }

    fn collapse(&mut self) {
        self.collapse_pending = false;
        self.held_until = None;
        if self.size != SizeClass::Expanded {
            return;
        }
        self.end_tab_drag();
        self.dragging = None;
        self.bar_drag = None;
        self.glide = Default::default();
        self.stop_glide();
        self.press = None;
        self.pressed_in = false;
        self.touch = None;
        unsafe {
            // The toggle key can close the island in the middle of a drag.
            if GetCapture() == self.hwnd() {
                let _ = ReleaseCapture();
            }
            let _ = KillTimer(Some(self.hwnd()), TIMER_TICK);
        }
        self.tell_open(false);
        self.leave_keyboard();
        self.show_new_timer();
        self.turn_to(self.rest_size(), true, false);
        if self.cursor_inside() {
            self.dwell.block_until_leave();
        } else {
            self.dwell = HoverDwell::default();
        }
        self.rest_later();
    }

    fn rest_later(&self) {
        self.rests_left.set(RESTS);
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_REST, REST_MS, None);
        }
    }

    /// Runs `f` on the active panel with a context.
    fn with_active<R>(&mut self, f: impl FnOnce(&mut dyn Panel, &mut Ctx) -> R) -> R {
        let hwnd = self.tx.hwnd();
        let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
        f(self.panels[self.active].as_mut(), &mut ctx)
    }

    /// The island opens on Home, or where it was closed (`[island] opens_on`).
    fn pick_first_tab(&mut self) {
        if self.cfg.current.island.opens_on == config::FirstTab::Home
            && let Some(home) = self.panels.iter().position(|p| p.id() == PanelId::Home)
        {
            self.active = home;
        }
    }

    /// Wheel steps towards the next tab (`delta` > 0) or the one before.
    fn turn_tabs(&mut self, delta: i32) {
        let step = self.tab_wheel.turn(delta);
        let to = step_tab(self.active, self.panels.len(), step);
        if to != self.active {
            self.select_tab(self.panels[to].id());
        }
    }

    fn select_tab(&mut self, id: PanelId) {
        let Some(idx) = self.panels.iter().position(|p| p.id() == id) else { return };
        if idx == self.active {
            return;
        }
        let from = self.active;
        let open = self.size == SizeClass::Expanded;
        if open {
            self.tell_open(false);
        }
        self.glide = Default::default();
        self.stop_glide();
        // Before `on_open`: Search redraws from there.
        self.slide_tab_dot = !matches!(self.tab_drag, Some((_, _, true))) && crate::ui::hover::animations_on();
        self.active = idx;
        if open {
            self.tell_open(true);
        }
        // A tab that is being dragged only comes along.
        if self.size == SizeClass::Expanded && !matches!(self.tab_drag, Some((_, _, true))) {
            let slide = crate::render::page::tab_slide_px(from, idx, crate::i18n::rtl(), self.monitor.scale);
            self.turn_to_slide(SizeClass::Expanded, true, true, slide);
        } else {
            self.redraw();
        }
    }

    /// Puts the open tab's dot at `dot` (DIP), or hides it.
    fn sync_tab_dot(&self, dot: Option<RectF>, col: crate::config::Rgba, slide: bool) {
        let s = self.monitor.scale;
        let px = dot.map(|d| RectF { x: d.x * s, y: d.y * s, w: d.w * s, h: d.h * s });
        if let Err(e) = self.visual.set_tab_dot(px, 1.0 * s, 14.0 * s, col, slide) {
            log::debug(&format!("tab dot failed: {e}"));
        }
    }

    /// Moves the pressed tab to the place under the pointer.
    fn drag_tab(&mut self, x: f32) {
        let Some((id, start, moved)) = self.tab_drag else { return };
        // A shaky click is still a click.
        if !moved && (x - start).abs() < 6.0 {
            return;
        }
        self.tab_drag = Some((id, start, true));
        // The dragged tab is the open one, so the island comes back to it.
        if !moved {
            self.select_tab(id);
        }
        let under = self.hits.iter().find_map(|h| match h.action {
            Action::SelectTab(t) if x >= h.rect.x && x < h.rect.x + h.rect.w => Some(t),
            _ => None,
        });
        let at = |t| self.panels.iter().position(|p| p.id() == t);
        let (Some(from), Some(to)) = (at(id), under.and_then(at)) else { return };
        if from == to {
            return;
        }
        let active = self.panels[self.active].id();
        let panel = self.panels.remove(from);
        self.panels.insert(to, panel);
        self.active = self.panels.iter().position(|p| p.id() == active).unwrap_or(0);
        self.redraw();
    }

    /// Lets go of a tab and saves the new order; whether it had been dragged.
    fn end_tab_drag(&mut self) -> bool {
        let Some((_, _, moved)) = self.tab_drag.take() else { return false };
        if moved {
            let shown: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
            let list = crate::panels::reordered(&self.cfg.current.panels, &shown);
            let toml = crate::settings::edit::toml_array(&list);
            let version = config::PANELS_VERSION.to_string();
            match crate::settings::edit::save_keys("", &[("panels", &toml), ("panels_version", &version)]) {
                Ok(_) => {
                    self.cfg.current.panels = list;
                    crate::settings::window::reread();
                }
                Err(e) => log::debug(&e.to_string()),
            }
        }
        moved
    }

    /// A mouse message's point, from the island's top-left (pixels), as what
    /// is drawn counts it: from the right when mirrored.
    fn island_px(&self, lparam: LPARAM) -> (i32, i32) {
        let r = island_region(self.target_rect, self.window_rect);
        let x = (lparam.0 & 0xFFFF) as i16 as i32 - r.left;
        let x = if crate::i18n::rtl() { r.width() - x } else { x };
        (x, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 - r.top)
    }

    fn dip_from_lparam(&self, lparam: LPARAM) -> (f32, f32) {
        let (x, y) = self.island_px(lparam);
        (x as f32 / self.monitor.scale, y as f32 / self.monitor.scale)
    }

    fn drag_to(&mut self, x: f32, done: bool) {
        let Some((r, base)) = &self.dragging else { return };
        let f = ((x - r.x) / r.w).clamp(0.0, 1.0);
        let a = drag_action(base, f, done);
        self.panel_action(&a);
    }

    fn panel_action(&mut self, a: &Action) {
        // On a popup, which is no tab's.
        if let Action::Shot(s) = a {
            return self.shot_action(s.clone());
        }
        if self.act(a) {
            self.redraw();
        }
        self.glide_request();
    }

    /// A click or a key that scrolls (the month buttons, the clipboard's list)
    /// glides there.
    fn glide_request(&mut self) {
        use crate::ui::glide::Request;
        let i = self.handles();
        match self.panels[i].glide_request() {
            Some(Request::By(by)) => {
                let Some(info) = self.scroll else { return };
                if !self.glide.moving() {
                    self.glide.jump(info.offset);
                }
                self.glide.shift(by, info.max());
                self.start_glide();
            }
            Some(Request::To(to)) => {
                let Some(info) = self.scroll else { return };
                let to = to.clamp(0.0, info.max());
                if !crate::ui::hover::animations_on() {
                    self.glide.jump(to);
                    self.panels[i].set_scroll(to);
                    return self.redraw();
                }
                if !self.glide.moving() {
                    self.glide.jump(info.offset);
                }
                self.glide.aim(to);
                if self.glide.moving() {
                    self.start_glide();
                }
            }
            Some(Request::Stop) => self.glide = Default::default(),
            None => {}
        }
    }

    fn on_click(&mut self, x_px: i32, y_px: i32) {
        let s = self.monitor.scale;
        let (x, y) = (x_px as f32 / s, y_px as f32 / s);
        match hit_test(&self.hits, x, y).cloned() {
            Some(hit) => self.click_on(&hit),
            // On nothing beside the tabs: as a click opened it, one closes it.
            None if y < TAB_ROW_HEIGHT && self.size == SizeClass::Expanded => self.collapse(),
            None => {}
        }
    }

    /// A click on `hit`, with the mouse or a key.
    fn click_on(&mut self, hit: &HitRegion) {
        let redraw = match &hit.action {
            Action::SelectTab(id) => {
                self.select_tab(*id);
                // Clicked to search: type at once.
                *id == PanelId::Search && self.with_active(|p, ctx| p.on_action(&Action::Search(SearchAction::Focus), ctx))
            }
            Action::Update => {
                self.install_update();
                false
            }
            Action::Shot(s) => {
                self.shot_action(s.clone());
                false
            }
            Action::Limits(crate::ai::limits::LimitsAction::Settings) => {
                self.open_settings_on("AI");
                self.collapse();
                false
            }
            a => self.act(a),
        };
        if redraw {
            self.redraw();
        }
        self.glide_request();
    }

    pub fn on_event(&mut self, e: AppEvent) {
        taskbar::on_event(&e);
        self.desk_hears(&e);
        // The Quick Controls tab shows these too.
        if matches!(e, AppEvent::Volume { .. } | AppEvent::MicMuted(_) | AppEvent::Brightness(_)) {
            self.route_to_panels(&e);
        }
        match e {
            AppEvent::ConfigChanged => self.reload_config(),
            AppEvent::Named(name) => {
                if crate::home::hello::named(name) {
                    self.redraw();
                }
            }
            AppEvent::DockPanel { what, bar, from, monitor } => self.on_dock_panel(what, bar, from, &monitor),
            AppEvent::Picked { of, id } => self.on_picked(of, id),
            AppEvent::Landed => self.shot_landed(),
            AppEvent::TryConfig(cfg) => self.on_try_config(*cfg),
            AppEvent::WindowGone | AppEvent::MemoryGrown => self.rest_later(),
            AppEvent::WorkArea => {
                self.follow_work_area();
                unsafe {
                    SetTimer(Some(self.hwnd()), TIMER_AREA, AREA_AGAIN_MS, None);
                }
            }
            AppEvent::Run(cmd) => self.run_tray(cmd),
            AppEvent::OpenControls => self.open_controls(),
            AppEvent::CloseIsland => self.collapse(),
            AppEvent::Tool(n) => {
                self.on_tool(&n);
                self.route_to_panels(&AppEvent::Tool(n));
            }
            AppEvent::Shelf(n) => {
                self.on_shelf(&n);
                self.route_to_panels(&AppEvent::Shelf(n));
            }
            AppEvent::Screenshot { whole } => self.shoot_soon(whole),
            AppEvent::PickColour => self.pick_colour(),
            AppEvent::PasteInto { to } => self.paste_into(to),
            AppEvent::ClipOver => {
                self.show_tab(PanelId::Clipboard);
            }
            AppEvent::Key(ask) => self.on_ask(ask),
            AppEvent::OpenTab(id) => self.open_tab_or_windows(id),
            AppEvent::OpenLimits => self.open_limits(),
            AppEvent::BannerRead(turn) => banner::read(turn),
            AppEvent::LimitsChanged => self.on_limits(),
            AppEvent::LimitNews { name, window, back, left } => self.on_limit_news(limits::LimitNews { name, window, back, left }),
            AppEvent::AgentNews { title, detail, thread, waits } => self.on_agent_news(limits::AgentNews { title, detail, thread, waits }),
            AppEvent::InUse(now) => self.on_in_use(now),
            AppEvent::TimerEnded(_) | AppEvent::StartTimer { .. } | AppEvent::StopTimer => self.on_timer(&e),
            AppEvent::AppGone { name, error, .. } => self.on_app_gone(&name, error.as_deref()),
            AppEvent::Power(p) => taskbar::launcher::power::run(p, self.hwnd()),
            // 30 times a second: never for the tabs, which would draw again.
            AppEvent::Levels => self.on_levels(),
            AppEvent::Preview(n) => {
                if let Some(p) = &mut self.preview {
                    p.on_news(n, &self.dev, self.cfg.current.active_theme());
                }
            }
            AppEvent::WallpaperColours => self.on_wallpaper_colours(),
            AppEvent::WallpaperBehind => crate::render::wall::came(&self.dev),
            AppEvent::AppIcon { aumid, size, pixels } => {
                crate::ui::app_icons::add(&self.dev, aumid, size, &pixels);
                self.redraw();
            }
            AppEvent::Update(s) => self.on_update(s),
            AppEvent::Identity(ref how) => {
                self.on_identity(how);
                self.route_to_panels(&e);
            }

            AppEvent::SmoothRuns => self.note('\u{E7BA}', tr("Smooth is still running"), tr("The dock starts by itself once Smooth has ended")),
            AppEvent::SmoothChanged => {
                taskbar::sync(&self.cfg.current, &self.dev, &self.tx);
                self.sync_switcher();
                self.sync_asks();
                // What is read for the dock alone.
                self.sync_limits();
                self.sync_alerts();
                popup::osd::watch();
                crate::settings::window::refresh();
            }
            AppEvent::ConfigError(e) => {
                log::debug(&format!("config.toml: {e}"));
                self.push_popup(PopupKind::Error(e.to_string()));
            }
            AppEvent::AudioDeviceChanged => {
                if let Some(a) = &mut self.audio {
                    a.rebind();
                }
            }
            AppEvent::Volume { level, muted, popup: true } if self.cfg.current.popups.volume => {
                self.push_popup(PopupKind::Volume { level, muted });
            }
            AppEvent::MicMuted(m) if self.cfg.current.popups.mic => self.push_popup(PopupKind::Mic(m)),
            AppEvent::CapsLock(on) if self.cfg.current.popups.caps_lock => self.push_popup(PopupKind::Caps(on)),
            AppEvent::Brightness(b) if self.cfg.current.popups.brightness => {
                self.push_popup(PopupKind::Brightness(b));
            }
            AppEvent::BluetoothConnected { name, battery } if self.cfg.current.popups.bluetooth => {
                self.push_popup(PopupKind::Bluetooth { name, battery });
            }
            AppEvent::BluetoothDisconnected { name } if self.cfg.current.popups.bluetooth_gone => {
                self.push_popup(PopupKind::BluetoothGone { name });
            }
            AppEvent::WifiChanged { name, connected } if self.cfg.current.popups.wifi => {
                self.push_popup(PopupKind::Wifi { name, connected });
            }
            AppEvent::Agents(ref all) => {
                self.on_agents(all);
                self.route_to_panels(&e);
                self.refresh_rest();
            }
            AppEvent::Places { ref asked, ref names } => {
                crate::settings::window::on_places(asked, names);
                self.route_to_panels(&e);
            }
            AppEvent::Media(_)
            | AppEvent::Lyrics { .. }
            | AppEvent::Weather { .. }
            | AppEvent::ReminderDue
            | AppEvent::CalendarsChanged
            | AppEvent::EventSoon { .. }
            | AppEvent::Wallpaper(_)
            | AppEvent::DailyWallpaper
            | AppEvent::Search(_)
            | AppEvent::TaskSample(_)
            | AppEvent::ScreenTime(_)
            | AppEvent::ClipboardChanged
            | AppEvent::Notifications(_)
            | AppEvent::NotificationAccess(_)
            | AppEvent::NotificationTold { .. }
            | AppEvent::BannerCame(_)
            | AppEvent::Clipped(_)
            | AppEvent::ClipAdd { .. }
            | AppEvent::GitHub { .. }
            | AppEvent::Controls(_) => self.route_to_panels(&e),
            // Only the dock's (`taskbar::on_event`).
            AppEvent::Players | AppEvent::DockDisk { .. } | AppEvent::DockPicture(_) | AppEvent::DockIcons(_) | AppEvent::DockIcon { .. } | AppEvent::DockSide(_) | AppEvent::Opening { .. } => {}
            AppEvent::Volume { .. }
            | AppEvent::MicMuted(_)
            | AppEvent::CapsLock(_)
            | AppEvent::Brightness(_)
            | AppEvent::BluetoothConnected { .. }
            | AppEvent::BluetoothDisconnected { .. }
            | AppEvent::WifiChanged { .. } => {}
            AppEvent::TrayChanged => {
                crate::settings::window::tray_changed();
                // Some apps change theirs all the time.
                if self.shows_tab(PanelId::Controls) {
                    self.route_to_panels(&e);
                }
            }
            AppEvent::DockSearch(news) => taskbar::on_launcher_news(news),
            AppEvent::CloseDockSearch => taskbar::close_launcher(),
        }
    }

    /// Re-reads config.toml; on an error the last good config stays.
    fn reload_config(&mut self) {
        let read = read_config_text(&config::config_path());
        if read.as_ref().is_err_and(|e| e.kind() != io::ErrorKind::InvalidData) {
            unsafe {
                SetTimer(Some(self.hwnd()), TIMER_CONFIG, CONFIG_AGAIN_MS, None);
            }
        }
        match take_config(&mut self.cfg, &mut self.config_text, &mut self.config_bad, read) {
            Ok(false) => {}
            Ok(true) => {
                self.apply_config();
                self.apply_autostart();
                self.look_at_wallpaper(false);
            }
            Err(e) => self.on_event(AppEvent::ConfigError(e)),
        }
    }

    /// The same text again, for what it means now. False when it can't be used.
    fn reread_config(&mut self) -> bool {
        self.config_text.as_ref().is_some_and(|t| self.cfg.reload(t, t).is_ok())
    }

    /// The desktop's picture has other colours: the config means them now.
    fn on_wallpaper_colours(&mut self) {
        if self.reread_config() && config::accent::from_picture(&self.cfg.current) {
            self.apply_config();
            self.redraw();
        }
        crate::settings::window::reread();
    }

    /// Whether anything in the config is as Windows' colours are.
    fn follows_windows(&self) -> (bool, bool) {
        (self.cfg.current.general.windows_accent, self.cfg.current.theme == config::AUTO_THEME)
    }

    /// Windows' accent colour, or whether it is light, may have changed: the
    /// themes that follow it get the new one, with no restart.
    fn follow_windows_colours(&mut self) {
        let (accent, daylight) = self.follows_windows();
        let accent = accent && config::accent::set(config::accent::read());
        let daylight = daylight && config::daylight::set(Some(config::daylight::read()));
        if !accent && !daylight {
            return;
        }
        if self.reread_config() {
            self.apply_config();
            self.redraw();
        }
        crate::settings::window::reread();
    }

    /// Looks whether the island's colours still are the desktop's.
    fn look_at_wallpaper(&self, changed: bool) {
        if config::accent::from_picture(&self.cfg.current) {
            crate::wallpaper::colours::look(changed, self.tx.clone());
        }
        crate::wallpaper::behind::look(&self.cfg.current, changed, &self.tx);
    }

    fn apply_autostart(&self) {
        // A test's app is never the one Windows starts.
        if cfg!(test) {
            return;
        }
        if let Err(e) = crate::autostart::apply(self.cfg.current.general.start_with_windows) {
            log::debug(&format!("start with windows failed: {e}"));
        }
    }

    /// The island's theme, its tint leaning towards the music's colour
    /// while it plays (with that option on).
    fn island_theme(&self) -> crate::config::Theme {
        let theme = self.cfg.current.active_theme().clone();
        let theme = match self.tinted {
            Some(c) => crate::config::Theme { tint: crate::render::music_tint(theme.tint, c), ..theme },
            None => theme,
        };
        if self.solid_now { solid_of(theme) } else { theme }
    }

    fn set_island_theme(&mut self) {
        crate::render::liquid::follow_pointer(self.cfg.current.general.light_follows());
        if let Err(e) = self.visual.set_theme(&self.island_theme()) {
            log::debug(&format!("theme failed: {e}"));
        }
        self.theme_desk();
    }

    /// Tints the island with the playing music's colour, or stops.
    fn follow_music_colour(&mut self, live: Option<crate::config::Rgba>) {
        let want = music_colour(live, self.cfg.current.music.tint, self.size);
        let solid = solid_closed(self.cfg.current.island.solid, self.size);
        if want != self.tinted || solid != self.solid_now {
            self.tinted = want;
            self.solid_now = solid;
            self.set_island_theme();
        }
    }

    fn apply_config(&mut self) {
        // Settings may have switched it already; the words are drawn again below.
        if crate::i18n::apply(&self.cfg.current.general.language) {
            // Changed in the file: an open Settings window follows too.
            crate::settings::window::reread();
        }
        self.set_movement();
        crate::home::hello::follow(&self.cfg.current.general.name);
        monitors::set_size(self.cfg.current.general.size);
        crate::ui::painter::set_font(&self.dev.dwrite, &self.cfg.current.general.font);
        crate::taskbar::clock::follow(&self.cfg.current.general);
        self.set_island_theme();
        crate::calendar::feeds::set_notes(self.cfg.current.calendar.notes);
        crate::music::session::set_player(&self.cfg.current.music.player);
        crate::screentime::watch::set_keep(self.cfg.current.screentime.keep.days());
        self.tray.set_visible(tray_visible(&self.cfg.current));
        let cfg = &self.cfg.current;
        taskbar::sync(cfg, &self.dev, &self.tx);
        self.sync_switcher();
        let new_order = panel_ids(cfg);
        let old_order: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        if new_order != old_order {
            let active_id = old_order.get(self.active).copied();
            let old = std::mem::take(&mut self.panels);
            self.panels = arrange_panels(&new_order, old, &self.tx);
            self.active = active_id.and_then(|id| self.panels.iter().position(|p| p.id() == id)).unwrap_or(0);
        }
        self.update_foreground_watch();
        self.tell_tabs();
        let hwnd = self.tx.hwnd();
        for p in self.panels.iter_mut() {
            let mut ctx = Ctx { cfg: &self.cfg.current, tx: &self.tx, hwnd, dev: &self.dev };
            p.on_event(&AppEvent::ConfigChanged, &mut ctx);
        }
        self.presence = self.compute_presence();
        if self.size != SizeClass::Expanded && !self.size.is_popup() {
            self.size = self.rest_size();
        }
        self.refresh_monitor();
        self.apply_visibility();
        self.update_sources();
        self.redraw();
    }

    /// Our own Alt+Tab, but not beside Smooth's: two would answer.
    fn sync_switcher(&self) {
        use crate::setup::smooth;
        let mut cfg = self.cfg.current.clone();
        if cfg.general.alt_tab == config::Opens::Own && smooth::in_the_way() {
            smooth::watch(&self.tx);
            cfg.general.alt_tab = config::Opens::Windows;
        }
        crate::switcher::sync(&cfg, &self.dev);
        crate::switcher::touchpad::sync(&cfg);
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        taskbar::set_paused(paused);
        if paused {
            self.collapse();
        }
        self.apply_visibility();
        if !paused {
            // The time has gone on.
            self.redraw();
        }
        self.refresh_rest();
    }

    /// Shows/hides the window for pause and fullscreen, and runs the poll only
    /// while the island is visible.
    fn apply_visibility(&mut self) {
        let show = !self.paused && self.presence != Presence::Hidden;
        self.sync_closed_input();
        self.update_volume_keys();
        self.show_or_hide(show);
        let follow = self.cfg.current.general.follow.follows();
        self.set_polling(polls(show, self.paused, self.presence, follow, self.monitor_count));
        for p in self.panels.iter_mut() {
            p.on_visibility(show);
        }
        // Nobody listens to the music for bars that can't be seen.
        self.update_bars();
        self.update_tick();
        self.sync_asks();
    }

    fn set_polling(&mut self, on: bool) {
        if on == self.polling {
            return;
        }
        self.polling = on;
        unsafe {
            if on {
                SetTimer(Some(self.hwnd()), TIMER_POLL, POLL_MS, None);
            } else {
                let _ = KillTimer(Some(self.hwnd()), TIMER_POLL);
            }
        }
    }

    fn refresh_monitor(&mut self) {
        self.monitor_count = monitors::enumerate().len();
        if let Some(m) = choose_monitor(&self.cfg.current) {
            self.monitor = m;
        }
        self.turn_to(self.size, false, false);
    }

    /// Dragged files go to the tabs there are.
    fn tell_tabs(&self) {
        let has = |id| self.panels.iter().any(|p| p.id() == id);
        crate::shelf::drop::set_tabs(has(PanelId::Shelf), has(PanelId::Tools), has(PanelId::Clipboard) && self.cfg.current.clipboard.enabled);
    }

    /// Foreground hooks run only when something depends on them.
    fn update_foreground_watch(&self) {
        let i = &self.cfg.current.island;
        if i.hide_in_fullscreen || i.fullscreen_clock || i.dodge != Dodge::Off || taskbar::enabled() {
            foreground::start(self.hwnd());
        } else {
            foreground::stop();
        }
    }

    fn compute_presence(&self) -> Presence {
        let cfg = &self.cfg.current.island;
        let screen = self.monitor.rect;
        let (fullscreen, maximized) = foreground::screen_state(&foreground::app_windows(screen), screen);
        match presence(fullscreen, maximized, self.closed.song.is_new, cfg) {
            p if self.aside && !p.blocks_island() => Presence::Slim,
            p => p,
        }
    }

    fn on_foreground(&mut self) {
        let new = self.compute_presence();
        if new == self.presence {
            return;
        }
        let was_hidden = self.presence == Presence::Hidden;
        self.presence = new;
        if new == Presence::Hidden {
            self.collapse();
            self.dwell = HoverDwell::default();
        } else if new == Presence::FullscreenClock {
            self.collapse();
            // The messages among them are Windows' to say here.
            let must = self.popups.clear().into_iter().filter(PopupKind::can_wait).collect();
            self.let_wait(must);
            unsafe {
                let _ = KillTimer(Some(self.hwnd()), TIMER_POPUP);
            }
            self.turn_to(self.rest_size(), !was_hidden, false);
        } else if self.size != SizeClass::Expanded {
            // Coming back from hidden: jump, don't animate from a stale shape.
            self.turn_to(self.rest_size(), !was_hidden, false);
            if was_hidden && !foreground::game_in_front(&self.cfg.current.island.games) {
                self.come_to_front();
            }
        }
        self.apply_visibility();
    }

    /// Cursor poll: hover dwell opens the island; follows the cursor across
    /// monitors while closed; collapses if the cursor left without a leave event.
    fn on_poll(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let held = monitors::button_down();
        let aside = held && self.size != SizeClass::Expanded && monitors::window_is_moved();
        if aside != std::mem::replace(&mut self.aside, aside) {
            self.on_foreground();
        }
        if self.presence.blocks_island() {
            // Hidden or clock-only for a fullscreen app: only follow the cursor to a
            // screen without one, and at this screen's top edge look again whether
            // the fullscreen app is still there.
            self.follow_cursor();
            let band = (HIDDEN_RECHECK_BAND_DIP * self.monitor.scale).round() as i32;
            if self.presence.blocks_island()
                && self.monitor.rect.contains(pt.x, pt.y)
                && pt.y <= self.monitor.rect.top + band
            {
                foreground::refresh_hook();
                self.on_foreground();
            }
            if self.presence.blocks_island() {
                return;
            }
        }
        if self.dragging.is_some() || self.bar_drag.is_some() || self.tab_drag.is_some() || self.pressed_in || self.picker.is_some() {
            return;
        }
        let inside = self.hot_zone().contains(pt.x, pt.y);
        let now = unsafe { GetTickCount64() };
        let delay = self.cfg.current.island.hover_delay_ms;
        if self.size == SizeClass::Expanded {
            self.dwell.update(inside, now, delay);
            if inside {
                self.held_until = None;
            }
            if !inside && !self.collapse_pending && !self.stays_open() && !self.holds_open() {
                self.schedule_collapse();
            }
            return;
        }
        self.shot_follows(inside, now);
        self.lift(inside);
        // Something is being dragged, or pressed on: it isn't meant for the
        // island, nor is the pointer that is still there afterwards. (Files come
        // as a drop, `shelf::drop`.)
        if held {
            self.dwell.block_until_leave();
        }
        // The pointer on its way to click a popup doesn't open the island over it,
        // nor one that goes to a button on the closed island.
        let asks = self.popups.current(now).is_some_and(PopupKind::asks) || self.on_closed_button(pt.x, pt.y);
        if inside && self.size == SizeClass::Popup && self.popups.linger(now, popup::LINGER_MS) {
            self.wait_for_popup(now);
        }
        if !asks && opens_on_hover(self.cfg.current.island.open_on) && self.dwell.update(inside, now, delay) {
            self.open_from_closed();
            return;
        }
        if !self.waiting.is_empty() {
            self.show_waiting();
        }
        if !inside {
            self.follow_cursor();
        }
    }

    /// Moves the island to the cursor's monitor when it follows the cursor.
    fn follow_cursor(&mut self) {
        let follow = self.cfg.current.general.follow.follows();
        if follow && self.monitor_count > 1 {
            if let Some(m) = monitors::cursor_monitor() {
                if m.id != self.monitor.id {
                    self.go_to_pointer();
                }
            }
        }
    }

    fn schedule_collapse(&mut self) {
        self.collapse_pending = true;
        let delay = self.cfg.current.island.collapse_delay_ms;
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_COLLAPSE, delay, None);
        }
    }

    fn open_settings(&self) {
        crate::settings::window::open(&self.dev, &self.tx);
        // For the card of the theme made from it.
        crate::wallpaper::colours::look(false, self.tx.clone());
    }

    /// The same, on the page with this (English) title.
    fn open_settings_on(&self, page: &str) {
        self.open_settings();
        crate::settings::window::show_page(page);
    }

    fn run_tray(&mut self, cmd: TrayCommand) {
        match cmd {
            TrayCommand::OpenSettings => self.open_settings(),
            TrayCommand::TogglePause => self.set_paused(!self.paused),
            TrayCommand::Restart => self.restart(),
            TrayCommand::Quit => self.quit(),
            TrayCommand::Update => self.install_update(),
            TrayCommand::ShowWindowsTaskbar | TrayCommand::UseOwnTaskbar => {
                let enabled = cmd == TrayCommand::UseOwnTaskbar;
                taskbar::say_again();
                let value = if enabled { "true" } else { "false" };
                let saved = if self.cfg.current.taskbar.preview {
                    crate::settings::edit::save_keys("taskbar", &[("preview", "false"), ("enabled", value)])
                } else {
                    crate::settings::edit::save_key("taskbar", "enabled", value)
                };
                match saved {
                    // Act at once; the config watcher's reload then finds nothing to change.
                    Ok(cfg) => taskbar::sync(&cfg, &self.dev, &self.tx),
                    Err(e) => {
                        log::debug(&format!("taskbar switch failed: {e}"));
                        self.push_popup(PopupKind::Error(e.to_string()));
                    }
                }
            }
        }
    }

    fn restart(&mut self) {
        // Release the single-instance mutex so the new copy can start.
        unsafe {
            let _ = CloseHandle(self.mutex);
        }
        self.mutex = HANDLE::default();
        if let Ok(exe) = std::env::current_exe()
            && std::process::Command::new(exe).spawn().is_ok()
        {
            crate::widgets::timer::hand_over();
        }
        self.quit();
    }

    /// Nothing can be drawn any more: starts again as soon as that helps.
    fn on_gpu_timer(&mut self) {
        if !crate::render::lost::may_restart(self.started.elapsed(), crate::render::device::works()) {
            return;
        }
        unsafe {
            let _ = KillTimer(Some(self.hwnd()), TIMER_GPU);
        }
        log::debug("the graphics device is back: starting again");
        self.restart();
    }

    /// The setup takes over, and starts the new version.
    fn install_update(&mut self) {
        match update::install() {
            Ok(()) => self.quit(),
            Err(e) => self.push_popup(PopupKind::Error(e)),
        }
    }

    fn on_update(&mut self, s: Status) {
        let version = match &s {
            Status::Ready(o) => o.version.clone(),
            _ => String::new(),
        };
        if update::note(s) {
            self.note(GLYPH_UPDATE, tr("Update ready"), &trf("{}: open the island and click Update", &[&version]));
        }
        crate::settings::window::refresh();
        self.redraw();
    }

    /// Notifications were set up, or not.
    fn on_identity(&mut self, how: &Outcome) {
        match how {
            // It counts from the next start on.
            Outcome::Done => self.run_tray(TrayCommand::Restart),
            Outcome::Declined => self.note(GLYPH_BELL_OFF, tr("Not set up"), tr("Permission wasn't given")),
            Outcome::Failed(e) => self.push_popup(PopupKind::Error(trf("Notifications couldn't be set up: {}", &[e]))),
        }
    }

    /// Not at once: destroying the window frees what is running here.
    fn quit(&self) {
        unsafe {
            let _ = PostMessageW(Some(self.hwnd()), WM_APP_QUIT, WPARAM(0), LPARAM(0));
        }
    }

    /// The tray icon's menu, at the cursor or where it is asked for.
    fn show_app_menu(&mut self, at: Option<(i32, i32)>) {
        self.tray.show_menu(self.paused, taskbar::enabled(), matches!(update::status(), Status::Ready(_)), at, self.cfg.current.active_theme(), &self.tx);
    }

    /// The menu for the text under a right click; false when there is none.
    fn show_text_menu(&mut self, lparam: LPARAM) -> bool {
        if self.size != SizeClass::Expanded {
            return false;
        }
        let (x, y) = self.dip_from_lparam(lparam);
        let on = self.with_active(|p, ctx| p.on_right_click(x, y, ctx)).or_else(|| self.right_click_box(x, y));
        let Some(on) = on else { return false };
        self.redraw();
        crate::window::text_menu::show(self.hwnd(), on, crate::clipboard::watch::has_text(), self.cfg.current.active_theme(), &self.tx);
        true
    }

    /// A right click in a one-line box: goes on typing there, as a click does,
    /// and tells what the menu has to know.
    fn right_click_box(&mut self, x: f32, y: f32) -> Option<crate::ui::textbox::Clicked> {
        let a = hit_test(&self.hits, x, y).filter(|h| is_typing_box(&h.action))?.action.clone();
        let i = self.meant_for(&a);
        self.panels[i].field()?;
        self.panel_action(&a);
        self.panels[i].field().map(|f| f.clicked())
    }

    /// The right button on something that knows it: an icon of the tray is its app's.
    fn right_click(&mut self, lparam: LPARAM) -> bool {
        let (x, y) = self.dip_from_lparam(lparam);
        let on = hit_test(&self.hits, x, y).filter(|_| self.size == SizeClass::Expanded).and_then(|h| crate::ui::hit::right_click(&h.action));
        on.inspect(|a| self.panel_action(a)).is_some()
    }

    fn track_leave(&mut self) {
        if self.tracking_leave {
            return;
        }
        let mut tme = TRACKMOUSEEVENT {
            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
            dwFlags: TME_LEAVE,
            hwndTrack: self.hwnd(),
            dwHoverTime: 0,
        };
        self.tracking_leave = unsafe { TrackMouseEvent(&mut tme).is_ok() };
    }

    /// The area that counts as "on the island" right now.
    fn hot_zone(&self) -> RectI {
        if self.size == SizeClass::Expanded {
            hover_zone(self.target_rect, self.area.top)
        } else {
            let px = |d: f32| (d * self.monitor.scale).round() as i32;
            let island = if self.size == SizeClass::Slim { line_zone(self.target_rect, px(config::CLOSED_W)) } else { self.target_rect };
            catch_zone(island, self.area.top, self.monitor.rect.top, px(BAR_CLEAR_DIP), px(BAR_CATCH_DIP))
        }
    }

    fn cursor_inside(&self) -> bool {
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt).is_ok() && self.hot_zone().contains(pt.x, pt.y) }
    }

    /// Returns `Some` when the message was fully handled.
    /// Makes the field show `want` where the composition was: Backspace
    /// over the part that changed, then the rest typed, as keys would.
    fn ime_retype(&mut self, want: &str) {
        let (back, add) = ime_steps(&self.ime_typed, want);
        let mut changed = false;
        let i = self.typist();
        for _ in 0..back {
            changed |= self.with_panel(i, |p, ctx| p.on_key(VK_BACK, ctx));
            changed |= self.with_panel(i, |p, ctx| p.on_char('\u{8}', ctx));
        }
        for c in add.chars() {
            changed |= self.with_panel(i, |p, ctx| p.on_char(c, ctx));
        }
        self.ime_typed = want.to_string();
        if changed {
            self.redraw();
        }
    }

    pub fn handle_message(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        self.feel(msg, lparam);
        if msg == WM_LBUTTONDOWN {
            self.drop_ring();
            self.note_press();
            taskbar::used_elsewhere();
        }
        match msg {
            WM_APP_EVENT => {
                while let Ok(e) = self.rx.try_recv() {
                    self.on_event(e);
                }
                self.read_letters();
                Some(LRESULT(0))
            }
            WM_SETTINGCHANGE => {
                // Transparency effects switched on/off: glass or dense tint.
                self.set_island_theme();
                // The colours changed (the accent too): look again in a moment.
                if colours_changed(lparam) {
                    let (accent, daylight) = self.follows_windows();
                    if accent || daylight {
                        unsafe {
                            SetTimer(Some(self.hwnd()), TIMER_ACCENT, ACCENT_WAIT_MS, None);
                        }
                    }
                    // Forgotten, so switching the option on later reads the new one.
                    if !accent {
                        config::accent::set(None);
                    }
                    if !daylight {
                        config::daylight::set(None);
                    }
                }
                if wparam.0 == SPI_SETDESKWALLPAPER.0 as usize {
                    self.look_at_wallpaper(true);
                    taskbar::on_wallpaper();
                }
                // A bar along the top came, went or moved: the island goes below it.
                if wparam.0 == windows::Win32::UI::WindowsAndMessaging::SPI_SETWORKAREA.0 as usize {
                    self.follow_work_area();
                }
                None
            }
            WM_APP_SHOW => {
                self.set_paused(false);
                // Only an explicit Settings request or a manual relaunch sends this.
                self.open_settings();
                Some(LRESULT(0))
            }
            WM_APP_ANIM_DONE => {
                self.glass_arrived();
                Some(LRESULT(0))
            }
            WM_APP_FRONT => {
                self.update_caps_lock();
                Some(LRESULT(0))
            }
            WM_APP_FOREGROUND => {
                // Once more in a moment: some change after they have said so.
                self.recheck_looks = RECHECK_LOOKS;
                unsafe {
                    SetTimer(Some(self.hwnd()), TIMER_SETTLE, SETTLE_MS, None);
                    SetTimer(Some(self.hwnd()), TIMER_RECHECK, RECHECK_MS, None);
                }
                if self.size != SizeClass::Expanded {
                    self.follow_cursor();
                }
                self.stay_on_top();
                self.on_foreground();
                taskbar::on_foreground();
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN if self.size == SizeClass::Expanded && self.grab_bar(lparam) => Some(LRESULT(0)),
            WM_MOUSEMOVE if self.bar_drag.is_some() => {
                let (x, y) = self.dip_from_lparam(lparam);
                self.drag_bar(x, y);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if self.bar_drag.is_some() => {
                self.bar_drag = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                if !self.cursor_inside() {
                    self.schedule_collapse();
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONDOWN => {
                let (x, y) = self.dip_from_lparam(lparam);
                // A mouse may drag a tab; a finger swipes between them.
                if self.size == SizeClass::Expanded && y < TAB_ROW_HEIGHT && !touch::from_finger() {
                    if let Some(Action::SelectTab(id)) = hit_test(&self.hits, x, y).map(|h| h.action.clone()) {
                        self.tab_drag = Some((id, x, false));
                        self.press = None;
                        self.touch = None;
                        unsafe {
                            SetCapture(self.hwnd());
                        }
                        return Some(LRESULT(0));
                    }
                }
                if let Some(h) = hit_test(&self.hits, x, y).filter(|h| h.drag).cloned() {
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                    self.dragging = Some((h.rect, h.action.clone()));
                    self.drag_to(x, false);
                }
                self.press = hit_test(&self.hits, x, y).and_then(|h| drag_out(&h.action)).map(|a| (x, y, a));
                if self.press.is_some() && self.size.is_popup() {
                    // So small a window is left at once: a quick pull would
                    // never be seen as one, and the button never come up.
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                }
                let handles = self.handles();
                if self.dragging.is_none() && self.size == SizeClass::Expanded && self.with_panel(handles, |p, ctx| p.on_press(x, y, ctx)) {
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                    self.pressed_in = true;
                    self.redraw();
                }
                self.touch = None;
                // A finger may swipe or scroll: it doesn't drag items out.
                if self.size == SizeClass::Expanded && self.dragging.is_none() && !self.pressed_in && touch::from_finger() {
                    self.press = None;
                    self.touch = Some(TouchDrag::new(x, y, y < TAB_ROW_HEIGHT));
                    unsafe {
                        SetCapture(self.hwnd());
                    }
                }
                Some(LRESULT(0))
            }
            WM_CLIPBOARDUPDATE => {
                unsafe {
                    SetTimer(Some(self.hwnd()), TIMER_CLIP, CLIP_SETTLE_MS, None);
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == edge::TIMER_EDGE => {
                self.on_edge_timer();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == song::TIMER_SONG => {
                self.song_was_shown();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_ACCENT => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_ACCENT);
                }
                self.follow_windows_colours();
                Some(LRESULT(0))
            }
            WM_APP_GPU_LOST => {
                // Every failed drawing says so; the first one is enough.
                if !std::mem::replace(&mut self.gpu_lost, true) {
                    log::debug("the graphics device is gone");
                    unsafe {
                        SetTimer(Some(self.hwnd()), TIMER_GPU, GPU_CHECK_MS, None);
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_GPU => {
                self.on_gpu_timer();
                Some(LRESULT(0))
            }
            WM_APP_FRAME => {
                self.glide_frame();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_AREA => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_AREA);
                }
                self.follow_work_area();
                None
            }
            WM_TIMER if wparam.0 == TIMER_CONFIG => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_CONFIG);
                }
                self.reload_config();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_IDLE => {
                self.on_idle_timer();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_REST => {
                // Open again: it rests once it is closed.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_REST);
                }
                if self.size != SizeClass::Expanded {
                    self.open_dev = None;
                    self.dev.rest();
                    let left = self.rests_left.get().saturating_sub(1);
                    self.rests_left.set(left);
                    if left > 0 {
                        unsafe {
                            SetTimer(Some(self.hwnd()), TIMER_REST, NEXT_REST_MS, None);
                        }
                    }
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_LYRIC => {
                // One-shot: kill immediately; redraw arms the next boundary if still needed.
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_LYRIC);
                }
                if self.size == SizeClass::Music && allows_island_action(self.paused, self.presence) {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_RECHECK => {
                self.recheck_looks = self.recheck_looks.saturating_sub(1);
                if self.recheck_looks == 0 {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd()), TIMER_RECHECK);
                    }
                }
                self.on_foreground();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_SETTLE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_SETTLE);
                }
                foreground::refresh_hook();
                self.on_foreground();
                taskbar::on_foreground();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_DAILY => {
                self.route_to_panels(&AppEvent::DailyWallpaper);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_CLIP => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_CLIP);
                }
                self.route_to_panels(&AppEvent::ClipboardChanged);
                Some(LRESULT(0))
            }
            WM_CHAR if self.size == SizeClass::Expanded => {
                self.on_typed(wparam.0 as u16);
                Some(LRESULT(0))
            }
            // A keyboard that composes shows what it puts together in a box of
            // its own, away from our drawn field. The box is turned off and
            // the composition is typed into the field as it changes.
            WM_IME_SETCONTEXT => {
                let lp = LPARAM(lparam.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
                Some(unsafe { DefWindowProcW(self.hwnd(), msg, wparam, lp) })
            }
            WM_IME_STARTCOMPOSITION if self.size == SizeClass::Expanded => {
                self.ime_typed.clear();
                self.text_cursor.composing(self.hwnd(), true);
                Some(LRESULT(0))
            }
            WM_IME_COMPOSITION if self.size == SizeClass::Expanded => {
                let flags = lparam.0 as u32;
                if flags & GCS_RESULTSTR.0 != 0 {
                    let done = ime_string(self.hwnd(), GCS_RESULTSTR);
                    self.ime_retype(&done);
                    self.ime_typed.clear();
                    // What is composed next starts here.
                    self.text_cursor.composing(self.hwnd(), false);
                    self.text_cursor.composing(self.hwnd(), true);
                }
                if flags & GCS_COMPSTR.0 != 0 || flags & GCS_RESULTSTR.0 == 0 {
                    // Nothing named: the composition was taken back.
                    let now = if flags & GCS_COMPSTR.0 != 0 { ime_string(self.hwnd(), GCS_COMPSTR) } else { String::new() };
                    self.ime_retype(&now);
                }
                Some(LRESULT(0))
            }
            WM_IME_ENDCOMPOSITION if self.size == SizeClass::Expanded => {
                // Ended with nothing given: what was shown goes.
                self.ime_retype("");
                self.text_cursor.composing(self.hwnd(), false);
                Some(LRESULT(0))
            }
            WM_IME_REQUEST if self.text_cursor.answer(self.hwnd(), wparam.0, lparam) => Some(LRESULT(1)),
            WM_KILLFOCUS => {
                self.text_cursor.lost_keyboard(self.hwnd());
                self.drop_ring();
                None
            }
            WM_APP_PREVIEW => {
                if let (Some(p), Some(s)) = (&mut self.preview, Signal::from_id(wparam.0)) {
                    p.on_signal(s, lparam, &self.dev, self.cfg.current.active_theme());
                }
                Some(LRESULT(0))
            }
            WM_APP_PICKER => {
                if let Some(s) = picker::Signal::from_id(wparam.0) {
                    self.on_picker(s, lparam);
                }
                Some(LRESULT(0))
            }
            WM_CLOSE => {
                // Alt+F4 while typing in the island.
                self.collapse();
                Some(LRESULT(0))
            }
            // A screen reader asks for the first time: the words are noted
            // while they are drawn.
            WM_GETOBJECT => {
                if crate::access::comes(self.hwnd(), lparam) {
                    self.redraw();
                }
                crate::access::answer(self.hwnd(), wparam, lparam)
            }
            WM_TIMER if wparam.0 == TIMER_KEYS => {
                self.update_hotkeys();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_SHOT => {
                self.on_shot_timer();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == shot::TIMER_PASTE => {
                self.on_paste_timer();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_PREVIEW => {
                if let Some(p) = &mut self.preview {
                    p.on_timer();
                }
                Some(LRESULT(0))
            }
            WM_HOTKEY => {
                match Job::from_id(wparam.0) {
                    Some(Job::Search) if self.picker.is_none() => self.toggle_search(),
                    Some(Job::Screenshot) => self.take_shot(),
                    Some(Job::ToggleIsland) if self.picker.is_none() => self.toggle_island(),
                    Some(Job::AllWindows) if self.picker.is_none() => crate::switcher::all_windows(),
                    _ => {}
                }
                Some(LRESULT(0))
            }
            WM_KEYDOWN if self.size == SizeClass::Expanded => {
                self.on_island_key(VIRTUAL_KEY(wparam.0 as u16));
                Some(LRESULT(0))
            }
            // Shift+F10 comes as a system key, and is the menu key's other name.
            WM_SYSKEYDOWN if self.size == SizeClass::Expanded && keys::asks_menu(wparam) => {
                self.on_island_key(VK_APPS);
                Some(LRESULT(0))
            }
            // Alt let go after Alt+Space: no menu to go into.
            WM_SYSKEYUP | WM_SYSCHAR if self.size == SizeClass::Expanded => Some(LRESULT(0)),
            // Over the closed island it turns the volume, as over the dock. The
            // popup for it may show under the pointer, which didn't come to open
            // the island.
            WM_MOUSEWHEEL if self.size != SizeClass::Expanded => {
                self.dwell = HoverDwell::default();
                taskbar::turn_volume(((wparam.0 >> 16) & 0xFFFF) as i16);
                Some(LRESULT(0))
            }
            // Sideways (a tilted wheel, two fingers on a touchpad) goes from tab
            // to tab anywhere on the island: right is the next one.
            WM_MOUSEHWHEEL if self.size == SizeClass::Expanded => {
                self.turn_tabs(((wparam.0 >> 16) & 0xFFFF) as i16 as i32);
                Some(LRESULT(0))
            }
            WM_MOUSEWHEEL if self.size == SizeClass::Expanded => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
                // The wheel tells where on the screen, everything else where in the window.
                let (sx, sy) = ((lparam.0 & 0xFFFF) as i16 as i32, ((lparam.0 >> 16) & 0xFFFF) as i16 as i32);
                let s = self.monitor.scale;
                let (x, y) = ((sx - self.target_rect.left) as f32 / s, (sy - self.target_rect.top) as f32 / s);
                // Over the tabs it goes from tab to tab: down is the next one.
                if y < TAB_ROW_HEIGHT {
                    self.turn_tabs(-delta);
                    return Some(LRESULT(0));
                }
                let handles = self.handles();
                self.panels[handles].on_hover(x, y);
                if let Some(info) = self.scroll.filter(|i| i.over(x, y)).filter(|_| self.panels[handles].smooth_wheel() && crate::ui::hover::animations_on()) {
                    // The tab glides to where the turn takes it; a turn in the
                    // middle of a glide carries on from the speed it has.
                    if !self.glide.moving() {
                        self.glide.jump(info.offset);
                    }
                    if info.bar {
                        self.glide.wheel(delta, info.step * crate::ui::glide::BOOST, info.max());
                    } else {
                        // Pages (months, Quick Controls' tiles) snap one by one.
                        self.glide.wheel_pages(delta, info.step, info.max(), crate::ui::glide::now_ms());
                    }
                    self.start_glide();
                    return Some(LRESULT(0));
                }
                // On Home the rest of the page has nothing to scroll.
                let over = handles == self.active || self.scroll.is_some_and(|i| i.over(x, y));
                if over && self.panels[handles].on_wheel(delta) {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.touch.is_some() => {
                // A finger still down keeps the island open.
                self.collapse_pending = false;
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
                }
                let (x, y) = self.dip_from_lparam(lparam);
                let notches = self.touch.as_mut().map_or(0, |t| t.move_to(x, y));
                if notches != 0 && y >= TAB_ROW_HEIGHT {
                    let handles = self.handles();
                    self.panels[handles].on_hover(x, y);
                    if self.panels[handles].on_wheel(notches) {
                        self.redraw();
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.press.is_some() => {
                let (x, y) = self.dip_from_lparam(lparam);
                if let Some((_, _, a)) = self.press.take_if(|(px, py, _)| (x - *px).hypot(y - *py) >= DRAG_START_DIP) {
                    self.panel_action(&a);
                }
                Some(LRESULT(0))
            }
            // Taken away (another window came up): no button-up follows.
            WM_CAPTURECHANGED => {
                self.end_tab_drag();
                let handles = self.handles();
                if std::mem::take(&mut self.pressed_in) && self.with_panel(handles, |p, ctx| p.on_press_end(false, ctx)) {
                    self.redraw();
                }
                self.dragging = None;
                self.bar_drag = None;
                self.press = None;
                // A finger kept the island open; with it gone, close as a
                // pointer that left would.
                if self.touch.take().is_some() && !self.cursor_inside() {
                    self.schedule_collapse();
                }
                None
            }
            WM_MOUSEMOVE if self.tab_drag.is_some() => {
                let (x, _) = self.dip_from_lparam(lparam);
                self.drag_tab(x);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.pressed_in => {
                let (x, y) = self.dip_from_lparam(lparam);
                let handles = self.handles();
                self.panels[handles].on_press_move(x, y);
                self.redraw();
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE if self.dragging.is_some() => {
                let (x, _) = self.dip_from_lparam(lparam);
                self.drag_to(x, false);
                Some(LRESULT(0))
            }
            WM_MOUSEMOVE => {
                self.collapse_pending = false;
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
                }
                self.track_leave();
                if self.size == SizeClass::Expanded && !touch::from_finger() {
                    let (x, y) = self.dip_from_lparam(lparam);
                    self.hover.set_pointer(Some((x, y)));
                    self.apply_hover(true);
                    self.point(Some((x, y)));
                    // The pointer over a scrolling tab shows its bar.
                    if self.scroll.is_some_and(|i| i.over(x, y)) && Self::now_ms().saturating_sub(self.bar_woke) > BAR_WAKE_MS {
                        self.sync_scrollbar(self.scroll, true);
                    }
                }
                Some(LRESULT(0))
            }
            WM_MOUSELEAVE => {
                self.tracking_leave = false;
                self.hover.set_pointer(None);
                self.apply_hover(false);
                // Beside everything: no row shows its buttons.
                self.point(Some((-1.0, -1.0)));
                self.give_way(false);
                self.schedule_collapse();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_COLLAPSE => {
                unsafe {
                    let _ = KillTimer(Some(self.hwnd()), TIMER_COLLAPSE);
                }
                self.collapse_pending = false;
                if self.tab_drag.is_none() && self.bar_drag.is_none() && !self.cursor_inside()
                    && !self.stays_open() && !self.holds_open()
                {
                    self.collapse();
                }
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_POLL => {
                self.on_poll();
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_POPUP => {
                self.show_current_popup();
                Some(LRESULT(0))
            }
            WM_INPUT => {
                if let Some(on) = sources::caps_lock_from_raw_input(lparam) {
                    self.on_event(AppEvent::CapsLock(on));
                }
                // DefWindowProc must still run for WM_INPUT cleanup.
                None
            }
            WM_POWERBROADCAST => {
                if let Some(b) = sources::brightness_from_broadcast(wparam, lparam) {
                    if self.brightness_primed {
                        self.on_event(AppEvent::Brightness(b));
                    }
                    self.brightness_primed = true;
                }
                Some(LRESULT(1))
            }
            WM_LBUTTONUP if self.size.is_popup() => {
                self.click_popup(lparam);
                Some(LRESULT(0))
            }
            WM_LBUTTONUP if self.size != SizeClass::Expanded => {
                let (x, y) = self.island_px(lparam);
                let on = (0..self.target_rect.width()).contains(&x) && (0..self.target_rect.height()).contains(&y);
                let (dx, dy) = self.dip_from_lparam(lparam);
                if on && !self.idle_hidden() && !self.click_closed(dx, dy) {
                    self.open_from_closed();
                    self.held_until = None;
                }
                Some(LRESULT(0))
            }
            WM_LBUTTONUP => {
                if self.tab_drag.is_some() {
                    // Saved before letting go, as with sliders below.
                    let moved = self.end_tab_drag();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if !moved {
                        let (x, y) = self.island_px(lparam);
                        self.on_click(x, y);
                    } else if !self.cursor_inside() {
                        self.schedule_collapse();
                    }
                    return Some(LRESULT(0));
                }
                if let Some(t) = self.touch.take() {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    let (x, y) = self.dip_from_lparam(lparam);
                    let lift = t.lift(x, y);
                    match lift {
                        Lift::Tap => {}
                        Lift::NextTab => self.turn_tabs(WHEEL_NOTCH),
                        Lift::PreviousTab => self.turn_tabs(-WHEEL_NOTCH),
                        Lift::Close => self.collapse(),
                        Lift::Nothing => {}
                    }
                    // The finger held the close back; lifted off the island,
                    // it closes as a pointer that left would.
                    if !matches!(lift, Lift::Close) && !self.cursor_inside() {
                        self.schedule_collapse();
                    }
                    if t.moved() {
                        self.press = None;
                        return Some(LRESULT(0));
                    }
                }
                if self.dragging.is_some() {
                    // Finished before letting go: that runs WM_CAPTURECHANGED
                    // at once, which drops the drag.
                    let (x, _) = self.dip_from_lparam(lparam);
                    self.drag_to(x, true);
                    self.dragging = None;
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    return Some(LRESULT(0));
                }
                self.press = None;
                if std::mem::take(&mut self.pressed_in) {
                    let handles = self.handles();
                    let redraw = self.with_panel(handles, |p, ctx| p.on_press_end(true, ctx));
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    if redraw {
                        self.redraw();
                    }
                    return Some(LRESULT(0));
                }
                let (x, y) = self.island_px(lparam);
                self.on_click(x, y);
                Some(LRESULT(0))
            }
            WM_TIMER if wparam.0 == TIMER_TICK => {
                if self.size == SizeClass::Expanded {
                    self.redraw();
                }
                Some(LRESULT(0))
            }
            // The tray icon's menu, also when that icon is hidden (#22).
            WM_RBUTTONUP => {
                if !self.show_text_menu(lparam) && !self.show_clip_menu(lparam) && !self.right_click(lparam) {
                    self.show_island_menu(None);
                }
                Some(LRESULT(0))
            }
            WM_APP_TRAY => {
                let mouse = (lparam.0 as u32) & 0xFFFF;
                if mouse == WM_RBUTTONUP || mouse == WM_LBUTTONUP {
                    self.show_app_menu(None);
                }
                Some(LRESULT(0))
            }
            WM_DISPLAYCHANGE | WM_DPICHANGED => {
                self.picker = None;
                self.drop_desk();
                self.refresh_monitor();
                self.on_foreground();
                taskbar::on_displays_changed();
                self.look_at_wallpaper(false);
                Some(LRESULT(0))
            }
            m if m == self.taskbar_created && m != 0 => {
                self.tray.readd();
                popup::osd::watch();
                // Smooth says the same as it comes.
                self.sync_switcher();
                Some(LRESULT(0))
            }
            _ => None,
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        // Windows' taskbar comes back first: what may have to wait, for a
        // drawing to be saved or for Do Not Disturb, waits behind it.
        keys::stop();
        crate::switcher::stop();
        crate::switcher::touchpad::give_back();
        crate::ui::menu::finish();
        taskbar::shutdown();
        alerts::stop();
        limits::stop();
        crate::music::levels::stop();
        widgets::stop();
        shot::stop();
        tools::convert::end();
        foreground::stop();
        popup::osd::stop();
        banner::stop();
        if let Some(h) = self.brightness.take() {
            sources::unregister_brightness(h);
        }
        if !self.mutex.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.mutex);
            }
        }
    }
}

/// The composing keyboard's string of this kind (what it is putting
/// together, or what it gives).
pub(crate) fn ime_string(hwnd: HWND, kind: IME_COMPOSITION_STRING) -> String {
    unsafe {
        let ctx = ImmGetContext(hwnd);
        if ctx.is_invalid() {
            return String::new();
        }
        let bytes = ImmGetCompositionStringW(ctx, kind, None, 0);
        let mut buf = vec![0u16; (bytes.max(0) as usize).div_ceil(2)];
        if !buf.is_empty() {
            ImmGetCompositionStringW(ctx, kind, Some(buf.as_mut_ptr().cast()), bytes as u32);
        }
        let _ = ImmReleaseContext(hwnd, ctx);
        String::from_utf16_lossy(&buf)
    }
}

/// How to get from what is typed (`shown`) to `want`: how many characters
/// to take back, then what to type. Only the part that differs is redone.
pub(crate) fn ime_steps(shown: &str, want: &str) -> (usize, String) {
    let same = shown.chars().zip(want.chars()).take_while(|(a, b)| a == b).count();
    (shown.chars().count() - same, want.chars().skip(same).collect())
}

/// The character a `WM_CHAR` completes: some (emoji) come as two.
pub(crate) fn joined(half: &mut Option<u16>, unit: u16) -> Option<char> {
    let first = half.take();
    if (0xD800..0xDC00).contains(&unit) {
        *half = Some(unit);
        return None;
    }
    char::decode_utf16(first.into_iter().chain([unit])).last()?.ok()
}

fn choose_monitor(cfg: &Config) -> Option<MonitorInfo> {
    let list = monitors::enumerate();
    let cursor = monitors::cursor_monitor().map(|m| m.id);
    monitors::pick_monitor(cfg.general.follow, cfg.general.fixed_monitor.as_deref(), cursor.as_deref(), &list).cloned()
}

/// `WM_SETTINGCHANGE` says "ImmersiveColorSet" when Windows' colours change.
fn colours_changed(lparam: LPARAM) -> bool {
    if lparam.0 == 0 {
        return false;
    }
    unsafe { windows::core::PCWSTR(lparam.0 as *const u16).to_string().is_ok_and(|s| s == "ImmersiveColorSet") }
}

/// Loads config at startup, with its text; with a mistake in it, what can be
/// used of it and what is wrong.
pub fn load_startup_config() -> (Config, Option<String>, Option<config::ConfigError>) {
    load_config(&config::config_path())
}

pub fn load_config(path: &Path) -> (Config, Option<String>, Option<config::ConfigError>) {
    let read = read_config_text(path);
    let parsed = read.as_ref().map_err(unread).and_then(|t| config::parse(t));
    let text = read.ok();
    match parsed {
        Ok(c) => (c, text, None),
        Err(e) => match text.as_deref().and_then(config::parse_kept) {
            Some(kept) => (kept.cfg, text, Some(config::told(e, &kept.left_out))),
            None => {
                let mut c = Config::default();
                // How long was chosen isn't known: no screen time goes until it is.
                c.screentime.keep = config::KeepTime::TwoYears;
                (c, text, Some(e))
            }
        },
    }
}

/// The clip and mouse messages both use pixels from the window's top-left.
fn island_region(target: RectI, window: RectI) -> RectI {
    RectI { left: target.left - window.left, top: target.top - window.top, right: target.right - window.left, bottom: target.bottom - window.top }
}

/// How long the notch, opened from elsewhere, waits for the pointer.
const DOCK_HOLD_MS: u64 = 5_000;

/// Whether popups, expanding the island, Quick Controls and volume-key capture
/// are allowed: blocked while paused or in fullscreen suppression (`Hidden` or
/// clock-only `FullscreenClock`).
fn allows_island_action(paused: bool, presence: Presence) -> bool {
    !paused && !presence.blocks_island()
}

/// Whether the cursor poll runs: while the island shows, and while a
/// fullscreen app hides it on one screen, so it can follow the cursor to another.
fn polls(shown: bool, paused: bool, presence: Presence, follow: bool, monitors: usize) -> bool {
    shown || (!paused && presence == Presence::Hidden && follow && monitors > 1)
}

/// Whether an island opened from the dock is still waiting for the pointer.
fn held_open(until: Option<u64>, now: u64) -> bool {
    until.is_some_and(|t| now < t)
}

/// The music's colour the island takes (`[music] tint`): closed only, so
/// the open island's text stays easy to read whatever the colour.
/// Whether the island is solid: asked for, and closed (open, it stays glass).
fn solid_closed(on: bool, size: SizeClass) -> bool {
    on && size != SizeClass::Expanded
}

/// `theme` with its tint as one solid colour.
fn solid_of(theme: crate::config::Theme) -> crate::config::Theme {
    let crate::config::Rgba(r, g, b, _) = theme.tint;
    crate::config::Theme { backdrop: crate::config::Backdrop::Solid, tint: crate::config::Rgba(r, g, b, 0xFF), ..theme }
}

fn music_colour(live: Option<crate::config::Rgba>, on: bool, size: SizeClass) -> Option<crate::config::Rgba> {
    live.filter(|_| on && size != SizeClass::Expanded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_with_a_mistake_lets_no_screen_time_go() {
        let file = crate::kept::test_file("config-mistake");
        std::fs::write(&file, "[screentime]\nkeep = \"one year\"\n[taskbar]\nenabled = true").unwrap();
        let (cfg, _, e) = load_config(&file);
        assert!(e.is_some() && cfg.screentime.keep == config::KeepTime::TwoYears && cfg.taskbar.enabled);
        std::fs::write(&file, "no toml\n".repeat(50)).unwrap();
        assert_eq!(load_config(&file).0.screentime.keep, config::KeepTime::TwoYears);
        std::fs::remove_file(&file).unwrap();
        let (cfg, text, e) = load_config(&file);
        assert!(e.is_none() && cfg.screentime.keep == config::KeepTime::TwoWeeks);
        assert_eq!(text.as_deref(), Some(""), "a missing file is an empty one");
    }

    #[test]
    fn a_config_locked_at_the_start_is_taken_once_it_can_be_read() {
        use std::os::windows::fs::OpenOptionsExt;
        let file = crate::kept::test_file("config-locked");
        std::fs::write(&file, "[screentime]\nkeep = \"1 year\"").unwrap();
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        let (cfg, mut text, e) = load_config(&file);
        assert!(e.is_some() && text.is_none() && cfg.screentime.keep == config::KeepTime::TwoYears);
        let (mut cfg, mut bad) = (ConfigHolder { current: cfg }, false);
        assert_eq!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)), Ok(false));
        assert_eq!(cfg.current.screentime.keep, config::KeepTime::TwoYears);
        drop(lock);
        assert_eq!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)), Ok(true));
        assert_eq!(cfg.current.screentime.keep, config::KeepTime::OneYear);
        assert_eq!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)), Ok(false), "nothing new");
        // Locked while running: the last good settings stay.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert_eq!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)), Ok(false));
        assert_eq!(cfg.current.screentime.keep, config::KeepTime::OneYear);
        drop(lock);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_config_that_isnt_utf8_is_a_mistake_said_once() {
        let file = crate::kept::test_file("config-ansi");
        std::fs::write(&file, b"# f\xFCr mich\n[screentime]\nkeep = \"1 year\"").unwrap();
        let (cfg, text, e) = load_config(&file);
        assert!(e.is_some() && text.is_none() && cfg.screentime.keep == config::KeepTime::TwoYears);
        let (mut cfg, mut text, mut bad) = (ConfigHolder { current: config::parse("theme = \"black\"").unwrap() }, Some("theme = \"black\"".to_string()), false);
        assert!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)).is_err());
        assert_eq!(take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file)), Ok(false));
        assert_eq!((cfg.current.theme.as_str(), text.as_deref()), ("black", Some("theme = \"black\"")), "still there for new colours");
        let mut after = |bytes: &[u8]| {
            std::fs::write(&file, bytes).unwrap();
            take_config(&mut cfg, &mut text, &mut bad, read_config_text(&file))
        };
        let mistake = b"no_such_key = 1";
        assert!(after(mistake).is_err() && after(b"\xFC").is_err(), "again, so said again");
        assert!(after(mistake).is_err(), "still not in use");
        assert_eq!(after(mistake), Ok(false));
        std::fs::remove_file(&file).unwrap();
    }

    /// The whole app for real, opened, its tabs turned quickly, and closed:
    /// what each step does to the memory. Nothing of the installed app's is
    /// touched: the dock, the keys and the popups are off, and the data goes
    /// beside the test. Run:
    /// cargo test --release live_memory_of_the_tabs -- --ignored --nocapture
    #[test]
    #[ignore = "opens an island for a minute"]
    fn live_memory_of_the_tabs() {
        use crate::render::device::tests::memory;
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SendMessageW};
        let wait = |ms: u64| {
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                let mut m = MSG::default();
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let mut cfg = Config::default();
        cfg.taskbar.enabled = false;
        cfg.preview.enabled = false;
        cfg.general.updates = false;
        cfg.general.show_tray_icon = false;
        cfg.popups = crate::config::PopupsCfg {
            volume: false, mic: false, caps_lock: false, brightness: false, bluetooth: false, bluetooth_gone: false, notifications: false, wifi: false, ..Default::default()
        };
        println!("at first: {}", memory());
        let _queue = crate::ui_thread().unwrap();
        let hwnd = overlay::create().unwrap();
        let (tx, rx) = EventSender::new(hwnd);
        overlay::attach(hwnd, Box::new(App::new(cfg, Some(String::new()), tx, rx, HANDLE::default()).unwrap()));
        let app = || unsafe { &mut *(windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWLP_USERDATA) as *mut App) };
        wait(3000);
        println!("started: {}", memory());
        let keep = || app().held_until = Some(u64::MAX);
        app().expand();
        keep();
        wait(1500);
        println!("opened: {}", memory());
        let n = app().panels.len();
        for i in 0..n {
            let id = app().panels[i].id();
            if app().size != SizeClass::Expanded {
                app().expand();
            }
            app().select_tab(id);
            let mut most = (0.0f32, 0);
            for at in 0..75 {
                wait(20);
                let mb = memory().split(' ').nth(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
                if mb > most.0 {
                    most = (mb, at * 20);
                }
            }
            println!("{id:?}: {} (most {} MB after {} ms)", memory(), most.0, most.1);
        }
        let flush = || unsafe {
            let c = app().dev.d3d.GetImmediateContext().unwrap();
            c.ClearState();
            c.Flush();
            app().dev.rest();
        };
        let open = || {
            if app().size != SizeClass::Expanded {
                app().expand();
            }
        };
        flush();
        println!("flushed: {}", memory());
        for id in [PanelId::Notes, PanelId::Music, PanelId::Search, PanelId::Ai, PanelId::Calendar, PanelId::Widgets, PanelId::Wallpapers, PanelId::Tools, PanelId::Shelf, PanelId::TaskMgr, PanelId::ScreenTime, PanelId::Clipboard, PanelId::Notifications, PanelId::Controls] {
            for _ in 0..40 {
                open();
                app().select_tab(PanelId::Todo);
                wait(50);
                open();
                app().select_tab(id);
                wait(50);
            }
            wait(500);
            flush();
            println!("to {id:?} and back 40 times: {}", memory());
        }
        let turn = |by: i16| unsafe { SendMessageW(hwnd, WM_MOUSEHWHEEL, Some(WPARAM((by as u16 as usize) << 16)), Some(LPARAM(0))) };
        for round in 1..=4 {
            for k in 0..60 {
                // The pointer isn't there, so it closes now and then.
                if app().size != SizeClass::Expanded {
                    app().expand();
                }
                turn(if (k / (n - 1)) % 2 == 0 { -120 } else { 120 });
                wait(60);
            }
            println!("turned {} times: {} (open {})", round * 60, memory(), app().size == SizeClass::Expanded);
            flush();
            println!("   flushed: {}", memory());
        }
        app().held_until = None;
        app().collapse();
        wait(1000);
        println!("closed: {}", memory());
        wait(17_000);
        println!("rested: {}", memory());
        unsafe { windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd).unwrap() };
    }

    #[test]
    fn only_the_closed_island_catches_clicks_inside_the_larger_window() {
        let frame = RectI { left: -1240, top: 50, right: -680, bottom: 318 };
        let pill = RectI { left: -1060, top: 58, right: -860, bottom: 92 };
        let region = island_region(pill, frame);
        assert_eq!(region, RectI { left: 180, top: 8, right: 380, bottom: 42 });
        assert!(region.contains(180, 8) && region.contains(379, 41));
        assert!(!region.contains(179, 8) && !region.contains(380, 8));
        assert!(!region.contains(180, 7) && !region.contains(180, 42));
    }

    #[test]
    fn fullscreen_clock_suppresses_popups_expansion_controls_and_volume_keys() {
        assert!(allows_island_action(false, Presence::Normal));
        assert!(allows_island_action(false, Presence::Slim));
        assert!(!allows_island_action(false, Presence::Hidden));
        assert!(!allows_island_action(false, Presence::FullscreenClock));
        assert!(!allows_island_action(true, Presence::Normal));
    }

    #[test]
    fn a_fullscreen_hidden_island_still_follows_the_cursor() {
        // Shown: always polls; paused: never; hidden on one of two screens: polls to follow.
        assert!(polls(true, false, Presence::Normal, false, 1));
        assert!(polls(false, false, Presence::Hidden, true, 2));
        assert!(!polls(false, true, Presence::Hidden, true, 2));
        assert!(!polls(false, true, Presence::Normal, true, 2));
        assert!(!polls(false, false, Presence::Hidden, false, 2));
        assert!(!polls(false, false, Presence::Hidden, true, 1));
    }

    #[test]
    fn a_composition_is_retyped_only_where_it_changed() {
        // Telex: "vie" then "viee" shows "viê", then "vieet" gives "viêt".
        assert_eq!(ime_steps("", "vie"), (0, "vie".into()));
        assert_eq!(ime_steps("vie", "viê"), (1, "ê".into()));
        assert_eq!(ime_steps("viê", "viêt"), (0, "t".into()));
        assert_eq!(ime_steps("viêt", "việt"), (2, "ệt".into()));
        assert_eq!(ime_steps("việt", ""), (4, String::new()));
        assert_eq!(ime_steps("abc", "abc"), (0, String::new()));
    }

    #[test]
    fn the_island_comes_to_the_front_when_it_opens_or_shows_a_popup() {
        // A top dock that slid out (or Windows' taskbar) may be in front of
        // it by now; Store review: it opened behind a taskbar on top.
        assert!(comes_to_front(SizeClass::Expanded, false));
        assert!(comes_to_front(SizeClass::Popup, false));
        assert!(comes_to_front(SizeClass::Level, false));
        assert!(!comes_to_front(SizeClass::Collapsed, false), "closed, it stays put");
        assert!(!comes_to_front(SizeClass::Idle, false));
        assert!(!comes_to_front(SizeClass::Expanded, true), "never over a game holding the screen (#37)");
    }

    use crate::config::Rgba;

    #[test]
    fn the_tray_icon_can_be_hidden_with_or_without_the_dock() {
        let mut cfg = Config::default();
        cfg.general.show_tray_icon = false;
        // A right-click on the island has its menu (#22).
        assert!(!tray_visible(&cfg));
        cfg.general.show_tray_icon = true;
        assert!(tray_visible(&cfg));
    }

    #[test]
    fn windows_quick_settings_on_the_battery_takes_the_controls_tab_off_the_island() {
        use crate::config::BatteryOpens;
        let mut cfg = Config::default();
        assert!(panel_ids(&cfg).contains(&PanelId::Controls));
        cfg.taskbar.battery = BatteryOpens::Windows;
        // With the dock off, the battery button isn't there: the tab stays.
        assert!(panel_ids(&cfg).contains(&PanelId::Controls));
        cfg.taskbar.enabled = true;
        let ids = panel_ids(&cfg);
        assert!(!ids.contains(&PanelId::Controls));
        assert_eq!(ids.len(), panel_ids(&Config::default()).len() - 1);
    }

    #[test]
    fn a_solid_closed_island_hides_what_is_behind_but_the_open_one_stays_glass() {
        use crate::config::{Backdrop, Rgba, Theme};
        for size in [SizeClass::Slim, SizeClass::Idle, SizeClass::Collapsed] {
            assert!(solid_closed(true, size));
            assert!(!solid_closed(false, size));
        }
        assert!(!solid_closed(true, SizeClass::Expanded));
        let glass = Theme { tint: Rgba(0x20, 0x30, 0x40, 0x80), ..Theme::default() };
        let s = solid_of(glass.clone());
        assert_eq!((s.backdrop, s.tint), (Backdrop::Solid, Rgba(0x20, 0x30, 0x40, 0xFF)));
        assert_eq!(s.text, glass.text);
    }

    #[test]
    fn the_music_colour_is_on_the_closed_island_only() {
        let c = Some(Rgba(250, 250, 250, 255));
        for size in [SizeClass::Slim, SizeClass::Idle, SizeClass::Collapsed, SizeClass::Level, SizeClass::Popup] {
            assert_eq!(music_colour(c, true, size), c, "{size:?}");
        }
        assert_eq!(music_colour(c, true, SizeClass::Expanded), None, "open, the text must stay easy to read");
        assert_eq!(music_colour(c, false, SizeClass::Collapsed), None, "not chosen");
        assert_eq!(music_colour(None, true, SizeClass::Collapsed), None);
    }

    #[test]
    fn notch_opened_from_the_dock_waits_for_the_pointer() {
        assert!(held_open(Some(6_000), 1_000));
        assert!(!held_open(Some(6_000), 6_000));
        assert!(!held_open(None, 1_000));
    }

    #[test]
    fn no_two_timers_of_the_islands_window_are_the_same() {
        // Free: 19, and from 23 on.
        let all = [
            TIMER_COLLAPSE, TIMER_POLL, TIMER_POPUP, TIMER_TICK, TIMER_CLIP, TIMER_IDLE, TIMER_DAILY, TIMER_PREVIEW, TIMER_SHOT, TIMER_KEYS, TIMER_SETTLE, TIMER_RECHECK, TIMER_AREA, TIMER_ACCENT,
            TIMER_REST, TIMER_GPU, TIMER_LYRIC, TIMER_CONFIG, shot::TIMER_PASTE, song::TIMER_SONG, edge::TIMER_EDGE,
        ];
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a), "{a}");
        }
    }

    #[test]
    fn characters_that_come_in_two_are_put_together() {
        let mut half = None;
        assert_eq!(joined(&mut half, u16::from(b'a')), Some('a'));
        assert_eq!(joined(&mut half, 0xD83D), None);
        assert_eq!(joined(&mut half, 0xDC4D), Some('👍'));
        assert_eq!(joined(&mut half, 0xD83D), None);
        assert_eq!(joined(&mut half, u16::from(b'b')), Some('b'));
        assert_eq!(joined(&mut half, 0xDC4D), None);
    }

    #[test]
    fn slim_line_redraws_when_the_music_colour_changes() {
        let (a, b) = (Some(Rgba(1, 2, 3, 255)), Some(Rgba(9, 9, 9, 255)));
        assert!(needs_redraw(SizeClass::Slim, true, a, b));
        assert!(needs_redraw(SizeClass::Slim, true, None, a));
        assert!(!needs_redraw(SizeClass::Slim, true, a, a));
        assert!(needs_redraw(SizeClass::Collapsed, true, a, a));
        assert!(!needs_redraw(SizeClass::Expanded, false, a, b));
    }


}
