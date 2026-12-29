//! Where a window dragged out of the dock by its preview lands, and moving it
//! there. Windows' documented calls only, which every window takes; those of a
//! program run as administrator refuse.
//!
//! From Smooth (GPL-3.0-only), changed since.

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowPlacement, GetWindowRect, IsIconic, IsZoomed, SW_MAXIMIZE, SW_SHOWNOACTIVATE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPlacement, SetWindowPos,
    ShowWindowAsync, WINDOWPLACEMENT, WPF_ASYNCWINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED,
};

use crate::layout::RectI;

/// Where a window ends up when it is let go of (screen px).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Landing {
    /// The whole screen it is on then, and that screen's DPI / 96.
    pub screen: RectI,
    pub scale: f32,
    /// What will be seen of it.
    pub seen: RectI,
    /// Its real place: Windows counts the edges to catch with the mouse, which
    /// can't be seen, as part of a window.
    place: RectI,
    maximised: bool,
}

/// A screen, as far as it matters here.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Screen {
    whole: RectI,
    work: RectI,
    /// Its true DPI / 96: another program's window is no business of our own size.
    scale: f32,
}

/// The window before it is moved.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    /// Its place, or for one that is minimised or maximised the one it goes back to.
    place: RectI,
    /// How much of that can't be seen: left, top, right, bottom.
    edges: [i32; 4],
    maximised: bool,
    minimised: bool,
}

/// Where something this large goes when it is let go of at a point: around it,
/// but never over the edges of `work`, and no larger than that.
fn land(size: (f32, f32), at: (i32, i32), work: RectI) -> RectI {
    let (w, h) = ((size.0.round() as i32).min(work.width()), (size.1.round() as i32).min(work.height()));
    let within = |v: i32, a: i32, b: i32| v.clamp(a, b.max(a));
    let (left, top) = (within(at.0 - w / 2, work.left, work.right - w), within(at.1 - h / 2, work.top, work.bottom - h));
    RectI { left, top, right: left + w, bottom: top + h }
}

/// A maximised window stays maximised and one over the whole screen stays that,
/// so on the screen they are on they go nowhere (`None`). Others keep their size,
/// as large as it looks: more pixels on a screen with a larger scale.
fn plan(w: &Held, was: &Screen, to: &Screen, at: (i32, i32)) -> Option<Landing> {
    let same = was.whole == to.whole;
    if w.maximised && !w.minimised && same {
        return None;
    }
    let to_screen = |seen, place, maximised| Some(Landing { screen: to.whole, scale: to.scale, seen, place, maximised });
    if !w.maximised && !w.minimised && w.place == was.whole {
        return if same { None } else { to_screen(to.whole, to.whole, false) };
    }
    let k = to.scale / was.scale;
    let [l, t, r, b] = if w.maximised || w.minimised { [0; 4] } else { w.edges };
    let size = ((w.place.width() - l - r) as f32 * k, (w.place.height() - t - b) as f32 * k);
    let seen = land(size, at, to.work);
    let edge = |e: i32| (e as f32 * k).round() as i32;
    let place = RectI { left: seen.left - edge(l), top: seen.top - edge(t), right: seen.right + edge(r), bottom: seen.bottom + edge(b) };
    to_screen(if w.maximised { to.work } else { seen }, place, w.maximised)
}

fn rect(r: RECT) -> RectI {
    RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

fn screen(m: HMONITOR) -> Option<Screen> {
    let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !unsafe { GetMonitorInfoW(m, &mut i) }.as_bool() {
        return None;
    }
    Some(Screen { whole: rect(i.rcMonitor), work: rect(i.rcWork), scale: crate::monitors::own_scale(m) })
}

fn held(w: HWND) -> Option<Held> {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    unsafe {
        GetWindowPlacement(w, &mut p).ok()?;
        let minimised = IsIconic(w).as_bool();
        let maximised = IsZoomed(w).as_bool() || minimised && p.flags.contains(WPF_RESTORETOMAXIMIZED);
        let mut now = Held { place: rect(p.rcNormalPosition), edges: [0; 4], maximised, minimised };
        if !minimised && !maximised {
            let (mut r, mut q) = (RECT::default(), RECT::default());
            GetWindowRect(w, &mut r).ok()?;
            now.place = rect(r);
            if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut q).cast(), size_of::<RECT>() as u32).is_ok() {
                now.edges = [q.left - r.left, q.top - r.top, r.right - q.right, r.bottom - q.bottom].map(|e| e.max(0));
            }
        }
        Some(now)
    }
}

/// Where window `h` goes when it is let go of at this point of the desktop.
pub(super) fn landing(h: isize, at: (i32, i32)) -> Option<Landing> {
    let w = HWND(h as *mut _);
    let (was, to) = unsafe { (MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), MonitorFromPoint(POINT { x: at.0, y: at.1 }, MONITOR_DEFAULTTONEAREST)) };
    plan(&held(w)?, &screen(was)?, &screen(to)?, at)
}

/// Moves it there. False when Windows doesn't allow that, as the program runs as
/// administrator. One that hangs moves once it is back: nobody waits for it.
pub(super) fn move_to(h: isize, l: &Landing) -> bool {
    let (w, r) = (HWND(h as *mut _), l.place);
    unsafe {
        if IsIconic(w).as_bool() || IsZoomed(w).as_bool() {
            let p = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                flags: WPF_ASYNCWINDOWPLACEMENT,
                showCmd: SW_SHOWNOACTIVATE.0 as u32,
                // Counted from the work area; where it really goes is said below.
                rcNormalPosition: RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom },
                ..Default::default()
            };
            if SetWindowPlacement(w, &p).is_err() {
                return false;
            }
        }
        // On a screen with another scale it changes its size by itself, so it is told twice.
        for _ in 0..2 {
            if SetWindowPos(w, None, r.left, r.top, r.width(), r.height(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS).is_err() {
                return false;
            }
        }
        if l.maximised {
            let _ = ShowWindowAsync(w, SW_MAXIMIZE);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(left: i32, top: i32, right: i32, bottom: i32) -> RectI {
        RectI { left, top, right, bottom }
    }

    #[test]
    fn a_dropped_window_stays_on_its_screen() {
        let work = r(-1920, 360, 0, 1400);
        assert_eq!(land((800.0, 600.0), (-960, 880), work), r(-1360, 580, -560, 1180));
        assert_eq!(land((800.0, 600.0), (-1919, 361), work), r(-1920, 360, -1120, 960));
        assert_eq!(land((800.0, 600.0), (-1, 1399), work), r(-800, 800, 0, 1400));
        assert_eq!(land((2560.0, 1400.0), (-5, 900), work), work, "no larger than there is room");
    }

    const LAPTOP: Screen = Screen { whole: r(0, 0, 2880, 1800), work: r(0, 0, 2880, 1700), scale: 1.5 };
    const DESK: Screen = Screen { whole: r(2880, 0, 4800, 1080), work: r(2880, 0, 4800, 1040), scale: 1.0 };
    const WINDOW: Held = Held { place: r(100, 100, 1324, 1012), edges: [12, 0, 12, 12], maximised: false, minimised: false };

    #[test]
    fn a_window_is_as_large_to_the_eye_on_another_screen() {
        let here = plan(&WINDOW, &LAPTOP, &LAPTOP, (1400, 800)).unwrap();
        assert_eq!((here.seen.width(), here.seen.height()), (1200, 900));
        assert_eq!((here.place.width(), here.place.height()), (1224, 912), "with what can't be seen of it");
        assert_eq!(here.place.left, here.seen.left - 12);
        let there = plan(&WINDOW, &LAPTOP, &DESK, (3800, 500)).unwrap();
        assert_eq!((there.seen.width(), there.seen.height()), (800, 600));
        assert_eq!((there.place.left, there.place.bottom), (there.seen.left - 8, there.seen.bottom + 8));
        assert_eq!((there.screen, there.scale), (DESK.whole, 1.0));
        // Counting nobody's edges, it touches the edge of the work area.
        assert_eq!(plan(&WINDOW, &LAPTOP, &DESK, (2881, 5)).unwrap().seen, r(2880, 0, 3680, 600));
    }

    #[test]
    fn maximised_and_fullscreen_windows_only_change_the_screen() {
        let big = Held { maximised: true, ..WINDOW };
        assert_eq!(plan(&big, &LAPTOP, &LAPTOP, (1400, 800)), None);
        let there = plan(&big, &LAPTOP, &DESK, (3800, 500)).unwrap();
        assert!(there.maximised && there.seen == DESK.work);
        // Minimised while it was maximised: anywhere is new.
        let away = plan(&Held { minimised: true, ..big }, &LAPTOP, &LAPTOP, (1400, 800)).unwrap();
        assert!(away.maximised && away.seen == LAPTOP.work);
        let film = Held { place: LAPTOP.whole, ..WINDOW };
        assert_eq!(plan(&film, &LAPTOP, &LAPTOP, (1400, 800)), None);
        let there = plan(&film, &LAPTOP, &DESK, (3800, 500)).unwrap();
        assert_eq!((there.seen, there.place, there.maximised), (DESK.whole, DESK.whole, false));
    }
}
