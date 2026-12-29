//! What the glass is made of, as in Smooth: what is behind it blurred and with
//! its colours brought back, a tint that gets a little deeper towards the
//! bottom, and a thin line of light along its rim.

use std::cell::RefCell;
use std::mem::ManuallyDrop;

use windows::Foundation::Numerics::Vector2;
use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Composition::{
    CompositionBrush, CompositionEffectSourceParameter, CompositionRoundedRectangleGeometry, CompositionSpriteShape, Compositor, ShapeVisual,
};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Direct2D::CLSID_D2D1Saturation;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

use super::shoulder::Edge;
use crate::config::{Rgba, Theme, accent, palette};

/// The blur washes colours out; this puts some life back.
const SATURATION_DARK: f32 = 1.55;
const SATURATION_LIGHT: f32 = 1.35;
/// How much of the rim's light is left at its far end.
const RIM_END: f32 = 0.3;

/// Tells the compositor which Direct2D effect it is to run, and how strongly.
#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
pub(super) struct Saturation {
    pub amount: f32,
    pub source: CompositionEffectSourceParameter,
}

impl IGraphicsEffect_Impl for Saturation_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::new())
    }
    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Saturation_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Saturation_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(CLSID_D2D1Saturation)
    }
    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        Err(E_INVALIDARG.into())
    }
    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetProperty(&self, i: u32) -> Result<IPropertyValue> {
        if i == 0 { PropertyValue::CreateSingle(self.amount)?.cast() } else { Err(E_INVALIDARG.into()) }
    }
    fn GetSource(&self, _: u32) -> Result<IGraphicsEffectSource> {
        self.source.cast()
    }
    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// Whether the glass is dark: its text is light then.
pub fn is_dark(t: &Theme) -> bool {
    t.is_dark()
}

/// A finished brush, and the compositor it belongs to. They are never let go
/// of: by the time the thread's own things go, the compositor may be gone.
type Made = ManuallyDrop<(Compositor, CompositionBrush)>;

thread_local! {
    /// The two there are, for light and for dark glass. Making one compiles an
    /// effect, and it was made again for every tip, menu and new song.
    static MADE: RefCell<[Option<Made>; 2]> = const { RefCell::new([None, None]) };
}

/// What is behind the window, blurred, in lively colours. One brush serves all
/// the glass of a kind: each piece shows what is behind itself.
pub fn behind(c: &Compositor, dark: bool) -> Result<CompositionBrush> {
    MADE.with_borrow_mut(|made| {
        let place = &mut made[dark as usize];
        if let Some(m) = place.as_ref().filter(|m| m.0 == *c) {
            return Ok(m.1.clone());
        }
        let brush = make_behind(c, dark)?;
        *place = Some(ManuallyDrop::new((c.clone(), brush.clone())));
        Ok(brush)
    })
}

/// Where the effect can't be had, the plain blur.
fn make_behind(c: &Compositor, dark: bool) -> Result<CompositionBrush> {
    let blur: CompositionBrush = c.CreateHostBackdropBrush()?.cast()?;
    let lively = || -> Result<CompositionBrush> {
        let name = HSTRING::from("behind");
        let source = CompositionEffectSourceParameter::Create(&name)?;
        let effect: IGraphicsEffect = Saturation { amount: if dark { SATURATION_DARK } else { SATURATION_LIGHT }, source }.into();
        let brush = c.CreateEffectFactory(&effect)?.CreateBrush()?;
        brush.SetSourceParameter(&name, &blur)?;
        brush.cast()
    };
    Ok(lively().unwrap_or_else(|e| {
        crate::log::debug(&format!("glass without its effect: {e}"));
        blur.clone()
    }))
}

/// The tint at the top of the glass and at its bottom, where it is a little
/// deeper and denser, light glass also more of a colour.
pub fn shades(tint: Rgba, dark: bool) -> (Rgba, Rgba) {
    let denser = |by: f32| if tint.3 == 0xFF { tint.3 } else { (tint.3 as f32 + by * 255.0).min(247.0).max(tint.3 as f32).round() as u8 };
    if dark {
        let [r, g, b] = [tint.0, tint.1, tint.2].map(|v| (v as f32 * 0.74).round() as u8);
        return (tint, Rgba(r, g, b, denser(0.08)));
    }
    let (h, s, l) = palette::hsl(tint);
    let c = accent::mix(tint, palette::from_hsl(h, (s * 1.17).min(0.35), l * 0.928), 0.6);
    (tint, Rgba(c.0, c.1, c.2, denser(0.06)))
}

/// The light along the rim.
pub fn rim(dark: bool) -> Rgba {
    Rgba(0xFF, 0xFF, 0xFF, if dark { 41 } else { 179 })
}

fn color(c: Rgba) -> windows::UI::Color {
    windows::UI::Color { A: c.3, R: c.0, G: c.1, B: c.2 }
}

/// Goes over from `first` to `last`, `along` (1, 0) across or (0, 1) down.
fn gradient(c: &Compositor, first: Rgba, last: Rgba, along: Vector2) -> Result<CompositionBrush> {
    let b = c.CreateLinearGradientBrush()?;
    b.SetStartPoint(Vector2 { x: 0.0, y: 0.0 })?;
    b.SetEndPoint(along)?;
    b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, color(first))?)?;
    b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, color(last))?)?;
    b.cast()
}

pub fn tint(c: &Compositor, (top, bottom): (Rgba, Rgba)) -> Result<CompositionBrush> {
    gradient(c, top, bottom, Vector2 { x: 0.0, y: 1.0 })
}

/// The rim's light at the start and the end of its gradient, and which way
/// that goes. Glass hanging from an edge has none there: it would draw a line
/// between the body and its shoulders.
fn rim_light(full: Rgba, hang: Option<Edge>) -> (Rgba, Rgba, Vector2) {
    let at = |k: f32| Rgba(full.0, full.1, full.2, (full.3 as f32 * k).round() as u8);
    let (down, across) = (Vector2 { x: 0.0, y: 1.0 }, Vector2 { x: 1.0, y: 0.0 });
    match hang {
        None => (full, at(RIM_END), down),
        Some(Edge::Top) => (at(0.0), at(0.8), down),
        Some(Edge::Bottom) => (at(0.8), at(0.0), down),
        Some(Edge::Left) => (at(0.0), at(0.8), across),
        Some(Edge::Right) => (at(0.8), at(0.0), across),
    }
}

/// A thin line just inside a rounded shape. It is an expression of that shape,
/// so it can't lag behind while the shape springs.
pub struct Rim {
    pub visual: ShapeVisual,
    line: CompositionSpriteShape,
    drawn: Option<(Rgba, Option<Edge>)>,
}

impl Rim {
    pub fn new(c: &Compositor, around: &CompositionRoundedRectangleGeometry) -> Result<Rim> {
        let visual = c.CreateShapeVisual()?;
        visual.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        for (name, formula) in [
            ("Offset", "Vector2(g.Offset.X + 0.5, g.Offset.Y + 0.5)"),
            ("Size", "Vector2(Max(g.Size.X - 1, 0), Max(g.Size.Y - 1, 0))"),
            ("CornerRadius", "Vector2(Max(g.CornerRadius.X - 0.5, 0), Max(g.CornerRadius.Y - 0.5, 0))"),
        ] {
            let follow = c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
            follow.SetReferenceParameter(&HSTRING::from("g"), around)?;
            geometry.StartAnimation(&HSTRING::from(name), &follow)?;
        }
        let line = c.CreateSpriteShapeWithGeometry(&geometry)?;
        line.SetStrokeThickness(1.0)?;
        visual.Shapes()?.Append(&line)?;
        Ok(Rim { visual, line, drawn: None })
    }

    /// Lights it, for glass that hangs from `hang` or floats.
    pub fn light(&mut self, c: &Compositor, light: Rgba, hang: Option<Edge>) -> Result<()> {
        if self.drawn == Some((light, hang)) {
            return Ok(());
        }
        let (first, last, along) = rim_light(light, hang);
        self.line.SetStrokeBrush(&gradient(c, first, last, along)?)?;
        self.drawn = Some((light, hang));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glass_gets_deeper_towards_the_bottom_and_never_clearer() {
        for (tint, dark) in [(Rgba(0x1C, 0x1C, 0x1E, 0x80), true), (Rgba(0xF4, 0xF4, 0xF8, 0x90), false), (Rgba(8, 8, 8, 250), true)] {
            let (top, bottom) = shades(tint, dark);
            assert_eq!(top, tint, "the theme's own colour stays");
            assert!(bottom.0 <= top.0 && bottom.1 <= top.1 && bottom.2 <= top.2);
            assert!(bottom.3 >= top.3, "{bottom:?}");
        }
    }

    #[test]
    fn solid_stays_solid_and_light_glass_turns_bluer_where_it_is_blue() {
        assert_eq!(shades(Rgba(20, 20, 20, 0xFF), true).1.3, 0xFF);
        let (top, bottom) = shades(palette::glass(false, Rgba(0x40, 0x80, 0xF0, 0xFF)).tint, false);
        assert!(bottom.2 - bottom.0 > top.2 - top.0 + 5, "{top:?} {bottom:?}");
        let (_, grey) = shades(Rgba(0xF4, 0xF4, 0xF4, 0x90), false);
        assert!(grey.0 == grey.2 && grey.0 < 0xF0, "{grey:?}");
    }

    #[test]
    fn dark_glass_is_known_by_its_light_text() {
        let with = |text| Theme { text, ..Theme::default() };
        assert!(is_dark(&with(Rgba(0xFF, 0xFF, 0xFF, 0xFF))));
        assert!(!is_dark(&with(Rgba(0x1C, 0x1C, 0x1E, 0xFF))));
    }

    #[test]
    fn hanging_glass_has_no_light_where_it_hangs() {
        let full = rim(true);
        let (top, bottom, _) = rim_light(full, Some(Edge::Top));
        assert!(top.3 == 0 && bottom.3 > 0);
        let (top, bottom, _) = rim_light(full, Some(Edge::Bottom));
        assert!(top.3 > 0 && bottom.3 == 0);
        let (first, last, along) = rim_light(full, None);
        assert!(first == full && last.3 > 0 && last.3 < first.3 && along.y == 1.0);
    }
}
