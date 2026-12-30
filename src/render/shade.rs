//! The shadow round glass: wide and soft, darker close to it, and a little lower
//! than the glass, as if light came from above. One small picture serves every
//! size, its middle stretched.
//!
//! From Smooth (GPL-3.0-only), changed since.

use windows::Foundation::Numerics::Matrix3x2;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionNineGridBrush, CompositionObject, CompositionStretch, Compositor, ExpressionAnimation, SpriteVisual};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Direct2D::{D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, ID2D1DeviceContext};
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::core::{HSTRING, Interface, Result};

use super::device::RenderDevice;

/// How far it reaches round the glass (DIP), and how much lower it lies, in
/// parts of that.
const REACH: f32 = 34.0;
const LOWER: f32 = 0.18;
/// Corners rounder than this don't show in it (DIP).
const ROUNDEST: f32 = 40.0;
/// How dark it is under dark glass and under light.
const DARK: f32 = 0.72;
const LIGHT: f32 = 0.55;
/// Glass this thin (DIP) has none: the closed island as a line. From the second
/// on it has all of it.
const THIN: (f32, f32) = (10.0, 26.0);

/// How dark the shadow of glass is that is itself dark or light.
pub fn strength(dark: bool) -> f32 {
    if dark { DARK } else { LIGHT }
}

fn reach(scale: f32) -> f32 {
    (REACH * scale).round()
}

/// The corner its picture is drawn for (px), for glass this large with corners
/// this round. There must be room for two of them side by side.
pub fn corner(size: (f32, f32), radius: f32, scale: f32) -> f32 {
    let room = (size.0 / 2.0).min(size.1 / 2.0).floor();
    radius.round().min((ROUNDEST * scale).round()).min(room).max(1.0)
}

/// The corner of the shadow while glass goes from corners like `worn` to corners like
/// `want`: the rounder of the two all the way. One less round than the glass leaves
/// a gap between them, through which whatever is behind shines white; one that is
/// rounder ends under the glass, where nobody sees it.
pub fn on_the_way(worn: f32, want: f32) -> f32 {
    worn.max(want)
}

/// How much smaller than drawn a corner of `corner` px is on glass this large: as much
/// as two of them need to have room side by side. `follow` has the compositor say
/// the same of every moment.
pub fn fits(corner: f32, size: (f32, f32)) -> f32 {
    (size.0.min(size.1) / (2.0 * corner.max(1.0))).min(1.0)
}

/// Whether glass this large casts none.
pub fn is_thin(size: (f32, f32), scale: f32) -> bool {
    size.0.min(size.1) <= THIN.0 * scale
}

/// The shadow for glass with corners of `corner` px, ready to be stretched.
pub fn brush(dev: &RenderDevice, corner: f32, scale: f32) -> Result<CompositionNineGridBrush> {
    let reach = reach(scale);
    // A little in the middle can be stretched.
    let n = ((reach + corner) * 2.0).ceil() as u32 + 2;
    nine_grid(dev, n, reach + corner, &pixels(n, reach, corner, (reach * LOWER).round()))
}

/// `n` by `n` pixels of which only the middle is stretched, `inset` px from the
/// sides.
pub(super) fn nine_grid(dev: &RenderDevice, n: u32, inset: f32, px: &[u8]) -> Result<CompositionNineGridBrush> {
    let picture = dev.create_surface(n as f32, n as f32)?;
    fill(&picture, dev, n, px)?;
    let c = &dev.compositor;
    let drawn = c.CreateSurfaceBrushWithSurface(&picture)?;
    drawn.SetStretch(CompositionStretch::Fill)?;
    let nine = c.CreateNineGridBrush()?;
    nine.SetInsets(inset)?;
    nine.SetSource(&drawn)?;
    Ok(nine)
}

/// Ties the shadow `v` to the glass `g`, a visual or a geometry with `Offset` and
/// `Size`. `from`: where `g`'s own corner is counted from, another such visual.
/// `of`: its picture, if it is this one's alone, and the corner that was drawn for:
/// it gets smaller on glass that has no room for it yet, or no longer (`fits`).
pub fn follow(c: &Compositor, v: &SpriteVisual, g: &impl Interface, from: Option<&CompositionObject>, of: Option<(&CompositionNineGridBrush, f32)>, dark: f32, scale: f32) -> Result<()> {
    let reach = reach(scale);
    let base = if from.is_some() { "f.Offset.X + g.Offset.X, f.Offset.Y + g.Offset.Y" } else { "g.Offset.X, g.Offset.Y" };
    let (x, y) = base.split_once(", ").unwrap_or((base, base));
    let fits = if of.is_some() { "Clamp(Min(g.Size.X, g.Size.Y) / two, 0.05, 1)" } else { "1" };
    let formula = |formula: &str| -> Result<ExpressionAnimation> {
        let a = c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
        a.SetReferenceParameter(&HSTRING::from("g"), &g.cast::<CompositionObject>()?)?;
        if let Some(f) = from {
            a.SetReferenceParameter(&HSTRING::from("f"), f)?;
        }
        let two = 2.0 * of.map_or(1.0, |(_, corner)| corner.max(1.0));
        for (n, x) in [("r", reach), ("two", two), ("dark", dark), ("thin", THIN.0 * scale), ("more", (THIN.1 - THIN.0) * scale)] {
            a.SetScalarParameter(&HSTRING::from(n), x)?;
        }
        Ok(a)
    };
    for (name, says) in [
        ("Offset", format!("Vector3({x} - r * {fits}, {y} - r * {fits}, 0)")),
        ("Size", format!("Vector2(g.Size.X + r * 2 * {fits}, g.Size.Y + r * 2 * {fits})")),
        ("Opacity", "dark * Clamp((Min(g.Size.X, g.Size.Y) - thin) / more, 0, 1)".to_string()),
    ] {
        v.StartAnimation(&HSTRING::from(name), &formula(&says)?)?;
    }
    if let Some((picture, _)) = of {
        for side in ["LeftInsetScale", "TopInsetScale", "RightInsetScale", "BottomInsetScale"] {
            picture.StartAnimation(&HSTRING::from(side), &formula(fits)?)?;
        }
    }
    Ok(())
}

/// The shadow of a rounded square in a picture `n` px square, reaching `reach` px
/// round it and shifted `lower` px down. The inner cutout stays centred on the
/// glass so nine-grid insets and all four corners match the glass clip without
/// leaking a bright corner gap or AA conflation seam, and nothing shows through
/// where Windows draws no blur or while the glass fades.
fn pixels(n: u32, reach: f32, corner: f32, lower: f32) -> Vec<u8> {
    let half = n as f32 / 2.0;
    let edge = half - reach;
    // How far outside of the square's rounded edge.
    let outside = |x: f32, y: f32| {
        let (qx, qy) = (x.abs() - edge + corner, y.abs() - edge + corner);
        qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner
    };
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5 - half, y as f32 + 0.5 - half);
            let d = outside(px, py - lower);
            // A wide soft fall-off plus a tight one close to the glass.
            let soft = (1.0 - (d / reach + 0.12).clamp(0.0, 1.0)).powi(3) * 0.56;
            let tight = (1.0 - (d / (reach * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.24;
            let beside = (outside(px, py) + 1.0).clamp(0.0, 1.0);
            out.extend_from_slice(&[0, 0, 0, ((soft + tight) * beside * 255.0).round() as u8]);
        }
    }
    out
}

/// Puts `n` by `n` pixels on a surface of that size.
fn fill(surface: &CompositionDrawingSurface, dev: &RenderDevice, n: u32, px: &[u8]) -> Result<()> {
    let picture = super::image::upload_pbgra(dev, n, n, px)?;
    let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
    unsafe {
        let mut at = POINT::default();
        let ctx: ID2D1DeviceContext = interop.BeginDraw(None, &mut at)?;
        ctx.SetDpi(96.0, 96.0);
        ctx.SetTransform(&Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: at.x as f32, m32: at.y as f32 });
        ctx.Clear(Some(&D2D1_COLOR_F::default()));
        ctx.DrawBitmap(&picture, None, 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
        interop.EndDraw()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shadow_is_darkest_at_the_glass_lower_than_it_and_gone_at_the_end() {
        let (reach, corner, lower) = (34.0, 20.0, 6.0);
        let n = ((reach + corner) * 2.0f32) as u32 + 2;
        let px = pixels(n, reach, corner, lower);
        let alpha = |x: u32, y: u32| px[((y * n + x) * 4 + 3) as usize];
        let mid = n / 2;
        assert_eq!(alpha(mid, mid), 0, "nothing shows through the glass");
        assert!(alpha(0, 0) == 0 && alpha(mid, 0) < 3 && alpha(0, mid) < 3, "nothing is cut off");
        // The glass is centred in the texture: it ends at `n - reach` below and starts at `reach` above.
        let end = n - reach as u32;
        let below = |d: u32| alpha(mid, end + d);
        assert!(below(2) > 120 && below(2) >= below(10) && below(10) > below(20) && below(20) > below(30), "{} {} {} {}", below(2), below(10), below(20), below(30));
        let above = |d: u32| alpha(mid, reach as u32 - 1 - d);
        assert!(above(2) < below(2) && above(2) > 10, "light comes from above");
    }

    #[test]
    fn its_corner_has_room_in_the_smallest_glass() {
        assert_eq!(corner((700.0, 335.0), 35.0, 1.25), 35.0);
        assert_eq!(corner((380.0, 450.0), 30.0, 1.25), 30.0);
        assert_eq!(corner((230.0, 42.0), 21.0, 1.25), 21.0);
        assert_eq!(corner((120.0, 7.0), 3.5, 1.0), 3.0);
        assert_eq!(corner((0.0, 0.0), 0.0, 1.0), 1.0);
    }

    /// From an island of the dock to a panel, and back: also a little past the end.
    #[test]
    fn on_the_way_its_corner_is_never_less_round_than_the_glass() {
        let (island, panel) = ((160.0f32, 52.0f32, 26.0f32), (360.0f32, 680.0f32, 35.0f32));
        for (from, to) in [(island, panel), (panel, island)] {
            let drawn = on_the_way(corner((from.0, from.1), from.2, 1.25), corner((to.0, to.1), to.2, 1.25));
            for k in 0..=110 {
                let k = k as f32 / 100.0;
                let on = |a: f32, b: f32| a + (b - a) * k;
                let size = (on(from.0, to.0), on(from.1, to.1));
                // Glass can't be rounder than half of its height either.
                let glass = on(from.2, to.2).min(size.0.min(size.1) / 2.0);
                let has = drawn * fits(drawn, size);
                // Its picture goes on for one more pixel under the glass (`pixels`).
                assert!(has >= glass - 1.0, "{k}: {has} beside {glass}");
                assert!(2.0 * has <= size.0.min(size.1) + 0.01, "{k}: and two of them have room");
            }
        }
        assert_eq!((fits(35.0, (360.0, 680.0)), fits(26.0, (160.0, 52.0))), (1.0, 1.0), "at rest it is as it was drawn");
    }

    #[test]
    fn corners_meet_the_glass_edge_and_do_not_bleed_into_straight_sides() {
        let (reach, corner, lower) = (43.0f32, 35.0f32, 8.0f32);
        let n = ((reach + corner) * 2.0).ceil() as u32 + 2;
        let px = pixels(n, reach, corner, lower);
        let alpha = |x: f32, y: f32| px[((y.round() as u32 * n + x.round() as u32) * 4 + 3) as usize];
        let half = n as f32 / 2.0;
        let edge = half - reach;
        // Mid-row left edge (stretched vertically): shadow stops cleanly outside the straight glass side.
        assert!(alpha(half - edge - 1.0, half) > 100);
        assert_eq!(alpha(half - edge + 1.0, half), 0, "no shadow inside straight left edge");
        // Bottom-right and top-left 45-degree corners: strong right at the glass edge, zero 2 px inside.
        let s2 = std::f32::consts::FRAC_1_SQRT_2;
        let br_x = half + (edge - corner) + corner * s2;
        let br_y = half + (edge - corner) + corner * s2;
        assert!(alpha(br_x, br_y) > 150, "bottom-right corner has no bright gap");
        assert_eq!(alpha(br_x - 2.0 * s2, br_y - 2.0 * s2), 0, "inside bottom-right corner stays clear");
        let tl_x = half - (edge - corner) - corner * s2;
        let tl_y = half - (edge - corner) - corner * s2;
        assert!(alpha(tl_x, tl_y) > 40, "top-left corner has no bright gap");
        assert_eq!(alpha(tl_x + 2.0 * s2, tl_y + 2.0 * s2), 0, "inside top-left corner stays clear");
    }
}
