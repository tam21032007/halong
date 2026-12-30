//! Glass as if it were liquid: smoothly blurred throughout so nothing behind
//! clashes with what is written on it, tone-mapped and lively so it stays
//! readable and clear over bright white and dark windows alike, with a crisp
//! Fresnel rim that catches light at opposite corners and can follow the
//! pointer.
//!
//! All of it is a single colour-matrix effect on the backdrop plus two rim
//! pictures made once for a corner and stretched in their middle: nothing is
//! drawn while anything moves.

use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionPropertySet, CompositionRoundedRectangleGeometry, Compositor, ContainerVisual, SpriteVisual,
};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Direct2D::CLSID_D2D1ColorMatrix;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

use super::device::RenderDevice;
use super::glass::Rim;
use super::shade;
use super::spring::{self, Move};
use crate::config::{Backdrop, Liquid, OPACITY_MIN, Rgba, Theme, accent, palette};

/// Where the light comes from while nobody follows the pointer: 0 is the left.
const FROM_LEFT: f32 = 0.25;
/// Rec. 709 luminance weights for saturation inside the colour matrix.
const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];
/// Colour vibrancy and luminance window of the blurred backdrop: vivid enough
/// that colours behind glow like crystal, while pure white under dark glass and
/// pure black under light glass stay in a readable band.
const TONE_DARK: (f32, f32, f32) = (2.25, 0.52, 0.01);
const TONE_LIGHT: (f32, f32, f32) = (2.00, 0.56, 0.40);
/// Liquid glass transmits light, so its shadow stays lighter and cleaner over
/// white windows than frosted glass's.
const SHADOW_DARK: f32 = 0.48;
const SHADOW_LIGHT: f32 = 0.34;

/// How opaque the tint is of glass this solid (0 to 1). What is behind is blurred
/// whatever the slider says: sharp words there would run into those on the glass.
fn density(strength: f32, dark: bool) -> f32 {
    let least = OPACITY_MIN / 100.0;
    let t = ((strength - least) / (1.0 - least)).clamp(0.0, 1.0);
    if dark { 0.26 + 0.62 * t } else { 0.30 + 0.60 * t }
}

/// How dark the shadow of liquid glass is, for dark and light themes.
pub fn shadow(dark: bool) -> f32 {
    if dark { SHADOW_DARK } else { SHADOW_LIGHT }
}

/// How the glass of this theme is liquid, if it is, and Windows lets one see
/// what is behind.
pub fn of(t: &Theme) -> Option<Liquid> {
    t.liquid.filter(|_| t.backdrop == Backdrop::Glass && super::blur_behind())
}

/// The same for glass that is about to be made. Windows doesn't promise the effect
/// that keeps what is behind in a readable band: without it the tint is too thin for
/// words over a white window, and the glass is the frosted one, all of it.
pub fn made_with(c: &Compositor, t: &Theme) -> Option<Liquid> {
    of(t).filter(|_| {
        let made = behind(c, t.is_dark());
        if let Err(e) = &made {
            crate::log::debug(&format!("glass that isn't liquid: {e}"));
        }
        made.is_ok()
    })
}

/// The tint of liquid glass, top and bottom, deepening subtly towards the
/// bottom to give curved glass volume without washing out over white.
pub fn shades(t: &Theme, l: Liquid) -> (Rgba, Rgba) {
    let dark = t.is_dark();
    let a = density(l.strength, dark);
    let alpha = |v: f32| (v.clamp(0.0, 0.96) * 255.0).round() as u8;
    let top = Rgba(t.tint.0, t.tint.1, t.tint.2, alpha(a));
    if dark {
        let [r, g, b] = [t.tint.0, t.tint.1, t.tint.2].map(|v| (f32::from(v) * 0.76).round() as u8);
        return (top, Rgba(r, g, b, alpha(a + 0.07)));
    }
    let (h, s, lum) = palette::hsl(t.tint);
    let c = accent::mix(t.tint, palette::from_hsl(h, (s * 1.15).min(0.35), lum * 0.935), 0.6);
    (top, Rgba(c.0, c.1, c.2, alpha(a + 0.06)))
}

/// Row-major 5x4 Direct2D colour matrix combining saturation `sat` with linear
/// luminance compression `c' = scale * c + offset`. Preserves full chroma
/// headroom on colourful pixels while clamping neutral white and black.
fn tone_matrix(sat: f32, scale: f32, offset: f32) -> [f32; 20] {
    let inv = 1.0 - sat;
    let [wr, wg, wb] = LUMA;
    let r = [scale * (sat + inv * wr), scale * (inv * wr), scale * (inv * wr), 0.0];
    let g = [scale * (inv * wg), scale * (sat + inv * wg), scale * (inv * wg), 0.0];
    let b = [scale * (inv * wb), scale * (inv * wb), scale * (sat + inv * wb), 0.0];
    let a = [0.0, 0.0, 0.0, 1.0];
    let o = [offset, offset, offset, 0.0];
    [
        r[0], r[1], r[2], r[3],
        g[0], g[1], g[2], g[3],
        b[0], b[1], b[2], b[3],
        a[0], a[1], a[2], a[3],
        o[0], o[1], o[2], o[3],
    ]
}

/// Direct2D ColorMatrix over "behind": saturates and tone-maps in one GPU pass.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Tone {
    matrix: [f32; 20],
    source: CompositionEffectSourceParameter,
}

impl IGraphicsEffect_Impl for Tone_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Tone_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Tone_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1ColorMatrix)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        match i {
            0 => PropertyValue::CreateSingleArray(&self.matrix)?.cast(),
            1 => PropertyValue::CreateUInt32(D2D1_COLORMATRIX_ALPHA_MODE_PREMULTIPLIED.0 as u32)?.cast(),
            2 => PropertyValue::CreateBoolean(true)?.cast(),
            _ => Err(E_INVALIDARG.into()),
        }
    }
    fn GetSource(&self, i: u32) -> Result<IGraphicsEffectSource> {
        if i == 0 { self.source.cast() } else { Err(E_INVALIDARG.into()) }
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// What a light picture was made for: the corner (px), the scale (hundredths)
/// and dark or light.
type For = (u32, u32, u32);
/// Never let go of at thread exit, as in `glass`.
type Kept<T> = ManuallyDrop<(Compositor, For, T)>;
type Made = ManuallyDrop<(Compositor, CompositionBrush)>;

thread_local! {
    /// The two backdrop brushes there are, for light and dark liquid glass.
    static BEHIND: RefCell<[Option<Made>; 2]> = const { RefCell::new([None, None]) };
    /// The last few rim light pairs that were made.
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
        // The compositor is alive here, so the evicted entry can be freed cleanly.
        drop(ManuallyDrop::into_inner(all.remove(0)));
    }
    all.push(ManuallyDrop::new((c.clone(), of, made.clone())));
    Ok(made)
}

fn hundredths(v: f32) -> u32 {
    (v * 100.0).round() as u32
}

/// What is behind liquid glass: smoothly blurred, livelier and tone-mapped so
/// white windows stay sleek under dark glass and dark windows stay bright under
/// light glass.
pub(crate) fn behind(c: &Compositor, dark: bool) -> Result<CompositionBrush> {
    BEHIND.with_borrow_mut(|made| {
        let place = &mut made[dark as usize];
        if let Some(m) = place.as_ref().filter(|m| m.0 == *c) {
            return Ok(m.1.clone());
        }
        let brush = make_behind(c, dark)?;
        *place = Some(ManuallyDrop::new((c.clone(), brush.clone())));
        Ok(brush)
    })
}

fn make_behind(c: &Compositor, dark: bool) -> Result<CompositionBrush> {
    #[cfg(test)]
    if tests::WITHOUT.get() {
        return Err(E_INVALIDARG.into());
    }
    let (sat, scale, offset) = if dark { TONE_DARK } else { TONE_LIGHT };
    let name = HSTRING::from("behind");
    let effect: IGraphicsEffect = Tone { matrix: tone_matrix(sat, scale, offset), source: CompositionEffectSourceParameter::Create(&name)? }.into();
    let brush = c.CreateEffectFactory(&effect)?.CreateBrush()?;
    brush.SetSourceParameter(&name, &c.CreateHostBackdropBrush()?)?;
    brush.cast()
}

/// The light on the edge of glass with this corner (px), from the left and from
/// the right.
fn lights(dev: &RenderDevice, corner: f32, scale: f32, dark: bool) -> Result<[CompositionBrush; 2]> {
    LIGHTS.with_borrow_mut(|all| {
        kept(all, &dev.compositor, (corner as u32, hundredths(scale), dark as u32), || {
            let n = side(corner);
            let from = |x: f32| shade::nine_grid(dev.lasting(), n, corner, &light_pixels(n, corner, scale, x, dark))?.cast();
            Ok([from(-0.85)?, from(0.85)?])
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
        backdrop.SetBrush(&behind(&dev.compositor, dark)?)?;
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

/// Crisp Fresnel specular rim catching diagonal light at the lit corner and its
/// opposite caustic, plus a whisper-thin outer hairline so light glass stays
/// cleanly defined over white windows without a muddy inner dark groove.
fn light_pixels(n: u32, corner: f32, s: f32, x: f32, dark: bool) -> Vec<u8> {
    let ly = -0.78f32;
    let long = x.hypot(ly);
    let from = (x / long, ly / long);
    let strong = if dark { 0.92 } else { 1.0 };
    // Keep the soft inner sheen from flooding thin pills and lines.
    let span = (3.4 * s).min((corner * 0.35).max(1.0));
    let ambient = if dark { 0.17 } else { 0.28 };
    let peak = if dark { 0.85 } else { 0.78 };
    let edge_ink = if dark { 0.28 } else { 0.17 };
    pixels(n, |px, py| {
        let (d, out) = inside(px, py, n, corner);
        let there = (d + 0.5).clamp(0.0, 1.0);
        // +1 where light enters the rim, -1 at the opposite internal caustic.
        let a = out.0 * from.0 + out.1 * from.1;
        let lit = a.max(0.0);
        let caustic = (-a).max(0.0);
        // Crisp 1-DIP specular highlight right inside the outer hairline.
        let spec_line = (1.0 - ((d - 1.10 * s) / (0.82 * s)).abs()).clamp(0.0, 1.0);
        let rim = spec_line * (ambient + peak * (lit.powf(1.85) + caustic.powf(2.2) * 0.68).min(1.0));
        // Tight optical glow along lit and caustic arcs only; quiet sides stay clean.
        let glow = (-d.max(0.0) / span).exp() * (0.04 + 0.22 * lit.powf(1.65) + 0.15 * caustic.powf(1.95));
        let white = ((rim * 0.94 + glow) * strong).min(1.0) * there;
        // Whisper-thin outer definition hairline for crisp edges on pure white.
        let outer_line = (1.0 - ((d - 0.35 * s) / (0.65 * s)).abs()).clamp(0.0, 1.0);
        let outer_dark = (outer_line * edge_ink * (1.0 - 0.45 * lit.powf(1.5)) * there).min(1.0);
        [white, white, white, white + outer_dark * (1.0 - white)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// As on a Windows without the effect.
        pub(super) static WITHOUT: Cell<bool> = const { Cell::new(false) };
    }

    /// Apply `tone_matrix` to an RGB triple (0..1) with clamping.
    fn apply(m: &[f32; 20], [r, g, b]: [f32; 3]) -> [f32; 3] {
        [
            (r * m[0] + g * m[4] + b * m[8] + m[16]).clamp(0.0, 1.0),
            (r * m[1] + g * m[5] + b * m[9] + m[17]).clamp(0.0, 1.0),
            (r * m[2] + g * m[6] + b * m[10] + m[18]).clamp(0.0, 1.0),
        ]
    }

    fn over(top: Rgba, [br, bg, bb]: [f32; 3]) -> Rgba {
        let a = f32::from(top.3) / 255.0;
        let mix = |t: u8, b: f32| ((f32::from(t) / 255.0 * a + b * (1.0 - a)).clamp(0.0, 1.0) * 255.0).round() as u8;
        Rgba(mix(top.0, br), mix(top.1, bg), mix(top.2, bb), 0xFF)
    }

    #[test]
    fn words_stay_readable_over_white_and_dark_windows_however_thin_the_glass_is() {
        for dark in [false, true] {
            let all = [0.2, 0.3, 0.5, 0.62, 0.8, 1.0].map(|s| density(s, dark));
            assert!(all.windows(2).all(|w| w[1] > w[0]), "{all:?}");

            let theme = palette::glass(dark, palette::FALLBACK);
            let (sat, sc, off) = if dark { TONE_DARK } else { TONE_LIGHT };
            let m = tone_matrix(sat, sc, off);
            // Worst-case opposite background: pure white behind dark glass, near-black behind light glass.
            let worst = if dark { [1.0, 1.0, 1.0] } else { [0.08, 0.08, 0.10] };
            let mapped = apply(&m, worst);
            let (top, _) = shades(&theme, Liquid { strength: 0.3, edge: true });
            let surface = over(top, mapped);
            let primary = accent::contrast(theme.text, surface);
            let sub = accent::contrast(over(theme.subtext, [f32::from(surface.0) / 255.0, f32::from(surface.1) / 255.0, f32::from(surface.2) / 255.0]), surface);
            assert!(primary >= 5.5, "dark={dark}: primary contrast {primary:.2} on {surface:?}");
            assert!(sub >= 3.6, "dark={dark}: subtext contrast {sub:.2} on {surface:?}");
            // At default 50% opacity both primary and subtext stay comfortably above WCAG AA.
            let (def_top, _) = shades(&theme, Liquid { strength: 0.5, edge: true });
            let def_surf = over(def_top, mapped);
            assert!(accent::contrast(theme.text, def_surf) >= 7.0, "dark={dark} 50% on {def_surf:?}");
            assert!(accent::contrast(over(theme.subtext, [f32::from(def_surf.0) / 255.0, f32::from(def_surf.1) / 255.0, f32::from(def_surf.2) / 255.0]), def_surf) >= 4.5, "dark={dark} 50% sub");
        }
    }

    #[test]
    fn tone_matrix_keeps_neutral_greys_neutral_and_vivid_colours_rich() {
        for (sat, sc, off) in [TONE_DARK, TONE_LIGHT] {
            let m = tone_matrix(sat, sc, off);
            for g in [0.0, 0.5, 1.0] {
                let out = apply(&m, [g, g, g]);
                let want = (sc * g + off).clamp(0.0, 1.0);
                assert!(out.iter().all(|c| (*c - want).abs() < 1e-4), "{g}: {out:?} vs {want}");
            }
            let blue = apply(&m, [0.15, 0.50, 0.95]);
            assert!(blue[2] - blue[0] > 0.35, "vivid blue stays rich: {blue:?}");
        }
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
            let px = light_pixels(n, corner, 1.0, x, false);
            let at = |x: u32, y: u32| u32::from(px[((y * n + x) * 4) as usize]);
            let near = |cx: u32, cy: u32| (0..4).flat_map(|i| (0..4).map(move |j| (cx + i, cy + j))).map(|(x, y)| at(x, y)).max().unwrap();
            (near(6, 6), near(n - 10, 6), near(n / 2, n / 2 - 2))
        };
        let (left, right) = (white(-0.85), white(0.85));
        assert!(left.0 > left.1 + 30 && right.1 > right.0 + 30, "{left:?} {right:?}");
        assert!(left.2 < 10, "clear in the middle: {left:?}");
        // No muddy dark groove 3 px inside the rim.
        let px = light_pixels(n, corner, 1.0, -0.85, false);
        let at_a = |x: u32, y: u32| (px[((y * n + x) * 4) as usize], px[((y * n + x) * 4 + 3) as usize]);
        let (w_in, a_in) = at_a(n / 2, 3);
        assert!(a_in <= w_in + 2, "no dark inner groove: white={w_in} alpha={a_in}");
        assert!(px.chunks_exact(4).all(|p| p[0] <= p[3] && p[0] == p[2]), "premultiplied");
    }

    #[test]
    fn the_compositor_builds_both_liquid_backdrop_brushes() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        assert!(behind(&dev.compositor, true).is_ok());
        assert!(behind(&dev.compositor, false).is_ok());
    }

    #[test]
    fn where_the_effect_cannot_be_had_it_is_frosted_glass_and_not_half_of_each() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let t = Theme { liquid: Some(Liquid { strength: 0.3, edge: true }), ..palette::glass(true, palette::FALLBACK) };
        WITHOUT.set(true);
        assert_eq!(made_with(&dev.compositor, &t), None);
        WITHOUT.set(false);
        assert_eq!(made_with(&dev.compositor, &t), of(&t));
    }
}
