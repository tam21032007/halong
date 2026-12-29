//! The dots under running apps. Each has a visual of its own, so it glides to its
//! app's new place, grows long as the app comes to the front, and the row of
//! icons is not drawn again for it.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! Everything is in physical pixels, from the corner of what they lie on.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::{CompositionColorBrush, Compositor, ContainerVisual, SpriteVisual, Visual};
use windows::core::{HSTRING, Interface, Result};

use super::fades::{color, fade};
use super::spring::{self, Move, Track, at_once2, at_once3};
use crate::config::Rgba;
use crate::layout::RectF;

/// One dot, by the app it belongs to.
#[derive(Clone, PartialEq, Debug)]
pub struct Dot {
    pub key: String,
    pub at: RectF,
    pub color: Rgba,
}

struct Shown {
    dot: Dot,
    visual: SpriteVisual,
    brush: CompositionColorBrush,
    offset: Track,
    size: Track,
}

pub struct Dots {
    c: Compositor,
    layer: ContainerVisual,
    list: HashMap<String, Shown>,
    /// What fades out, and when it is gone.
    fading: Vec<(SpriteVisual, Instant)>,
    pace: f32,
}

impl Dots {
    /// They lie on `parent`, right above what it has `below`.
    pub fn new(c: &Compositor, parent: &ContainerVisual, below: &Visual) -> Result<Dots> {
        let layer = c.CreateContainerVisual()?;
        parent.Children()?.InsertAbove(&layer, below)?;
        Ok(Dots { c: c.clone(), layer, list: HashMap::new(), fading: Vec::new(), pace: 1.0 })
    }

    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace;
    }

    /// Shows these and no others. The first ones are just there; after that each
    /// goes to its new place and length, a new one comes up and one that is no
    /// longer there fades.
    pub fn arrange(&mut self, dots: &[Dot]) -> Result<()> {
        let now = Instant::now();
        let first = self.list.is_empty();
        self.fading.retain(|(v, until)| {
            let stays = now < *until;
            if !stays {
                let _ = self.layer.Children().and_then(|c| c.Remove(v));
            }
            stays
        });
        let m = spring::motion();
        let ms = |t: Duration| t.as_secs_f32() * 1000.0 * self.pace;
        let gone: Vec<String> = self.list.keys().filter(|k| !dots.iter().any(|d| d.key == **k)).cloned().collect();
        for s in gone.iter().filter_map(|k| self.list.remove(k)) {
            s.visual.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, 0.0, ms(m.popover()), 0.0)?)?;
            self.fading.push((s.visual, now + m.popover().mul_f32(self.pace)));
        }
        for d in dots {
            let Some(s) = self.list.get_mut(&d.key) else {
                let s = self.new_one(d)?;
                if !first {
                    s.visual.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, Some(0.0), 1.0, ms(m.content_in()), 0.0)?)?;
                }
                self.list.insert(d.key.clone(), s);
                continue;
            };
            if s.dot.color != d.color {
                s.brush.SetColor(color(d.color))?;
            }
            if s.dot.at != d.at {
                let on = spring::spring(Move::Follow, self.pace);
                s.offset.go3(&s.visual, "Offset", Vector2 { x: d.at.x, y: d.at.y }, on, now)?;
                s.size.go2(&s.visual, "Size", Vector2 { x: d.at.w, y: d.at.h }, on, now)?;
            }
            s.dot = d.clone();
        }
        Ok(())
    }

    /// Round at both ends, however long it is.
    fn new_one(&self, d: &Dot) -> Result<Shown> {
        let c = &self.c;
        let (visual, brush) = (c.CreateSpriteVisual()?, c.CreateColorBrushWithColor(color(d.color))?);
        visual.SetBrush(&brush)?;
        let (offset, size) = (Vector2 { x: d.at.x, y: d.at.y }, Vector2 { x: d.at.w, y: d.at.h });
        visual.StartAnimation(&HSTRING::from("Offset"), &at_once3(c, Vector3 { x: offset.x, y: offset.y, z: 0.0 })?)?;
        visual.StartAnimation(&HSTRING::from("Size"), &at_once2(c, size)?)?;
        let outline = c.CreateRoundedRectangleGeometry()?;
        let q = d.at.w.min(d.at.h) / 2.0;
        outline.SetCornerRadius(Vector2 { x: q, y: q })?;
        let same = c.CreateExpressionAnimationWithExpression(&HSTRING::from("d.Size"))?;
        same.SetReferenceParameter(&HSTRING::from("d"), &visual)?;
        outline.StartAnimation(&HSTRING::from("Size"), &same)?;
        visual.SetClip(&c.CreateGeometricClipWithGeometry(&outline)?)?;
        self.layer.Children()?.InsertAtTop(&visual)?;
        Ok(Shown { dot: d.clone(), visual, brush, offset: Track::new(offset), size: Track::new(size) })
    }
}

/// A sprite as what it is above others.
pub fn as_visual(v: &SpriteVisual) -> Result<Visual> {
    v.cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(key: &str, x: f32, w: f32) -> Dot {
        Dot { key: key.into(), at: RectF { x, y: 34.0, w, h: 3.4 }, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF) }
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn the_dots_shown_are_the_ones_asked_for() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let root = dev.compositor.CreateContainerVisual().unwrap();
        let drawing = dev.compositor.CreateSpriteVisual().unwrap();
        root.Children().unwrap().InsertAtTop(&drawing).unwrap();
        let mut dots = Dots::new(&dev.compositor, &root, &as_visual(&drawing).unwrap()).unwrap();
        dots.arrange(&[dot("a", 0.0, 4.0), dot("b", 42.0, 16.0)]).unwrap();
        // Another comes to the front, one closes, one opens.
        dots.arrange(&[dot("a", 0.0, 16.0), dot("c", 42.0, 4.0)]).unwrap();
        assert_eq!((dots.list.len(), dots.fading.len()), (2, 1));
        assert_eq!(dots.list["a"].dot.at.w, 16.0);
        assert_eq!(dots.layer.Children().unwrap().Count().unwrap(), 3, "one is still fading");
        dots.fading[0].1 = Instant::now();
        dots.arrange(&[]).unwrap();
        assert_eq!((dots.list.len(), dots.layer.Children().unwrap().Count().unwrap()), (0, 2));
    }
}
