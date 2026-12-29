//! Tells a program made with Electron which of its notifications was clicked, so
//! that it goes to the chat that one is about, as it does from Windows' own
//! banner. Such a program writes nothing about clicks into its notifications: it
//! goes by the name (the tag) it gave each, and Windows calls a class of its own
//! with that. The class is found by the program's id, never by anything the
//! notification says, and only one that Electron has registered is called; the
//! name is all it gets. Everything else is opened as before.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::path::Path;
use std::time::{Duration, Instant};

use smooth_core::toast;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoAllowSetForegroundWindow, CoCreateInstance};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::{IShellItem2, SHCreateItemFromParsingName};
use windows::core::{GUID, HSTRING, w};

use super::senders;
use super::store::Key;
use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::search::running;
use crate::taskbar::pins;

/// What a shortcut says about its program: the id, and the class for clicks
/// (`PKEY_AppUserModel_ID` and `PKEY_AppUserModel_ToastActivatorCLSID`).
const ID: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 5 };
const LISTENS: PROPERTYKEY = PROPERTYKEY { fmtid: APP_USER_MODEL, pid: 26 };
const APP_USER_MODEL: GUID = GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3);
/// What Electron calls each such class it registers.
const ELECTRON: &str = "Electron Notification Activator";
/// The Start menus' folders, that of the person and that of the PC: a desktop
/// program names its class in its shortcut.
const START_MENUS: [&str; 2] = ["{A77F5D77-2E2B-44C3-A6A2-ABA601054A51}", "{0139D44E-6AFE-49F2-8690-3DAFCAE6FFB8}"];
/// So deep, and so many files, are looked through there at most.
const DEEP: u32 = 4;
const MOST_FILES: usize = 3000;
/// A shortcut is much smaller.
const MOST_BYTES: u64 = 256 * 1024;
/// Later than this the person is busy with something else: nothing is opened any
/// more that comes to the front unasked.
const SOON: Duration = Duration::from_secs(5);


/// A click on a notification that has a name.
#[derive(Clone, Debug, PartialEq)]
pub struct Click {
    pub key: Key,
    /// Its program: the id, and what that calls itself.
    pub aumid: String,
    pub app: String,
    pub tag: String,
}

/// Whether the program has the click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Handed {
    Yes,
    /// For certain it hasn't: it is opened as any other.
    No,
    /// It may have it, or it is too late: nothing more is done.
    Unknown,
}

/// Passes the click on, on a thread of its own: a program that isn't there yet is
/// started by it. The answer comes as `AppEvent::NotificationTold`. On the UI
/// thread, where the icons by the clock are.
pub fn click(c: Click, tx: EventSender) {
    let (key, back) = (c.key, tx.clone());
    // As they are now: one that is only being started has none, and isn't clicked.
    let icons = crate::taskbar::tray_apps();
    let started = running::launch_in_background(move || {
        let (since, mut told) = (Instant::now(), None);
        let handed = hand(&c.tag, || class_of(&c.aumid), called, |class, words| {
            told = Some(*class);
            tell(class, &c.aumid, words)
        });
        tx.send(AppEvent::NotificationTold { key, handed: in_time(handed, since.elapsed()) });
        if handed == Handed::Yes {
            let program = told.and_then(|class| program(&class));
            running::see_it_come(&c.aumid, &c.app, program, &|exe, double| icons.click(exe, double));
        }
    });
    if !started {
        back.send(AppEvent::NotificationTold { key, handed: Handed::No });
    }
}


fn in_time(handed: Handed, took: Duration) -> Handed {
    if handed == Handed::No && took >= SOON { Handed::Unknown } else { handed }
}

/// `class`: which one hears of clicks on the program's notifications; `called`:
/// what that calls itself; `tell` tells it these words.
fn hand(tag: &str, class: impl FnOnce() -> Option<GUID>, called: impl FnOnce(&GUID) -> Option<String>, tell: impl FnOnce(&GUID, &str) -> Handed) -> Handed {
    let Some(words) = toast::tag_words(tag) else { return Handed::No };
    match class().filter(|c| called(c).as_deref() == Some(ELECTRON)) {
        Some(class) => tell(&class, &words),
        None => Handed::No,
    }
}

/// What the class calls itself where Electron registers it.
fn called(class: &GUID) -> Option<String> {
    senders::text(HKEY_CURRENT_USER, &format!(r"Software\Classes\CLSID\{{{class:?}}}"), w!(""))
}

/// The program that hears of clicks for this class. Its shortcut often names only
/// what updates it (Discord, Slack), and by that its icon isn't found. The file is
/// compared with those that run, never started.
fn program(class: &GUID) -> Option<String> {
    let line = senders::text(HKEY_CURRENT_USER, &format!(r"Software\Classes\CLSID\{{{class:?}}}\LocalServer32"), w!(""))?;
    file_in(&line)
}

/// The file at the start of a registered command line, with its quotes or without.
fn file_in(line: &str) -> Option<String> {
    let line = line.trim();
    let file = match line.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => &line[..line.to_ascii_lowercase().find(".exe")? + 4],
    };
    (senders::on_a_drive(file) && file.to_ascii_lowercase().ends_with(".exe")).then(|| file.to_string())
}

/// The class the program `id` names for clicks: in the registry, or in its
/// shortcut in Start. One from a package isn't registered by Electron.
fn class_of(id: &str) -> Option<GUID> {
    if !pins::valid_app_id(id) || id.contains('!') {
        return None;
    }
    let named = senders::registered(id, w!("CustomActivator")).and_then(|c| guid(&c));
    named.or_else(|| {
        let mut left = MOST_FILES;
        START_MENUS.iter().filter_map(|f| pins::known_folder(f)).find_map(|f| in_shortcuts(Path::new(&f), id, DEEP, &mut left))
    })
}

fn in_shortcuts(at: &Path, id: &str, deep: u32, left: &mut usize) -> Option<GUID> {
    let mut folders = Vec::new();
    for f in std::fs::read_dir(at).ok()?.flatten() {
        *left = left.checked_sub(1)?;
        let (path, kind) = (f.path(), f.file_type().ok());
        if kind.is_some_and(|k| k.is_dir()) {
            folders.push(path);
        } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            && let Some(class) = in_shortcut(&path, id)
        {
            return Some(class);
        }
    }
    let deep = deep.checked_sub(1)?;
    folders.iter().find_map(|f| in_shortcuts(f, id, deep, left))
}

fn in_shortcut(link: &Path, id: &str) -> Option<GUID> {
    // The shell takes its time with each, and most don't have the id in them.
    let small = std::fs::metadata(link).is_ok_and(|m| m.len() <= MOST_BYTES);
    if !small || !holds(&std::fs::read(link).ok()?, id) {
        return None;
    }
    let link = link.to_str()?;
    if pins::property(link, &ID) != id {
        return None;
    }
    unsafe {
        let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(link), None).ok()?;
        item.GetCLSID(&LISTENS).ok()
    }
}

/// Whether a shortcut's bytes have this text in them, as Windows writes it.
fn holds(bytes: &[u8], text: &str) -> bool {
    let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    !text.is_empty() && bytes.windows(text.len()).any(|b| b == text)
}

/// Written with or without the braces around it.
fn guid(s: &str) -> Option<GUID> {
    let s = s.trim();
    let bare = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(s);
    let digits: String = bare.split('-').collect();
    let fine = bare.len() == 36 && digits.len() == 32 && digits.bytes().all(|b| b.is_ascii_hexdigit());
    fine.then(|| u128::from_str_radix(&digits, 16).ok()).flatten().map(GUID::from_u128)
}

fn tell(class: &GUID, aumid: &str, words: &str) -> Handed {
    unsafe {
        let who: INotificationActivationCallback = match CoCreateInstance(class, None, CLSCTX_LOCAL_SERVER) {
            Ok(who) => who,
            Err(e) => {
                log::debug(&format!("nobody hears of a click on a notification: {:?}", e.code()));
                return Handed::No;
            }
        };
        // It may come to the front, as this was clicked.
        let _ = CoAllowSetForegroundWindow(&who, None);
        match who.Activate(&HSTRING::from(aumid), &HSTRING::from(words), &[]) {
            Ok(()) => Handed::Yes,
            Err(e) => {
                // Only the number: the words can be the program's own.
                log::debug(&format!("a click on a notification may not have arrived: {:?}", e.code()));
                Handed::Unknown
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::sync::mpsc::{Sender, channel};

    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl, REGCLS_MULTIPLEUSE};
    use windows::Win32::UI::Notifications::{INotificationActivationCallback_Impl, NOTIFICATION_USER_INPUT_DATA};
    use windows::core::{BOOL, IUnknown, Interface, PCWSTR, Ref, Result, implement};

    use super::*;

    const CLASS: GUID = GUID::from_u128(0x3f0c1a52_7d6e_4b1c_9a57_52c1d90e6b11);

    #[test]
    fn only_an_eligible_electron_tag_is_forwarded() {
        // What the program is told, if anything: its class, and what that calls itself.
        let told = |tag: &str, class: Option<GUID>, name: Option<&str>| {
            let heard = RefCell::new(Vec::new());
            let handed = hand(tag, || class, |_| name.map(String::from), |c, words| {
                heard.borrow_mut().push((*c, words.to_string()));
                Handed::Yes
            });
            assert_eq!(handed, if heard.borrow().is_empty() { Handed::No } else { Handed::Yes });
            heard.take()
        };
        assert_eq!(told("8412", Some(CLASS), Some(ELECTRON)), [(CLASS, "type=click&tag=8412".to_string())]);
        for (tag, class, name) in [
            ("", Some(CLASS), Some(ELECTRON)),
            ("8412&type=action", Some(CLASS), Some(ELECTRON)),
            ("a=b", Some(CLASS), Some(ELECTRON)),
            ("8412\0", Some(CLASS), Some(ELECTRON)),
            // No class for this program, or one of another kind.
            ("8412", None, Some(ELECTRON)),
            ("8412", Some(CLASS), None),
            ("8412", Some(CLASS), Some("Some Activator")),
            ("8412", Some(CLASS), Some("electron notification activator")),
        ] {
            assert_eq!(told(tag, class, name), [], "{tag:?} {name:?}");
        }
    }

    #[test]
    fn a_program_that_took_too_long_isnt_opened_once_more() {
        assert_eq!(in_time(Handed::No, Duration::from_millis(40)), Handed::No);
        assert_eq!(in_time(Handed::No, SOON), Handed::Unknown);
        assert_eq!(in_time(Handed::Yes, SOON), Handed::Yes);
    }

    #[test]
    fn a_class_is_read_with_or_without_its_braces() {
        let text = "3f0c1a52-7d6e-4b1c-9a57-52c1d90e6b11";
        assert_eq!((guid(text), guid(&format!(" {{{}}} ", text.to_uppercase()))), (Some(CLASS), Some(CLASS)));
        for bad in ["", "{}", "1", &text[1..], "3f0c1a52-7d6e-4b1c-9a57-52c1d90e6b1g", "+f0c1a52-7d6e-4b1c-9a57-52c1d90e6b11"] {
            assert_eq!(guid(bad), None, "{bad}");
        }
        // As it stands in the path that is asked.
        assert_eq!(format!("{CLASS:?}").to_lowercase(), text);
    }

    #[test]
    fn the_program_is_read_from_what_it_registered() {
        let chat = r"C:\Users\Test User\Chat\app-1.2\Chat.exe";
        for line in [chat.to_string(), format!("\"{chat}\""), format!(" \"{chat}\" --hidden"), format!("{chat} -Embedding")] {
            assert_eq!(file_in(&line).as_deref(), Some(chat), "{line}");
        }
        for bad in ["", "\"", "\"C:\\a.exe", "chat.exe", r"\\server\chat.exe", r"C:\chat.dll", "\"C:\\chat.dll\" a.exe"] {
            assert_eq!(file_in(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_shortcut_without_the_id_isnt_looked_at_closely() {
        let link: Vec<u8> = [vec![1, 2, 3], "com.example.chat".encode_utf16().flat_map(u16::to_le_bytes).collect(), vec![0, 0]].concat();
        assert!(holds(&link, "com.example.chat") && !holds(&link, "com.example.mail") && !holds(&link, "") && !holds(&[], "a"));
        assert_eq!(class_of("Maker.App_8wekyb3d8bbwe!Main"), None, "a package's own");
        assert_eq!((class_of(""), class_of("a\"b")), (None, None));
    }

    #[test]
    fn made_up_shortcuts_name_no_class_and_the_search_ends() {
        let dir = std::env::temp_dir().join(format!("np-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let deepest = (0..8).fold(dir.clone(), |d, i| d.join(format!("d{i}")));
        std::fs::create_dir_all(&deepest).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join(format!("{i}.lnk")), "no shortcut").unwrap();
        }
        let mut left = 100;
        assert_eq!(in_shortcuts(&dir, "com.example.chat", DEEP, &mut left), None);
        assert_eq!(left, 100 - 5 - 1 - DEEP as usize, "no deeper than that");
        let mut left = 3;
        assert_eq!(in_shortcuts(&dir, "com.example.chat", DEEP, &mut left), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Stands for a program that hears of clicks.
    #[implement(INotificationActivationCallback)]
    struct Ear(Sender<(String, String)>);

    impl INotificationActivationCallback_Impl for Ear_Impl {
        fn Activate(&self, app: &PCWSTR, words: &PCWSTR, _: *const NOTIFICATION_USER_INPUT_DATA, _: u32) -> Result<()> {
            let _ = unsafe { self.0.send((app.to_string()?, words.to_string()?)) };
            Ok(())
        }
    }

    #[implement(IClassFactory)]
    struct Door(Sender<(String, String)>);

    impl IClassFactory_Impl for Door_Impl {
        fn CreateInstance(&self, _: Ref<IUnknown>, iid: *const GUID, out: *mut *mut c_void) -> Result<()> {
            let ear: INotificationActivationCallback = Ear(self.0.clone()).into();
            unsafe { ear.query(iid, out).ok() }
        }

        fn LockServer(&self, _: BOOL) -> Result<()> {
            Ok(())
        }
    }

    #[test]
    fn the_program_hears_which_one_was_clicked() {
        // A class only this test knows, for as long as it runs; nothing is written
        // to the registry.
        let class = GUID::from_u128(CLASS.to_u128() ^ u128::from(std::process::id()));
        let (tx, rx) = channel();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            assert_eq!(tell(&class, "Some.App", "type=click&tag=7"), Handed::No, "nobody listens yet");
            let door: IClassFactory = Door(tx).into();
            let open = CoRegisterClassObject(&class, &door, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE).unwrap();
            assert_eq!(tell(&class, "Some.App", "type=click&tag=7"), Handed::Yes);
            CoRevokeClassObject(open).unwrap();
        }
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [("Some.App".to_string(), "type=click&tag=7".to_string())]);
    }
}
