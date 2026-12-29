//! Glass that shows the desktop's picture instead of what is behind it now
//! (`[general] glass = "wallpaper"`): one small, blurred picture of all screens
//! (`wallpaper::behind`), of which every piece of glass shows the part it lies
//! on. The compositor finds that part by itself, in a formula of where the
//! window and the glass in it are, so nothing is drawn while anything moves.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::Foundation::Numerics::Vector2;
use windows::Graphics::SizeInt32;
use windows::UI::Composition::{CompositionBrush, CompositionDrawingSurface, CompositionPropertySet, CompositionStretch, Compositor, Visual};
use windows::core::{HSTRING, Interface, Result};

use super::device::RenderDevice;
use super::image::upload_pbgra;
use crate::config::Theme;
use crate::layout::RectF;
use crate::ui::painter::{TextCache, draw_on};
use crate::wallpaper::behind::{self, Small};

/// The picture, and where it lies: "at" is its corner on the screens, "step" how
/// many pixels there one of its own takes. Never let go of, as in `glass`.
struct Wall {
    c: Compositor,
    surface: CompositionDrawingSurface,
    place: CompositionPropertySet,
}

thread_local! {
    static WALL: RefCell<Option<ManuallyDrop<Wall>>> = const { RefCell::new(None) };
}

/// Where a window is on the screens ("at"), for the glass in it.
pub fn place(c: &Compositor) -> Result<CompositionPropertySet> {
    let p = c.CreatePropertySet()?;
    p.InsertVector2(&HSTRING::from("at"), Vector2 { x: 0.0, y: 0.0 })?;
    Ok(p)
}

/// The window has moved there (px on the screens).
pub fn moved(p: &CompositionPropertySet, x: i32, y: i32) {
    let _ = p.InsertVector2(&HSTRING::from("at"), Vector2 { x: x as f32, y: y as f32 });
}

fn wall<R>(dev: &RenderDevice, f: impl FnOnce(&Wall) -> Result<R>) -> Result<R> {
    // One picture for all windows, which outlives them.
    let dev = dev.lasting();
    WALL.with_borrow_mut(|kept| {
        if kept.as_ref().is_none_or(|w| w.c != dev.compositor) {
            let c = dev.compositor.clone();
            let place = place(&c)?;
            place.InsertVector2(&HSTRING::from("step"), Vector2 { x: 1.0, y: 1.0 })?;
            let made = Wall { surface: dev.create_surface(1.0, 1.0)?, c, place };
            if let Some(small) = behind::small() {
                made.show(dev, &small)?;
            }
            *kept = Some(ManuallyDrop::new(made));
        }
        match kept {
            Some(w) => f(w),
            None => Err(windows::core::Error::empty()),
        }
    })
}

impl Wall {
    /// Draws it into the surface everything shows already.
    fn show(&self, dev: &RenderDevice, small: &Small) -> Result<()> {
        let (w, h) = (small.w as u32, small.h as u32);
        let picture = upload_pbgra(dev, w, h, &small.px)?;
        self.surface.Resize(SizeInt32 { Width: w as i32, Height: h as i32 })?;
        let all = RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 };
        draw_on(&self.surface, &dev.dwrite, &TextCache::default(), &Theme::default(), 1.0, |p| p.scaled_image(&picture, all))?;
        moved(&self.place, small.at.0, small.at.1);
        self.place.InsertVector2(&HSTRING::from("step"), Vector2 { x: small.step as f32, y: small.step as f32 })
    }
}

/// The formula for where the picture begins, seen from the glass: `n` visuals lie
/// in each other between the window and the glass, each at its own place.
fn formula(n: usize) -> String {
    let sum = |side: char| (0..n).map(|i| format!(" - v{i}.Offset.{side}")).collect::<String>();
    format!("Vector2(w.at.X - o.at.X{}, w.at.Y - o.at.Y{})", sum('X'), sum('Y'))
}

/// What shows through a piece of glass. `window`: where its window is (`place`);
/// `inside`: the visuals between that and the glass, itself the last.
pub fn brush(dev: &RenderDevice, window: &CompositionPropertySet, inside: &[Visual]) -> Result<CompositionBrush> {
    wall(dev, |w| {
        let b = w.c.CreateSurfaceBrushWithSurface(&w.surface)?;
        b.SetStretch(CompositionStretch::None)?;
        b.SetHorizontalAlignmentRatio(0.0)?;
        b.SetVerticalAlignmentRatio(0.0)?;
        let step = w.c.CreateExpressionAnimationWithExpression(&HSTRING::from("w.step"))?;
        step.SetReferenceParameter(&HSTRING::from("w"), &w.place)?;
        b.StartAnimation(&HSTRING::from("Scale"), &step)?;
        let at = w.c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula(inside.len())))?;
        at.SetReferenceParameter(&HSTRING::from("w"), &w.place)?;
        at.SetReferenceParameter(&HSTRING::from("o"), window)?;
        for (i, v) in inside.iter().enumerate() {
            at.SetReferenceParameter(&HSTRING::from(format!("v{i}")), v)?;
        }
        b.StartAnimation(&HSTRING::from("Offset"), &at)?;
        b.cast()
    })
}

/// There is another picture (`AppEvent::WallpaperBehind`).
pub fn came(dev: &RenderDevice) {
    let Some(small) = behind::small() else { return };
    // Nobody has asked for it yet: it is drawn when somebody does.
    if WALL.with_borrow(Option::is_none) {
        return;
    }
    if let Err(e) = wall(dev, |w| w.show(dev, &small)) {
        crate::log::debug(&format!("the desktop's picture isn't in the glass: {e}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_formula_takes_away_every_place_between_the_window_and_the_glass() {
        assert_eq!(formula(0), "Vector2(w.at.X - o.at.X, w.at.Y - o.at.Y)");
        assert_eq!(formula(2), "Vector2(w.at.X - o.at.X - v0.Offset.X - v1.Offset.X, w.at.Y - o.at.Y - v0.Offset.Y - v1.Offset.Y)");
    }

    #[test]
    fn a_piece_of_glass_gets_its_part_of_the_picture_and_another_picture_later() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let window = place(&dev.compositor).unwrap();
        moved(&window, 200, 900);
        let outer: Visual = dev.compositor.CreateContainerVisual().unwrap().cast().unwrap();
        let glass = dev.compositor.CreateSpriteVisual().unwrap();
        let made = brush(&dev, &window, &[outer, glass.cast().unwrap()]).unwrap();
        glass.SetBrush(&made).unwrap();
        for (w, h) in [(4, 2), (6, 3)] {
            let small = Small { w, h, px: vec![0xFF; w * h * 4], at: (-1920, 0), step: 480 };
            let size = wall(&dev, |kept| {
                kept.show(&dev, &small)?;
                kept.surface.SizeInt32()
            });
            assert_eq!(size.unwrap(), SizeInt32 { Width: w as i32, Height: h as i32 });
        }
        // The next piece shows the same surface.
        assert!(brush(&dev, &window, &[]).is_ok());
    }
}
