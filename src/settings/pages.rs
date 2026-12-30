//! Every row of the Settings window, page by page. A row comes with what it
//! switches; one that means nothing just now isn't there (`Row::only`).
//!
//! Where one can have Windows' own instead of ours, the words are "Windows'
//! own" and "Its own": nobody has to know what this program is called inside.
//!
//! From Smooth (GPL-3.0-only), changed since.

use smooth_core::config::{Agents, Count, Detail, Number};

use super::model::{Control, Does, Page, Row, Typed, choice, chosen_key, note, row, slider, toggle};
use super::more::{limits, look, previews, reset, safety};
use crate::config::{
    self, BarApps, BarDisk, BarEdge, BarHide, BarMonitors, BarPanels, BarShape, BarSpeed, BarWidth, BatteryOpens, Behind, ClockDate, ClockOpens, Config, Dodge, Engine, FirstTab, FollowMode, Hours, Idle, Movement, OpenOn, Opens, PANELS,
    QuickButton, Several, Shape, SortBy, StartLogo, UiSize, VerticalAlign, WeekStart, WinFrom,
};
use crate::i18n::tr;
use crate::layout::{OPEN_WIDTH_MIN, SLIM_H_MAX, SLIM_H_MIN};
use crate::panels::PanelId;

const SEARCH_KEYS: &[(&str, &str)] = &[("alt+space", k!("Alt+Space")), ("ctrl+space", k!("Ctrl+Space")), ("off", k!("Off"))];
const SHOT_KEYS: &[(&str, &str)] = &[("ctrl+printscreen", k!("Ctrl+Print Screen")), ("ctrl+shift+s", k!("Ctrl+Shift+S")), ("off", k!("Off"))];
const WINDOWS_KEYS: &[(&str, &str)] = &[("ctrl+alt+w", k!("Ctrl+Alt+W")), ("ctrl+shift+alt+w", k!("Ctrl+Shift+Alt+W")), ("off", k!("Off"))];
const ISLAND_KEYS: &[(&str, &str)] = &[("alt+`", k!("Alt+`")), ("ctrl+shift+space", k!("Ctrl+Shift+Space")), ("off", k!("Off"))];

/// Every page there is, in the order they stand at the side.
pub fn pages() -> Vec<Page> {
    let page = |title, glyph, rows| Page { title, glyph, rows };
    vec![
        page(k!("General"), '\u{E713}', general()),
        page(k!("Appearance"), '\u{E790}', appearance()),
        page(k!("Island"), super::view::ISLAND, island()),
        page(k!("Taskbar"), '\u{E75B}', taskbar()),
        page(k!("Home panel"), '\u{E80F}', home()),
        page(k!("Tabs"), '\u{E8A9}', tabs()),
        page(k!("Start and search"), '\u{E721}', search()),
        page(k!("Music"), '\u{E8D6}', music()),
        page(k!("Notifications"), '\u{EA8F}', notifications()),
        page(k!("Clipboard"), '\u{E77F}', clipboard()),
        page(k!("Shortcuts"), '\u{E765}', shortcuts()),
        page(k!("AI"), '\u{E99A}', ai()),
        page(k!("Weather and accounts"), '\u{E774}', accounts()),
        page(k!("Privacy"), '\u{EA18}', privacy()),
        page(k!("Data & about"), '\u{E946}', about()),
    ]
}

/// Not while the graphics are drawn at once anyway.
fn windows_is_still(_: &Config) -> bool {
    !crate::ui::hover::animations_on()
}

fn general() -> Vec<Row> {
    let updates = row(k!("Look for updates"), k!("On GitHub, every hour; they are installed when you say so"), toggle("general", "updates", |c| c.general.updates));
    let mut all = vec![
        row(k!("Language"), "", Control::Language).under(k!("Basics")),
        row(k!("What to call you"), k!("In the greeting; empty: as your account is called"), Control::Text(Typed::Key { table: "general", key: "name", hint: k!("Automatic"), get: |c| &c.general.name })),
        row(
            k!("Size"),
            k!("Of the island, the dock and this window"),
            choice("general", "size", &[("small", k!("Small")), ("normal", k!("Normal")), ("large", k!("Large")), ("larger", k!("Larger"))], |c| match c.general.size {
                UiSize::Small => "small",
                UiSize::Normal => "normal",
                UiSize::Large => "large",
                UiSize::Larger => "larger",
            }),
        ),
        row(
            k!("Clock"),
            "",
            choice("general", "clock", &[("auto", k!("Automatic")), ("h24", k!("24 h")), ("h12", k!("12 h"))], |c| match c.general.clock {
                Hours::Auto => "auto",
                Hours::H24 => "h24",
                Hours::H12 => "h12",
            }),
        ),
        row(
            k!("Week starts on"),
            "",
            choice("general", "week", &[("auto", k!("Automatic")), ("monday", k!("Monday")), ("sunday", k!("Sunday"))], |c| match c.general.week {
                WeekStart::Auto => "auto",
                WeekStart::Monday => "monday",
                WeekStart::Sunday => "sunday",
            }),
        ),
        row(k!("Start with Windows"), k!("Be there right after signing in"), toggle("general", "start_with_windows", |c| c.general.start_with_windows)).under(k!("Windows")),
        row(k!("Show tray icon"), k!("Without it, right-click the island for Settings and Quit"), toggle("general", "show_tray_icon", |c| c.general.show_tray_icon)),
    ];
    // Without a page to ask there is nothing to switch.
    if crate::update::on() {
        all.push(updates);
    }
    all
}

fn appearance() -> Vec<Row> {
    let liquid = |c: &Config| c.general.glass == Behind::Liquid;
    vec![
        row(k!("Theme"), "", Control::Themes).under(k!("Glass")),
        row(
            k!("Background"),
            k!("Live blurs what is behind; wallpaper costs less"),
            choice("general", "glass", &[("live", k!("Live")), ("wallpaper", k!("Wallpaper")), ("solid", k!("Solid")), ("liquid", k!("Liquid"))], |c| match c.general.glass {
                Behind::Live => "live",
                Behind::Wallpaper => "wallpaper",
                Behind::Solid => "solid",
                Behind::Liquid => "liquid",
            }),
        ),
        row(k!("Edge like a lens"), k!("Off: a thin line"), toggle("general", "glass_edge", |c| c.general.glass_edge)).only(liquid),
        row(k!("Light follows the pointer"), k!("Along the edge of the glass, while the pointer is on it"), toggle("general", "glass_light", |c| c.general.glass_light)).only(|c| c.general.glass == Behind::Liquid && c.general.glass_edge),
        row(k!("Opacity"), k!("Lower shows more of what is behind the island and the dock"), slider("island", "opacity", config::OPACITY_MIN, 100.0, 5.0, "%", |c| c.active_theme().opacity())).only(|c| c.general.glass != Behind::Solid),
        row(k!("Accent colour"), k!("For the themes without one of their own"), Control::Block(&look::Accent)),
        row(k!("Typeface"), k!("Name of an installed font; empty for the system one"), Control::Text(Typed::Key { table: "general", key: "font", hint: "Segoe UI", get: |c| &c.general.font })),
        row(
            k!("Movement"),
            k!("Springy swings a little past its end and back"),
            choice("general", "movement", &[("springy", k!("Springy")), ("calm", k!("Calm")), ("windows", k!("Same as Windows"))], |c| match c.general.movement {
                Movement::Springy => "springy",
                Movement::Calm => "calm",
                Movement::Windows => "windows",
            }),
        )
        .under(k!("Motion")),
        row(
            k!("Animation speed"),
            k!("How fast the dock and the island move"),
            choice("taskbar", "speed", &[("calm", k!("Slow")), ("normal", k!("Normal")), ("quick", k!("Quick"))], |c| match c.taskbar.speed {
                BarSpeed::Calm => "calm",
                BarSpeed::Normal => "normal",
                BarSpeed::Quick => "quick",
            }),
        ),
        row(k!("Scroll long titles"), "", toggle("music", "title_moves", |c| c.music.title_moves)),
        row(k!("Colour from the album cover"), k!("For the wave, the line and the card of the music"), toggle("music", "cover_colour", |c| c.music.cover_colour)),
        note(k!("Animation effects are switched off in Windows, so long titles stand still, and with \"Same as Windows\" everything appears at once.")).only(windows_is_still),
    ]
}

fn island() -> Vec<Row> {
    vec![
        row(
            k!("Screen"),
            k!("Which monitor shows the island"),
            choice("general", "follow", &[("follow", k!("Follow mouse")), ("primary", k!("Main screen")), ("other", k!("Other screen"))], |c| match c.general.follow {
                FollowMode::Primary => "primary",
                FollowMode::Other => "other",
                // There is one island, whatever the file says of every screen.
                FollowMode::Follow | FollowMode::Fixed | FollowMode::All => "follow",
            }),
        )
        .under(k!("When it shows")),
        row(k!("Hide in fullscreen"), k!("Games and videos get the whole screen"), toggle("island", "hide_in_fullscreen", |c| c.island.hide_in_fullscreen)),
        row(k!("Always show clock in fullscreen"), k!("Keeps the clock pill visible even when a fullscreen app is open"), toggle("island", "fullscreen_clock", |c| c.island.fullscreen_clock)).only(|c| c.island.hide_in_fullscreen),
        row(
            k!("Over maximised windows"),
            k!("A thin line covers no tabs"),
            choice("island", "dodge", &[("briefly", k!("New songs briefly")), ("music", k!("Music stays")), ("slim", k!("Thin line")), ("off", k!("Keep pill"))], |c| match c.island.dodge {
                Dodge::Briefly => "briefly",
                Dodge::Music => "music",
                Dodge::Slim => "slim",
                Dodge::Off => "off",
            }),
        ),
        row(k!("Thin line thickness"), "", slider("island", "slim_h", SLIM_H_MIN, SLIM_H_MAX, 1.0, "", |c| c.island.slim_h.clamp(SLIM_H_MIN, SLIM_H_MAX))),
        row(k!("Keep room for the island"), k!("Maximised and snapped windows stop below it"), toggle("island", "reserve", |c| c.island.reserve)),
        row(
            k!("When nothing is playing"),
            k!("What the closed island shows"),
            choice("island", "idle", &[("greeting", k!("Greeting")), ("clock", k!("Clock")), ("line", k!("Thin line")), ("pill", k!("Empty pill")), ("hidden", k!("Hidden"))], |c| match c.island.idle {
                Idle::Greeting => "greeting",
                Idle::Clock => "clock",
                Idle::Line => "line",
                Idle::Pill => "pill",
                Idle::Hidden => "hidden",
            }),
        )
        .under(k!("While it is closed")),
        row(
            k!("Date on the island's clock"),
            k!("Beside the time; Windows means your short date"),
            choice("island", "clock_date", &[("none", k!("Off")), ("weekday", k!("Weekday")), ("day", k!("Day and month")), ("short", k!("Windows")), ("iso", "2026-12-31")], |c| match c.island.clock_date {
                ClockDate::None => "none",
                ClockDate::Weekday => "weekday",
                ClockDate::Day => "day",
                ClockDate::Short => "short",
                ClockDate::Iso => "iso",
            }),
        ),
        row(k!("Song title on the closed island"), k!("Wider while music plays, with the title and artist beside the cover"), toggle("island", "music_title", |c| c.island.music_title)),
        row(k!("Thin line while music plays"), k!("The closed island stays a thin line; hover it to see the music"), toggle("island", "music_line", |c| c.island.music_line)),
        row(k!("Microphone and camera in use"), k!("A small sign on the closed island while an app listens or watches"), toggle("island", "in_use", |c| c.island.in_use)),
        row(k!("Next event on the closed island"), k!("From an hour before it starts, while nothing plays"), toggle("calendar", "next_on_island", |c| c.calendar.next_on_island)),
        row(k!("Weather on the closed island"), k!("Beside the clock; asked for every half hour"), toggle("widgets", "on_island", |c| c.widgets.on_island)),
        row(k!("Solid when closed"), k!("Windows behind don't show through; music colours still do"), toggle("island", "solid", |c| c.island.solid)),
        row(k!("Clock size"), "", slider("island", "clock_size", config::CLOCK_SIZE_MIN, config::CLOCK_SIZE_MAX, 5.0, "%", |c| c.island.clock_size)),
        row(
            k!("Open island"),
            k!("Point at the closed island, or click it"),
            choice("island", "open_on", &[("hover", k!("Hover")), ("click", k!("Click"))], |c| match c.island.open_on {
                OpenOn::Hover => "hover",
                OpenOn::Click => "click",
            }),
        )
        .under(k!("Opening and closing")),
        row(k!("Open after hovering"), k!("How long the pointer rests before it opens"), slider("island", "hover_delay_ms", 0.0, 1000.0, 50.0, " ms", |c| c.island.hover_delay_ms as f32)).only(|c| c.island.open_on == OpenOn::Hover),
        row(k!("Close after leaving"), "", slider("island", "collapse_delay_ms", 100.0, 1500.0, 50.0, " ms", |c| c.island.collapse_delay_ms as f32)),
        row(
            k!("Shape"),
            k!("Hanging joins the top edge like a laptop notch"),
            choice("island", "shape", &[("hanging", k!("Hanging")), ("floating", k!("Floating"))], |c| if c.island.shape == Shape::Hanging { "hanging" } else { "floating" }),
        )
        .under(k!("Shape and size")),
        row(k!("Gap from top"), "", slider("island", "top_offset", 0.0, 24.0, 1.0, "", |c| c.island.top_offset)).only(|c| c.island.shape == Shape::Floating),
        row(k!("Closed width"), "", slider("island", "collapsed_w", 140.0, 320.0, 2.0, "", |c| c.island.collapsed_w)),
        row(k!("Closed height"), "", slider("island", "collapsed_h", 26.0, 60.0, 1.0, "", |c| c.island.collapsed_h)),
        row(k!("Closed corners"), "", slider("island", "radius_collapsed", 4.0, 30.0, 1.0, "", |c| c.island.radius_collapsed)),
        row(k!("Open width"), "", slider("island", "expanded_w", OPEN_WIDTH_MIN, 800.0, 10.0, "", |c| c.island.expanded_w)),
        row(k!("Open height"), "", slider("island", "expanded_h", 200.0, 400.0, 10.0, "", |c| c.island.expanded_h)),
        row(k!("Open corners"), "", slider("island", "radius_expanded", 12.0, 40.0, 1.0, "", |c| c.island.radius_expanded)),
    ]
}

fn on_a_side(c: &Config) -> bool {
    matches!(c.taskbar.edge, BarEdge::Left | BarEdge::Right)
}

fn taskbar() -> Vec<Row> {
    let dock = |table_key: &'static str, get: fn(&Config) -> bool| toggle("taskbar", table_key, get);
    // Asking Smooth to end comes before all else.
    let mut all = Vec::from_iter(safety::quit_smooth());
    all.extend([
        row(k!("Replace the taskbar"), k!("The Windows taskbar hides while this runs"), dock("enabled", |c| c.taskbar.enabled)),
        row(
            k!("Place on the screen"),
            k!("The dock sits in the middle of this edge"),
            choice("taskbar", "edge", &[("auto", k!("Same as Windows")), ("bottom", k!("Bottom")), ("left", k!("Left")), ("right", k!("Right")), ("top", k!("Top"))], |c| match c.taskbar.edge {
                BarEdge::Auto => "auto",
                BarEdge::Bottom => "bottom",
                BarEdge::Left => "left",
                BarEdge::Right => "right",
                BarEdge::Top => "top",
            }),
        )
        .under(k!("Position")),
        row(
            k!("Shape"),
            k!("Hang from the edge like the notch, or float above it"),
            choice("taskbar", "shape", &[("islands", k!("Islands")), ("island", k!("Island")), ("notch", k!("Notch"))], |c| match c.taskbar.shape {
                BarShape::Islands => "islands",
                BarShape::Island => "island",
                BarShape::Notch => "notch",
            }),
        ),
        row(
            k!("Length"),
            k!("Fitted to its apps, or along the whole edge like Windows' taskbar"),
            choice("taskbar", "width", &[("fit", k!("Fit")), ("full", k!("Full width")), ("maximized", k!("Full over maximised windows"))], |c| match c.taskbar.width {
                BarWidth::Fit => "fit",
                BarWidth::Full => "full",
                BarWidth::Maximized => "maximized",
            }),
        ),
        row(
            k!("Icons on a side dock"),
            k!("Start at the top and add below, or centred along the side"),
            choice("taskbar", "vertical_align", &[("centre", k!("Centred")), ("top", k!("From the top"))], |c| match c.taskbar.vertical_align {
                VerticalAlign::Top => "top",
                VerticalAlign::Centre => "centre",
            }),
        )
        .only(on_a_side),
        row(k!("Size"), k!("How thick the dock is"), slider("taskbar", "height", 32.0, 72.0, 2.0, "", |c| c.taskbar.height_dip())),
        row(k!("Gap from edge"), "", slider("taskbar", "gap", 0.0, 24.0, 1.0, "", |c| c.taskbar.gap.clamp(0.0, 24.0))).only(|c| !c.taskbar.shape.hangs()),
        row(k!("Auto-hide"), k!("Push the pointer against the edge to bring the dock back"), dock("autohide", |c| c.taskbar.hiding() != BarHide::Off)).under(k!("Hide by itself")),
        row(
            k!("Hide the dock"),
            "",
            choice("taskbar", "hide", &[("maximized", k!("Over maximised windows")), ("touched", k!("When in the way")), ("always", k!("Always"))], |c| match c.taskbar.hide {
                BarHide::Always => "always",
                BarHide::Touched => "touched",
                BarHide::Maximized | BarHide::Off => "maximized",
            }),
        )
        .only(|c| c.taskbar.autohide),
        row(k!("Stay visible on notifications"), k!("While an app has an unread notification or flashes"), dock("show_on_notification", |c| c.taskbar.show_on_notification)).only(|c| c.taskbar.autohide),
        row(k!("Windows go under the dock"), k!("Maximised windows fill the screen"), dock("under", |c| c.taskbar.under)).only(|c| !c.taskbar.autohide),
        row(
            k!("On every screen"),
            "",
            Control::Flip { table: "taskbar", get: |c| c.taskbar.monitors == BarMonitors::All, keys: |on| if on { &[("monitors", "\"all\"")] } else { &[("monitors", "\"primary\"")] } },
        )
        .under(k!("Screens")),
        row(
            k!("Open apps"),
            k!("On the dock of each screen"),
            choice("taskbar", "apps", &[("all", k!("All")), ("main", k!("All on main")), ("screen", k!("Only its own")), ("open", k!("Only open apps"))], |c| match c.taskbar.apps {
                BarApps::All => "all",
                BarApps::Main => "main",
                BarApps::Screen => "screen",
                BarApps::Open => "open",
            }),
        )
        .only(|c| c.taskbar.monitors == BarMonitors::All),
        row(
            k!("Tray icons"),
            "",
            choice("taskbar", "tray", &[("primary", k!("Main screen")), ("all", k!("Every screen"))], |c| match c.taskbar.tray {
                BarMonitors::Primary => "primary",
                BarMonitors::All => "all",
            }),
        )
        .only(|c| c.taskbar.monitors == BarMonitors::All),
        row(
            k!("Floating panels"),
            k!("Open panels without moving the icons on the dock"),
            Control::Flip { table: "taskbar", get: |c| c.taskbar.panels == BarPanels::Float, keys: |on| if on { &[("panels", "\"float\"")] } else { &[("panels", "\"grow\"")] } },
        )
        .under(k!("What a click does")),
        row(
            k!("App with several windows"),
            "",
            choice("taskbar", "several", &[("next", k!("Next one")), ("choose", k!("Let me choose"))], |c| match c.taskbar.several {
                Several::Next => "next",
                Several::Choose => "choose",
            }),
        ),
        row(
            k!("The clock opens"),
            "",
            choice("taskbar", "clock_opens", &[("home", k!("Home panel")), ("windows", k!("Windows' own"))], |c| match c.taskbar.clock_opens {
                ClockOpens::Home => "home",
                ClockOpens::Windows => "windows",
            }),
        ),
        row(
            k!("Battery opens"),
            "",
            choice("taskbar", "battery", &[("island", k!("Quick Controls")), ("windows", k!("Windows' own"))], |c| if c.taskbar.battery == BatteryOpens::Windows { "windows" } else { "island" }),
        ),
        row(k!("Middle-click closes an app"), k!("Off: it opens a new window, as on Windows' taskbar"), dock("middle_close", |c| c.taskbar.middle_close)),
        row(k!("Volume with the wheel"), k!("Scroll over the dock to turn the volume"), dock("wheel_volume", |c| c.taskbar.wheel_volume)),
        note(k!("Drag islands along the dock to arrange them.")).under(k!("Islands")),
        row(k!("Processor"), k!("How busy it is, with its last minute"), dock("cpu", |c| c.taskbar.cpu)),
        row(k!("Memory"), k!("How full it is"), dock("memory", |c| c.taskbar.memory)),
        row(k!("Processor and memory together"), k!("On one island; off: one each"), dock("load_together", |c| c.taskbar.load_together)).only(|c| c.taskbar.cpu && c.taskbar.memory),
        row(k!("AI limits"), k!("A ring for each plan that empties as you use it"), dock("limits", |c| c.taskbar.limits)),
        row(k!("Disks"), k!("The drive Windows is on"), dock("disk", |c| c.taskbar.disk)),
        row(
            k!("Disk shows"),
            k!("How much room is left, or how busy it is"),
            choice("taskbar", "disk_shows", &[("free", k!("Free space")), ("activity", k!("Activity"))], |c| if c.taskbar.disk_shows == BarDisk::Activity { "activity" } else { "free" }),
        )
        .only(|c| c.taskbar.disk),
        row(k!("Network speed"), k!("Down and up, every second"), dock("traffic", |c| c.taskbar.traffic)),
        row(k!("Weather"), k!("For the town under Weather and accounts"), dock("weather", |c| c.taskbar.weather)),
        row(k!("Screen time"), k!("Today's total, while the Screen time tab counts it"), dock("screentime", |c| c.taskbar.screentime)),
        row("GitHub", k!("For the name under Weather and accounts"), dock("github", |c| c.taskbar.github)),
        row(k!("Wallpaper"), k!("The picture on the desktop; a click shows others"), dock("wallpaper", |c| c.taskbar.wallpaper)),
        row(k!("Clock"), "", dock("clock", |c| c.taskbar.clock)).under(k!("Beside the clock")),
        row(k!("Network"), k!("Wi-Fi or cable"), dock("network", |c| c.taskbar.network)),
        row(k!("Network speed always shown"), k!("Down and up beside the icon, every second"), dock("net_speed", |c| c.taskbar.net_speed)).only(|c| c.taskbar.network),
        row(k!("Sound"), k!("Its level; a click opens the volume, the wheel over it turns it"), dock("sound", |c| c.taskbar.sound)),
        row(k!("Battery"), k!("Its icon and percentage"), dock("show_battery", |c| c.taskbar.show_battery)),
        row(k!("Microphone"), k!("Shows when it's muted or in use"), dock("mic", |c| c.taskbar.mic)),
        row(k!("Camera"), k!("Shows while an app uses it"), dock("camera", |c| c.taskbar.camera)),
        row(k!("Keyboard language"), k!("Shown when you have more than one; a click switches"), dock("language", |c| c.taskbar.language)),
        row(k!("IME mode"), k!("Whether a Chinese, Japanese or Korean keyboard types its own letters or English"), dock("ime", |c| c.taskbar.ime)),
        row(
            k!("Quick settings button"),
            k!("Volume, Wi-Fi and more in one click"),
            choice("taskbar", "quick", &[("auto", k!("Desktop PCs only")), ("always", k!("Always")), ("never", k!("Never"))], |c| match c.taskbar.quick {
                QuickButton::Auto => "auto",
                QuickButton::Always => "always",
                QuickButton::Never => "never",
            }),
        ),
        row(k!("Compact status icons"), k!("Less space between the status icons, without smaller icons"), dock("compact_status_icons", |c| c.taskbar.compact_status_icons)),
        row(k!("Arrow for the other icons"), k!("The ^ beside the clock; without it they are under Quick Controls"), dock("tray_arrow", |c| c.taskbar.tray_arrow)),
        row(k!("Icons by the clock"), k!("Ticked ones stay on the dock, the others go under ^. Shift+right-click an icon to move it."), Control::TrayIcons),
        row(k!("Show names while pointing"), "", dock("labels", |c| c.taskbar.labels)).under(k!("Apps")),
        row(k!("Icon size"), "", slider("taskbar", "icons", config::ICONS_MIN, config::ICONS_MAX, 5.0, "%", |c| c.taskbar.icons.clamp(config::ICONS_MIN, config::ICONS_MAX))),
        row(k!("Icon zoom"), k!("Icons grow under the pointer"), dock("zoom", |c| c.taskbar.zoom)),
        row(k!("Icons bounce"), k!("When pressed, and until an app has opened"), dock("bounce", |c| c.taskbar.bounce)),
        row(k!("Light under the pointer"), k!("The light square behind the icon you point at"), dock("highlight", |c| c.taskbar.highlight)),
        row(k!("Unread badges"), k!("Counts an app's new notifications on its icon"), dock("badges", |c| c.taskbar.badges)),
        row(k!("Recycle Bin"), k!("Opens with a click; drop files on it to delete them"), dock("recycle_bin", |c| c.taskbar.recycle_bin)),
        row(k!("Show desktop"), k!("A round button in the corner of the screen, or a strip at the end of the dock"), dock("desktop", |c| c.taskbar.desktop)),
        row(k!("Line on Show desktop"), k!("Without it, the strip lights up only under the pointer"), dock("desktop_line", |c| c.taskbar.desktop && c.taskbar.desktop_line)).only(|c| c.taskbar.desktop && c.taskbar.shape != BarShape::Islands),
        row(k!("Hidden from the dock"), k!("Right-click an app on the dock to hide it. One that calls shows until you have seen it."), Control::Block(&previews::Hidden)),
    ]);
    all
}

fn home() -> Vec<Row> {
    let part = |key: &'static str, get: fn(&Config) -> bool| toggle("home", key, get);
    vec![
        row(
            k!("The island opens on"),
            "",
            choice("island", "opens_on", &[("home", k!("Home panel")), ("last", k!("The last tab"))], |c| match c.island.opens_on {
                FirstTab::Home => "home",
                FirstTab::Last => "last",
            }),
        ),
        row(k!("Music"), "", part("music", |c| c.home.music)).under(k!("What is on it")),
        row(k!("Timer and focus"), "", part("timer", |c| c.home.timer)),
        row(k!("Stash"), k!("Remembers what you copied"), part("stash", |c| c.home.stash)),
        row(k!("To do"), "", part("todo", |c| c.home.todo)),
        row(k!("Notifications"), "", part("notifications", |c| c.home.notifications)),
        row(k!("Calendar"), "", part("calendar", |c| c.home.calendar)),
        row(k!("Focus length"), k!("Starts from here, Quick Controls or Search"), slider("widgets", "focus_minutes", 5.0, 90.0, 5.0, " min", |c| c.widgets.focus_minutes as f32)).under(k!("Focus")),
        row(k!("Quiet while you focus"), k!("No notifications meanwhile, and Windows' Do Not Disturb is on"), toggle("widgets", "focus_quiet", |c| c.widgets.focus_quiet)),
    ]
}

/// What to say about a tab besides its name.
fn panel_words(id: PanelId) -> &'static str {
    match id {
        PanelId::ScreenTime => k!("Off: nothing is counted. It never leaves your PC."),
        _ => "",
    }
}

fn tabs() -> Vec<Row> {
    // Which there are, and below that what some of them do.
    let mut all: Vec<Row> = PANELS.iter().filter_map(|name| PanelId::from_config_name(name).map(|id| row(id.title(), panel_words(id), Control::Panel(name)))).collect();
    all.extend([
        row(k!("Preview files with Space"), k!("In Explorer and on the desktop; arrow keys go on, Space or Esc closes"), toggle("preview", "enabled", |c| c.preview.enabled)).under(k!("What they do")),
        row(k!("New wallpaper every day"), k!("From the section you switch \"Daily\" on for in the Wallpapers tab"), toggle("wallpapers", "daily", |c| c.wallpapers.daily)),
        row(k!("Your own wallpapers"), k!("A folder for the Wallpapers tab, besides Pictures\\Wallpapers"), Control::Block(&look::Walls)),
        row(
            k!("Keep screen time"),
            k!("Older days go at the next start or the next day"),
            choice("screentime", "keep", &[("2 weeks", k!("2 weeks")), ("3 months", k!("3 months")), ("1 year", k!("1 year")), ("2 years", k!("2 years"))], |c| c.screentime.keep.name()),
        ),
        row(k!("Task Manager rows"), "", slider("taskmgr", "rows", 4.0, 12.0, 1.0, "", |c| c.taskmgr.rows as f32)),
        row(k!("Task Manager order"), "", choice("taskmgr", "sort", &[("cpu", k!("CPU")), ("memory", k!("Memory"))], |c| if c.taskmgr.sort == SortBy::Memory { "memory" } else { "cpu" })),
    ]);
    all
}

fn opens(o: Opens) -> &'static str {
    match o {
        Opens::Windows => "windows",
        Opens::Own => "halong",
    }
}

fn search() -> Vec<Row> {
    let own = |c: &Config| c.taskbar.start_opens == Opens::Own;
    vec![
        row(k!("Start and Search open"), k!("Its own is one panel for both, with your pins, all apps and power"), choice("taskbar", "start_opens", &[("halong", k!("Its own")), ("windows", k!("Windows' own"))], |c| opens(c.taskbar.start_opens))).under(k!("Start")),
        row(k!("Start on the dock"), k!("Off: the Windows key still opens Start"), toggle("taskbar", "start", |c| c.taskbar.start)),
        row(
            k!("Start's mark"),
            "",
            choice("taskbar", "start_logo", &[("drops", k!("Four drops")), ("accent", k!("Windows logo")), ("windows", k!("Windows blue"))], |c| match c.taskbar.start_logo {
                StartLogo::Drops => "drops",
                StartLogo::Accent => "accent",
                StartLogo::Windows => "windows",
            }),
        )
        .only(|c| c.taskbar.start),
        row(k!("Show recent files"), "", toggle("taskbar", "start_recent", |c| c.taskbar.start_recent)).only(own),
        row(k!("Show all apps"), k!("Without them only the pinned ones; search still finds everything"), toggle("taskbar", "start_all_apps", |c| c.taskbar.start_all_apps)).only(own),
        note(k!("While \"Replace the taskbar\" is off, Windows' own Start opens.")).only(|c| !c.taskbar.enabled),
        row(
            k!("Search the web with"),
            "",
            choice("search", "engine", &[("google", "Google"), ("duckduckgo", "DuckDuckGo"), ("bing", "Bing"), ("brave", "Brave")], |c| match c.search.engine {
                Engine::Google => "google",
                Engine::DuckDuckGo => "duckduckgo",
                Engine::Bing => "bing",
                Engine::Brave => "brave",
            }),
        )
        .under(k!("Search")),
        row(k!("Find files"), k!("Uses the index Windows already keeps"), toggle("search", "files", |c| c.search.files)),
        row(k!("Search on the dock"), k!("The button beside Start"), toggle("taskbar", "search", |c| c.taskbar.search)),
        note(k!("Type a sum to calculate it, “timer 10” to start a timer, “yt”, “gh”, “wiki” or “maps” and a few words to search there.")).under(k!("Good to know")),
    ]
}

fn music() -> Vec<Row> {
    vec![
        row(k!("Player to follow"), k!("When several apps have music, the island shows this one"), Control::Player),
        row(k!("Bars follow the sound"), k!("Off: they only look alive, and use no processor time"), toggle("music", "live_bars", |c| c.music.live_bars)).under(k!("Island")),
        row(k!("Clock while music plays"), k!("On the closed island, between the cover and the bars"), toggle("music", "clock", |c| c.music.clock)),
        row(k!("Island in the music's colour"), k!("While something plays"), toggle("music", "tint", |c| c.music.tint)),
        row(k!("Only icons on the buttons"), k!("Under the record: the apps' icons, without their names"), toggle("music", "icons_only", |c| c.music.icons_only)),
        row(k!("Synced lyrics"), k!("Fetched from LRCLIB using only the song title and artist"), toggle("music", "lyrics", |c| c.music.lyrics)).under(k!("Lyrics")),
        row(k!("Lyrics on closed island"), k!("Show the current line on the closed island while playing"), toggle("music", "closed_lyrics", |c| c.music.closed_lyrics)).only(|c| c.music.lyrics),
        row(k!("Pin lyrics over maximised windows"), k!("Keep closed-island lyrics visible instead of shrinking to a thin line"), toggle("music", "pin_closed_lyrics", |c| c.music.pin_closed_lyrics)).only(|c| c.music.lyrics && c.music.closed_lyrics),
    ]
}

fn notifications() -> Vec<Row> {
    let popup = |key: &'static str, get: fn(&Config) -> bool| toggle("popups", key, get);
    let shown = |c: &Config| c.notifications.enabled;
    vec![
        row(k!("Do not disturb"), k!("Windows' own switch: new ones wait quietly"), Control::Quiet).under(k!("From other programs")),
        row(k!("Show notifications"), k!("Mirror Windows notifications in the island"), toggle("notifications", "enabled", |c| c.notifications.enabled)),
        row(k!("Drop down from the island"), "", popup("notifications", |c| c.popups.notifications)).only(shown),
        row(k!("Notification time"), k!("How long a notification stays on the island"), slider("popups", "notification_ms", 2000.0, 20_000.0, 1000.0, " ms", |c| c.popups.notification_ms as f32)).only(|c| c.notifications.enabled && c.popups.notifications),
        row(k!("Only on the island"), k!("Windows' own in the corner stays away; calls and alarms still come there"), toggle("notifications", "once", |c| c.notifications.once)).only(shown),
        row(k!("Pop up when Windows' banners are off"), k!("Turn off an app's banners in Windows to see it only here"), toggle("notifications", "without_banners", |c| c.notifications.without_banners)).only(shown),
        row(k!("Offer login codes"), k!("A code from a message is one click from the clipboard"), toggle("notifications", "codes", |c| c.notifications.codes)).only(shown),
        row(k!("Windows shows its own banners too"), k!("You can switch them off there"), Control::Button { words: k!("Open settings"), does: Does::Open("ms-settings:notifications") }).only(|c| c.notifications.enabled && !c.notifications.once),
        row(k!("Muted apps"), k!("These never pop up"), Control::Muted).only(shown),
        row(k!("Volume"), "", popup("volume", |c| c.popups.volume)).under(k!("From this PC")),
        row(k!("Brightness"), "", popup("brightness", |c| c.popups.brightness)),
        row(k!("Microphone mute"), "", popup("mic", |c| c.popups.mic)),
        row(k!("Microphone and camera"), k!("When an app starts to use them"), popup("in_use", |c| c.popups.in_use)),
        row(k!("Caps Lock"), "", popup("caps_lock", |c| c.popups.caps_lock)),
        row(k!("Bluetooth devices"), "", popup("bluetooth", |c| c.popups.bluetooth)),
        row(k!("Bluetooth devices disconnecting"), "", popup("bluetooth_gone", |c| c.popups.bluetooth_gone)),
        row(k!("Wi-Fi"), k!("When a network connects or disconnects"), popup("wifi", |c| c.popups.wifi)),
        row(k!("Popup time"), k!("How long volume, caps lock… popups stay"), slider("popups", "duration_ms", 800.0, 5000.0, 100.0, " ms", |c| c.popups.duration_ms as f32)),
        row(
            k!("Agents in T3 Code"),
            k!("When one asks something or fails"),
            choice("popups", "agents", &[("off", k!("Off")), ("needed", k!("When needed")), ("all", k!("Also when done"))], |c| match c.popups.agents {
                Agents::Off => "off",
                Agents::Needed => "needed",
                Agents::All => "all",
            }),
        )
        .under("T3 Code"),
    ]
}

fn clipboard() -> Vec<Row> {
    let kept = |c: &Config| c.clipboard.enabled;
    vec![
        row(k!("Clipboard history"), k!("Keep what you copy"), toggle("clipboard", "enabled", |c| c.clipboard.enabled)).under(k!("What you copied")),
        row(k!("Paste on click"), k!("Clicking an item also pastes it where you were typing"), toggle("clipboard", "paste_on_click", |c| c.clipboard.paste_on_click)).only(kept),
        row(k!("Keep password copies"), k!("Hidden on screen and encrypted for your Windows account"), toggle("clipboard", "capture_private", |c| c.clipboard.capture_private)).only(kept),
        row(k!("Items to keep"), k!("Pinned items are always kept"), slider("clipboard", "max_items", 20.0, 500.0, 10.0, "", |c| c.clipboard.max_items as f32)).only(kept),
        row(k!("Apps not kept"), k!("Their copies stay out of the history"), Control::Skipped).only(kept),
        row(k!("Copy screenshots"), k!("Ready to paste; each one is saved in your Screenshots folder too"), toggle("screenshots", "copy", |c| c.screenshots.copy)).under(k!("Screenshots")),
        row(k!("Screenshots wait on the island"), k!("To drag into a chat, draw on or delete; also those of Win+Shift+S and other tools"), toggle("screenshots", "wait", |c| c.screenshots.wait)),
        row(k!("How long they wait"), k!("Longer while the pointer is on one"), slider("screenshots", "wait_secs", 2.0, 20.0, 1.0, " s", |c| c.screenshots.wait_ms() as f32 / 1000.0)).only(|c| c.screenshots.wait),
    ]
}

/// The Windows key opens our Start, and Win+S too.
fn takes_win(c: &Config) -> bool {
    c.taskbar.win_keys && c.taskbar.start_opens == Opens::Own
}

fn caps(what: &'static str, keys: fn(&Config) -> String, on: fn(&Config) -> bool) -> Row {
    row(what, "", Control::Caps { keys, on })
}

fn shortcuts() -> Vec<Row> {
    let always = |_: &Config| true;
    let dock = |c: &Config| c.taskbar.enabled;
    // Our Start is the dock's: without one the key is Windows' own.
    let start = |c: &Config| c.taskbar.enabled && takes_win(c);
    vec![
        row(
            k!("In place of the Windows key"),
            k!("If yours is broken: for Start and every shortcut"),
            choice("keys", "win_from", &[("off", k!("Off")), ("right_alt", k!("Right Alt")), ("left_alt", k!("Left Alt")), ("right_ctrl", k!("Right Ctrl"))], |c| match c.keys.win_from {
                WinFrom::Off => "off",
                WinFrom::RightAlt => "right_alt",
                WinFrom::LeftAlt => "left_alt",
                WinFrom::RightCtrl => "right_ctrl",
            }),
        )
        .under(k!("Taken over from Windows")),
        row(
            k!("Windows key"),
            k!("Opens Start and search from here, and so does Win+S"),
            Control::Flip {
                table: "taskbar",
                get: takes_win,
                keys: |on| if on { &[("start_opens", "\"halong\""), ("win_keys", "true")] } else { &[("win_keys", "false")] },
            },
        )
        .only(dock),
        row(
            "Alt+Tab",
            k!("Live window switcher; type to filter, Del closes"),
            Control::Flip { table: "general", get: |c| c.general.alt_tab == Opens::Own, keys: |on| if on { &[("alt_tab", "\"halong\"")] } else { &[("alt_tab", "\"windows\"")] } },
        ),
        row(k!("Volume keys"), k!("The island shows the volume instead of the Windows bubble"), toggle("popups", "volume", |c| c.popups.volume)),
        row("Win+V", k!("What you copied, with pictures and a search"), toggle("keys", "clips", |c| c.keys.clips)),
        row("Win+A", k!("Quick Controls"), toggle("keys", "quick", |c| c.keys.quick)),
        row("Win+N", k!("Notifications"), toggle("keys", "notifications", |c| c.keys.notifications)),
        row("Win+B", k!("Icons by the clock"), toggle("keys", "tray", |c| c.keys.tray)),
        row(k!("Win+Ctrl+V"), k!("Volume per app"), toggle("keys", "sound", |c| c.keys.sound)),
        row(k!("Win+Comma"), k!("Opens and closes these settings"), toggle("keys", "settings", |c| c.keys.settings)),
        row("Win+T", k!("Along the apps on the dock, with the arrow keys and Enter"), toggle("keys", "apps", |c| c.keys.apps)).only(dock),
        row(k!("Open island key"), k!("Opens or closes the island from any app"), choice("island", "key", ISLAND_KEYS, |c| chosen_key(ISLAND_KEYS, c.island.key))).under(k!("Keys of its own")),
        row(k!("Search key"), k!("Opens the Search tab from any app"), choice("search", "key", SEARCH_KEYS, |c| chosen_key(SEARCH_KEYS, c.search.key))),
        row(k!("All windows key"), k!("Shows every open window at once, to pick one"), choice("general", "all_windows_key", WINDOWS_KEYS, |c| chosen_key(WINDOWS_KEYS, c.general.all_windows_key))),
        // Nobody gets in front of Windows' own view (`switcher`), so Windows has to
        // press our key.
        row(
            k!("Three fingers up on the touchpad"),
            k!("Give this swipe the key above, in the touchpad settings of Windows"),
            Control::Button { words: k!("Open settings"), does: Does::Open("ms-settings:devices-touchpad") },
        )
        .only(|c| crate::winver::is_11() && !c.general.all_windows_key.is("off")),
        row(k!("Screenshot key"), k!("Pick an area or a window, from any app"), choice("screenshots", "key", SHOT_KEYS, |c| chosen_key(SHOT_KEYS, c.screenshots.key))),
        caps(k!("Start and search"), |_| "Win".into(), start).under(k!("All shortcuts")),
        caps(k!("Open or switch to an app on the dock"), |_| "Win + 1…9".into(), dock),
        caps(k!("New window of that app"), |_| "Win + Shift + 1…9".into(), dock),
        caps(k!("Along the apps on the dock, with the arrow keys and Enter"), |_| "Win + T".into(), |c| c.keys.apps && c.taskbar.enabled),
        caps(k!("Quick Controls"), |_| "Win + A".into(), |c| c.keys.quick),
        caps(k!("Notifications"), |_| "Win + N".into(), |c| c.keys.notifications),
        caps(k!("Apps in the background"), |_| "Win + B".into(), |c| c.keys.tray && c.taskbar.enabled),
        caps(k!("What you copied"), |_| "Win + V".into(), |c| c.keys.clips),
        caps(k!("Sound"), |_| "Win + Ctrl + V".into(), |c| c.keys.sound),
        caps(k!("Settings"), |_| "Win + ,".into(), |c| c.keys.settings),
        caps(k!("Switch windows"), |_| "Alt + Tab".into(), |c| c.general.alt_tab == Opens::Own),
        caps(k!("All windows at once"), |c| spaced(&c.general.all_windows_key.to_string()), |c| !c.general.all_windows_key.is("off")),
        caps(k!("Open island"), |c| spaced(&c.island.key.to_string()), |c| !c.island.key.is("off")),
        caps(k!("Search"), |c| spaced(&c.search.key.to_string()), |c| !c.search.key.is("off")),
        caps(k!("Screenshot"), |c| spaced(&c.screenshots.key.to_string()), |c| !c.screenshots.key.is("off")),
        caps(k!("Preview files with Space"), |_| "Space".into(), |c| c.preview.enabled),
        caps(k!("Open a result as administrator"), |_| "Ctrl + Enter".into(), start),
        caps(k!("Close"), |_| "Esc".into(), always),
        note(k!("While a window that runs as administrator is in front, Windows keeps these keys to itself.")),
    ]
}

/// "Alt+Space" as its two keys.
fn spaced(keys: &str) -> String {
    if keys == "Off" {
        return tr("Off").into();
    }
    keys.split('+').map(str::trim).collect::<Vec<_>>().join(" + ")
}

fn ai() -> Vec<Row> {
    vec![
        row("Codex", k!("What is left of your plan, from what Codex writes down on this PC"), toggle("limits", "codex", |c| c.limits.codex)).under(k!("Where the numbers come from")),
        row("Claude", k!("What is left of your plan, from the Claude app and Claude Code on this PC"), toggle("limits", "claude", |c| c.limits.claude)),
        row("T3 Code", k!("The plans of all accounts you use in it"), toggle("limits", "t3", |c| c.limits.t3)),
        row("Claude Code", k!("Its status line also tells when limits start over. It never sees your account."), Control::Block(&limits::Line)),
        row(k!("Something else"), k!("A JSON file or an https:// address"), Control::Text(Typed::Limits)),
        row(k!("Limits from somewhere else"), k!("Any program or script can write one"), Control::Block(&limits::Own)),
        row(k!("Accounts"), k!("Where each one is shown"), Control::Block(&limits::Accounts)),
        row(
            k!("How much to show"),
            k!("A click always shows everything"),
            choice("limits", "detail", &[("rings", k!("Only rings")), ("numbers", k!("Numbers")), ("names", k!("Names too"))], |c| match c.limits.detail {
                Detail::Rings => "rings",
                Detail::Numbers => "numbers",
                Detail::Names => "names",
            }),
        )
        .under(k!("On the dock")),
        row(
            k!("Numbers and rings show"),
            "",
            choice("limits", "count", &[("left", k!("What is left")), ("used", k!("What is used"))], |c| match c.limits.count {
                Count::Left => "left",
                Count::Used => "used",
            }),
        ),
        row(
            k!("Which limit"),
            k!("A plan can have several"),
            choice("limits", "number", &[("fullest", k!("The most used")), ("session", k!("Session")), ("week", k!("Week"))], |c| match c.limits.number {
                Number::Fullest => "fullest",
                Number::Session => "session",
                Number::Week => "week",
            }),
        ),
        row(k!("Tell me about my limits"), k!("When one is nearly used up, and when it is back: while the dock shows them"), toggle("limits", "warn", |c| c.limits.warn)),
        row(k!("Assistants"), k!("Click one to show or hide it in the AI tab"), Control::AiAssistants).under(k!("The AI tab")),
        row(k!("Add your own"), k!("AI apps on this PC, a website, or any program"), Control::AiAdd),
    ]
}

fn accounts() -> Vec<Row> {
    vec![
        row(k!("Town"), k!("Weather comes from Open-Meteo once you choose one"), Control::Text(Typed::Town)).under(k!("Weather")),
        row(k!("Temperature"), "", choice("widgets", "units", &[("auto", k!("Auto")), ("celsius", "°C"), ("fahrenheit", "°F")], |c| c.widgets.units.name())),
        row(k!("Add a calendar"), k!("Private .ics address from Google, Outlook or Apple"), Control::Text(Typed::Calendar)).under(k!("Calendars")),
        row(k!("Your calendars"), k!("Google Calendar, Outlook or Todoist, by their secret link"), Control::Calendars),
        row(k!("A note before events"), k!("On the island, 10 minutes before each one starts"), toggle("calendar", "notes", |c| c.calendar.notes)),
        row(k!("Name on GitHub"), k!("Shows public contributions of this user"), Control::Text(Typed::Key { table: "widgets", key: "github_user", hint: k!("User name"), get: |c| &c.widgets.github_user })).under("GitHub"),
        row(k!("GitHub activity"), k!("A second page in the Widgets tab"), toggle("widgets", "github", |c| c.widgets.github)),
    ]
}

fn privacy() -> Vec<Row> {
    vec![
        note(k!("There is no account and no tracking. Notes, clipboard and screen time live in one folder on this PC and are never sent anywhere.")).under(k!("What stays here")),
        row(k!("Remember what I copy"), k!("Copies from password managers are hidden and encrypted; the Clipboard page can leave them out"), toggle("clipboard", "enabled", |c| c.clipboard.enabled)),
        row(k!("Your data"), "", Control::Button { words: k!("Open folder"), does: Does::OpenData }),
        note(k!("Only what you switch on or add yourself: the weather (Open-Meteo), lyrics (LRCLIB), calendars and limits at the addresses you add, public contributions from GitHub, and wallpapers from Wallhaven, Picsum and Bing while you look at them. Web searches open in your browser.")).under(k!("What goes online")),
    ]
}

fn about() -> Vec<Row> {
    let mut all = vec![
        row(k!("Updates"), "", Control::Updates),
        row(k!("Quit"), k!("The Windows taskbar comes back at once"), Control::Button { words: k!("Quit"), does: Does::Quit }),
        row(k!("Data folder"), k!("Settings and clipboard history live here"), Control::DataFolder).under(k!("Your data")),
        row(k!("Backup"), k!("Settings, notes, tasks and reminders in one file"), Control::Backup),
        reset::back_to_first(),
    ];
    all.extend(safety::take_over_smooth());
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::edit::{set_value, toml_string};
    use crate::settings::model::slider_toml;

    /// What a row writes, with what it shows now.
    fn writes(r: &Row, c: &Config) -> Vec<(&'static str, &'static str, String)> {
        match &r.control {
            Control::Toggle { table, key, get } => vec![(*table, *key, get(c).to_string())],
            Control::Flip { table, get, keys } => keys(get(c)).iter().map(|(k, v)| (*table, *k, v.to_string())).collect(),
            Control::Choice { table, key, get, .. } => vec![(*table, *key, toml_string(get(c)))],
            Control::Slider { table, key, step, get, .. } => vec![(*table, *key, slider_toml(get(c), *step))],
            Control::Text(Typed::Key { table, key, get, .. }) => vec![(*table, *key, toml_string(get(c)))],
            _ => Vec::new(),
        }
    }

    #[test]
    fn every_row_writes_a_key_the_config_accepts() {
        let c = Config::default();
        // With anything written in it, it isn't a new start any more.
        let mut used = c.clone();
        used.general.welcomed = true;
        for (table, key, value) in pages().iter().flat_map(|p| &p.rows).flat_map(|r| writes(r, &c)) {
            let parsed = crate::config::parse(&set_value("", table, key, &value));
            assert!(parsed.is_ok(), "{table}.{key} = {value}: {:?}", parsed.err());
            // Until it is moved, the opacity shown is the theme's own.
            if key == "opacity" {
                assert_eq!(parsed.unwrap().active_theme().tint, c.active_theme().tint);
                continue;
            }
            // Off while Show desktop is, whatever it is set to.
            if key != "desktop_line" {
                assert_eq!(parsed.unwrap(), used, "{table}.{key} default must round-trip");
            }
        }
    }

    #[test]
    fn a_switch_for_several_keys_writes_what_it_then_shows() {
        for r in pages().iter().flat_map(|p| &p.rows) {
            let Control::Flip { table, get, keys } = r.control else { continue };
            for on in [true, false] {
                let text = keys(on).iter().fold(String::new(), |t, (k, v)| set_value(&t, table, k, v));
                assert_eq!(get(&crate::config::parse(&text).expect("config")), on, "{} {on}", r.label);
            }
        }
        // Without the key Start is still ours by a click.
        let off = crate::config::parse("[taskbar]\nwin_keys = false\n").unwrap();
        assert!(!takes_win(&off) && off.taskbar.start_opens == Opens::Own);
    }

    #[test]
    fn without_the_dock_no_shortcut_says_that_start_is_ours() {
        let rows = shortcuts();
        let row = |label: &str| rows.iter().find(|r| r.label == label).unwrap();
        for on in [true, false] {
            let mut c = Config::default();
            c.taskbar.enabled = on;
            assert_eq!(row("Windows key").shows(&c), on);
            for label in ["Start and search", "Open a result as administrator"] {
                let Control::Caps { on: lit, .. } = row(label).control else { panic!("{label}") };
                assert_eq!(lit(&c), on, "{label}");
            }
        }
    }

    #[test]
    fn choice_options_are_valid_values() {
        for r in pages().iter().flat_map(|p| &p.rows) {
            if let Control::Choice { table, key, options, .. } = r.control {
                for (v, _) in options {
                    assert!(crate::config::parse(&set_value("", table, key, &toml_string(v))).is_ok(), "{table}.{key} = {v}");
                }
            }
        }
    }

    /// Those one chooses in a way of their own, or nowhere on purpose.
    const NO_ROW: [&str; 34] = [
        // Blocks and whole rows of their own.
        "general.language", "general.accent", "general.windows_accent", "wallpapers.folder", "wallpapers.from", "music.player", "widgets.place", "clipboard.skip_apps", "notifications.muted_apps", "taskbar.hidden_apps", "taskbar.tray_shown",
        "taskbar.tray_hidden", "limits.accounts", "limits.sources",
        // Chosen where it is seen: by dragging, on an app's menu, on the first day.
        "taskbar.pinned", "taskbar.windows_pins", "taskbar.start_pinned", "taskbar.tray_order", "taskbar.status_order", "taskbar.app_icons", "general.welcomed", "ai.hidden", "ai.order", "ai.apps",
        // For the file only.
        "general.fixed_monitor", "island.slim_w", "island.games", "search.new_window", "taskbar.preview", "taskbar.search_opens", "general.updates", "limits.enabled", "limits.look", "limits.names",
    ];

    /// The keys there are, from the config's own text.
    fn keys_of_the_config() -> Vec<String> {
        const SOURCE: &str = include_str!("../config/mod.rs");
        let of = |name: &str, table: &str| -> Vec<String> {
            let from = SOURCE.find(&format!("pub struct {name} {{")).unwrap_or_else(|| panic!("{name}"));
            let body = &SOURCE[from..from + SOURCE[from..].find("\n}").expect("its end")];
            body.lines().filter_map(|l| l.trim().strip_prefix("pub ")?.split_once(':')).map(|(k, _)| format!("{table}.{k}")).filter(|k| !k.contains("struct")).collect()
        };
        [
            ("General", "general"), ("IslandCfg", "island"), ("PopupsCfg", "popups"), ("MusicCfg", "music"), ("CalendarCfg", "calendar"), ("ClipboardCfg", "clipboard"), ("NotificationsCfg", "notifications"), ("TaskbarCfg", "taskbar"),
            ("TaskMgrCfg", "taskmgr"), ("ScreenTimeCfg", "screentime"), ("WidgetsCfg", "widgets"), ("WallpapersCfg", "wallpapers"), ("PreviewCfg", "preview"), ("SearchCfg", "search"), ("ScreenshotsCfg", "screenshots"), ("HomeCfg", "home"), ("KeysCfg", "keys"),
            ("AiCfg", "ai"),
        ]
        .into_iter()
        .flat_map(|(name, table)| of(name, table))
        .collect()
    }

    #[test]
    fn every_key_has_a_row() {
        let c = Config::default();
        let all: Vec<String> = pages().iter().flat_map(|p| &p.rows).flat_map(|r| writes(r, &c)).map(|(t, k, _)| format!("{t}.{k}")).collect();
        let keys = keys_of_the_config();
        assert!(keys.len() > 120, "{}", keys.len());
        for key in &keys {
            assert!(all.contains(key) || NO_ROW.contains(&key.as_str()), "{key} can't be changed in Settings");
        }
        for key in &all {
            assert!(keys.contains(key) || key.starts_with("limits."), "no such key: {key}");
        }
    }

    #[test]
    fn no_page_says_an_older_name_and_each_has_its_own_title_and_sign() {
        let all = pages();
        for (i, p) in all.iter().enumerate() {
            assert!(all[i + 1..].iter().all(|q| q.title != p.title && q.glyph != p.glyph), "{}", p.title);
            assert!(p.rows.iter().any(|r| r.section.is_some()) || p.rows.len() < 4, "{}", p.title);
            for r in &p.rows {
                let words = match &r.control {
                    Control::Choice { options, .. } => options.iter().map(|(_, l)| *l).collect(),
                    _ => Vec::new(),
                };
                for s in [r.label, r.desc].into_iter().chain(words) {
                    assert!(!s.contains("PixelPerch"), "{}: {s}", p.title);
                }
            }
        }
        // Those that are opened from elsewhere, by their title.
        for title in ["AI", "Taskbar", "Data & about"] {
            assert!(all.iter().any(|p| p.title == title), "{title}");
        }
    }
}
