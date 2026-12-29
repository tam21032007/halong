//! The window that shows a piece of glass, right behind the one that takes the
//! pointer (its host).
//!
//! A window can only be cut to what may be clicked by cutting off what is drawn
//! too, so a soft shadow, or an icon in the air, had no room. Here the host is
//! cut as tightly as it likes and draws nothing; the stage is larger on every
//! side, and every click goes through it.
//!
//! It follows its host by itself: into another place, in front of other windows,
//! out of sight. So nobody else has to know that there are two.
//!
//! From Smooth (GPL-3.0-only), changed since: `pair` in its shell/src/win.rs.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionPropertySet, Compositor, ContainerVisual};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_EXCLUDED_FROM_PEEK, DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_WNDPROC, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, LWA_ALPHA, RegisterClassExW,
    SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOREDRAW, SWP_NOSENDCHANGING, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
    WM_MOUSEMOVE, WM_NCDESTROY, WM_WINDOWPOSCHANGED, WNDCLASSEXW, WNDPROC, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, Interface, PCWSTR, Result, w};

use crate::layout::RectI;
use crate::monitors;

const WM_MOUSELEAVE: u32 = 0x02A3;

const CLASS: PCWSTR = w!("PixelPerchStage");
/// How much further than its host it reaches on every side (DIP): as far as the
/// shadow goes, with glass that swings past its place.
const ROOM: f32 = 52.0;
/// A host this thin (px) is only the line along the edge that calls a hidden
/// dock: there is nothing to show.
const LINE: i32 = 8;

/// What a host's window procedure needs of a stage.
struct Follower {
    stage: HWND,
    /// Holds everything drawn, in the host's own coordinates.
    base: ContainerVisual,
    /// Where the host is, for glass that shows the desktop's picture.
    place: CompositionPropertySet,
}

/// A window that has glass.
struct Host {
    /// Its own window procedure, which ours stands before.
    own: WNDPROC,
    /// The one it has now comes last: while it gets new glass (Settings at another
    /// size) the old is still there.
    stages: Vec<Rc<Follower>>,
}

thread_local! {
    static HOSTS: RefCell<HashMap<isize, Host>> = RefCell::new(HashMap::new());
}

pub struct Stage {
    host: HWND,
    stage: HWND,
    _target: DesktopWindowTarget,
    base: ContainerVisual,
    place: CompositionPropertySet,
    scale: f32,
}

/// The stage of `host`. A window can outlive the thread's own things, when the
/// thread ends without having closed it.
fn follower(host: HWND) -> Option<Rc<Follower>> {
    HOSTS.try_with(|all| all.try_borrow().ok()?.get(&(host.0 as isize))?.stages.last().cloned()).ok()?
}

/// The window procedure `host` had before it got glass.
fn own_of(host: HWND) -> Option<WNDPROC> {
    HOSTS.try_with(|all| all.try_borrow().ok()?.get(&(host.0 as isize)).map(|h| h.own)).ok()?
}

/// `host` has one more stage from now on; true when it is its first.
fn add(host: HWND, f: Follower) -> bool {
    HOSTS.with_borrow_mut(|all| {
        let f = Rc::new(f);
        if let Some(h) = all.get_mut(&(host.0 as isize)) {
            // Its procedure is ours already: noted as its own, it would call itself.
            h.stages.push(f);
            return false;
        }
        let own = unsafe { std::mem::transmute::<isize, WNDPROC>(GetWindowLongPtrW(host, GWLP_WNDPROC)) };
        all.insert(host.0 as isize, Host { own, stages: vec![f] });
        true
    })
}

/// `stage` is no longer one of `host`'s: its own window procedure, when that was
/// the last.
fn take_off(host: HWND, stage: HWND) -> Option<WNDPROC> {
    HOSTS
        .try_with(|all| {
            let mut all = all.try_borrow_mut().ok()?;
            let h = all.get_mut(&(host.0 as isize))?;
            h.stages.retain(|f| f.stage != stage);
            if h.stages.is_empty() { all.remove(&(host.0 as isize)).map(|h| h.own) } else { None }
        })
        .ok()?
}

/// The window to ask Windows for a picture of `host`: that of our own with glass,
/// as Settings, is empty itself.
pub fn seen_of(host: HWND) -> HWND {
    follower(host).map_or(host, |f| f.stage)
}

/// Pixels in a DIP of ours where `host` is, with the size chosen for everything.
fn scale_of(host: HWND) -> Option<f32> {
    let dpi = unsafe { GetDpiForWindow(host) };
    (dpi > 0).then(|| monitors::window_scale(host, dpi as f32 / 96.0, monitors::size()))
}

/// Where the stage of a host at `host` goes on `screen`, never on the next one,
/// and where the host's corner is in it.
fn place(host: RectI, screen: RectI, room: i32) -> (RectI, (i32, i32)) {
    let r = RectI {
        left: (host.left - room).max(screen.left.min(host.left)),
        top: (host.top - room).max(screen.top.min(host.top)),
        right: (host.right + room).min(screen.right.max(host.right)),
        bottom: (host.bottom + room).min(screen.bottom.max(host.bottom)),
    };
    (r, (host.left - r.left, host.top - r.top))
}

/// Whether there is anything to show of a host.
fn shows(host: RectI, visible: bool) -> bool {
    visible && host.width() > LINE && host.height() > LINE
}

impl Stage {
    /// For the window `host`, of this thread.
    pub fn new(c: &Compositor, host: HWND) -> Result<Stage> {
        register_class();
        unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let instance = GetModuleHandleW(None)?;
            let stage = CreateWindowExW(ex, CLASS, w!(""), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance.into()), None)?;
            let made = (|| -> Result<(DesktopWindowTarget, ContainerVisual)> {
                // Without this a layered window shows nothing.
                SetLayeredWindowAttributes(stage, COLORREF(0), 255, LWA_ALPHA)?;
                let on = BOOL(1);
                for what in [DWMWA_USE_HOSTBACKDROPBRUSH, DWMWA_EXCLUDED_FROM_PEEK] {
                    let _ = DwmSetWindowAttribute(stage, what, (&raw const on).cast(), size_of::<BOOL>() as u32);
                }
                let target = c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(stage, true)?;
                let base = c.CreateContainerVisual()?;
                target.SetRoot(&base)?;
                Ok((target, base))
            })();
            let (target, base) = made.inspect_err(|_| {
                let _ = DestroyWindow(stage);
            })?;
            let place = super::wall::place(c).inspect_err(|_| {
                let _ = DestroyWindow(stage);
            })?;
            if add(host, Follower { stage, base: base.clone(), place: place.clone() }) {
                SetWindowLongPtrW(host, GWLP_WNDPROC, host_proc as *const () as isize);
            }
            let made = Stage { host, stage, _target: target, base, place, scale: scale_of(host).unwrap_or(1.0) };
            follow(host);
            Ok(made)
        }
    }

    /// What is drawn goes in here, in the host's own pixels.
    pub fn base(&self) -> &ContainerVisual {
        &self.base
    }

    /// Where the host is on the screens (`wall::brush`).
    pub fn place(&self) -> &CompositionPropertySet {
        &self.place
    }

    /// Pixels in a DIP where the host is.
    pub fn scale(&self) -> f32 {
        // One that is gone has none any more.
        scale_of(self.host).unwrap_or(self.scale)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Gone already when the host went first.
        let own = take_off(self.host, self.stage);
        unsafe {
            if let Some(own) = own {
                SetWindowLongPtrW(self.host, GWLP_WNDPROC, std::mem::transmute::<WNDPROC, isize>(own));
            }
            let _ = DestroyWindow(self.stage);
        }
        // New glass that came to nothing leaves the old, which didn't follow meanwhile.
        follow(self.host);
    }
}

/// Puts the stage of `host` right behind it, wherever that is now.
fn follow(host: HWND) {
    let Some(f) = follower(host) else { return };
    unsafe {
        let mut r = RECT::default();
        if GetWindowRect(host, &mut r).is_err() {
            return;
        }
        let host_at = RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        if !shows(host_at, IsWindowVisible(host).as_bool()) {
            let _ = SetWindowPos(f.stage, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW);
            return;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(host, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        let screen = RectI { left: m.left, top: m.top, right: m.right, bottom: m.bottom };
        let room = (ROOM * scale_of(host).unwrap_or(1.0)).round() as i32;
        let (at, (x, y)) = place(host_at, screen, room);
        let _ = f.base.SetSize(Vector2 { x: host_at.width() as f32, y: host_at.height() as f32 });
        let _ = f.base.SetOffset(Vector3 { x: x as f32, y: y as f32, z: 0.0 });
        super::wall::moved(&f.place, host_at.left, host_at.top);
        let flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOREDRAW | SWP_NOSENDCHANGING | SWP_SHOWWINDOW;
        if let Err(e) = SetWindowPos(f.stage, Some(host), at.left, at.top, at.width(), at.height(), flags) {
            crate::log::debug(&format!("the glass stays behind its window: {e}"));
        }
    }
}

/// Stands before the host's own window procedure.
unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let own = own_of(hwnd);
    unsafe {
        let Some(own) = own else { return DefWindowProcW(hwnd, msg, wp, lp) };
        if msg == WM_NCDESTROY {
            let _ = HOSTS.try_with(|all| all.try_borrow_mut().ok()?.remove(&(hwnd.0 as isize)));
            SetWindowLongPtrW(hwnd, GWLP_WNDPROC, std::mem::transmute::<WNDPROC, isize>(own));
        }
        let r = CallWindowProcW(own, hwnd, msg, wp, lp);
        match msg {
            WM_WINDOWPOSCHANGED => follow(hwnd),
            // Every window with glass passes here.
            WM_MOUSEMOVE => super::liquid::pointer(across(hwnd, (lp.0 & 0xFFFF) as i16)),
            WM_MOUSELEAVE => super::liquid::pointer(None),
            _ => {}
        }
        r
    }
}

/// How far across its screen a point in `hwnd` is, 0 to 1.
fn across(hwnd: HWND, x: i16) -> Option<f32> {
    let (mut r, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m).ok().ok()?;
    }
    let s = m.rcMonitor;
    Some((r.left + i32::from(x) - s.left) as f32 / (s.right - s.left).max(1) as f32)
}

unsafe extern "system" fn stage_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(stage_proc), hInstance: instance.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassExW(&wc);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_APP};

    const SCREEN: RectI = RectI { left: 1920, top: 0, right: 4480, bottom: 1440 };

    #[test]
    fn the_stage_reaches_round_its_host_but_not_onto_the_next_screen() {
        let island = RectI { left: 2800, top: 0, right: 3600, bottom: 400 };
        let (r, at) = place(island, SCREEN, 60);
        assert_eq!((r.left, r.top, r.right, r.bottom, at), (2740, 0, 3660, 460, (60, 0)));
        let dock = RectI { left: 1920, top: 1300, right: 4480, bottom: 1440 };
        let (r, at) = place(dock, SCREEN, 60);
        assert_eq!((r.left, r.top, r.right, r.bottom, at), (1920, 1240, 4480, 1440, (0, 60)));
    }

    #[test]
    fn a_host_beyond_its_screen_keeps_its_place_on_the_stage() {
        let host = RectI { left: 1900, top: 1400, right: 2100, bottom: 1500 };
        let (r, at) = place(host, SCREEN, 60);
        assert_eq!((r.left + at.0, r.top + at.1), (host.left, host.top));
        assert!(r.right >= host.right && r.bottom >= host.bottom);
    }

    /// Its answer to `WM_APP`, which only its own procedure knows.
    const ANSWER: isize = 7;

    unsafe extern "system" fn answers(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_APP { LRESULT(ANSWER) } else { unsafe { DefWindowProcW(hwnd, msg, wp, lp) } }
    }

    #[test]
    fn a_window_that_gets_new_glass_goes_on_answering() {
        let _thread = crate::ui_thread().unwrap();
        let c = Compositor::new().unwrap();
        // Never shown.
        let host = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 90, 60, None, None, None, None) }.unwrap();
        let mine = answers as *const () as isize;
        unsafe { SetWindowLongPtrW(host, GWLP_WNDPROC, mine) };
        let says = || unsafe { SendMessageW(host, WM_APP, None, None) }.0;
        let first = Stage::new(&c, host).unwrap();
        assert_eq!((says(), seen_of(host)), (ANSWER, first.stage));
        // As Settings does for another size: the new is there before the old goes.
        let second = Stage::new(&c, host).unwrap();
        assert_eq!((says(), seen_of(host)), (ANSWER, second.stage), "with both");
        drop(first);
        assert_eq!((says(), seen_of(host)), (ANSWER, second.stage), "with the new one alone");
        // One that comes to nothing.
        drop(Stage::new(&c, host).unwrap());
        assert_eq!((says(), seen_of(host)), (ANSWER, second.stage), "the old one stays");
        let ours = unsafe { GetWindowLongPtrW(host, GWLP_WNDPROC) };
        drop(second);
        assert_eq!((says(), seen_of(host)), (ANSWER, host));
        assert!(ours != mine && unsafe { GetWindowLongPtrW(host, GWLP_WNDPROC) } == mine, "it is its own again");
        // The window first, as when one is closed.
        let last = (Stage::new(&c, host).unwrap(), Stage::new(&c, host).unwrap());
        unsafe { DestroyWindow(host) }.unwrap();
        assert!(own_of(host).is_none());
        drop(last);
    }

    #[test]
    fn there_is_nothing_to_show_of_a_line_or_of_what_is_hidden() {
        let r = |w, h| RectI { left: 0, top: 0, right: w, bottom: h };
        assert!(shows(r(300, 60), true) && !shows(r(300, 60), false));
        assert!(!shows(r(1920, 2), true) && !shows(r(1, 1), true));
    }
}
