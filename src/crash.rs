//! A note about the last crash, `data\crash.txt`: which version, what was wrong
//! and where in the program. It stays on this PC; nobody sends it anywhere.
//!
//! What a panic says can quote the text it stumbled over, and that may be a
//! window's title or something copied. So what is quoted is left out.

use std::path::Path;
use std::time::Duration;

use crate::{kept, log};

const NAME: &str = "crash.txt";

/// Has every panic from now on noted. The program still ends with it.
pub fn note_panics() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let said = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.payload().downcast_ref::<String>().cloned());
        let at = p.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        write(&note(&said.unwrap_or_default(), &at));
        before(p);
    }));
}

/// From the guard: the program ended by a crash. Not every one is a panic, and
/// this is all there is to know of the others.
pub fn ended(code: u32, lived: Duration) {
    let file = crate::config::data_dir().join(NAME);
    let line = format!("ended with 0x{code:08X} after {} minutes\n", lived.as_secs() / 60);
    // The panic's own note of a moment ago stays above it.
    write(&match fresh(&file) {
        Some(text) => text + &line,
        None => format!("{}\n{line}", program()),
    });
}

/// What is in the note, when it was written in the last minute.
fn fresh(file: &Path) -> Option<String> {
    let age = std::fs::metadata(file).ok()?.modified().ok()?.elapsed().ok()?;
    (age < Duration::from_secs(60)).then(|| std::fs::read_to_string(file).ok()).flatten()
}

fn write(text: &str) {
    log::debug(text);
    let _ = kept::write_plain(&crate::config::data_dir().join(NAME), text.as_bytes());
}

fn program() -> String {
    format!("{} {}", crate::NAME, env!("CARGO_PKG_VERSION"))
}

fn note(said: &str, at: &str) -> String {
    format!("{}\n{}\nat {at}\n", program(), without_quotes(said))
}

/// Without what stands between quotation marks or backticks. Only the names the
/// standard library puts there itself stay.
fn without_quotes(said: &str) -> String {
    let is_name = |s: &str| matches!(s, "Err" | "Ok" | "None" | "Some") || s.starts_with("Result::") || s.starts_with("Option::");
    let mut out = String::new();
    let mut rest = said;
    while let Some((before, after)) = rest.split_once(['"', '`']) {
        out.push_str(before);
        let mark = if rest[before.len()..].starts_with('"') { '"' } else { '`' };
        if let Some((name, on)) = after.split_once(mark).filter(|(n, _)| mark == '`' && is_name(n)) {
            out.push_str(&format!("`{name}`"));
            rest = on;
            continue;
        }
        // Up to the last such mark: there may be some in the text itself.
        out.push_str("[...]");
        rest = after.rsplit_once(mark).map_or("", |(_, on)| on);
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_is_told_by_version_reason_and_place() {
        let text = note("index out of bounds: the len is 3 but the index is 9", r"src\taskbar\mod.rs:12");
        assert_eq!(text, format!("Halong {}\nindex out of bounds: the len is 3 but the index is 9\nat src\\taskbar\\mod.rs:12\n", env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn nothing_that_stood_on_the_screen_gets_into_the_note() {
        // Older standard libraries quoted the whole text they were cutting.
        for text in ["it is inside 'ö' (bytes 1..3) of `bö`se \"secret\" title`", "failed: \"a \"secret\" b\"", "no end `secret", "byte index 9 is out of bounds of `secret`"] {
            let left = without_quotes(text);
            assert!(!left.contains("secret") && !left.contains("title"), "{left}");
        }
        let unwrap = "called `Result::unwrap()` on an `Err` value: Os { code: 5, kind: PermissionDenied, message: \"C:\\Users\\A\" }";
        assert_eq!(without_quotes(unwrap), "called `Result::unwrap()` on an `Err` value: Os { code: 5, kind: PermissionDenied, message: [...] }");
    }
}
