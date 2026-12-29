//! Drawings don't run ahead of the graphics card. For each one it hasn't got to
//! yet the driver takes new memory, and it keeps the most it ever needed: when
//! Start or the island opens, dozens of small pictures are drawn at once, and that
//! alone left 3 to 4 MB behind for good.
//!
//! So whoever draws waits until the card is done with the drawing before the last
//! one. That is hardly ever to wait for: 0.3 ms at the most, 4 ms for 360 drawings.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct2D::{ID2D1Device, ID2D1DeviceContext};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_ASYNC_GETDATA_DONOTFLUSH, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, ID3D11Device, ID3D11DeviceContext, ID3D11Query,
};
use windows::core::BOOL;

/// So many drawings may be on their way.
const AHEAD: usize = 1;
/// A card that is busy with a game isn't waited for any longer: nothing here is to
/// stand still for some memory.
const PATIENCE: Duration = Duration::from_millis(2);

struct Pace {
    /// What is drawn with, to know its drawings by.
    d2d: ID2D1Device,
    d3d: ID3D11Device,
    context: ID3D11DeviceContext,
    /// One mark behind each drawing that may not be done yet, the oldest first.
    marks: VecDeque<ID3D11Query>,
    /// Marks the card has passed, to be used again.
    spare: Vec<ID3D11Query>,
}

thread_local! {
    /// The devices this thread draws with: that of the dock and the island, and
    /// those of windows that have one of their own (`RenderDevice::own`).
    static PACES: RefCell<Vec<Pace>> = const { RefCell::new(Vec::new()) };
}

/// From now on this thread draws with `d2d`, which stands on `d3d`.
pub fn follow(d2d: &ID2D1Device, d3d: &ID3D11Device) {
    let Ok(context) = (unsafe { d3d.GetImmediateContext() }) else { return };
    PACES.with_borrow_mut(|all| all.push(Pace { d2d: d2d.clone(), d3d: d3d.clone(), context, marks: VecDeque::new(), spare: Vec::new() }));
}

/// It is drawn with no more. Until this is said the device can't go.
pub fn leave(d2d: &ID2D1Device) {
    // The thread's own things may be gone already, when the program ends.
    let _ = PACES.try_with(|all| all.try_borrow_mut().map(|mut all| all.retain(|p| p.d2d != *d2d)));
}

/// Something was drawn on a surface with `ctx`.
pub fn drew(ctx: &ID2D1DeviceContext) {
    let Ok(d2d) = (unsafe { ctx.GetDevice() }) else { return };
    PACES.with_borrow_mut(|all| {
        if let Some(p) = all.iter_mut().find(|p| p.d2d == d2d) {
            p.drew();
        }
    });
}

impl Pace {
    fn drew(&mut self) {
        let Some(mark) = self.spare.pop().or_else(|| self.new_mark()) else { return };
        unsafe {
            self.context.End(&mark);
            self.context.Flush();
        }
        self.marks.push_back(mark);
        let since = Instant::now();
        while too_many(self.marks.len(), since.elapsed()) {
            if self.is_passed() {
                self.spare.extend(self.marks.pop_front());
            } else {
                std::thread::yield_now();
            }
        }
        // Out of patience: the newest mark stands for those before it.
        while self.marks.len() > AHEAD {
            self.marks.pop_front();
        }
    }

    fn new_mark(&self) -> Option<ID3D11Query> {
        let mut mark = None;
        unsafe { self.d3d.CreateQuery(&D3D11_QUERY_DESC { Query: D3D11_QUERY_EVENT, MiscFlags: 0 }, Some(&mut mark)) }.ok()?;
        mark
    }

    /// Whether the card is past the oldest mark. A device that is gone is past all
    /// of them (`lost.rs` hears of it from the drawing itself).
    fn is_passed(&self) -> bool {
        let Some(mark) = self.marks.front() else { return true };
        let mut passed = BOOL(0);
        let asked = unsafe { self.context.GetData(mark, Some((&raw mut passed).cast()), size_of::<BOOL>() as u32, D3D11_ASYNC_GETDATA_DONOTFLUSH.0 as u32) };
        asked.is_err() || passed.as_bool()
    }
}

/// Whether to wait on with `on_the_way` drawings that aren't done, after `waited`.
fn too_many(on_the_way: usize, waited: Duration) -> bool {
    on_the_way > AHEAD && waited < PATIENCE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Rgba, Theme};
    use crate::layout::RectF;
    use crate::render::device::RenderDevice;
    use crate::ui::painter::{TextCache, draw_on};

    #[test]
    fn only_the_drawing_before_the_last_is_waited_for_and_never_long() {
        assert!(!too_many(0, Duration::ZERO) && !too_many(AHEAD, Duration::ZERO));
        assert!(too_many(AHEAD + 1, Duration::ZERO));
        assert!(!too_many(AHEAD + 9, PATIENCE), "a game has the card");
        assert!(PATIENCE < Duration::from_millis(5), "a frame has 16, or 7 on a fast screen");
    }

    #[test]
    fn many_drawings_at_once_need_no_more_than_a_few_marks() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let own = dev.own();
        let draw = |dev: &RenderDevice, times: usize| {
            let (text, theme) = (TextCache::default(), Theme::default());
            let surface = dev.create_surface(64.0, 64.0).unwrap();
            for _ in 0..times {
                draw_on(&surface, &dev.dwrite, &text, &theme, 1.0, |p| p.round_rect(RectF { x: 4.0, y: 4.0, w: 40.0, h: 40.0 }, 6.0, Rgba(1, 2, 3, 255))).unwrap();
            }
        };
        let marks = |dev: &RenderDevice| PACES.with_borrow(|all| all.iter().find(|p| p.d2d == dev.d2d).map(|p| (p.marks.len(), p.spare.len())));
        draw(&dev, 40);
        assert_eq!(marks(&own), Some((0, 0)), "each device has its own");
        let (on_the_way, spare) = marks(&dev).unwrap();
        assert!(on_the_way + spare > 0, "it was this device that drew");
        assert!(on_the_way <= AHEAD && on_the_way + spare <= AHEAD + 1, "they are used again");
        draw(&own, 3);
        let d2d = own.d2d.clone();
        drop(own);
        assert!(PACES.with_borrow(|all| all.iter().all(|p| p.d2d != d2d)), "nothing holds one that is gone");
        leave(&dev.d2d);
    }
}
