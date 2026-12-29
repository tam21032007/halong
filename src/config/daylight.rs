//! Whether Windows shows apps light or dark, for the theme that is as Windows is
//! (`AUTO_THEME`).
//!
//! Read once and kept here, like Windows' accent: `parse` only looks at what is
//! kept. The app reads it again when Windows says the colours changed.

use std::sync::Mutex;

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::core::w;

static LIGHT: Mutex<Option<bool>> = Mutex::new(None);

/// Keeps `now` for every config read from now on; whether it is new. `None`: it
/// is looked at again when somebody asks.
pub fn set(now: Option<bool>) -> bool {
    let mut kept = LIGHT.lock().unwrap_or_else(|e| e.into_inner());
    let new = *kept != now;
    *kept = now;
    new
}

/// How it is now. A PC that was never told shows apps light.
pub fn read() -> bool {
    let mut v = 1u32;
    let mut len = size_of::<u32>() as u32;
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut len)) };
    r.is_err() || v != 0
}

pub fn is_light() -> bool {
    let mut kept = LIGHT.lock().unwrap_or_else(|e| e.into_inner());
    *kept.get_or_insert_with(read)
}

#[cfg(test)]
mod tests {
    use super::super::{AUTO_THEME, parse};
    use super::*;

    #[test]
    fn the_automatic_theme_is_as_windows_is() {
        for (light, same) in [(true, "light"), (false, "glass")] {
            set(Some(light));
            let c = parse(&format!("theme = \"{AUTO_THEME}\"")).unwrap();
            assert_eq!(c.active_theme(), &c.themes[same]);
            assert!(c.theme_names().contains(&AUTO_THEME), "it has a card");
        }
        assert!(!set(Some(false)) && set(Some(true)));
        // One's own accent goes for it too.
        let c = parse("theme = \"auto\"\n[general]\naccent = \"#336699\"").unwrap();
        assert_eq!(c.active_theme().accent, c.themes["light"].accent);
        set(None);
    }
}
