//! Clipboard history: newest first, pinned items kept, unpinned capped,
//! saved as JSON in the data folder (atomic temp-then-rename).

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::Path;


use serde::{Deserialize, Serialize};

use crate::i18n::{bare, tr};
use crate::kept;
use crate::tools::convert::{Kind, kind_of};

pub const MAX_TEXT_BYTES: usize = 1 << 20;
pub const MAX_IMAGE_BYTES: usize = 25 << 20;
pub const MAX_IMAGE_DIR_BYTES: u64 = 200 << 20;
/// All kept text together; keeps the history file small.
pub const MAX_TOTAL_TEXT_BYTES: usize = 20 << 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClipKind {
    #[default]
    Text,
    Link,
    Image,
    Files,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: u64,
    pub kind: ClipKind,
    pub text: Option<String>,
    pub files: Vec<String>,
    pub image_file: Option<String>,
    pub pinned: bool,
    pub at_ms: i64,
    /// Copied from a password manager or an app that asked to stay out of
    /// history: shown masked, kept encrypted on disk, never searched.
    #[serde(default)]
    pub private: bool,
    /// The program it was copied from (file name), when known.
    #[serde(default)]
    pub app: Option<String>,
    /// A picture's pixels as a number, and how many there are. Those kept
    /// before 2.0.0 have neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(u32, u32)>,
    /// Taken of the screen, not copied from somewhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shot: bool,
    /// A login code in a message from there: worthless in a few minutes, and
    /// nobody's business. Never written down unless it is pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_from: Option<String>,
}

/// What the list shows of all there is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    All,
    Pictures,
    /// Links are texts too.
    Texts,
    Files,
}

impl Sort {
    pub const ALL: [Sort; 4] = [Sort::All, Sort::Pictures, Sort::Texts, Sort::Files];
}

impl ClipItem {
    /// The picture that stands for it: the first one among copied files.
    /// (Its own is in the pictures' folder: `image_file`.)
    pub fn picture_among_files(&self) -> Option<&str> {
        self.files.iter().map(String::as_str).find(|f| is_picture(f))
    }

    fn passes(&self) -> bool {
        self.code_from.is_some() && !self.pinned
    }

    /// Whether it is a picture: copied picture files are too.
    fn is_picture(&self) -> bool {
        self.kind == ClipKind::Image || self.kind == ClipKind::Files && self.files.first().is_some_and(|f| is_picture(f))
    }

    /// Whether it belongs to these.
    fn is(&self, sort: Sort) -> bool {
        match sort {
            Sort::All => true,
            Sort::Pictures => self.is_picture(),
            Sort::Texts => matches!(self.kind, ClipKind::Text | ClipKind::Link),
            Sort::Files => self.kind == ClipKind::Files,
        }
    }

    /// What a search looks through, as `bare` has it. Nobody finds what is
    /// private.
    fn words(&self) -> Option<String> {
        if self.private {
            return None;
        }
        let mut t: String = self.text.iter().flat_map(|t| t.chars().take(SEARCHED)).collect();
        for f in &self.files {
            t += &format!("\n{f}");
        }
        let mut called = |english: &str, here: &str| t += &format!("\n{english}\n{here}");
        if self.shot {
            called("screenshot", tr("Screenshot"));
        }
        if self.is_picture() {
            called("picture", tr("Picture"));
        }
        if self.kind == ClipKind::Link {
            called("link", tr("Links"));
        }
        if let Some(from) = &self.code_from {
            called("code", from);
        }
        Some(bare(&t))
    }
}

/// How far into a text a search looks (characters): somebody may have copied a
/// book.
const SEARCHED: usize = 20_000;

/// Is this file a picture, by its name?
pub fn is_picture(path: &str) -> bool {
    kind_of(path) == Some(Kind::Picture)
}

#[derive(Debug, Default)]
pub struct ClipStore {
    /// Newest first.
    pub items: Vec<ClipItem>,
    max_unpinned: usize,
    /// What a search looks through, by the item's number, once it was looked
    /// for: the next letter typed finds it ready.
    words: RefCell<HashMap<u64, Option<String>>>,
}

impl ClipStore {
    pub fn new(max_unpinned: usize) -> Self {
        ClipStore { max_unpinned, ..ClipStore::default() }
    }

    /// Adds `item` as the newest. The same thing copied again moves up instead,
    /// and keeps its number, its pin and its picture's file. What is on top
    /// afterwards is what was added. Returns image files that aren't needed (any
    /// more), for the caller to delete.
    pub fn add(&mut self, mut item: ClipItem) -> Vec<String> {
        // The same one again may be a screenshot now, or private.
        self.forget_words();
        let mut dropped = Vec::new();
        if let Some(i) = self.items.iter().position(|i| same_content(i, &item)) {
            let old = self.items.remove(i);
            dropped.extend(item.image_file.take().filter(|f| old.image_file.as_ref() != Some(f)));
            item = ClipItem {
                at_ms: item.at_ms,
                app: item.app,
                // Private once, it never becomes readable that way; nor is a
                // login code written down because it was copied by hand.
                private: old.private || item.private,
                code_from: old.code_from.clone().or(item.code_from),
                shot: old.shot || item.shot,
                ..old
            };
        }
        self.items.insert(0, item);
        dropped.extend(self.prune());
        dropped
    }

    fn prune(&mut self) -> Vec<String> {
        let mut unpinned = 0;
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if i.pinned {
                return true;
            }
            unpinned += 1;
            if unpinned <= self.max_unpinned {
                return true;
            }
            dropped.extend(i.image_file.clone());
            false
        });
        self.cap_text();
        dropped
    }

    /// Drops the oldest unpinned text items until all text fits the budget.
    fn cap_text(&mut self) {
        let len = |i: &ClipItem| i.text.as_ref().map_or(0, |t| t.len());
        let mut total: usize = self.items.iter().map(len).sum();
        while total > MAX_TOTAL_TEXT_BYTES {
            let Some(at) = self.items.iter().skip(1).rposition(|i| !i.pinned && len(i) > 0).map(|p| p + 1) else { break };
            total -= len(&self.items[at]);
            self.items.remove(at);
        }
    }

    /// Changes the cap on unpinned items; returns pruned image files.
    pub fn set_max(&mut self, max_unpinned: usize) -> Vec<String> {
        self.max_unpinned = max_unpinned;
        self.prune()
    }

    pub fn pin(&mut self, id: u64, on: bool) {
        if let Some(i) = self.items.iter_mut().find(|i| i.id == id) {
            i.pinned = on;
        }
    }

    /// Removes an item; returns its image file, if any, for deletion.
    pub fn remove(&mut self, id: u64) -> Option<String> {
        let at = self.items.iter().position(|i| i.id == id)?;
        self.items.remove(at).image_file
    }

    pub fn clear_unpinned(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        self.items.retain(|i| {
            if !i.pinned {
                dropped.extend(i.image_file.clone());
            }
            i.pinned
        });
        dropped
    }

    /// Nobody searches any more.
    pub fn forget_words(&mut self) {
        self.words.take();
    }

    /// What fits `q` among `these`, pinned ones first, then the newest. Every word
    /// has to be in there somewhere: in the text, the files' names, or what it
    /// is ("screenshot").
    pub fn search(&self, q: &str, these: Sort) -> Vec<&ClipItem> {
        let q = bare(q);
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut known = self.words.borrow_mut();
        let mut has = |i: &ClipItem| known.entry(i.id).or_insert_with(|| i.words()).as_ref().is_some_and(|t| words.iter().all(|w| t.contains(w)));
        let fits = |i: &&ClipItem| words.is_empty() || has(i);
        let mut found: Vec<&ClipItem> = self.items.iter().filter(|i| i.is(these)).filter(fits).collect();
        found.sort_by_key(|i| !i.pinned);
        found
    }

    /// Writes `<path>.tmp`, then renames it over `path`.
    /// A private item's text and file names are sealed (DPAPI) first; what
    /// fails to seal is left out rather than written in the clear. Login codes
    /// are never written down, unless somebody pinned one.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let items: Vec<ClipItem> = self.items.iter().filter(|i| !i.passes()).filter_map(|i| if i.private { sealed(i) } else { Some(i.clone()) }).collect();
        let json = serde_json::to_vec(&items).map_err(io::Error::other)?;
        kept::write(path, json)
    }

    /// A missing or unreadable file gives an empty history.
    pub fn load(path: &Path, max: usize) -> ClipStore {
        let items = kept::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<ClipItem>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|i| if i.private { unsealed(i) } else { Some(i) })
            // A picture is only ever a file in the pictures folder: a name
            // that leads anywhere else was not written by us.
            .filter(|i| i.image_file.as_deref().is_none_or(plain_name))
            .collect();
        let mut s = ClipStore { items, ..ClipStore::new(max) };
        s.prune();
        s
    }
}

/// A file name alone: no folder, drive or way up.
pub fn plain_name(f: &str) -> bool {
    !f.is_empty() && f != "." && f != ".." && !f.contains(['/', '\\', ':']) && !f.chars().any(char::is_control)
}

/// `None` when file names fail to seal: the item is then not saved at all.
fn sealed(i: &ClipItem) -> Option<ClipItem> {
    use super::secret::seal;
    let files = i.files.iter().map(|f| seal(f)).collect::<Option<Vec<_>>>()?;
    Some(ClipItem { text: i.text.as_deref().and_then(seal), files, ..i.clone() })
}

/// `None` when sealed parts can't be read (another account's file). File names
/// kept before they were sealed (1.4.0 and older) are read as they are.
fn unsealed(i: ClipItem) -> Option<ClipItem> {
    use super::secret::{is_sealed, unseal};
    let text = match &i.text {
        Some(t) => Some(unseal(t)?),
        None => None,
    };
    let files = i.files.iter().map(|f| if is_sealed(f) { unseal(f) } else { Some(f.clone()) }).collect::<Option<Vec<_>>>()?;
    Some(ClipItem { text, files, ..i })
}

/// Pictures by the number of their pixels: the same one can come as a PNG or as
/// a bitmap.
fn same_content(a: &ClipItem, b: &ClipItem) -> bool {
    let same_picture = a.hash.is_some() && a.hash == b.hash && a.size == b.size;
    a.kind == b.kind && a.text == b.text && a.files == b.files && (a.kind != ClipKind::Image || same_picture)
}

/// `Link` for a lone http(s) URL, otherwise `Text`.
pub fn classify_text(s: &str) -> ClipKind {
    let t = s.trim();
    let url = (t.starts_with("https://") || t.starts_with("http://")) && !t.contains(char::is_whitespace);
    if url { ClipKind::Link } else { ClipKind::Text }
}

pub fn accept_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_TEXT_BYTES
}

/// Image files to delete, oldest unpinned first, until the rest fit `cap`.
/// Each entry is (file, bytes, pinned, copied at).
pub fn prune_images(sizes: &[(String, u64, bool, i64)], cap: u64) -> Vec<String> {
    let mut total: u64 = sizes.iter().map(|s| s.1).sum();
    let mut old: Vec<_> = sizes.iter().filter(|s| !s.2).collect();
    old.sort_by_key(|s| s.3);
    let mut out = Vec::new();
    for (file, bytes, _, _) in old {
        if total <= cap {
            break;
        }
        total -= bytes;
        out.push(file.clone());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(id: u64, s: &str) -> ClipItem {
        ClipItem { id, kind: classify_text(s), text: Some(s.into()), files: vec![], image_file: None, pinned: false, at_ms: id as i64, ..ClipItem::default() }
    }

    fn image(id: u64, file: &str) -> ClipItem {
        ClipItem { id, kind: ClipKind::Image, text: None, files: vec![], image_file: Some(file.into()), pinned: false, at_ms: id as i64, ..ClipItem::default() }
    }

    fn secret(id: u64, s: &str) -> ClipItem {
        ClipItem { private: true, ..text(id, s) }
    }

    #[test]
    fn private_text_is_never_saved_as_plain_text() {
        let d = temp_dir("private");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2-secret"));
        s.save(&path).unwrap();
        let raw = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!raw.contains("hunter2"), "{raw}");
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items[0].text.as_deref(), Some("hunter2-secret"));
        assert!(back.items[0].private);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn secret_files(id: u64, files: &[&str]) -> ClipItem {
        ClipItem { id, kind: ClipKind::Files, text: None, files: files.iter().map(|f| f.to_string()).collect(), image_file: None, pinned: false, at_ms: id as i64, private: true, ..ClipItem::default() }
    }

    #[test]
    fn private_file_names_are_sealed_too_and_older_plain_ones_still_load() {
        let d = temp_dir("private-files");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(secret_files(1, &[r"C:\Users\me\tax-2026.pdf"]));
        s.save(&path).unwrap();
        let raw = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!raw.contains("tax-2026"), "{raw}");
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items[0].files, vec![r"C:\Users\me\tax-2026.pdf".to_string()]);
        // As 1.4.0 wrote them: plain names in a private item.
        std::fs::write(&path, serde_json::to_vec(&vec![secret_files(2, &["plain.txt"])]).unwrap()).unwrap();
        assert_eq!(ClipStore::load(&path, 10).items[0].files, vec!["plain.txt".to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_picture_named_outside_its_folder_is_not_loaded() {
        assert!(plain_name("1734.png"));
        for bad in ["", ".", "..", r"..\..\x.png", "../x.png", r"C:\x.png", "C:x.png", "a\nb.png"] {
            assert!(!plain_name(bad), "{bad:?}");
        }
        let d = temp_dir("names");
        let path = d.join("clipboard.json");
        std::fs::write(&path, serde_json::to_vec(&vec![image(1, "ok.png"), image(2, r"..\..\evil.png")]).unwrap()).unwrap();
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items.iter().map(|i| i.id).collect::<Vec<_>>(), vec![1]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn search_never_matches_private_file_names() {
        let mut s = ClipStore::new(10);
        s.add(secret_files(1, &["passwords.kdbx"]));
        assert!(s.search("passwords", Sort::All).is_empty());
        assert_eq!(s.search("", Sort::All).len(), 1, "still listed");
    }

    #[test]
    fn search_never_matches_private_text() {
        let mut s = ClipStore::new(10);
        s.add(secret(1, "hunter2"));
        assert!(s.search("hunter", Sort::All).is_empty());
        assert_eq!(s.search("", Sort::All).len(), 1, "still listed");
    }

    #[test]
    fn total_text_is_capped_oldest_unpinned_first() {
        let mut s = ClipStore::new(100);
        let big = "a".repeat(MAX_TEXT_BYTES);
        let n = (MAX_TOTAL_TEXT_BYTES / MAX_TEXT_BYTES) + 3;
        s.add(text(0, &format!("pinned{big}")));
        s.pin(0, true);
        for i in 1..=n {
            s.add(text(i as u64, &format!("{i}{big}")));
        }
        let total: usize = s.items.iter().filter_map(|i| i.text.as_ref()).map(|t| t.len()).sum();
        assert!(total <= MAX_TOTAL_TEXT_BYTES + MAX_TEXT_BYTES + 8, "{total}");
        assert!(s.items.iter().any(|i| i.id == 0), "pinned kept");
        assert!(!s.items.iter().any(|i| i.id == 1), "oldest unpinned dropped");
        assert!(s.items.iter().any(|i| i.id == n as u64), "newest kept");
    }

    #[test]
    fn lowering_the_cap_prunes_and_returns_images() {
        let mut s = ClipStore::new(5);
        s.add(image(1, "a.png"));
        s.add(text(2, "b"));
        s.add(text(3, "c"));
        assert_eq!(s.set_max(2), vec!["a.png".to_string()]);
        assert_eq!(s.items.len(), 2);
    }

    #[test]
    fn the_same_thing_copied_again_moves_up() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(text(2, "b"));
        s.add(text(3, "b"));
        assert_eq!(s.items.len(), 2);
        assert_eq!(s.items[0].text.as_deref(), Some("b"));
        assert_eq!(s.items[0].at_ms, 3, "bumped to the newest time");
        s.pin(1, true);
        s.add(text(4, "a"));
        assert_eq!(s.items.len(), 2, "not once more");
        let top = &s.items[0];
        assert_eq!((top.id, top.pinned, top.at_ms), (1, true, 4), "still the one that was pinned");
    }

    #[test]
    fn the_same_picture_is_kept_once_and_stays_a_screenshot() {
        let picture = |id, file: &str, hash, shot| ClipItem { hash: Some(hash), size: Some((8, 6)), shot, ..image(id, file) };
        let mut s = ClipStore::new(10);
        s.add(picture(1, "a.png", 7, true));
        s.add(text(2, "between"));
        assert_eq!(s.add(picture(3, "b.png", 7, false)), ["b.png"], "the second file isn't needed");
        assert_eq!((s.items.len(), s.items[0].id, s.items[0].image_file.as_deref(), s.items[0].shot), (2, 1, Some("a.png"), true));
        s.add(picture(4, "c.png", 8, false));
        assert_eq!(s.items.len(), 3);
        // Those kept before they had a number are never taken for another.
        s.add(image(5, "d.png"));
        s.add(image(6, "e.png"));
        assert_eq!(s.items.len(), 5);
    }

    #[test]
    fn what_was_private_once_stays_private() {
        for (first, second) in [(secret(1, "hunter2"), text(2, "hunter2")), (text(1, "hunter2"), secret(2, "hunter2"))] {
            let mut s = ClipStore::new(10);
            s.add(first);
            s.add(second);
            assert_eq!((s.items.len(), s.items[0].private), (1, true));
        }
    }

    #[test]
    fn login_codes_are_not_written_down() {
        let d = temp_dir("codes");
        let path = d.join("clipboard.json");
        let code = |id, c: &str| ClipItem { code_from: Some("Bank".into()), ..text(id, c) };
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(code(2, "111222"));
        s.add(code(3, "333444"));
        s.pin(3, true);
        // Copied by hand too: it stays what it was.
        s.add(text(4, "111222"));
        s.save(&path).unwrap();
        let raw = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
        assert!(!raw.contains("111222") && raw.contains("333444") && s.items.len() == 3, "{raw}");
        assert_eq!(s.search("code bank", Sort::All).len(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_list_from_before_can_still_be_read() {
        let d = temp_dir("older");
        let path = d.join("clipboard.json");
        let old = r#"[{"id":7,"kind":"Image","text":null,"files":[],"image_file":"7.png","pinned":true,"at_ms":5}]"#;
        std::fs::write(&path, old).unwrap();
        let back = ClipStore::load(&path, 10);
        assert_eq!((back.items[0].id, back.items[0].hash, back.items[0].shot), (7, None, false));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn finds_several_words_without_accents_and_what_is_kept_comes_first() {
        let mut s = ClipStore::new(20);
        s.add(text(1, "Zażółć gęślą jaźń"));
        s.add(ClipItem { shot: true, ..image(2, "a.png") });
        s.add(image(3, "b.png"));
        s.add(ClipItem { id: 4, kind: ClipKind::Files, files: vec![r"C:\Trip\Beach.JPG".into(), r"C:\Trip\plan.pdf".into()], ..ClipItem::default() });
        s.add(text(5, "https://example.com/plan"));
        s.add(text(6, "Hẹn gặp ở Đường Nguyễn Huệ"));
        // The same with each sign as a character of its own.
        s.add(text(7, "Ca\u{300} phe\u{302}"));
        s.pin(1, true);
        let of = |q: &str, tab| s.search(q, tab).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!(of("", Sort::All), [1, 7, 6, 5, 4, 3, 2], "pinned first, then the newest");
        assert_eq!(of("gesla ZAZ", Sort::All), [1]);
        assert_eq!((of("duong hue", Sort::All), of("ĐƯỜNG", Sort::All), of("ca phe", Sort::All)), (vec![6], vec![6], vec![7]));
        assert_eq!((of("screenshot", Sort::All), of("picture", Sort::All)), (vec![2], vec![4, 3, 2]));
        assert_eq!((of("plan", Sort::All), of("plan", Sort::Files)), (vec![5, 4], vec![4]));
        assert_eq!(of("", Sort::Pictures), [4, 3, 2], "copied picture files too");
        assert!(of("plan nothing", Sort::All).is_empty());
    }

    #[test]
    fn what_was_searched_once_is_ready_for_the_next_letter() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "Đường Huế"));
        s.add(secret(2, "duong"));
        assert!(s.words.borrow().is_empty() && s.search("", Sort::All).len() == 2 && s.words.borrow().is_empty(), "nothing is searched for");
        assert_eq!(s.search("duo", Sort::All).len(), 1);
        assert_eq!(s.words.borrow().get(&1), Some(&Some("duong hue".to_string())));
        assert_eq!(s.words.borrow().get(&2), Some(&None), "private");
        // The same text again, now a screenshot's: found as one.
        s.add(ClipItem { shot: true, ..text(3, "Đường Huế") });
        assert_eq!(s.search("screenshot duong", Sort::All).len(), 1);
        s.forget_words();
        assert!(s.words.borrow().is_empty());
    }

    #[test]
    fn pictures_are_known_by_their_names() {
        assert!(is_picture(r"C:\a.b\c.PnG") && !is_picture(r"C:\a.png\c") && !is_picture("png"));
    }

    #[test]
    fn prune_keeps_pinned_and_caps_unpinned_at_max() {
        let mut s = ClipStore::new(3);
        s.add(text(1, "one"));
        s.pin(1, true);
        for (i, t) in ["two", "three", "four", "five"].iter().enumerate() {
            s.add(text(i as u64 + 2, t));
        }
        assert_eq!(s.items.len(), 4);
        assert!(s.items.iter().any(|i| i.id == 1 && i.pinned));
        assert!(!s.items.iter().any(|i| i.id == 2), "oldest unpinned pruned");
    }

    #[test]
    fn pruned_images_are_returned_for_deletion() {
        let mut s = ClipStore::new(1);
        s.add(image(1, "a.png"));
        assert_eq!(s.add(text(2, "x")), vec!["a.png".to_string()]);
    }

    #[test]
    fn remove_and_clear_return_image_files() {
        let mut s = ClipStore::new(10);
        s.add(image(1, "a.png"));
        s.add(image(2, "b.png"));
        s.add(text(3, "keep"));
        s.pin(3, true);
        assert_eq!(s.remove(1), Some("a.png".into()));
        assert_eq!(s.clear_unpinned(), vec!["b.png".to_string()]);
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn classify_link_vs_text() {
        assert_eq!(classify_text("https://x.y/z"), ClipKind::Link);
        assert_eq!(classify_text("  http://x.y  "), ClipKind::Link);
        assert_eq!(classify_text("see https://x.y"), ClipKind::Text);
        assert_eq!(classify_text("ftp://x.y"), ClipKind::Text);
    }

    #[test]
    fn rejects_text_over_1mib() {
        assert!(accept_text("hi"));
        assert!(!accept_text(""));
        assert!(!accept_text(" \n\t "));
        assert!(!accept_text(&"a".repeat(MAX_TEXT_BYTES + 1)));
        assert!(accept_text(&"a".repeat(MAX_TEXT_BYTES)));
    }

    #[test]
    fn search_is_case_insensitive_and_can_look_at_one_kind() {
        let mut s = ClipStore::new(10);
        s.add(text(1, "Hello World"));
        s.add(text(2, "https://hello.example"));
        s.add(ClipItem { id: 3, kind: ClipKind::Files, text: None, files: vec![r"C:\x\HELLO.txt".into()], image_file: None, pinned: false, at_ms: 3, ..ClipItem::default() });
        assert_eq!(s.search("hello", Sort::All).len(), 3);
        let of = |q: &str, these| s.search(q, these).iter().map(|i| i.id).collect::<Vec<_>>();
        assert_eq!((of("HELLO", Sort::Texts), of("", Sort::Files), of("", Sort::Pictures)), (vec![2, 1], vec![3], vec![]), "links are texts");
        s.add(text(4, "Işık faturası"));
        assert_eq!(s.search("IŞIK", Sort::All).len(), 1, "the Turkish i's too");
        assert_eq!(s.search("isik", Sort::All).len(), 1);
    }

    #[test]
    fn prune_images_removes_oldest_unpinned_until_under_cap() {
        let sizes = vec![
            ("old.png".to_string(), 50, false, 1),
            ("pinned.png".to_string(), 50, true, 0),
            ("mid.png".to_string(), 50, false, 2),
            ("new.png".to_string(), 50, false, 3),
        ];
        assert_eq!(prune_images(&sizes, 120), vec!["old.png".to_string(), "mid.png".to_string()]);
        assert!(prune_images(&sizes, 500).is_empty());
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("np-clip-{name}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        d
    }

    #[test]
    fn save_is_atomic_temp_then_rename() {
        let d = temp_dir("save");
        let path = d.join("clipboard.json");
        let mut s = ClipStore::new(10);
        s.add(text(1, "a"));
        s.add(image(2, "b.png"));
        s.save(&path).unwrap();
        assert!(!d.join("clipboard.json.tmp").exists());
        let back = ClipStore::load(&path, 10);
        assert_eq!(back.items, s.items);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn corrupt_file_loads_empty() {
        let d = temp_dir("corrupt");
        let path = d.join("clipboard.json");
        std::fs::write(&path, "{not json").unwrap();
        assert!(ClipStore::load(&path, 10).items.is_empty());
        assert!(ClipStore::load(&d.join("missing.json"), 10).items.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }
}
