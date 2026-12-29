//! The settings as they were before something larger changed them, in a folder
//! of their own in the data folder.
//!
//! PixelPerch 1.4.2 refuses a config.toml with keys it doesn't know, and falls
//! back to its defaults. Whoever goes back to it finds the file as it was in
//! `before-merge`.

use std::io;
use std::path::Path;

use crate::{kept, log};

const SETTINGS: &str = "config.toml";
/// From before the two programs became one.
const BEFORE_MERGE: &str = "before-merge";
/// From before Smooth's settings were taken over.
pub const BEFORE_SMOOTH: &str = "before-smooth";
/// From before they were put back to how they are at first.
pub const BEFORE_RESET: &str = "before-reset";
/// Which version started here last. The versions before 2.0.0 wrote none.
const VERSION: &str = "version.txt";

/// At the start, before anything is written: the settings an older version
/// left are copied, once.
pub fn keep(dir: &Path) {
    match keep_for(dir, env!("CARGO_PKG_VERSION")) {
        Ok(true) => log::debug("the settings of the version before are in before-merge"),
        Ok(false) => {}
        Err(e) => log::debug(&format!("the settings of the version before couldn't be copied: {e}")),
    }
}

/// Whether there was something to copy.
fn keep_for(dir: &Path, version: &str) -> io::Result<bool> {
    let file = dir.join(VERSION);
    let last = std::fs::read_to_string(&file).ok();
    if last.as_deref().map(str::trim) == Some(version) {
        return Ok(false);
    }
    let is_older = last.is_none() && !dir.join(BEFORE_MERGE).join(SETTINGS).exists();
    let copied = is_older && copy(dir, BEFORE_MERGE)?;
    // Only now: a copy that failed is tried again at the next start.
    kept::write_plain(&file, format!("{version}\n").as_bytes())?;
    Ok(copied)
}

/// Copies the settings in `dir` into its folder `to`. False when there are none.
/// An earlier copy is never written over: the first one has what the person
/// chose before anything was changed for them.
pub fn copy(dir: &Path, to: &str) -> io::Result<bool> {
    let read = |file: &Path| match std::fs::read(file) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    };
    let Some(text) = read(&dir.join(SETTINGS))? else { return Ok(false) };
    let folder = dir.join(to);
    std::fs::create_dir_all(&folder)?;
    for n in 1u32.. {
        let file = folder.join(if n == 1 { SETTINGS.into() } else { format!("config-{n}.toml") });
        match read(&file)? {
            Some(t) if t == text => break,
            Some(_) => {}
            None => {
                kept::write_plain(&file, &text)?;
                break;
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("np-older-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_first_start_over_older_data_keeps_its_settings_once() {
        let d = folder("once");
        let kept = d.join(BEFORE_MERGE).join(SETTINGS);
        std::fs::write(d.join(SETTINGS), b"# mine\r\n\xFC").unwrap();
        assert!(keep_for(&d, "2.0.0").unwrap());
        assert_eq!(std::fs::read(&kept).unwrap(), b"# mine\r\n\xFC", "byte by byte");
        // Changed since, and started again; then a later version.
        std::fs::write(d.join(SETTINGS), "[limits]\nwarn = false\n").unwrap();
        assert!(!keep_for(&d, "2.0.0").unwrap() && !keep_for(&d, "2.1.0").unwrap());
        // Even if somebody takes our own note away.
        std::fs::remove_file(d.join(VERSION)).unwrap();
        assert!(!keep_for(&d, "2.1.0").unwrap());
        assert_eq!(std::fs::read(&kept).unwrap(), b"# mine\r\n\xFC");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_second_copy_never_takes_the_place_of_the_first() {
        let d = folder("twice");
        let (own, taken) = ("# mine\n", "# taken over\n");
        let in_it = |name: &str| std::fs::read_to_string(d.join(BEFORE_SMOOTH).join(name)).unwrap();
        assert!(!copy(&d, BEFORE_SMOOTH).unwrap(), "there are none yet");
        std::fs::write(d.join(SETTINGS), own).unwrap();
        assert!(copy(&d, BEFORE_SMOOTH).unwrap());
        // Pressed again, and once more with nothing changed in between.
        std::fs::write(d.join(SETTINGS), taken).unwrap();
        assert!(copy(&d, BEFORE_SMOOTH).unwrap() && copy(&d, BEFORE_SMOOTH).unwrap());
        assert_eq!((in_it(SETTINGS).as_str(), in_it("config-2.toml").as_str()), (own, taken));
        assert_eq!(std::fs::read_dir(d.join(BEFORE_SMOOTH)).unwrap().count(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_install_has_nothing_to_keep() {
        let d = folder("new");
        assert!(!keep_for(&d, "2.0.0").unwrap());
        std::fs::write(d.join(SETTINGS), "theme = \"black\"").unwrap();
        assert!(!keep_for(&d, "2.0.0").unwrap(), "written by this version");
        assert!(!d.join(BEFORE_MERGE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_copy_that_failed_is_tried_again() {
        let d = folder("again");
        std::fs::write(d.join(SETTINGS), "a").unwrap();
        // Something of that name is in the way.
        std::fs::write(d.join(BEFORE_MERGE), "x").unwrap();
        assert!(keep_for(&d, "2.0.0").is_err() && !d.join(VERSION).exists());
        std::fs::remove_file(d.join(BEFORE_MERGE)).unwrap();
        assert!(keep_for(&d, "2.0.0").unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }
}
