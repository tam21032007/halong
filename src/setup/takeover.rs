//! What of Smooth's settings is taken over when somebody asks for it (Settings,
//! Data & about). Only what means the same here and does something, and only
//! from the text of its file: in Smooth's folder nothing is changed.

use std::time::Duration;

use toml::{Table, Value};

use crate::calendar::feeds::{self, Check};

/// A table of config.toml, a key in it, and its value as TOML.
pub type Key = (&'static str, &'static str, String);

#[derive(Debug, Default, PartialEq)]
pub struct Taken {
    pub keys: Vec<Key>,
    /// Links of calendars. They are kept sealed, not in config.toml.
    pub calendars: Vec<String>,
}

/// Smooth's word for something, and ours.
type Words = &'static [(&'static str, &'static str)];

const LANGUAGES: Words = &[
    ("auto", crate::i18n::SYSTEM), ("en", "en"), ("de", "de"), ("es", "es"), ("fr", "fr"), ("ja", "ja"), ("ko", "ko"), ("pt", "pt-BR"),
    ("ru", "ru"), ("tr", "tr"), ("vi", "vi"), ("zh-cn", "zh-CN"), ("zh-tw", "zh-TW"),
];
const THEMES: Words = &[("dark", "glass"), ("light", "light"), ("auto", crate::config::AUTO_THEME)];
const SPEEDS: Words = &[("relaxed", "calm"), ("normal", "normal"), ("snappy", "quick")];
const ENGINES: Words = &[("google", "google"), ("duck-duck-go", "duckduckgo"), ("bing", "bing"), ("brave", "brave")];
const APPS_ON: Words = &[("everywhere", "all"), ("main-and-own", "main"), ("own", "screen")];
/// The islands on its bar, and our switch for each.
const ISLANDS: Words = &[
    ("memory", "memory"), ("cpu", "cpu"), ("disk", "disk"), ("ai", "limits"), ("network", "traffic"), ("screen-time", "screentime"),
    ("show-desktop", "desktop"), ("github", "github"), ("wallpaper", "wallpaper"),
];
/// The same as they stand in `[taskbar] status_order`. Its island with the time
/// has all of Windows' signs on it.
const PLACES: [(&str, &[&str]); 11] = [
    ("apps", &["apps"]), ("memory", &["memory"]), ("cpu", &["cpu"]), ("disk", &["disk"]), ("ai", &["limits"]), ("network", &["traffic"]), ("screen-time", &["screentime"]),
    ("github", &["github"]), ("wallpaper", &["wallpaper"]), ("tray", &["tray"]), ("status", &["camera", "mic", "language", "network", "sound", "quick", "battery", "clock"]),
];
/// The parts of its home panel, and ours.
const HOME: Words = &[("media", "music"), ("timer", "timer"), ("stash", "stash"), ("todo", "todo"), ("notifications", "notifications"), ("calendar", "calendar")];
/// How large its icons are when nobody has changed that (px at 100 %).
const ICON_SIZE: f64 = 26.0;
/// `[ai]` there is `[limits]` here, key by key.
const LIMITS: [&str; 9] = ["t3", "claude", "codex", "sources", "number", "count", "detail", "warn", "accounts"];

fn ours(words: Words, theirs: &str) -> Option<&'static str> {
    words.iter().find(|(t, _)| *t == theirs).map(|(_, o)| *o)
}

struct Theirs(Table);

impl Theirs {
    fn get(&self, table: &str, key: &str) -> Option<&Value> {
        self.0.get(table)?.get(key)
    }

    fn on(&self, table: &str, key: &str) -> Option<bool> {
        self.get(table, key)?.as_bool()
    }

    fn number(&self, table: &str, key: &str) -> Option<f64> {
        let v = self.get(table, key)?;
        v.as_float().or_else(|| v.as_integer().map(|n| n as f64)).filter(|v| v.is_finite())
    }

    fn part(&self, table: &str, key: &str) -> Option<f64> {
        self.number(table, key).filter(|v| (0.0..=1.0).contains(v))
    }

    fn word(&self, table: &str, key: &str) -> Option<&str> {
        self.get(table, key)?.as_str()
    }

    fn list(&self, table: &str, key: &str) -> Option<Vec<&str>> {
        Some(self.get(table, key)?.as_array()?.iter().filter_map(Value::as_str).collect())
    }
}

impl Taken {
    fn put(&mut self, table: &'static str, key: &'static str, value: Option<impl Into<Value>>) {
        let Some(value) = value.map(|v| v.into().to_string()) else { return };
        // A value is one line of config.toml (`settings::edit`).
        if !value.contains('\n') {
            self.keys.push((table, key, value));
        }
    }
}

/// A pin of Smooth's as the dock's. Its games are links to Steam, as here.
fn pin(id: &str) -> Option<String> {
    let game = crate::search::steam::game_of(id).is_some();
    match () {
        _ if id.is_empty() || (id.starts_with("steam:") && !game) => None,
        _ if id.contains(":\\") => Some(id.into()),
        _ => Some(crate::taskbar::pins::entry_of(id)),
    }
}

/// An app of Smooth's by the key of the dock's button for it.
fn button(id: &str, folder: impl Fn(&str) -> Option<String>) -> String {
    crate::taskbar::pins::expand_known_folder(id, folder).to_lowercase()
}

/// `text`: Smooth's config.toml. `folder`: where a `{GUID}` of Windows' is.
pub fn from_smooth(text: &str, folder: impl Fn(&str) -> Option<String>) -> Taken {
    let mut out = Taken::default();
    let Ok(all) = text.trim_start_matches('\u{FEFF}').parse::<Table>() else { return out };
    let t = Theirs(all);
    let word = |words: Words, table: &str, key: &str| t.word(table, key).and_then(|w| ours(words, w));
    let same = |table: &str, key: &str| t.word(table, key);

    out.put("general", "language", word(LANGUAGES, "general", "language"));
    out.put("general", "size", same("general", "size"));
    out.put("general", "name", same("general", "name").filter(|n| !n.is_empty()));
    out.put("general", "clock", same("general", "clock"));
    out.put("general", "week", t.on("general", "week_starts_monday").map(|monday| if monday { "monday" } else { "sunday" }));
    out.put("general", "alt_tab", t.on("general", "alt_tab").map(|on| if on { "halong" } else { "windows" }));
    out.put("popups", "volume", t.on("general", "media_keys"));
    out.put("keys", "clips", t.on("general", "clips_key"));
    // One switch there: Start, Search, the numbers, and these.
    for key in ["quick", "notifications", "sound", "tray"] {
        out.put("keys", key, t.on("general", "win_key"));
    }

    out.put("", "theme", word(THEMES, "look", "theme"));
    // How solid the glass is means the same here (`config::palette`).
    out.put("island", "opacity", t.part("look", "tint").map(|v| (v * 100.0).round() as i64));
    out.put("general", "movement", same("look", "style"));
    out.put("taskbar", "speed", word(SPEEDS, "look", "speed"));
    out.put("general", "glass", same("look", "glass"));
    out.put("general", "font", same("look", "font").filter(|f| !f.is_empty()));
    // There the glass keeps its own colour, and only what lies on it takes the cover's.
    out.put("music", "cover_colour", t.on("look", "album_colour"));
    out.put("music", "title_moves", t.on("look", "marquee"));
    match t.word("look", "accent") {
        Some("windows") => out.put("general", "windows_accent", Some(true)),
        // Empty: from the wallpaper, as here. Windows' would go before one's own.
        accent => {
            let own = accent.filter(|a| a.starts_with('#'));
            out.put("general", "windows_accent", own.map(|_| false));
            out.put("general", "accent", own);
        }
    }

    out.put("taskbar", "enabled", t.on("general", "replace_taskbar"));
    let win_key = t.on("general", "win_key");
    out.put("taskbar", "win_keys", win_key);
    if win_key == Some(true) {
        out.put("taskbar", "start_opens", Some("halong"));
    }
    out.put("taskbar", "edge", same("bar", "edge"));
    out.put("taskbar", "monitors", t.on("bar", "all_screens").map(|all| if all { "all" } else { "primary" }));
    out.put("taskbar", "apps", word(APPS_ON, "bar", "apps_on"));
    out.put("taskbar", "panels", t.on("bar", "floating_panels").map(|float| if float { "float" } else { "grow" }));
    let (least, most) = (f64::from(crate::config::ICONS_MIN), f64::from(crate::config::ICONS_MAX));
    out.put("taskbar", "icons", t.number("bar", "icon_size").map(|px| (px / ICON_SIZE * 100.0).round().clamp(least, most) as i64));
    out.put("taskbar", "labels", t.on("bar", "labels"));
    if let Some(hide) = t.word("bar", "hide") {
        out.put("taskbar", "autohide", Some(hide != "never"));
        out.put("taskbar", "hide", ours(&[("covered", "touched"), ("always", "always")], hide));
    }
    out.put("taskbar", "under", t.on("bar", "reserve_space").map(|keeps| !keeps));
    out.put("taskbar", "zoom", t.on("bar", "magnify"));
    out.put("taskbar", "middle_close", t.on("bar", "middle_click_closes"));
    out.put("taskbar", "disk_shows", same("bar", "disk"));
    if let Some(order) = t.list("bar", "order") {
        for (island, key) in ISLANDS {
            out.put("taskbar", key, Some(order.contains(island)));
        }
        let places = order.iter().filter_map(|i| PLACES.iter().find(|(theirs, _)| theirs == i)).flat_map(|(_, ours)| ours.iter().copied());
        out.put("taskbar", "status_order", Some(places.collect::<Vec<_>>()));
    }
    for (theirs, key) in [("pins", "pinned"), ("start_pins", "start_pinned")] {
        out.put("taskbar", key, t.list("bar", theirs).map(|l| l.into_iter().filter_map(pin).collect::<Vec<_>>()));
    }
    out.put("taskbar", "hidden_apps", t.list("bar", "hidden_apps").map(|l| l.into_iter().map(|id| button(id, &folder)).collect::<Vec<_>>()));
    if let Some(icons) = t.get("bar", "icons").and_then(Value::as_table).filter(|i| !i.is_empty()) {
        out.put("taskbar", "app_icons", Some(icons.iter().map(|(id, icon)| (button(id, &folder), icon.clone())).collect::<Table>()));
    }

    for (theirs, key) in HOME {
        out.put("home", key, t.on("home", theirs));
    }
    out.put("widgets", "focus_minutes", t.get("home", "focus_minutes").and_then(Value::as_integer).map(|m| m.clamp(1, 240)));
    out.put("widgets", "units", t.word("weather", "units"));
    if let Some(town) = t.get("weather", "town") {
        let of = |key: &str| town.get(key).and_then(Value::as_str).filter(|s| !s.is_empty());
        // Its region is written in Smooth's language, and we look places up in
        // English.
        let region = of("region").filter(|_| t.word("general", "language") == Some("en"));
        out.put("widgets", "place", of("name").map(|n| region.map_or(n.to_string(), |r| format!("{n}, {r}"))));
    }
    if let Some(user) = t.word("feeds", "github").filter(|u| !u.is_empty()) {
        out.put("widgets", "github_user", Some(user));
        out.put("widgets", "github", t.list("bar", "order").map(|o| o.contains(&"github")));
    }
    out.put("clipboard", "enabled", t.on("feeds", "clipboard"));
    out.put("search", "engine", word(ENGINES, "search", "engine"));
    out.put("search", "files", t.on("search", "files"));
    out.put("taskbar", "start_recent", t.on("search", "recent"));
    out.put("taskbar", "start_all_apps", t.on("search", "all_apps"));

    out.put("popups", "notifications", t.on("alerts", "in_pill"));
    out.put("popups", "notification_ms", t.get("alerts", "seconds").and_then(Value::as_integer).map(|s| s.clamp(2, 60) * 1000));
    out.put("popups", "agents", same("alerts", "agents"));
    out.put("notifications", "codes", t.on("alerts", "codes"));
    out.put("screenshots", "wait", t.on("alerts", "shots"));
    out.put("island", "hide_in_fullscreen", t.on("games", "step_aside"));
    out.put("island", "games", t.list("games", "exes").filter(|l| !l.is_empty()).map(|l| l.into_iter().map(String::from).collect::<Vec<_>>()));
    for key in LIMITS {
        out.put("limits", key, t.get("ai", key).cloned());
    }

    out.calendars = t.list("feeds", "calendars").unwrap_or_default().into_iter().map(String::from).collect();
    out
}

/// The colour of the album's cover went over the whole island once, where Smooth
/// means only what lies on its glass. Settings that were taken over like that
/// are put right, once: `cover_colour` stands in them from then on. `before`: the
/// settings from before they were taken over.
fn mended(now: &str, before: &str) -> bool {
    let says = |text: &str, key: &str| text.parse::<Table>().ok().and_then(|t| t.get("music")?.get(key)?.as_bool());
    says(now, "tint") == Some(true) && says(now, "cover_colour").is_none() && says(before, "tint") != Some(true)
}

/// Does that, in the data folder `dir`.
pub fn mend(dir: &std::path::Path) {
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).ok();
    let before = read(dir.join(super::older::BEFORE_SMOOTH).join("config.toml"));
    let (Some(now), Some(before)) = (read(dir.join("config.toml")), before) else { return };
    if mended(&now, &before)
        && let Err(e) = crate::settings::edit::save_keys("music", &[("tint", "false"), ("cover_colour", "true")])
    {
        crate::log::debug(&format!("the island keeps the music's colour: {e}"));
    }
}

/// Follows these calendars, one after the other, as with "Paste link".
pub fn follow(calendars: Vec<String>) {
    if calendars.is_empty() {
        return;
    }
    crate::net::spawn("calendars", move || {
        for link in calendars {
            feeds::add(&link);
            while feeds::check() == Check::Checking {
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{self, BarDisk, BarEdge, BarHide, BarMonitors, BarSpeed, Opens};
    use crate::settings::edit::accepted;

    /// Made up, as Smooth writes it.
    const FILE: &str = r##"
[general]
language = "zh-cn"
name = "A"
size = "large"
replace_taskbar = true
win_key = true
alt_tab = true
media_keys = false
clips_key = false
clock = "h24"
week_starts_monday = false

[look]
theme = "light"
glass = "wallpaper"
font = "Inter"
marquee = false
tint = 0.62
accent = "#336699"
style = "calm"
speed = "snappy"
album_colour = true

[bar]
edge = "top"
order = ["memory", "cpu", "status", "pill", "apps", "github"]
all_screens = false
apps_on = "own"
hide = "covered"
reserve_space = false
icon_size = 32.5
floating_panels = true
labels = false
magnify = false
middle_click_closes = true
disk = "activity"
pins = ["Made.Up_1!App", 'C:\Tools\a.exe', "steam://rungameid/10"]
hidden_apps = ['{6D80}\B\B.exe']
tray_pins = []

[bar.icons]
"Made.Up_1!App" = 'C:\x.png'

[home]
media = false
calendar = false
focus_minutes = 45

[weather]
units = "fahrenheit"

[weather.town]
name = "Testville"
region = "Somewhere"
lat = 1.0
lon = 2.0

[search]
engine = "duck-duck-go"
files = false
recent = false

[alerts]
in_pill = true
codes = false
seconds = 10
agents = "needed"
shots = false
muted = ["Made.Up_2!App"]

[games]
step_aside = false
exes = ["game.exe"]

[feeds]
github = "someone"
calendars = ["https://example.com/a.ics"]
clipboard = true

[ai]
t3 = false
number = "week"
sources = ["https://example.com/a.json"]

[ai.accounts]
claude = "panel"
"##;

    fn folder(guid: &str) -> Option<String> {
        (guid == "{6D80}").then(|| r"C:\Program Files".into())
    }

    #[test]
    fn smooths_settings_mean_the_same_here() {
        let taken = from_smooth(FILE, folder);
        let (text, n) = accepted("# mine\n[taskbar]\nclock = false\n", &taken.keys);
        assert_eq!(n, taken.keys.len(), "all of them are understood here");
        assert!(text.starts_with("# mine\n") && text.contains("clock = false"), "the rest stays");
        let c = config::parse(&text).unwrap();

        assert_eq!((c.general.language.as_str(), c.general.alt_tab), ("zh-CN", Opens::Own));
        assert_eq!((c.theme.as_str(), c.general.accent, c.general.windows_accent), ("light", config::Rgba::parse("#336699"), false));
        assert_eq!(c.themes["light"].accent, config::accent::readable_on(config::Rgba(0x33, 0x66, 0x99, 0xFF), c.themes["light"].tint), "it shows");
        assert_eq!(c.general.movement, config::Movement::Calm);
        assert!(c.music.cover_colour && !c.music.tint && !c.music.title_moves && !c.popups.volume, "the island's glass keeps its colour");
        let g = &c.general;
        assert_eq!((g.name.as_str(), g.font.as_str(), g.clock, g.week, g.glass), ("A", "Inter", config::Hours::H24, config::WeekStart::Sunday, config::Behind::Wallpaper));
        assert_eq!((c.home.music, c.home.timer, c.home.calendar), (false, true, false));
        assert_eq!(c.island.games, ["game.exe"]);
        assert_eq!((c.general.size, &c.keys), (config::UiSize::Large, &config::KeysCfg { clips: false, ..config::KeysCfg::default() }));

        let t = &c.taskbar;
        assert_eq!((t.enabled, t.start_opens, t.win_keys), (true, Opens::Own, true));
        assert_eq!((t.edge, t.monitors, t.speed), (BarEdge::Top, BarMonitors::Primary, BarSpeed::Quick));
        assert_eq!((t.apps, t.hiding(), t.under), (config::BarApps::Screen, BarHide::Touched, true));
        assert_eq!((t.zoom, t.middle_close, t.disk_shows), (false, true, BarDisk::Activity));
        assert_eq!((t.memory, t.cpu, t.disk, t.limits, t.traffic, t.github, t.wallpaper), (true, true, false, false, false, true, false), "what stood on its bar");
        assert_eq!((t.icons, t.panels, t.labels), (125.0, config::BarPanels::Float, false));
        assert_eq!((c.search.files, t.start_recent, t.start_all_apps), (false, false, true));
        let order = config::normalize_status_order(&t.status_order);
        let at = |i| order.iter().position(|x| *x == i).unwrap();
        use config::StatusItem::{Apps, Clock, Cpu, GitHub, Memory, Network};
        assert!(at(Memory) < at(Cpu) && at(Cpu) < at(Network) && at(Network) < at(Clock) && at(Clock) < at(Apps) && at(Apps) < at(GitHub), "{order:?}");
        assert_eq!(t.pinned.as_deref(), Some(&[r"shell:AppsFolder\Made.Up_1!App".to_string(), r"C:\Tools\a.exe".into(), "steam://rungameid/10".into()][..]), "a game too");
        assert_eq!(c.search.engine, config::Engine::DuckDuckGo);
        assert_eq!(t.start_pinned, None, "never chosen there");
        assert_eq!(t.hidden_apps, [r"c:\program files\b\b.exe"], "by the key of its button");
        assert_eq!(t.app_icons.get("made.up_1!app").map(String::as_str), Some(r"C:\x.png"));
        assert!(!t.screentime);

        assert_eq!((c.widgets.place.as_str(), c.widgets.units), ("Testville", config::TempUnit::Fahrenheit));
        assert_eq!(c.popups.notification_ms, 10_000);
        assert!(!c.notifications.codes && !c.island.hide_in_fullscreen);
        assert_eq!((c.limits.t3, c.limits.claude, c.limits.number), (false, true, smooth_core::config::Number::Week));
        assert_eq!(c.limits.accounts.get("claude"), Some(&smooth_core::config::Seat::Panel));
        assert_eq!(c.limits.sources, ["https://example.com/a.json"]);
        assert_eq!(taken.calendars, ["https://example.com/a.ics"]);
        assert!(!text.contains("example.com/a.ics"), "a calendar's link is a secret");
    }

    #[test]
    fn only_what_does_something_is_taken_over_and_counted() {
        use crate::settings::{model::Control, pages::pages};
        // Whatever Settings has a row for is read by something.
        let rows: Vec<(&str, &str)> = pages()
            .into_iter()
            .flat_map(|p| p.rows)
            .flat_map(|r| match r.control {
                Control::Toggle { table, key, .. } | Control::Choice { table, key, .. } | Control::Slider { table, key, .. } => vec![(table, key)],
                Control::Flip { table, keys, .. } => keys(true).iter().map(|(k, _)| (table, *k)).collect(),
                Control::Text(crate::settings::model::Typed::Key { table, key, .. }) => vec![(table, key)],
                _ => Vec::new(),
            })
            .collect();
        // Without a switch of its own: a list, a card, or set where it shows.
        let elsewhere = [
            ("", "theme"), ("general", "language"), ("general", "accent"), ("taskbar", "pinned"), ("taskbar", "start_pinned"), ("widgets", "place"),
            ("limits", "sources"), ("limits", "accounts"), ("taskbar", "hidden_apps"), ("taskbar", "app_icons"),
            // Dragged where it shows, and one for the file.
            ("taskbar", "status_order"), ("island", "games"), ("general", "windows_accent"),
        ];
        let all = FILE.replace("theme = \"light\"", "theme = \"auto\"");
        let taken = from_smooth(&all, folder);
        for (table, key, _) in &taken.keys {
            assert!(rows.contains(&(*table, *key)) || elsewhere.contains(&(*table, *key)), "{table}.{key}: what reads it?");
        }
        assert!(taken.keys.contains(&("", "theme", "\"auto\"".into())) && taken.keys.len() > 25, "{}", taken.keys.len());
    }

    #[test]
    fn the_islands_glass_gets_its_colour_back_once() {
        let (before, taken) = ("[music]\nlyrics = true\n", "[music]\nlyrics = true\ntint = true\n");
        assert!(mended(taken, before) && mended(taken, ""));
        assert!(!mended(taken, taken), "it was chosen before");
        assert!(!mended("[music]\ntint = true\ncover_colour = true\n", before), "it was chosen since");
        assert!(!mended(before, before) && !mended("[music", before));
    }

    #[test]
    fn a_missing_or_broken_file_gives_nothing() {
        for text in ["", "[general", "\u{0}", "a = 1"] {
            assert_eq!(from_smooth(text, folder), Taken::default(), "{text:?}");
        }
    }

    #[test]
    fn a_word_we_dont_know_costs_only_itself() {
        let text = "[general]\nlanguage = \"pl\"\nsize = \"huge\"\nalt_tab = 3\n[bar]\nedge = \"bottom\"\n[ai]\nnumber = \"month\"\nwarn = false\n";
        let taken = from_smooth(text, folder);
        let (text, n) = accepted("", &taken.keys);
        assert_eq!((text.as_str(), n), ("[taskbar]\nedge = \"bottom\"\n\n[limits]\nwarn = false\n", 2));
    }

    #[test]
    fn an_older_file_of_ours_keeps_its_own_table_of_accounts() {
        let taken = from_smooth("[ai]\nt3 = false\n[ai.accounts]\nclaude = \"panel\"\n", folder);
        let mine = "[limits.accounts]\ncodex = \"hidden\"\n";
        let (text, n) = accepted(mine, &taken.keys);
        assert!(text.starts_with(mine) && n == 1, "{text}");
        assert!(config::parse(&text).is_ok());
    }
}
