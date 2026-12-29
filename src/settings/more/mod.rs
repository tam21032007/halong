//! Rows that draw themselves, below their name and what they are about:
//! `Control::Block`. The window needs to know nothing about them.

pub mod limits;
pub mod look;
pub mod previews;
pub mod reset;
pub mod safety;

use windows::Win32::Foundation::HWND;

use crate::config::Config;
use crate::layout::RectF;
use crate::ui::painter::Painter;

/// A row that draws itself: `Control::Block(&MyBlock)`.
pub trait Block: Sync {
    /// How tall it is in a card `w` wide, its label and description included.
    fn height(&self, cfg: &Config, w: f32) -> f32;
    /// Draws it into `r`, below its label and description, and says what can be
    /// pressed.
    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>);
    /// One of those was pressed. `hwnd`: the Settings window.
    fn press(&self, what: &Press, cfg: &Config, hwnd: HWND) -> Answer;
    /// Something it started is still going on: it is drawn again until it isn't.
    fn busy(&self) -> bool {
        false
    }
}

impl std::fmt::Debug for dyn Block {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Block")
    }
}

/// Something to press in a `Block`: what it is, and which one of several.
#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub what: &'static str,
    pub which: String,
}

impl Press {
    pub fn new(what: &'static str, which: impl Into<String>) -> Press {
        Press { what, which: which.into() }
    }
}

/// What the window does after a press (it is drawn again in any case).
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Nothing,
    /// Writes these keys of a table, as TOML values (`edit::toml_string`…).
    Write { table: &'static str, keys: Vec<(&'static str, String)> },
    /// Draws again now and then while `busy`.
    Watch,
}
