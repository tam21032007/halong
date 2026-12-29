//! The clipboard panel: what was copied (text, links, pictures, files), to be
//! searched, pasted, kept, deleted and dragged out. One of them is always the
//! chosen one: it has a closer look beside the list, and the keys are for it, so
//! that the list needs no mouse. `view` draws it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_APPS, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_NEXT, VK_PRIOR, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use super::dragout::{self, DragPayload};
use super::imaging::{self, Look, Pixels};
use super::reader::{self, Clipped, Content, Reader};
use super::store::{ClipItem, ClipKind, ClipStore, Sort, MAX_IMAGE_DIR_BYTES, accept_text, classify_text, prune_images};
use super::watch::{self, Payload};
use crate::config::{ClipboardCfg, Rgba};
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::panels::{AtHome, Ctx, HomePart, Panel, PanelId};
use crate::popups::{GLYPH_CODE, PopupKind, spaced};
use crate::render::flight;
use crate::render::image::upload_pbgra;
use crate::search::running::launch_in_background;
use crate::taskbar::jumplist::on_this_pc;
use crate::taskbar::winwatch;
use crate::tools::panel::fitted;
use crate::tools::waiting;
use crate::ui::field::{self, Field};
use crate::ui::glide::Request;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::window::clip_menu;

const MAX_THUMBS: usize = 24;
/// In how many rows, the first ones, pictures stay for the next time Home opens: a
/// few more than it shows. At most 2 MB.
const HOME_THUMBS: usize = 8;
/// Of this many copied files it is asked whether they are still there.
const MOST_ASKED: usize = 200;
const SAVE_EVERY_MS: u64 = 1000;
/// How long the bin waits for the confirming second click.
const CLEAR_CONFIRM_MS: u64 = 3000;
/// How long the tab says what it couldn't do.
const SAID_MS: u64 = 3000;
const WHEEL_STEP: f32 = 84.0;

const GLYPH_TEXT: char = '\u{E8A5}';
const GLYPH_LINK: char = '\u{E71B}';
const GLYPH_IMAGE: char = '\u{EB9F}';
const GLYPH_FILES: char = '\u{E8B7}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_DELETE: char = '\u{E74D}';
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_RECORD: char = '\u{E768}';
const GLYPH_EMPTY: char = '\u{E77F}';
const GLYPH_LOCK: char = '\u{E72E}';
const GLYPH_COPY: char = '\u{E8C8}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_OPEN: char = '\u{E8A7}';
const GLYPH_FOLDER: char = '\u{E838}';

/// What the list's own keys do, below it.
const KEYS: [(&str, &str); 5] =
    [("Enter", k!("Paste")), ("Ctrl+Enter", k!("Only copy")), ("Ctrl+P", k!("Pin")), ("Del", k!("Delete")), ("Tab", k!("Next kind"))];
/// How large it is (DIP), without the row of tabs.
const WANTS: (f32, f32) = (800.0, 566.0);

mod view;

mod home;

#[derive(Clone, Debug, PartialEq)]
pub enum ClipAction {
    Tab(Sort),
    FocusSearch,
    /// Opened with a key: the list takes the keyboard, the newest is chosen.
    FromKey,
    /// Copy it, and paste it where the user was writing.
    Copy(u64),
    CopyOnly(u64),
    /// All that can be done with it, as a menu at the pointer.
    Menu(u64),
    OpenLink(u64),
    /// Opens the file, or the picture.
    Open(u64),
    Reveal(u64),
    /// Draw on it.
    Edit(u64),
    Pin(u64, bool),
    Delete(u64),
    ClearUnpinned,
    TogglePause,
    /// Keep no more copies from the app item `0` came from (#22).
    SkipApp(u64),
    DragStart(u64),
}

/// Short "how long ago" for a card footer.
pub fn relative_time(now_ms: i64, at_ms: i64) -> String {
    let s = (now_ms - at_ms).max(0) / 1000;
    match s {
        0..60 => tr("now").into(),
        60..3600 => trf("{}m", &[&(s / 60)]),
        3600..86_400 => trf("{}h", &[&(s / 3600)]),
        _ => trf("{}d", &[&(s / 86_400)]),
    }
}

/// Keeps the scroll offset between the beginning and the end.
pub fn clamp_scroll(offset: f32, content: f32, view: f32) -> f32 {
    offset.clamp(0.0, (content - view).max(0.0))
}

/// The scroll offset that shows an item at `y`, `h` high, and a little of its
/// neighbours.
fn revealed(offset: f32, (y, h): (f32, f32), view: f32) -> f32 {
    const MORE: f32 = 28.0;
    if h + 2.0 * MORE > view {
        return y - (view - h) / 2.0;
    }
    offset.min(y - MORE).max(y + h + MORE - view)
}

/// The item a key goes to from the one at `at`, with `cols` side by side: `None`
/// when it is no such key. `page`: how many are in view.
fn moved(at: usize, key: VIRTUAL_KEY, page: usize, count: usize, cols: usize) -> Option<usize> {
    let last = count.saturating_sub(1);
    let to = match key {
        VK_LEFT if cols > 1 => at.saturating_sub(1),
        VK_RIGHT if cols > 1 => at + 1,
        VK_UP => at.checked_sub(cols).unwrap_or(at.min(if cols > 1 { at } else { 0 })),
        // A last line that isn't full is gone to all the same.
        VK_DOWN if at / cols < last / cols => at + cols,
        VK_DOWN => at,
        VK_PRIOR => at.saturating_sub(page.max(1)),
        VK_NEXT => at + page.max(1),
        VK_HOME => 0,
        VK_END => last,
        _ => return None,
    };
    Some(to.min(last))
}

/// Whether a key is for the text in the search box, not for the list. `held`:
/// Shift or Ctrl is down with it; `empty`: there is no text; `grid`: those keys
/// go through pictures side by side.
fn for_text(key: VIRTUAL_KEY, held: bool, empty: bool, grid: bool) -> bool {
    !empty && (held || !grid) && matches!(key, VK_LEFT | VK_RIGHT | VK_HOME | VK_END)
}

/// The bin clears only on a second click made soon after the first.
pub fn clear_confirmed(armed_at: Option<u64>, now: u64) -> bool {
    armed_at.is_some_and(|t| now.saturating_sub(t) <= CLEAR_CONFIRM_MS)
}

/// Which of some copied files are handed on: not those that are gone, which would
/// only be a mistake in the other program. The disk is asked while the whole
/// island waits, so not for thousands, and never one on the network: it can take
/// many seconds to say that it isn't there.
fn still_there(files: &[String], exists: impl Fn(&str) -> bool) -> Vec<String> {
    let gone = |(i, f): (usize, &String)| i < MOST_ASKED && on_this_pc(f) && !exists(f);
    files.iter().enumerate().filter(|f| !gone(*f)).map(|(_, f)| f.clone()).collect()
}

/// Hands a file to the shell; one on the network elsewhere, as it may take long.
fn hand_over(file: &Path, to: fn(&str)) {
    let f = file.to_string_lossy().into_owned();
    if on_this_pc(&f) {
        to(&f);
    } else {
        launch_in_background(move || to(&f));
    }
}

/// The host of a link, for the card's headline.
pub fn link_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// The colour, when a text is `#rrggbb` and nothing else.
fn colour_of(text: &str) -> Option<Rgba> {
    let t = text.trim();
    (t.len() == 7).then(|| Rgba::parse(t)).flatten()
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

fn dir() -> PathBuf {
    let d = crate::config::data_dir().join("clipboard");
    let _ = std::fs::create_dir_all(d.join("images"));
    d
}

fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

pub struct ClipPanel {
    /// Where the list and its pictures are kept.
    dir: PathBuf,
    store: ClipStore,
    next_id: u64,
    sort: Sort,
    search: Field,
    paused: bool,
    scroll: f32,
    /// The items the list shows, in its order, and whether they have to be
    /// looked up anew.
    shown: Vec<u64>,
    stale: bool,
    /// The chosen one, which has the closer look.
    close: Option<u64>,
    /// It has to come into view with the next drawing; `softly`: gliding there,
    /// which the island is asked for with `request`.
    reveal: bool,
    softly: bool,
    request: Option<Request>,
    /// How many of them fit into the view, and which it showed last.
    page: usize,
    seen: std::ops::Range<usize>,
    thumbs: HashMap<u64, ID2D1Bitmap1>,
    /// The list is seen. Without that no picture is kept for it.
    open: bool,
    /// Its picture, as large as it is drawn there.
    large: Option<(u64, ID2D1Bitmap1)>,
    /// Pictures that are on their way, or that there are none of.
    asked: HashSet<(u64, bool)>,
    reader: Option<Reader>,
    /// What just couldn't be done, and since when.
    said: Option<(&'static str, u64)>,
    popups: Vec<PopupKind>,
    /// The last version of a screenshot that is being drawn on elsewhere.
    sketch: Option<u64>,
    dirty: bool,
    last_save: u64,
    /// How many are kept; `None` until the settings have said so.
    max_items: Option<usize>,
    /// When the bin was clicked once; a second click soon after clears.
    clear_armed: Option<u64>,
    /// Its list on Home, and whether that has ever been seen there.
    home: home::AtHomeList,
    at_home: bool,
}

impl ClipPanel {
    pub fn new() -> Self {
        ClipPanel::kept_in(dir())
    }

    /// Reads all there is: how many of them stay is in the settings, which come
    /// later (`keep_no_more`). Cut to the usual number here, a longer list lost
    /// its end at every start.
    fn kept_in(dir: PathBuf) -> Self {
        let store = ClipStore::load(&dir.join("history.json"), usize::MAX);
        let next_id = store.items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        ClipPanel {
            dir,
            store,
            next_id,
            sort: Sort::All,
            search: Field::default(),
            paused: false,
            scroll: 0.0,
            shown: Vec::new(),
            stale: true,
            close: None,
            reveal: false,
            softly: false,
            request: None,
            page: 1,
            seen: 0..0,
            thumbs: HashMap::new(),
            open: false,
            large: None,
            asked: HashSet::new(),
            reader: None,
            said: None,
            popups: Vec::new(),
            sketch: None,
            dirty: false,
            last_save: 0,
            max_items: None,
            clear_armed: None,
            home: Default::default(),
            at_home: false,
        }
    }

    /// The most the settings say; what is over it goes, with its pictures.
    fn keep_no_more(&mut self, max: usize) {
        if self.max_items == Some(max) {
            return;
        }
        self.max_items = Some(max);
        let before = self.store.items.len();
        let files = self.store.set_max(max);
        self.delete_files(files);
        self.stale = true;
        self.dirty |= self.store.items.len() != before;
    }

    fn save(&mut self, force: bool) {
        if !self.dirty || (!force && tick_ms().saturating_sub(self.last_save) < SAVE_EVERY_MS) {
            return;
        }
        if let Err(e) = self.store.save(&self.dir.join("history.json")) {
            log::debug(&format!("clipboard save failed: {e}"));
            return;
        }
        self.dirty = false;
        self.last_save = tick_ms();
    }

    /// The list is another one now.
    fn changed(&mut self) {
        self.stale = true;
        self.dirty = true;
        self.save(false);
    }

    fn picture_file(&self, name: &str) -> PathBuf {
        self.dir.join("images").join(name)
    }

    fn delete_files(&mut self, files: Vec<String>) {
        for f in files {
            let _ = std::fs::remove_file(self.picture_file(&f));
        }
    }

    /// Keeps the picture folder under its size cap.
    fn prune_image_dir(&mut self) {
        let sizes: Vec<(String, u64, bool, i64)> = self
            .store
            .items
            .iter()
            .filter_map(|i| {
                let f = i.image_file.clone()?;
                let len = std::fs::metadata(self.picture_file(&f)).map(|m| m.len()).unwrap_or(0);
                Some((f, len, i.pinned, i.at_ms))
            })
            .collect();
        for f in prune_images(&sizes, MAX_IMAGE_DIR_BYTES) {
            if let Some(i) = self.store.items.iter().find(|i| i.image_file.as_deref() == Some(f.as_str())) {
                let id = i.id;
                self.store.remove(id);
            }
            self.delete_files(vec![f]);
        }
    }

    fn get(&self, id: u64) -> Option<&ClipItem> {
        self.store.items.iter().find(|i| i.id == id)
    }

    /// Puts something new on top; its number in the list, which is an old one
    /// when it was there already.
    fn add(&mut self, item: ClipItem) -> Option<u64> {
        let item = ClipItem { id: self.next_id, at_ms: now_unix_ms(), ..item };
        self.next_id += 1;
        let dropped = self.store.add(item);
        self.delete_files(dropped);
        self.prune_image_dir();
        // Somebody who goes through the list with the keyboard stays where they are.
        if !self.search.has_keyboard() {
            self.scroll = 0.0;
            self.look_at(None);
        }
        self.changed();
        self.store.items.first().map(|i| i.id)
    }

    /// What was copied, as the reader has it.
    fn capture(&mut self, c: &Clipped, ctx: &Ctx) -> bool {
        let whose = ClipItem { private: c.private, app: c.app.clone(), shot: c.shot, ..ClipItem::default() };
        let (item, look) = match &c.content {
            Content::Files(files) => (ClipItem { kind: ClipKind::Files, files: files.clone(), ..whose }, None),
            Content::Text(t) if accept_text(t) => (ClipItem { kind: classify_text(t), text: Some(t.clone()), ..whose }, None),
            Content::Text(_) => return false,
            Content::Picture { file, look } => (ClipItem { kind: ClipKind::Image, image_file: Some(file.clone()), size: Some(look.size), hash: Some(look.hash), ..whose }, Some(look)),
        };
        // The Snipping Tool's window copies after every stroke. Only the last
        // version is worth keeping.
        let editing = c.shot && is_drawn_on();
        if let Some(old) = self.sketch.take().filter(|_| editing)
            && self.store.items.first().is_some_and(|i| i.id == old && !i.pinned && i.hash != item.hash)
        {
            self.remove(old);
        }
        let Some(id) = self.add(item) else { return false };
        let Some(look) = look else { return true };
        self.keep_picture(id, false, Some(&look.small), ctx);
        if editing {
            self.sketch = Some(id);
        } else if c.shot && !c.private {
            self.offer(id, look, ctx);
        }
        true
    }

    /// A screenshot another tool took waits on the island, as ours do.
    fn offer(&mut self, id: u64, look: &Look, ctx: &Ctx) {
        let Some(file) = self.get(id).and_then(|i| i.image_file.as_deref()).map(|f| self.picture_file(f)) else { return };
        if ctx.cfg.screenshots.wait && waiting::offer(ctx.dev, file.clone(), look, waiting::By::Clipboard, Some(id), tick_ms()) {
            self.popups.push(waiting::popup(&file, ctx.cfg.screenshots.wait_ms()));
        }
    }

    fn remove(&mut self, id: u64) {
        let f = self.store.remove(id);
        self.delete_files(f.into_iter().collect());
        self.thumbs.remove(&id);
        self.asked.retain(|a| a.0 != id);
        self.changed();
    }

    /// Asks the reader for the picture of an item, once.
    fn ask_picture(&mut self, id: u64, close: bool) {
        if self.asked.contains(&(id, close)) {
            return;
        }
        let Some(i) = self.get(id).filter(|i| !i.private) else { return };
        let path = match (&i.image_file, i.files.first()) {
            (Some(f), _) => self.picture_file(f),
            (None, Some(f)) => PathBuf::from(i.picture_among_files().unwrap_or(f)),
            _ => return,
        };
        if self.reader.as_mut().is_some_and(|r| r.picture(id, close, path)) {
            self.asked.insert((id, close));
        }
    }

    fn keep_picture(&mut self, id: u64, close: bool, pixels: Option<&Pixels>, ctx: &Ctx) {
        let Some(bmp) = pixels.filter(|_| self.open).and_then(|(w, h, px)| upload_pbgra(ctx.dev, *w, *h, px).ok()) else { return };
        if close {
            self.large = (self.close == Some(id)).then_some((id, bmp));
            return;
        }
        if self.thumbs.len() >= MAX_THUMBS {
            // Those that were drawn last stay.
            let near: Vec<u64> = self.in_view().map(|i| self.shown[i]).collect();
            self.thumbs.retain(|k, _| near.contains(k));
            let thumbs = &self.thumbs;
            self.asked.retain(|a| a.1 || thumbs.contains_key(&a.0));
        }
        self.thumbs.insert(id, bmp);
        self.asked.insert((id, false));
    }

    /// The places of those that are on view, and a few around them.
    fn in_view(&self) -> std::ops::Range<usize> {
        if self.home.open {
            let from = (self.home.scroll / home::ROW) as usize;
            return from.saturating_sub(6).min(self.shown.len())..(from + 8).min(self.shown.len());
        }

        self.seen.start.saturating_sub(2).min(self.shown.len())..(self.seen.end + 2).min(self.shown.len())
    }

    /// Looks up what the list shows, and stays with what was chosen: gone, its
    /// neighbour is next. One always is, as long as there are any.
    fn list(&mut self) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let at = self.close.and_then(|c| self.shown.iter().position(|i| *i == c));
        self.shown = self.store.search(&self.search.text, self.sort).iter().map(|i| i.id).collect();
        if self.close.is_none_or(|c| !self.shown.contains(&c)) {
            let next = at.and_then(|at| self.shown.get(at).or(self.shown.last())).copied();
            let to = next.or_else(|| self.first());
            self.look_at(to);
            // Nobody has gone there with a key: what is seen stays where it is.
            self.reveal = at.is_some();
        }
    }

    /// Looks closely at this one.
    fn look_at(&mut self, id: Option<u64>) {
        if self.close != id {
            self.large = None;
            self.asked.retain(|a| !a.1);
        }
        (self.close, self.reveal) = (id, id.is_some());
    }

    /// The first one of the list: the newest that isn't kept for good, unless
    /// something is searched for.
    fn first(&self) -> Option<u64> {
        let newest = self.shown.iter().copied().find(|id| !self.get(*id).is_some_and(|i| i.pinned));
        let first = self.shown.first().copied();
        if self.search.text.trim().is_empty() { newest.or(first) } else { first }
    }

    /// Chooses that one, and the list begins at its beginning.
    fn choose_first(&mut self) {
        self.close = None;
        self.shown.clear();
        self.stale = true;
        self.list();
        self.scroll = 0.0;
        self.reveal = self.close.is_some();
    }

    fn say(&mut self, what: &'static str) {
        self.said = Some((what, tick_ms()));
    }

    /// Puts an item back on the clipboard; true when it worked.
    fn copy_back(&mut self, id: u64, hwnd: HWND) -> bool {
        let Some(item) = self.get(id).cloned() else { return false };
        let res = match item.kind {
            // A login code is for no other program's history either.
            ClipKind::Text | ClipKind::Link => watch::write(hwnd, Payload::Text(item.text.as_deref().unwrap_or("")), item.private || item.code_from.is_some()),
            ClipKind::Files => {
                let there = still_there(&item.files, |f| Path::new(f).exists());
                if there.is_empty() {
                    self.say(tr("The file was moved or deleted"));
                    return false;
                }
                watch::write(hwnd, Payload::Files(&there), item.private)
            }
            ClipKind::Image => {
                let Some(png) = item.image_file.as_deref().and_then(|f| std::fs::read(self.picture_file(f)).ok()) else {
                    self.say(tr("It is no longer there"));
                    return false;
                };
                imaging::png_to_dib(&png).and_then(|dib| watch::write(hwnd, Payload::Image { png: &png, dib: &dib }, item.private))
            }
        };
        if let Err(e) = res {
            log::debug(&format!("copy back failed: {e}"));
            self.say(tr("Another app is using the clipboard"));
            return false;
        }
        // Bump to the top.
        if let Some(pos) = self.store.items.iter().position(|i| i.id == id) {
            let mut it = self.store.items.remove(pos);
            it.at_ms = now_unix_ms();
            self.store.items.insert(0, it);
            self.changed();
        }
        true
    }

    /// Copies it, and pastes it into the window the user came from.
    fn paste(&mut self, id: u64, ctx: &Ctx) {
        // Chosen with the keyboard: the island goes, and that window comes back.
        let before = field::before(ctx.hwnd);
        let typing = before.is_some();
        if !self.copy_back(id, ctx.hwnd) {
            return;
        }
        // In the box or not (it was opened with another key, say): the window
        // from before the island had the keyboard at all.
        self.search.release();
        let to = before.map_or_else(watch::foreground, |h| HWND(h as *mut _));
        if typing {
            ctx.tx.send(AppEvent::CloseIsland);
        }
        let class = watch::class_of(to);
        let wanted = watch::should_paste(ctx.cfg.clipboard.paste_on_click, class.as_deref(), to == ctx.hwnd);
        // Windows gives an administrator's program no keys of ours.
        let to = if wanted && !winwatch::is_administrators(to.0 as isize) { to.0 as isize } else { 0 };
        // Nowhere to paste: with the keyboard somebody waits for a word about it.
        if to != 0 || typing || watch::foreground() == ctx.hwnd {
            ctx.tx.send(AppEvent::PasteInto { to });
        }
    }

    fn copy_only(&mut self, id: u64, ctx: &Ctx) {
        let typing = field::before(ctx.hwnd).is_some();
        if self.copy_back(id, ctx.hwnd) && typing {
            self.search.release();
            ctx.tx.send(AppEvent::CloseIsland);
            ctx.tx.send(AppEvent::PasteInto { to: 0 });
        }
    }

    /// The file behind an item: its picture, or the first copied one.
    fn file_of(&self, id: u64) -> Option<PathBuf> {
        let i = self.get(id)?;
        i.image_file.as_deref().map(|f| self.picture_file(f)).or_else(|| i.files.first().map(PathBuf::from))
    }

    /// The same, when it is still there, as far as that is known at once.
    fn there(&mut self, id: u64) -> Option<PathBuf> {
        let f = self.file_of(id).filter(|f| !on_this_pc(&f.to_string_lossy()) || f.exists());
        if f.is_none() {
            self.say(tr("The file was moved or deleted"));
        }
        f
    }

    fn drag_out(&mut self, id: u64, ctx: &Ctx) {
        let Some(item) = self.get(id).cloned() else { return };
        let picture = item.image_file.as_deref().map(|f| self.picture_file(f));
        // On its way out it can be seen: its picture, or a scrap with its name on it.
        let (theme, scale) = (ctx.cfg.active_theme(), crate::monitors::cursor_monitor().map_or(1.0, |m| m.scale));
        let own = self.large.as_ref().filter(|(l, _)| *l == id).map(|(_, b)| b).or_else(|| self.thumbs.get(&id)).filter(|_| view::shows_itself(&item));
        let held = match own {
            Some(b) => flight::carry_picture(ctx.dev, theme, b, scale),
            None => flight::carry_name(ctx.dev, theme, view::sign(&item), &view::title(&item), scale),
        };
        let picture: Vec<String> = picture.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        let load = match item.kind {
            ClipKind::Text | ClipKind::Link => DragPayload::Text(item.text.as_deref().unwrap_or("")),
            ClipKind::Files => DragPayload::Files(&item.files),
            ClipKind::Image => DragPayload::Files(&picture),
        };
        if let Err(e) = dragout::drag(load, DROPEFFECT_COPY, held) {
            log::debug(&format!("drag out failed: {e}"));
        }
    }

    /// Shows the menu of an item; `by_key`: over the list, not at the pointer.
    fn menu(&mut self, id: u64, by_key: bool, ctx: &mut Ctx) {
        let Some(item) = self.get(id).cloned() else { return };
        let mut r = RECT::default();
        let known = by_key && unsafe { GetWindowRect(ctx.hwnd, &mut r) }.is_ok();
        let at = known.then_some(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        // What is chosen comes back as an action (`app::picked`).
        clip_menu::show(ctx.hwnd, &item, ctx.cfg.active_theme(), ctx.tx, at);
    }

    fn skip_app(&mut self, id: u64, ctx: &Ctx) {
        let Some(app) = self.get(id).and_then(|i| i.app.clone()) else { return };
        let mut skip = ctx.cfg.clipboard.skip_apps.clone();
        if !skip.contains(&app) {
            skip.push(app.clone());
        }
        if let Err(e) = crate::settings::edit::save_key("clipboard", "skip_apps", &crate::settings::edit::toml_array(&skip)) {
            log::debug(&format!("clipboard: {e}"));
        }
        // Its copies that aren't pinned go too.
        let gone: Vec<u64> = self.store.items.iter().filter(|i| !i.pinned && i.app.as_deref() == Some(&app)).map(|i| i.id).collect();
        for id in gone {
            self.remove(id);
        }
    }

    fn act(&mut self, a: &ClipAction, ctx: &mut Ctx) {
        // Done with the island: what was opened comes to the front.
        let leave = |ctx: &Ctx| ctx.tx.send(AppEvent::CloseIsland);
        match a {
            ClipAction::Tab(k) => {
                self.sort = *k;
                self.choose_first();
            }
            ClipAction::FocusSearch => {
                self.search.focus(ctx.hwnd);
            }
            ClipAction::FromKey => {
                self.sort = Sort::All;
                self.search.text.clear();
                self.search.focus(ctx.hwnd);
                self.choose_first();
            }
            ClipAction::Copy(id) => self.paste(*id, ctx),
            ClipAction::CopyOnly(id) => self.copy_only(*id, ctx),
            ClipAction::Menu(id) => {
                // The closer look says what the menu is about.
                self.look_at(Some(*id));
                self.softly = true;
                self.menu(*id, false, ctx);
            }
            ClipAction::OpenLink(id) => {
                // Only what was told to be a link: never a file or a command.
                if let Some(url) = self.get(*id).filter(|i| i.kind == ClipKind::Link && !i.private).and_then(|i| i.text.as_deref()) {
                    crate::controls::system::open(url.trim());
                    leave(ctx);
                }
            }
            ClipAction::Open(id) => {
                if let Some(f) = self.there(*id) {
                    hand_over(&f, crate::controls::system::open);
                    leave(ctx);
                }
            }
            ClipAction::Reveal(id) => {
                if let Some(f) = self.there(*id) {
                    hand_over(&f, crate::search::shell::show_in_folder);
                    leave(ctx);
                }
            }
            ClipAction::Edit(id) => {
                // It is read elsewhere, and that says so when it is gone.
                let among = self.get(*id).and_then(|i| i.picture_among_files().map(PathBuf::from));
                if let Some(f) = among.or_else(|| self.there(*id)) {
                    crate::tools::board::open(f, ctx.tx.clone());
                    leave(ctx);
                }
            }
            ClipAction::SkipApp(id) => self.skip_app(*id, ctx),
            ClipAction::Pin(id, on) => {
                self.store.pin(*id, *on);
                self.changed();
            }
            ClipAction::Delete(id) => self.remove(*id),
            ClipAction::ClearUnpinned => {
                if !clear_confirmed(self.clear_armed, tick_ms()) {
                    self.clear_armed = Some(tick_ms());
                    return;
                }
                self.clear_armed = None;
                let files = self.store.clear_unpinned();
                self.delete_files(files);
                self.thumbs.clear();
                self.asked.clear();
                self.changed();
                self.save(true);
            }
            ClipAction::TogglePause => self.paused = !self.paused,
            ClipAction::DragStart(id) => self.drag_out(*id, ctx),
        }
    }
}

/// Whether a picture that was just copied comes from a tool's window in which
/// screenshots are drawn on: it is in front, and it is a window like others,
/// not the tool's shade over the screen.
fn is_drawn_on() -> bool {
    let Some(front) = winwatch::foreground() else { return false };
    winwatch::program_of(front).is_some_and(|p| waiting::is_shot(&p, None)) && winwatch::task(HWND(front as *mut _)).is_some()
}

impl Panel for ClipPanel {
    fn id(&self) -> PanelId {
        PanelId::Clipboard
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.keep_no_more(ctx.cfg.clipboard.max_items);
        self.wake_reader(ctx);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.search.release();
        // The next time all of it is there again.
        self.search.text.clear();
        self.stale = true;
        self.sort = Sort::All;
        self.scroll = 0.0;
        self.look_at(None);
        self.clear_armed = None;
        self.said = None;
        self.request = None;
        // What is only for looking at goes; it is made again the next time, but for
        // the pictures Home begins with.
        self.open = false;
        let stay = if self.at_home { stays_for_home(&self.store) } else { Vec::new() };
        self.thumbs.retain(|id, _| stay.contains(id));
        self.asked = self.thumbs.keys().map(|id| (*id, false)).collect();
        self.store.forget_words();
        if let Some(r) = &mut self.reader {
            r.no_pictures();
        }
        self.save(true);
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.list();
        self.draw_all(p, area, hits);
    }

    fn wants(&self) -> Option<(f32, f32)> {
        Some(WANTS)
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Clip(a) = a else { return false };
        self.act(a, ctx);
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let cfg: &ClipboardCfg = &ctx.cfg.clipboard;
        match e {
            AppEvent::Clipped(news) => match news.as_ref() {
                reader::News::Copied(c) => {
                    // Switched off or paused while it was read: it wasn't meant.
                    if cfg.enabled && !self.paused {
                        return self.capture(c, ctx);
                    }
                    if let Content::Picture { file, .. } = &c.content {
                        self.delete_files(vec![file.clone()]);
                    }
                    false
                }
                reader::News::Picture { id, close, pixels } => {
                    self.keep_picture(*id, *close, pixels.as_ref(), ctx);
                    pixels.is_some()
                }
            },
            AppEvent::ClipboardChanged if cfg.enabled => {
                self.keep_no_more(cfg.max_items);
                if self.paused {
                    self.save(false);
                    return false;
                }
                self.wake_reader(ctx);
                if let Some(r) = &self.reader {
                    let images = self.dir.join("images");
                    r.copy(reader::Rules { keep_private: cfg.capture_private, skip: cfg.skip_apps.clone(), shots: ctx.cfg.screenshots.wait, images });
                }
                self.save(false);
                false
            }
            AppEvent::ClipAdd { text, code_from } if cfg.enabled && accept_text(text) => {
                // A code comes by itself, as a copy does.
                if code_from.is_some() && self.paused {
                    return false;
                }
                self.keep_no_more(cfg.max_items);
                self.add(ClipItem { kind: classify_text(text), text: Some(text.clone()), code_from: code_from.clone(), ..ClipItem::default() });
                true
            }
            _ => false,
        }
    }

    fn field(&mut self) -> Option<&mut Field> {
        Some(&mut self.search)
    }

    fn holds_open(&self) -> bool {
        self.search.has_keyboard()
    }

    fn own_keys(&self) -> bool {
        self.search.active()
    }

    fn on_key(&mut self, key: VIRTUAL_KEY, ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        self.list();
        // They go through the text that is searched for, among pictures with Shift or
        // Ctrl.
        let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) } < 0;
        if for_text(key, held(VK_SHIFT) || held(VK_CONTROL), self.search.text.is_empty(), self.sort == Sort::Pictures) {
            return self.search.on_key(key);
        }
        // Mirrored, the next picture is to the left.
        let key = match key {
            VK_LEFT if crate::i18n::rtl() => VK_RIGHT,
            VK_RIGHT if crate::i18n::rtl() => VK_LEFT,
            other => other,
        };
        if key == VK_TAB {
            let i = Sort::ALL.iter().position(|s| *s == self.sort).unwrap_or(0);
            let n = Sort::ALL.len();
            self.act(&ClipAction::Tab(Sort::ALL[(i + if held(VK_SHIFT) { n - 1 } else { 1 }) % n]), ctx);
            return true;
        }
        let at = self.close.and_then(|c| self.shown.iter().position(|i| *i == c));
        let Some((at, id)) = at.map(|a| (a, self.shown[a])) else { return false };
        match key {
            // It belongs to the text as long as it can do something there.
            VK_DELETE if self.search.at_end() => self.act(&ClipAction::Delete(id), ctx),
            VK_APPS => self.menu(id, true, ctx),
            _ => {
                let cols = self.shape(0.0).cols;
                let Some(to) = moved(at, key, self.page, self.shown.len(), cols) else { return false };
                self.look_at(Some(self.shown[to]));
                self.softly = true;
            }
        }
        true
    }

    fn on_char(&mut self, c: char, ctx: &mut Ctx) -> bool {
        if !self.search.active() {
            return false;
        }
        self.list();
        let chosen = self.close.filter(|c| self.shown.contains(c));
        let act = match (c, chosen) {
            ('\r', Some(id)) => Some(ClipAction::Copy(id)),
            ('\n', Some(id)) => Some(ClipAction::CopyOnly(id)),
            // It belongs to the text as long as something is chosen there.
            ('\u{3}', Some(id)) if !self.search.clicked().selected => Some(ClipAction::CopyOnly(id)),
            ('\u{10}', Some(id)) => self.get(id).map(|i| ClipAction::Pin(id, !i.pinned)),
            _ => None,
        };
        if let Some(a) = act {
            self.act(&a, ctx);
            return true;
        }
        if c == '\u{1b}' && self.search.text.is_empty() {
            ctx.tx.send(AppEvent::CloseIsland);
            return true;
        }
        let before = self.search.text.clone();
        self.search.on_char(c, ctx.hwnd);
        if self.search.text != before {
            self.choose_first();
        }
        true
    }

    fn tick_ms(&self) -> Option<u32> {
        // Until what it says has been read.
        self.said.map(|_| 500)
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        self.draw_home_list(p, area, hits);
    }

    fn on_home(&mut self, how: AtHome, ctx: &mut Ctx) {
        self.home = Default::default();
        self.home.open = how == AtHome::Seen;
        self.at_home |= self.home.open;
        if self.home.open { self.on_open(ctx) } else if how == AtHome::Gone { self.on_close(ctx) }
    }

    fn pointed(&mut self, at: Option<(f32, f32)>) -> bool {
        self.home.pointed.go(at)
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        if self.home.open {
            self.home.scroll = v;
            return;
        }
        self.scroll = v;
    }

    fn glide_request(&mut self) -> Option<Request> {
        self.request.take()
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if self.home.open {
            self.home.scroll -= delta as f32 / 120.0 * home::ROW;
            return true;
        }
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }
}

/// The copied pictures among the first rows. Each is a file of its own, read and
/// made small whole: that would be done again at every opening of Home. What was
/// copied as a file is looked at anew, as it may have changed.
fn stays_for_home(store: &ClipStore) -> Vec<u64> {
    store.search("", Sort::All).into_iter().take(HOME_THUMBS).filter(|i| i.image_file.is_some()).map(|i| i.id).collect()
}

impl ClipPanel {
    /// Started with the first copy or the first look at the list.
    fn wake_reader(&mut self, ctx: &Ctx) {
        if self.reader.is_none() {
            self.reader = Reader::start(ctx.tx.clone());
        }
    }
}

impl Drop for ClipPanel {
    fn drop(&mut self) {
        self.save(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_times_read_naturally() {
        let now = 10_000_000;
        assert_eq!(relative_time(now, now - 5_000), "now");
        assert_eq!(relative_time(now, now - 3 * 60_000), "3m");
        assert_eq!(relative_time(now, now - 5 * 3_600_000), "5h");
        assert_eq!(relative_time(now + 3 * 86_400_000, now), "3d");
        assert_eq!(relative_time(now, now + 1_000), "now", "clock skew");
    }

    #[test]
    fn scroll_stays_within_the_strip() {
        assert_eq!(clamp_scroll(-50.0, 540.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(1000.0, 540.0, 300.0), 240.0);
        assert_eq!(clamp_scroll(100.0, 540.0, 300.0), 100.0);
        assert_eq!(clamp_scroll(100.0, 210.0, 300.0), 0.0, "fits: no scroll");
    }

    #[test]
    fn the_chosen_one_comes_into_view_and_no_further() {
        // Already there: nothing moves.
        assert_eq!(revealed(100.0, (150.0, 56.0), 440.0), 100.0);
        // Above and below what is seen, with a little of its neighbours.
        assert_eq!(revealed(400.0, (150.0, 56.0), 440.0), 122.0);
        assert_eq!(revealed(0.0, (600.0, 56.0), 440.0), 244.0);
        // Nearly as high as the view: in its middle.
        assert_eq!(revealed(0.0, (600.0, 138.0), 160.0), 589.0);
    }

    #[test]
    fn keys_go_through_the_list_and_stop_at_its_ends() {
        let go = |at, key| moved(at, key, 3, 10, 1);
        assert_eq!((go(0, VK_UP), go(0, VK_DOWN), go(9, VK_DOWN), go(4, VK_UP)), (Some(0), Some(1), Some(9), Some(3)));
        assert_eq!((go(4, VK_PRIOR), go(8, VK_NEXT), go(5, VK_HOME), go(5, VK_END)), (Some(1), Some(9), Some(0), Some(9)));
        assert_eq!((go(4, VK_LEFT), go(4, VK_DELETE), moved(0, VK_DOWN, 3, 0, 1)), (None, None, Some(0)));
        // Pictures, four in a row.
        let grid = |at, key| moved(at, key, 8, 10, 4);
        assert_eq!((grid(5, VK_UP), grid(1, VK_DOWN), grid(1, VK_RIGHT), grid(2, VK_UP)), (Some(1), Some(5), Some(2), Some(2)));
        assert_eq!((grid(7, VK_DOWN), grid(9, VK_DOWN)), (Some(9), Some(9)), "the last row is short");
        // The text that is searched for is gone through as in every box.
        assert!(for_text(VK_LEFT, false, false, false) && for_text(VK_END, true, false, true));
        assert!(!for_text(VK_LEFT, false, false, true) && !for_text(VK_HOME, true, true, false) && !for_text(VK_DOWN, true, false, false));
    }

    #[test]
    fn only_drives_of_this_pc_are_asked_whether_files_are_there() {
        let files: Vec<String> = [r"C:\a.txt", r"C:\gone.txt", r"\\server\share\b.txt"].map(String::from).to_vec();
        let asked = std::cell::RefCell::new(Vec::new());
        let there = still_there(&files, |f| {
            asked.borrow_mut().push(f.to_string());
            f != r"C:\gone.txt"
        });
        assert_eq!(there, [r"C:\a.txt", r"\\server\share\b.txt"]);
        assert_eq!(asked.into_inner(), files[..2], "a server that is gone would hold everything up");
        let many = vec![r"C:\x".to_string(); MOST_ASKED + 50];
        assert_eq!(still_there(&many, |_| false).len(), 50, "not asked for each of thousands");
    }

    /// What it is as large as it wants to be, less what the island keeps around it.
    const AREA: (u32, u32) = (768, 544);

    #[test]
    fn one_chosen_with_a_key_is_gone_to_and_one_that_opens_is_there() {
        let mut c = with((1..=20).rev().map(|i| text(i, &format!("text {i}"), false)).collect());
        c.search = Field::typed("");
        c.choose_first();
        let draw = |c: &mut ClipPanel| {
            crate::access::names::check::read("clipboard", AREA, |p, area, hits| c.draw(p, area, hits));
        };
        draw(&mut c);
        assert_eq!((c.scroll, c.glide_request(), c.page), (0.0, Some(Request::Stop), 8));
        c.look_at(Some(c.shown[9]));
        c.softly = true;
        draw(&mut c);
        assert_eq!(c.scroll, 0.0, "the island takes it there");
        let to = 10.0 * view::ROW + 28.0 - 456.0;
        assert_eq!(c.glide_request(), Some(Request::To(to)));
        // Without a key it is there at once.
        c.look_at(Some(c.shown[12]));
        draw(&mut c);
        assert!(c.scroll > to && c.glide_request() == Some(Request::Stop));
        // Only what is on view is asked for its picture.
        assert!(c.seen.start > 0 && c.seen.contains(&12) && c.seen.len() < 12);
        c.dirty = false;
    }

    #[test]
    fn nothing_of_a_private_item_is_shown() {
        use crate::access::names::check::read;
        for (kind, files) in [(ClipKind::Image, vec![]), (ClipKind::Files, vec!["D:\\Papers\\Will.png".to_string()]), (ClipKind::Text, vec![])] {
            let image_file = (kind == ClipKind::Image).then(|| "x.png".to_string());
            let mut c = with(vec![ClipItem { id: 1, kind, files, image_file, text: Some("hunter2".into()), private: true, ..ClipItem::default() }]);
            c.look_at(Some(1));
            let all = read("clipboard", AREA, |p, area, hits| c.draw(p, area, hits));
            assert!(all.iter().any(|(n, _)| n.contains("Hidden")), "{kind:?}: {all:?}");
            assert!(!all.iter().any(|(n, _)| n.contains("Will") || n.contains("Papers") || n.contains("hunter2")), "{kind:?}: {all:?}");
            assert!(c.asked.is_empty(), "nor is its picture read");
            c.dirty = false;
        }
    }

    #[test]
    fn a_colour_is_the_whole_text_or_none() {
        assert_eq!(colour_of(" #7aa2f7\n"), Some(Rgba(0x7A, 0xA2, 0xF7, 0xFF)));
        assert!(["#7aa2f", "#general", "color: #7aa2f7", "#7aa2f7ff", "7aa2f7", "#7aé2f"].iter().all(|t| colour_of(t).is_none()));
    }

    fn with(items: Vec<ClipItem>) -> ClipPanel {
        let mut c = ClipPanel::kept_in(std::env::temp_dir().join("np-clip-none"));
        c.store = ClipStore::new(50);
        c.store.items = items;
        c
    }

    fn text(id: u64, s: &str, pinned: bool) -> ClipItem {
        ClipItem { id, kind: classify_text(s), text: Some(s.into()), pinned, at_ms: id as i64, ..ClipItem::default() }
    }

    #[test]
    fn the_newest_that_isnt_kept_for_good_is_chosen_first() {
        let mut c = with(vec![text(4, "new", false), text(3, "kept", true), text(2, "old", false)]);
        c.choose_first();
        assert_eq!((c.shown.as_slice(), c.close), (&[3, 4, 2][..], Some(4)));
        c.search.text = "k".into();
        c.choose_first();
        assert_eq!(c.close, Some(3), "searched for: the first that fits");
        c.search.text = "nothing like it".into();
        c.choose_first();
        assert_eq!(c.close, None);
        c.dirty = false;
    }

    #[test]
    fn after_one_was_deleted_its_neighbour_is_chosen() {
        let mut c = with(vec![text(3, "a", false), text(2, "b", false), text(1, "c", false)]);
        c.search = Field::typed("");
        c.choose_first();
        c.look_at(Some(2));
        c.store.remove(2);
        c.stale = true;
        c.list();
        assert_eq!((c.shown.as_slice(), c.close), (&[3, 1][..], Some(1)));
        c.store.remove(1);
        c.stale = true;
        c.list();
        assert_eq!(c.close, Some(3));
        c.store.remove(3);
        c.stale = true;
        c.list();
        assert_eq!(c.close, None);
    }

    #[test]
    fn clear_needs_a_second_click_soon_after_the_first() {
        assert!(!clear_confirmed(None, 5_000));
        assert!(clear_confirmed(Some(5_000), 6_000));
        assert!(!clear_confirmed(Some(5_000), 5_000 + CLEAR_CONFIRM_MS + 1));
    }

    #[test]
    fn link_host_strips_scheme_path_and_www() {
        assert_eq!(link_host("https://www.example.com/a/b?c"), "example.com");
        assert_eq!(link_host("http://x.y:8080"), "x.y:8080");
        assert_eq!(link_host("https://sub.site.io"), "sub.site.io");
    }

    #[test]
    fn a_list_longer_than_usual_is_all_there_after_a_start() {
        let dir = std::env::temp_dir().join(format!("np-clip-long-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("images")).unwrap();
        let picture = |id: u64| ClipItem { id, kind: ClipKind::Image, image_file: Some(format!("{id}.png")), at_ms: id as i64, ..ClipItem::default() };
        let mut long = ClipStore::new(500);
        for id in 1..=300 {
            long.add(picture(id));
        }
        std::fs::write(dir.join("images").join("1.png"), b"x").unwrap();
        long.save(&dir.join("history.json")).unwrap();
        let mut c = ClipPanel::kept_in(dir.clone());
        assert_eq!(c.store.items.len(), 300);
        c.keep_no_more(500);
        assert_eq!((c.store.items.len(), c.dirty), (300, false));
        // Fewer wanted: the oldest go, and so do their files.
        c.keep_no_more(250);
        assert_eq!((c.store.items.len(), c.dirty, dir.join("images").join("1.png").exists()), (250, true, false));
        drop(c);
        assert_eq!(ClipPanel::kept_in(dir.clone()).store.items.len(), 250);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A list with one of each kind, `now` as it was copied.
    fn sample() -> ClipPanel {
        let now = now_unix_ms();
        let of = |id: u64, ago: i64, i: ClipItem| ClipItem { id, at_ms: now - ago * 60_000, ..i };
        let say = |t: &str| ClipItem { kind: classify_text(t), text: Some(t.into()), ..ClipItem::default() };
        with(vec![
            of(1, 1, say("Hẹn chị Hà 9 giờ sáng thứ Sáu ở quán cà phê đầu ngõ, nhớ mang theo bản in hợp đồng")),
            of(2, 6, ClipItem { kind: ClipKind::Image, image_file: Some("x".into()), size: Some((1920, 1080)), shot: true, app: Some("a.exe".into()), ..ClipItem::default() }),
            of(6, 8, say("#7AA2F7")),
            of(3, 14, ClipItem { pinned: true, ..say("https://github.com/Rover1218/PixelPerch") }),
            of(7, 20, ClipItem { code_from: Some("Bank".into()), ..say("482913") }),
            of(4, 50, ClipItem { kind: ClipKind::Files, files: vec!["D:\\Trip\\Plan.pdf".into(), "D:\\Trip\\Rooms.xlsx".into()], ..ClipItem::default() }),
            of(5, 200, say("The train leaves at 9:42 from platform 3")),
        ])
    }

    #[test]
    fn a_screen_reader_finds_what_was_copied_and_what_can_be_done_with_it() {
        use crate::access::{Role, names::check::{has, read}};
        for chosen in [2, 3, 4] {
            let mut c = sample();
            c.search = Field::typed("");
            c.choose_first();
            c.look_at(Some(chosen));
            let all = read("clipboard", AREA, |p, area, hits| c.draw(p, area, hits));
            assert!(has(&all, "All", Role::Choice(true)) && has(&all, "Images", Role::Choice(false)), "{all:?}");
            assert!(has(&all, "Paused", Role::Switch(false)) && has(&all, "Clear", Role::Button) && has(&all, "Search", Role::Edit { password: false }), "{all:?}");
            assert!(has(&all, "Paste", Role::Button) && all.iter().any(|(n, _)| n.starts_with("Only copy")), "{all:?}");
            assert!(all.iter().any(|(n, r)| n.starts_with("Hẹn chị Hà") && *r == Role::Button), "{all:?}");
            c.dirty = false;
        }
    }

    #[test]
    fn only_the_pictures_home_begins_with_stay_for_the_next_time() {
        let picture = |id: u64, pinned: bool| ClipItem { id, pinned, kind: ClipKind::Image, image_file: Some(format!("{id}.png")), ..ClipItem::default() };
        let mut items = vec![picture(1, false), text(2, "words", false), ClipItem { id: 3, kind: ClipKind::Files, files: vec!["C:\\Trip\\a.png".into()], ..ClipItem::default() }];
        items.extend((4..20).map(|id| picture(id, false)));
        items.push(picture(20, true));
        let mut c = with(items);
        // What is kept for good stands first.
        assert_eq!(stays_for_home(&c.store), [20, 1, 4, 5, 6, 7]);
        c.dirty = false;
    }

    #[test]
    fn what_is_out_of_view_takes_no_clicks() {
        let mut c = with((1..=40).rev().map(|i| text(i, &format!("text {i}"), i == 7)).collect());
        c.scroll = 333.0;
        let mut rects = Vec::new();
        crate::access::names::check::read("clipboard", AREA, |p, area, hits| {
            c.draw(p, area, hits);
            let top = area.y + 56.0;
            rects.extend(hits.iter().filter(|h| matches!(h.action, Action::Clip(ClipAction::Copy(_)))).map(|h| (h.rect.y >= top, h.rect.y + h.rect.h <= area.y + area.h - 32.0 + 0.1)));
        });
        assert!(rects.len() > 8 && rects.iter().all(|r| *r == (true, true)), "{rects:?}");
        c.dirty = false;
    }

    /// The list with each kind chosen, the pictures by themselves, and what stands
    /// there when there is nothing. NP_THEME and NP_LANG as everywhere.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_clipboard() {
        use crate::ui::painter::shot;
        crate::i18n::set(std::env::var("NP_LANG").ok().and_then(|l| crate::i18n::Lang::from_code(&l)).unwrap_or(crate::i18n::Lang::En));
        for (name, chosen, search, sort) in [
            ("text", 1, "", Sort::All), ("picture", 2, "", Sort::All), ("colour", 6, "", Sort::All), ("link", 3, "", Sort::Texts), ("code", 7, "", Sort::All), ("files", 4, "", Sort::Files),
            ("few", 5, "train plat", Sort::All), ("none", 5, "xyz", Sort::All), ("grid", 2, "", Sort::Pictures),
        ] {
            let mut c = sample();
            if sort == Sort::Pictures {
                let more = (20..27).map(|id| ClipItem { id, at_ms: now_unix_ms() - id as i64 * 600_000, kind: ClipKind::Image, image_file: Some("x".into()), size: Some((1280, 800)), shot: id % 2 == 0, pinned: id == 21, ..ClipItem::default() });
                c.store.items.extend(more);
            }
            (c.search, c.sort) = (Field::typed(search), sort);
            c.choose_first();
            if c.shown.contains(&chosen) {
                c.look_at(Some(chosen));
            }
            let (w, h) = (WANTS.0, WANTS.1 + 40.0);
            shot::clear(&format!("clip-{name}"), w as u32, h as u32, |p| {
                let order = crate::panels::panel_order(&crate::config::Config::default().panels);
                let mut hits = Vec::new();
                let area = crate::ui::tabs::draw_tabs(p, RectF { x: 0.0, y: 0.0, w, h }, &order, PanelId::Clipboard, &mut hits);
                for (i, id) in [2, 20, 21, 22, 23, 24, 25, 26].into_iter().enumerate() {
                    c.thumbs.insert(id, shot::landscape(p, 320, if i % 3 == 0 { 180 } else { 220 }, i % 6));
                }
                c.draw(p, area, &mut hits);
                let accent = p.theme.accent;
                if let Some((r, q)) = p.take_ring() {
                    p.round_rect_stroke(r, q, 2.0, accent);
                }
                if let Some(r) = p.take_caret() {
                    p.round_rect(r, 0.8, accent);
                }
            });
            c.dirty = false;
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
