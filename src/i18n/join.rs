//! One text for each language, from its main file `lang/<code>.txt` and the
//! parts beside it, `lang/more/<group>/<code>.txt`. So several people can add
//! texts at the same time without touching the same file. `build.rs` packs
//! what comes out of here; the tests in `keys` read that same text.

use std::path::{Path, PathBuf};

/// The folder with the parts.
pub const MORE: &str = "more";

/// The folders in `dir`, by name.
fn folders(dir: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    all.sort();
    all
}

/// The codes of the languages with a main file in `lang`, by name.
pub fn codes(lang: &Path) -> Vec<String> {
    let mut all: Vec<String> = texts_in(lang).into_iter().filter(|c| c != "keys").collect();
    all.sort();
    all
}

/// What the `.txt` files in `dir` are called, without the ending.
fn texts_in(dir: &Path) -> Vec<String> {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path());
    files.filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "txt")).filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned())).collect()
}

/// Everything there is for `code`. A comment names each part, so that a line
/// with a mistake can be found.
pub fn joined(lang: &Path, code: &str) -> std::io::Result<String> {
    let name = format!("{code}.txt");
    let mut out = std::fs::read_to_string(lang.join(&name))?;
    for group in folders(&lang.join(MORE)) {
        let part = match std::fs::read_to_string(group.join(&name)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("# {MORE}/{}\n", group.file_name().unwrap_or_default().to_string_lossy()));
        out.push_str(part.strip_prefix('\u{FEFF}').unwrap_or(&part));
    }
    Ok(out)
}

/// Files in the parts that belong to no language, such as `pt.txt` where it is
/// `pt-BR.txt`: nobody would ever see what is in them.
pub fn strays(lang: &Path) -> Vec<String> {
    let known = codes(lang);
    let groups = folders(&lang.join(MORE));
    let stray = |g: &PathBuf| {
        let group = g.file_name().unwrap_or_default().to_string_lossy().into_owned();
        texts_in(g).into_iter().filter(|c| !known.contains(c)).map(move |c| format!("{MORE}/{group}/{c}.txt")).collect::<Vec<_>>()
    };
    groups.iter().flat_map(stray).collect()
}
