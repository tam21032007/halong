//! Apps' pictures by their AppUserModelID, for notifications (#24): read on
//! a thread of their own and kept while Halong runs. Until one is ready,
//! or when an app has none, callers draw their usual glyph.
//!
//! The pictures of people who wrote a message come the same way, but go with
//! their messages (`keep_faces`).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{Sender, channel};

use smooth_core::toast::Face;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::log;
use crate::notifications::senders;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::render::picture;
use crate::taskbar::icon_helper::icon_pixels_aside;
use crate::taskbar::pins::valid_app_id;
use crate::ui::painter::Painter;

/// Pictures are read at this size (px) and drawn smaller.
const PX: i32 = 64;
/// In front of the path of a person's picture, where an app's id would be.
const FACE: &str = "face:";
/// A file larger than this is no small picture.
const MOST_BYTES: u64 = 8 * 1024 * 1024;

type Pixels = (u32, u32, Vec<u8>);

thread_local! {
    /// None: asked for, or the app has no picture.
    static ICONS: RefCell<HashMap<String, Option<ID2D1Bitmap1>>> = RefCell::new(HashMap::new());
    static ASK: RefCell<Option<Sender<String>>> = const { RefCell::new(None) };
}

/// Where Windows keeps the picture of the app `aumid`; a `shell:` entry or
/// a program's full path (the AI tab's apps) is that place already.
pub fn icon_source(aumid: &str) -> Option<String> {
    if aumid.starts_with("shell:") || senders::on_a_drive(aumid) {
        return Some(aumid.to_string());
    }
    valid_app_id(aumid).then(|| format!("shell:AppsFolder\\{aumid}"))
}

/// Starts the reading thread, once; its answers come as `AppEvent::AppIcon`.
pub fn start(tx: EventSender) {
    if ASK.with_borrow(Option::is_some) {
        return;
    }
    let (ask, asked) = channel::<String>();
    let spawned = std::thread::Builder::new().name("app-icons".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        while let Ok(aumid) = asked.recv() {
            if let Some((w, h, pixels)) = read(&aumid) {
                tx.send(AppEvent::AppIcon { aumid, size: (w, h), pixels });
            }
        }
    });
    match spawned {
        Ok(_) => ASK.with_borrow_mut(|a| *a = Some(ask)),
        Err(e) => log::debug(&format!("app icon thread failed: {e}")),
    }
}

/// A person's picture, or an app's: as Windows has it, or as the app has
/// registered it when Windows doesn't know the app.
fn read(key: &str) -> Option<Pixels> {
    if let Some(path) = key.strip_prefix(FACE) {
        return read_file(path);
    }
    icon_source(key).and_then(|s| icon_pixels_aside(&s, PX)).or_else(|| read_file(&senders::picture(key)?))
}

/// A small picture from a file on this PC.
fn read_file(path: &str) -> Option<Pixels> {
    if !senders::on_a_drive(path) {
        return None;
    }
    let path = Path::new(path);
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MOST_BYTES);
    let read = || {
        let wic = picture::factory()?;
        picture::pixels(&wic, &picture::open(&wic, path)?, PX as u32)
    };
    small.then(read)?.inspect_err(|e| log::debug(&format!("a picture for a notification failed: {e}"))).ok()
}

/// Draws who a message is from: the person's picture into `face_at` with the
/// app's in its corner, or only the app's into `app_at`. False when neither is
/// there (yet).
pub fn sender(p: &mut Painter, aumid: &str, face: Option<&Face>, face_at: RectF, app_at: RectF) -> bool {
    let app = get(aumid);
    let person = face.and_then(|f| Some((get(&format!("{FACE}{}", f.path))?, f.round)));
    match (person, app) {
        (Some((bmp, round)), app) => {
            p.image(&bmp, face_at, face_at.h * if round { 0.5 } else { 0.26 });
            if let Some(app) = app {
                p.scaled_image(&app, corner(face_at));
            }
            true
        }
        (None, Some(app)) => {
            p.scaled_image(&app, app_at);
            true
        }
        (None, None) => false,
    }
}

/// The app's place on a person's picture: half as large, and a little over the
/// edge at the lower right.
fn corner(face: RectF) -> RectF {
    const OVER: f32 = 3.0;
    let side = (face.h * 0.5).round();
    RectF { x: face.x + face.w - side + OVER, y: face.y + face.h - side + OVER, w: side, h: side }
}

/// A picture as if it had been read, for pictures of the tab: of an app, or of
/// the person at a path.
#[cfg(test)]
pub fn pretend(key: &str, person: bool, bmp: ID2D1Bitmap1) {
    let key = if person { format!("{FACE}{key}") } else { key.into() };
    ICONS.with_borrow_mut(|icons| icons.insert(key, Some(bmp)));
}

/// Lets go of the pictures of people that aren't at one of these paths.
pub fn keep_faces(paths: &HashSet<&str>) {
    ICONS.with_borrow_mut(|icons| icons.retain(|key, _| key.strip_prefix(FACE).is_none_or(|path| paths.contains(path))));
}

/// The picture of `aumid` if it is ready; the first time, it is asked for.
pub fn get(aumid: &str) -> Option<ID2D1Bitmap1> {
    ICONS.with_borrow_mut(|icons| {
        if let Some(found) = icons.get(aumid) {
            return found.clone();
        }
        icons.insert(aumid.to_string(), None);
        ASK.with_borrow(|a| a.as_ref().map(|a| a.send(aumid.to_string())));
        None
    })
}

/// A picture read on the thread, made ready to draw.
pub fn add(dev: &RenderDevice, aumid: String, size: (u32, u32), pixels: &[u8]) {
    match upload_pbgra(dev, size.0, size.1, pixels) {
        Ok(bmp) => ICONS.with_borrow_mut(|icons| icons.insert(aumid, Some(bmp))),
        Err(e) => {
            log::debug(&format!("app icon failed: {e}"));
            None
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_found_in_windows_apps_folder_and_odd_ids_are_not_asked_for() {
        assert_eq!(icon_source("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").as_deref(), Some("shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert_eq!(icon_source(""), None);
        assert_eq!(icon_source(" padded "), None);
        // Any program can call itself what it likes: letters of several bytes
        // aren't cut in two.
        for id in ["Nhắc việc", "Kết nối", "T微信", "Zürich.App", "é:\\", "微"] {
            assert_eq!(icon_source(id), valid_app_id(id).then(|| format!("shell:AppsFolder\\{id}")), "{id}");
        }
        // The AI tab's own apps name their place in full.
        assert_eq!(icon_source(r"C:\Apps\Jan.exe").as_deref(), Some(r"C:\Apps\Jan.exe"));
        assert_eq!(icon_source(r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude").as_deref(), Some(r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude"));
    }

    #[test]
    fn a_persons_picture_goes_with_the_last_message_it_is_for() {
        let keys = || ICONS.with_borrow(|i| i.keys().cloned().collect::<std::collections::BTreeSet<_>>());
        assert!(get("Chat").is_none() && get(r"face:C:\anna.png").is_none() && get(r"face:C:\jan.png").is_none());
        keep_faces(&HashSet::from([r"C:\jan.png"]));
        assert_eq!(keys(), ["Chat", r"face:C:\jan.png"].map(String::from).into(), "apps stay");
        keep_faces(&HashSet::new());
        assert_eq!(keys(), ["Chat"].map(String::from).into());
    }

    #[test]
    fn a_picture_is_read_small_and_only_from_a_file_that_is_one() {
        unsafe {
            let _ = CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let file = std::env::temp_dir().join(format!("np-face-{}.png", std::process::id()));
        let path = file.to_str().unwrap();
        let wic = picture::factory().unwrap();
        std::fs::write(&file, picture::encode(&wic, 128, 64, &[0xFF; 128 * 64 * 4], picture::Format::Png).unwrap()).unwrap();
        assert_eq!(read(&format!("{FACE}{path}")).map(|(w, h, px)| (w, h, px.len())), Some((64, 32, 64 * 32 * 4)));
        std::fs::write(&file, "no picture").unwrap();
        assert!(read(&format!("{FACE}{path}")).is_none());
        std::fs::remove_file(&file).unwrap();
        assert!(read(&format!("{FACE}{path}")).is_none(), "gone already");
        assert!(read_file(r"\\server\a.png").is_none());
    }

    #[test]
    fn the_app_sits_in_the_corner_of_the_persons_picture() {
        let at = corner(RectF { x: 10.0, y: 20.0, w: 28.0, h: 28.0 });
        assert_eq!(at, RectF { x: 27.0, y: 37.0, w: 14.0, h: 14.0 });
    }
}
