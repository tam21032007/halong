//! What the screenshot picker shows: the picture of the screens stands
//! still, and the shade and the line around the bright part lie over it as
//! plain coloured pieces. A step of a drag only moves those: drawing every
//! screen again at each step is slow on large ones (#263).

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual, VisualCollection};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{Interface, Result};

use super::capture::Shot;
use super::picker::For;
use crate::config::{Rgba, Theme};
use crate::layout::RectF;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_on};

const HINT: &str = k!("Drag over an area, or click a window  ·  Enter takes everything  ·  Esc");
const HINT_COLOUR: &str = k!("Click a colour  ·  Arrow keys go on by a pixel  ·  Esc");
const SHADE: Rgba = Rgba(0, 0, 0, 0x73);
const PILL: Rgba = Rgba(0x1C, 0x1C, 0x1E, 0xE6);
const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
/// Sizes in DIP.
const LINE: f32 = 1.5;
const PILL_H: f32 = 32.0;
const LABEL_H: f32 = 24.0;
/// The widest the size gets.
const LABEL_ROOM: f32 = 180.0;
/// Picking a colour: so many pixels are shown on each side, each this large.
pub const AROUND: usize = 11;
const CELL: f32 = 11.0;
const GLASS_PAD: f32 = 6.0;
/// The colour and its number below them, and how far from the pointer it all is.
const GLASS_FOOT: f32 = 30.0;
const GLASS_AWAY: f32 = 18.0;

/// What is bright, in px from the window's corner.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub part: RectF,
    /// The screen the pointer is on, and its scale.
    pub screen: RectF,
    pub scale: f32,
    /// Nothing is dragged yet: says what can be done.
    pub hint: bool,
    /// The pointer, when it is a colour that is picked.
    pub at: Option<(f32, f32)>,
}

/// The colour as programs write it.
pub fn hex(c: Rgba) -> String {
    format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2)
}

/// The size of what shows the pixels large (DIP).
const fn glass_size() -> (f32, f32) {
    let side = AROUND as f32 * CELL + 2.0 * GLASS_PAD;
    (side, side + GLASS_FOOT)
}

/// A small picture with text on it.
struct Tag {
    visual: SpriteVisual,
    surface: CompositionDrawingSurface,
}

impl Tag {
    fn new(dev: &RenderDevice, w: f32, h: f32) -> Result<Tag> {
        let visual = dev.compositor.CreateSpriteVisual()?;
        let surface = dev.create_surface(w, h)?;
        let brush = dev.compositor.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        visual.SetBrush(&brush)?;
        visual.SetSize(Vector2 { x: w, y: h })?;
        Ok(Tag { visual, surface })
    }
}

pub struct Shade {
    _target: DesktopWindowTarget,
    over: VisualCollection,
    pieces: Vec<SpriteVisual>,
    full: RectF,
    size: Tag,
    /// The size as written, at which scale, and how wide that is.
    written: Option<((i32, i32), f32, f32)>,
    /// The hint, and the screen it was drawn for.
    hint: Option<(Tag, RectF)>,
    /// The pixels around the pointer, for a colour.
    glass: Option<Tag>,
}

fn place(v: &SpriteVisual, r: RectF) -> Result<()> {
    v.SetOffset(Vector3 { x: r.x, y: r.y, z: 0.0 })?;
    v.SetSize(Vector2 { x: r.w, y: r.h })
}

fn style(scale: f32) -> TextStyle {
    TextStyle { size: 13.0 * scale, weight: 600, color: WHITE, align: Align::Center, ..TextStyle::default() }
}

impl Shade {
    /// `scale`: the largest of the screens'.
    pub fn new(dev: &RenderDevice, hwnd: HWND, shot: &Shot, what: For, scale: f32, text: &TextCache, theme: &Theme) -> Result<Shade> {
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, true)? };
        let root = c.CreateContainerVisual()?;
        target.SetRoot(&root)?;
        let over = root.Children()?;

        let full = RectF { x: 0.0, y: 0.0, w: shot.at.width() as f32, h: shot.at.height() as f32 };
        let screens = Tag::new(dev, full.w, full.h)?;
        let picture = upload_pbgra(dev, full.w as u32, full.h as u32, &shot.px)?;
        // Drawn in px: the screens may differ in scale.
        draw_on(&screens.surface, &dev.dwrite, text, theme, 1.0, |p| p.scaled_image(&picture, full))?;
        over.InsertAtTop(&screens.visual)?;

        let brush = |Rgba(r, g, b, a): Rgba| c.CreateColorBrushWithColor(Color { A: a, R: r, G: g, B: b });
        let (dark, line) = (brush(SHADE)?, brush(theme.accent)?);
        let mut pieces = Vec::with_capacity(8);
        for i in 0..8 {
            let v = c.CreateSpriteVisual()?;
            v.SetBrush(if i < 4 { &dark } else { &line })?;
            over.InsertAtTop(&v)?;
            pieces.push(v);
        }
        let size = Tag::new(dev, (LABEL_ROOM * scale).ceil(), (LABEL_H * scale).ceil())?;
        over.InsertAtTop(&size.visual)?;
        let glass = (what == For::Colour).then(|| -> Result<Tag> {
            let (w, h) = glass_size();
            let tag = Tag::new(dev, (w * scale).ceil(), (h * scale).ceil())?;
            over.InsertAtTop(&tag.visual)?;
            Ok(tag)
        });
        Ok(Shade { _target: target, over, pieces, full, size, written: None, hint: None, glass: glass.transpose()? })
    }

    /// Shows the pixels `near` the pointer large, beside it.
    pub fn show_colours(&mut self, look: &Look, near: &[Option<Rgba>], dev: &RenderDevice, text: &TextCache, theme: &Theme) -> Result<()> {
        let (Some(tag), Some(at)) = (&self.glass, look.at) else { return Ok(()) };
        let s = look.scale;
        let (w, h) = glass_size();
        draw_on(&tag.surface, &dev.dwrite, text, theme, s, |p| draw_glass(p, near))?;
        let r = beside(at, (w * s, h * s), GLASS_AWAY * s, look.screen);
        tag.visual.SetOffset(Vector3 { x: r.x.round(), y: r.y.round(), z: 0.0 })?;
        self.say_hint(look, HINT_COLOUR, dev, text, theme)
    }

    pub fn show(&mut self, look: &Look, dev: &RenderDevice, text: &TextCache, theme: &Theme) -> Result<()> {
        let line = (LINE * look.scale).round().max(1.0);
        for (v, r) in self.pieces.iter().zip(pieces(self.full, look.part, line)) {
            place(v, r)?;
        }
        let w = self.write_size(look, dev, text, theme)?;
        let at = label_place(look.part, (w, LABEL_H * look.scale), 8.0 * look.scale, look.screen);
        // On whole pixels: the text stays sharp.
        self.size.visual.SetOffset(Vector3 { x: at.x.round(), y: at.y.round(), z: 0.0 })?;
        self.say_hint(look, HINT, dev, text, theme)
    }

    fn say_hint(&mut self, look: &Look, words: &'static str, dev: &RenderDevice, text: &TextCache, theme: &Theme) -> Result<()> {
        if look.hint && self.hint.as_ref().is_none_or(|(_, screen)| *screen != look.screen) {
            let tag = self.write_hint(look, words, dev, text, theme)?;
            if let Some((old, _)) = self.hint.replace((tag, look.screen)) {
                self.over.Remove(&old.visual)?;
            }
        }
        match &self.hint {
            Some((tag, _)) => tag.visual.SetIsVisible(look.hint),
            None => Ok(()),
        }
    }

    /// Writes the part's size, unless it stands there, and says how wide that is.
    fn write_size(&mut self, look: &Look, dev: &RenderDevice, text: &TextCache, theme: &Theme) -> Result<f32> {
        let (size, s) = ((look.part.w as i32, look.part.h as i32), look.scale);
        if let Some((_, _, w)) = self.written.filter(|w| (w.0, w.1) == (size, s)) {
            return Ok(w);
        }
        let mut w = 0.0;
        self.written = None;
        draw_on(&self.size.surface, &dev.dwrite, text, theme, 1.0, |p| {
            let (words, st) = (format!("{} × {}", size.0, size.1), style(s));
            w = (p.text_width(&words, &st) + 20.0 * s).min(LABEL_ROOM * s);
            pill(p, &words, RectF { x: 0.0, y: 0.0, w, h: LABEL_H * s }, &st);
        })?;
        self.written = Some((size, s, w));
        Ok(w)
    }

    fn write_hint(&self, look: &Look, words: &'static str, dev: &RenderDevice, text: &TextCache, theme: &Theme) -> Result<Tag> {
        let (screen, s) = (look.screen, look.scale);
        let tag = Tag::new(dev, screen.w, (PILL_H * s).ceil())?;
        draw_on(&tag.surface, &dev.dwrite, text, theme, 1.0, |p| {
            let (words, st) = (crate::i18n::tr(words), style(s));
            let w = p.text_width(words, &st) + 36.0 * s;
            pill(p, words, RectF { x: (screen.w - w) / 2.0, y: 0.0, w, h: PILL_H * s }, &st);
        })?;
        tag.visual.SetOffset(Vector3 { x: screen.x, y: (screen.y + screen.h * 0.82).round(), z: 0.0 })?;
        self.over.InsertAtTop(&tag.visual)?;
        Ok(tag)
    }
}

fn pill(p: &mut Painter, words: &str, r: RectF, st: &TextStyle) {
    p.round_rect(r, r.h / 2.0, PILL);
    p.text(words, r, st);
}

/// The pixels as large squares, the one under the pointer framed, and its
/// colour below.
fn draw_glass(p: &mut Painter, near: &[Option<Rgba>]) {
    let (w, h) = glass_size();
    p.round_rect(RectF { x: 0.0, y: 0.0, w, h }, 14.0, Rgba(0x1C, 0x1C, 0x1E, 0xFF));
    for (i, c) in near.iter().enumerate() {
        let (col, row) = ((i % AROUND) as f32, (i / AROUND) as f32);
        if let Some(c) = c {
            p.round_rect(RectF { x: GLASS_PAD + col * CELL, y: GLASS_PAD + row * CELL, w: CELL + 0.6, h: CELL + 0.6 }, 0.0, *c);
        }
    }
    let mid = GLASS_PAD + (AROUND / 2) as f32 * CELL;
    // Seen on any colour: dark around light.
    p.round_rect_stroke(RectF { x: mid - 2.0, y: mid - 2.0, w: CELL + 4.0, h: CELL + 4.0 }, 2.0, 1.0, Rgba(0, 0, 0, 0xB0));
    p.round_rect_stroke(RectF { x: mid - 1.0, y: mid - 1.0, w: CELL + 2.0, h: CELL + 2.0 }, 1.0, 1.0, WHITE);
    let Some(Some(c)) = near.get(near.len() / 2) else { return };
    let cy = h - GLASS_FOOT / 2.0 - 1.0;
    let st = TextStyle { size: 13.0, weight: 600, color: WHITE, mono: true, ..TextStyle::default() };
    let words = hex(*c);
    let tw = p.text_width(&words, &st).ceil();
    let x = (w - tw - 22.0) / 2.0;
    p.circle(x + 7.0, cy, 7.0, *c);
    p.round_rect_stroke(RectF { x, y: cy - 7.0, w: 14.0, h: 14.0 }, 7.0, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x60));
    p.text(&words, RectF { x: x + 22.0, y: cy - 10.0, w: tw + 2.0, h: 20.0 }, &st);
}

/// Beside the pointer, right and below, or on the other side where the screen
/// ends.
fn beside(at: (f32, f32), size: (f32, f32), away: f32, screen: RectF) -> RectF {
    let one = |at: f32, size: f32, from: f32, all: f32| if at + away + size <= from + all { at + away } else { (at - away - size).max(from) };
    RectF { x: one(at.0, size.0, screen.x, screen.w), y: one(at.1, size.1, screen.y, screen.h), w: size.0, h: size.1 }
}

/// The shade around `part` (the first four) and the line around it.
fn pieces(full: RectF, part: RectF, line: f32) -> [RectF; 8] {
    let [top, bottom, left, right] = around(full, part);
    let edge = RectF { x: part.x - line, y: part.y - line, w: part.w + 2.0 * line, h: part.h + 2.0 * line };
    let [a, b, c, d] = around(edge, part);
    [top, bottom, left, right, a, b, c, d]
}

/// What of `out` lies above, below, left and right of `part`.
fn around(out: RectF, part: RectF) -> [RectF; 4] {
    let (right, bottom) = (out.x + out.w, out.y + out.h);
    let (x0, x1) = (part.x.clamp(out.x, right), (part.x + part.w).clamp(out.x, right));
    let (y0, y1) = (part.y.clamp(out.y, bottom), (part.y + part.h).clamp(out.y, bottom));
    [
        RectF { h: y0 - out.y, ..out },
        RectF { y: y1, h: bottom - y1, ..out },
        RectF { x: out.x, y: y0, w: x0 - out.x, h: y1 - y0 },
        RectF { x: x1, y: y0, w: right - x1, h: y1 - y0 },
    ]
}

/// Where the size goes: under the part's right end, or inside it when there
/// is no room below.
fn label_place(part: RectF, size: (f32, f32), gap: f32, screen: RectF) -> RectF {
    let below = part.y + part.h + gap;
    let y = if below + size.1 <= screen.y + screen.h { below } else { part.y + part.h - gap - size.1 };
    let x = (part.x + part.w - size.0).min(screen.x + screen.w - gap - size.0).max(screen.x + gap);
    RectF { x, y: y.max(screen.y), w: size.0, h: size.1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn r(x: f32, y: f32, w: f32, h: f32) -> RectF {
        RectF { x, y, w, h }
    }

    fn over(list: &[RectF], x: f32, y: f32) -> usize {
        list.iter().filter(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h).count()
    }

    #[test]
    fn all_but_the_part_is_dark_once() {
        let full = r(0.0, 0.0, 64.0, 40.0);
        // In the middle, in a corner, everything, and a window past the edges.
        for part in [r(10.0, 8.0, 20.0, 12.0), r(0.0, 0.0, 5.0, 5.0), full, r(-8.0, -8.0, 40.0, 60.0), r(50.0, 30.0, 40.0, 40.0)] {
            let p = pieces(full, part, 2.0);
            assert!(p.iter().all(|r| r.w >= 0.0 && r.h >= 0.0), "{p:?}");
            let edge = r(part.x - 2.0, part.y - 2.0, part.w + 4.0, part.h + 4.0);
            for (x, y) in (0..40).flat_map(|y| (0..64).map(move |x| (x as f32 + 0.5, y as f32 + 0.5))) {
                let bright = over(&[part], x, y);
                assert_eq!(over(&p[..4], x, y), 1 - bright, "shade at {x}, {y} around {part:?}");
                assert_eq!(over(&p[4..], x, y), over(&[edge], x, y) - bright, "line at {x}, {y} around {part:?}");
            }
        }
    }

    #[test]
    fn a_colour_is_written_as_programs_read_it() {
        let c = Rgba(0x7A, 0xA2, 0x07, 0xFF);
        assert_eq!((hex(c).as_str(), Rgba::parse(&hex(c))), ("#7AA207", Some(c)));
    }

    #[test]
    fn the_large_pixels_stay_on_the_screen_and_off_the_pointer() {
        let screen = r(-1920.0, 0.0, 1920.0, 1080.0);
        for at in [(-1920.0, 0.0), (-1.0, 1079.0), (-960.0, 540.0), (-1.0, 0.0), (-1900.0, 1079.0)] {
            let b = beside(at, (130.0, 160.0), 18.0, screen);
            assert!(b.x >= -1920.0 && b.y >= 0.0 && b.x + b.w <= 0.0 && b.y + b.h <= 1080.0, "{at:?}: {b:?}");
            assert!(!b.contains(at.0, at.1), "{at:?}: {b:?}");
        }
    }

    #[test]
    #[ignore = "a picture to look at"]
    fn picture_colour_glass() {
        let (w, h) = glass_size();
        crate::ui::painter::shot::take("colour-glass", w as u32, h as u32, |p| {
            let near: Vec<_> = (0..AROUND * AROUND).map(|i| {
                let (x, y) = (i % AROUND, i / AROUND);
                (x + y < 18).then(|| if x > y { Rgba(0x7A, 0xA2, 0xF7, 0xFF) } else { Rgba(0xF0, 0xF0 - (y * 14) as u8, 0xE0, 0xFF) })
            }).collect();
            draw_glass(p, &near);
        });
    }

    #[test]
    fn the_size_stays_on_the_screen() {
        let screen = RectF { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 };
        let l = label_place(RectF { x: 10.0, y: 10.0, w: 300.0, h: 200.0 }, (80.0, 24.0), 8.0, screen);
        assert_eq!((l.x, l.y), (230.0, 218.0));
        let l = label_place(screen, (80.0, 24.0), 8.0, screen);
        assert!(l.y + l.h <= 1080.0 && l.x + l.w <= 1920.0);
        let tiny = label_place(RectF { x: 0.0, y: 0.0, w: 5.0, h: 5.0 }, (80.0, 24.0), 8.0, screen);
        assert!(tiny.x >= 0.0);
    }
}
