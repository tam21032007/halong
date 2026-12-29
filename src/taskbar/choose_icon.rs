//! An icon of one's own for an app on the dock (`[taskbar] app_icons`): a
//! picture, or the icon of a program, picked in Windows' own dialog. The dock reads
//! it while it draws, so of a photo or a file on the network a small copy is kept.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::jumplist::on_this_pc;
use super::tasks::same_button;
use super::{Host, icons};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::log;
use crate::preview::content::elsewhere;
use crate::render::image::decode_pixels;
use crate::render::picture;
use crate::settings::edit::toml_string;

const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "bmp", "gif"];
const PATTERN: PCWSTR = w!("*.png;*.ico;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.exe;*.lnk");

/// A picture larger than this is no icon, and takes too long to be read each time.
const LIGHT: u64 = 1 << 20;
/// Nor is one larger than this read once.
const MOST: u64 = 64 << 20;
/// The copy's size: twice the largest icon on a dense screen.
const COPY_PX: u32 = 256;

fn is_picture(path: &str) -> bool {
    PICTURES.contains(&path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default().as_str())
}

/// Whether the dock can read `file` whenever it likes: `len`, if it is known.
fn is_light(here: bool, picture: bool, len: Option<u64>) -> bool {
    here && !(picture && len.is_some_and(|l| l > LIGHT))
}

/// What is kept for the picked `file`: itself, or a small copy in our own folder.
/// It may take a while.
fn kept(file: String) -> String {
    let m = std::fs::metadata(&file).ok();
    let here = on_this_pc(&file) && m.as_ref().is_none_or(|m| !elsewhere(m.file_attributes()));
    if is_light(here, is_picture(&file), m.as_ref().map(|m| m.len())) {
        return file;
    }
    match copy(&file, m.map_or(0, |m| m.len())) {
        Ok(small) => small,
        Err(e) => {
            log::debug(&format!("no small copy of an icon: {e}"));
            file
        }
    }
}

fn copy(file: &str, len: u64) -> std::result::Result<String, String> {
    let said = |e: windows::core::Error| e.to_string();
    let (w, h, px) = if is_picture(file) {
        if len > MOST {
            return Err("too large".into());
        }
        decode_pixels(&std::fs::read(file).map_err(|e| e.to_string())?, COPY_PX).map_err(said)?
    } else {
        icons::icon_pixels(file, COPY_PX as i32).map_err(said)?
    };
    let png = picture::factory().and_then(|wic| picture::encode(&wic, w, h, &px, picture::Format::Png)).map_err(said)?;
    let dir = crate::config::data_dir().join("icons");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name = std::path::Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    crate::tools::convert::write_new(&dir, &name, "png", &png).map(|p| p.to_string_lossy().into_owned()).map_err(|e| e.to_string())
}

/// The icon source for the file that was picked. One in Windows' own form,
/// `<path>,<number>`, means that icon inside it.
pub(super) fn source(file: &str) -> String {
    let (path, index) = match file.rsplit_once(',').map(|(p, i)| (p, i.trim().parse::<i32>())) {
        Some((path, Ok(i))) => (path, Some(i)),
        _ => (file, None),
    };
    let ending = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match index {
        _ if is_picture(path) => icons::picture_source(path),
        Some(i) => icons::file_icon_source(path, i),
        None if ending == "ico" => icons::file_icon_source(path, 0),
        None => path.to_string(),
    }
}

/// `app_icons` as config.toml has it.
fn icons_toml(all: &BTreeMap<String, String>) -> String {
    let all: Vec<String> = all.iter().map(|(app, file)| format!("{} = {}", toml_string(app), toml_string(file))).collect();
    if all.is_empty() { "{}".into() } else { format!("{{ {} }}", all.join(", ")) }
}

fn pick() -> Result<String> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(&HSTRING::from(tr("Choose an icon")))?;
        let name = HSTRING::from(tr("Pictures and programs"));
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(name.as_ptr()), pszSpec: PATTERN }])?;
        // Fails too when it is closed without a choice.
        dialog.Show(None)?;
        let p = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(path)
    }
}

/// Asks for the icon of the app with the button `key`, on a thread of its own: the
/// dock goes on. The answer is an `AppEvent::DockIcon`.
pub(super) fn choose(key: String, tx: &EventSender) {
    static UP: AtomicBool = AtomicBool::new(false);
    if UP.swap(true, Ordering::Relaxed) {
        return;
    }
    let tx = tx.clone();
    let spawned = std::thread::Builder::new().name("choose-icon".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        if let Ok(path) = pick()
            && !path.is_empty()
        {
            tx.send(AppEvent::DockIcon { key, path: kept(path) });
        }
        UP.store(false, Ordering::Relaxed);
    });
    if let Err(e) = spawned {
        UP.store(false, Ordering::Relaxed);
        log::debug(&format!("the dialog for an icon failed: {e}"));
    }
}

/// The icon chosen for the button `key`, also under the key it had before its app
/// updated itself.
fn chosen<'a>(all: &'a BTreeMap<String, String>, key: &str) -> Option<&'a String> {
    all.get(key).or_else(|| all.iter().find(|(k, _)| same_button(k, key)).map(|(_, file)| file))
}

impl Host {
    /// The file with the icon somebody chose for the app with the button `key`.
    pub(super) fn own_icon(&self, key: &str) -> Option<&String> {
        chosen(&self.cfg.app_icons, key)
    }

    /// `path` was picked for the app with the button `key`.
    pub(super) fn on_own_icon(&mut self, key: &str, path: &str) {
        self.cfg.app_icons.retain(|k, _| !same_button(k, key));
        self.cfg.app_icons.insert(key.to_string(), path.to_string());
        self.keep_icons();
    }

    /// The app has the icon again it comes with.
    pub(super) fn forget_icon(&mut self, key: &str) {
        if self.own_icon(key).is_some() {
            self.cfg.app_icons.retain(|k, _| !same_button(k, key));
            self.keep_icons();
        }
    }

    fn keep_icons(&mut self) {
        self.save("app_icons", &icons_toml(&self.cfg.app_icons));
        self.redraw_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_programs_and_numbered_icons_are_told_apart() {
        assert_eq!(source(r"C:\a\cat.PNG"), icons::picture_source(r"C:\a\cat.PNG"));
        assert_eq!(source(r"C:\a\cat, 2.png"), icons::picture_source(r"C:\a\cat, 2.png"), "a comma in its name");
        assert_eq!(source(r"C:\a\cat.ico"), icons::file_icon_source(r"C:\a\cat.ico", 0));
        assert_eq!(source(r"C:\Windows\System32\shell32.dll,-16"), icons::file_icon_source(r"C:\Windows\System32\shell32.dll", -16));
        assert_eq!(source(r"C:\a\b.exe"), r"C:\a\b.exe", "as the shell shows it");
        assert_eq!(source(r"C:\a\b.lnk"), r"C:\a\b.lnk");
    }

    #[test]
    fn the_dock_reads_nothing_itself_that_could_hold_it_up() {
        assert!(is_light(true, true, Some(40_000)) && is_light(true, false, Some(90 << 20)), "a program's icon is a small part of it");
        assert!(!is_light(true, true, Some(12 << 20)), "a photo");
        assert!(!is_light(false, true, Some(40_000)) && !is_light(false, false, None), "on the network");
        assert!(is_light(true, true, None), "gone again: nothing to copy");
    }

    #[test]
    fn a_chosen_icon_stays_with_an_app_that_updates_itself() {
        let all = BTreeMap::from([(r"c:\zalo\zalo-26.12.10\zalo.exe".to_string(), "z.png".to_string()), ("chrome".into(), "c.png".into())]);
        assert_eq!(chosen(&all, r"c:\zalo\zalo-26.12.11\zalo.exe").map(String::as_str), Some("z.png"));
        assert_eq!(chosen(&all, "chrome").map(String::as_str), Some("c.png"));
        assert_eq!(chosen(&all, "firefox"), None);
    }

    #[test]
    fn chosen_icons_can_be_read_back_from_the_settings() {
        let read = |all: &BTreeMap<String, String>| {
            let text = crate::settings::edit::set_value("[taskbar]\nclock = false\n", "taskbar", "app_icons", &icons_toml(all));
            crate::config::parse(&text).unwrap().taskbar.app_icons
        };
        let mut all = BTreeMap::from([(r"c:\a\b.exe".to_string(), r"D:\My 'icons'\x.png".to_string()), ("chrome".into(), "E:\\\u{1F600}.ico".into())]);
        assert_eq!(read(&all), all);
        all.clear();
        assert_eq!(read(&all), all);
    }
}
