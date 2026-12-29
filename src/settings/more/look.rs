//! The accent colour, and the folder with one's own pictures.
//!
//! The swatches are Smooth's (GPL-3.0-only), changed since.

use windows::Win32::Foundation::HWND;

use super::{Answer, Block, Press};
use crate::config::{Config, Rgba};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::settings::edit::{remove_key, toml_string};
use crate::settings::widgets::{self, INSET};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::wallpaper::local;

/// Below a row's label and description.
const FIRST: f32 = 58.0;
const BOTTOM: f32 = 14.0;

// ------------------------------------------------------------- the accent

pub struct Accent;

/// Smooth's eight.
const COLOURS: [Rgba; 8] = [
    Rgba(0x7A, 0xA2, 0xF7, 0xFF),
    Rgba(0xA7, 0x8B, 0xFA, 0xFF),
    Rgba(0xF4, 0x72, 0xB6, 0xFF),
    Rgba(0xFB, 0x71, 0x85, 0xFF),
    Rgba(0xFB, 0x92, 0x3C, 0xFF),
    Rgba(0xFA, 0xCC, 0x15, 0xFF),
    Rgba(0x4A, 0xDE, 0x80, 0xFF),
    Rgba(0x2D, 0xD4, 0xBF, 0xFF),
];
const SWATCH: f32 = 28.0;
const STEP: f32 = 36.0;
/// What a press on Windows' own colour says.
const WINDOWS: &str = "windows";

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.0, c.1, c.2)
}

/// Which colour counts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    /// The theme's own.
    Theme,
    Windows,
    Own(Rgba),
}

/// What stands there: the theme's own, Windows', Smooth's eight, and one that
/// was written into the file by hand.
fn swatches(own: Option<Rgba>) -> Vec<Of> {
    let by_hand = own.filter(|c| !COLOURS.contains(c));
    [Of::Theme, Of::Windows].into_iter().chain(COLOURS.map(Of::Own)).chain(by_hand.map(Of::Own)).collect()
}

fn chosen(cfg: &Config) -> Of {
    match cfg.general.accent {
        _ if cfg.general.windows_accent => Of::Windows,
        Some(c) => Of::Own(c),
        None => Of::Theme,
    }
}

impl Block for Accent {
    fn height(&self, _: &Config, _: f32) -> f32 {
        FIRST + SWATCH + BOTTOM
    }

    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>) {
        let now = chosen(cfg);
        // The first two are as wide as their words, the others are round.
        let st = TextStyle { align: Align::Center, ..widgets::style(12.5, 600, p.theme.text) };
        let mut x = r.x + INSET;
        for (i, of) in swatches(cfg.general.accent).into_iter().enumerate() {
            let word = match of {
                Of::Theme => Some(tr("Automatic")),
                Of::Windows => Some(tr("Same as Windows")),
                Of::Own(_) => None,
            };
            let w = word.map_or(SWATCH, |s| p.text_width(s, &st).ceil() + 28.0);
            let b = RectF { x, y: r.y + FIRST, w, h: SWATCH };
            let inner = b.inset(3.0);
            p.light_as(b, SWATCH / 2.0);
            if let Of::Own(c) = of {
                p.round_rect(inner, inner.h / 2.0, Rgba(c.0, c.1, c.2, 0xFF));
            }
            if let Some(word) = word {
                p.round_rect(inner, inner.h / 2.0, p.theme.track());
                p.text(word, b, &st);
            }
            if now == of {
                p.round_rect_stroke(b, SWATCH / 2.0, 2.0, p.theme.text);
            }
            let name = word.map_or_else(|| format!("{} {}", tr("Accent colour"), i - 1), str::to_string);
            p.call(b, &name, Some(now == of));
            hits.push((b, Press::new("accent", match of {
                Of::Theme => String::new(),
                Of::Windows => WINDOWS.into(),
                Of::Own(c) => hex(c),
            })));
            x += w + STEP - SWATCH;
        }
    }

    fn press(&self, what: &Press, cfg: &Config, _: HWND) -> Answer {
        if what.which == WINDOWS {
            return Answer::Write { table: "general", keys: vec![("windows_accent", "true".to_string())] };
        }
        // Any other is in place of Windows'.
        let mut keys = Vec::new();
        if cfg.general.windows_accent {
            keys.push(("windows_accent", "false".to_string()));
        }
        if !what.which.is_empty() {
            keys.push(("accent", toml_string(&what.which)));
        } else if cfg.general.accent.is_some() {
            match remove_key("general", "accent") {
                Ok(_) => crate::settings::window::reread(),
                Err(e) => log::debug(&format!("settings: {e}")),
            }
        }
        if keys.is_empty() { Answer::Nothing } else { Answer::Write { table: "general", keys } }
    }
}

// ------------------------------------------------------------- wallpapers

/// The folder of one's own.
pub struct Walls;

impl Block for Walls {
    fn height(&self, _: &Config, _: f32) -> f32 {
        FIRST + widgets::BUTTON_H + BOTTOM
    }

    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>) {
        let b = widgets::button(p, r.x + INSET, r.y + FIRST, tr("Choose a folder"));
        hits.push((b, Press::new("choose", "")));
        let folder = &cfg.wallpapers.folder;
        let x = b.x + b.w + 14.0;
        let line = RectF { x, y: b.y, w: r.x + r.w - INSET - x, h: widgets::BUTTON_H };
        if folder.is_empty() {
            return p.text(tr("None chosen"), line, &widgets::said(p));
        }
        let st = widgets::style(12.5, 400, p.theme.text);
        let w = (p.text_width(folder, &st).ceil() + 1.0).min(line.w - 34.0);
        p.text(folder, RectF { w, ..line }, &st);
        let cross = RectF { x: x + w + 4.0, w: 28.0, ..line };
        widgets::cross(p, cross, 10.0);
        p.call(cross, &format!("{}, {folder}", tr("Delete")), None);
        hits.push((cross, Press::new("none", "")));
    }

    fn press(&self, what: &Press, cfg: &Config, _: HWND) -> Answer {
        if what.what == "none" {
            return Answer::Write { table: "wallpapers", keys: vec![("folder", toml_string(""))] };
        }
        local::choose_folder(&cfg.wallpapers.folder);
        Answer::Watch
    }

    /// The dialog is up. The window comes to the front after it, and reads the
    /// settings again then.
    fn busy(&self) -> bool {
        local::choosing()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    fn drawn(name: &str, b: &'static dyn Block, cfg: &Config, w: f32) -> Vec<(RectF, Press)> {
        let h = b.height(cfg, w);
        let mut hits = Vec::new();
        shot::take(name, w as u32, h as u32, |p| {
            let r = RectF { x: 0.0, y: 0.0, w, h };
            widgets::card(p, r);
            b.draw(p, r, cfg, &mut hits);
        });
        for (r, press) in &hits {
            assert!(r.x >= 0.0 && r.x + r.w <= w && r.y >= 40.0 && r.y + r.h <= h, "{press:?} at {r:?} in {w} x {h}");
        }
        hits
    }

    fn with(text: &str) -> Config {
        crate::config::parse(text).expect("config")
    }

    #[test]
    fn a_swatch_writes_a_colour_the_config_reads_back() {
        let hits = drawn("settings-accent", &Accent, &Config::default(), 612.0);
        assert_eq!(hits.len(), 2 + COLOURS.len());
        for ((_, press), want) in hits.iter().skip(2).zip(COLOURS) {
            let Answer::Write { table, keys } = Accent.press(press, &Config::default(), HWND::default()) else { panic!("nothing written") };
            assert_eq!((table, keys.len(), keys[0].0), ("general", 1, "accent"));
            assert_eq!(with(&format!("[general]\naccent = {}\n", keys[0].1)).general.accent, Some(want));
        }
        // The theme's own, which it is already.
        assert_eq!(Accent.press(&hits[0].1, &Config::default(), HWND::default()), Answer::Nothing);
        assert_eq!(Accent.press(&hits[1].1, &Config::default(), HWND::default()), Answer::Write { table: "general", keys: vec![("windows_accent", "true".into())] });
    }

    #[test]
    fn a_colour_of_ones_own_takes_the_place_of_windows() {
        let windows = with("[general]\nwindows_accent = true\naccent = \"#7aa2f7\"\n");
        assert_eq!((chosen(&windows), chosen(&Config::default())), (Of::Windows, Of::Theme));
        let Answer::Write { keys, .. } = Accent.press(&Press::new("accent", "#4ade80"), &windows, HWND::default()) else { panic!("nothing written") };
        assert_eq!(keys, [("windows_accent", "false".to_string()), ("accent", "\"#4ade80\"".to_string())]);
        // One written into the file by hand can be seen, and marked.
        let own = with("[general]\naccent = \"#123456\"\n");
        assert_eq!(swatches(own.general.accent).last(), Some(&chosen(&own)));
        assert_eq!(drawn("settings-accent-own", &Accent, &own, 612.0).len(), 3 + COLOURS.len());
    }

    #[test]
    fn the_folder_can_be_chosen_and_let_go_of() {
        assert_eq!(drawn("settings-walls", &Walls, &Config::default(), 480.0).len(), 1);
        let c = with("[wallpapers]\nfolder = 'D:\\Pictures\\A long name of a folder\\with\\more folders\\in it\\and still more'\n");
        let hits = drawn("settings-walls-chosen", &Walls, &c, 480.0);
        let Answer::Write { table: "wallpapers", keys } = Walls.press(&hits[1].1, &c, HWND::default()) else { panic!("nothing written") };
        assert_eq!(keys, [("folder", "\"\"".to_string())]);
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_own() {
        let c = with("[general]\naccent = \"#fb923c\"\n[wallpapers]\nfolder = 'D:\\Pictures\\Mine'\n");
        drawn("settings-own-accent", &Accent, &c, 560.0);
        drawn("settings-own-walls", &Walls, &c, 560.0);
    }
}
