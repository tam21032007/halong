//! The Wallpapers tab: sections of pictures that change every day, cut to
//! the screen's size, and one of those on this PC (`local`); a click puts one
//! on the desktop. The user's own wallpaper is copied first and stays one
//! click away. Everything is kept in `data\wallpapers`; pictures of this PC
//! are only shown to Windows where they are.

pub mod behind;
pub mod colours;
pub mod desk;
pub mod local;
pub mod panel;
pub mod sources;
mod tall;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::calendar::dates::Day;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::monitors;
use crate::net::{self, Net};
use crate::render::image::{decode_pixels, save_cut};
use desk::Slot;
use sources::{Picture, SECTIONS, Section, THUMB};

/// One job at a time changes the desktop or deletes files.
static JOB: Mutex<()> = Mutex::new(());

/// Windows takes a moment to put a picture up (about 0.3 s here).
const SETTLE: Duration = Duration::from_secs(10);
const SETTLE_STEP: Duration = Duration::from_millis(50);

/// Turning past the tab takes less, and then reads nothing.
const OPEN_FIRST: Duration = Duration::from_millis(150);

/// Copies of the user's own wallpaper start with this.
const YOURS: &str = "yours-";
// What went wrong, in English: the tab translates them where it shows them.
const OFFLINE: &str = k!("The picture service didn't answer");
const NOT_SET: &str = k!("Windows didn't take the picture");
const NOT_KEPT: &str = k!("Couldn't keep a copy of your own wallpaper, so nothing was changed");
const NO_FILES: &str = k!("No pictures were found on this PC");

/// A wallpaper in the tab.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Pick {
    /// The user's own, from before ours.
    Yours,
    Picture(String),
    /// One of this PC, where it is.
    File(PathBuf),
}

/// Small pixels of a card, ready to upload (premultiplied BGRA).
#[derive(PartialEq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Pixels({}x{})", self.w, self.h)
    }
}

/// What the background jobs tell the tab.
#[derive(Debug)]
pub enum News {
    Pictures(Section, Vec<Picture>),
    /// Those of this PC, and whether there is one of the user's from before.
    Files { files: Vec<PathBuf>, yours: bool },
    /// What the desktop shows.
    Current(Pick),
    Thumb(Pick, Pixels),
    /// The section's list is up to date, or why not.
    Looked(Section, Result<(), String>),
    /// A change is done, or why not.
    Changed(Result<(), String>),
    /// The picture of the day is up, or why not.
    Daily(Result<(), String>),
}

/// Kept between runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// Screen and file name (in our folder) of the user's own wallpaper.
    yours: Vec<(String, String)>,
    /// The last picture put up by itself; of this PC's, the day of it.
    daily: String,
}

/// A section's pictures as last fetched.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Listed {
    /// The day they are for (see `Day::number`).
    day: i64,
    pictures: Vec<Picture>,
}

fn list_file(s: Section) -> String {
    format!("list-{}.json", s.name())
}

fn dir() -> PathBuf {
    let d = crate::config::data_dir().join("wallpapers");
    let _ = std::fs::create_dir_all(d.join("small"));
    d
}

fn read_json<T: serde::de::DeserializeOwned + Default>(name: &str) -> T {
    std::fs::read(dir().join(name)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// What is kept between runs. Not there yet is fine; there but unreadable
/// isn't: writing it anew would forget the user's own wallpaper.
fn read_kept() -> Result<Kept, String> {
    let bytes = match std::fs::read(dir().join("kept.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Kept::default()),
        Err(e) => {
            log::debug(&format!("kept.json: {e}"));
            return Err(NOT_KEPT.into());
        }
    };
    serde_json::from_slice(&bytes).map_err(|e| {
        log::debug(&format!("kept.json: {e}"));
        NOT_KEPT.into()
    })
}

/// Written beside and moved into place, so no half file is ever used.
fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension("part");
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, path)
}

fn write_json<T: Serialize>(name: &str, v: &T) -> std::io::Result<()> {
    write_whole(&dir().join(name), &serde_json::to_vec(v)?)
}

/// The largest screen's size, which the pictures are cut to.
pub fn screen_size() -> (u32, u32) {
    let sizes = monitors::enumerate().into_iter().map(|m| (m.rect.width().max(1) as u32, m.rect.height().max(1) as u32));
    sizes.max_by_key(|(w, h)| u64::from(*w) * u64::from(*h)).unwrap_or((1920, 1080))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Whether a file is in our folder, or was before the app was moved.
fn in_ours(p: &Path, folder: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    p.parent().is_some_and(|d| same_path(d, folder) || lower(d).ends_with(r"data\wallpapers"))
}

/// The picture of ours a desktop path shows; `None` for the user's own.
fn ours(path: &str, folder: &Path) -> Option<String> {
    let p = Path::new(path);
    if !in_ours(p, folder) {
        return None;
    }
    sources::id_of_file(p.file_name()?.to_str()?).map(str::to_string)
}

fn current(slots: &[Slot], folder: &Path) -> Pick {
    slots.iter().find_map(|s| ours(&s.path, folder)).map_or(Pick::Yours, Pick::Picture)
}

/// The extension for the copy; Windows keeps a JPEG without one when the
/// original is gone.
fn copy_ext(path: &Path) -> String {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if (2..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) { ext } else { "jpg".into() }
}

/// Where Windows keeps the picture it last put up itself.
fn windows_copy() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Themes\TranscodedWallpaper")
}

/// Whether a screen shows something of the user's that isn't kept yet. A
/// screen without a picture never replaces a picture kept before.
fn is_new_own(s: &Slot, kept: &Kept, folder: &Path) -> bool {
    if s.path.is_empty() {
        return !kept.yours.iter().any(|(screen, f)| *screen == s.screen || !f.is_empty());
    }
    let p = Path::new(&s.path);
    let is_copy = in_ours(p, folder) && p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(YOURS));
    !is_copy && ours(&s.path, folder).is_none()
}

/// `kept` with a screen's own picture in place of the one before.
fn with_own(kept: &Kept, screen: &str, file: String) -> Kept {
    let others = kept.yours.iter().filter(|(s, _)| s != screen).cloned();
    Kept { yours: others.chain([(screen.to_string(), file)]).collect(), ..kept.clone() }
}

/// Copies the user's own wallpaper into our folder when it isn't there yet.
/// `safe`: it stays in sight without that.
fn keep_yours(slots: &[Slot], kept: &Kept, safe: impl Fn(&Path) -> bool) -> std::io::Result<Kept> {
    let folder = dir();
    let new: Vec<&Slot> = slots.iter().filter(|s| is_new_own(s, kept, &folder) && !safe(Path::new(&s.path))).collect();
    if new.is_empty() {
        return Ok(kept.clone());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut next = kept.clone();
    for (i, s) in new.into_iter().enumerate() {
        if s.path.is_empty() {
            next = with_own(&next, &s.screen, String::new());
            continue;
        }
        let mut name = format!("{YOURS}{stamp}-{i}.{}", copy_ext(Path::new(&s.path)));
        if std::fs::copy(&s.path, folder.join(&name)).is_err() {
            name = format!("{YOURS}{stamp}-{i}.jpg");
            std::fs::copy(windows_copy(), folder.join(&name))?;
        }
        next = with_own(&next, &s.screen, name);
    }
    write_json("kept.json", &next)?;
    Ok(next)
}

/// Whether a file in our folder can go: only pictures we fetched that no
/// screen shows, and only while Windows says what every screen shows. The
/// copies of the user's own always stay.
fn can_go(name: &str, slots: &[Slot], elsewhere: &[String], folder: &Path) -> bool {
    let known = !slots.is_empty() && slots.iter().all(|s| !s.screen.is_empty() && !s.path.is_empty());
    let old_list = name == "pictures.json";
    let shown = slots.iter().map(|s| &s.path).chain(elsewhere).any(|p| same_path(Path::new(p), &folder.join(name)));
    old_list || (known && !shown && (sources::id_of_file(name).is_some() || name.ends_with(".part")))
}

/// Deletes what nothing needs any more: pictures off the desktop and cards
/// no section lists. Only while holding `JOB`, after a change has settled.
fn tidy(slots: &[Slot]) {
    let folder = dir();
    let remove = |d: &Path, can_go: &dyn Fn(&str) -> bool| {
        for f in std::fs::read_dir(d).into_iter().flatten().flatten() {
            if f.path().is_file() && can_go(&f.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    };
    let listed: Vec<String> = SECTIONS.iter().flat_map(|s| read_json::<Listed>(&list_file(s.0)).pictures).map(|p| format!("{}.jpg", p.id)).collect();
    // (A half-written card is another section's, being fetched now.)
    remove(&folder.join("small"), &|name| !name.ends_with(".part") && !listed.iter().any(|l| l == name));
    let elsewhere = desk::on_virtual_desktops();
    remove(&folder, &|name| can_go(name, slots, &elsewhere, &folder));
}

fn fetched(net: &Net, id: &str, size: (u32, u32), small: bool) -> Result<Vec<u8>, String> {
    let url = sources::address(id, size, small).ok_or(OFFLINE)?;
    let got = net.bytes(&url).map_err(|e| {
        log::debug(&format!("wallpaper download failed: {:#010x}", e.code().0));
        OFFLINE.to_string()
    })?;
    got.filter(|b| sources::is_picture(b)).ok_or(OFFLINE.to_string())
}

/// The picture cut to the screen, as a file.
fn full_file(net: &Net, id: &str, size: (u32, u32)) -> Result<PathBuf, String> {
    let file = dir().join(sources::file_name(id, size));
    if file.exists() {
        return Ok(file);
    }
    let bytes = fetched(net, id, size, false)?;
    let part = file.with_extension("part");
    save_cut(&bytes, size, &part).map_err(|e| {
        log::debug(&format!("cutting a wallpaper failed: {:#010x}", e.code().0));
        k!("Couldn't save the picture").to_string()
    })?;
    std::fs::rename(&part, &file).map_err(|e| crate::i18n::trf("Couldn't save the picture: {}", &[&e]))?;
    Ok(file)
}

fn send(tx: &EventSender, n: News) {
    tx.send(AppEvent::Wallpaper(n));
}

fn send_thumb(tx: &EventSender, pick: Pick, path: &Path) {
    let pixels = std::fs::read(path).ok().and_then(|b| decode_pixels(&b, THUMB.0).ok());
    if let Some((w, h, px)) = pixels {
        send(tx, News::Thumb(pick, Pixels { w, h, px }));
    }
}

fn small_file(id: &str) -> PathBuf {
    dir().join("small").join(format!("{id}.jpg"))
}

/// The name of the card made of a picture of this PC: another one once the
/// picture has changed.
fn card_name(path: &Path, len: u64, changed: Option<std::time::SystemTime>) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (path.to_string_lossy().to_lowercase(), len, changed).hash(&mut h);
    format!("here-{:016x}", h.finish())
}

/// The card of a picture of this PC. Photos are large, and forty of them would be
/// read each time the tab opens: what was made small once is kept until `tidy`.
fn card_of(path: &Path) -> Option<PathBuf> {
    let m = std::fs::metadata(path).ok()?;
    let small = small_file(&card_name(path, m.len(), m.modified().ok()));
    if small.exists() {
        return Some(small);
    }
    let _ = small.parent().map(std::fs::create_dir_all);
    let part = small.with_extension("part");
    save_cut(&std::fs::read(path).ok()?, THUMB, &part).ok()?;
    std::fs::rename(&part, &small).ok()?;
    Some(small)
}

/// The kept copy of the user's own, if there is one.
fn copy_of(kept: &Kept) -> Option<PathBuf> {
    kept.yours.iter().find(|(_, f)| !f.is_empty()).map(|(_, f)| dir().join(f))
}

/// What the desktop shows, among pictures of this PC.
fn current_of(slots: &[Slot], files: &[PathBuf], folder: &Path) -> Pick {
    let file = slots.iter().find_map(|s| files.iter().find(|f| same_path(f, Path::new(&s.path))));
    file.map_or_else(|| current(slots, folder), |f| Pick::File(f.clone()))
}

/// Fills the section with the pictures of this PC; `folder` is the chosen one.
pub fn look_here(tx: EventSender, folder: String, open: Arc<AtomicBool>) {
    net::spawn("wallpapers", move || {
        std::thread::sleep(OPEN_FIRST);
        if !open.load(Ordering::Relaxed) {
            return;
        }
        let slots = desk::now().unwrap_or_default();
        let files = local::Places::now(&folder, &slots, &dir()).pictures();
        let copy = copy_of(&read_json("kept.json"));
        send(&tx, News::Files { files: files.clone(), yours: copy.is_some() });
        send(&tx, News::Current(current_of(&slots, &files, &dir())));
        let wanted = || open.load(Ordering::Relaxed);
        if let Some(copy) = copy.filter(|_| wanted()) {
            send_thumb(&tx, Pick::Yours, &copy);
        }
        // One after the other, and only for a tab that is still open.
        for f in files.into_iter().take_while(|_| wanted()) {
            let card = card_of(&f);
            send_thumb(&tx, Pick::File(f.clone()), card.as_deref().unwrap_or(&f));
        }
    });
}

/// Fills a section: what is kept at once, then (with `refresh`) what is new.
/// `open` says whether the tab still is: pictures are only read for an open
/// one, and not before it has been open for a moment.
pub fn look(tx: EventSender, section: Section, refresh: bool, open: Arc<AtomicBool>) {
    net::spawn("wallpapers", move || {
        std::thread::sleep(OPEN_FIRST);
        if !refresh && !open.load(Ordering::Relaxed) {
            return;
        }
        let known: Listed = read_json(&list_file(section));
        send(&tx, News::Pictures(section, known.pictures.clone()));
        let kept: Kept = read_json("kept.json");
        let slots = desk::now().unwrap_or_default();
        let now = current(&slots, &dir());
        // The user's own: on the desktop, or the copy kept of it.
        let copy = copy_of(&kept);
        let own = match now {
            Pick::Yours => slots.iter().find(|s| !s.path.is_empty()).map(|s| PathBuf::from(&s.path)).or(copy),
            Pick::Picture(_) | Pick::File(_) => copy,
        };
        send(&tx, News::Current(now));
        if let Some(path) = own.filter(|_| open.load(Ordering::Relaxed)) {
            send_thumb(&tx, Pick::Yours, &path);
        }
        for p in known.pictures.iter().take_while(|_| open.load(Ordering::Relaxed)) {
            send_thumb(&tx, Pick::Picture(p.id.clone()), &small_file(&p.id));
        }
        if refresh {
            send(&tx, News::Looked(section, look_for_new(&tx, section, &known)));
        }
    });
}

/// Today's pictures of a section, asked for once a day (Bing's can change
/// at any time).
fn todays(net: &Net, section: Section, size: (u32, u32)) -> Result<Listed, String> {
    let day = Day::today().number();
    let known: Listed = read_json(&list_file(section));
    if known.day == day && !known.pictures.is_empty() && !section.changes_any_time() {
        return Ok(known);
    }
    let got = sources::fetch(net, section, day, size).map_err(|e| {
        log::debug(&format!("wallpaper list failed: {:#010x}", e.code().0));
        OFFLINE
    })?;
    if got.is_empty() {
        return Err(OFFLINE.into());
    }
    let new = Listed { day, pictures: got };
    if let Err(e) = write_json(&list_file(section), &new) {
        log::debug(&format!("wallpaper list not saved: {e}"));
    }
    Ok(new)
}

fn look_for_new(tx: &EventSender, section: Section, known: &Listed) -> Result<(), String> {
    let net = Net::new().map_err(|_| OFFLINE)?;
    let new = todays(&net, section, screen_size())?;
    if new.pictures != known.pictures {
        send(tx, News::Pictures(section, new.pictures.clone()));
    }
    for p in &new.pictures {
        let small = small_file(&p.id);
        if small.exists() {
            if !known.pictures.contains(p) {
                send_thumb(tx, Pick::Picture(p.id.clone()), &small);
            }
            continue;
        }
        let got = fetched(&net, &p.id, THUMB, true).and_then(|b| write_whole(&small, &b).map_err(|e| e.to_string()));
        match got {
            Ok(()) => send_thumb(tx, Pick::Picture(p.id.clone()), &small),
            Err(e) => log::debug(&e),
        }
    }
    // Not while a picture is being put up.
    let _one = JOB.lock().unwrap_or_else(|e| e.into_inner());
    tidy(&desk::now().unwrap_or_default());
    Ok(())
}

/// Waits until `done` says so of the desktop. Windows answers "set" at once
/// and goes on showing (and reporting) the old picture for a while; whoever
/// deletes a file before that has passed leaves the desktop black.
fn settled(done: impl Fn(&[Slot]) -> bool, now: impl Fn() -> Vec<Slot>, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        if done(&now()) {
            return true;
        }
        if start.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(SETTLE_STEP);
    }
}

fn all_show(slots: &[Slot], file: &Path) -> bool {
    !slots.is_empty() && slots.iter().all(|s| same_path(Path::new(&s.path), file))
}

fn desk_now() -> Vec<Slot> {
    desk::now().unwrap_or_default()
}

/// Puts picture `id` on every screen, keeping the user's own first.
fn put_up(net: &Net, id: &str, size: (u32, u32)) -> Result<Kept, String> {
    show(&full_file(net, id, size)?, |_| false)
}

/// Puts a picture of this PC on every screen. What was there and can still be
/// found there needs no copy: a click a day would fill the disk with them.
fn put_up_file(file: &Path, folder: &str) -> Result<Kept, String> {
    if !file.is_file() {
        return Err(k!("This picture isn't there any more").into());
    }
    let places = local::Places::now(folder, &[], &dir());
    show(file, |p| places.stays(p))
}

fn show(file: &Path, safe: impl Fn(&Path) -> bool) -> Result<Kept, String> {
    let slots = desk::now().map_err(|_| NOT_SET)?;
    let kept = keep_yours(&slots, &read_kept()?, safe).map_err(|e| {
        log::debug(&format!("keeping the old wallpaper failed: {e}"));
        NOT_KEPT
    })?;
    desk::set_all(&file.to_string_lossy()).map_err(|e| {
        log::debug(&format!("setting the wallpaper failed: {:#010x}", e.code().0));
        NOT_SET
    })?;
    settled(|s| all_show(s, file), desk_now, SETTLE).then_some(kept).ok_or(NOT_SET.into())
}

/// The user's own wallpaper again, from the copies.
fn put_back() -> Result<(), String> {
    let kept = read_kept()?;
    if kept.yours.is_empty() {
        return Err(k!("There is no wallpaper of your own to go back to").into());
    }
    let slots = own_slots(&kept, &desk_now(), &dir());
    desk::set_each(&slots).map_err(|_| NOT_SET.to_string())?;
    let shows = |now: &[Slot], s: &Slot| now.iter().any(|n| n.screen == s.screen && same_path(Path::new(&n.path), Path::new(&s.path)));
    let folder = dir();
    let done = |now: &[Slot]| {
        let mut own = slots.iter().filter(|s| !s.path.is_empty()).peekable();
        !now.is_empty() && if own.peek().is_some() { own.all(|s| shows(now, s)) } else { current(now, &folder) == Pick::Yours }
    };
    settled(done, desk_now, SETTLE).then_some(()).ok_or(NOT_SET.into())
}

/// The user's own picture for every screen there is now; one that came later
/// gets another screen's.
fn own_slots(kept: &Kept, now: &[Slot], folder: &Path) -> Vec<Slot> {
    let full = |f: &str| if f.is_empty() { String::new() } else { folder.join(f).to_string_lossy().into_owned() };
    let any = kept.yours.iter().find(|(_, f)| !f.is_empty()).map_or("", |(_, f)| f);
    let of = |screen: &str| kept.yours.iter().find(|(s, _)| s == screen).map_or(any, |(_, f)| f);
    now.iter().map(|s| Slot { screen: s.screen.clone(), path: full(of(&s.screen)) }).collect()
}

/// Only once the change has settled. `file`: the one of this PC that was put up.
fn after_change(tx: &EventSender, file: Option<&Path>) {
    let slots = desk_now();
    if !slots.is_empty() {
        let files: Vec<PathBuf> = file.iter().map(|f| f.to_path_buf()).collect();
        send(tx, News::Current(current_of(&slots, &files, &dir())));
        tidy(&slots);
    }
}

/// Changes the wallpaper, as clicked. `folder`: the chosen one of this PC.
pub fn choose(tx: EventSender, pick: Pick, folder: String, size: (u32, u32)) {
    net::spawn("wallpaper", move || {
        let _one = JOB.lock().unwrap_or_else(|e| e.into_inner());
        let mut file = None;
        let done = match &pick {
            Pick::Yours => put_back(),
            Pick::Picture(id) => Net::new().map_err(|_| OFFLINE.to_string()).and_then(|net| put_up(&net, id, size).map(|_| ())),
            Pick::File(f) => {
                file = Some(f.as_path());
                put_up_file(f, &folder).map(|_| ())
            }
        };
        if done.is_ok() {
            after_change(&tx, file);
        }
        send(&tx, News::Changed(done));
    });
}

/// Puts the section's picture of the day up if it hasn't been yet.
pub fn daily(tx: EventSender, section: Section, folder: String, size: (u32, u32)) {
    net::spawn("wallpaper", move || {
        let _one = JOB.lock().unwrap_or_else(|e| e.into_inner());
        // Whether there was one to put up, and which file of this PC.
        let done = match section {
            Section::Folder => put_up_todays_file(&folder).map(|f| (f.is_some(), f)),
            _ => put_up_todays(section, size).map(|new| (new, None)),
        };
        let done = done.inspect_err(|e| log::debug(e));
        if let Ok((true, file)) = &done {
            after_change(&tx, file.as_deref());
        }
        send(&tx, News::Daily(done.map(|_| ())));
    });
}

/// What `Kept::daily` says of a picture of this PC: once a day, whichever it
/// was, for another one may be there by the evening.
fn file_of_day(day: i64) -> String {
    format!("day-{day}")
}

/// The one put up, if today's wasn't yet.
fn put_up_todays_file(folder: &str) -> Result<Option<PathBuf>, String> {
    let (day, kept) = (Day::today().number(), read_kept()?);
    if kept.daily == file_of_day(day) {
        return Ok(None);
    }
    let files = local::Places::now(folder, &[], &dir()).for_days();
    let file = local::of_day(day, files.len()).map(|i| files[i].clone()).ok_or(NO_FILES)?;
    let kept = put_up_file(&file, folder)?;
    write_json("kept.json", &Kept { daily: file_of_day(day), ..kept }).map_err(|e| e.to_string())?;
    Ok(Some(file))
}

fn put_up_todays(section: Section, size: (u32, u32)) -> Result<bool, String> {
    let net = Net::new().map_err(|_| OFFLINE)?;
    let listed = todays(&net, section, size)?;
    let first = listed.pictures.first().ok_or(OFFLINE)?;
    if read_kept()?.daily == first.id {
        return Ok(false);
    }
    let kept = put_up(&net, &first.id, size)?;
    write_json("kept.json", &Kept { daily: first.id.clone(), ..kept }).map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FOLDER: &str = r"E:\App\data\wallpapers";

    fn slot(path: &str) -> Slot {
        Slot { screen: "A".into(), path: path.into() }
    }

    #[test]
    fn a_picture_that_changed_gets_another_card() {
        let at = |s| Some(std::time::UNIX_EPOCH + Duration::from_secs(s));
        let card = card_name(Path::new(r"D:\Trip\a.jpg"), 5, at(1));
        assert_eq!(card, card_name(Path::new(r"d:\trip\A.JPG"), 5, at(1)));
        for other in [card_name(Path::new(r"D:\Trip\b.jpg"), 5, at(1)), card_name(Path::new(r"D:\Trip\a.jpg"), 6, at(1)), card_name(Path::new(r"D:\Trip\a.jpg"), 5, at(2))] {
            assert_ne!(card, other);
        }
        assert!(card.starts_with("here-") && sources::id_of_file(&format!("{card}.jpg")).is_none(), "it is none of the services' pictures");
    }

    #[test]
    fn our_pictures_on_the_desktop_are_recognised() {
        let folder = Path::new(FOLDER);
        let ours_path = r"e:\app\DATA\wallpapers\OHR.OldTown_EN-US123_1920x1080.jpg";
        assert_eq!(current(&[slot(ours_path)], folder), Pick::Picture("OHR.OldTown_EN-US123".into()));
        // The same file elsewhere, another of the folder's files, no picture.
        for other in [r"D:\OHR.OldTown_EN-US123_1920x1080.jpg", r"E:\App\data\wallpapers\yours-1-0.jpg", ""] {
            assert_eq!(current(&[slot(other)], folder), Pick::Yours, "{other}");
        }
        assert_eq!(current(&[], folder), Pick::Yours);
    }

    #[test]
    fn a_picture_of_this_pc_on_the_desktop_is_marked_where_it_is_listed() {
        let folder = Path::new(FOLDER);
        let files = [PathBuf::from(r"D:\Trip\a.jpg"), PathBuf::from(r"D:\Trip\b.jpg")];
        assert_eq!(current_of(&[slot(r"d:\trip\B.jpg")], &files, folder), Pick::File(files[1].clone()));
        // In another section it is simply the user's own.
        assert_eq!(current_of(&[slot(r"D:\Trip\b.jpg")], &[], folder), Pick::Yours);
        assert_eq!(current_of(&[slot(r"E:\App\data\wallpapers\ps-7_1920x1080.jpg")], &files, folder), Pick::Picture("ps-7".into()));
        // Pictures of this PC are never ours to delete.
        assert!(!can_go("a.jpg", &[slot(r"D:\Trip\b.jpg")], &[], Path::new(r"D:\Trip")));
        assert!(file_of_day(7) != file_of_day(8) && !can_go(&file_of_day(7), &[slot(r"D:\x.jpg")], &[], folder));
    }

    #[test]
    fn copies_keep_a_picture_extension() {
        assert_eq!(copy_ext(Path::new(r"C:\a\Holiday.PNG")), "png");
        assert_eq!(copy_ext(Path::new(r"C:\a\TranscodedWallpaper")), "jpg");
        assert_eq!(copy_ext(Path::new(r"C:\a\odd.jp g")), "jpg");
    }

    #[test]
    fn kept_state_reads_back_and_an_old_file_still_reads() {
        let k = Kept { yours: vec![("A".into(), "yours-1-0.jpg".into())], daily: "OHR.X_1".into() };
        assert_eq!(serde_json::from_str::<Kept>(&serde_json::to_string(&k).unwrap()).unwrap(), k);
        assert_eq!(serde_json::from_str::<Kept>("{}").unwrap(), Kept::default());
    }

    #[test]
    fn pictures_on_the_desktop_and_the_users_own_are_never_deleted() {
        let folder = Path::new(FOLDER);
        let shown = [slot(r"E:\App\data\wallpapers\wh-ly9qzq-jpg_1920x1080.jpg")];
        assert!(!can_go("wh-ly9qzq-jpg_1920x1080.jpg", &shown, &[], folder));
        assert!(can_go("OHR.Old_EN-US1_1920x1080.jpg", &shown, &[], folder));
        // Another virtual desktop still shows it.
        let elsewhere = [r"e:\app\data\wallpapers\OHR.Old_EN-US1_1920x1080.jpg".to_string()];
        assert!(!can_go("OHR.Old_EN-US1_1920x1080.jpg", &shown, &elsewhere, folder));
        for name in ["yours-1-0.jpg", "yours-1-0.png", "kept.json", "list-calm.json", "holiday.jpg"] {
            assert!(!can_go(name, &shown, &[], folder), "{name}");
        }
    }

    #[test]
    fn nothing_is_deleted_while_windows_does_not_say_what_it_shows() {
        // What happened: "no picture" was taken for "this one isn't needed".
        // Without its screen, a picture is one of maybe several (#374).
        let one_of_some = Slot { screen: String::new(), path: r"D:\a.jpg".into() };
        for slots in [vec![], vec![slot("")], vec![slot(r"D:\a.jpg"), slot("")], vec![one_of_some]] {
            assert!(!can_go("wh-ly9qzq-jpg_1920x1080.jpg", &slots, &[], Path::new(FOLDER)));
        }
    }

    #[test]
    fn an_empty_desktop_never_replaces_the_picture_kept() {
        let folder = Path::new(FOLDER);
        let kept = Kept { yours: vec![("A".into(), "yours-1-0.jpg".into())], daily: String::new() };
        assert!(!is_new_own(&slot(""), &kept, folder));
        // A plain-colour desktop is remembered when nothing was kept yet.
        assert!(is_new_own(&slot(""), &Kept::default(), folder));
        // The user put up another of their own since: that one is kept now.
        assert!(is_new_own(&slot(r"D:\new.jpg"), &kept, folder));
        for already in [r"E:\App\data\wallpapers\yours-1-0.jpg", r"E:\App\data\wallpapers\ps-7_1920x1080.jpg", r"D:\Old\data\wallpapers\ps-7_1920x1080.jpg"] {
            assert!(!is_new_own(&slot(already), &kept, folder), "{already}");
        }
    }

    #[test]
    fn each_screen_keeps_its_own_picture() {
        let folder = Path::new(FOLDER);
        let kept = Kept { yours: vec![("A".into(), "yours-1-0.jpg".into()), ("B".into(), "yours-1-1.jpg".into())], daily: "d".into() };
        // The other screen's copy stays when one gets a new picture.
        let next = with_own(&kept, "B", "yours-2-0.png".into());
        assert_eq!(next, Kept { yours: vec![("A".into(), "yours-1-0.jpg".into()), ("B".into(), "yours-2-0.png".into())], daily: "d".into() });
        // Going back: A its own, B gone, C (new) the first there is.
        let on = |screen: &str| Slot { screen: screen.into(), path: "x".into() };
        let back = own_slots(&next, &[on("A"), on("C")], folder);
        assert_eq!(back.iter().map(|s| s.screen.as_str()).collect::<Vec<_>>(), ["A", "C"]);
        assert!(back.iter().all(|s| s.path.ends_with("yours-1-0.jpg")));
    }

    #[test]
    fn a_change_counts_only_once_windows_shows_it() {
        // As measured: the old path for a while, then the new one.
        let asked = std::cell::Cell::new(0);
        let slow = || {
            asked.set(asked.get() + 1);
            vec![slot(if asked.get() < 4 { r"D:\old.jpg" } else { r"D:\NEW.jpg" })]
        };
        let new = Path::new(r"D:\new.jpg");
        assert!(settled(|s| all_show(s, new), slow, Duration::from_secs(5)));
        assert_eq!(asked.get(), 4);
        assert!(!settled(|s| all_show(s, new), || vec![slot("")], Duration::from_millis(60)));
        assert!(!all_show(&[], new));
    }

    /// By hand: `cargo test every_section_gives_pictures -- --ignored --nocapture`.
    /// Asks the services only; the wallpaper stays as it is.
    #[test]
    #[ignore]
    fn every_section_gives_pictures() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let net = Net::new().unwrap();
        let (day, size) = (Day::today().number(), screen_size());
        for (s, name, _) in SECTIONS.into_iter().filter(|s| s.0 != Section::Folder) {
            let got = sources::fetch(&net, s, day, size).unwrap();
            let tomorrow = sources::fetch(&net, s, day + 1, size).unwrap();
            assert!(got.len() >= 8, "{name}: {}", got.len());
            let first = &got[0].id;
            fetched(&net, first, THUMB, true).unwrap_or_else(|e| panic!("{name} card: {e}"));
            let full = fetched(&net, first, size, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            let file = std::env::temp_dir().join("halong-section.jpg");
            save_cut(&full, size, &file).unwrap();
            let cut = std::fs::read(&file).unwrap();
            std::fs::remove_file(&file).unwrap();
            let (w, h, _) = decode_pixels(&cut, 10_000).unwrap();
            assert_eq!((w, h), size);
            println!("{name}: {} pictures, {} KB -> {} KB, new tomorrow: {}", got.len(), full.len() / 1024, cut.len() / 1024, tomorrow[0] != got[0]);
        }
    }
}
