//! Where the windows of Alt+Tab are on the screens, and where one that is
//! minimised will be. (`winwatch::seen_rect` says it of one that shows.)

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::WindowsAndMessaging::{GWL_STYLE, GetSystemMetrics, GetWindowLongPtrW, GetWindowPlacement, SM_CMONITORS, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED, WS_THICKFRAME};

use crate::layout::RectI;
use crate::monitors;
use crate::taskbar::winwatch;

fn rect(r: RECT) -> RectI {
    RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

/// Where the minimised window `h` will show once it is back.
pub fn back_at(h: HWND) -> Option<RectI> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: plain queries; a window that is gone fails them.
    let edge = unsafe {
        GetWindowPlacement(h, &mut p).ok()?;
        if !GetMonitorInfoW(MonitorFromRect(&p.rcNormalPosition, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return None;
        }
        let dpi = GetDpiForWindow(h).max(96);
        let sized = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0;
        if sized { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) - 1 } else { 0 }
    };
    Some(back(rect(p.rcNormalPosition), rect(m.rcMonitor), rect(m.rcWork), p.flags.contains(WPF_RESTORETOMAXIMIZED), edge))
}

/// `normal` is counted from where the screen's free part begins, and `edge` px
/// of it on three sides can't be seen: they are there for the mouse.
fn back(normal: RectI, screen: RectI, free: RectI, maximised: bool, edge: i32) -> RectI {
    if maximised {
        return free;
    }
    let (x, y) = (free.left - screen.left, free.top - screen.top);
    RectI { left: normal.left + x + edge, top: normal.top + y, right: normal.right + x - edge, bottom: normal.bottom + y - edge }
}

/// How much of the screens our window covers: the one it is on, and those the
/// windows come from.
pub fn stage(own: RectI, windows: &[isize]) -> RectI {
    // SAFETY: a plain query.
    if unsafe { GetSystemMetrics(SM_CMONITORS) } < 2 {
        return own;
    }
    let shown: Vec<(RectI, bool)> = windows.iter().map(|h| HWND(*h as *mut _)).filter_map(|h| Some((winwatch::seen_rect(h, (0.0, 0.0)).or_else(|| back_at(h))?, winwatch::is_fullscreen_window(h)))).collect();
    let others: Vec<RectI> = monitors::enumerate().into_iter().map(|m| m.rect).filter(|r| *r != own).collect();
    covered(own, &others, &shown)
}

/// A fullscreen app on another screen must find nothing of ours before it: some
/// games minimise themselves then. So with one there it is our own screen only.
fn covered(own: RectI, others: &[RectI], windows: &[(RectI, bool)]) -> RectI {
    let on = |screen: &RectI, w: &RectI| screen.contains((w.left + w.right) / 2, (w.top + w.bottom) / 2);
    let all = others.iter().filter(|s| windows.iter().any(|(w, full)| !full && on(s, w))).fold(own, |all, s| all.union(s));
    let touches = |s: &RectI| s.left < all.right && s.right > all.left && s.top < all.bottom && s.bottom > all.top;
    let game = others.iter().any(|s| touches(s) && windows.iter().any(|(w, full)| *full && on(s, w)));
    if game { own } else { all }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> RectI {
        RectI { left, top, right, bottom }
    }

    #[test]
    fn a_minimised_window_comes_back_where_windows_will_put_it() {
        let (screen, free) = (r(0, 0, 1920, 1080), r(0, 0, 1920, 1020));
        assert_eq!(back(r(93, 100, 907, 607), screen, free, false, 7), r(100, 100, 900, 600));
        assert_eq!(back(r(93, 100, 907, 607), screen, free, true, 7), free, "maximised it fills what is free");
        // With a bar at the left and on a second screen it is counted from beside that.
        let (screen, free) = (r(1920, 0, 4480, 1440), r(1980, 0, 4480, 1440));
        assert_eq!(back(r(2000, 50, 2800, 650), screen, free, false, 0), r(2060, 50, 2860, 650));
    }

    #[test]
    fn it_covers_the_screens_its_windows_are_on_but_never_a_game() {
        let (own, right, left) = (r(0, 0, 1920, 1080), r(1920, 0, 4480, 1440), r(-1280, 0, 0, 1024));
        let here = (r(100, 100, 800, 700), false);
        assert_eq!(covered(own, &[right, left], &[here]), own);
        assert_eq!(covered(own, &[right, left], &[here, (r(2000, 100, 3000, 900), false)]), r(0, 0, 4480, 1440));
        assert_eq!(covered(own, &[right, left], &[here, (r(2000, 100, 3000, 900), false), (left, true)]), r(0, 0, 4480, 1440), "the game is elsewhere");
        assert_eq!(covered(own, &[right, left], &[(r(2000, 100, 3000, 900), false), (right, true)]), own);
        // One between two others that is full.
        assert_eq!(covered(left, &[own, right], &[(r(2000, 100, 3000, 900), false), (own, true)]), left);
    }
}
