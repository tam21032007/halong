//! What an app that sends notifications calls itself, and the picture it has
//! registered for them.
//!
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SHLoadIndirectString, SIGDN_NORMALDISPLAY};
use windows::core::{HSTRING, PCWSTR, w};

use crate::taskbar::pins::valid_app_id;

/// The longest name or path taken (UTF-16 units).
const MOST: usize = 1024;

/// What the app `id` calls itself. It asks the registry and the shell, so not
/// on the UI thread, and once for each app.
pub fn name(id: &str) -> String {
    if !valid_app_id(id) {
        return plain_name(id);
    }
    registered(id, w!("DisplayName")).and_then(|n| spoken(&n)).or_else(|| in_start(id)).unwrap_or_else(|| plain_name(id))
}

/// The picture a program registered, when it is no app Windows knows: a file
/// on this PC.
pub fn picture(id: &str) -> Option<String> {
    registered(id, w!("IconUri")).filter(|p| on_a_drive(p))
}

/// `C:\…`, and not something that would have to be fetched.
pub fn on_a_drive(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// What the app `id` has registered for its notifications.
pub(super) fn registered(id: &str, value: PCWSTR) -> Option<String> {
    if !valid_app_id(id) {
        return None;
    }
    let key = format!(r"Software\Classes\AppUserModelId\{id}");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|root| text(root, &key, value))
}

/// A text in the registry, only read; `None` for an empty one too.
pub(super) fn text(root: HKEY, key: &str, value: PCWSTR) -> Option<String> {
    let mut text = [0u16; MOST];
    let mut len = size_of_val(&text) as u32;
    let r = unsafe { RegGetValueW(root, &HSTRING::from(key), value, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then(|| until_nul(&text)).filter(|t| !t.is_empty())
}

/// A registered name in words: some only say where the words are.
fn spoken(name: &str) -> Option<String> {
    if name.starts_with('@') {
        let mut text = [0u16; MOST];
        unsafe { SHLoadIndirectString(&HSTRING::from(name), &mut text, None) }.ok()?;
        return Some(until_nul(&text)).filter(|t| !t.is_empty() && !t.starts_with('@'));
    }
    (!name.starts_with("ms-resource:")).then(|| name.to_string())
}

/// As in the Start menu.
fn in_start(id: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(format!(r"shell:AppsFolder\{id}")), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let name = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        name.filter(|n| !n.is_empty())
    }
}

/// The part of an id that looks like a name, for an app nobody knows.
pub fn plain_name(id: &str) -> String {
    let file = id.rsplit(['\\', '/']).next().unwrap_or(id);
    if let Some(program) = file.len().checked_sub(4).and_then(|n| file.get(n..).filter(|e| e.eq_ignore_ascii_case(".exe")).and(file.get(..n))) {
        return program.to_string();
    }
    // "Maker.App_8wekyb3d8bbwe!Main"
    match file.split_once('!') {
        Some((family, _)) => family_name(family),
        None => file.to_string(),
    }
}

/// "Maker.App_8wekyb3d8bbwe" is "App".
pub fn family_name(family: &str) -> String {
    let full = family.rsplit_once('_').map_or(family, |(name, _)| name);
    full.rsplit('.').find(|p| !p.is_empty()).unwrap_or(full).to_string()
}

fn until_nul(text: &[u16]) -> String {
    let n = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..n])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_nobody_knows_is_named_after_its_id() {
        assert_eq!(plain_name("Spotify.exe"), "Spotify");
        assert_eq!(plain_name(r"{6D809377-6AF0-444B-8957-A3773F02200E}\Tool\tool.EXE"), "tool");
        assert_eq!(plain_name("Maker.Chat_8wekyb3d8bbwe!App"), "Chat");
        assert_eq!(plain_name("com.example.mail"), "com.example.mail");
        assert_eq!((plain_name(""), plain_name("é.ex")), (String::new(), "é.ex".into()));
        assert_eq!((family_name("Maker.Camera_8wekyb3d8bbwe"), family_name("..")), ("Camera".into(), "..".into()));
    }

    #[test]
    fn only_a_name_in_words_is_taken_from_the_registry() {
        assert_eq!(spoken("Mail").as_deref(), Some("Mail"));
        assert_eq!(spoken("ms-resource:AppName"), None);
        assert_eq!(spoken("@no-such-file.dll,-1"), None);
    }

    #[test]
    fn a_picture_is_only_taken_from_a_drive() {
        assert!(on_a_drive(r"C:\a\b.png") && on_a_drive("d:/b.png"));
        for bad in [r"\\server\b.png", "https://example.com/b.png", "ms-appx:///b.png", r"C:b.png", r"C:\", "", "é:\\b.png"] {
            assert!(!on_a_drive(bad), "{bad}");
        }
    }
}
