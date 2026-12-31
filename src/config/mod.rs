//! Configuration: types, defaults, parsing and live-reload holder.
//!
//! The config file is `<exe dir>\data\config.toml`. Every key is optional;
//! an empty file means "all defaults". Unknown keys are errors so typos are
//! reported instead of silently ignored.

pub mod accent;
pub mod daylight;
pub mod palette;
pub mod shades;
pub mod watch;

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Deserializer};

use crate::wallpaper::sources::Section;
use crate::window::hotkeys::Hotkey;

/// An RGBA colour, written in the config as `"#RRGGBB"` or `"#RRGGBBAA"`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

impl Rgba {
    pub fn parse(s: &str) -> Option<Rgba> {
        let hex = s.strip_prefix('#')?;
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        match hex.len() {
            6 => Some(Rgba(byte(0)?, byte(2)?, byte(4)?, 0xFF)),
            8 => Some(Rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for Rgba {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Rgba::parse(&s).ok_or_else(|| {
            serde::de::Error::custom(format!("invalid colour {s:?}, expected \"#RRGGBB\" or \"#RRGGBBAA\""))
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FollowMode {
    #[default]
    Follow,
    /// The same, with a small one of its own on every other screen.
    All,
    Primary,
    /// The first screen that isn't the main one.
    Other,
    Fixed,
}

impl FollowMode {
    /// Whether the island goes to the screen the pointer is on.
    pub fn follows(self) -> bool {
        matches!(self, FollowMode::Follow | FollowMode::All)
    }
}

/// How the time is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Hours {
    /// As Windows writes it.
    #[default]
    Auto,
    H24,
    H12,
}

/// The first day of a week.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    /// As where Windows says one lives.
    Auto,
    #[default]
    Monday,
    Sunday,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    /// A pill of its own, as the dock's islands are.
    #[default]
    Floating,
    /// Flush with the top edge, with curved shoulders (like a laptop notch).
    Hanging,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OpenOn {
    #[default]
    Hover,
    Click,
}

/// The tab the island opens on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum FirstTab {
    #[default]
    Home,
    /// The one that was open last.
    Last,
}

/// What the closed island shows while nothing is going on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Idle {
    /// "Good afternoon, Ada".
    #[default]
    Greeting,
    /// A small pill with the time and the day.
    Clock,
    /// Only the thin line at the top edge.
    Line,
    /// The empty pill.
    Pill,
    /// Nothing at all, over maximised windows too: no part of the screen
    /// stays lit (OLED, #136). The pointer at the top still opens it.
    Hidden,
}

/// What stands beside the time on the closed island's clock (#163).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClockDate {
    /// Only the time.
    None,
    /// "Wed"
    Weekday,
    /// "Wed 16 Dec"
    #[default]
    Day,
    /// The short date as Windows writes it.
    Short,
    /// "2026-12-16"
    Iso,
}

/// What the collapsed island does when a maximized window is under it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Dodge {
    /// The thin line, but each new song is shown for a few seconds: the music
    /// has no other place, and a browser's tabs lie right under it.
    #[default]
    Briefly,
    /// The thin line, but the pill stays as long as it says what plays.
    Music,
    /// Shrink to a thin line at the top edge; grows back on hover.
    Slim,
    /// Stay as the normal pill.
    Off,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    #[default]
    Glass,
    Solid,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    #[default]
    Cpu,
    Memory,
}

/// How everything of ours moves (`render::spring`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Movement {
    /// What grows goes a little too far and swings back.
    Springy,
    /// The same, without going too far.
    #[default]
    Calm,
    /// Not at all while Windows is told to show no animations.
    Windows,
}

/// How large the island, the dock and Settings are next to the usual size.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum UiSize {
    Small,
    #[default]
    Normal,
    Large,
    Larger,
}

impl UiSize {
    /// Smooth's four sizes.
    pub fn factor(self) -> f32 {
        match self {
            UiSize::Small => 0.88,
            UiSize::Normal => 1.0,
            UiSize::Large => 1.14,
            UiSize::Larger => 1.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub start_with_windows: bool,
    /// Look for new versions on GitHub.
    pub updates: bool,
    /// The tray (notification area) icon. Off: the commands it offers stay on
    /// the dock's right-click menu.
    pub show_tray_icon: bool,
    pub follow: FollowMode,
    pub fixed_monitor: Option<String>,
    /// The words' language: `system` (Windows' own), or `en`, `pt-BR`,
    /// `zh-CN`, `zh-TW`, `es`, `fr`, `de`, `hi`, `ja`, `ko`, `ru`, `vi`, `tr`.
    /// Anything else follows Windows too.
    pub language: String,
    /// Themes that don't choose an accent of their own use Windows' accent
    /// colour, and follow it when it changes. Off: the usual cyan.
    pub windows_accent: bool,
    /// The accent colour one chose oneself, in place of the usual cyan. With
    /// `windows_accent` on it is Windows' all the same: that is the switch
    /// Settings has.
    pub accent: Option<Rgba>,
    /// Whose Alt+Tab shows (`switcher`).
    pub alt_tab: Opens,
    /// Shows all windows at once (`switcher::grid`).
    pub all_windows_key: Hotkey,
    /// Whether Windows presses it for three fingers up on a touchpad
    /// (`switcher::touchpad`).
    pub three_fingers: bool,
    pub movement: Movement,
    pub size: UiSize,
    /// What the greeting calls one; "" = by the account's name.
    pub name: String,
    pub clock: Hours,
    pub week: WeekStart,
    /// The typeface of all words; "" = Windows' own.
    pub font: String,
    /// What the glass is made as; the next two are only for liquid glass.
    pub glass: Behind,
    /// Its edge is thick, like a lens.
    pub glass_edge: bool,
    /// The light on its edge comes from where the pointer is.
    pub glass_light: bool,
    /// The first window was seen. Settings from before there was one count as
    /// welcomed (`from_before`).
    pub welcomed: bool,
}

impl Default for General {
    fn default() -> Self {
        Self { start_with_windows: true, updates: true, show_tray_icon: true, follow: FollowMode::Follow, fixed_monitor: None, language: crate::i18n::SYSTEM.to_string(), windows_accent: false, accent: None, alt_tab: Opens::Own, all_windows_key: Hotkey::parse("ctrl+alt+w").unwrap_or_default(), three_fingers: true, movement: Movement::Calm, size: UiSize::Normal, name: String::new(), clock: Hours::Auto, week: WeekStart::Monday, font: String::new(), glass: Behind::Live, glass_edge: true, glass_light: true, welcomed: false }
    }
}

impl General {
    /// The light on the glass goes where the pointer is.
    pub fn light_follows(&self) -> bool {
        self.glass == Behind::Liquid && self.glass_edge && self.glass_light
    }
}

/// Island geometry. All sizes are in DIPs (scaled by monitor DPI at runtime).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IslandCfg {
    pub shape: Shape,
    pub collapsed_w: f32,
    pub collapsed_h: f32,
    pub expanded_w: f32,
    pub expanded_h: f32,
    pub radius_collapsed: f32,
    pub radius_expanded: f32,
    /// Gap from the top edge; ignored when `shape = "hanging"`.
    pub top_offset: f32,
    pub collapse_delay_ms: u32,
    pub open_on: OpenOn,
    pub key: Hotkey,
    /// How long the pointer must rest on the closed island before it opens.
    pub hover_delay_ms: u32,
    pub hide_in_fullscreen: bool,
    /// Keeps the clock pill visible even when a fullscreen app is open.
    pub fullscreen_clock: bool,
    pub dodge: Dodge,
    pub idle: Idle,
    pub clock_date: ClockDate,
    pub slim_w: f32,
    pub slim_h: f32,
    /// The closed island in its theme's colour, solid: what is behind it
    /// doesn't show through (the music's colour still does).
    pub solid: bool,
    /// How solid the island and the dock are, in percent, whatever the theme
    /// says (#150). Not there: as the theme has it.
    pub opacity: Option<f32>,
    /// The closed island stays a thin line while music plays too.
    pub music_line: bool,
    /// While music plays, the closed island is wider and shows the song's
    /// title and artist between the cover and the bars (#47).
    pub music_title: bool,
    /// Windows keeps a strip at the top free for the island, so maximised
    /// and snapped windows stop below it (#28).
    pub reserve: bool,
    /// Size of the closed idle clock, in percent (`100..=150`) (#62).
    pub clock_size: f32,
    /// A sign on the closed island while an app uses the microphone or the camera.
    pub in_use: bool,
    pub opens_on: FirstTab,
    /// Programs (file names) that count as games, besides those Windows knows.
    pub games: Vec<String>,
}

/// Bounds for `[island] clock_size` (percent).
pub const CLOCK_SIZE_MIN: f32 = 100.0;
pub const CLOCK_SIZE_MAX: f32 = 150.0;

impl IslandCfg {
    /// Scale factor for the closed idle clock pill (`1.0..=1.5`).
    pub fn clock_scale(&self) -> f32 {
        self.clock_size.clamp(CLOCK_SIZE_MIN, CLOCK_SIZE_MAX) / 100.0
    }
}

/// The closed island's size until it is changed (DIP).
pub const CLOSED_W: f32 = 200.0;
pub const CLOSED_H: f32 = 46.0;

impl Default for IslandCfg {
    fn default() -> Self {
        Self {
            shape: Shape::Floating,
            collapsed_w: CLOSED_W,
            collapsed_h: CLOSED_H,
            expanded_w: 560.0,
            expanded_h: 260.0,
            radius_collapsed: 23.0,
            radius_expanded: 28.0,
            top_offset: 8.0,
            collapse_delay_ms: 350,
            open_on: OpenOn::Hover,
            key: Hotkey::default(),
            // Longer, and pointing seems to do nothing.
            hover_delay_ms: 150,
            hide_in_fullscreen: true,
            fullscreen_clock: false,
            dodge: Dodge::Briefly,
            idle: Idle::Greeting,
            clock_date: ClockDate::Day,
            slim_w: 120.0,
            slim_h: 6.0,
            solid: false,
            opacity: None,
            music_line: false,
            music_title: true,
            reserve: false,
            clock_size: CLOCK_SIZE_MIN,
            in_use: true,
            opens_on: FirstTab::Home,
            games: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub backdrop: Backdrop,
    pub tint: Rgba,
    pub text: Rgba,
    pub subtext: Rgba,
    pub accent: Rgba,
    /// The user chose how solid it is: used as it is, even without a blur.
    #[serde(skip)]
    pub chosen: bool,
    /// Its glass is liquid (`render::liquid`).
    #[serde(skip)]
    pub liquid: Option<Liquid>,
    /// Behind its glass is the desktop's picture, whatever lies between
    /// (`render::wall`).
    #[serde(skip)]
    pub wall: bool,
}

/// How liquid glass is made.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Liquid {
    /// How solid, 0 to 1: from hardly there to tinted.
    pub strength: f32,
    /// Its edge is thick, like a lens; without it only a thin line.
    pub edge: bool,
}

/// What liquid glass is as solid as when nobody chose.
const LIQUID_STRENGTH: f32 = 0.5;

/// What glass is made as.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Behind {
    /// Frosted, as Smooth's: what is behind now is blurred.
    #[default]
    Live,
    /// Frosted over the desktop's picture, which is blurred once: the graphics
    /// card has the least to do.
    Wallpaper,
    /// One plain colour.
    Solid,
    /// Clear, with an edge like a lens.
    Liquid,
}

const ACCENT: Rgba = Rgba(0x2B, 0xE4, 0xEA, 0xFF);
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
const WHITE_DIM: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0x99);
/// Words on light glass.
const INK: Rgba = Rgba(0x16, 0x16, 0x1A, 0xFF);

impl Default for Theme {
    /// A dark glass theme; user themes fill missing fields from this.
    fn default() -> Self {
        Self {
            backdrop: Backdrop::Glass,
            // Smooth's: nearly black, and 62 % of it, or white words get lost
            // over a white window.
            tint: Rgba(0x14, 0x12, 0x18, 0x9E),
            text: WHITE,
            subtext: WHITE_DIM,
            accent: ACCENT,
            chosen: false,
            liquid: None,
            wall: false,
        }
    }
}

/// The least of `[island] opacity`: below it words get hard to read.
pub const OPACITY_MIN: f32 = 20.0;

impl Theme {
    /// Whether its words are light, so its glass is dark.
    pub fn is_dark(&self) -> bool {
        let c = self.text;
        c.0 as u32 * 3 + c.1 as u32 * 6 + c.2 as u32 > 1280
    }

    /// How solid it is, in percent, as the slider has it. Liquid glass has a measure
    /// of its own.
    pub fn opacity(&self) -> f32 {
        (self.liquid.map_or_else(|| palette::strength_of(self.tint.3, self.is_dark()), |l| l.strength) * 100.0).round()
    }

    /// The same colours, `percent` solid: all of it is one plain colour, less
    /// is glass, also for a theme that was plain.
    fn with_opacity(&self, percent: f32) -> Theme {
        let a = palette::alpha_of(percent.clamp(OPACITY_MIN, 100.0) / 100.0, self.is_dark());
        let backdrop = if a == 0xFF { Backdrop::Solid } else { Backdrop::Glass };
        Theme { backdrop, tint: Rgba(self.tint.0, self.tint.1, self.tint.2, a), chosen: true, ..self.clone() }
    }
}

/// Every tab, in the usual order.
pub const PANELS: [&str; 16] = [
    "home", "music", "search", "ai", "calendar", "todo", "notes", "widgets", "wallpapers", "tools", "shelf", "taskmgr", "screentime", "clipboard", "notifications", "controls",
];

/// Which tabs there were when `panels` was written.
pub const PANELS_VERSION: u32 = 3;

/// Tabs that came later, and with which version.
const LATER_PANELS: [(&str, u32); 5] = [("notes", 1), ("shelf", 1), ("screentime", 1), ("todo", 2), ("home", 3)];

/// `list` with the tab `name` after the one it usually comes after (or the
/// next one before that which is there).
pub fn with_panel(list: &[String], name: &str) -> Vec<String> {
    let mut out: Vec<String> = list.iter().filter(|p| p.as_str() != name).cloned().collect();
    let before = PANELS.iter().position(|p| *p == name).unwrap_or(PANELS.len());
    let at = PANELS[..before].iter().rev().find_map(|b| out.iter().position(|p| p == b)).map_or(0, |i| i + 1);
    out.insert(at, name.to_string());
    out
}

/// The theme that is dark or light as Windows is (`daylight`).
pub const AUTO_THEME: &str = "auto";

/// The theme whose colours come from the desktop's picture.
pub const WALLPAPER_THEME: &str = "wallpaper";

/// The usual glass (`palette`), in the hue of the accent.
pub const GLASS_THEMES: [&str; 3] = [AUTO_THEME, "glass", "light"];

/// Those colours, once the picture has been looked at.
static FROM_WALLPAPER: Mutex<Option<Theme>> = Mutex::new(None);

/// Keeps them for every config read from now on; whether they are new.
pub fn set_wallpaper_theme(t: Theme) -> bool {
    let mut kept = FROM_WALLPAPER.lock().unwrap_or_else(|e| e.into_inner());
    let new = kept.as_ref() != Some(&t);
    *kept = Some(t);
    new
}

fn wallpaper_theme() -> Theme {
    FROM_WALLPAPER.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

/// In the order Settings shows them.
fn builtin_themes() -> [(&'static str, Theme); 12] {
    let solid = |tint| Theme { backdrop: Backdrop::Solid, tint, ..Theme::default() };
    let glass = |(r, g, b), accent| Theme { tint: Rgba(r, g, b, 0xB8), accent, ..Theme::default() };
    // Smooth's, in the hue of the desktop's picture.
    let [dark, light] = [true, false].map(|dark| palette::glass(dark, palette::seed()));
    [
        (WALLPAPER_THEME, wallpaper_theme()),
        (AUTO_THEME, if daylight::is_light() { light.clone() } else { dark.clone() }),
        ("glass", dark),
        // Glass in greys only: no colour at all.
        ("mono", Theme { tint: Rgba(0x1C, 0x1C, 0x1E, 0xB8), accent: Rgba(0xE5, 0xE5, 0xEA, 0xFF), ..Theme::default() }),
        ("black", solid(Rgba(0x00, 0x00, 0x00, 0xFF))),
        ("graphite", solid(Rgba(0x2B, 0x2B, 0x2E, 0xFF))),
        ("light", light),
        ("ocean", glass((0x0B, 0x25, 0x3B), Rgba(0x66, 0xCC, 0xFF, 0xFF))),
        ("forest", glass((0x0F, 0x29, 0x1C), Rgba(0x83, 0xE3, 0xA2, 0xFF))),
        ("sunset", glass((0x35, 0x18, 0x14), Rgba(0xFF, 0xA5, 0x6E, 0xFF))),
        ("rose", glass((0x34, 0x13, 0x28), Rgba(0xFF, 0x98, 0xC8, 0xFF))),
        ("violet", glass((0x22, 0x18, 0x3A), Rgba(0xBE, 0xA6, 0xFF, 0xFF))),
    ]
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PopupsCfg {
    pub volume: bool,
    pub mic: bool,
    pub caps_lock: bool,
    pub brightness: bool,
    pub bluetooth: bool,
    /// A Bluetooth device went away (#74). Off at first: devices leave on
    /// every sleep.
    pub bluetooth_gone: bool,
    pub notifications: bool,
    /// A Wi-Fi network joined or left (#74). Off at first: waking from sleep
    /// leaves and joins it again.
    pub wifi: bool,
    pub duration_ms: u32,
    /// How long a notification stays, which takes longer to read.
    pub notification_ms: u32,
    /// An app has started to use the microphone or the camera.
    pub in_use: bool,
    /// What the agents in T3 Code are told of. Off at first: it reads that
    /// program's files all the time.
    pub agents: smooth_core::config::Agents,
}

impl Default for PopupsCfg {
    fn default() -> Self {
        Self { volume: true, mic: true, caps_lock: true, brightness: true, bluetooth: true, bluetooth_gone: false, notifications: true, wifi: false, duration_ms: 1500, notification_ms: 5000, in_use: false, agents: smooth_core::config::Agents::Off }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MusicCfg {
    /// Synced lyrics from LRCLIB. The only network feature; off by default.
    pub lyrics: bool,
    /// Show the current synced lyric line on the closed island while playing.
    pub closed_lyrics: bool,
    /// Keep lyrics visible over maximised windows.
    pub pin_closed_lyrics: bool,
    /// The island takes on the music's colour while it plays.
    pub tint: bool,
    /// The player the island follows when several have music: its
    /// AppUserModelID as Windows' media controls give it; "" = the one
    /// playing (#27).
    pub player: String,
    /// The buttons under the record show only the app icons, no names.
    pub icons_only: bool,
    /// The time between the cover and the bars on the closed island (#57).
    pub clock: bool,
    /// The bars on the closed island follow the sound, while they can be seen.
    /// Off: they only look alive.
    pub live_bars: bool,
    /// The wave, the line and the card in the colour of the album's cover.
    pub cover_colour: bool,
    /// A title too long for its place passes by.
    pub title_moves: bool,
}

impl Default for MusicCfg {
    fn default() -> Self {
        Self { lyrics: false, closed_lyrics: false, pin_closed_lyrics: false, tint: false, player: String::new(), icons_only: false, clock: false, live_bars: true, cover_colour: true, title_moves: true }
    }
}

/// The AI tab (#27): which of the well-known assistants it shows, and the
/// user's own, apps on this PC or websites.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AiCfg {
    /// Built-in assistants left out, by their id (`crate::ai::Link::id`): at first
    /// all but three.
    pub hidden: Vec<String>,
    /// Display order of tiles, by key (`Link::id` or `app:<target>`).
    pub order: Vec<String>,
    /// Added ones, after the built-in ones.
    pub apps: Vec<AiApp>,
}

impl Default for AiCfg {
    fn default() -> Self {
        Self { hidden: crate::ai::hidden_at_first(), order: Vec::new(), apps: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct AiApp {
    pub name: String,
    /// What opens: `https://…`, a program's path or `shell:AppsFolder\<id>`.
    pub target: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CalendarCfg {
    /// A note on the island shortly before a followed calendar's events.
    pub notes: bool,
    /// The closed island tells the next event in the hour before it.
    pub next_on_island: bool,
}

impl Default for CalendarCfg {
    fn default() -> Self {
        Self { notes: true, next_on_island: true }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipboardCfg {
    pub enabled: bool,
    pub max_items: usize,
    /// Also keep copies from password managers (masked, encrypted on disk).
    pub capture_private: bool,
    /// Clicking a card also pastes it into the app you were typing in.
    pub paste_on_click: bool,
    /// Programs (file names) whose copies aren't kept (#22).
    pub skip_apps: Vec<String>,
}

impl Default for ClipboardCfg {
    fn default() -> Self {
        Self { enabled: true, max_items: 200, capture_private: !crate::store::STORE, paste_on_click: true, skip_apps: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationsCfg {
    pub enabled: bool,
    pub muted_apps: Vec<String>,
    /// Pops up also for apps whose banners are off in Windows, so they
    /// show only on the island (#24).
    pub without_banners: bool,
    /// A login code in a message is offered to be copied.
    pub codes: bool,
    /// What the island says isn't said by Windows' banner too.
    pub once: bool,
}

impl Default for NotificationsCfg {
    fn default() -> Self {
        Self { enabled: true, muted_apps: Vec::new(), without_banners: false, codes: true, once: true }
    }
}

/// Where a dock down a side starts its icons (its length is the same).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VerticalAlign {
    /// Centred along the side, as a floating dock is.
    #[default]
    Centre,
    /// From the top: new apps are added below the last one.
    Top,
}

/// Which monitors get a taskbar (or its tray icons).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarMonitors {
    #[default]
    All,
    Primary,
}

/// Which screen edge the taskbar sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarEdge {
    /// The same edge as Windows' own taskbar.
    #[default]
    Auto,
    Bottom,
    Top,
    Left,
    Right,
}

/// When the dock tucks itself into its edge. (It always makes way for a
/// fullscreen app.)
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarHide {
    /// Never: maximised windows stop beside it.
    Off,
    /// While a window is maximised, or snapped under the dock.
    #[default]
    Maximized,
    /// While any window reaches the dock.
    Touched,
    /// Always, until the pointer calls it.
    Always,
}

/// What a click on the dock's battery opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BatteryOpens {
    /// The island's quick controls.
    #[default]
    Island,
    /// Windows' own quick settings.
    Windows,
}

/// Whose Start or Search a click on the dock's button opens (#336, #375).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Opens {
    #[default]
    Windows,
    /// The dock's own. Up to 2.0.0 the word was "pixelperch".
    #[serde(rename = "halong", alias = "pixelperch")]
    Own,
}

/// How long the dock is (#21).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarWidth {
    /// As long as what is on it.
    #[default]
    Fit,
    /// The screen's whole edge, flat, like Windows' taskbar.
    Full,
    /// Full while a window on its screen is maximised; fitted otherwise.
    Maximized,
}

/// When the dock has a quick settings button (#33).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum QuickButton {
    /// In the battery's place, on PCs without one.
    #[default]
    Auto,
    Always,
    Never,
}

impl QuickButton {
    pub fn shows(self, has_battery: bool) -> bool {
        match self {
            QuickButton::Auto => !has_battery,
            QuickButton::Always => true,
            QuickButton::Never => false,
        }
    }
}

/// The Start button's mark and its colours (#21).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StartLogo {
    /// Smooth's four drops, in two shades of the accent.
    #[default]
    Drops,
    /// Windows' logo in the accent colour.
    Accent,
    /// Windows' own blue.
    Windows,
}

/// How fast the dock moves: its springs, fades and growing icons.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarSpeed {
    Calm,
    #[default]
    Normal,
    Quick,
}

impl BarSpeed {
    /// How long its animations take next to the usual ones.
    pub fn pace(self) -> f32 {
        match self {
            BarSpeed::Calm => 1.5,
            BarSpeed::Normal => 1.0,
            BarSpeed::Quick => 0.6,
        }
    }
}

/// Which running apps each screen's dock shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarApps {
    #[default]
    All,
    /// All of them on the main screen, elsewhere those with a window there.
    Main,
    /// Only those with a window on that screen (and the pinned ones).
    Screen,
    /// Only those with a window on that screen, pinned or not.
    Open,
}

/// How the dock meets its screen edge.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarShape {
    /// Separate pieces of glass floating `gap` away from the edge: the apps, and
    /// what stands beside them.
    #[default]
    Islands,
    /// One rounded pill floating `gap` away from the edge.
    Island,
    /// Hangs flush from the edge with curved shoulders, like the island's notch.
    Notch,
}

impl BarShape {
    /// Joined to the screen's edge, with no gap.
    pub fn hangs(self) -> bool {
        self == BarShape::Notch
    }
}

/// Where what the dock opens shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarPanels {
    /// The island that was clicked grows, and the others make room.
    #[default]
    Grow,
    /// Beside the dock, which stays as it is.
    Float,
}

/// What a click on an app with several windows does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Several {
    /// The last one used comes, with the next click the one after it.
    #[default]
    Next,
    /// All of them are shown, to choose from.
    Choose,
}

/// What a click on the dock's clock opens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClockOpens {
    #[default]
    Home,
    /// Windows' own notifications and calendar.
    Windows,
}

/// What the dock's disk item tells.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BarDisk {
    /// How much room is left.
    #[default]
    Free,
    /// How busy it is.
    Activity,
}

/// What stands beside the apps. The tray icons and their "^" button move
/// together.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusItem {
    Tray,
    Mic,
    Network,
    Sound,
    Language,
    Battery,
    Quick,
    Clock,
    Memory,
    Cpu,
    Disk,
    Weather,
    Screentime,
    /// What is left of the AI plans.
    Limits,
    /// Only while an app uses the camera.
    Camera,
    /// How fast the network is.
    Traffic,
    GitHub,
    /// The next picture for the desktop.
    Wallpaper,
    /// Start and the apps themselves.
    Apps,
}

/// How many kinds of them there are.
pub const STATUS_ITEMS: usize = 19;

/// The apps, then as in Smooth the PC's load, the tray and Windows' own signs
/// with the time, and the AI plans.
pub const DEFAULT_STATUS_ORDER: [StatusItem; STATUS_ITEMS] = [
    StatusItem::Apps, StatusItem::Cpu, StatusItem::Memory, StatusItem::Disk, StatusItem::Traffic,
    StatusItem::Weather, StatusItem::Screentime, StatusItem::GitHub, StatusItem::Wallpaper,
    StatusItem::Tray, StatusItem::Camera, StatusItem::Mic, StatusItem::Language, StatusItem::Network,
    StatusItem::Sound, StatusItem::Quick, StatusItem::Battery, StatusItem::Clock, StatusItem::Limits,
];

/// Keep the first mention of each item, then fill in any left out. An order
/// that says nothing of the apps is from before they could be moved: they come
/// first.
pub fn normalize_status_order(configured: &[StatusItem]) -> Vec<StatusItem> {
    let mut order = Vec::with_capacity(DEFAULT_STATUS_ORDER.len());
    if !configured.contains(&StatusItem::Apps) {
        order.push(StatusItem::Apps);
    }
    for &item in configured.iter().chain(&DEFAULT_STATUS_ORDER) {
        if !order.contains(&item) {
            order.push(item);
        }
    }
    order
}

pub fn resolved_status_order(configured: &[StatusItem]) -> [StatusItem; STATUS_ITEMS] {
    normalize_status_order(configured).try_into().expect("each status item appears once")
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskbarCfg {
    /// Replace Windows' taskbar with ours (hides Windows' while on).
    pub enabled: bool,
    /// Draw our bars over Windows' taskbar without hiding it or taking over
    /// its jobs: for checking the look only.
    pub preview: bool,
    pub monitors: BarMonitors,
    pub shape: BarShape,
    pub edge: BarEdge,
    /// Off: the dock stays, and maximised windows stop beside it.
    pub autohide: bool,
    /// With `autohide` off: maximised windows fill the screen, and the dock
    /// floats over them.
    pub under: bool,
    /// When it hides, with `autohide` on.
    pub hide: BarHide,
    /// With `autohide` on: keep the dock out while an app on it has an
    /// unread notification or flashes for attention.
    pub show_on_notification: bool,
    pub apps: BarApps,
    /// Which screens show the tray icons and "^" button (#112).
    pub tray: BarMonitors,
    /// Less space between the status icons, without smaller icons.
    pub compact_status_icons: bool,
    /// Unread notifications counted on the app icons.
    pub badges: bool,
    /// Icons grow under the pointer.
    pub zoom: bool,
    /// The light square behind the icon under the pointer (#322).
    pub highlight: bool,
    /// How fast it moves.
    pub speed: BarSpeed,
    /// On a dock down a side: start its icons at the top or centre them.
    pub vertical_align: VerticalAlign,
    /// The Recycle Bin after the apps (#364).
    pub recycle_bin: bool,
    /// A thin strip at the end that shows the desktop.
    pub desktop: bool,
    /// The short line on that strip; it lights up under the pointer either way.
    pub desktop_line: bool,
    /// The button for Windows' search, after Start.
    pub search: bool,
    /// The microphone's button; a click opens its settings.
    pub mic: bool,
    /// The network's button; a click shows its speed.
    pub network: bool,
    /// The network's speed always shows beside its icon, not only on a click.
    pub net_speed: bool,
    /// The speaker's button; a click opens the volume, the wheel turns it (#37).
    pub sound: bool,
    /// The battery's icon and percentage; off, they leave the dock (#392).
    pub show_battery: bool,
    /// The quick settings button; a click does what the battery's does.
    pub quick: QuickButton,
    /// What a click on the battery opens.
    pub battery: BatteryOpens,
    /// The keyboard language, when there is more than one (#21).
    pub language: bool,
    /// What a Chinese, Japanese or Korean keyboard types now: its own
    /// letters or English (#274).
    pub ime: bool,
    /// The Start button's mark.
    pub start_logo: StartLogo,
    /// The Start button on the dock; off, the Windows key still opens Start (#40).
    pub start: bool,
    /// Whose Start opens, which has the search in it too.
    pub start_opens: Opens,
    /// No longer used: one panel is both. It may still stand in the file.
    pub search_opens: Opens,
    /// The dock's own Start and Search open with the Windows key and Win+S too.
    pub win_keys: bool,
    /// The dock's own Start has these pins (as `pinned`); absent: the dock's.
    pub start_pinned: Option<Vec<String>>,
    /// Fitted to its contents, or the screen's whole width (#21).
    pub width: BarWidth,
    /// The time and date on the dock too (the notch shows them when idle).
    pub clock: bool,
    /// The mouse wheel over the dock turns the volume.
    pub wheel_volume: bool,
    /// The middle button on an app closes its window, and doesn't open another (#403).
    pub middle_close: bool,
    /// Dock thickness in DIPs (32..=72): its height, or its width on a side edge.
    pub height: f32,
    /// Gap between the dock and the screen edge in DIPs (0..=24).
    pub gap: f32,
    /// The app icons' size in percent (60..=150).
    pub icons: f32,
    /// Pinned apps: paths or `shell:AppsFolder\<id>`. Absent until imported
    /// once from Windows' own pins.
    pub pinned: Option<Vec<String>>,
    /// Windows' own pins as the dock last saw them, so only pins made there
    /// since are added to the dock (#30).
    pub windows_pins: Option<Vec<String>>,
    /// The tray icons on the dock in the order they were dragged into (#34).
    pub tray_order: Vec<String>,
    /// Tray icons kept on the dock, or under "^", other than Windows has them
    /// (#399, `tray::choice_key`).
    pub tray_shown: Vec<String>,
    pub tray_hidden: Vec<String>,
    /// Items after the divider, before the Show desktop strip (#70).
    pub status_order: Vec<StatusItem>,
    /// The memory's ring and the processor's small chart.
    pub memory: bool,
    pub cpu: bool,
    /// Both on one island, not one each.
    pub load_together: bool,
    pub disk: bool,
    pub disk_shows: BarDisk,
    /// The weather at `[widgets] place`.
    pub weather: bool,
    pub screentime: bool,
    /// What is left of the AI plans (`[limits]`).
    pub limits: bool,
    /// A sign while an app uses the camera.
    pub camera: bool,
    /// An app's icon gives way when pressed, and hops until the app has opened.
    pub bounce: bool,
    /// Apps the dock leaves out, by the key of their button.
    pub hidden_apps: Vec<String>,
    /// Icons of one's own for apps: the button's key, and a picture or program.
    pub app_icons: BTreeMap<String, String>,
    pub panels: BarPanels,
    pub several: Several,
    /// What is under the pointer says its name.
    pub labels: bool,
    /// The "^" button for the tray icons that aren't on the dock.
    pub tray_arrow: bool,
    pub clock_opens: ClockOpens,
    /// How fast the network is, down and up, on an island of its own.
    pub traffic: bool,
    pub github: bool,
    /// A button for the next picture on the desktop.
    pub wallpaper: bool,
    /// What the dock's own Start lists below the pins.
    pub start_recent: bool,
    pub start_all_apps: bool,
}

impl Default for TaskbarCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            preview: false,
            monitors: BarMonitors::All,
            shape: BarShape::Islands,
            edge: BarEdge::Auto,
            autohide: true,
            under: false,
            hide: BarHide::Maximized,
            show_on_notification: false,
            apps: BarApps::All,
            tray: BarMonitors::Primary,
            compact_status_icons: false,
            badges: true,
            zoom: true,
            highlight: true,
            speed: BarSpeed::Normal,
            vertical_align: VerticalAlign::Centre,
            recycle_bin: false,
            desktop: false,
            desktop_line: true,
            search: false,
            mic: true,
            network: true,
            net_speed: false,
            sound: true,
            show_battery: true,
            quick: QuickButton::Auto,
            battery: BatteryOpens::Island,
            language: true,
            ime: false,
            start_logo: StartLogo::Drops,
            start: true,
            start_opens: Opens::Own,
            search_opens: Opens::Windows,
            win_keys: true,
            start_pinned: None,
            width: BarWidth::Fit,
            clock: true,
            wheel_volume: false,
            middle_close: false,
            height: 48.0,
            gap: 8.0,
            icons: 100.0,
            pinned: None,
            windows_pins: None,
            tray_order: Vec::new(),
            tray_shown: Vec::new(),
            tray_hidden: Vec::new(),
            status_order: Vec::new(),
            memory: true,
            cpu: true,
            load_together: true,
            disk: false,
            disk_shows: BarDisk::Free,
            weather: false,
            screentime: false,
            limits: true,
            camera: false,
            bounce: true,
            hidden_apps: Vec::new(),
            app_icons: BTreeMap::new(),
            panels: BarPanels::Grow,
            several: Several::Next,
            labels: true,
            tray_arrow: true,
            clock_opens: ClockOpens::Home,
            traffic: false,
            github: false,
            wallpaper: false,
            start_recent: true,
            start_all_apps: true,
        }
    }
}

/// Bounds for `[taskbar] icons` (percent).
pub const ICONS_MIN: f32 = 60.0;
pub const ICONS_MAX: f32 = 150.0;

impl TaskbarCfg {
    /// Whether maximised windows stop beside the dock: it stays, and isn't
    /// floated over them.
    pub fn keeps_room(&self) -> bool {
        self.hiding() == BarHide::Off && !self.under
    }

    pub fn hiding(&self) -> BarHide {
        if self.autohide { self.hide } else { BarHide::Off }
    }

    pub fn height_dip(&self) -> f32 {
        self.height.clamp(32.0, 72.0)
    }

    /// How large the app icons are drawn next to the usual size (0.6..=1.5).
    pub fn icon_scale(&self) -> f32 {
        self.icons.clamp(ICONS_MIN, ICONS_MAX) / 100.0
    }

    /// The space between the dock and its edge: none for a notch.
    pub fn gap_dip(&self) -> f32 {
        if self.shape.hangs() { 0.0 } else { self.gap.clamp(0.0, 24.0) }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskMgrCfg {
    pub rows: usize,
    pub sort: SortBy,
}

impl Default for TaskMgrCfg {
    fn default() -> Self {
        Self { rows: 8, sort: SortBy::Cpu }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TempUnit {
    /// As they do where the weather is.
    #[default]
    Auto,
    Celsius,
    Fahrenheit,
}

impl TempUnit {
    pub fn name(self) -> &'static str {
        match self {
            TempUnit::Auto => "auto",
            TempUnit::Celsius => "celsius",
            TempUnit::Fahrenheit => "fahrenheit",
        }
    }
}

/// How long screen time is kept. Longer than two weeks only for those who
/// chose it: the tab is on from the start.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
pub enum KeepTime {
    #[default]
    #[serde(rename = "2 weeks")]
    TwoWeeks,
    #[serde(rename = "3 months")]
    ThreeMonths,
    #[serde(rename = "1 year")]
    OneYear,
    /// This year and all of the one before it.
    #[serde(rename = "2 years")]
    TwoYears,
}

impl KeepTime {
    pub fn name(self) -> &'static str {
        match self {
            KeepTime::TwoWeeks => "2 weeks",
            KeepTime::ThreeMonths => "3 months",
            KeepTime::OneYear => "1 year",
            KeepTime::TwoYears => "2 years",
        }
    }

    /// In days, with today.
    pub const fn days(self) -> i64 {
        match self {
            KeepTime::TwoWeeks => 14,
            KeepTime::ThreeMonths => 92,
            KeepTime::OneYear => 366,
            KeepTime::TwoYears => 731,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenTimeCfg {
    pub keep: KeepTime,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WidgetsCfg {
    /// The town whose weather to show; none is asked for while empty.
    pub place: String,
    pub units: TempUnit,
    /// How long a time of focus is.
    pub focus_minutes: u32,
    /// No notifications meanwhile, Windows' own neither.
    pub focus_quiet: bool,
    /// The weather on the closed island too, asked for every half hour.
    pub on_island: bool,
    /// A page with what `github_user` does on GitHub.
    pub github: bool,
    pub github_user: String,
}

impl Default for WidgetsCfg {
    fn default() -> Self {
        Self { place: String::new(), units: TempUnit::Auto, focus_minutes: 25, focus_quiet: true, on_island: false, github: false, github_user: String::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct WallpapersCfg {
    /// Put a new picture on the desktop every day by itself.
    pub daily: bool,
    /// The section of the Wallpapers tab it comes from.
    pub from: Section,
    /// A folder of one's own with pictures, besides Pictures\Wallpapers.
    pub folder: String,
}

impl WallpapersCfg {
    /// Where a new picture comes from every day, if that is on.
    pub fn section(&self) -> Option<Section> {
        self.daily.then_some(self.from)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PreviewCfg {
    /// Space on a file in Explorer shows what is in it.
    pub enabled: bool,
}

impl Default for PreviewCfg {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// Where Search looks on the web.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    Google,
    DuckDuckGo,
    Bing,
    Brave,
}

impl Engine {
    pub fn name(self) -> &'static str {
        match self {
            Engine::Google => "Google",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::Bing => "Bing",
            Engine::Brave => "Brave",
        }
    }

    /// The page with its answers, up to the words, which follow encoded.
    pub fn page(self) -> &'static str {
        match self {
            Engine::Google => "https://www.google.com/search?q=",
            Engine::DuckDuckGo => "https://duckduckgo.com/?q=",
            Engine::Bing => "https://www.bing.com/search?q=",
            Engine::Brave => "https://search.brave.com/search?q=",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SearchCfg {
    /// Opens the Search tab from any app.
    pub key: Hotkey,
    /// Programs that open a new window from Search while they run, besides
    /// the well-known ones: `["notepad.exe"]`.
    pub new_window: Vec<String>,
    pub engine: Engine,
    /// Files too, from Windows' own index.
    pub files: bool,
}

impl Default for SearchCfg {
    fn default() -> Self {
        Self { key: Hotkey::parse("alt+space").unwrap_or_default(), new_window: Vec::new(), engine: Engine::Google, files: true }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScreenshotsCfg {
    /// Takes one from any app.
    pub key: Hotkey,
    /// Each one goes on the clipboard too, ready to paste.
    pub copy: bool,
    /// Each one waits on the island for a moment, to be dragged somewhere.
    pub wait: bool,
    /// For how long (2 to 60 seconds).
    pub wait_secs: f32,
}

impl ScreenshotsCfg {
    /// How long one waits.
    pub fn wait_ms(&self) -> u64 {
        (self.wait_secs.clamp(2.0, 60.0) * 1000.0) as u64
    }
}

/// What stands on the Home tab, and on the panel that grows out of the dock's
/// clock (`panels::HomePart`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HomeCfg {
    pub music: bool,
    pub timer: bool,
    /// What was copied last, and the files on the shelf.
    pub stash: bool,
    pub todo: bool,
    pub notifications: bool,
    pub calendar: bool,
}

impl Default for HomeCfg {
    fn default() -> Self {
        Self { music: true, timer: true, stash: true, todo: true, notifications: true, calendar: true }
    }
}

/// Keys of Windows that open ours instead. Each one goes on to Windows where
/// ours can't open just now. (Start's and Search's are `[taskbar] win_keys`.)
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct KeysCfg {
    /// Win+V: the Clipboard tab.
    pub clips: bool,
    /// Win+A: Quick Controls.
    pub quick: bool,
    /// Win+N: the Notifications tab.
    pub notifications: bool,
    /// Win+Ctrl+V: the volume of each app, and where the sound goes.
    pub sound: bool,
    /// Win+B: the dock's tray icons.
    pub tray: bool,
    /// Win and the comma: this program's Settings.
    pub settings: bool,
    /// Win+T: along the apps on the dock. Off at first: it is Windows' own then.
    pub apps: bool,
    /// Another key in the place of the Windows key, on a keyboard whose own is broken.
    pub win_from: WinFrom,
}

/// Which key stands in for the Windows key.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WinFrom {
    #[default]
    Off,
    RightAlt,
    LeftAlt,
    RightCtrl,
}

impl Default for KeysCfg {
    fn default() -> Self {
        Self { clips: true, quick: true, notifications: true, sound: true, tray: true, settings: true, apps: false, win_from: WinFrom::Off }
    }
}

impl Default for ScreenshotsCfg {
    fn default() -> Self {
        Self { key: Hotkey::parse("ctrl+printscreen").unwrap_or_default(), copy: true, wait: true, wait_secs: 6.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub general: General,
    pub island: IslandCfg,
    pub theme: String,
    pub themes: BTreeMap<String, Theme>,
    pub panels: Vec<String>,
    /// `PANELS_VERSION` when `panels` was written: tabs that came later are
    /// added to it, those left out on purpose aren't.
    pub panels_version: u32,
    pub popups: PopupsCfg,
    pub music: MusicCfg,
    pub calendar: CalendarCfg,
    pub clipboard: ClipboardCfg,
    pub notifications: NotificationsCfg,
    pub taskmgr: TaskMgrCfg,
    pub screentime: ScreenTimeCfg,
    pub taskbar: TaskbarCfg,
    pub widgets: WidgetsCfg,
    pub wallpapers: WallpapersCfg,
    pub search: SearchCfg,
    pub preview: PreviewCfg,
    pub screenshots: ScreenshotsCfg,
    pub ai: AiCfg,
    pub keys: KeysCfg,
    pub home: HomeCfg,
    /// What is read of the AI plans, and how it is shown. Nothing is read
    /// while nobody shows it: the dock's item, the AI tab, a warning.
    pub limits: smooth_core::config::Ai,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Self {
            general: General::default(),
            island: IslandCfg::default(),
            theme: AUTO_THEME.into(),
            themes: BTreeMap::new(),
            panels: PANELS.map(String::from).to_vec(),
            panels_version: 0,
            popups: PopupsCfg::default(),
            music: MusicCfg::default(),
            calendar: CalendarCfg::default(),
            clipboard: ClipboardCfg::default(),
            notifications: NotificationsCfg::default(),
            taskmgr: TaskMgrCfg::default(),
            screentime: ScreenTimeCfg::default(),
            taskbar: TaskbarCfg::default(),
            widgets: WidgetsCfg::default(),
            wallpapers: WallpapersCfg::default(),
            search: SearchCfg::default(),
            preview: PreviewCfg::default(),
            screenshots: ScreenshotsCfg::default(),
            ai: AiCfg::default(),
            keys: KeysCfg::default(),
            home: HomeCfg::default(),
            limits: smooth_core::config::Ai::default(),
        };
        c.add_builtin_themes();
        c
    }
}

impl Config {
    /// Adds built-in themes that the user hasn't overridden.
    fn add_builtin_themes(&mut self) {
        for (name, theme) in builtin_themes() {
            self.themes.entry(name.to_string()).or_insert(theme);
        }
    }

    /// Every theme's name: the built-in ones, then the user's own.
    pub fn theme_names(&self) -> Vec<&str> {
        let built_in = builtin_themes().map(|(n, _)| n);
        let own = self.themes.keys().map(String::as_str).filter(|n| !built_in.contains(n));
        built_in.into_iter().chain(own).collect()
    }

    /// Adds the tabs that are newer than the user's list of them.
    fn add_later_panels(&mut self) {
        if self.panels.is_empty() {
            return;
        }
        for (name, since) in LATER_PANELS {
            if since > self.panels_version && !self.panels.iter().any(|p| p.eq_ignore_ascii_case(name)) {
                self.panels = with_panel(&self.panels, name);
            }
        }
    }

    /// The selected theme, or `glass` when the name is unknown.
    pub fn active_theme(&self) -> &Theme {
        self.themes
            .get(&self.theme)
            .or_else(|| self.themes.get("glass"))
            // `add_builtin_themes` always inserts "glass", so this cannot fail.
            .expect("built-in glass theme is always present")
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ConfigError {
    pub line: Option<usize>,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(l) => write!(f, "config.toml line {l}: {}", self.message),
            None => write!(f, "config.toml: {}", self.message),
        }
    }
}

/// Parses config text. Missing keys take defaults; built-in themes are always present.
pub fn parse(text: &str) -> Result<Config, ConfigError> {
    let cfg: Config = toml::from_str(text).map_err(|e| ConfigError { line: line_of(&e, text), message: e.message().to_string() })?;
    Ok(finish(cfg, text))
}

fn line_of(e: &toml::de::Error, text: &str) -> Option<usize> {
    e.span().map(|s| text.as_bytes()[..s.start.min(text.len())].iter().filter(|b| **b == b'\n').count() + 1)
}

/// What the keys of `text` say, together with what isn't written in it.
fn finish(mut cfg: Config, text: &str) -> Config {
    cfg.add_builtin_themes();
    accent::apply(&mut cfg, text);
    if let Some(percent) = cfg.island.opacity {
        cfg.themes = cfg.themes.iter().map(|(name, t)| (name.clone(), t.with_opacity(percent))).collect();
    }
    let liquid = Liquid { strength: cfg.island.opacity.map_or(LIQUID_STRENGTH, |p| p.clamp(OPACITY_MIN, 100.0) / 100.0), edge: cfg.general.glass_edge };
    let glass = cfg.general.glass;
    // What is one plain colour stays so.
    for t in cfg.themes.values_mut().filter(|t| t.backdrop == Backdrop::Glass) {
        match glass {
            Behind::Live => {}
            Behind::Wallpaper => t.wall = true,
            Behind::Solid => (t.backdrop, t.tint.3) = (Backdrop::Solid, 0xFF),
            Behind::Liquid => t.liquid = Some(liquid),
        }
    }
    cfg.add_later_panels();
    from_before(&mut cfg, &toml::from_str(text).unwrap_or_default());
    cfg
}

/// What settings from an earlier version meant, where what isn't written means
/// something else by now.
fn from_before(cfg: &mut Config, all: &toml::Table) {
    let says = |table: &str, key: &str| all.get(table).and_then(|t| t.get(key)).is_some();
    // Before there was a first window somebody has used the program already. No
    // text at all is a new start.
    if !all.is_empty() && !says("general", "welcomed") {
        cfg.general.welcomed = true;
    }
}

/// What can be used of a config text with mistakes in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub cfg: Config,
    /// What was left out, by name: `taskbar.enabled`, or `line 3` where no
    /// name can be read. Empty: there was no mistake.
    pub left_out: Vec<String>,
}

/// As `parse`, but a mistake costs only its own value: one slip must not take
/// the dock away. `None` when too little of it can be read.
pub fn parse_kept(text: &str) -> Option<Kept> {
    let (text, mut left_out) = without_broken_lines(text)?;
    let mut good = good_parts(text.parse().ok()?, &mut Vec::new(), &mut left_out);
    // How long was chosen isn't known: no screen time goes until it is.
    let unsure = |k: &String| k == "screentime" || k.starts_with("screentime.") || k.starts_with(LINE);
    if left_out.iter().any(unsure) && !good.get("screentime").is_some_and(|s| s.get("keep").is_some()) {
        let keep = toml::Table::from_iter([("keep".to_string(), KeepTime::TwoYears.name().into())]);
        good.insert("screentime".into(), keep.into());
    }
    let cfg = toml::Value::Table(good).try_into().ok()?;
    Some(Kept { cfg: finish(cfg, &text), left_out })
}

/// As `parse`, for a text that takes the place of `before`: mistakes that were
/// in that one too have been told, and cost only their own values. A new one is
/// an error, and so is a text that is no TOML.
pub fn parse_beside(text: &str, before: &str) -> Result<Config, ConfigError> {
    parse(text).or_else(|e| {
        let is_toml = |t: &str| t.parse::<toml::Table>().is_ok();
        let (true, true, Some(now), Some(then)) = (is_toml(text), is_toml(before), parse_kept(text), parse_kept(before)) else { return Err(e) };
        if now.left_out.iter().all(|k| then.left_out.contains(k)) { Ok(now.cfg) } else { Err(e) }
    })
}

/// The tables of a config text as they are written, without the lines that are
/// no TOML. Whether the values are any good isn't looked at.
pub fn readable(text: &str) -> toml::Table {
    without_broken_lines(text).and_then(|(t, _)| t.parse().ok()).unwrap_or_default()
}

/// So many lines may be no TOML at all.
const MOST_BROKEN: usize = 20;
const LINE: &str = "line ";

/// `text` with the lines that are no TOML made empty, and what stood there. A
/// line that should have begun a table takes its keys along: they would end up
/// in the one before it.
fn without_broken_lines(text: &str) -> Option<(String, Vec<String>)> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    let mut left_out = Vec::new();
    for _ in 0..=MOST_BROKEN {
        let now = lines.join("\n");
        let Err(e) = now.parse::<toml::Table>() else { return Some((now, left_out)) };
        let told = line_of(&e, &now)?.min(lines.len());
        // One that is never closed shows only at the end.
        let at = lines[..told].iter().rposition(|l| !l.trim().is_empty())?;
        left_out.push(name_of(&lines, at));
        let begins = |l: &str| l.trim_start().starts_with('[');
        let end = if begins(lines[at]) { lines[at + 1..].iter().position(|l| begins(l)).map_or(lines.len(), |n| at + 1 + n) } else { at + 1 };
        lines[at..end].fill("");
    }
    None
}

/// The key set in line `at`, with its table.
fn name_of(lines: &[&str], at: usize) -> String {
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    let key = lines[at].split_once('=').map(|(k, _)| k.trim()).filter(|k| plain(k));
    let table = lines[..at].iter().rev().find_map(|l| l.trim_start().strip_prefix('[')?.split_once(']').map(|(t, _)| t.trim()));
    match (key, table) {
        (Some(k), None) => k.into(),
        (Some(k), Some(t)) if plain(t) => format!("{t}.{k}"),
        _ => format!("{LINE}{}", at + 1),
    }
}

/// What of `all` the config understands. `path`: the tables it is in.
fn good_parts(all: toml::Table, path: &mut Vec<String>, left_out: &mut Vec<String>) -> toml::Table {
    use toml::Value;
    let mut good = toml::Table::new();
    for (key, value) in all {
        path.push(key.clone());
        let kept = match value {
            v if understood(path, &v) => Some(v),
            // A table we know, with something wrong in it.
            Value::Table(t) if understood(path, &toml::Table::new().into()) => Some(good_parts(t, path, left_out).into()),
            Value::Array(list) if understood(path, &Value::Array(Vec::new())) => {
                left_out.push(path.join("."));
                Some(Value::Array(list.into_iter().filter(|v| understood(path, &Value::Array(vec![v.clone()]))).collect()))
            }
            _ => {
                left_out.push(path.join("."));
                None
            }
        };
        good.extend(kept.map(|v| (key, v)));
        path.pop();
    }
    good
}

/// Whether the config takes this value at this place.
fn understood(path: &[String], value: &toml::Value) -> bool {
    let whole = path.iter().rev().fold(value.clone(), |v, key| toml::Table::from_iter([(key.clone(), v)]).into());
    whole.try_into::<Config>().is_ok()
}

/// What is said of a text whose first mistake is `e`.
pub fn told(e: ConfigError, left_out: &[String]) -> ConfigError {
    let not_used = match left_out {
        [] => return e,
        [one] => format!("{one} is not used"),
        [first @ .., last] => format!("{} and {last} are not used", first.join(", ")),
    };
    ConfigError { message: format!("{not_used}: {}", e.message), ..e }
}

/// `<dir of current exe>\data`, created if missing. Never under %APPDATA%,
/// except for the copy from the Store, which has its own folder there. A copy
/// for trying things was told where (`trial`).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = crate::trial::home() {
        let _ = std::fs::create_dir_all(dir);
        return dir.into();
    }
    // Windows made that one; after an uninstall it must not come back.
    if let Some(dir) = crate::store::folder() {
        return dir;
    }
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("data")));
    let dir = beside.unwrap_or_else(|| PathBuf::from("data"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

/// Holds the live config; a failed reload keeps the last good one.
pub struct ConfigHolder {
    pub current: Config,
}

impl ConfigHolder {
    /// `before`: the text read before this one (see `parse_beside`).
    pub fn reload(&mut self, text: &str, before: &str) -> Result<(), ConfigError> {
        self.current = parse_beside(text, before)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_opacity_goes_for_every_theme_and_keeps_its_colours() {
        let plain = parse("theme = \"black\"").unwrap();
        assert_eq!((plain.active_theme().opacity(), plain.active_theme().chosen), (100.0, false));
        let c = parse("theme = \"black\"\n[island]\nopacity = 60").unwrap();
        // A plain theme becomes see-through; its colour stays.
        assert_eq!((c.active_theme().backdrop, c.active_theme().tint), (Backdrop::Glass, Rgba(0, 0, 0, 153)));
        assert!(c.themes.values().all(|t| t.opacity() == 60.0 && t.chosen));
        // All of it: one plain colour, with nothing to blur behind it.
        assert_eq!(parse("[island]\nopacity = 100").unwrap().active_theme().backdrop, Backdrop::Solid);
        // Never so little that the words can't be read.
        assert_eq!(parse("[island]\nopacity = 0").unwrap().active_theme().opacity(), OPACITY_MIN);
    }

    #[test]
    fn liquid_glass_is_as_solid_as_the_slider_says_and_plain_colours_stay_plain() {
        assert_eq!(parse("").unwrap().active_theme().liquid, None);
        let c = parse("[general]\nglass = \"liquid\"\nglass_edge = false\n[island]\nopacity = 30").unwrap();
        assert_eq!(c.active_theme().liquid, Some(Liquid { strength: 0.3, edge: false }));
        let c = parse("[general]\nglass = \"liquid\"").unwrap();
        assert_eq!(c.active_theme().liquid, Some(Liquid { strength: LIQUID_STRENGTH, edge: true }));
        assert_eq!(c.active_theme().opacity(), 50.0, "the slider stands where the glass is");
        assert_eq!(parse("[general]\nglass = \"liquid\"\n[island]\nopacity = 100").unwrap().active_theme().liquid, None);
    }

    #[test]
    fn taskbar_defaults_off_48_all_monitors_not_imported() {
        let t = Config::default().taskbar;
        assert!(!t.enabled && !t.preview);
        assert_eq!((t.monitors, t.edge, t.height, t.pinned.clone()), (BarMonitors::All, BarEdge::Auto, 48.0, None));
    }

    #[test]
    fn an_empty_status_order_keeps_the_usual_dock_order() {
        for text in ["", "[taskbar]\nstatus_order = []"] {
            let order = parse(text).unwrap().taskbar.status_order;
            assert!(order.is_empty());
            assert_eq!(resolved_status_order(&order), DEFAULT_STATUS_ORDER);
        }
    }

    /// The apps, `first`, then the others as usual.
    fn then_the_rest(first: &[StatusItem]) -> Vec<StatusItem> {
        let apps = [StatusItem::Apps];
        apps.iter().chain(first).copied().chain(DEFAULT_STATUS_ORDER.into_iter().filter(|i| *i != StatusItem::Apps && !first.contains(i))).collect()
    }

    #[test]
    fn the_apps_stand_first_until_they_are_moved() {
        use StatusItem::*;
        assert_eq!(DEFAULT_STATUS_ORDER[0], Apps);
        let order = normalize_status_order(&parse("[taskbar]\nstatus_order = ['cpu', 'apps', 'clock']").unwrap().taskbar.status_order);
        assert_eq!(order[..3], [Cpu, Apps, Clock]);
        assert_eq!(order.len(), STATUS_ITEMS);
    }

    #[test]
    fn every_status_item_has_its_place_and_a_name() {
        for i in DEFAULT_STATUS_ORDER {
            assert_eq!(DEFAULT_STATUS_ORDER.iter().filter(|j| **j == i).count(), 1, "{i:?}");
            let name = format!("{i:?}").to_lowercase();
            assert_eq!(parse(&format!("[taskbar]\nstatus_order = ['{name}']")).unwrap().taskbar.status_order, [i]);
        }
    }

    #[test]
    fn the_dock_accepts_a_new_order_for_all_its_status_items() {
        use StatusItem::*;
        let t = parse("[taskbar]\nstatus_order = ['clock', 'sound', 'network', 'battery', 'mic', 'tray', 'quick', 'language']").unwrap().taskbar;
        let order = [Clock, Sound, Network, Battery, Mic, Tray, Quick, Language];
        assert_eq!(t.status_order, order);
        // A list from before there were more of them.
        assert_eq!(resolved_status_order(&t.status_order).to_vec(), then_the_rest(&order));
    }

    #[test]
    fn a_repeated_status_item_keeps_its_first_place() {
        use StatusItem::*;
        let t = parse("[taskbar]\nstatus_order = ['sound', 'clock', 'sound', 'tray', 'clock']").unwrap().taskbar;
        assert_eq!(normalize_status_order(&t.status_order), then_the_rest(&[Sound, Clock, Tray]));
    }

    #[test]
    fn missing_status_items_follow_in_their_usual_order() {
        use StatusItem::*;
        let t = parse("[taskbar]\nstatus_order = ['battery', 'network']").unwrap().taskbar;
        assert_eq!(normalize_status_order(&t.status_order), then_the_rest(&[Battery, Network]));
    }

    #[test]
    fn an_unknown_status_item_is_rejected() {
        assert!(parse("[taskbar]\nstatus_order = ['clock', 'unknown']").is_err());
    }

    #[test]
    fn an_island_dock_gap_defaults_to_8_and_is_clamped() {
        let island = TaskbarCfg { shape: BarShape::Island, ..TaskbarCfg::default() };
        assert_eq!(island.gap_dip(), 8.0);
        assert_eq!(TaskbarCfg { gap: 99.0, ..island }.gap_dip(), 24.0);
    }

    #[test]
    fn the_dock_is_separate_islands_until_chosen_otherwise() {
        let t = TaskbarCfg::default();
        assert_eq!((t.shape, t.gap_dip()), (BarShape::Islands, 8.0));
        for (name, shape, gap) in [("islands", BarShape::Islands, 8.0), ("island", BarShape::Island, 8.0), ("notch", BarShape::Notch, 0.0)] {
            let t = parse(&format!("[taskbar]\nshape = \"{name}\"\n")).unwrap().taskbar;
            assert_eq!((t.shape, t.gap_dip(), t.shape.hangs()), (shape, gap, gap == 0.0));
        }
    }

    #[test]
    fn the_dock_shows_the_load_the_time_and_the_ai_plans_once_it_is_on() {
        let t = TaskbarCfg::default();
        assert!(!t.enabled);
        assert!(t.memory && t.cpu && t.limits && t.clock);
        // The rest that would read something all the time is asked for.
        assert!(!t.disk && !t.weather && !t.screentime && !t.camera && !t.traffic && !t.github && !t.wallpaper);
        let d = Config::default();
        assert!(d.island.in_use && !d.popups.in_use && !d.widgets.on_island && !d.widgets.github);
        assert_eq!(d.popups.agents, smooth_core::config::Agents::Off);
    }

    #[test]
    fn keys_of_later_parts_are_understood() {
        let c = parse(
            "theme = \"auto\"\n[general]\nmovement = \"calm\"\nsize = \"larger\"\naccent = \"#7AA2F7\"\n[keys]\nclips = false\n\
             [limits]\nclaude = false\ncount = \"used\"\naccounts = { codex = \"hidden\" }\n[popups]\nagents = \"needed\"\n\
             [taskbar]\nhide = \"touched\"\ndisk_shows = \"activity\"\nhidden_apps = [\"a\"]\napp_icons = { b = \"b.ico\" }\n\
             [search]\nengine = \"duckduckgo\"\n[screenshots]\nwait_secs = 1\n[wallpapers]\nfolder = 'D:\\Pictures'\n",
        )
        .unwrap();
        assert_eq!((c.general.movement, c.general.size.factor(), c.general.accent), (Movement::Calm, 1.3, Some(Rgba(0x7A, 0xA2, 0xF7, 0xFF))));
        assert!(!c.keys.clips && c.keys.quick && !c.limits.claude && c.limits.codex);
        assert_eq!((c.limits.shown(0.25), c.limits.accounts["codex"]), (0.25, smooth_core::config::Seat::Hidden));
        assert_eq!(c.popups.agents, smooth_core::config::Agents::Needed);
        assert_eq!((c.taskbar.hiding(), c.taskbar.disk_shows, c.taskbar.app_icons["b"].as_str()), (BarHide::Touched, BarDisk::Activity, "b.ico"));
        assert_eq!((c.search.engine.name(), c.screenshots.wait_ms(), c.wallpapers.folder.as_str()), ("DuckDuckGo", 2000, "D:\\Pictures"));
        // It has no colours of its own yet.
        assert_eq!((c.theme.as_str(), c.active_theme().backdrop), (AUTO_THEME, Backdrop::Glass));
        // Mistakes are still said.
        assert!(parse("[keys]\nclip = true").is_err() && parse("[limits]\nwarning = true").is_err());
    }

    #[test]
    fn the_dock_hides_over_maximised_windows_by_default() {
        assert_eq!(TaskbarCfg::default().hiding(), BarHide::Maximized);
        let hiding = |text: &str| parse(text).unwrap().taskbar.hiding();
        assert_eq!(hiding("[taskbar]\nhide = \"always\"\n"), BarHide::Always);
        assert_eq!(hiding("[taskbar]\nautohide = false\nhide = \"always\"\n"), BarHide::Off);
    }

    #[test]
    fn edge_parses_and_defaults_to_auto() {
        assert_eq!(TaskbarCfg::default().edge, BarEdge::Auto);
        assert_eq!(parse("[taskbar]\nedge = \"left\"\n").unwrap().taskbar.edge, BarEdge::Left);
    }

    #[test]
    fn the_dock_fits_its_apps_until_chosen_otherwise() {
        assert_eq!(TaskbarCfg::default().width, BarWidth::Fit);
        for (text, w) in [("fit", BarWidth::Fit), ("full", BarWidth::Full), ("maximized", BarWidth::Maximized)] {
            assert_eq!(parse(&format!("[taskbar]\nwidth = \"{text}\"\n")).unwrap().taskbar.width, w);
        }
    }

    #[test]
    fn the_keyboard_language_shows_and_start_has_smooths_mark_until_chosen() {
        let t = TaskbarCfg::default();
        assert!(t.language);
        assert_eq!(t.start_logo, StartLogo::Drops);
        assert_eq!(parse("[taskbar]\nstart_logo = \"accent\"").unwrap().taskbar.start_logo, StartLogo::Accent);
        let c = parse("[taskbar]\nlanguage = false\nstart_logo = \"windows\"\n").unwrap();
        assert!(!c.taskbar.language);
        assert_eq!(c.taskbar.start_logo, StartLogo::Windows);
    }

    #[test]
    fn screen_time_is_kept_for_two_weeks_until_chosen() {
        assert_eq!(parse("").unwrap().screentime.keep, KeepTime::TwoWeeks);
        assert_eq!(parse("[screentime]").unwrap().screentime.keep, KeepTime::TwoWeeks);
        for k in [KeepTime::TwoWeeks, KeepTime::ThreeMonths, KeepTime::OneYear, KeepTime::TwoYears] {
            assert_eq!(parse(&format!("[screentime]\nkeep = \"{}\"", k.name())).unwrap().screentime.keep, k);
        }
        // Never less than the file of the last days holds.
        assert_eq!(KeepTime::TwoWeeks.days(), crate::screentime::RECENT);
    }

    #[test]
    fn wifi_popups_are_off_until_chosen() {
        // Waking from sleep drops and finds the network again: two popups.
        assert!(!PopupsCfg::default().wifi);
        assert!(PopupsCfg::default().bluetooth);
        // A device going away is new (#74): asked for, not given to everyone.
        assert!(!PopupsCfg::default().bluetooth_gone);
    }

    #[test]
    fn the_clock_beside_the_music_is_off_until_chosen() {
        assert!(!MusicCfg::default().clock);
        assert!(parse("[music]
clock = true
").unwrap().music.clock);
    }

    #[test]
    fn the_music_colour_on_the_island_is_off_until_chosen() {
        assert!(!MusicCfg::default().tint);
        assert!(parse("[music]
tint = true
").unwrap().music.tint);
    }

    #[test]
    fn the_recycle_bin_is_on_the_dock_only_when_asked_for() {
        assert!(!TaskbarCfg::default().recycle_bin);
        assert!(parse("[taskbar]\nrecycle_bin = true").unwrap().taskbar.recycle_bin);
    }

    #[test]
    fn the_docks_speed_and_show_desktop_are_read() {
        let d = TaskbarCfg::default();
        assert_eq!((d.speed, d.desktop), (BarSpeed::Normal, false));
        let c = parse("[taskbar]
speed = \"calm\"
desktop = true
").unwrap();
        assert_eq!((c.taskbar.speed, c.taskbar.desktop), (BarSpeed::Calm, true));
        assert_eq!(parse("[taskbar]
speed = \"quick\"
").unwrap().taskbar.speed, BarSpeed::Quick);
        assert!(BarSpeed::Calm.pace() > BarSpeed::Normal.pace() && BarSpeed::Normal.pace() > BarSpeed::Quick.pace());
        assert_eq!(BarSpeed::Normal.pace(), 1.0);
    }

    #[test]
    fn the_quick_settings_button_takes_the_place_of_a_missing_battery_unless_told() {
        let t = parse("").unwrap().taskbar;
        assert_eq!(t.quick, QuickButton::Auto);
        assert_eq!((QuickButton::Auto.shows(true), QuickButton::Auto.shows(false)), (false, true));
        assert_eq!((QuickButton::Always.shows(true), QuickButton::Never.shows(false)), (true, false));
        let always = parse("[taskbar]\nquick = \"always\"\n").unwrap().taskbar;
        assert_eq!(always.quick, QuickButton::Always);
    }

    #[test]
    fn taskbar_section_parses() {
        let c = parse("[taskbar]\nenabled = true\nmonitors = \"primary\"\ngap = 4\nheight = 100\npinned = ['C:\\x.exe']\n").unwrap();
        assert!(c.taskbar.enabled);
        assert_eq!((c.taskbar.monitors, c.taskbar.gap), (BarMonitors::Primary, 4.0));
        assert_eq!(c.taskbar.height_dip(), 72.0);
        assert_eq!(c.taskbar.pinned, Some(vec!["C:\\x.exe".to_string()]));
    }

    #[test]
    fn the_new_dock_and_island_options_default_to_todays_look() {
        let d = parse("").unwrap();
        assert!(d.taskbar.desktop_line, "Show desktop keeps its line");
        assert!(!d.taskbar.under, "maximised windows stop beside a dock that stays");
        assert!(!d.taskbar.wheel_volume, "the wheel over the dock does nothing");
        assert!(!d.taskbar.middle_close, "the middle button opens another window");
        assert!(parse("[taskbar]\nmiddle_close = true").unwrap().taskbar.middle_close);
        assert!(!d.island.music_line, "music shows on the closed island");
        let c = parse("[taskbar]\ndesktop_line = false\nunder = true\nwheel_volume = true\n[island]\nmusic_line = true").unwrap();
        assert!(!c.taskbar.desktop_line && c.taskbar.under && c.taskbar.wheel_volume && c.island.music_line);
    }

    #[test]
    fn only_a_dock_that_stays_and_is_not_floated_over_keeps_room() {
        let room = |toml: &str| parse(toml).unwrap().taskbar.keeps_room();
        assert!(!room(""), "auto-hide gives windows the whole screen");
        assert!(room("[taskbar]\nautohide = false"));
        assert!(!room("[taskbar]\nautohide = false\nunder = true"));
    }

    #[test]
    fn the_dock_shows_the_battery_until_it_is_turned_off() {
        assert!(parse("").unwrap().taskbar.show_battery);
        assert!(!parse("[taskbar]\nshow_battery = false").unwrap().taskbar.show_battery);
    }

    #[test]
    fn the_battery_opens_the_island_unless_windows_is_chosen() {
        assert_eq!(parse("").unwrap().taskbar.battery, BatteryOpens::Island);
        assert_eq!(parse("[taskbar]\nbattery = \"windows\"").unwrap().taskbar.battery, BatteryOpens::Windows);
    }

    #[test]
    fn the_tray_icon_shows_until_it_is_turned_off() {
        assert!(parse("").unwrap().general.show_tray_icon);
        assert!(!parse("[general]\nshow_tray_icon = false\n").unwrap().general.show_tray_icon);
    }

    #[test]
    fn taskbar_vertical_align_defaults_to_centre_and_parses_top() {
        assert_eq!(parse("").unwrap().taskbar.vertical_align, VerticalAlign::Centre);
        assert_eq!(parse("[taskbar]\nvertical_align = \"top\"\n").unwrap().taskbar.vertical_align, VerticalAlign::Top);
    }

    #[test]
    fn compact_status_icons_are_off_until_enabled() {
        assert!(!parse("").unwrap().taskbar.compact_status_icons);
        assert!(!parse("[taskbar]\ncompact_status_icons = false").unwrap().taskbar.compact_status_icons);
        assert!(parse("[taskbar]\ncompact_status_icons = true").unwrap().taskbar.compact_status_icons);
    }

    #[test]
    fn taskbar_tray_defaults_to_primary_and_parses_all() {
        assert_eq!(parse("").unwrap().taskbar.tray, BarMonitors::Primary);
        assert_eq!(parse("[taskbar]\ntray = \"all\"\n").unwrap().taskbar.tray, BarMonitors::All);
        assert_eq!(parse("[taskbar]\ntray = \"primary\"\n").unwrap().taskbar.tray, BarMonitors::Primary);
    }

    #[test]
    fn the_language_follows_windows_unless_chosen() {
        assert_eq!(parse("").unwrap().general.language, "system");
        assert_eq!(parse("[general]\nlanguage = \"pt-BR\"").unwrap().general.language, "pt-BR");
        // A language we don't have isn't an error: it follows Windows.
        let odd = parse("[general]\nlanguage = \"tlh\"").expect("unknown language still loads");
        assert_eq!(crate::i18n::resolve(&odd.general.language, "ja-JP"), crate::i18n::Lang::Ja);
        assert!(parse("[general]\nlanguage = 3").is_err());
    }

    #[test]
    fn empty_text_gives_defaults() {
        let c = parse("").unwrap();
        assert_eq!(c.panels, PANELS);
        // (Its colours can change in between, with what Windows says.)
        assert_eq!((c.theme.as_str(), &c), (AUTO_THEME, &Config { themes: c.themes.clone(), ..Config::default() }));
        assert!(!c.music.lyrics);
        assert_eq!(c.clipboard.max_items, 200);
        assert_eq!(c.island.collapsed_w, 200.0);
        assert_eq!(c.island.shape, Shape::Floating);
        assert!(c.island.music_title);
        assert_eq!(parse("[island]\nshape = \"hanging\"").unwrap().island.shape, Shape::Hanging);
    }

    #[test]
    fn new_tabs_join_an_older_list_once() {
        let panels = |text: &str| parse(text).unwrap().panels;
        assert_eq!(panels("panels = [\"controls\", \"calendar\", \"clipboard\"]"), ["home", "controls", "calendar", "todo", "notes", "shelf", "screentime", "clipboard"]);
        assert_eq!(panels("panels = [\"music\", \"tools\"]"), ["home", "music", "todo", "notes", "tools", "shelf", "screentime"]);
        assert_eq!(panels("panels = [\"music\", \"tools\"]\npanels_version = 1"), ["home", "music", "todo", "tools"]);
        assert_eq!(panels("panels = [\"music\", \"tools\"]\npanels_version = 2"), ["home", "music", "tools"]);
        assert_eq!(panels("panels = [\"music\", \"tools\"]\npanels_version = 3"), ["music", "tools"]);
    }

    #[test]
    fn user_theme_overrides_builtin_and_builtins_remain() {
        let c = parse("[themes.black]\nbackdrop=\"solid\"\ntint=\"#101010\"").unwrap();
        assert_eq!(c.themes["black"].tint, Rgba(0x10, 0x10, 0x10, 0xFF));
        assert!(c.themes.contains_key("glass"));
    }

    #[test]
    fn themes_are_listed_built_in_ones_first() {
        let c = parse("[themes.aqua]\ntint=\"#101010\"").unwrap();
        let names = c.theme_names();
        assert_eq!((names[0], names[1], names[2], *names.last().unwrap()), ("wallpaper", "auto", "glass", "aqua"));
        assert_eq!(names.len(), c.themes.len());
        assert_eq!(parse("theme = \"ocean\"").unwrap().active_theme().accent, Rgba(0x66, 0xCC, 0xFF, 0xFF));
    }

    /// How well `ink` can be read on `tint` over a window of the colour `behind`:
    /// the contrast as it is usually counted.
    fn read_over(ink: Rgba, tint: Rgba, behind: u8) -> f32 {
        let over = |top: f32, below: f32, a: u8| below + (top - below) * f32::from(a) / 255.0;
        let light = |c: [f32; 3]| {
            let lin = |v: f32| if v / 255.0 <= 0.04045 { v / 255.0 / 12.92 } else { ((v / 255.0 + 0.055) / 1.055).powf(2.4) };
            0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
        };
        let glass = [tint.0, tint.1, tint.2].map(|v| over(f32::from(v), f32::from(behind), tint.3));
        let words: [f32; 3] = std::array::from_fn(|i| over(f32::from([ink.0, ink.1, ink.2][i]), glass[i], ink.3));
        let (a, b) = (light(words) + 0.05, light(glass) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn words_can_be_read_on_the_usual_glass_whatever_is_behind_it() {
        let c = parse("").unwrap();
        for (name, behind) in [("glass", 0xFF), ("glass", 0x00), ("light", 0x00), ("light", 0xFF)] {
            let t = &c.themes[name];
            // Its thinnest part, over the worst window there is.
            assert!(read_over(t.text, t.tint, behind) >= 4.5, "{name} over {behind}: {}", read_over(t.text, t.tint, behind));
        }
        // As solid as Smooth's, which counts light glass in its own way.
        assert_eq!([c.themes["glass"].opacity(), c.themes["light"].opacity()], [62.0, 62.0]);
    }

    #[test]
    fn unknown_key_is_error_with_line() {
        let e = parse("theme = \"glass\"\ntheem = \"x\"").unwrap_err();
        assert_eq!(e.line, Some(2));
    }

    #[test]
    fn bad_color_is_error() {
        assert!(parse("[themes.x]\ntint=\"blue\"").is_err());
    }

    #[test]
    fn reload_keeps_last_good_on_error() {
        let mut h = ConfigHolder { current: parse("theme=\"black\"").unwrap() };
        assert!(h.reload("theme = ", "theme=\"black\"").is_err());
        assert_eq!(h.current.theme, "black");
        assert!(h.reload("theme = 3", "").is_err(), "a new mistake");
        assert_eq!(h.current.theme, "black");
        // Told already: the other settings can still be changed.
        assert!(h.reload("theme = 3\nmusic = { lyrics = true }", "theme = 3").is_ok());
        assert!(h.current.music.lyrics && h.current.theme == AUTO_THEME);
        assert!(h.reload("theme = 3\nmusic = 4", "theme = 3").is_err());
        assert!(h.reload("theme = ", "theme = ").is_err(), "a text that is no TOML is never lived with while running");
    }

    fn left_out(text: &str) -> (Config, Vec<String>) {
        let k = parse_kept(text).expect("usable");
        (k.cfg, k.left_out)
    }

    #[test]
    fn a_broken_value_costs_that_value_only() {
        let text = "theme = \"black\"\nno_such = 1\n[taskbar]\nenabled = true\nheight = \"tall\"\nedge = \"middle\"\nstatus_order = [\"clock\", \"moon\", \"sound\"]\n\
                    [no_such_table]\na = 1\nb = 2\n[themes.mine]\ntint = \"blue\"\ntext = \"#112233\"\n[limits.accounts]\nclaude = \"panel\"\ncodex = \"moon\"\n";
        assert!(parse(text).is_err());
        let (c, gone) = left_out(text);
        assert_eq!(gone, ["limits.accounts.codex", "no_such", "no_such_table", "taskbar.edge", "taskbar.height", "taskbar.status_order", "themes.mine.tint"]);
        assert_eq!((c.theme.as_str(), c.taskbar.enabled, c.taskbar.edge, c.taskbar.height), ("black", true, BarEdge::Auto, 48.0));
        assert_eq!(c.taskbar.status_order, [StatusItem::Clock, StatusItem::Sound]);
        assert_eq!((c.themes["mine"].text, c.themes["mine"].tint), (Rgba(0x11, 0x22, 0x33, 0xFF), Theme::default().tint));
        assert!(c.themes.contains_key("ocean"), "the built-in ones are there as always");
        assert_eq!(c.limits.accounts.len(), 1);
        // Without a mistake it is the same as `parse`.
        let fine = "[island]\nopacity = 60\n[music]\nlyrics = true\n";
        assert_eq!(left_out(fine), (parse(fine).unwrap(), Vec::new()));
    }

    #[test]
    fn a_line_that_is_no_toml_costs_that_line() {
        // The quotes were forgotten.
        let (c, gone) = left_out("theme = black\r\n[taskbar]\r\nenabled = true\r\nedge = top\r\nzoom = false\r\n");
        assert_eq!(gone, ["theme", "taskbar.edge"]);
        assert_eq!((c.theme.as_str(), c.taskbar.enabled, c.taskbar.zoom, c.taskbar.edge), (AUTO_THEME, true, false, BarEdge::Auto));
        // A table without its bracket: its keys must not reach the one before.
        let (c, gone) = left_out("[taskbar]\nzoom = false\n[preview\nenabled = false\n[music]\nlyrics = true\n");
        assert_eq!(gone, ["line 3"]);
        assert!(!c.taskbar.zoom && !c.taskbar.enabled && c.preview.enabled && c.music.lyrics);
        // The same key twice.
        let (c, gone) = left_out("[music]\nlyrics = true\nlyrics = false\n");
        assert!(c.music.lyrics && gone == ["music.lyrics"]);
        // Never closed, at the very end.
        let (c, gone) = left_out("[music]\nlyrics = true\n[taskbar]\nenabled = true\ntray_order = [");
        assert!(c.music.lyrics && c.taskbar.enabled && gone == ["taskbar.tray_order"]);
        assert_eq!(parse_kept(&"no toml at all\n".repeat(50)), None);
    }

    #[test]
    fn a_mistake_elsewhere_doesnt_cost_the_screen_time_that_was_chosen() {
        let keep = |text: &str| left_out(text).0.screentime.keep;
        assert_eq!(keep("[screentime]\nkeep = \"1 year\"\n[general]\nno_such_key = 1"), KeepTime::OneYear);
        // What was chosen isn't known: none of it goes.
        assert_eq!(keep("[screentime]\nkeep = \"a year\""), KeepTime::TwoYears);
        assert_eq!(keep("[screentime]\nkeep = 1 year"), KeepTime::TwoYears);
        assert_eq!(keep("[screentime\nkeep = \"1 year\"\n[music]\nlyrics = true"), KeepTime::TwoYears);
        assert_eq!(keep("[screentime]\nkeep = \"1 year\"\nno_such_key = 1"), KeepTime::OneYear);
    }

    #[test]
    fn what_isnt_used_is_said_by_its_name() {
        let text = "[taskbar]\nenabled = \"yes\"\nzoom = 3";
        let e = told(parse(text).unwrap_err(), &left_out(text).1).to_string();
        assert!(e.starts_with("config.toml line 2: taskbar.enabled and taskbar.zoom are not used: "), "{e}");
        let e = ConfigError { line: None, message: "x".into() };
        assert_eq!(told(e.clone(), &["theme".into()]).message, "theme is not used: x");
        assert_eq!(told(e.clone(), &[]), e);
    }

    #[test]
    fn the_island_opens_on_hover_without_a_key_by_default() {
        let island = parse("").unwrap().island;
        assert_eq!(island.open_on, OpenOn::Hover);
        assert!(island.key.is("off"));
        assert_eq!(parse("[island]\nopen_on = \"hover\"\nkey = \"off\"").unwrap().island, island);
    }

    #[test]
    fn the_island_can_open_with_a_click_or_a_key() {
        let island = parse("[island]\nopen_on = \"click\"\nkey = \"alt+`\"").unwrap().island;
        assert_eq!(island.open_on, OpenOn::Click);
        assert!(island.key.is("alt+`"));
    }

    #[test]
    fn the_island_rejects_unknown_ways_to_open() {
        for value in ["double", "Click", ""] {
            assert!(parse(&format!("[island]\nopen_on = \"{value}\"")).is_err());
        }
    }

    #[test]
    fn island_defaults_include_hover_dwell_and_music_that_stays() {
        let i = parse("").unwrap().island;
        assert_eq!(i.hover_delay_ms, 150);
        assert_eq!((i.dodge, i.music_title, i.music_line), (Dodge::Briefly, true, false));
        assert_eq!((i.slim_w, i.slim_h), (120.0, 6.0));
        assert_eq!(parse("[island]
dodge = \"off\"").unwrap().island.dodge, Dodge::Off);
    }

    #[test]
    fn parse_accepts_utf8_bom_from_editors() {
        assert_eq!(parse("\u{FEFF}theme = \"black\"").unwrap().theme, "black");
    }

    #[test]
    fn unknown_theme_name_falls_back_to_glass() {
        let c = parse("theme=\"nope\"").unwrap();
        assert_eq!(c.active_theme().backdrop, Backdrop::Glass);
    }

    #[test]
    fn clock_size_defaults_to_100_and_clamps_to_100_150() {
        let def = parse("").unwrap().island;
        assert_eq!(def.clock_size, 100.0);
        assert_eq!(def.clock_scale(), 1.0);
        assert_eq!(parse("[island]\nclock_size = 135").unwrap().island.clock_scale(), 1.35);
        assert_eq!(parse("[island]\nclock_size = 50").unwrap().island.clock_scale(), 1.0);
        assert_eq!(parse("[island]\nclock_size = 250").unwrap().island.clock_scale(), 1.5);
    }

    #[test]
    fn pin_closed_lyrics_defaults_off_and_parses() {
        assert!(!parse("").unwrap().music.pin_closed_lyrics);
        assert!(parse("[music]\npin_closed_lyrics = true\n").unwrap().music.pin_closed_lyrics);
    }

    #[test]
    fn closed_lyrics_defaults_off_and_parses() {
        assert!(!parse("").unwrap().music.closed_lyrics);
        assert!(parse("[music]\nclosed_lyrics = true\n").unwrap().music.closed_lyrics);
    }

    /// The word was the program's name before it had this one.
    #[test]
    fn the_older_word_for_our_own_start_and_alt_tab_is_still_read() {
        for word in ["halong", "pixelperch"] {
            let c = parse(&format!("[general]\nalt_tab = \"{word}\"\n[taskbar]\nstart_opens = \"{word}\"\n")).unwrap();
            assert_eq!((c.general.alt_tab, c.taskbar.start_opens), (Opens::Own, Opens::Own), "{word}");
        }
        assert!(parse("[general]\nalt_tab = \"own\"").is_err());
    }

    /// What the third wave stands on: every key, as it is until it is changed.
    #[test]
    fn the_keys_of_the_third_wave_have_smooths_defaults() {
        let c = parse("").unwrap();
        let g = &c.general;
        assert_eq!((g.name.as_str(), g.clock, g.week, g.font.as_str(), g.glass), ("", Hours::Auto, WeekStart::Monday, "", Behind::Live));
        assert_eq!((g.alt_tab, c.taskbar.start_opens), (Opens::Own, Opens::Own), "ours, which can be changed back");
        assert_eq!((c.island.opens_on, c.island.idle, c.island.games.len()), (FirstTab::Home, Idle::Greeting, 0));
        assert_eq!((c.island.collapsed_h, c.island.radius_collapsed), (46.0, 23.0));
        let h = &c.home;
        assert!(h.music && h.timer && h.stash && h.todo && h.notifications && h.calendar);
        assert!(c.music.cover_colour && c.music.title_moves && c.search.files);
        let t = &c.taskbar;
        assert_eq!((t.panels, t.several, t.clock_opens), (BarPanels::Grow, Several::Next, ClockOpens::Home));
        assert!(t.labels && t.start_recent && t.start_all_apps && t.tray_arrow && !t.search);
        // Chosen by the person who uses it, over the plan of that wave.
        assert!(t.autohide && t.load_together && c.notifications.once && c.island.dodge == Dodge::Briefly);
    }

    #[test]
    fn the_keys_of_the_third_wave_are_read() {
        let c = parse(
            "[general]\nname = \"Ada\"\nclock = \"h24\"\nweek = \"sunday\"\nfont = \"Inter\"\nglass = \"wallpaper\"\nfollow = \"all\"\nalt_tab = \"windows\"\n\
             [island]\nopens_on = \"last\"\ngames = [\"play.exe\"]\nidle = \"clock\"\ncollapsed_h = 34\n[home]\nmusic = false\n[music]\ncover_colour = false\ntitle_moves = false\n\
             [taskbar]\npanels = \"float\"\nseveral = \"choose\"\nlabels = false\ntray_arrow = false\nclock_opens = \"windows\"\ntraffic = true\ngithub = true\nwallpaper = true\n\
             start_recent = false\nstart_all_apps = false\napps = \"main\"\nstart_logo = \"drops\"\nstart_opens = \"windows\"\nsearch_opens = \"halong\"\n[search]\nfiles = false\n",
        )
        .unwrap();
        let g = &c.general;
        assert_eq!((g.name.as_str(), g.clock, g.week, g.font.as_str(), g.glass), ("Ada", Hours::H24, WeekStart::Sunday, "Inter", Behind::Wallpaper));
        assert!(g.follow == FollowMode::All && g.follow.follows() && !FollowMode::Primary.follows());
        assert_eq!((g.alt_tab, c.taskbar.start_opens), (Opens::Windows, Opens::Windows), "what somebody wrote stays");
        assert_eq!((c.island.opens_on, c.island.idle, c.island.collapsed_h, c.island.games.clone()), (FirstTab::Last, Idle::Clock, 34.0, vec!["play.exe".to_string()]));
        assert!(!c.home.music && c.home.timer && !c.music.cover_colour && !c.music.title_moves && !c.search.files);
        let t = &c.taskbar;
        assert_eq!((t.panels, t.several, t.clock_opens, t.apps), (BarPanels::Float, Several::Choose, ClockOpens::Windows, BarApps::Main));
        assert!(t.traffic && t.github && t.wallpaper && !t.tray_arrow && !t.labels && !t.start_recent && !t.start_all_apps);
        assert!(parse("[home]\nweather = true").is_err() && parse("[general]\nglass = \"blue\"").is_err());
        let glass = |name: &str| parse(&format!("[general]\nglass = \"{name}\"")).unwrap();
        assert_eq!(["live", "wallpaper", "solid", "liquid"].map(|n| glass(n).general.glass), [Behind::Live, Behind::Wallpaper, Behind::Solid, Behind::Liquid]);
        // Only one of them has a lens at its edge, and light that follows the pointer.
        assert_eq!(["live", "wallpaper", "solid", "liquid"].map(|n| (glass(n).active_theme().liquid.is_some(), glass(n).general.light_follows())), [(false, false), (false, false), (false, false), (true, true)]);
        assert_eq!(["live", "wallpaper", "solid", "liquid"].map(|n| (glass(n).active_theme().wall, glass(n).active_theme().opacity())), [(false, 62.0), (true, 62.0), (false, 100.0), (false, 50.0)]);
        // Solid is the colour of the glass, not another one.
        assert_eq!(glass("solid").active_theme().tint.alpha(0.0), glass("live").active_theme().tint.alpha(0.0));
    }

    #[test]
    fn whoever_has_settings_already_is_not_welcomed_again() {
        let welcomed = |text: &str| parse(text).unwrap().general.welcomed;
        assert!(!welcomed("") && !welcomed("# nothing yet\n"), "a new start");
        assert!(welcomed("theme = \"black\""), "from before there was a first window");
        assert!(!welcomed("theme = \"black\"\n[general]\nwelcomed = false") && welcomed("[general]\nwelcomed = true"));
        // Also from a file with mistakes in it.
        assert!(parse_kept("theme = \"black\"\nno_such = 1").unwrap().cfg.general.welcomed);
    }

    #[test]
    fn icons_go_from_sixty_to_a_hundred_and_fifty_percent() {
        let k = |icons| TaskbarCfg { icons, ..TaskbarCfg::default() }.icon_scale();
        assert_eq!([k(10.0), k(60.0), k(100.0), k(150.0), k(400.0)], [0.6, 0.6, 1.0, 1.5, 1.5]);
    }

    #[test]
    fn show_on_notification_defaults_off_and_parses() {
        assert!(!parse("").unwrap().taskbar.show_on_notification);
        assert!(parse("[taskbar]\nshow_on_notification = true\n").unwrap().taskbar.show_on_notification);
    }
}
