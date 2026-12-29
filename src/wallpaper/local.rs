//! Wallpapers that are on this PC already: the folder chosen for them, the
//! pictures beside the one on the desktop, `Pictures\Wallpapers`, and those
//! that come with Windows. Only their names are read until the tab shows them.
//!
//! Where to look is from Smooth (GPL-3.0-only), changed since.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    FOLDERID_Pictures, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HSTRING, Result};

use super::desk::Slot;
use super::{in_ours, same_path};
use crate::config::Config;
use crate::i18n::tr;
use crate::log;
use crate::settings::edit::{save_key, toml_string};

/// The tab shows no more than this: a folder may hold thousands.
const MOST: usize = 40;
/// A larger file isn't read for its card.
const MOST_BYTES: u64 = 64 * 1024 * 1024;
const ENDINGS: [&str; 7] = ["jpg", "jpeg", "png", "bmp", "webp", "jxl", "jfif"];

/// Where to look, those that matter most first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    /// The person's own: the chosen folder and `Pictures\Wallpapers`.
    own: Vec<PathBuf>,
    /// Beside what the desktop shows now. Another once it shows something else.
    beside: Vec<PathBuf>,
    windows: Vec<PathBuf>,
}

impl Places {
    /// `chosen`: `[wallpapers] folder`. `ours`: where our own copies are.
    pub fn now(chosen: &str, slots: &[Slot], ours: &Path) -> Places {
        let pictures = crate::setup::install::known(&FOLDERID_Pictures).map(|p| p.join("Wallpapers"));
        let web = std::env::var_os("WINDIR").map(|w| Path::new(&w).join(r"Web\Wallpaper"));
        let mut windows: Vec<PathBuf> = web.iter().filter_map(|w| std::fs::read_dir(w).ok()).flatten().flatten().map(|d| d.path()).filter(|p| p.is_dir()).collect();
        windows.sort();
        Places { own: own(chosen, pictures), beside: beside(slots, ours), windows }
    }

    /// All pictures there, each once.
    pub fn pictures(&self) -> Vec<PathBuf> {
        listed(self.own.iter().chain(&self.beside).chain(&self.windows), pictures_in)
    }

    /// The pictures for one a day: the person's own, or if there are none, those
    /// of Windows. Not what lies beside today's one by chance.
    pub fn for_days(&self) -> Vec<PathBuf> {
        let own = listed(self.own.iter(), pictures_in);
        if own.is_empty() { listed(self.windows.iter(), pictures_in) } else { own }
    }

    /// Whether a picture will still be found when the desktop shows another.
    pub fn stays(&self, picture: &Path) -> bool {
        self.own.iter().chain(&self.windows).any(|d| picture.parent().is_some_and(|p| same_path(p, d))) && picture.is_file()
    }
}

fn own(chosen: &str, pictures: Option<PathBuf>) -> Vec<PathBuf> {
    let chosen = (!chosen.trim().is_empty()).then(|| PathBuf::from(chosen.trim()));
    chosen.into_iter().chain(pictures).collect()
}

/// The folders of what the desktop shows. Neither ours nor the one where Windows
/// keeps its copy.
fn beside(slots: &[Slot], ours: &Path) -> Vec<PathBuf> {
    let folder = |s: &Slot| {
        let p = Path::new(&s.path);
        let d = p.parent().filter(|_| !s.path.is_empty() && !in_ours(p, ours))?;
        (d.file_name().is_some_and(|n| !n.eq_ignore_ascii_case("Themes"))).then(|| d.to_path_buf())
    };
    slots.iter().filter_map(folder).collect()
}

/// The pictures of some folders, in their order, each once and not too many.
fn listed<'a>(folders: impl Iterator<Item = &'a PathBuf>, read: impl Fn(&Path) -> Vec<PathBuf>) -> Vec<PathBuf> {
    let mut seen: Vec<&PathBuf> = Vec::new();
    let mut out: Vec<PathBuf> = Vec::new();
    for d in folders {
        if out.len() >= MOST {
            break;
        }
        if !seen.iter().any(|s| same_path(s, d)) {
            seen.push(d);
            out.extend(read(d));
        }
    }
    out.truncate(MOST);
    out
}

fn is_picture(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| ENDINGS.iter().any(|k| k.eq_ignore_ascii_case(e)))
}

/// Whether a file is really here: one that is only in the cloud would be
/// fetched just to be looked at.
fn is_here(attributes: u32) -> bool {
    let away = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_HIDDEN.0;
    attributes & away == 0
}

fn pictures_in(folder: &Path) -> Vec<PathBuf> {
    let there = |f: &std::fs::DirEntry| f.metadata().is_ok_and(|m| m.is_file() && is_here(m.file_attributes()) && m.len() <= MOST_BYTES);
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().filter(|f| is_picture(&f.path()) && there(f));
    let mut all: Vec<PathBuf> = files.map(|f| f.path()).collect();
    all.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    all
}

/// Which of `n` pictures a day has: another one every day, all of them in turn.
pub fn of_day(day: i64, n: usize) -> Option<usize> {
    let n = i64::try_from(n).ok().filter(|n| *n > 0)?;
    Some(day.rem_euclid(n) as usize)
}

/// Windows' dialog for the folder is up.
static CHOOSING: AtomicBool = AtomicBool::new(false);

pub fn choosing() -> bool {
    CHOOSING.load(Ordering::Relaxed)
}

/// Asks for the folder in Windows' own dialog, on a thread of its own, and
/// keeps it in the settings; everybody hears of it as of any change there.
pub fn choose_folder(now: &str) {
    if CHOOSING.swap(true, Ordering::Relaxed) {
        return;
    }
    let now = now.to_string();
    let spawned = std::thread::Builder::new().name("choose-folder".into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        if let Ok(path) = pick(&now)
            && let Err(e) = keep_folder(&path)
        {
            log::debug(&format!("the wallpapers' folder wasn't saved: {e}"));
        }
        CHOOSING.store(false, Ordering::Relaxed);
    });
    if let Err(e) = spawned {
        CHOOSING.store(false, Ordering::Relaxed);
        log::debug(&format!("folder dialog thread failed: {e}"));
    }
}

/// `""`: none any more.
pub fn keep_folder(path: &str) -> std::result::Result<Config, crate::settings::edit::SaveError> {
    save_key("wallpapers", "folder", &toml_string(path))
}

fn pick(now: &str) -> Result<String> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(&HSTRING::from(tr("Folder with your wallpapers")))?;
        if !now.is_empty()
            && let Ok(at) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(now), None)
        {
            let _ = dialog.SetFolder(&at);
        }
        // Fails too when it is closed without a choice.
        dialog.Show(None)?;
        let p = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(path: &str) -> Slot {
        Slot { screen: "A".into(), path: path.into() }
    }

    fn paths(all: &[&str]) -> Vec<PathBuf> {
        all.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn the_chosen_folder_comes_first_and_ours_never() {
        let pictures = Some(PathBuf::from(r"C:\P\Wallpapers"));
        assert_eq!(own(r" D:\Mine ", pictures.clone()), paths(&[r"D:\Mine", r"C:\P\Wallpapers"]));
        assert_eq!(own("  ", pictures), paths(&[r"C:\P\Wallpapers"]));
        let ours = Path::new(r"E:\App\data\wallpapers");
        let desk = [slot(r"D:\Trip\a.jpg"), slot(""), slot(r"E:\App\data\wallpapers\ps-7_1920x1080.jpg"), slot(r"C:\U\AppData\Roaming\Microsoft\Windows\Themes\TranscodedWallpaper")];
        assert_eq!(beside(&desk, ours), paths(&[r"D:\Trip"]));
    }

    #[test]
    fn each_folder_counts_once_and_not_all_of_a_large_one() {
        let read = |d: &Path| match d.to_str() {
            Some(r"D:\Many") => (0..500).map(|i| d.join(format!("{i:03}.jpg"))).collect(),
            _ => vec![d.join("a.jpg"), d.join("b.png")],
        };
        let of = |all: &[&str]| listed(paths(all).iter(), read);
        assert_eq!(of(&[r"D:\A", r"d:\a", r"D:\B"]), paths(&[r"D:\A\a.jpg", r"D:\A\b.png", r"D:\B\a.jpg", r"D:\B\b.png"]));
        assert_eq!((of(&[r"D:\Many", r"D:\A"]).len(), of(&[r"D:\A", r"D:\Many"]).len(), of(&[]).len()), (MOST, MOST, 0));
    }

    #[test]
    fn only_pictures_that_are_here_are_listed() {
        let d = std::env::temp_dir().join(format!("np-walls-{}", std::process::id()));
        std::fs::create_dir_all(d.join("inner.jpg")).unwrap();
        for f in ["b.JPG", "a.png", "notes.txt", "c.webp", "jpg"] {
            std::fs::write(d.join(f), "x").unwrap();
        }
        let names: Vec<String> = pictures_in(&d).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let places = Places { own: vec![d.clone()], ..Default::default() };
        let (stays, gone) = (places.stays(&d.join("a.png")), places.stays(&d.join("z.png")));
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(names, ["a.png", "b.JPG", "c.webp"]);
        assert!(stays && !gone && !places.stays(Path::new(r"D:\other\a.png")));
        assert!(pictures_in(Path::new(r"D:\no such folder")).is_empty());
        // Only in the cloud: showing it would fetch it.
        assert!(is_here(0x20) && !is_here(0x20 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0) && !is_here(FILE_ATTRIBUTE_OFFLINE.0));
    }

    #[test]
    fn every_day_has_another_picture_until_all_had_their_turn() {
        let week: Vec<usize> = (20_000..20_004).filter_map(|d| of_day(d, 3)).collect();
        assert_eq!(week[0], week[3]);
        assert!((0..3).all(|i| week.contains(&i)));
        assert_eq!((of_day(5, 0), of_day(-1, 3)), (None, Some(2)));
    }
}
