//! What the Settings window is made of: pages of rows, each bound to what it
//! changes. The rows themselves are in `pages`. Pure data plus the small maths
//! the window needs.

use crate::config::{Config, with_panel};
use crate::i18n::Lang;
use crate::window::hotkeys::Hotkey;

pub enum Control {
    Toggle { table: &'static str, key: &'static str, get: fn(&Config) -> bool },
    /// A switch that stands for other values than true and false, or for more
    /// than one key: what it writes, as TOML.
    Flip { table: &'static str, get: fn(&Config) -> bool, keys: fn(bool) -> &'static [(&'static str, &'static str)] },
    /// Windows' own Do not disturb, which is in no file of ours.
    Quiet,
    Choice { table: &'static str, key: &'static str, options: &'static [(&'static str, &'static str)], get: fn(&Config) -> &'static str },
    Slider { table: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, get: fn(&Config) -> f32 },
    /// A box to type in.
    Text(Typed),
    Button { words: &'static str, does: Does },
    /// Only words, on no card.
    Note,
    /// A shortcut, as the caps of its keys, and whether it is ours now.
    Caps { keys: fn(&Config) -> String, on: fn(&Config) -> bool },
    /// One tab on or off (the top-level `panels` list).
    Panel(&'static str),
    /// Theme cards with colour swatches (top-level `theme`).
    Themes,
    /// Apps whose copies the clipboard skips, as chips; × keeps them again.
    Skipped,
    /// Muted apps as chips; × unmutes.
    Muted,
    /// Data folder path and buttons.
    DataFolder,
    /// Settings, notes, tasks and reminders into a file and back (#154).
    Backup,
    /// The version, whether there is a newer one, and a button.
    Updates,
    /// Calendars followed by their link, and how to add one.
    Calendars,
    /// The AI tab's assistants, each shown or hidden; the user's own with × (#27).
    AiAssistants,
    /// Assistants found on this PC, and Paste link.
    AiAdd,
    /// The music player the island follows.
    Player,
    /// `general.language`.
    Language,
    /// The icons by the clock: on the dock, or under "^" (#399).
    TrayIcons,
    /// One that draws itself (`more::Block`).
    Block(&'static dyn super::more::Block),
}

/// What is typed in a row, and where it goes on Enter or when the box is left.
#[derive(Clone, Copy)]
pub enum Typed {
    Key { table: &'static str, key: &'static str, hint: &'static str, get: fn(&Config) -> &str },
    /// The town for the weather: those of that name are offered below.
    Town,
    /// The link of a calendar.
    Calendar,
    /// A file or an address with limits in it.
    Limits,
}

/// What a button at the end of a row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Does {
    /// Opens a page of Windows' settings.
    Open(&'static str),
    OpenData,
    Quit,
}

pub struct Row {
    pub label: &'static str,
    pub desc: &'static str,
    pub control: Control,
    /// The heading above it, which begins a new group.
    pub section: Option<&'static str>,
    /// Whether there is anything to choose now; always when `None`.
    pub only: Option<fn(&Config) -> bool>,
}

impl Row {
    /// The same row, the first below this heading.
    pub fn under(self, section: &'static str) -> Row {
        Row { section: Some(section), ..self }
    }

    /// The same row, which is there only while that is so.
    pub fn only(self, when: fn(&Config) -> bool) -> Row {
        Row { only: Some(when), ..self }
    }

    pub fn shows(&self, cfg: &Config) -> bool {
        self.only.is_none_or(|f| f(cfg))
    }
}

impl Control {
    /// Shows more than one line of things below its name.
    pub fn is_block(&self) -> bool {
        matches!(
            self,
            Control::Themes
                | Control::Muted
                | Control::Skipped
                | Control::DataFolder
                | Control::Backup
                | Control::Updates
                | Control::Calendars
                | Control::AiAssistants
                | Control::AiAdd
                | Control::Player
                | Control::TrayIcons
                | Control::Block(_)
        )
    }
}

pub struct Page {
    pub title: &'static str,
    pub glyph: char,
    pub rows: Vec<Row>,
}

pub fn row(label: &'static str, desc: &'static str, control: Control) -> Row {
    Row { label, desc, control, section: None, only: None }
}

pub fn note(words: &'static str) -> Row {
    row(words, "", Control::Note)
}

pub fn toggle(table: &'static str, key: &'static str, get: fn(&Config) -> bool) -> Control {
    Control::Toggle { table, key, get }
}

pub fn choice(table: &'static str, key: &'static str, options: &'static [(&'static str, &'static str)], get: fn(&Config) -> &'static str) -> Control {
    Control::Choice { table, key, options, get }
}

#[allow(clippy::too_many_arguments)]
pub fn slider(table: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, get: fn(&Config) -> f32) -> Control {
    Control::Slider { table, key, min, max, step, unit, get }
}

/// Which of `options` is in use; none when config.toml has other keys.
pub fn chosen_key(options: &'static [(&'static str, &'static str)], key: Hotkey) -> &'static str {
    options.iter().find(|(v, _)| key.is(v)).map_or("", |(v, _)| v)
}

/// The `panels` list after switching `name` on or off; switched-on tabs go
/// back to their usual place relative to the others.
pub fn toggle_panel(current: &[String], name: &str, on: bool) -> Vec<String> {
    if on { with_panel(current, name) } else { current.iter().filter(|p| p.as_str() != name).cloned().collect() }
}

/// The slider value under `frac` (0..=1 along the track), snapped to `step`.
pub fn slider_value(frac: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = min + frac.clamp(0.0, 1.0) * (max - min);
    ((v - min) / step).round() * step + min
}

/// A slider value as TOML: whole numbers without a decimal point where the
/// config field is an integer.
pub fn slider_toml(v: f32, step: f32) -> String {
    if step >= 1.0 && v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v:.1}") }
}

/// The choices of `general.language`: its value and what the line says,
/// following Windows first. Each language's name is in its own words.
pub fn languages() -> Vec<(&'static str, &'static str)> {
    std::iter::once((crate::i18n::SYSTEM, k!("Same as Windows"))).chain(Lang::ALL.into_iter().map(|l| (l.code(), l.native_name()))).collect()
}

/// Which of `languages` is chosen: an unknown value follows Windows.
pub fn chosen_language(value: &str) -> &'static str {
    Lang::from_code(value).map_or(crate::i18n::SYSTEM, Lang::code)
}

/// What a switch turned `on` needs on too: the line is on the Show desktop strip.
pub fn needs(table: &str, key: &str, on: bool) -> Option<&'static str> {
    (on && (table, key) == ("taskbar", "desktop_line")).then_some("desktop")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::edit::{set_value, toml_string};

    #[test]
    fn the_line_brings_the_show_desktop_strip_with_it() {
        assert_eq!(needs("taskbar", "desktop_line", true), Some("desktop"));
        assert_eq!((needs("taskbar", "desktop_line", false), needs("taskbar", "clock", true)), (None, None));
    }

    #[test]
    fn panels_switch_back_on_in_their_usual_place() {
        let cur = ["music", "clipboard"].map(String::from);
        assert_eq!(toggle_panel(&cur, "taskmgr", true), ["music", "taskmgr", "clipboard"]);
        assert_eq!(toggle_panel(&cur, "music", false), ["clipboard"]);
        assert_eq!(toggle_panel(&cur, "music", true), ["music", "clipboard"]);
    }

    #[test]
    fn every_language_is_offered_after_following_windows() {
        let all = languages();
        assert_eq!(all.len(), Lang::ALL.len() + 1);
        assert!(all.iter().any(|&(v, name)| v == "he" && name == "עברית"));
        assert_eq!(all[0], ("system", "Same as Windows"));
        assert!(all.iter().any(|&(v, name)| v == "zh-CN" && name == "简体中文"));
        assert!(all.iter().any(|&(v, name)| v == "zh-TW" && name == "繁體中文"));
        for (v, _) in &all {
            let text = set_value("", "general", "language", &toml_string(v));
            assert_eq!(crate::config::parse(&text).expect("language parses").general.language, *v);
            assert_eq!(chosen_language(v), *v);
        }
        assert_eq!(chosen_language("tlh"), "system");
        assert_eq!(chosen_language("PT-br"), "pt-BR");
    }

    #[test]
    fn slider_snaps_to_its_step() {
        assert_eq!(slider_value(0.0, 0.0, 1000.0, 50.0), 0.0);
        assert_eq!(slider_value(0.26, 0.0, 1000.0, 50.0), 250.0);
        assert_eq!(slider_value(2.0, 4.0, 12.0, 1.0), 12.0);
        assert_eq!(slider_toml(250.0, 50.0), "250");
    }
}
