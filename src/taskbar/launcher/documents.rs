//! Documents opened lately anywhere on this PC, for "Recent" in Start:
//! the links Windows itself keeps of them. They are only read, never copied, and
//! not at all while Windows' own switch for them is off.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::Registry::HKEY_CURRENT_USER;

use crate::search::registry;
use crate::taskbar::pins;

/// More than are shown: some may have been opened here too.
const MOST: usize = 12;
/// Links looked at for them: many lead to folders, or to what is gone.
const LINKS: usize = 40;

/// A document, and when it was opened (seconds since 1970).
#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    pub name: String,
    pub path: String,
    pub at: u64,
}

/// The documents, the last opened first. Reads a few dozen links: not on the UI
/// thread, and with COM started.
pub fn read() -> Vec<Document> {
    let explorer = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
    if registry::number(HKEY_CURRENT_USER, explorer, "Start_TrackDocs") == Some(0) {
        return Vec::new();
    }
    let Some(dir) = std::env::var_os("APPDATA") else { return Vec::new() };
    let links = newest(&PathBuf::from(dir).join(r"Microsoft\Windows\Recent"));
    let targets = links.iter().map(|(at, l)| (pins::property(&l.to_string_lossy(), &pins::PKEY_LINK_TARGET), *at));
    chosen(targets, |p| Path::new(p).is_file())
}

/// The links in `dir` and when they were made, the last first.
fn newest(dir: &Path) -> Vec<(u64, PathBuf)> {
    let made = |e: std::fs::DirEntry| -> Option<(SystemTime, PathBuf)> {
        let path = e.path();
        path.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")).then_some(())?;
        Some((e.metadata().ok()?.modified().ok()?, path))
    };
    let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(made).collect();
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    all.into_iter().take(LINKS).map(|(at, p)| (at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()), p)).collect()
}

/// Of what the links lead to, the files that are there, each once. A drive on the
/// network isn't woken only to be listed.
fn chosen(targets: impl Iterator<Item = (String, u64)>, is_file: impl Fn(&str) -> bool) -> Vec<Document> {
    let mut out: Vec<Document> = Vec::new();
    for (path, at) in targets {
        if out.len() == MOST {
            break;
        }
        let on_a_drive = path.get(1..3) == Some(":\\");
        if on_a_drive && !out.iter().any(|d| d.path.eq_ignore_ascii_case(&path)) && is_file(&path) {
            out.push(Document { name: crate::search::split_path(&path).0.to_string(), path, at });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_document_that_is_there_is_listed_once() {
        let links = ["D:\\a\\Plan.docx", "", "\\\\server\\x.txt", "D:\\gone.txt", "d:\\A\\plan.docx", "D:\\b.pdf"].into_iter().zip(1..).map(|(l, at)| (l.to_string(), at));
        let list = chosen(links, |p| {
            assert!(!p.starts_with("\\\\"), "nobody is asked on the network");
            !p.contains("gone")
        });
        let d = |name: &str, path: &str, at| Document { name: name.into(), path: path.into(), at };
        assert_eq!(list, [d("Plan.docx", "D:\\a\\Plan.docx", 1), d("b.pdf", "D:\\b.pdf", 6)]);
        assert_eq!(chosen((0..99).map(|i| (format!("D:\\{i}.txt"), i)), |_| true).len(), MOST);
    }

    #[test]
    fn the_last_links_come_first() {
        let dir = std::env::temp_dir().join(format!("np-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (i, name) in ["old.lnk", "new.LNK", "no link.txt"].into_iter().enumerate() {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1000 * (i as u64 + 1))).unwrap();
        }
        let names: Vec<String> = newest(&dir).iter().map(|(_, p)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(names, ["new.LNK", "old.lnk"]);
    }
}
