//! Light at the edge of the screen where the pointer touches the place of a
//! hidden dock: something answers at once, and the dock comes out of it.
//!
//! The hidden dock's window is only a line along the edge, so the light has one
//! of its own for as long as it shines. The pointer and every click go through it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::Once;
use std::time::Duration;

use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, LWA_ALPHA, RegisterClassExW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR, Result, w};

use super::geometry::Side;
use crate::config::Rgba;
use crate::layout::RectI;
use crate::render::device::RenderDevice;
use crate::render::{play, spring};

const CLASS: PCWSTR = w!("PixelPerchTouch");
/// How large the light is, along the edge and across it (DIP). Half of it is
/// beyond the edge.
const LONG: f32 = 620.0;
const WIDE: f32 = 150.0;
/// How strong it is.
const LIGHT: f32 = 0.55;
/// The light has gone out by the time its window goes.
const AFTER: Duration = Duration::from_millis(60);

/// The light while it shines.
pub struct Touch {
    hwnd: HWND,
    _target: DesktopWindowTarget,
}

/// Where the window of the light goes for a pointer at `at` on a dock's `side` of
/// `screen`, never on the next screen, and the light's middle in it (px).
fn place(at: (i32, i32), screen: RectI, scale: f32, side: Side) -> (RectI, (f32, f32)) {
    let half = |dip: f32| (dip * scale / 2.0).round() as i32;
    let (x, y) = match side {
        Side::Bottom => (at.0, screen.bottom),
        Side::Top => (at.0, screen.top),
        Side::Left => (screen.left, at.1),
        Side::Right => (screen.right, at.1),
    };
    let (w, h) = if side.is_vertical() { (half(WIDE), half(LONG)) } else { (half(LONG), half(WIDE)) };
    let r = RectI { left: (x - w).max(screen.left), top: (y - h).max(screen.top), right: (x + w).min(screen.right), bottom: (y + h).min(screen.bottom) };
    (r, ((x - r.left) as f32, (y - r.top) as f32))
}

impl Touch {
    /// Lights up, right behind the window `dock`; and how long until it can go.
    /// `None` where nothing is to move.
    pub fn show(dev: &RenderDevice, dock: HWND, at: (i32, i32), screen: RectI, scale: f32, side: Side, accent: Rgba) -> Result<Option<(Touch, Duration)>> {
        let time = spring::motion().bloom();
        if time.is_zero() {
            return Ok(None);
        }
        let (r, middle) = place(at, screen, scale, side);
        register_class();
        unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(ex, CLASS, w!(""), WS_POPUP, r.left, r.top, r.width(), r.height(), None, None, Some(instance.into()), None)?;
            // Without this a layered window shows nothing.
            let ready = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).and_then(|_| light(dev, hwnd, r, scale, side, middle, accent, time));
            let target = ready.inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            let shown = Touch { hwnd, _target: target };
            SetWindowPos(hwnd, Some(dock), r.left, r.top, r.width(), r.height(), SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
            Ok(Some((shown, time + AFTER)))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn light(dev: &RenderDevice, hwnd: HWND, r: RectI, scale: f32, side: Side, middle: (f32, f32), accent: Rgba, time: Duration) -> Result<DesktopWindowTarget> {
    let c = &dev.compositor;
    let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)? };
    let root = c.CreateContainerVisual()?;
    root.SetSize(windows::Foundation::Numerics::Vector2 { x: r.width() as f32, y: r.height() as f32 })?;
    target.SetRoot(&root)?;
    let size = if side.is_vertical() { (WIDE * scale, LONG * scale) } else { (LONG * scale, WIDE * scale) };
    let col = Rgba(accent.0, accent.1, accent.2, (LIGHT * 255.0) as u8);
    root.Children()?.InsertAtTop(&play::touch(c, size, middle, col, spring::span(time, 1.0))?)?;
    Ok(target)
}

impl Drop for Touch {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: instance.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 1920, top: 0, right: 4480, bottom: 1440 };

    #[test]
    fn the_light_is_round_the_pointer_and_only_on_its_own_screen() {
        // At a corner, beside another screen.
        let (r, middle) = place((1925, 1439), SCREEN, 1.25, Side::Bottom);
        assert_eq!((r.left, r.right, r.bottom), (1920, 1925 + 388, 1440));
        assert_eq!((r.left as f32 + middle.0, r.top as f32 + middle.1), (1925.0, 1440.0), "in the middle of the edge");
        assert_eq!(r.height(), 94, "the half that can be seen");
        for (side, at) in [(Side::Top, (3000, 0)), (Side::Left, (1920, 700)), (Side::Right, (4479, 700))] {
            let (r, (x, y)) = place(at, SCREEN, 1.0, side);
            assert!(r.left >= SCREEN.left && r.top >= SCREEN.top && r.right <= SCREEN.right && r.bottom <= SCREEN.bottom, "{side:?}");
            assert_eq!(if side.is_vertical() { (r.width(), r.height()) } else { (r.height(), r.width()) }, (75, 620), "{side:?}");
            assert!(x >= 0.0 && y >= 0.0 && x <= r.width() as f32 && y <= r.height() as f32, "{side:?}");
        }
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn the_light_is_understood_by_the_compositor() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        play::touch(&dev.compositor, (620.0, 150.0), (300.0, 75.0), Rgba(0x33, 0x66, 0x99, 0x8C), spring::span(Duration::from_millis(420), 1.0)).unwrap();
    }
}
