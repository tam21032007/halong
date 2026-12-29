//! Screenshots other tools save: Windows' Snipping Tool and Win+Print Screen
//! put theirs into the Screenshots folder, copied or not. A thread waits for
//! Windows to say that something came there; it looks at nothing else.

use std::cell::RefCell;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{FILE_NOTIFY_CHANGE_FILE_NAME, FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject};
use windows::core::HSTRING;

use super::capture::{folder, is_own};
use super::News;
use crate::clipboard::imaging::Look;
use crate::clipboard::store::{MAX_IMAGE_BYTES, is_picture};
use crate::events::{AppEvent, EventSender};
use crate::log;

/// A screenshot another tool has saved.
pub struct Found {
    pub file: PathBuf,
    pub look: Look,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Found {:?}", self.look.size)
    }
}

/// A file is given this long to be written (ms), and looked at so often.
const SETTLE_MS: u32 = 500;
const TRIES: u32 = 6;
/// One older than this was moved here, or came from another PC.
const FRESH: Duration = Duration::from_secs(10);
/// How many of those told about are remembered.
const KNOWN: usize = 16;

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// Watches the folder from now on, or stops (on the UI thread; asked again
/// after every change of the settings).
pub fn watch(on: bool, tx: &EventSender) {
    let going = WATCH.with_borrow(|w| w.as_ref().is_some_and(|w| w.thread.as_ref().is_some_and(|t| !t.is_finished())));
    if on == going {
        return;
    }
    stop();
    if on {
        match Watch::start(tx.clone()) {
            Ok(w) => WATCH.set(Some(w)),
            Err(e) => log::debug(&format!("watching for screenshots failed: {e}")),
        }
    }
}

/// Ends the thread, before the app does.
pub fn stop() {
    drop(WATCH.take());
}

struct Event(HANDLE);

// SAFETY: a handle may be used from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct Watch {
    stop: Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    fn start(tx: EventSender) -> Result<Watch, String> {
        // Stays set: the thread asks for it in several places.
        let stop = Arc::new(Event(unsafe { CreateEventW(None, true, false, None) }.map_err(|e| e.to_string())?));
        let ends = stop.clone();
        let thread = std::thread::Builder::new().name("screenshots".into()).spawn(move || run(&ends, &folder(), &tx)).map_err(|e| e.to_string())?;
        Ok(Watch { stop, thread: Some(thread) })
    }
}

/// How long its end is waited for, in ms: a file on a slow drive may hold it up,
/// and nothing hangs on it.
const END_MS: u32 = 200;

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop.0);
        }
        if let Some(t) = self.thread.take() {
            unsafe { WaitForSingleObject(HANDLE(t.as_raw_handle()), END_MS) };
        }
    }
}

fn run(stop: &Event, dir: &Path, tx: &EventSender) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let changes = match FindFirstChangeNotificationW(&HSTRING::from(dir), false, FILE_NOTIFY_CHANGE_FILE_NAME) {
            Ok(h) => h,
            // Windows makes the folder with the first screenshot it saves.
            Err(e) => return log::debug(&format!("the Screenshots folder can't be watched: {e}")),
        };
        let mut known: Vec<PathBuf> = Vec::new();
        while WaitForMultipleObjects(&[stop.0, changes], false, INFINITE).0 == WAIT_OBJECT_0.0 + 1 {
            if ended(stop, SETTLE_MS) {
                break;
            }
            for file in fresh(list(dir), SystemTime::now()) {
                if known.contains(&file) {
                    continue;
                }
                known.push(file.clone());
                if known.len() > KNOWN {
                    known.remove(0);
                }
                if let Some(look) = look_at(&file, stop) {
                    tx.send(AppEvent::Tool(News::Seen(Box::new(Found { file, look }))));
                }
            }
            if FindNextChangeNotification(changes).is_err() {
                break;
            }
        }
        let _ = FindCloseChangeNotification(changes);
    }
}

/// Waits; whether it is to end.
fn ended(stop: &Event, ms: u32) -> bool {
    unsafe { WaitForSingleObject(stop.0, ms) == WAIT_OBJECT_0 }
}

fn list(dir: &Path) -> Vec<(PathBuf, SystemTime)> {
    let all = std::fs::read_dir(dir).into_iter().flatten().flatten();
    all.filter_map(|e| Some((e.path(), e.metadata().ok()?.modified().ok()?))).collect()
}

/// The pictures among `files` that were made just now, the oldest first.
fn fresh(files: Vec<(PathBuf, SystemTime)>, now: SystemTime) -> Vec<PathBuf> {
    // The clock may have been set, or the drive counts in whole seconds.
    let age = |t: &SystemTime| now.duration_since(*t).unwrap_or_default();
    let mut new: Vec<_> = files.into_iter().filter(|(p, t)| age(t) < FRESH && is_picture(&p.to_string_lossy())).collect();
    new.sort_by_key(|(_, t)| *t);
    new.into_iter().map(|(p, _)| p).collect()
}

/// `None` for one of ours, and for one that can't be read.
fn look_at(file: &Path, stop: &Event) -> Option<Look> {
    for _ in 0..TRIES {
        if is_own(file) {
            return None;
        }
        let read = std::fs::read(file).ok().filter(|b| b.len() <= MAX_IMAGE_BYTES).and_then(|b| Look::at(&b, true).ok());
        // Asked again: we say so only once ours is written.
        if is_own(file) {
            return None;
        }
        if read.is_some() {
            return read;
        }
        if ended(stop, SETTLE_MS) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_made_just_now_count() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let ago = |s| now - Duration::from_secs(s);
        let files = vec![
            (PathBuf::from("second.png"), ago(1)),
            (PathBuf::from("first.PNG"), ago(4)),
            (PathBuf::from("moved here.png"), ago(4000)),
            (PathBuf::from("notes.txt"), ago(1)),
            (PathBuf::from("ahead.jpg"), now + Duration::from_secs(1)),
        ];
        assert_eq!(fresh(files, now), [PathBuf::from("first.PNG"), PathBuf::from("second.png"), PathBuf::from("ahead.jpg")]);
    }

    #[test]
    fn a_screenshot_that_is_saved_is_told_once_and_ours_never() {
        use crate::clipboard::{imaging, watch as clip};
        use windows::Win32::Foundation::HWND;
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let dir = std::env::temp_dir().join(format!("np-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = imaging::to_png(&clip::bmp_from_dib(&clip::dib_from_bgra(2, 1, &[1, 2, 3, 255, 4, 5, 6, 255])).unwrap()).unwrap();
        // No window: only the channel is used.
        let (tx, rx) = EventSender::new(HWND::default());
        let stop = Arc::new(Event(unsafe { CreateEventW(None, true, false, None) }.unwrap()));
        let (ends, folder) = (stop.clone(), dir.clone());
        let t = std::thread::spawn(move || run(&ends, &folder, &tx));
        std::thread::sleep(Duration::from_millis(300));
        super::super::capture::note_own(&dir.join("ours.png"));
        std::fs::write(dir.join("ours.png"), &png).unwrap();
        std::fs::write(dir.join("theirs.png"), &png).unwrap();
        let first = rx.recv_timeout(Duration::from_secs(20)).expect("told");
        assert!(matches!(&first, AppEvent::Tool(News::Seen(f)) if f.file == dir.join("theirs.png") && f.look.size == (2, 1)));
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(1200)).is_err(), "nothing else");
        unsafe { SetEvent(stop.0) }.unwrap();
        t.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
