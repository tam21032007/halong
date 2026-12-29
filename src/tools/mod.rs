//! The Tools tab: screenshots, colours, and files into other formats. And what
//! becomes of a screenshot: it waits on the island, and can be drawn on.

pub mod board;
pub mod capture;
pub mod choose;
pub mod convert;
pub mod documents;
pub mod libre;
pub mod media;
pub mod office;
pub mod pages;
pub mod panel;
pub mod pdf;
pub mod picker;
pub mod seen;
mod shade;
pub mod sketch;
pub mod waiting;

use capture::{Saved, Thumb};
pub use shade::hex as shade_hex;

/// News from the background, the picker and drops.
#[derive(Debug)]
pub enum News {
    /// Files are being dragged over the island.
    DragIn,
    /// Files to convert.
    Files(Vec<String>),
    /// The last screenshots, the newest first.
    Shots(Vec<Thumb>),
    /// A screenshot was taken (or why it couldn't be).
    Shot(Result<Saved, String>),
    /// Another tool has saved one.
    Seen(Box<seen::Found>),
    /// A picture to draw on was read (or why it couldn't be).
    Board(Result<Box<board::Loaded>, String>),
    /// A window for drawing has closed.
    BoardGone,
    /// What was drawn in the window `board` is saved, or to be copied.
    Drawn { board: isize, saved: Result<Saved, String>, copied: bool },
    /// How far job number `job` is (0..=1).
    Progress { job: u64, part: f32 },
    Converted { job: u64, outcome: convert::Outcome },
}
