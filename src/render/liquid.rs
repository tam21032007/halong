//! Glass as if it were liquid: nearly clear in the middle, with an edge that is
//! thick like a lens. What is behind shows sharp, and the more blurred, bright
//! and lively the nearer it is to the edge; light falls on the rim from one side
//! and leaves it on the other, and a dark line inside gives it thickness.
//!
//! How solid it is goes from hardly there to tinted, with the slider that has
//! that for the other glass. The light can come from where the pointer is.
//!
//! All of it is pictures that are stretched in their middle, made once for a
//! corner: nothing is drawn while anything moves.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Composition::{CompositionBrush, CompositionEffectSourceParameter, CompositionPropertySet, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Direct2D::CLSID_D2D1Composite;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COMPOSITE_MODE_DESTINATION_IN;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

use super::device::RenderDevice;
use super::glass::{self, Rim, Saturation};
use super::shade;
use super::spring::{self, Move};
use crate::config::{Backdrop, Liquid, OPACITY_MIN, Rgba, Theme};

/// How far the edge's blur reaches inwards (DIP).
const EDGE: f32 = 15.0;
/// What the blur washed out of the colours comes back, and more of it than on
/// frosted glass: an edge like a lens gathers light.
const LIVELY: f32 = 1.65;
/// Where the light comes from while nobody follows the pointer: 0 is the left.
const FROM_LEFT: f32 = 0.3;

/// What is in front of the blur, and how much of that is in the middle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Look {
    pub blur: f32,
    /// How opaque the tint is.
    pub tint: f32,
}

/// Glass this solid (0 to 1). Dark glass always has some of its tint: light
/// words would be lost over a bright window.
pub fn look(strength: f32, dark: bool) -> Look {
    let least = OPACITY_MIN / 100.0;
    let t = ((strength - least) / (1.0 - least)).clamp(0.0, 1.0);
    let b = (t / 0.6).min(1.0);
    let tint = if dark { 0.26 + 0.60 * t } else { 0.10 + 0.72 * t.powf(1.3) };
    Look { blur: b * b * (3.0 - 2.0 * b), tint }
}

/// How the glass of this theme is liquid, if it is, and Windows lets one see
/// what is behind.
pub fn of(t: &Theme) -> Option<Liquid> {
    t.liquid.filter(|_| t.backdrop == Backdrop::Glass && super::blur_behind())
}

/// The tint of liquid glass, top and bottom.
pub fn shades(t: &Theme, l: Liquid) -> (Rgba, Rgba) {
    let dark = t.is_dark();
    let a = look(l.strength, dark).tint;
    let of = |a: f32| Rgba(t.tint.0, t.tint.1, t.tint.2, (a.min(1.0) * 255.0).round() as u8);
    (of(a), of(a + 0.05))
}

/// "behind", livelier, through "mask": Direct2D's Composite, destination in.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Masked {
    behind: CompositionEffectSourceParameter,
    mask: CompositionEffectSourceParameter,
}

impl IGraphicsEffect_Impl for Masked_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Masked_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Masked_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1Composite)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        if i == 0 { PropertyValue::CreateUInt32(D2D1_COMPOSITE_MODE_DESTINATION_IN.0 as u32)?.cast() } else { Err(E_INVALIDARG.into()) }
    }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> {
        match i {
            0 => IGraphicsEffect::from(Saturation { amount: LIVELY, source: self.behind.clone() }).cast(),
            1 => self.mask.cast(),
            _ => Err(E_INVALIDARG.into()),
        }
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(2)
    }
}

/// What a picture or brush was made for: the corner (px), the scale and one
/// more thing, in hundredths, and the compositor it belongs to.
type For = (u32, u32, u32);
/// Never let go of, as in `glass`.
type Kept<T> = ManuallyDrop<(Compositor, For, T)>;

thread_local! {
    /// The last few that were made.
    static BEHIND: RefCell<Vec<Kept<CompositionBrush>>> = const { RefCell::new(Vec::new()) };
    static LIGHTS: RefCell<Vec<Kept<[CompositionBrush; 2]>>> = const { RefCell::new(Vec::new()) };
    /// Where the light comes from, for all glass there is: "x", 0 left to 1 right.
    static LIGHT: RefCell<Option<ManuallyDrop<(Compositor, CompositionPropertySet)>>> = const { RefCell::new(None) };
    /// Where it was last told to come from.
    static LAST: Cell<f32> = const { Cell::new(FROM_LEFT) };
}
const MOST_KEPT: usize = 8;
/// A step of the light nobody would see, as a part of the screen.
const STEP: f32 = 0.015;

/// Whether the light goes where the pointer is.
static FOLLOWS: AtomicBool = AtomicBool::new(false);

/// One of those kept for this, or one made now.
fn kept<T: Clone>(all: &mut Vec<Kept<T>>, c: &Compositor, of: For, make: impl FnOnce() -> Result<T>) -> Result<T> {
    if let Some(m) = all.iter().find(|m| m.0 == *c && m.1 == of) {
        return Ok(m.2.clone());
    }
    let made = make()?;
    if all.len() >= MOST_KEPT {
        all.remove(0);
    }
    all.push(ManuallyDrop::new((c.clone(), of, made.clone())));
    Ok(made)
}

fn hundredths(v: f32) -> u32 {
    (v * 100.0).round() as u32
}

/// What is behind the window, blurred near the edge of glass with this corner
/// (px), `wide` px far, and as much as `middle` says inside.
fn behind(dev: &RenderDevice, corner: f32, wide: f32, middle: f32) -> Result<CompositionBrush> {
    BEHIND.with_borrow_mut(|all| {
        let of = (corner as u32, hundredths(wide), hundredths(middle));
        kept(all, &dev.compositor, of, || {
            let c = &dev.compositor;
            let [behind, mask] = ["behind", "mask"].map(HSTRING::from);
            let effect: IGraphicsEffect = Masked { behind: CompositionEffectSourceParameter::Create(&behind)?, mask: CompositionEffectSourceParameter::Create(&mask)? }.into();
            let brush = c.CreateEffectFactory(&effect)?.CreateBrush()?;
            brush.SetSourceParameter(&behind, &c.CreateHostBackdropBrush()?)?;
            let n = side(corner);
            // It is kept, and outlives the window it is made for.
            brush.SetSourceParameter(&mask, &shade::nine_grid(dev.lasting(), n, corner, &edge_pixels(n, corner, wide, middle))?)?;
            brush.cast()
        })
    })
}

/// The light on the edge of glass with this corner (px), from the left and from
/// the right.
fn lights(dev: &RenderDevice, corner: f32, scale: f32, dark: bool) -> Result<[CompositionBrush; 2]> {
    LIGHTS.with_borrow_mut(|all| {
        kept(all, &dev.compositor, (corner as u32, hundredths(scale), dark as u32), || {
            let n = side(corner);
            let from = |x: f32| shade::nine_grid(dev.lasting(), n, corner, &light_pixels(n, corner, scale, x, if dark { 0.8 } else { 1.0 }))?.cast();
            Ok([from(-0.5)?, from(0.5)?])
        })
    })
}

/// A picture for glass with this corner: a little in its middle can be stretched.
fn side(corner: f32) -> u32 {
    (corner * 2.0).ceil() as u32 + 2
}

/// The corner (px) pictures are made for, for glass this large with corners this
/// round. There must be room for two of them side by side.
pub fn corner(size: (f32, f32), radius: f32) -> f32 {
    radius.min(size.0 / 2.0).min(size.1 / 2.0).max(1.0).floor()
}

/// What makes one piece of glass liquid: its light on the edge, and what is
/// behind it as `wear` dresses it.
pub struct Lens {
    /// Lies on the glass, where otherwise its rim does.
    pub visual: ContainerVisual,
    from: [SpriteVisual; 2],
    worn: Option<(f32, f32, Liquid, bool)>,
}

impl Lens {
    pub fn new(c: &Compositor) -> Result<Lens> {
        let full = Vector2 { x: 1.0, y: 1.0 };
        let visual = c.CreateContainerVisual()?;
        visual.SetRelativeSizeAdjustment(full)?;
        visual.SetIsVisible(false)?;
        let one = || -> Result<SpriteVisual> {
            let v = c.CreateSpriteVisual()?;
            v.SetRelativeSizeAdjustment(full)?;
            visual.Children()?.InsertAtTop(&v)?;
            Ok(v)
        };
        let from = [one()?, one()?];
        Ok(Lens { visual, from, worn: None })
    }

    /// Makes the glass liquid: `backdrop` shows what is behind, `rim` is its thin
    /// line. `corner` as from `corner()`, px.
    pub fn wear(&mut self, dev: &RenderDevice, backdrop: &SpriteVisual, rim: &Rim, corner: f32, scale: f32, l: Liquid, dark: bool) -> Result<()> {
        let want = Some((corner, scale, l, dark));
        if self.worn == want {
            return Ok(());
        }
        let first = self.worn.is_none();
        self.worn = want;
        let middle = look(l.strength, dark).blur;
        let back = behind(dev, corner, if l.edge { EDGE * scale } else { 1.0 }, middle).or_else(|e| {
            crate::log::debug(&format!("glass that isn't liquid: {e}"));
            glass::behind(&dev.compositor, dark)
        })?;
        backdrop.SetBrush(&back)?;
        self.visual.SetIsVisible(l.edge)?;
        rim.visual.SetIsVisible(!l.edge)?;
        if l.edge {
            for (v, b) in self.from.iter().zip(lights(dev, corner, scale, dark)?) {
                v.SetBrush(&b)?;
            }
        }
        // Tied to it only now: most glass is never liquid.
        if first {
            let light = light(&dev.compositor)?;
            for (v, formula) in self.from.iter().zip(["1 - l.x", "l.x"]) {
                let a = dev.compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
                a.SetReferenceParameter(&HSTRING::from("l"), &light)?;
                v.StartAnimation(&HSTRING::from("Opacity"), &a)?;
            }
        }
        Ok(())
    }

    /// The corner (px) it is made for now.
    pub fn corner(&self) -> Option<f32> {
        self.worn.map(|w| w.0)
    }

    /// The glass is of another kind, and its backdrop somebody else's.
    pub fn put_off(&mut self, rim: &Rim) -> Result<()> {
        if self.worn.take().is_some() {
            self.visual.SetIsVisible(false)?;
            rim.visual.SetIsVisible(true)?;
            for v in &self.from {
                v.StopAnimation(&HSTRING::from("Opacity"))?;
                v.SetBrush(None::<&CompositionBrush>)?;
            }
        }
        Ok(())
    }
}

/// Lays `v` exactly over the shape `g`, whatever that does. Pictures with an edge
/// belong to the glass, not to the visual it is cut from.
pub fn lay_over(c: &Compositor, v: &windows::UI::Composition::Visual, g: &CompositionRoundedRectangleGeometry) -> Result<()> {
    v.SetRelativeSizeAdjustment(Vector2 { x: 0.0, y: 0.0 })?;
    for (name, formula) in [("Offset", "Vector3(g.Offset.X, g.Offset.Y, 0)"), ("Size", "g.Size")] {
        let a = c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
        a.SetReferenceParameter(&HSTRING::from("g"), g)?;
        v.StartAnimation(&HSTRING::from(name), &a)?;
    }
    Ok(())
}

fn light(c: &Compositor) -> Result<CompositionPropertySet> {
    LIGHT.with_borrow_mut(|kept| {
        if let Some(l) = kept.as_ref().filter(|l| l.0 == *c) {
            return Ok(l.1.clone());
        }
        let set = c.CreatePropertySet()?;
        set.InsertScalar(&HSTRING::from("x"), FROM_LEFT)?;
        *kept = Some(ManuallyDrop::new((c.clone(), set.clone())));
        Ok(set)
    })
}

/// Whether the light goes with the pointer from now on.
pub fn follow_pointer(on: bool) {
    if FOLLOWS.swap(on, Ordering::Relaxed) && !on {
        send_light(FROM_LEFT);
    }
}

/// The pointer is on some glass, `at` a part of the screen's width from the left,
/// or has left it.
pub fn pointer(at: Option<f32>) {
    if FOLLOWS.load(Ordering::Relaxed) {
        send_light(at.unwrap_or(FROM_LEFT).clamp(0.0, 1.0));
    }
}

fn send_light(x: f32) {
    if !moves(LAST.get(), x) {
        return;
    }
    LAST.set(x);
    LIGHT.with_borrow(|kept| {
        let Some(l) = kept.as_ref() else { return };
        if let Err(e) = spring::send1(&l.1, "x", x, spring::spring(Move::Shrink, 1.0)) {
            crate::log::debug(&format!("the light stays where it is: {e}"));
        }
    });
}

/// Whether the light going from `from` to `to` can be seen.
fn moves(from: f32, to: f32) -> bool {
    (from - to).abs() >= STEP || (to == FROM_LEFT && from != to)
}

/// How far inside the edge of a rounded square a point is, and which way is out.
fn inside(x: u32, y: u32, n: u32, corner: f32) -> (f32, (f32, f32)) {
    let half = n as f32 / 2.0;
    let (px, py) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
    let (qx, qy) = (px.abs() - half + corner, py.abs() - half + corner);
    let round = qx.max(0.0).hypot(qy.max(0.0));
    let out = if round > 0.001 {
        (qx.max(0.0) / round * px.signum(), qy.max(0.0) / round * py.signum())
    } else if qx > qy {
        (px.signum(), 0.0)
    } else {
        (0.0, py.signum())
    };
    (corner - round - qx.max(qy).min(0.0), out)
}

fn pixels(n: u32, mut f: impl FnMut(u32, u32) -> [f32; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            out.extend(f(x, y).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
        }
    }
    out
}

/// How much of the blurred picture shows: all of it at the edge, `middle` inside.
fn edge_pixels(n: u32, corner: f32, wide: f32, middle: f32) -> Vec<u8> {
    pixels(n, |x, y| {
        let (d, _) = inside(x, y, n, corner);
        let near = (1.0 - (d / wide).clamp(0.0, 1.0)).powi(2);
        [(middle + (1.0 - middle) * near) * (d + 0.5).clamp(0.0, 1.0); 4]
    })
}

/// Light on the edge that falls in from above and from `x` (-1 left, 1 right).
fn light_pixels(n: u32, corner: f32, s: f32, x: f32, strong: f32) -> Vec<u8> {
    let long = x.hypot(1.0);
    let from = (x / long, -1.0 / long);
    pixels(n, |px, py| {
        let (d, out) = inside(px, py, n, corner);
        let there = (d + 0.5).clamp(0.0, 1.0);
        // 1 where the light falls on the edge, -1 where it leaves the glass.
        let a = out.0 * from.0 + out.1 * from.1;
        let line = (1.0 - ((d - 0.7 * s) / (0.85 * s)).abs()).clamp(0.0, 1.0);
        let rim = line * (0.22 + 0.78 * a.abs().powf(1.4) * if a > 0.0 { 1.0 } else { 0.72 });
        let glow = (-d.max(0.0) / (4.5 * s)).exp() * (0.10 + 0.26 * a.max(0.0) + 0.20 * (-a).max(0.0));
        let white = ((rim * 0.95 + glow) * strong).min(1.0) * there;
        let dark = (-((d - 2.6 * s) / (1.6 * s)).powi(2)).exp() * (0.10 + 0.10 * (1.0 - a.abs())) * strong * there;
        [white, white, white, white + dark * (1.0 - white)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_goes_from_hardly_there_to_tinted() {
        for dark in [false, true] {
            let all: Vec<Look> = [0.2, 0.35, 0.5, 0.62, 0.8, 1.0].map(|s| look(s, dark)).to_vec();
            assert!(all.windows(2).all(|w| w[1].blur >= w[0].blur && w[1].tint > w[0].tint), "{all:?}");
            assert!(all[0].blur == 0.0 && all[5].blur == 1.0, "sharp in the middle at first");
        }
        assert!(look(0.2, false).tint < 0.12 && look(0.2, true).tint > 0.2, "light words need something behind them");
    }

    #[test]
    fn the_blur_is_whole_at_the_edge_and_less_inside() {
        let (n, corner) = (side(24.0), 24.0);
        let px = edge_pixels(n, corner, 15.0, 0.2);
        let at = |x: u32, y: u32| px[((y * n + x) * 4 + 3) as usize];
        assert_eq!(at(0, 0), 0, "outside the round corner is nothing");
        assert!(at(n / 2, 1) > 200 && at(n / 2, 8) > at(n / 2, 14), "{} {} {}", at(n / 2, 1), at(n / 2, 8), at(n / 2, 14));
        assert_eq!(at(n / 2, n / 2), 51, "a fifth");
        assert!((0..n * n).all(|i| px[(i * 4) as usize] == px[(i * 4 + 3) as usize]), "white, premultiplied");
    }

    #[test]
    fn the_light_sets_out_only_where_it_can_be_seen_to_move_and_always_comes_home() {
        assert!(moves(0.3, 0.4) && !moves(0.4, 0.405) && moves(FROM_LEFT + 0.005, FROM_LEFT) && !moves(FROM_LEFT, FROM_LEFT));
    }

    #[test]
    fn a_corner_leaves_room_for_the_one_beside_it() {
        assert_eq!((corner((200.0, 45.0), 40.0), corner((400.0, 300.0), 28.0), corner((3.0, 0.0), 9.0)), (22.0, 28.0, 1.0));
    }

    #[test]
    fn light_falls_on_the_side_it_comes_from_and_leaves_opposite() {
        let (n, corner) = (side(24.0), 24.0);
        let white = |x: f32| {
            let px = light_pixels(n, corner, 1.0, x, 1.0);
            // Along the rounded corners, a little inside.
            let at = |x: u32, y: u32| u32::from(px[((y * n + x) * 4) as usize]);
            let near = |cx: u32, cy: u32| (0..4).flat_map(|i| (0..4).map(move |j| (cx + i, cy + j))).map(|(x, y)| at(x, y)).max().unwrap();
            (near(6, 6), near(n - 10, 6), near(n / 2, n / 2 - 2))
        };
        let (left, right) = (white(-0.5), white(0.5));
        assert!(left.0 > left.1 + 20 && right.1 > right.0 + 20, "{left:?} {right:?}");
        assert!(left.2 < 25, "clear in the middle: {left:?}");
        let px = light_pixels(n, corner, 1.0, 0.0, 1.0);
        assert!(px.chunks_exact(4).all(|p| p[0] <= p[3] && p[0] == p[2]), "premultiplied");
    }
}
