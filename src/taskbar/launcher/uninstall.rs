//! Taking an app off this PC, after a question (`mod.rs` asks it): a Store app
//! by Windows itself, a game by Steam, anything else by its own uninstaller.
//! Which of them belongs to an app is worked out in `smooth_core::removal`, and
//! in doubt it is none: then Windows' own list opens, as before.
//!
//! From Smooth (GPL-3.0-only), changed since.

use smooth_core::removal::{self, Entries, Entry, Remove};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::Packaging::Appx::{GetStagedPackageOrigin, PackageOrigin, PackageOrigin_Inbox};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::core::{GUID, HSTRING};

use crate::events::{AppEvent, EventSender};
use crate::search::{News, registry, steam};
use crate::taskbar::pins::{self, PinTarget};

/// Windows' list of everything that can be uninstalled.
pub const PAGE: &str = "ms-settings:appsfeatures";
/// The full name of the package an app of the Store is in.
const PACKAGE_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 21 };
/// An uninstaller asks questions and starts others to do the work: it is looked
/// after this often, and after ten minutes nobody waits any more.
#[cfg(not(test))]
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
#[cfg(not(test))]
const LOOKS: usize = 300;

const LISTS: [(HKEY, &str); 3] = [
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
    (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
];

/// Finds out how the app `entry` is taken off, and tells the dock.
pub fn ask(entry: String, name: String, tx: EventSender) {
    crate::search::running::launch_in_background(move || {
        let how = how(&entry, &name);
        tx.send(AppEvent::DockSearch(News::Removal { entry, name, how }));
    });
}

/// How the app `entry`, called `name`, is taken off this PC. Reads the registry:
/// not on the UI thread, and with COM started.
fn how(entry: &str, name: &str) -> Remove {
    if let Some(number) = steam::game_of(entry) {
        return Remove::Steam(number.into());
    }
    if let PinTarget::App(id) = pins::pin_target(entry)
        && id.contains('!')
    {
        return package(pins::property(entry, &PACKAGE_NAME));
    }
    let (program, args) = match pins::pin_target(entry) {
        PinTarget::Path(p) if !p.to_lowercase().ends_with(".lnk") => (p, String::new()),
        _ => pins::behind(entry),
    };
    let windows = std::env::var("SystemRoot").unwrap_or_default();
    match Entries::new(entries()).find(name, own_program(&program, &args, &windows)) {
        Some(e) => Remove::Entry(e.clone()),
        None => Remove::List,
    }
}

/// The program an app can be recognised by. A shortcut that hands something to a
/// program (a prepared command prompt, a page as an app) only borrows it, and so
/// does whatever starts a part of Windows: they go by their name alone.
fn own_program<'a>(program: &'a str, args: &str, windows: &str) -> &'a str {
    let inside = |dir: &str| !dir.is_empty() && program.to_lowercase().strip_prefix(&dir.to_lowercase()).is_some_and(|r| r.starts_with('\\'));
    if program.get(1..3) != Some(":\\") || !args.trim().is_empty() || inside(windows) { "" } else { program }
}

fn package(full: String) -> Remove {
    // Windows says no to these, although they come from the Store.
    let needed = ["Microsoft.SecHealthUI_", "Microsoft.DesktopAppInstaller_"].iter().any(|n| full.starts_with(n));
    let mut from = PackageOrigin::default();
    // SAFETY: Windows fills in the number it is given.
    let known = !full.is_empty() && unsafe { GetStagedPackageOrigin(&HSTRING::from(&full), &mut from) }.is_ok();
    if known && !needed && from != PackageOrigin_Inbox { Remove::Package(full) } else { Remove::List }
}

/// What "Installed apps" in Windows' settings lists, except packages.
fn entries() -> Vec<Entry> {
    let mut out = Vec::new();
    for (n, (root, list)) in LISTS.into_iter().enumerate() {
        for key in registry::keys(root, list) {
            let at = format!("{list}\\{key}");
            let text = |v| registry::text(root, &at, v).unwrap_or_default();
            let on = |v| registry::number(root, &at, v) == Some(1);
            let name = text("DisplayName");
            if name.is_empty() || on("SystemComponent") || on("NoRemove") || !text("ParentKeyName").is_empty() {
                continue;
            }
            let mut command = removal::msi(&text("UninstallString"));
            if command.is_empty() && on("WindowsInstaller") {
                command = format!("MsiExec.exe /X{key}");
            }
            if !command.is_empty() {
                out.push(Entry { key: format!("{n}{key}"), name, place: text("InstallLocation"), icon: text("DisplayIcon"), command });
            }
        }
    }
    out
}

/// What to ask about: what goes may be more than the app that was clicked.
pub fn title(name: &str, how: &Remove) -> String {
    match how {
        Remove::Entry(e) => removal::title(name, e),
        _ => name.to_string(),
    }
}

/// Tests must never take anything off the PC they run on.
#[cfg(test)]
pub fn start(entry: String, _name: String, how: Remove, _tx: EventSender) {
    panic!("a test asked to remove {entry}: {how:?}");
}

/// Takes the app off, and tells when it is gone (`AppGone`), or that it stays.
#[cfg(not(test))]
pub fn start(entry: String, name: String, how: Remove, tx: EventSender) {
    crate::search::running::launch_in_background(move || {
        let gone = really::uninstall(&how).map(|begun| begun && really::wait_gone(&entry, &how));
        let error = match gone {
            Ok(true) => None,
            Ok(false) => return tx.send(AppEvent::DockSearch(News::Stays(entry))),
            Err(e) => {
                crate::log::debug("start: an app wasn't uninstalled");
                tx.send(AppEvent::DockSearch(News::Stays(entry.clone())));
                Some(e)
            }
        };
        tx.send(AppEvent::AppGone { entry, name, error });
    });
}

#[cfg(not(test))]
mod really {
    use std::path::Path;

    use windows::Management::Deployment::PackageManager;
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::core::{Error, HSTRING};

    use super::*;

    /// Starts whatever removes an app. `Ok(false)`: somebody has thought better
    /// of it. A package is gone when this returns; everything else asks its own
    /// questions and takes its time.
    pub fn uninstall(how: &Remove) -> Result<bool, String> {
        let (program, args) = match how {
            Remove::No | Remove::List => return Ok(false),
            Remove::Package(full) => {
                let gone = PackageManager::new().and_then(|m| m.RemovePackageAsync(&HSTRING::from(full))).and_then(|o| o.join());
                let (code, text) = gone.and_then(|d| Ok((d.ExtendedErrorCode()?, d.ErrorText()?))).map_err(|e| e.message())?;
                let said = if text.is_empty() { Error::from(code).message() } else { text.to_string_lossy() };
                return if code.is_ok() { Ok(true) } else { Err(said) };
            }
            Remove::Steam(number) => (format!("steam://uninstall/{number}"), String::new()),
            Remove::Entry(e) => removal::split(&e.command, |p| Path::new(p).is_file()),
        };
        match pins::run(&program, &args, false) {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(false),
            Err(e) => Err(e.message()),
        }
    }

    /// Waits until the app is gone; false when it is still there after all.
    pub fn wait_gone(entry: &str, how: &Remove) -> bool {
        let there = || match how {
            Remove::Entry(e) => listed(e),
            Remove::Steam(_) => steam::name_of(entry).is_some(),
            _ => false,
        };
        for _ in 0..LOOKS {
            if !there() {
                return true;
            }
            std::thread::sleep(LOOK_EVERY);
        }
        false
    }

    /// Whether an entry is still in Windows' list.
    fn listed(e: &Entry) -> bool {
        let list = e.key.get(..1).and_then(|n| LISTS.get(n.parse::<usize>().ok()?));
        list.is_some_and(|(root, list)| registry::text(*root, &format!("{list}\\{}", &e.key[1..]), "DisplayName").is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::HWND;

    #[test]
    #[should_panic(expected = "a test asked to remove x")]
    fn a_test_can_never_remove_an_app() {
        let (tx, _rx) = EventSender::new(HWND::default());
        start("x".into(), "X".into(), Remove::List, tx);
    }

    #[test]
    fn a_borrowed_program_says_nothing_about_an_app() {
        let own = |p, a| own_program(p, a, r"C:\Windows");
        assert_eq!(own(r"C:\D\d.exe", " "), r"C:\D\d.exe");
        assert_eq!(own(r"C:\Program Files\B\b.exe", "--app-id=x"), "", "a page as an app is not its browser");
        assert_eq!(own(r"c:\windows\system32\cmd.exe", ""), "");
        assert_eq!(own(r"C:\WindowsTools\a.exe", ""), r"C:\WindowsTools\a.exe", "another folder");
        assert_eq!(own("steam://x", ""), "");
        assert_eq!(own("", ""), "");
    }

    #[test]
    fn a_game_is_steams_to_remove_and_what_nobody_knows_is_in_windows_list() {
        assert_eq!(how("steam://rungameid/400", "Portal"), Remove::Steam("400".into()));
        assert_eq!(package(String::new()), Remove::List);
        assert_eq!(package("Microsoft.SecHealthUI_1_x64__8wekyb3d8bbwe".into()), Remove::List);
    }

    #[test]
    fn the_question_names_what_goes() {
        let e = Entry { name: "7-Zip 24.08 (x64)".into(), ..Entry::default() };
        assert_eq!(title("7-Zip Help", &Remove::Entry(e.clone())), "7-Zip 24.08 (x64)");
        assert_eq!(title("7-Zip", &Remove::Entry(e)), "7-Zip");
        assert_eq!(title("Portal", &Remove::Steam("400".into())), "Portal");
    }

    /// Live check (run with --ignored): how many there are, never which.
    #[test]
    #[ignore = "reads Windows' list of uninstallers"]
    fn live_uninstallers_are_found() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let apps = crate::search::shell::app_list();
        let t = std::time::Instant::now();
        let all: Vec<Remove> = apps.iter().map(|(name, id)| how(&pins::entry_of(id), name)).collect();
        let n = |f: fn(&Remove) -> bool| all.iter().filter(|r| f(r)).count();
        println!(
            "{} apps in {} ms: {} packages, {} uninstallers, {} left to Windows' list",
            all.len(), t.elapsed().as_millis(), n(|r| matches!(r, Remove::Package(_))), n(|r| matches!(r, Remove::Entry(_))), n(|r| matches!(r, Remove::List))
        );
    }
}
