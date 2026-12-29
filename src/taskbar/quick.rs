//! Windows' quick settings, which the dock's battery can open (`[taskbar]
//! battery`): with Win+A it has the keyboard, so a click anywhere else closes it.

use windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;
use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};


/// Opens or closes Windows' panel.
pub(super) const WIN_A: [u16; 2] = [VK_LWIN.0, b'A' as u16];
/// The window Windows shows its panel in (shellhost.exe).
const CLASS: &str = "ControlCenterWindow";

/// Whether Windows' panel is open; looked at when the battery is pressed.
/// It has the keyboard while open, and closes when it loses it.
pub fn is_open() -> bool {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(GetForegroundWindow(), &mut buf) };
    n > 0 && is_panel_class(&String::from_utf16_lossy(&buf[..n as usize]))
}

fn is_panel_class(name: &str) -> bool {
    name == CLASS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_is_known_by_its_window() {
        assert!(is_panel_class("ControlCenterWindow"));
        assert!(!is_panel_class("Shell_TrayWnd"));
    }

}
