//! Monitor enumeration (Win32) plus pure monitor selection and fullscreen detection,
//! and the one size of everything (`[general] size`).

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::MONITORINFOF_PRIMARY;
use windows::core::BOOL;

use crate::config::{FollowMode, UiSize};
use crate::layout::RectI;

/// `[general] size`, in per cent of the usual: everything is measured in DIP,
/// so all of it grows by growing those.
static SIZE: AtomicU32 = AtomicU32::new(100);

pub fn set_size(s: UiSize) {
    SIZE.store((s.factor() * 100.0).round() as u32, Ordering::Relaxed);
}

pub fn size() -> f32 {
    SIZE.load(Ordering::Relaxed) as f32 / 100.0
}

/// A screen has to have at least this much room (DIP) once everything is
/// larger: the open island beside the dock, and the Settings window.
const ROOM: (f32, f32) = (900.0, 560.0);

/// Pixels in a DIP on a screen of `w` by `h` px that Windows shows at `own`
/// (DPI / 96), with everything `size` times as large. On a small screen it
/// grows only as far as there is room, and never shrinks for it.
pub fn scaled(own: f32, size: f32, (w, h): (f32, f32)) -> f32 {
    if size <= 1.0 {
        return own * size;
    }
    let most = (w / (own * ROOM.0)).min(h / (own * ROOM.1));
    own * size.min(most.max(1.0))
}

/// Pixels in a DIP of an ordinary window of ours, which Windows shows at `own`
/// (DPI / 96), with everything `size` times as large.
pub fn window_scale(hwnd: windows::Win32::Foundation::HWND, own: f32, size: f32) -> f32 {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    let screen = info_for(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
    screen.map_or(own, |m| scaled(own, size, (m.rect.width() as f32, m.rect.height() as f32)))
}

/// Windows' own scale of a screen (DPI / 96), whatever size ours has: for what
/// belongs to other programs, whose windows know nothing of it.
pub fn own_scale(h: HMONITOR) -> f32 {
    let (mut dx, mut dy) = (96u32, 96u32);
    unsafe {
        let _ = GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    dx as f32 / 96.0
}

/// All connected monitors with their full rectangles and DPI scale.
pub fn enumerate() -> Vec<MonitorInfo> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let list = unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) };
        list.push(h);
        BOOL(1)
    }
    let mut handles: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    handles.into_iter().filter_map(info_for).collect()
}

/// Monitor info for one HMONITOR; `None` if Windows can't describe it.
/// The work area of the monitor whose rectangle is `screen`, as it is now
/// (bars along its edges left out); `None` when Windows can't say.
pub fn work_area(screen: RectI) -> Option<RectI> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect};
    let r = RECT { left: screen.left, top: screen.top, right: screen.right, bottom: screen.bottom };
    unsafe {
        let h = MonitorFromRect(&r, MONITOR_DEFAULTTONULL);
        if h.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(h, &mut mi).as_bool() {
            return None;
        }
        let w = mi.rcWork;
        Some(RectI { left: w.left, top: w.top, right: w.right, bottom: w.bottom })
    }
}

pub fn info_for(h: HMONITOR) -> Option<MonitorInfo> {
    unsafe {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(h, &mut mi as *mut _ as *mut _).as_bool() {
            return None;
        }
        let r = mi.monitorInfo.rcMonitor;
        let px = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let name_len = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
        Some(MonitorInfo {
            id: String::from_utf16_lossy(&mi.szDevice[..name_len]),
            rect: RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
            scale: scaled(own_scale(h), size(), px),
            primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    /// Device name, e.g. `\\.\DISPLAY1`.
    pub id: String,
    /// Full monitor rectangle (not the work area) in physical pixels.
    pub rect: RectI,
    /// Pixels in a DIP of ours: DPI / 96, times the size chosen for everything
    /// (`own_scale` has it without).
    pub scale: f32,
    pub primary: bool,
}

/// Chooses the monitor for the island. Falls back to the primary, then the
/// first monitor; `None` only when there are no monitors.
pub fn pick_monitor<'a>(
    mode: FollowMode,
    fixed: Option<&str>,
    cursor_monitor: Option<&str>,
    monitors: &'a [MonitorInfo],
) -> Option<&'a MonitorInfo> {
    let by_id = |id: Option<&str>| id.and_then(|id| monitors.iter().find(|m| m.id == id));
    let preferred = match mode {
        FollowMode::Follow | FollowMode::All => by_id(cursor_monitor),
        FollowMode::Fixed => by_id(fixed),
        FollowMode::Primary => None,
        FollowMode::Other => monitors.iter().find(|m| !m.primary),
    };
    preferred
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or_else(|| monitors.first())
}

/// Window classes that cover the screen but are never "fullscreen apps".
const NEVER_FULLSCREEN: [&str; 6] = [
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "CEF-OSC-WIDGET",
];

/// The desktop's own window. It is behind everything, until "Show desktop"
/// lifts it before the windows that can't be minimised (games).
pub fn is_desktop(class_name: &str) -> bool {
    matches!(class_name, "Progman" | "WorkerW")
}

/// Whether a button of the mouse is held down, whatever it is on.
pub fn button_down() -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
    // SAFETY: plain queries.
    [VK_LBUTTON, VK_RBUTTON].iter().any(|b| unsafe { GetAsyncKeyState(b.0 as i32) } < 0)
}

/// Whether somebody is moving the window in front, or making it larger or
/// smaller: near the upper edge Windows then offers places for it.
pub fn window_is_moved() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GUI_INMOVESIZE, GUITHREADINFO, GetGUIThreadInfo};
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: `info` is as large as it says; 0 is the thread in front.
    unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && info.flags.contains(GUI_INMOVESIZE)
}

/// True when a window covers the whole monitor and isn't the desktop or shell.
pub fn is_fullscreen(window: RectI, monitor: RectI, class_name: &str) -> bool {
    if NEVER_FULLSCREEN.contains(&class_name) {
        return false;
    }
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// Of the frame around a window that much at least lies outside what is seen of it.
const FRAME_OUTSIDE: i32 = 4;

/// Whether `window`, which covers `monitor` and has a frame, is an ordinary one that is
/// only as large as that: its frame hangs over the edges, and no more at the top than
/// at the sides. Some apps go back to that size from maximised, and aren't maximised
/// any more then. An app that wants the screen for itself takes its frame off or is
/// exactly the screen, and a game in a window as large has its title bar above it.
pub fn is_only_large(window: RectI, monitor: RectI) -> bool {
    let beside = (monitor.left - window.left).max(window.right - monitor.right).max(window.bottom - monitor.bottom);
    beside >= FRAME_OUTSIDE && monitor.top - window.top <= beside
}

/// Whether `hwnd` covers the whole monitor it is on.
pub fn fills_its_screen(hwnd: windows::Win32::Foundation::HWND) -> bool {
    on_its_screen(hwnd).is_some_and(|(window, monitor)| is_fullscreen(window, monitor, &crate::taskbar::winwatch::class_of(hwnd)))
}

/// Where `hwnd` is, and the monitor it is on.
pub fn on_its_screen(hwnd: windows::Win32::Foundation::HWND) -> Option<(RectI, RectI)> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = RECT::default();
    // SAFETY: plain queries; a window that is gone fails them.
    let monitor = unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        info_for(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?
    };
    Some((RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, monitor.rect))
}

/// Whether Windows says a Direct3D game holds the screen exclusively. Such
/// a game minimises when a window comes over it (#37), however it is framed.
pub fn game_holds_screen() -> bool {
    use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    // SAFETY: a plain query.
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// The monitor under the mouse cursor, if any.
pub fn cursor_monitor() -> Option<MonitorInfo> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    unsafe {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        info_for(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::FollowMode;
    use crate::layout::RectI;

    fn mons() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo { id: r"\.\DISPLAY1".into(), rect: RectI { left: 0, top: 0, right: 1920, bottom: 1080 }, scale: 1.0, primary: true },
            MonitorInfo { id: r"\.\DISPLAY2".into(), rect: RectI { left: 1920, top: 0, right: 4480, bottom: 1440 }, scale: 1.25, primary: false },
        ]
    }

    #[test]
    fn everything_grows_with_the_size_but_not_beyond_a_small_screen() {
        let full_hd = (1920.0, 1080.0);
        for s in [UiSize::Small, UiSize::Normal, UiSize::Large, UiSize::Larger] {
            assert_eq!(scaled(1.0, s.factor(), full_hd), s.factor());
            assert!((scaled(1.5, s.factor(), (3840.0, 2160.0)) - 1.5 * s.factor()).abs() < 1e-5);
        }
        // A laptop of 1366 by 768 at 125 %: 1093 by 614 DIP are not many more
        // than there have to be.
        let small = scaled(1.25, UiSize::Larger.factor(), (1366.0, 768.0));
        assert!(small > 1.25 && small < 1.25 * 1.3, "{small}");
        assert!(768.0 / small >= ROOM.1 - 0.5 && 1366.0 / small >= ROOM.0 - 0.5);
        // Without that room to begin with it stays as Windows has it.
        assert_eq!(scaled(1.5, UiSize::Larger.factor(), (1024.0, 600.0)), 1.5);
        assert_eq!(scaled(1.5, UiSize::Small.factor(), (1024.0, 600.0)), 1.5 * 0.88, "smaller always fits");
    }

    #[test]
    fn pick_monitor_falls_back_to_primary_when_fixed_missing() {
        let m = mons();
        let p = pick_monitor(FollowMode::Fixed, Some(r"\.\DISPLAY9"), None, &m).unwrap();
        assert_eq!(p.id, r"\.\DISPLAY1");
    }

    #[test]
    fn pick_monitor_fixed_uses_named_monitor() {
        let m = mons();
        assert_eq!(pick_monitor(FollowMode::Fixed, Some(r"\.\DISPLAY2"), None, &m).unwrap().id, r"\.\DISPLAY2");
    }

    #[test]
    fn pick_monitor_follow_uses_cursor_monitor() {
        let m = mons();
        assert_eq!(pick_monitor(FollowMode::Follow, None, Some(r"\.\DISPLAY2"), &m).unwrap().id, r"\.\DISPLAY2");
    }

    #[test]
    fn pick_monitor_primary_ignores_cursor() {
        let m = mons();
        assert_eq!(pick_monitor(FollowMode::Primary, None, Some(r"\.\DISPLAY2"), &m).unwrap().id, r"\.\DISPLAY1");
    }

    #[test]
    fn pick_monitor_other_is_not_the_main_one_while_there_is_another() {
        let m = mons();
        assert_eq!(pick_monitor(FollowMode::Other, None, Some(r"\.\DISPLAY1"), &m).unwrap().id, r"\.\DISPLAY2");
        let alone = vec![m[0].clone()];
        assert_eq!(pick_monitor(FollowMode::Other, None, None, &alone).unwrap().id, r"\.\DISPLAY1");
    }

    #[test]
    fn pick_monitor_without_primary_uses_first() {
        let mut m = mons();
        m[0].primary = false;
        assert_eq!(pick_monitor(FollowMode::Primary, None, None, &m).unwrap().id, r"\.\DISPLAY1");
    }

    #[test]
    fn pick_monitor_empty_is_none() {
        assert!(pick_monitor(FollowMode::Follow, None, Some("x"), &[]).is_none());
    }

    #[test]
    fn fullscreen_requires_full_cover_and_ignores_desktop() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(is_fullscreen(m, m, "Chrome_WidgetWin_1"));
        assert!(!is_fullscreen(m, m, "WorkerW"));
        assert!(!is_fullscreen(m, m, "Progman"));
        assert!(!is_fullscreen(RectI { bottom: 1040, ..m }, m, "Chrome_WidgetWin_1"));
        let bigger = RectI { left: -8, top: -8, right: 1928, bottom: 1088 };
        assert!(is_fullscreen(bigger, m, "UnrealWindow"));
    }

    #[test]
    fn a_framed_window_as_large_as_a_maximised_one_is_only_large() {
        let m = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(is_only_large(RectI { left: -9, top: -9, right: 1929, bottom: 1089 }, m), "as one goes back from maximised");
        assert!(is_only_large(RectI { left: -7, top: 0, right: 1927, bottom: 1087 }, m), "made as large as the screen by hand");
        assert!(is_only_large(RectI { left: 0, top: 0, right: 1938, bottom: 1098 }, m));
        assert!(!is_only_large(m, m), "exactly the screen: it wants it for itself");
        assert!(!is_only_large(RectI { left: -1, top: -1, right: 1921, bottom: 1081 }, m), "a game with a thin line round it");
        assert!(!is_only_large(RectI { left: -8, top: -31, right: 1928, bottom: 1088 }, m), "a game's title bar is above the screen");
        // The same on a screen that isn't the first one.
        let second = RectI { left: 1920, top: -200, right: 4480, bottom: 1240 };
        assert!(is_only_large(RectI { left: 1912, top: -208, right: 4488, bottom: 1248 }, second));
    }
}
