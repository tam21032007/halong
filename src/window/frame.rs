//! For windows with Windows' own frame: a dark or light title bar with Mica
//! behind all of it, and how one of ours comes to the front.

use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMSBT_MAINWINDOW, DWMWA_CAPTION_COLOR, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos};
use windows::core::BOOL;

/// Brings the window to the front. Windows may refuse focus to a process
/// the user isn't using, so it is also lifted in the z-order directly.
pub fn raise(h: HWND) {
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetForegroundWindow(h);
    }
}

/// The title bar and its title: Windows' own, so the Mica behind the window
/// runs up through it as in Windows' Settings.
const CAPTION: u32 = 0xFFFF_FFFF;
const CAPTION_TEXT: u32 = 0xFFFF_FFFF;

/// Dark or light title bar and Windows 11's Mica behind the whole window.
pub fn glass(hwnd: HWND, light: bool) {
    unsafe {
        let dark = BOOL::from(!light);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, (&dark as *const BOOL).cast(), size_of::<BOOL>() as u32);
        // Older Windows 11 builds ignore these and keep the dark title bar.
        for (attr, color) in [(DWMWA_CAPTION_COLOR, CAPTION), (DWMWA_TEXT_COLOR, CAPTION_TEXT)] {
            let _ = DwmSetWindowAttribute(hwnd, attr, (&color as *const u32).cast(), size_of::<u32>() as u32);
        }
        if !crate::winver::is_11() {
            // No Mica: the window paints its own background.
            return;
        }
        let kind = DWMSBT_MAINWINDOW;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind as *const _ as *const std::ffi::c_void, size_of_val(&kind) as u32);
        let m = MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
    }
}
