//! The row that puts the settings back to how they are at first. What people
//! made or can't do without stays, and so do all data: only config.toml is
//! written, and as it was it lies in `before-reset`.

use std::io;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use toml::Value;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime;

use super::safety::{BUTTON, HEIGHT, draw_words, locked};
use super::{Answer, Block, Press};
use crate::config::{self, Config, KeepTime};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::settings::edit::{accepted, toml_string};
use crate::settings::model::{Control, Row, row};
use crate::settings::widgets::{self, INSET};
use crate::setup::older;
use crate::ui::painter::Painter;
use crate::{kept, log};

pub fn back_to_first() -> Row {
    row(k!("Reset settings"), k!("Your data, pins, name, language and AI accounts stay"), Control::Block(&Reset))
}

/// What a first start leaves for somebody who only presses Continue: the dock is
/// on, and the first window doesn't come again.
const FIRST: &str = "[general]\nwelcomed = true\n\n[taskbar]\nenabled = true\n";

/// What people made, or need: a broken Windows key stays broken.
const STAYS: [(&str, &str); 13] = [
    ("general", "language"), ("general", "name"), ("keys", "win_from"),
    ("taskbar", "pinned"), ("taskbar", "windows_pins"), ("taskbar", "start_pinned"), ("taskbar", "tray_order"), ("taskbar", "app_icons"),
    ("wallpapers", "folder"), ("limits", "accounts"), ("limits", "sources"), ("notifications", "muted_apps"), ("clipboard", "skip_apps"),
];

/// The settings as they are at first, with what stays of `old`. Whatever can't
/// be read of a damaged text goes.
fn fresh(old: &str) -> String {
    let all = config::readable(old);
    let mut keys: Vec<(&str, &str, String)> = STAYS.iter().filter_map(|&(table, key)| Some((table, key, one_line(all.get(table)?.get(key)?)))).collect();
    // Fewer would delete what is there: how much is kept never gets less.
    let was = config::parse(old).ok().or_else(|| config::parse_kept(old).map(|k| k.cfg));
    let first = Config::default();
    // Not known: nothing goes, as at every start (`app::load_config`).
    let keep = was.as_ref().map_or(KeepTime::TwoYears, |c| c.screentime.keep);
    if keep.days() > first.screentime.keep.days() {
        keys.push(("screentime", "keep", toml_string(keep.name())));
    }
    if let Some(n) = was.map(|c| c.clipboard.max_items).filter(|n| *n > first.clipboard.max_items) {
        keys.push(("clipboard", "max_items", n.to_string()));
    }
    accepted(FIRST, &keys).0
}

/// A value on one line, as `edit` wants it, whatever is in its words.
fn one_line(v: &Value) -> String {
    let all = |parts: Vec<String>| parts.join(", ");
    match v {
        Value::String(s) => toml_string(s),
        Value::Array(a) => format!("[{}]", all(a.iter().map(one_line).collect())),
        Value::Table(t) => format!("{{{}}}", all(t.iter().map(|(k, v)| format!("{} = {}", toml_string(k), one_line(v))).collect())),
        other => other.to_string(),
    }
}

/// Does it in the data folder `dir`. Without a copy of the old ones nothing is
/// changed.
fn reset_in(dir: &Path) -> io::Result<()> {
    older::copy(dir, older::BEFORE_RESET)?;
    let file = dir.join("config.toml");
    let old = match std::fs::read(&file) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    kept::write_plain(&file, fresh(&old).as_bytes())
}

struct Reset;

#[derive(Clone, Debug, PartialEq)]
enum Now {
    Idle,
    /// It waits for a yes, and was pressed last then.
    Asks(Instant),
    /// What came of it, until the next start.
    Said(String),
}

static NOW: Mutex<Now> = Mutex::new(Now::Idle);

/// Whether a press on "Reset now" is one: the second half of a double click on
/// the button that was in its place isn't.
fn is_meant(since: Duration, double: Duration) -> bool {
    since > double
}

fn pressed(now: &Now, what: &str, double: Duration, reset: impl FnOnce() -> String) -> Now {
    match (now, what) {
        (Now::Asks(at), "sure") if is_meant(at.elapsed(), double) => Now::Said(reset()),
        (_, "ask" | "sure") => Now::Asks(Instant::now()),
        _ => Now::Idle,
    }
}

fn reset() -> String {
    let dir = config::data_dir();
    match reset_in(&dir) {
        Ok(()) => tr("Reset. The settings from before are in the folder before-reset").into(),
        Err(e) => {
            log::debug(&format!("the settings stay as they are: {e}"));
            trf("Not saved. This program can't write to its folder: {}", &[&dir.display()])
        }
    }
}

impl Block for Reset {
    fn height(&self, _: &Config, _: f32) -> f32 {
        if *locked(&NOW) == Now::Idle { HEIGHT - 26.0 } else { HEIGHT }
    }

    fn draw(&self, p: &mut Painter, r: RectF, _: &Config, hits: &mut Vec<(RectF, Press)>) {
        let now = locked(&NOW).clone();
        let buttons = match now {
            Now::Asks(_) => vec![(tr("Reset now"), "sure"), (tr("Cancel"), "no")],
            _ => vec![(tr("Reset"), "ask")],
        };
        let mut x = r.x + INSET;
        for (label, what) in buttons {
            let b = widgets::button(p, x, r.y + BUTTON, label);
            x += b.w + 8.0;
            hits.push((b, Press::new(what, "")));
        }
        match &now {
            Now::Idle => {}
            Now::Asks(_) => draw_words(p, r, tr("Everything else goes back to how it was at first. Go on?")),
            Now::Said(words) => draw_words(p, r, words),
        }
    }

    fn press(&self, what: &Press, _: &Config, _: HWND) -> Answer {
        let double = Duration::from_millis(u64::from(unsafe { GetDoubleClickTime() }));
        let now = locked(&NOW).clone();
        *locked(&NOW) = pressed(&now, what.what, double, reset);
        // This window shows the settings too.
        crate::settings::window::reread();
        Answer::Nothing
    }
}

/// For a picture of the page while it asks.
#[cfg(test)]
pub fn pretend_asked(asks: bool) {
    *locked(&NOW) = if asks { Now::Asks(Instant::now()) } else { Now::Idle };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{WinFrom, parse};

    fn at_first() -> Config {
        let mut c = Config::default();
        (c.general.welcomed, c.taskbar.enabled) = (true, true);
        c
    }

    /// Made up: what stays, in the ways it can be written, and much that goes.
    const OLD: &str = r##"# mine
theme = "mine"
panels = ["music"]
[general]
language = "vi"
name = "A \"B\""
size = "large"
alt_tab = "windows"
start_with_windows = false
accent = "#336699"
[keys]
win_from = "right_alt"
clips = false
[taskbar]
enabled = false
height = 60
pinned = [
  'C:\Tools\a [1].exe', # the first
  "Made.Up_1!App",
]
windows_pins = ["w"]
start_pinned = ["s"]
tray_order = ["b", "a"]
hidden_apps = ["x"]
[taskbar.app_icons]
'c:\tools\a.exe' = 'C:\x.png'
[wallpapers]
folder = 'D:\Pictures'
[limits]
warn = false
sources = ["https://example.com/limits"]
accounts = { claude = "panel" }
[notifications]
muted_apps = ["Chat"]
codes = false
[clipboard]
skip_apps = ["Bank"]
max_items = 60
[themes.mine]
text = "#FFFFFF"
"##;

    #[test]
    fn what_people_made_or_need_stays_and_all_else_is_as_at_first() {
        let was = parse(OLD).unwrap();
        let text = fresh(OLD);
        let c = parse(&text).unwrap();
        let mut want = at_first();
        (want.general.language, want.general.name) = ("vi".into(), "A \"B\"".into());
        want.keys.win_from = was.keys.win_from;
        want.taskbar.pinned = Some(vec![r"C:\Tools\a [1].exe".into(), "Made.Up_1!App".into()]);
        (want.taskbar.windows_pins, want.taskbar.start_pinned) = (Some(vec!["w".into()]), Some(vec!["s".into()]));
        want.taskbar.tray_order = vec!["b".into(), "a".into()];
        want.taskbar.app_icons = was.taskbar.app_icons.clone();
        want.wallpapers.folder = was.wallpapers.folder.clone();
        (want.limits.accounts, want.limits.sources) = (was.limits.accounts.clone(), was.limits.sources.clone());
        want.notifications.muted_apps = vec!["Chat".into()];
        want.clipboard.skip_apps = vec!["Bank".into()];
        assert_eq!(c, want);
        assert!(c.keys.win_from != WinFrom::default() && !c.taskbar.app_icons.is_empty() && c.wallpapers.folder != at_first().wallpapers.folder && !c.limits.accounts.is_empty());
        for gone in ["mine", "height", "hidden_apps", "max_items", "accent", "codes"] {
            assert!(!text.contains(gone), "{gone}");
        }
        assert_eq!(fresh(&text), text, "once more changes nothing");
    }

    #[test]
    fn with_nothing_to_keep_it_is_what_a_first_start_gives() {
        for old in ["", "# nothing\n", "[taskbar]\nenabled = false\nzoom = false\n"] {
            assert_eq!((fresh(old).as_str(), parse(&fresh(old)).unwrap()), (FIRST, at_first()), "{old}");
        }
    }

    #[test]
    fn a_damaged_file_gives_a_clean_one_with_what_can_be_read() {
        let old = "[general]\nlanguage = \"vi\"\nname = 7\nno_such = 1\nbroken\n[taskbar]\npinned = [\"a\"]\n[limits]\nsources = \"no list\"\n";
        let c = parse(&fresh(old)).unwrap();
        let mut want = at_first();
        want.general.language = "vi".into();
        want.taskbar.pinned = Some(vec!["a".into()]);
        // How long screen time was kept isn't known then.
        want.screentime.keep = KeepTime::TwoYears;
        assert_eq!(c, want);
        // No line of it can be read.
        want = at_first();
        want.screentime.keep = KeepTime::TwoYears;
        assert_eq!(parse(&fresh(&"= [\n".repeat(60))).unwrap(), want);
    }

    #[test]
    fn nothing_that_is_there_goes_by_keeping_less() {
        let c = parse(&fresh("[screentime]\nkeep = \"1 year\"\n[clipboard]\nmax_items = 400\n")).unwrap();
        assert_eq!((c.screentime.keep, c.clipboard.max_items), (KeepTime::OneYear, 400));
    }

    #[test]
    fn it_takes_a_second_press_that_is_no_double_click() {
        let (none, long) = (Duration::ZERO, Duration::from_secs(60));
        let never = || -> String { panic!("nobody said yes") };
        let asks = pressed(&Now::Idle, "ask", none, never);
        assert!(matches!(asks, Now::Asks(_)));
        assert!(matches!(pressed(&asks, "sure", long, never), Now::Asks(_)), "a double click");
        assert_eq!(pressed(&asks, "no", none, never), Now::Idle);
        assert!(matches!(pressed(&Now::Idle, "sure", none, never), Now::Asks(_)), "it wasn't asked");
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(pressed(&asks, "sure", none, || "done".into()), Now::Said("done".into()));
    }

    #[test]
    fn the_old_settings_are_kept_first_or_nothing_changes() {
        let d = std::env::temp_dir().join(format!("np-reset-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let read = |name: &str| std::fs::read(d.join(name)).unwrap();
        let old = b"theme = \"black\"\n# \xFC\n";
        std::fs::write(d.join("config.toml"), old).unwrap();
        std::fs::write(d.join("notes.json"), "mine").unwrap();
        // Something of that name is in the way.
        std::fs::write(d.join(older::BEFORE_RESET), "x").unwrap();
        assert!(reset_in(&d).is_err() && read("config.toml") == old);
        std::fs::remove_file(d.join(older::BEFORE_RESET)).unwrap();
        reset_in(&d).unwrap();
        assert_eq!((read("config.toml"), read("before-reset/config.toml"), read("notes.json")), (FIRST.into(), old.into(), b"mine".into()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
