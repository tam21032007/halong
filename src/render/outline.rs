//! A rounded outline, filled a little, that glides from place to place: where a
//! window dragged out of the dock will land. It is a shape of the compositor's
//! (`marks::Frame`), not a drawing, which for a whole screen would take tens of
//! megabytes.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::time::Duration;

use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::Compositor;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{Interface, Result};

use super::device::RenderDevice;
use super::marks::Frame;
use super::spring::{self, Move};
use crate::config::Rgba;
use crate::layout::RectF;

/// How strongly it is filled.
const FILL: f32 = 0.12;

pub struct Outline {
    _target: DesktopWindowTarget,
    frame: Frame,
}

impl Outline {
    /// In the window `hwnd`. It doesn't show yet. `line`: how thick it is (px).
    pub fn new(dev: &RenderDevice, hwnd: HWND, line: f32, colour: Rgba) -> Result<Outline> {
        let c = &dev.compositor;
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)? };
        let (all, frame) = (c.CreateContainerVisual()?, framed(c, line, colour)?);
        all.Children()?.InsertAtTop(&frame.visual)?;
        target.SetRoot(&all)?;
        Ok(Outline { _target: target, frame })
    }

    pub fn is_shown(&self) -> bool {
        self.frame.at().is_some()
    }

    /// Glides to `r` (px in the window) when it shows already, otherwise it comes
    /// up there.
    pub fn go(&mut self, r: RectF, radius: f32) -> Result<()> {
        self.frame.go(r, radius, Some(Move::Follow), spring::motion().popover())
    }

    /// Fades out; how long that takes.
    pub fn hide(&mut self) -> Result<Duration> {
        let time = spring::motion().popover();
        self.frame.hide(time)?;
        Ok(time)
    }
}

fn framed(c: &Compositor, line: f32, colour: Rgba) -> Result<Frame> {
    let mut f = Frame::new(c, line)?;
    f.colour(colour.alpha(1.0))?;
    f.fill(colour.alpha(FILL))?;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With Windows' own compositor, but in no window. How it glides is tested
    /// with the frame.
    #[test]
    fn the_outline_is_understood_by_the_compositor() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut f = framed(&dev.compositor, 3.0, Rgba(0x33, 0x66, 0x99, 0x40)).unwrap();
        let (left, all) = (RectF { x: 0.0, y: 0.0, w: 960.0, h: 1040.0 }, RectF { x: 0.0, y: 0.0, w: 1920.0, h: 1040.0 });
        f.go(left, 12.0, Some(Move::Follow), Duration::ZERO).unwrap();
        f.go(all, 12.0, Some(Move::Follow), Duration::ZERO).unwrap();
        assert_eq!(f.at(), Some((all, 12.0)));
    }
}
