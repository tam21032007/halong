//! A screenshot that waits on the closed island for a moment: seen small, and
//! large under the pointer, to be dragged somewhere, drawn on, kept or deleted.
//! And which pictures are screenshots, when another tool has taken them.
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VIRTUAL_KEY, VK_LWIN, VK_RWIN, VK_SHIFT, VK_SNAPSHOT};

use super::panel::fitted;
use crate::clipboard::imaging::Look;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::popups::PopupKind;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Painter, TextCache, TextStyle};
use crate::ui::parts;

/// What can be done with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShotAction {
    /// Draw on it (a click on the picture).
    Edit,
    /// Drag it somewhere (the picture, moved).
    Drag,
    /// Show it in its folder.
    Reveal,
    /// Keep it in the clipboard's list for good, or not.
    Pin,
    Delete,
}

/// How long the pill keeps one somebody has looked at, or that nobody took
/// where it was dragged (ms).
pub const LINGER_MS: u64 = 2500;
pub const AGAIN_MS: u64 = 5000;

/// The one that waits.
pub struct Waiting {
    pub file: PathBuf,
    /// Its number in the clipboard's list, when it is there.
    pub clip: Option<u64>,
    pub pinned: bool,
    /// The same one, where the tool that took it has saved it too.
    pub saved: Option<PathBuf>,
    size: (u32, u32),
    picture: Option<ID2D1Bitmap1>,
    /// How wide its words are (DIP): the island is as wide as they need.
    words: f32,
    /// It is still in the air: only its place shows.
    away: bool,
    /// Where it sets out from, until it does.
    from: Option<From>,
}

/// Where a picture sets out from on its way into the island.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    /// It is new, and pops up at the pointer.
    Pointer,
    /// It hung there on the pointer, and nobody took it (px on the screen).
    There(RectF),
}

thread_local! {
    static NOW: RefCell<Option<Waiting>> = const { RefCell::new(None) };
    static LAST: Cell<Option<Offer>> = const { Cell::new(None) };
}

/// Where one was noticed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    /// We have taken it.
    Own,
    Clipboard,
    /// It was saved in Windows' Screenshots folder.
    Folder,
}

#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub hash: u64,
    pub size: (u32, u32),
    pub from: By,
    /// `GetTickCount64`.
    pub at: u64,
}

/// The clipboard can tell of one copy several times (ms).
const REPEAT_MS: u64 = 1250;
/// A tool that copies what it takes and saves it does both at about the same
/// time. The two can differ in their pixels, but not in their size.
const BOTH_MS: u64 = 10_000;
const ALIKE_MS: u64 = 2500;
/// So long after one its tool's own notification says nothing new.
const RECENT_MS: u64 = 5000;

/// Whether `new` is the screenshot that was offered as `last`. Two different
/// ones shortly after each other are both offered.
fn same_shot(last: &Offer, new: &Offer) -> bool {
    let apart = new.at.saturating_sub(last.at);
    if last.from == new.from {
        return last.hash == new.hash && apart < REPEAT_MS;
    }
    last.hash == new.hash && apart < BOTH_MS || last.size == new.size && apart < ALIKE_MS
}

/// Did a picture on the clipboard come from a program that takes screenshots?
/// Windows does some of it through helpers; for those `keys` counts, the
/// seconds since the keys for a screenshot were pressed.
pub fn is_shot(program: &str, keys: Option<u64>) -> bool {
    let p = program.rsplit(['\\', '/']).next().unwrap_or("").to_ascii_lowercase();
    let p = p.strip_suffix(".exe").unwrap_or(&p);
    const TAKERS: [&str; 16] = [
        "snippingtool", "screenclippinghost", "screensketch", "sharex", "greenshot", "lightshot", "flameshot", "picpick", "snagit", "snipaste", "pixpin",
        "ksnip", "gyazo", "monosnap", "fscapture", "winsnap",
    ];
    const HELPERS: [&str; 7] = ["", "explorer", "csrss", "svchost", "dllhost", "shellexperiencehost", "applicationframehost"];
    TAKERS.iter().any(|t| p.starts_with(t)) || HELPERS.contains(&p) && keys.is_some_and(|s| s <= 60)
}

/// When the keys for a screenshot were last pressed (`GetTickCount64`; 0: never).
static SNIP: AtomicU64 = AtomicU64::new(0);

/// Whether these keys take a screenshot with Windows' own tools: Print Screen
/// with anything, and Win+Shift+S.
fn takes_one(vk: u32, win_shift: impl FnOnce() -> bool) -> bool {
    vk == u32::from(VK_SNAPSHOT.0) || vk == u32::from(b'S') && win_shift()
}

/// A key went down, says the hook that takes Win+1 and the like (on its thread,
/// for every key: it only writes down the time).
pub fn on_key(vk: u32) {
    let down = |k: VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0;
    if takes_one(vk, || (down(VK_LWIN) || down(VK_RWIN)) && down(VK_SHIFT)) {
        SNIP.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
    }
}

/// Seconds since then.
pub fn since_snip() -> Option<u64> {
    let at = SNIP.load(Ordering::Relaxed);
    (at != 0).then(|| unsafe { GetTickCount64() }.saturating_sub(at) / 1000)
}

/// Offers a screenshot: true when it is a new one, which then waits. One
/// noticed twice only says where its other file is.
pub fn offer(dev: &RenderDevice, file: PathBuf, look: &Look, from: By, clip: Option<u64>, now: u64) -> bool {
    let new = Offer { hash: look.hash, size: look.size, from, at: now };
    if LAST.get().is_some_and(|l| same_shot(&l, &new)) {
        with(|w| match from {
            By::Folder => w.saved = Some(file),
            // It was noticed in the folder first.
            By::Clipboard if w.clip.is_none() => {
                w.clip = clip;
                w.saved = Some(std::mem::replace(&mut w.file, file));
            }
            _ => {}
        });
        return false;
    }
    LAST.set(Some(new));
    let large = look.large.as_ref().unwrap_or(&look.small);
    let picture = upload_pbgra(dev, large.0, large.1, &large.2).inspect_err(|e| log::debug(&format!("a screenshot can't be shown: {e}"))).ok();
    let cache = TextCache::default();
    let words = cache.width(&dev.dwrite, tr("Screenshot"), TITLE, 600).max(cache.width(&dev.dwrite, tr("Drag it anywhere"), WORDS, 400)).ceil() + 2.0;
    let away = picture.is_some() && !crate::render::spring::motion().flight().is_zero();
    NOW.set(Some(Waiting { file, clip, pinned: false, saved: None, size: look.size, picture, words, away, from: away.then_some(From::Pointer) }));
    true
}

/// Nobody took it where it was dragged: it flies back from there.
pub fn comes_back(from: RectF) {
    with(|w| {
        w.away = w.picture.is_some() && !crate::render::spring::motion().flight().is_zero();
        w.from = w.away.then_some(From::There(from));
    });
}

/// Where it sets out from now, with its picture; once for each way.
pub fn sets_out() -> Option<(From, ID2D1Bitmap1)> {
    with(|w| w.from.take().zip(w.picture.clone())).flatten()
}

/// It has arrived, or doesn't fly: whether it was awaited.
pub fn lands() -> bool {
    with(|w| {
        w.from = None;
        std::mem::take(&mut w.away)
    })
    .unwrap_or_default()
}

/// The popup for the one that was just offered.
pub fn popup(file: &Path, ms: u64) -> PopupKind {
    PopupKind::Shot { file: file.to_string_lossy().into_owned(), secs: ms.div_ceil(1000) as u32, near: false }
}

/// Lends the one that waits.
pub fn with<R>(f: impl FnOnce(&mut Waiting) -> R) -> Option<R> {
    NOW.with_borrow_mut(|n| n.as_mut().map(f))
}

/// Its picture, to hang on the pointer while it is dragged.
pub fn picture() -> Option<ID2D1Bitmap1> {
    with(|w| w.picture.clone()).flatten()
}

/// None waits any more: its picture's memory goes.
pub fn forget() {
    NOW.set(None);
}

pub fn is_there() -> bool {
    NOW.with_borrow(Option::is_some)
}

/// The Snipping Tool tells about its screenshot too.
const SNIPPING: &str = "Microsoft.ScreenSketch_";

/// Whether this notification only says what the island shows already.
pub fn told(k: &PopupKind) -> bool {
    let now = unsafe { GetTickCount64() };
    from_snipping(k) && LAST.get().is_some_and(|l| now.saturating_sub(l.at) < RECENT_MS)
}

pub fn from_snipping(k: &PopupKind) -> bool {
    matches!(k, PopupKind::Notification { aumid, .. } if aumid.starts_with(SNIPPING))
}

const GLYPH_PICTURE: char = '\u{EB9F}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_FOLDER: char = '\u{E8B7}';
const GLYPH_PIN: char = '\u{E718}';
const GLYPH_PINNED: char = '\u{E840}';
const GLYPH_DELETE: char = '\u{E74D}';
/// Large: how wide it is, what is kept free around, and what stands below the
/// picture (DIP).
const LARGE_W: f32 = 380.0;
const PAD: f32 = 10.0;
const FOOT: f32 = 40.0;
const ABOVE_FOOT: f32 = 8.0;
const BUTTON: f32 = 34.0;
const LARGE_H: std::ops::RangeInclusive<f32> = 96.0..=250.0;
/// Small: as high as the closed island, the picture as high as this, and between
/// these widths.
const REST_H: f32 = 46.0;
const SMALL_H: f32 = 34.0;
const SMALL_W: std::ops::RangeInclusive<f32> = 34.0..=64.0;
const SMALL_AT: f32 = 6.0;
/// The corners of the small picture; it lands with these.
pub const ROUND: f32 = 10.0;
const TO_WORDS: f32 = 11.0;
const TITLE: f32 = 13.0;
const WORDS: f32 = 11.5;

/// Room for a picture of this size in the large one.
fn well_h(size: (u32, u32)) -> f32 {
    ((LARGE_W - 2.0 * PAD) * size.1 as f32 / size.0.max(1) as f32).clamp(*LARGE_H.start(), *LARGE_H.end()).round()
}

fn small_w(size: (u32, u32)) -> f32 {
    (SMALL_H * size.0 as f32 / size.1.max(1) as f32).clamp(*SMALL_W.start(), *SMALL_W.end()).round()
}

fn size_for(size: (u32, u32), words: f32, near: bool) -> (f32, f32) {
    if near {
        return (LARGE_W, PAD + well_h(size) + ABOVE_FOOT + FOOT + PAD);
    }
    (SMALL_AT + small_w(size) + TO_WORDS + words + 20.0, REST_H)
}

/// How large the island is for the one that waits (DIP): what its picture and its
/// words need, or, with the pointer on it (`near`), a large picture.
pub fn size(near: bool) -> (f32, f32) {
    with(|w| size_for(w.size, w.words, near)).unwrap_or((180.0, REST_H))
}

/// Where the small picture is on an island of this size (DIP), as it shows.
pub fn place(on: (f32, f32)) -> Option<RectF> {
    let r = with(|w| small_at(RectF { x: 0.0, y: 0.0, w: on.0, h: on.1 }, w.size))?;
    Some(if crate::i18n::rtl() { RectF { x: on.0 - r.x - r.w, ..r } } else { r })
}

/// As far from the start as from the edges above and below.
fn small_at(r: RectF, size: (u32, u32)) -> RectF {
    let y = (r.h - SMALL_H) / 2.0;
    RectF { x: r.x + y.max(SMALL_AT), y: r.y + y, w: small_w(size), h: SMALL_H }
}

/// Draws it into `r`, large with the pointer on it (`near`), and says what can
/// be clicked.
pub fn draw(p: &mut Painter, r: RectF, near: bool, hits: &mut Vec<HitRegion>) {
    NOW.with_borrow(|n| {
        let Some(w) = n else { return };
        // Below the buttons: the last drawn wins.
        hits.push(HitRegion { rect: r, action: Action::Shot(ShotAction::Edit), drag: false });
        if near { draw_large(p, r, w, hits) } else { draw_small(p, r, w) }
    });
}

fn draw_small(p: &mut Painter, r: RectF, w: &Waiting) {
    let theme = p.theme.clone();
    let at = small_at(r, w.size);
    match &w.picture {
        // Its place, until it is there.
        Some(_) if w.away => p.round_rect(at, ROUND, theme.track()),
        Some(b) => {
            p.image(b, at, ROUND);
            p.round_rect_stroke(at, ROUND, 1.0, theme.line());
        }
        None => p.icon(GLYPH_PICTURE, at, 18.0, theme.dim()),
    }
    let x = at.x + at.w + TO_WORDS;
    let words = RectF { x, y: r.y + r.h / 2.0 - 17.0, w: (r.x + r.w - 8.0 - x).max(0.0), h: 18.0 };
    p.text(tr("Screenshot"), words, &TextStyle { size: TITLE, weight: 600, color: theme.text, ..TextStyle::default() });
    p.text(tr("Drag it anywhere"), RectF { y: words.y + 17.0, h: 16.0, ..words }, &TextStyle { size: WORDS, color: theme.dim(), ..TextStyle::default() });
}

fn draw_large(p: &mut Painter, r: RectF, w: &Waiting, hits: &mut Vec<HitRegion>) {
    const WELL: f32 = 18.0;
    let theme = p.theme.clone();
    let all = r.inset(PAD);
    let well = RectF { h: all.h - FOOT - ABOVE_FOOT, ..all };
    p.round_rect(well, WELL, theme.well());
    // Light over the picture would only dull it.
    match &w.picture {
        Some(b) => {
            let at = fitted(w.size, well);
            // Whole: its corners are round only where it fills the well.
            p.image(b, at, if at.w > well.w - 2.0 && at.h > well.h - 2.0 { WELL } else { parts::TICK });
        }
        None => p.icon(GLYPH_PICTURE, well, 28.0, theme.dim()),
    }
    let foot = RectF { y: all.y + all.h - FOOT, h: FOOT, ..all };
    let pin = w.clip.map(|_| if w.pinned { (GLYPH_PINNED, ShotAction::Pin) } else { (GLYPH_PIN, ShotAction::Pin) });
    let buttons = [Some((GLYPH_EDIT, ShotAction::Edit)), Some((GLYPH_FOLDER, ShotAction::Reveal)), pin, Some((GLYPH_DELETE, ShotAction::Delete))];
    let mut x = all.x + all.w;
    for (glyph, act) in buttons.into_iter().flatten().rev() {
        x -= BUTTON + 2.0;
        let b = RectF { x: x + 1.0, y: foot.y + (FOOT - BUTTON) / 2.0, w: BUTTON, h: BUTTON };
        parts::icon_button(p, b, glyph);
        if act == ShotAction::Pin {
            p.call(b, tr("Pin"), Some(w.pinned));
        }
        hits.push(HitRegion { rect: b, action: Action::Shot(act), drag: false });
    }
    let words = RectF { x: all.x + 8.0, y: foot.y + 3.0, w: x - all.x - 14.0, h: 19.0 };
    p.text(tr("Drag it anywhere"), words, &TextStyle { size: TITLE, weight: 600, color: theme.text, ..TextStyle::default() });
    let size = format!("{} × {}", w.size.0, w.size.1);
    p.text(&size, RectF { y: foot.y + 21.0, h: 16.0, ..words }, &TextStyle { size: WORDS, color: theme.dim(), ..TextStyle::default() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::store::Key;

    #[test]
    fn screenshots_are_known_by_who_took_them() {
        for (program, keys, is) in [
            (r"C:\Program Files\WindowsApps\Microsoft.ScreenSketch\SnippingTool\SnippingTool.exe", None, true),
            ("snippingtool.exe", None, true),
            ("ShareX.exe", None, true),
            (r"C:\Windows\explorer.exe", Some(3), true),
            ("", Some(60), true),
            ("", Some(61), false),
            ("", None, false),
            // Somebody pressed the keys, gave up, and copied a picture from a page.
            ("msedge.exe", Some(5), false),
        ] {
            assert_eq!(is_shot(program, keys), is, "{program}");
        }
    }

    #[test]
    fn the_keys_of_windows_own_tools_are_noted() {
        assert!(takes_one(u32::from(VK_SNAPSHOT.0), || false));
        assert!(takes_one(u32::from(b'S'), || true) && !takes_one(u32::from(b'S'), || false));
        assert!(!takes_one(u32::from(b'A'), || true));
    }

    #[test]
    fn one_screenshot_is_offered_once_however_often_it_is_noticed() {
        let of = |hash, size, from, at| Offer { hash, size, from, at };
        let (a, b) = ((800, 600), (300, 200));
        let last = of(1, a, By::Clipboard, 1000);
        assert!(same_shot(&last, &of(1, a, By::Clipboard, 1600)), "the clipboard says it again");
        assert!(!same_shot(&last, &of(1, a, By::Clipboard, 2900)), "copied once more by somebody");
        assert!(!same_shot(&last, &of(2, a, By::Clipboard, 1300)), "another one right after it");
        // Copied and saved by the same tool.
        assert!(same_shot(&last, &of(1, a, By::Folder, 6000)));
        assert!(same_shot(&last, &of(2, a, By::Folder, 2000)), "its file has other colours");
        assert!(!same_shot(&last, &of(2, b, By::Folder, 2000)) && !same_shot(&last, &of(2, a, By::Folder, 6000)));
        assert!(!same_shot(&last, &of(1, a, By::Folder, 20_000)));
    }

    #[test]
    fn only_the_snipping_tool_tells_of_a_screenshot() {
        let of = |aumid: &str| PopupKind::Notification { key: Key::nth(1), app: "A".into(), title: "T".into(), body: String::new(), aumid: aumid.into(), face: None };
        assert!(from_snipping(&of("Microsoft.ScreenSketch_8wekyb3d8bbwe!App")) && !from_snipping(&of("a.b")));
        assert!(!told(&of("Microsoft.ScreenSketch_8wekyb3d8bbwe!App")), "none was offered on this thread");
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_each_of_its_buttons() {
        use crate::access::{Role, names::check::{has, read}};
        NOW.set(Some(Waiting { file: "a.png".into(), clip: Some(1), pinned: true, saved: None, size: (1920, 1080), picture: None, words: 130.0, away: false, from: None }));
        let all = read("waiting", (404, 200), |p, area, hits| draw(p, area, true, hits));
        assert!(has(&all, "Draw on it", Role::Button) && has(&all, "Show in folder", Role::Button) && has(&all, "Pin", Role::Switch(true)), "{all:?}");
        assert!(all.iter().any(|(n, _)| n.starts_with("Delete")), "{all:?}");
        forget();
    }

    #[test]
    fn the_island_is_as_large_as_its_picture_and_its_words_need() {
        assert_eq!(size_for((1920, 1080), 100.0, false), (6.0 + 60.0 + 11.0 + 100.0 + 20.0, 46.0));
        assert_eq!((small_w((100, 900)), small_w((900, 100))), (34.0, 64.0));
        // Large: after its shape, but neither a strip nor a tower.
        assert_eq!(size_for((1600, 900), 0.0, true), (380.0, 10.0 + 203.0 + 8.0 + 40.0 + 10.0));
        assert_eq!((size_for((1600, 100), 0.0, true).1, size_for((400, 900), 0.0, true).1), (164.0, 318.0));
    }

    #[test]
    fn it_sets_out_once_and_its_place_stays_empty_until_it_is_there() {
        assert!(sets_out().is_none() && !lands(), "none waits");
        NOW.set(Some(Waiting { file: "a.png".into(), clip: None, pinned: false, saved: None, size: (1920, 1080), picture: None, words: 100.0, away: true, from: Some(From::Pointer) }));
        assert!(sets_out().is_none(), "there is no picture to fly");
        assert!(lands() && !lands());
        comes_back(RectF { x: 5.0, y: 5.0, w: 200.0, h: 100.0 });
        assert!(!with(|w| w.away).unwrap());
        assert_eq!(place((197.0, 46.0)), Some(RectF { x: 6.0, y: 6.0, w: 60.0, h: 34.0 }));
        forget();
        assert!(place((197.0, 46.0)).is_none());
    }

    /// Small, still on its way, and large in three shapes, as large as each is on
    /// the island; NP_THEME and NP_LANG as everywhere.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_waiting_shot() {
        use crate::ui::painter::shot;
        crate::i18n::set(std::env::var("NP_LANG").ok().and_then(|l| crate::i18n::Lang::from_code(&l)).unwrap_or(crate::i18n::Lang::En));
        let _queue = crate::ui_thread();
        let words = RenderDevice::new().map_or(130.0, |dev| {
            let cache = TextCache::default();
            cache.width(&dev.dwrite, tr("Screenshot"), TITLE, 600).max(cache.width(&dev.dwrite, tr("Drag it anywhere"), WORDS, 400)).ceil() + 2.0
        });
        for (name, near, size, away) in [("rest", false, (1920, 1080), false), ("away", false, (1920, 1080), true), ("wide", true, (1920, 1080), false), ("tall", true, (420, 900), false), ("strip", true, (1200, 160), false)] {
            let (w, h) = size_for(size, words, near);
            shot::clear(&format!("shot-{name}"), w.ceil() as u32, h.ceil() as u32, |p| {
                let most = size.0.max(size.1);
                let picture = shot::landscape(p, 760 * size.0 / most, 760 * size.1 / most, 1);
                NOW.set(Some(Waiting { file: "a.png".into(), clip: Some(1), pinned: near, saved: None, size, picture: Some(picture), words, away, from: None }));
                let mut hits = Vec::new();
                draw(p, RectF { x: 0.0, y: 0.0, w, h }, near, &mut hits);
                let of = |a| hits.iter().filter(|h| h.action == Action::Shot(a)).count();
                assert_eq!((of(ShotAction::Edit), of(ShotAction::Pin), of(ShotAction::Delete)), if near { (2, 1, 1) } else { (1, 0, 0) });
            });
        }
        forget();
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
