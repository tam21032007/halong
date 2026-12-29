//! A drawing of a dock that failed is tried again, a few times. What was drawn before
//! stays on the screen then, and nobody would draw anew until something else happens:
//! an app would be there without its button for up to a minute.
//!
//! Not when the graphics device has gone: then all of it is dead, and the program
//! starts again (`render/lost.rs`).

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::HRESULT;

use crate::render::lost::may_pass;

/// Waits for the next try, on the dock's own window.
pub(super) const TIMER_AGAIN: usize = 26;
/// How long before each of them (ms). There are no more.
const TRIES: [u32; 3] = [500, 1000, 2000];

/// What is to be done about the timer after a drawing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Then {
    Nothing,
    After(u32),
    Stop,
}

/// How often one dock has tried.
#[derive(Default)]
pub struct Again {
    tries: usize,
    waits: bool,
}

impl Again {
    /// A drawing has ended, `failed` with this.
    fn drawn(&mut self, failed: Option<HRESULT>) -> Then {
        match failed {
            None => {
                self.tries = 0;
                if std::mem::take(&mut self.waits) { Then::Stop } else { Then::Nothing }
            }
            // One that comes in between for something else puts nothing off.
            Some(_) if self.waits => Then::Nothing,
            // Only a drawing that works gives new tries.
            Some(code) if may_pass(code) && self.tries < TRIES.len() => {
                (self.tries, self.waits) = (self.tries + 1, true);
                Then::After(TRIES[self.tries - 1])
            }
            Some(_) => Then::Nothing,
        }
    }

    /// The same for the dock in this window, with its timer.
    pub fn after(&mut self, hwnd: HWND, failed: Option<HRESULT>) {
        match self.drawn(failed) {
            Then::Nothing => {}
            Then::After(ms) => unsafe {
                SetTimer(Some(hwnd), TIMER_AGAIN, ms, None);
            },
            Then::Stop => stop(hwnd),
        }
    }

    /// The time for the next try has come.
    pub fn begins(&mut self, hwnd: HWND) {
        self.waits = false;
        stop(hwnd);
    }

    /// The dock is out of sight: it is drawn when it comes back.
    pub fn forget(&mut self, hwnd: HWND) {
        if std::mem::take(self).waits {
            stop(hwnd);
        }
    }
}

fn stop(hwnd: HWND) {
    unsafe {
        let _ = KillTimer(Some(hwnd), TIMER_AGAIN);
    }
}

/// What is really on a surface.
#[cfg(test)]
pub(super) mod pixels {
    use crate::render::device::RenderDevice;
    use windows::UI::Composition::CompositionDrawingSurface;
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Texture2D};
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop2;
    use windows::core::Interface;

    /// Its upper left corner, `w` by `h` px, row by row: blue, green, red, alpha.
    pub fn of(dev: &RenderDevice, s: &CompositionDrawingSurface, w: u32, h: u32) -> Vec<[u8; 4]> {
        let texture = |usage, access| unsafe {
            let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, CPUAccessFlags: access, ..Default::default() };
            let mut t: Option<ID3D11Texture2D> = None;
            dev.d3d.CreateTexture2D(&desc, None, Some(&mut t)).unwrap();
            t.unwrap()
        };
        let (copy, read) = (texture(D3D11_USAGE_DEFAULT, 0), texture(D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32));
        unsafe {
            s.cast::<ICompositionDrawingSurfaceInterop2>().unwrap().CopySurface(&copy, 0, 0, Some(&RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 })).unwrap();
            let c = dev.d3d.GetImmediateContext().unwrap();
            c.CopyResource(&read, &copy);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let row = |y: u32| std::slice::from_raw_parts((m.pData as *const u8).add((y * m.RowPitch) as usize).cast::<[u8; 4]>(), w as usize);
            let all = (0..h).flat_map(|y| row(y).to_vec()).collect();
            c.Unmap(&read, 0);
            all
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Rgba, Theme};
    use crate::layout::RectF;
    use crate::render::device::RenderDevice;
    use crate::ui::painter::{TextCache, draw_on};
    use windows::UI::Composition::CompositionDrawingSurface;
    use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
    use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED;

    const SIDE: u32 = 16;

    /// The colour in the middle of a surface: blue, green, red.
    fn colour(dev: &RenderDevice, s: &CompositionDrawingSurface) -> [u8; 3] {
        let [b, g, r, _] = pixels::of(dev, s, SIDE, SIDE)[(SIDE / 2 * SIDE + SIDE / 2) as usize];
        [b, g, r]
    }

    /// With Windows' own compositor and a failure that is made up: the surface is to be
    /// drawn while another one is being drawn, which Windows refuses.
    #[test]
    fn a_failed_drawing_leaves_the_old_picture() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let (text, theme) = (TextCache::default(), Theme::default());
        let (dock, other) = (dev.create_surface(SIDE as f32, SIDE as f32).unwrap(), dev.create_surface(SIDE as f32, SIDE as f32).unwrap());
        let whole = RectF { x: 0.0, y: 0.0, w: SIDE as f32, h: SIDE as f32 };
        let fill = |c: Rgba| draw_on(&dock, &dev.dwrite, &text, &theme, 1.0, |p| p.round_rect(whole, 0.0, c)).map_err(|e| e.code());
        let (red, green) = (Rgba(0xFF, 0, 0, 0xFF), Rgba(0, 0xFF, 0, 0xFF));
        fill(red).unwrap();
        assert_eq!(colour(&dev, &dock), [0, 0, 0xFF]);
        let mut failed = Ok(());
        draw_on(&other, &dev.dwrite, &text, &theme, 1.0, |_| failed = fill(green)).unwrap();
        let code = failed.unwrap_err();
        assert_eq!(colour(&dev, &dock), [0, 0, 0xFF], "still red, and nobody would say so: {code:?}");
        // It may pass, and a moment later the same drawing works.
        let mut again = Again::default();
        assert_eq!(again.drawn(Some(code)), Then::After(TRIES[0]));
        fill(green).unwrap();
        assert_eq!((again.drawn(None), colour(&dev, &dock)), (Then::Stop, [0, 0xFF, 0]));
    }

    #[test]
    fn a_transient_failure_retries_only_the_failed_bar() {
        let (mut a, mut b) = (Again::default(), Again::default());
        assert_eq!((a.drawn(Some(E_FAIL)), b.drawn(None)), (Then::After(500), Then::Nothing));
        // A drawing for something else fails too: the try stays where it was.
        assert_eq!(a.drawn(Some(E_FAIL)), Then::Nothing);
        a.waits = false;
        assert_eq!((a.drawn(None), a.tries, a.waits), (Then::Nothing, 0, false), "it worked, and that was it");
        // Drawn for something else before the try: that isn't needed any more.
        a.drawn(Some(E_FAIL));
        assert_eq!((a.drawn(None), a.tries), (Then::Stop, 0));
    }

    #[test]
    fn a_lost_device_never_starts_local_retries() {
        for code in [DXGI_ERROR_DEVICE_REMOVED, HRESULT(0x8899000C_u32 as i32), E_INVALIDARG] {
            let mut a = Again::default();
            assert_eq!((a.drawn(Some(code)), a.tries), (Then::Nothing, 0), "{code:?}");
        }
    }

    #[test]
    fn persistent_failure_stops_at_the_budget() {
        let mut a = Again::default();
        let mut waits = Vec::new();
        for _ in 0..10 {
            if let Then::After(ms) = a.drawn(Some(E_FAIL)) {
                waits.push(ms);
            }
            // The timer has come; later each minute the clock draws, and that fails too.
            a.waits = false;
        }
        assert_eq!(waits, TRIES);
        // It works once, and may fail again some other day.
        a.drawn(None);
        assert_eq!(a.drawn(Some(E_FAIL)), Then::After(500));
    }
}
