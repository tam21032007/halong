//! Cards that glide over a darkened screen, beneath what Windows itself puts
//! on the window (live pictures of other windows): Alt+Tab.
//!
//! Each piece of a card is drawn once, on a surface no larger than it needs.
//! After that the compositor only puts the cards elsewhere, larger, smaller
//! or fainter: while they glide nothing is drawn at all.
//!
//! ```text
//! root (ContainerVisual, at the screen's corner)
//! ├── back (ContainerVisual, as large as the screen: how dark it is)
//! │   ├── backdrop (host-backdrop blur, where Windows can)
//! │   └── dark
//! ├── a lamp (SpriteVisual: a light in any colour, behind the cards)
//! └── a card (ContainerVisual: its place, size and how much of it shows)
//!     └── its pieces (SpriteVisual each)
//! ```

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    CompositionBrush, CompositionColorBrush, CompositionDrawingSurface, CompositionStretch, CompositionSurfaceBrush, Compositor, ContainerVisual, InsetClip, SpriteVisual,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::core::{BOOL, Interface, Result};

use super::device::RenderDevice;
use super::fades::color;
use crate::config::{Backdrop, Rgba, Theme};
use crate::layout::RectF;

/// Everything behind the cards is blurred (where Windows can) and darkened.
pub const DARK: Rgba = Rgba(0, 0, 0, 0x8C);
pub const DARK_ON_BLUR: Rgba = Rgba(0, 0, 0, 0x66);

pub struct Cards {
    _target: Option<DesktopWindowTarget>,
    compositor: Compositor,
    root: ContainerVisual,
    back: ContainerVisual,
}

/// What a piece shows.
pub enum Look<'a> {
    /// One colour.
    Plain(Rgba),
    /// A drawing, stretched over the piece.
    Drawn(&'a CompositionDrawingSurface),
    /// A drawing whose edges, this many px wide, are not stretched.
    Framed(&'a CompositionDrawingSurface, f32),
}

struct Piece {
    visual: SpriteVisual,
    /// Where it was put (px from the card's corner), and how large it is.
    at: RectF,
    /// What is cut off at its right.
    cut: Option<InsetClip>,
}

pub struct Card {
    whole: ContainerVisual,
    row: ContainerVisual,
    pieces: Vec<Piece>,
}

/// A light behind the cards, whose colour can change at any moment.
pub struct Lamp {
    visual: SpriteVisual,
    row: ContainerVisual,
    colour: CompositionColorBrush,
}

fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { x, y, z: 0.0 }
}

impl Cards {
    /// On window `hwnd`; the screen that is darkened is at `at` (px) in it.
    pub fn new(dev: &RenderDevice, hwnd: HWND, theme: &Theme, at: RectF) -> Result<Cards> {
        let blur = theme.backdrop == Backdrop::Glass && super::blur_behind();
        let mut cards = Cards::nowhere(&dev.compositor, blur, at)?;
        let interop: ICompositorDesktopInterop = dev.compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        target.SetRoot(&cards.root)?;
        if blur {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
            }
        }
        cards._target = Some(target);
        Ok(cards)
    }

    /// The same, in no window yet.
    fn nowhere(c: &Compositor, blur: bool, at: RectF) -> Result<Cards> {
        let root = c.CreateContainerVisual()?;
        root.SetOffset(v3(at.x, at.y))?;
        let back = c.CreateContainerVisual()?;
        back.SetSize(v2(at.w, at.h))?;
        back.SetOpacity(0.0)?;
        root.Children()?.InsertAtBottom(&back)?;
        let sheet = |brush: CompositionBrush| -> Result<()> {
            let s = c.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            s.SetBrush(&brush)?;
            back.Children()?.InsertAtTop(&s)
        };
        if blur {
            // Dark, whatever the theme: it is darkened below.
            sheet(super::glass::behind(c, true)?)?;
        }
        sheet(c.CreateColorBrushWithColor(color(if blur { DARK_ON_BLUR } else { DARK }))?.cast()?)?;
        Ok(Cards { _target: None, compositor: c.clone(), root, back })
    }

    /// How far the screen behind is darkened (0 to 1).
    pub fn dim(&self, far: f32) -> Result<()> {
        self.back.SetOpacity(far)
    }

    /// A light, behind all cards: `shape` says how much of it is where.
    pub fn lamp(&self, shape: &CompositionDrawingSurface) -> Result<Lamp> {
        let colour = self.compositor.CreateColorBrush()?;
        let through = self.compositor.CreateMaskBrush()?;
        through.SetSource(&colour)?;
        through.SetMask(&self.drawn(shape)?)?;
        let visual = self.compositor.CreateSpriteVisual()?;
        visual.SetBrush(&through)?;
        visual.SetOpacity(0.0)?;
        self.root.Children()?.InsertAbove(&visual, &self.back)?;
        Ok(Lamp { visual, row: self.root.clone(), colour })
    }

    /// A new card, in front of the others.
    pub fn card(&self) -> Result<Card> {
        let whole = self.compositor.CreateContainerVisual()?;
        whole.SetOpacity(0.0)?;
        self.root.Children()?.InsertAtTop(&whole)?;
        Ok(Card { whole, row: self.root.clone(), pieces: Vec::new() })
    }

    /// Puts `card` in front of the others.
    pub fn raise(&self, card: &Card) -> Result<()> {
        let all = self.root.Children()?;
        all.Remove(&card.whole)?;
        all.InsertAtTop(&card.whole)
    }

    fn drawn(&self, s: &CompositionDrawingSurface) -> Result<CompositionSurfaceBrush> {
        let b = self.compositor.CreateSurfaceBrushWithSurface(s)?;
        b.SetStretch(CompositionStretch::Fill)?;
        Ok(b)
    }

    fn brush(&self, look: Look) -> Result<CompositionBrush> {
        match look {
            Look::Plain(c) => self.compositor.CreateColorBrushWithColor(color(c))?.cast(),
            Look::Drawn(s) => self.drawn(s)?.cast(),
            Look::Framed(s, edge) => {
                let b = self.compositor.CreateNineGridBrush()?;
                b.SetSource(&self.drawn(s)?)?;
                b.SetInsets(edge)?;
                b.cast()
            }
        }
    }

    /// Puts a piece on `card`, over those it has: at `r` (px from the card's
    /// corner). Which one it is.
    pub fn piece(&self, card: &mut Card, r: RectF, look: Look) -> Result<usize> {
        let visual = self.compositor.CreateSpriteVisual()?;
        visual.SetBrush(&self.brush(look)?)?;
        visual.SetOffset(v3(r.x, r.y))?;
        visual.SetSize(v2(r.w, r.h))?;
        card.whole.Children()?.InsertAtTop(&visual)?;
        card.pieces.push(Piece { visual, at: r, cut: None });
        Ok(card.pieces.len() - 1)
    }

    /// Piece `i` shows something else from now on.
    pub fn repaint(&self, card: &Card, i: usize, look: Look) -> Result<()> {
        card.pieces[i].visual.SetBrush(&self.brush(look)?)
    }

    /// Piece `i` can be cut off at its right from now on.
    pub fn cuttable(&self, card: &mut Card, i: usize) -> Result<()> {
        let clip = self.compositor.CreateInsetClip()?;
        card.pieces[i].visual.SetClip(&clip)?;
        card.pieces[i].cut = Some(clip);
        Ok(())
    }
}

impl Card {
    /// Its corner is at `at` (px), it is `scale` as large as it was made, and
    /// `shows` (0 to 1) of it can be seen.
    pub fn place(&self, at: (f32, f32), scale: f32, shows: f32) -> Result<()> {
        self.whole.SetOffset(v3(at.0, at.1))?;
        self.whole.SetScale(Vector3 { x: scale, y: scale, z: 1.0 })?;
        self.whole.SetOpacity(shows)
    }

    /// Nothing of it shows.
    pub fn hide(&self) -> Result<()> {
        self.whole.SetOpacity(0.0)
    }

    /// How much of piece `i` shows, of what shows of the card.
    pub fn light(&self, i: usize, shows: f32) -> Result<()> {
        self.pieces[i].visual.SetOpacity(shows)
    }

    /// Piece `i` is `scale` as large (across, down) as it was put there. The
    /// point `of` it (0 to 1, across and down) stays where it is, but for
    /// `nudge` (px).
    pub fn turn(&self, i: usize, scale: (f32, f32), of: (f32, f32), nudge: (f32, f32)) -> Result<()> {
        let Piece { visual, at, .. } = &self.pieces[i];
        let place = |at: f32, long: f32, of: f32, k: f32| at + long * of * (1.0 - k);
        visual.SetOffset(v3(place(at.x, at.w, of.0, scale.0) + nudge.0, place(at.y, at.h, of.1, scale.1) + nudge.1))?;
        visual.SetScale(Vector3 { x: scale.0, y: scale.1, z: 1.0 })
    }

    /// Where piece `i` was put (px).
    pub fn at(&self, i: usize) -> RectF {
        self.pieces[i].at
    }

    /// `much` (px, of the piece as it was put there) of piece `i` is cut off.
    pub fn cut(&self, i: usize, much: f32) -> Result<()> {
        self.pieces[i].cut.as_ref().map_or(Ok(()), |c| c.SetRightInset(much))
    }
}

impl Lamp {
    pub fn out(&self) -> Result<()> {
        self.visual.SetOpacity(0.0)
    }

    /// It is at `r` (px), in this colour, and `shows` (0 to 1) of it can be seen.
    pub fn place(&self, r: RectF, c: Rgba, shows: f32) -> Result<()> {
        self.colour.SetColor(color(c))?;
        self.visual.SetOffset(v3(r.x, r.y))?;
        self.visual.SetSize(v2(r.w, r.h))?;
        self.visual.SetOpacity(shows)
    }
}

impl Drop for Lamp {
    fn drop(&mut self) {
        if let Err(e) = self.row.Children().and_then(|c| c.Remove(&self.visual)) {
            crate::log::debug(&format!("a light stays: {e}"));
        }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        let gone = self.row.Children().and_then(|c| c.Remove(&self.whole));
        if let Err(e) = gone {
            crate::log::debug(&format!("a card stays: {e}"));
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Cards with Windows' own compositor, but in no window.
    pub fn nowhere(dev: &RenderDevice) -> Cards {
        Cards::nowhere(&dev.compositor, false, RectF { x: 0.0, y: 0.0, w: 1920.0, h: 1080.0 }).unwrap()
    }

    #[test]
    fn cards_their_pieces_and_the_light_are_understood_by_the_compositor() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cards = nowhere(&dev);
        let surface = dev.create_surface(20.0, 20.0).unwrap();
        let lamp = cards.lamp(&surface).unwrap();
        let mut card = cards.card().unwrap();
        let r = RectF { x: 10.0, y: 20.0, w: 100.0, h: 40.0 };
        let i = cards.piece(&mut card, r, Look::Drawn(&surface)).unwrap();
        cards.piece(&mut card, r, Look::Framed(&surface, 5.0)).unwrap();
        cards.piece(&mut card, r, Look::Plain(DARK)).unwrap();
        cards.cuttable(&mut card, i).unwrap();
        cards.repaint(&card, i, Look::Plain(DARK)).unwrap();
        let other = cards.card().unwrap();
        cards.raise(&card).unwrap();
        cards.dim(0.5).unwrap();
        lamp.place(r, Rgba(1, 2, 3, 0xFF), 0.7).unwrap();
        card.place((5.0, 6.0), 0.62, 1.0).unwrap();
        card.cut(i, 12.0).unwrap();
        // Twice as large around its right end, and half around its left.
        card.turn(i, (2.0, 2.0), (1.0, 0.5), (0.0, 0.0)).unwrap();
        let at = card.pieces[i].visual.Offset().unwrap();
        assert_eq!((at.x, at.y, card.at(i)), (-90.0, 0.0, r));
        card.turn(i, (0.5, 0.5), (0.0, 0.5), (0.25, 0.0)).unwrap();
        assert_eq!(card.pieces[i].visual.Offset().unwrap().x, 10.25);
        // Dark behind, the light over it, then the cards.
        assert_eq!(cards.root.Children().unwrap().Count().unwrap(), 4);
        drop((lamp, card, other));
        assert_eq!(cards.root.Children().unwrap().Count().unwrap(), 1, "what goes leaves nothing behind");
    }
}
