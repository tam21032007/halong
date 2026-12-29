//! What was opened from Search, the last first: shown while nothing is typed.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::pages;
use super::{Found, Target};
use crate::kept;
use crate::log;

pub const MOST: usize = 10;

/// A result as it is in the file.
#[derive(Serialize, Deserialize)]
struct Entry {
    kind: Kind,
    name: String,
    detail: String,
    /// The app's id, the page's address, the path or the words.
    what: String,
    /// When (seconds since 1970); 0 in files of older versions.
    #[serde(default)]
    at: u64,
}

#[derive(Serialize, Deserialize)]
enum Kind {
    App,
    Page,
    File,
    Web,
}

impl Entry {
    /// None: an answer, a window, an address or a command, which are not kept.
    fn of(f: &Found, at: u64) -> Option<Entry> {
        let (kind, what) = match &f.target {
            Target::App(id) => (Kind::App, id.as_str()),
            Target::Page(address) => (Kind::Page, *address),
            Target::File(path) => (Kind::File, path.as_str()),
            Target::Web(words) => (Kind::Web, words.as_str()),
            Target::Answer(_) | Target::Window(_) | Target::Site { .. } | Target::Do(_) => return None,
        };
        Some(Entry { kind, name: f.name.clone(), detail: f.detail.clone(), what: what.into(), at })
    }

    /// None: a settings page this version doesn't have.
    fn found(self) -> Option<Opened> {
        let target = match self.kind {
            Kind::App => Target::App(self.what),
            Kind::Page => Target::Page(pages::at(&self.what)?.address),
            Kind::File => Target::File(self.what),
            Kind::Web => Target::Web(self.what),
        };
        Some((Found { name: self.name, detail: self.detail, target }, self.at))
    }
}

/// What was opened, and when.
type Opened = (Found, u64);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// As it is listed: words for the web by themselves.
fn listed(f: &Found) -> Found {
    match &f.target {
        Target::Web(words) => Found { name: words.clone(), ..f.clone() },
        _ => f.clone(),
    }
}

#[derive(Default)]
pub struct Recent {
    list: Vec<Found>,
    /// When each was opened.
    at: Vec<u64>,
    /// Where it is kept.
    file: Option<PathBuf>,
}

impl Recent {
    /// A missing or unreadable file is an empty list.
    pub fn load(file: PathBuf) -> Recent {
        let read = kept::read(&file).ok().and_then(|b| serde_json::from_slice::<Vec<Entry>>(&b).ok()).unwrap_or_default();
        let (list, at) = read.into_iter().filter_map(Entry::found).take(MOST).unzip();
        Recent { list, at, file: Some(file) }
    }

    pub fn is_loaded(&self) -> bool {
        self.file.is_some()
    }

    pub fn list(&self) -> &[Found] {
        &self.list
    }

    /// When number `i` of the list was opened (seconds since 1970).
    pub fn at(&self, i: usize) -> u64 {
        self.at.get(i).copied().unwrap_or(0)
    }

    pub fn add(&mut self, f: &Found) {
        if Entry::of(f, 0).is_none() {
            return;
        }
        let rest: Vec<Opened> = self.but(&f.target).take(MOST - 1).collect();
        self.set(std::iter::once((listed(f), now())).chain(rest).collect());
    }

    fn but(&self, t: &Target) -> impl Iterator<Item = Opened> {
        self.list.iter().cloned().zip(self.at.iter().copied()).filter(move |(f, _)| f.target != *t)
    }

    pub fn forget(&mut self, t: &Target) {
        let rest = self.but(t).collect();
        self.set(rest);
    }

    pub fn clear(&mut self) {
        self.set(Vec::new());
    }

    fn set(&mut self, all: Vec<Opened>) {
        let entries: Vec<Entry> = all.iter().filter_map(|(f, at)| Entry::of(f, *at)).collect();
        (self.list, self.at) = all.into_iter().unzip();
        let Some(file) = &self.file else { return };
        if let Err(e) = save(&entries, file) {
            log::debug(&format!("keeping what was searched failed: {e}"));
        }
    }
}

fn save(entries: &[Entry], file: &Path) -> io::Result<()> {
    let json = serde_json::to_vec(entries).map_err(io::Error::other)?;
    kept::write(file, json)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(n: usize) -> Found {
        Found { name: format!("App {n}"), detail: "App".into(), target: Target::App(format!("id{n}")) }
    }

    #[test]
    fn the_last_opened_is_first_once_and_ten_are_kept() {
        let mut r = Recent::default();
        for n in (0..14).chain([9]) {
            r.add(&app(n));
        }
        assert_eq!(r.list().len(), MOST);
        assert_eq!(r.list()[..3], [app(9), app(13), app(12)]);
        assert_eq!(r.list().iter().filter(|f| **f == app(9)).count(), 1);
    }

    #[test]
    fn a_web_search_is_listed_by_its_words() {
        let mut r = Recent::default();
        r.add(&Found { name: "Search the web for “tea”".into(), detail: String::new(), target: Target::Web("tea".into()) });
        assert_eq!(r.list()[0].name, "tea");
    }

    #[test]
    fn what_was_asked_or_done_leaves_no_trace() {
        let mut r = Recent::default();
        for target in [Target::Site { address: "https://example.com".into(), sure: true }, Target::Do(super::super::words::Command::Screenshot), Target::Window(7), Target::Answer("42".into())] {
            r.add(&Found { name: "x".into(), detail: String::new(), target });
        }
        assert!(r.list().is_empty());
    }

    #[test]
    fn it_is_still_there_after_a_restart_until_cleared() {
        let dir = std::env::temp_dir().join(format!("np-recent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("search.json");
        let mut r = Recent::load(file.clone());
        let page = Found { name: "Display".into(), detail: "Settings".into(), target: Target::Page("ms-settings:display") };
        let doc = Found { name: "চা.txt".into(), detail: "D:\\a".into(), target: Target::File("D:\\a\\চা.txt".into()) };
        for f in [&page, &doc, &app(1)] {
            r.add(f);
        }
        assert_eq!(Recent::load(file.clone()).list(), [app(1), doc.clone(), page.clone()]);
        r.forget(&doc.target);
        assert_eq!(Recent::load(file.clone()).list(), [app(1), page]);
        r.clear();
        assert!(Recent::load(file.clone()).list().is_empty());
        // One of an older version, which didn't say when.
        std::fs::write(&file, r#"[{"kind":"App","name":"App 1","detail":"App","what":"id1"}]"#).unwrap();
        let mut r = Recent::load(file.clone());
        assert_eq!((r.list(), r.at(0)), ([app(1)].as_slice(), 0));
        r.add(&app(2));
        assert!(r.at(0) > 1_700_000_000 && r.at(1) == 0 && Recent::load(file.clone()).at(0) == r.at(0));
        std::fs::write(&file, "{").unwrap();
        assert!(Recent::load(file).list().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
