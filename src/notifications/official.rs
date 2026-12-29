//! The official way to the words of a notification, for when Windows' own list
//! can't be read (`database`). It is kept for that alone: on some builds of
//! Windows 11 it ends the program that asks as soon as there are three
//! notifications, and nothing here could catch that. So a note is written
//! before it is used and deleted afterwards. When the note is still there, it
//! ended us the last time, and this build of Windows isn't asked again.

use std::path::Path;

use smooth_core::codes;
use windows::UI::Notifications::UserNotification;

use super::listener::{split_text, winrt_time_to_unix_ms};
use super::store::NotifItem;
use crate::log;

/// The note's name in the data folder.
pub const NOTE: &str = "notes-official.txt";

/// Runs `ask` with the note `file` in place meanwhile. `None`: not on this
/// build of Windows, or the note couldn't be written, which would make one
/// crash a crash at every start.
pub fn guarded<T>(file: &Path, build: u32, ask: impl FnOnce() -> T) -> Option<T> {
    if !allowed(file, build) {
        return None;
    }
    if let Err(e) = std::fs::write(file, build.to_string()) {
        log::debug(&format!("the note about the official calls couldn't be written: {e}"));
        return None;
    }
    let got = ask();
    if let Err(e) = std::fs::remove_file(file) {
        log::debug(&format!("the note about the official calls stays: {e}"));
    }
    Some(got)
}

/// Whether it may be tried: the note isn't there, or is about another Windows.
fn allowed(file: &Path, build: u32) -> bool {
    match std::fs::read_to_string(file) {
        Ok(was) => was.trim().parse::<u32>().is_ok_and(|was| was != build),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// One of them, with what the official calls tell. No picture, no link.
pub fn read(n: &UserNotification) -> windows::core::Result<NotifItem> {
    // Windows doesn't say who sent it when the program is no package.
    let info = n.AppInfo().ok();
    let app = info.as_ref().and_then(|i| i.DisplayInfo().ok()?.DisplayName().ok()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let aumid = info.and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string_lossy()).unwrap_or_default();
    let mut lines = Vec::new();
    for b in n.Notification()?.Visual()?.Bindings()? {
        for t in b.GetTextElements()? {
            lines.push(t.Text()?.to_string_lossy());
        }
    }
    let (title, body) = split_text(&lines);
    let code = codes::find(&format!("{title}\n{body}"));
    Ok(NotifItem { id: n.Id()?, aumid, app, title, body, at_ms: winrt_time_to_unix_ms(n.CreationTime()?.universal_time), code, ..NotifItem::default() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ended_the_program_once_is_not_tried_again_on_the_same_windows() {
        let file = std::env::temp_dir().join(format!("np-official-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&file);
        // The note is there while it is used, and gone afterwards.
        assert_eq!(guarded(&file, 26_300, || std::fs::read_to_string(&file).unwrap()), Some("26300".into()));
        assert!(!file.exists());
        // As it is found after a crash in the middle.
        std::fs::write(&file, "26300").unwrap();
        let mut asked = false;
        assert_eq!(guarded(&file, 26_300, || asked = true), None);
        assert!(!asked && file.exists(), "and it stays so");
        // Another Windows may have put it right.
        assert_eq!(guarded(&file, 26_400, || 1), Some(1));
        assert!(!file.exists());
    }

    #[test]
    fn without_a_note_it_is_not_tried_at_all() {
        let nowhere = std::env::temp_dir().join(format!("np-no-such-folder-{}", std::process::id())).join("note.txt");
        assert_eq!(guarded(&nowhere, 1, || 1), None);
    }
}
