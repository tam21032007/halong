//! Our dock as a Windows app bar: Windows then keeps its strip out of the
//! work area itself, so Explorer and the dock never fight over it.

use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::Shell::{ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_NEW, ABM_REMOVE, ABM_SETPOS, APPBARDATA, SHAppBarMessage};

use super::geometry::Side;
use super::{explorer, tray};
use crate::events::WM_APP_APPBAR;
use crate::layout::RectI;
use crate::log;

/// What to tell Windows about one dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// It already knows.
    Nothing,
    /// Hold this strip (registering first when `new`).
    Hold { strip: RectI, new: bool },
    /// Hold nothing any more.
    Remove,
}

/// From the strip Windows holds for a dock (`held`) to the one it should
/// (`want`). An unchanged strip sends nothing, so a reply can't loop.
pub fn step(held: Option<RectI>, want: Option<RectI>) -> Step {
    match (held, want) {
        (h, Some(w)) if h == Some(w) => Step::Nothing,
        (h, Some(w)) => Step::Hold { strip: w, new: h.is_none() },
        (Some(_), None) => Step::Remove,
        (None, None) => Step::Nothing,
    }
}

/// Windows' edge number for a dock on `side`.
pub fn edge_of(side: Side) -> u32 {
    match side {
        Side::Bottom => ABE_BOTTOM,
        Side::Top => ABE_TOP,
        Side::Left => ABE_LEFT,
        Side::Right => ABE_RIGHT,
    }
}

fn data(hwnd: HWND, side: Side, strip: RectI) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: hwnd,
        uCallbackMessage: WM_APP_APPBAR,
        uEdge: edge_of(side),
        rc: RECT { left: strip.left, top: strip.top, right: strip.right, bottom: strip.bottom },
        lParam: LPARAM(0),
    }
}

/// Makes `held` (the strip Windows holds for the dock `hwnd`) `want`.
/// Returns the new `held`: `None` when Windows refused, so the caller
/// keeps the space itself. An Explorer that doesn't answer gets to it later,
/// and whatever is asked steps aside for itself then (`tell`).
pub fn apply(hwnd: HWND, side: Side, held: Option<RectI>, want: Option<RectI>) -> Option<RectI> {
    match step(held, want) {
        Step::Nothing => held,
        Step::Remove => {
            let bar = hwnd.0 as isize;
            explorer::asked(move || let_go(bar));
            None
        }
        Step::Hold { strip, new } => {
            let bar = hwnd.0 as isize;
            explorer::asked(move || hold(bar, side, strip, new, tell)).unwrap_or_else(|| {
                // It still waits for Explorer, with our window behind. Whom it
                // asked is settled, and apps' icons should reach us.
                tray::host::come_back();
                Some(strip)
            })
        }
    }
}

/// One message to Windows' own taskbar, not to our window of its class. Each
/// for itself: between two of them the dock may have put ours in front again.
fn tell(what: u32, d: &mut APPBARDATA) -> usize {
    tray::host::aside(|| unsafe { SHAppBarMessage(what, d) })
}

/// On the thread that asks Explorer.
fn hold(bar: isize, side: Side, strip: RectI, new: bool, tell: impl Fn(u32, &mut APPBARDATA) -> usize) -> Option<RectI> {
    let mut d = data(HWND(bar as *mut _), side, strip);
    if new && tell(ABM_NEW, &mut d) == 0 {
        log::debug("taskbar: Windows refused the dock as an app bar");
        return None;
    }
    // The strip is the dock's own, so Windows' answer isn't used to
    // move it; the work area follows what is sent.
    let answer = tell(ABM_SETPOS, &mut d);
    log::debug(&format!("taskbar: app bar holds {strip:?} (new {new}, answer {answer}, given {}..{})", d.rc.top, d.rc.bottom));
    Some(strip)
}

fn let_go(bar: isize) {
    tell(ABM_REMOVE, &mut data(HWND(bar as *mut _), Side::Bottom, RectI::default()));
}

/// Windows holds nothing for `hwnd` any more (harmless if it held nothing).
/// Nobody waits for that: the window may be gone by then.
pub fn remove(hwnd: HWND) {
    let bar = hwnd.0 as isize;
    explorer::ask(move || let_go(bar));
}

#[cfg(test)]
mod tests {
    use super::*;

    const STRIP: RectI = RectI { left: 0, top: 1020, right: 1920, bottom: 1080 };

    #[test]
    fn a_new_strip_is_registered_then_held() {
        assert_eq!(step(None, Some(STRIP)), Step::Hold { strip: STRIP, new: true });
    }

    #[test]
    fn an_unchanged_strip_sends_nothing() {
        assert_eq!(step(Some(STRIP), Some(STRIP)), Step::Nothing);
        assert_eq!(step(None, None), Step::Nothing);
    }

    #[test]
    fn a_moved_strip_is_sent_again_without_registering() {
        let moved = RectI { top: 1000, ..STRIP };
        assert_eq!(step(Some(STRIP), Some(moved)), Step::Hold { strip: moved, new: false });
    }

    #[test]
    fn a_dock_that_hides_holds_nothing() {
        assert_eq!(step(Some(STRIP), None), Step::Remove);
    }

    #[test]
    fn every_message_goes_the_way_that_steps_aside_with_the_place_in_it() {
        // However late it is sent: the thread that waits for Explorer can't
        // rely on what the dock did as it asked.
        let got = std::cell::RefCell::new(Vec::new());
        let tell = |what: u32, d: &mut APPBARDATA| {
            got.borrow_mut().push((what, d.rc.top));
            1
        };
        assert_eq!(hold(1, Side::Bottom, STRIP, true, tell), Some(STRIP));
        assert_eq!(got.take(), [(ABM_NEW, 1020), (ABM_SETPOS, 1020)]);
        assert_eq!(hold(1, Side::Bottom, STRIP, false, tell), Some(STRIP));
        assert_eq!(got.take(), [(ABM_SETPOS, 1020)]);
        assert_eq!(hold(1, Side::Bottom, STRIP, true, |_, _| 0), None, "refused");
        // Without a window of ours it is asked all the same.
        assert_eq!(tray::host::aside(|| 7), 7);
    }

    #[test]
    fn each_side_has_its_own_edge() {
        let edges = [Side::Bottom, Side::Top, Side::Left, Side::Right].map(edge_of);
        assert_eq!(edges, [ABE_BOTTOM, ABE_TOP, ABE_LEFT, ABE_RIGHT]);
    }
}
