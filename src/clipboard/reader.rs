//! Reading what was copied away from the interface: a program may take its time
//! to hand it over, and a large picture takes a while to save and to make small.
//! The small pictures of what is in the list are made on a thread of their own,
//! so that no copy waits for them, and it is there only while the list is seen.
//! From Smooth (GPL-3.0-only), changed since.

use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

use super::imaging::{self, Look, Pixels};
use super::store::{MAX_IMAGE_BYTES, is_picture};
use super::watch::{self, Captured};
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::preview::content::elsewhere;
use crate::render::image::decode_pixels;
use crate::taskbar::jumplist::on_this_pc;
use crate::tools::capture::stem;
use crate::tools::convert::write_new;
use crate::tools::waiting;

/// A card's picture, and the one of the card that is looked at closely (px).
pub const SMALL_PX: u32 = 256;
pub const CLOSE_PX: u32 = 640;
/// A file's icon, where it has no picture.
const ICON_PX: i32 = 48;

/// One copy, read.
pub struct Clipped {
    pub content: Content,
    /// From a password manager, or marked as private.
    pub private: bool,
    /// The program it was copied in (file name), when known.
    pub app: Option<String>,
    /// It is a screenshot another program took.
    pub shot: bool,
}

pub enum Content {
    Text(String),
    Files(Vec<String>),
    /// Kept already, under this name in the pictures' folder: a list that
    /// doesn't want it has to delete it.
    Picture { file: String, look: Look },
}

/// What the reader has to say.
pub enum News {
    Copied(Clipped),
    /// The picture of item `id`; `close`: the large one. `None`: it has none.
    Picture { id: u64, close: bool, pixels: Option<Pixels> },
}

/// Never what is in it: this may be logged.
impl std::fmt::Debug for News {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            News::Copied(c) => f.debug_struct("Copied").field("private", &c.private).field("shot", &c.shot).finish_non_exhaustive(),
            News::Picture { id, .. } => f.debug_struct("Picture").field("id", id).finish_non_exhaustive(),
        }
    }
}

/// How to read what was just copied.
pub struct Rules {
    pub keep_private: bool,
    /// Programs whose copies aren't kept.
    pub skip: Vec<String>,
    /// Screenshots of tools that save theirs are wanted all the same.
    pub shots: bool,
    /// The folder of the pictures.
    pub images: PathBuf,
}

/// A picture that is wanted: of item `id`, `close` the large one, from `path`.
struct Wanted {
    id: u64,
    close: bool,
    path: PathBuf,
}

/// The threads; they end when this is dropped.
pub struct Reader {
    tx: EventSender,
    copies: Sender<Rules>,
    /// Started by the first picture that is asked for.
    pictures: Option<Sender<Wanted>>,
}

impl Reader {
    pub fn start(tx: EventSender) -> Option<Reader> {
        let to = tx.clone();
        let copies = begin("clipboard", move |copied| read_copies(copied, &to))?;
        Some(Reader { tx, copies, pictures: None })
    }

    pub fn copy(&self, r: Rules) {
        let _ = self.copies.send(r);
    }

    /// False: it can't be asked for just now.
    pub fn picture(&mut self, id: u64, close: bool, path: PathBuf) -> bool {
        if self.pictures.is_none() {
            let to = self.tx.clone();
            self.pictures = begin("clip-pictures", move |wanted| make_pictures(wanted, &to));
        }
        self.pictures.as_ref().is_some_and(|p| p.send(Wanted { id, close, path }).is_ok())
    }

    /// Nobody looks at the list any more.
    pub fn no_pictures(&mut self) {
        self.pictures = None;
    }
}

/// A thread with work sent to it, ready for the shell and for pictures.
fn begin<T: Send + 'static>(name: &str, work: impl FnOnce(&Receiver<T>) + Send + 'static) -> Option<Sender<T>> {
    let (send, sent) = channel();
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        work(&sent);
    });
    if let Err(e) = spawned {
        log::debug(&format!("{name} thread failed: {e}"));
        return None;
    }
    Some(send)
}

fn read_copies(copied: &Receiver<Rules>, tx: &EventSender) {
    let mut last = 0;
    while let Some(rules) = newest(copied) {
        if let Some(c) = read(&rules, &mut last) {
            tx.send(AppEvent::Clipped(Box::new(News::Copied(c))));
        }
    }
}

/// Waits for a copy. Of several in a row only the last is still there.
fn newest<T>(copied: &Receiver<T>) -> Option<T> {
    let first = copied.recv().ok()?;
    Some(copied.try_iter().last().unwrap_or(first))
}

fn make_pictures(wanted: &Receiver<Wanted>, tx: &EventSender) {
    for w in wanted {
        let pixels = picture_of(&w.path, if w.close { CLOSE_PX } else { SMALL_PX });
        tx.send(AppEvent::Clipped(Box::new(News::Picture { id: w.id, close: w.close, pixels })));
    }
}

fn read(ask: &Rules, last: &mut u32) -> Option<Clipped> {
    let c = watch::read(last, ask.keep_private, &ask.skip, ask.shots)?;
    // Text that is private is kept encrypted; a picture would be a file that
    // everybody can open.
    if c.private && matches!(c.content, Captured::Image(_)) {
        return None;
    }
    let shot = matches!(c.content, Captured::Image(_)) && waiting::is_shot(c.app.as_deref().unwrap_or_default(), waiting::since_snip());
    let content = match c.content {
        Captured::Text(t) => Content::Text(t),
        Captured::Files(f) => Content::Files(f),
        Captured::Image(bytes) => keep_picture(&bytes, shot, &ask.images)
            .inspect_err(|e| log::debug(&format!("clipboard image skipped: {e}")))
            .ok()?,
    };
    Some(Clipped { content, private: c.private, app: c.app, shot })
}

/// Saves a picture, under a name that says something wherever it is dragged to.
fn keep_picture(bytes: &[u8], shot: bool, images: &Path) -> Result<Content, String> {
    let png = imaging::to_png(bytes).map_err(|e| e.to_string())?;
    if png.len() > MAX_IMAGE_BYTES {
        return Err("too large".into());
    }
    let look = Look::at(&png, shot).map_err(|e| e.to_string())?;
    let path = write_new(images, &stem(if shot { "Screenshot" } else { "Picture" }), "png", &png).map_err(|e| e.to_string())?;
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Content::Picture { file, look })
}

/// Whether a picture file is read for its card: not one that is only in the
/// cloud, which would be fetched for that, nor a huge one, all of which would be
/// in memory.
fn worth_reading(attributes: u32, len: u64) -> bool {
    !elsewhere(attributes) && len <= MAX_IMAGE_BYTES as u64
}

/// A picture file itself, or what Windows shows for any other one.
fn picture_of(path: &Path, most: u32) -> Option<Pixels> {
    let name = path.to_string_lossy();
    // One on the network can take very long: its kind has to do.
    let reads = || on_this_pc(&name) && std::fs::metadata(path).is_ok_and(|m| worth_reading(m.file_attributes(), m.len()));
    if is_picture(&name)
        && reads()
        && let Some(p) = std::fs::read(path).ok().and_then(|b| decode_pixels(&b, most).ok())
    {
        return Some(p);
    }
    crate::taskbar::icon_helper::icon_pixels_aside(&name, ICON_PX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_last_of_several_copies_is_read() {
        let (send, sent) = channel();
        for n in 1..=3 {
            send.send(n).unwrap();
        }
        assert_eq!(newest(&sent), Some(3));
        send.send(4).unwrap();
        assert_eq!(newest(&sent), Some(4));
        drop(send);
        assert_eq!(newest(&sent), None, "the list is gone: the thread ends");
    }

    #[test]
    fn neither_a_huge_picture_nor_one_in_the_cloud_is_read_for_its_card() {
        use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS};
        let usual = FILE_ATTRIBUTE_ARCHIVE.0;
        assert!(worth_reading(usual, 4 << 20));
        assert!(!worth_reading(usual, 300 << 20));
        assert!(!worth_reading(usual | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0, 4 << 20) && !worth_reading(FILE_ATTRIBUTE_OFFLINE.0, 10));
    }

    #[test]
    fn a_picture_is_kept_under_a_name_that_says_what_it_is() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("np-clip-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dib = watch::dib_from_bgra(2, 1, &[0, 0, 255, 255, 0, 255, 0, 255]);
        let bmp = watch::bmp_from_dib(&dib).unwrap();
        let Ok(Content::Picture { file, look }) = keep_picture(&bmp, true, &dir) else { panic!("kept") };
        assert!(file.starts_with("Screenshot 2") && file.ends_with(".png"), "{file}");
        assert!(super::super::store::plain_name(&file) && dir.join(&file).exists());
        assert_eq!((look.size, look.large.is_some()), ((2, 1), true));
        // The same again in the same second: a name of its own, the same number.
        let Ok(Content::Picture { file: again, look: same }) = keep_picture(&bmp, false, &dir) else { panic!("kept") };
        assert!(again.starts_with("Picture 2") && same.hash == look.hash && same.large.is_none());
        assert!(keep_picture(b"nothing", false, &dir).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing is left of what can't be read");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
