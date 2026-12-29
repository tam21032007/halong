//! Taking a picture of the screen and keeping it.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetSystemMetrics, GetWindowLongPtrW, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, Error, Result};

use super::News;
use crate::clipboard::imaging::{Look, dib_on_white};
use crate::config::Rgba;
use crate::events::{AppEvent, EventSender};
use crate::layout::RectI;
use crate::log;
use crate::net;
use crate::render::picture::{self, Format};

/// Screenshots on view in the tab, and their size (px).
pub const SHOWN: usize = 2;
const THUMB_PX: u32 = 320;

/// The screen as it was: solid BGRA rows from the top, and where it is.
pub struct Shot {
    pub at: RectI,
    pub px: Vec<u8>,
}

/// A screenshot on disk, and what goes on the clipboard.
pub struct Saved {
    pub file: PathBuf,
    pub png: Vec<u8>,
    pub dib: Vec<u8>,
    /// For the island, where it waits.
    pub look: Option<Look>,
}

impl std::fmt::Debug for Saved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Saved ({} bytes)", self.png.len())
    }
}

/// A kept screenshot, small: premultiplied BGRA.
pub struct Thumb {
    pub file: PathBuf,
    pub size: (u32, u32),
    pub px: Vec<u8>,
}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Thumb {:?}", self.size)
    }
}

/// All screens together.
pub fn whole() -> RectI {
    let m = |i| unsafe { GetSystemMetrics(i) };
    let (left, top) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN));
    RectI { left, top, right: left + m(SM_CXVIRTUALSCREEN), bottom: top + m(SM_CYVIRTUALSCREEN) }
}

/// What the screen shows in `at` right now.
pub fn grab(at: RectI) -> Result<Shot> {
    let (w, h) = (at.width(), at.height());
    if w <= 0 || h <= 0 {
        return Err(Error::empty());
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            // From the top down.
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let mut bits = std::ptr::null_mut();
        let made = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0);
        let copied = made.and_then(|bmp| {
            let old = SelectObject(dc, bmp.into());
            let done = BitBlt(dc, 0, 0, w, h, Some(screen), at.left, at.top, SRCCOPY | CAPTUREBLT);
            let _ = GdiFlush();
            // SAFETY: the section holds w × h pixels of four bytes.
            let px = done.map(|_| std::slice::from_raw_parts(bits.cast::<u8>(), w as usize * h as usize * 4).to_vec());
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            px
        });
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        let mut px = copied?;
        // GDI leaves the fourth byte at anything.
        px.chunks_exact_mut(4).for_each(|p| p[3] = 0xFF);
        Ok(Shot { at, px })
    }
}

impl Shot {
    /// The part of it in `r` (screen px).
    pub fn cut(&self, r: RectI) -> Option<Shot> {
        let r = RectI { left: r.left.max(self.at.left), top: r.top.max(self.at.top), right: r.right.min(self.at.right), bottom: r.bottom.min(self.at.bottom) };
        if r.width() <= 0 || r.height() <= 0 {
            return None;
        }
        let row = self.at.width() as usize * 4;
        let (x, w) = ((r.left - self.at.left) as usize * 4, r.width() as usize * 4);
        let px = (r.top - self.at.top..r.bottom - self.at.top).flat_map(|y| &self.px[y as usize * row + x..][..w]).copied().collect();
        Some(Shot { at: r, px })
    }

    /// The colour at a point of the screen.
    pub fn pixel(&self, x: i32, y: i32) -> Option<Rgba> {
        if !self.at.contains(x, y) {
            return None;
        }
        let i = ((y - self.at.top) as usize * self.at.width() as usize + (x - self.at.left) as usize) * 4;
        self.px.get(i..i + 3).map(|p| Rgba(p[2], p[1], p[0], 0xFF))
    }
}

/// Every window on view, the front one first, as its edges look (without
/// the invisible borders and shadows).
pub fn windows() -> Vec<RectI> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lParam is the list below, alive for the whole call.
        let out = unsafe { &mut *(lp.0 as *mut Vec<RectI>) };
        out.extend(edges(h));
        BOOL(1)
    }
    let mut out: Vec<RectI> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&raw mut out as isize));
    }
    out
}

fn edges(h: HWND) -> Option<RectI> {
    unsafe {
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TRANSPARENT.0 as isize != 0 {
            return None;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of::<u32>() as u32);
        let mut name = [0u16; 32];
        let n = GetClassNameW(h, &mut name).max(0) as usize;
        // The desktop itself: a click there means the whole screen.
        if cloaked != 0 || matches!(String::from_utf16_lossy(&name[..n]).as_str(), "Progman" | "WorkerW") {
            return None;
        }
        let mut r = RECT::default();
        DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).ok()?;
        (r.right - r.left > 8 && r.bottom - r.top > 8).then_some(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
    }
}

/// Windows' own Screenshots folder (Pictures\Screenshots), where Snipping
/// Tool and Win+PrtScn save theirs: one place for all, nothing twice (#22).
/// The data folder only if Windows can't say where that is.
pub fn folder() -> PathBuf {
    let windows = crate::setup::install::known(&windows::Win32::UI::Shell::FOLDERID_Screenshots);
    windows.unwrap_or_else(own_folder)
}

/// Halong's own folder for them, for when Windows' can't be written:
/// Controlled folder access keeps unknown apps out of Pictures, or the
/// folder is in a OneDrive that isn't there (#312).
fn own_folder() -> PathBuf {
    crate::config::data_dir().join("screenshots")
}

/// Where screenshots go, best first, and where they are looked for.
fn folders() -> Vec<PathBuf> {
    let mut all = vec![folder()];
    let own = own_folder();
    if !all.contains(&own) {
        all.push(own);
    }
    all
}

/// Kept in the first of `dirs` that takes it, called `stem`.
fn keep_in(shot: &Shot, dirs: &[PathBuf], stem: &str) -> std::result::Result<Saved, String> {
    let mut last = Err("there is no folder for it".to_string());
    for dir in dirs {
        last = keep(shot, dir, stem);
        match &last {
            Ok(_) => break,
            Err(e) => log::debug(&format!("screenshot not kept in {}: {e}", dir.display())),
        }
    }
    last
}

/// Files of ours that were saved last: whoever watches the folder (`seen`)
/// has nothing to say about them.
static OWN: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
const OWN_KEPT: usize = 16;

pub fn note_own(file: &Path) {
    let mut own = OWN.lock().unwrap_or_else(PoisonError::into_inner);
    own.push(file.to_path_buf());
    if own.len() > OWN_KEPT {
        own.remove(0);
    }
}

pub fn is_own(file: &Path) -> bool {
    OWN.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|f| f == file)
}

/// "Screenshot 2026-12-07 at 03.45.12", for what the `word` says it is.
pub fn stem(word: &str) -> String {
    let t = unsafe { GetLocalTime() };
    format!("{word} {:04}-{:02}-{:02} at {:02}.{:02}.{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

fn keep(shot: &Shot, dir: &Path, stem: &str) -> std::result::Result<Saved, String> {
    let (w, h) = (shot.at.width() as u32, shot.at.height() as u32);
    let png = picture::factory().and_then(|wic| picture::encode(&wic, w, h, &shot.px, Format::Png)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let file = super::convert::write_new(dir, stem, "png", &png).map_err(|e| e.to_string())?;
    note_own(&file);
    Ok(Saved { file, png, dib: dib_on_white(w, h, &shot.px), look: None })
}

/// Keeps a screenshot in the background; `News::Shot` says how it went.
/// `waits`: it is to wait on the island.
pub fn save(shot: Shot, waits: bool, tx: EventSender) {
    net::spawn("screenshot", move || {
        let look = || Look::of(shot.at.width() as u32, shot.at.height() as u32, &shot.px).ok();
        let saved = keep_in(&shot, &folders(), &stem("Screenshot")).map(|s| Saved { look: waits.then(look).flatten(), ..s });
        tx.send(AppEvent::Tool(News::Shot(saved)));
    });
}

/// Keeps what was drawn on the picture `of`: beside it under a name of its own,
/// or with the screenshots when it is only in our list, or its folder takes
/// nothing. (On a thread that has started COM.)
pub fn save_drawn(shot: &Shot, of: &Path) -> std::result::Result<Saved, String> {
    let ours = crate::config::data_dir();
    let beside = of.parent().filter(|d| !d.starts_with(&ours)).map(Path::to_path_buf);
    let dirs: Vec<PathBuf> = beside.into_iter().chain(folders()).collect();
    let name = of.file_stem().map_or_else(|| stem("Screenshot"), |s| s.to_string_lossy().into_owned());
    keep_in(shot, &dirs, &name)
}

/// The same as it goes on the clipboard, in no folder.
pub fn packed(shot: &Shot) -> std::result::Result<Saved, String> {
    let (w, h) = (shot.at.width() as u32, shot.at.height() as u32);
    let png = picture::factory().and_then(|wic| picture::encode(&wic, w, h, &shot.px, Format::Png)).map_err(|e| e.to_string())?;
    Ok(Saved { file: PathBuf::new(), png, dib: dib_on_white(w, h, &shot.px), look: None })
}

/// The newest of `files` (with when they were changed) first, pictures only.
fn newest(mut files: Vec<(PathBuf, std::time::SystemTime)>) -> Vec<PathBuf> {
    files.retain(|(p, _)| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")));
    files.sort_by(|a, b| b.1.cmp(&a.1));
    files.into_iter().map(|(p, _)| p).collect()
}

/// Looks at the last screenshots kept; answers with `News::Shots`.
pub fn look(tx: EventSender) {
    net::spawn("screenshots", move || {
        // No folder yet: no screenshots. Those kept in our own folder too.
        let files: Vec<_> = folders()
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|d| d.flatten().filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?))).collect::<Vec<_>>())
            .collect();
        let small = |file: PathBuf| -> Result<Thumb> {
            let wic = picture::factory()?;
            let (w, h, px) = picture::pixels(&wic, &picture::open(&wic, &file)?, THUMB_PX)?;
            Ok(Thumb { file, size: (w, h), px })
        };
        let list = newest(files).into_iter().take(SHOWN).filter_map(|f| small(f).ok()).collect();
        tx.send(AppEvent::Tool(News::Shots(list)));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn numbered(at: RectI) -> Shot {
        let px = (0..at.width() * at.height()).flat_map(|i| [i as u8, 0, 0, 0xFF]).collect();
        Shot { at, px }
    }

    #[test]
    fn cutting_takes_the_right_pixels_on_a_screen_left_of_the_main_one() {
        let s = numbered(RectI { left: -4, top: 0, right: 0, bottom: 3 });
        let c = s.cut(RectI { left: -3, top: 1, right: -1, bottom: 3 }).unwrap();
        let firsts: Vec<u8> = c.px.chunks_exact(4).map(|p| p[0]).collect();
        assert_eq!(firsts, [5, 6, 9, 10]);
        // What hangs over the screen's edge is left out; beside it is nothing.
        assert_eq!(s.cut(RectI { left: -2, top: 2, right: 9, bottom: 9 }).unwrap().at, RectI { left: -2, top: 2, right: 0, bottom: 3 });
        assert!(s.cut(RectI { left: 5, top: 0, right: 9, bottom: 3 }).is_none());
        // And a single one of them.
        assert_eq!((s.pixel(-4, 0), s.pixel(-1, 2)), (Some(Rgba(0, 0, 0, 0xFF)), Some(Rgba(0, 0, 11, 0xFF))));
        assert_eq!((s.pixel(0, 0), s.pixel(-1, 3), s.pixel(-5, 0)), (None, None, None));
    }

    #[test]
    fn what_was_drawn_on_goes_beside_the_picture_and_never_over_it() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("np-shot-drawn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let of = dir.join("holiday.png");
        std::fs::write(&of, b"as it was").unwrap();
        let s = save_drawn(&numbered(RectI { left: 0, top: 0, right: 4, bottom: 2 }), &of).unwrap();
        assert_eq!((s.file.clone(), std::fs::read(&of).unwrap()), (dir.join("holiday (2).png"), b"as it was".to_vec()));
        assert!(is_own(&s.file) && !is_own(&of));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_newest_pictures_come_first() {
        let t = |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s);
        let files = vec![("a.png".into(), t(1)), ("notes.txt".into(), t(9)), ("b.PNG".into(), t(5))];
        assert_eq!(newest(files), [PathBuf::from("b.PNG"), PathBuf::from("a.png")]);
    }

    #[test]
    fn a_screenshot_is_kept_as_a_png_of_its_size() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("np-shot-{}", std::process::id()));
        let s = keep(&numbered(RectI { left: 0, top: 0, right: 5, bottom: 3 }), &dir, &stem("Screenshot")).unwrap();
        let wic = picture::factory().unwrap();
        assert_eq!(picture::size(&picture::open(&wic, &s.file).unwrap()).unwrap(), (5, 3));
        assert!(s.file.file_name().unwrap().to_string_lossy().starts_with("Screenshot 2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_screenshot_goes_to_the_next_folder_when_the_first_cant_be_written() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let base = std::env::temp_dir().join(format!("np-shot-next-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        // A folder can't be made inside a file.
        let blocker = base.join("a file");
        std::fs::write(&blocker, b"x").unwrap();
        let (bad, good) = (blocker.join("Screenshots"), base.join("own"));
        let shot = numbered(RectI { left: 0, top: 0, right: 4, bottom: 2 });
        let s = keep_in(&shot, &[bad.clone(), good.clone()], "a").unwrap();
        assert_eq!(s.file.parent(), Some(good.as_path()));
        assert!(keep_in(&shot, &[bad], "a").is_err(), "with nowhere to go it still says so");
        assert!(keep_in(&shot, &[], "a").is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
