//! A second copy with its own data, for trying things beside an installed one:
//! started with `NP_HOME=<folder>`, the settings and everything that is kept
//! live in that folder.
//!
//! It keeps out of everything there can be only one of. The names it is found
//! by are its own. It writes nothing to the registry, sets no package up and
//! doesn't install. It takes no keys, neither from Windows nor from the copy
//! beside it. And its dock is only drawn over the taskbar (`[taskbar] preview`)
//! and doesn't ask apps for their tray icons, whatever the settings say.
//!
//! Set to anything but a whole path, it doesn't start at all (`unusable`):
//! going on as the installed copy would do everything this is there to avoid.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::core::HSTRING;

const VARIABLE: &str = "NP_HOME";

/// What the variable asks for: nothing, a folder, or (`Err`) something that is none.
fn asked() -> &'static Result<Option<PathBuf>, OsString> {
    static ASKED: OnceLock<Result<Option<PathBuf>, OsString>> = OnceLock::new();
    ASKED.get_or_init(|| folder_of(std::env::var_os(VARIABLE)))
}

/// The folder of this copy's own, when it was given one.
pub fn home() -> Option<&'static Path> {
    asked().as_ref().ok()?.as_deref()
}

/// What `NP_HOME` is set to, if that can't be a folder of its own. `main` looks
/// first of all and ends then, as `home` and `on` know only "none" for it.
pub fn unusable() -> Option<&'static OsStr> {
    asked().as_ref().err().map(OsString::as_os_str)
}

/// Whether this copy was started to try things.
pub fn on() -> bool {
    home().is_some()
}

/// A whole path only: anything else would depend on where it was started.
/// Empty is the same as not set.
fn folder_of(value: Option<OsString>) -> Result<Option<PathBuf>, OsString> {
    match value.filter(|v| !v.is_empty()) {
        None => Ok(None),
        Some(v) if Path::new(&v).is_absolute() => Ok(Some(v.into())),
        Some(v) => Err(v),
    }
}

/// `base`, or a name that only copies with this same folder have.
pub fn named(base: &str) -> HSTRING {
    HSTRING::from(named_for(base, home()))
}

fn named_for(base: &str, home: Option<&Path>) -> String {
    match home {
        None => base.into(),
        // FNV-1a, as the same folder must give the same name in every build.
        Some(h) => {
            let path = h.to_string_lossy().to_lowercase();
            let hash = path.trim_end_matches(['\\', '/']).bytes().fold(0xcbf2_9ce4_8422_2325_u64, |a, b| (a ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
            format!("{base}.{hash:016x}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_whole_path_makes_a_copy_with_its_own_data() {
        let of = |s: &str| folder_of(Some(s.into()));
        assert_eq!(of(r"D:\try\np"), Ok(Some(PathBuf::from(r"D:\try\np"))));
        assert_eq!(of("D:/try"), Ok(Some(PathBuf::from("D:/try"))));
        assert_eq!((folder_of(None), of("")), (Ok(None), Ok(None)), "not asked for");
    }

    #[test]
    fn anything_else_is_refused_and_never_taken_for_the_installed_copy() {
        for bad in ["try", r".\try", r"..\try", r"\try", "/try", "D:", "D:try", r#""D:\try""#, " "] {
            assert_eq!(folder_of(Some(bad.into())), Err(bad.into()), "{bad}");
        }
    }

    #[test]
    fn each_folder_has_names_of_its_own() {
        let name = |h: Option<&str>| named_for("PixelPerchOverlay", h.map(Path::new));
        assert_eq!(name(None), "PixelPerchOverlay", "the installed one keeps the name everything looks for");
        let a = name(Some(r"D:\try\a"));
        assert!(a.starts_with("PixelPerchOverlay.") && a.len() < 256, "{a}");
        assert_ne!(a, name(Some(r"D:\try\b")));
        assert_eq!(a, name(Some(r"d:\TRY\a\")), "the same folder, written another way");
    }
}
