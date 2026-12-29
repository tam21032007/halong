//! Reading texts of the registry whatever their length, and the keys below one:
//! for Steam and for the list of uninstallers.

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, KEY_READ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::core::{HSTRING, PWSTR};

/// Longer is no path and no command line.
const MOST: u32 = 64 * 1024;

/// A text value; those with `%NAME%` in them come filled in.
pub fn text(root: HKEY, path: &str, name: &str) -> Option<String> {
    let (path, name) = (HSTRING::from(path), HSTRING::from(name));
    let mut len = 0u32;
    // SAFETY: only the length is asked for.
    let r = unsafe { RegGetValueW(root, &path, &name, RRF_RT_REG_SZ, None, None, Some(&mut len)) };
    if r != ERROR_SUCCESS || len > MOST {
        return None;
    }
    // Filled in, a text can be longer than Windows said at first.
    let mut buf = vec![0u16; len as usize / 2 + 512];
    len = (buf.len() * 2) as u32;
    // SAFETY: the buffer outlives the call, and `len` is its size in bytes.
    let r = unsafe { RegGetValueW(root, &path, &name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    let end = buf.iter().position(|&u| u == 0).unwrap_or(buf.len());
    (r == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&buf[..end]))
}

pub fn number(root: HKEY, path: &str, name: &str) -> Option<u32> {
    let (mut v, mut len) = (0u32, 4u32);
    // SAFETY: the number outlives the call, and `len` is its size.
    let r = unsafe { RegGetValueW(root, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then_some(v)
}

/// The names of the keys below `path`.
pub fn keys(root: HKEY, path: &str) -> Vec<String> {
    let mut key = HKEY::default();
    let mut out = Vec::new();
    // SAFETY: the key is closed below; the name's buffer outlives each call.
    unsafe {
        if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key).is_err() {
            return out;
        }
        for i in 0.. {
            // A key's name has 255 letters at most.
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

    #[test]
    fn windows_own_values_can_be_read() {
        let at = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
        assert!(text(HKEY_LOCAL_MACHINE, at, "SystemRoot").is_some_and(|r| r.get(1..3) == Some(":\\")));
        assert!(number(HKEY_LOCAL_MACHINE, at, "CurrentMajorVersionNumber").is_some_and(|v| v >= 10));
        assert!(keys(HKEY_LOCAL_MACHINE, at).iter().any(|k| k == "Fonts"));
        assert_eq!(text(HKEY_LOCAL_MACHINE, at, "no such value"), None);
        assert!(keys(HKEY_LOCAL_MACHINE, r"SOFTWARE\no such key").is_empty());
    }
}
