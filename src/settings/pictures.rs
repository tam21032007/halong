//! What pictures of our own sheets of glass are drawn on, for tests: every kind
//! of glass there is, over a made-up desktop. Nothing here is in the program.

use windows::Foundation::Numerics::Matrix3x2;

use crate::config::{Rgba, Theme};
use crate::i18n::Lang;
use crate::layout::RectF;
use crate::render::{glass as frosted, liquid};
use crate::ui::painter::{Painter, shot};

/// Dark and light, each frosted and liquid. NP_LOOK leaves only those whose name
/// has that in it.
pub fn themes() -> Vec<(&'static str, Theme)> {
    let want = std::env::var("NP_LOOK").unwrap_or_default();
    let of = |theme: &str, glass: &str| crate::config::parse(&format!("theme = \"{theme}\"\n[general]\nglass = \"{glass}\"\n")).expect("config").active_theme().clone();
    [("dark", "glass", "live"), ("light", "light", "live"), ("liquid-dark", "glass", "liquid"), ("liquid-light", "light", "liquid")]
        .into_iter()
        .filter(|(name, ..)| name.contains(&want))
        .map(|(name, theme, glass)| (name, of(theme, glass)))
        .collect()
}

/// The words in the language NP_LANG names. For a test that runs alone: all of
/// them share it.
pub fn speak() -> &'static str {
    match std::env::var("NP_LANG").ok().and_then(|c| Lang::from_code(&c)) {
        Some(l) => {
            crate::i18n::set(l);
            l.code()
        }
        None => "en",
    }
}

const DESKTOP: usize = 1;

/// Draws with `f` in `theme` over a desktop `w` by `h` DIP.
pub fn on_desktop(name: &str, (w, h): (f32, f32), theme: &Theme, f: impl FnOnce(&mut Painter)) {
    shot::clear(name, w as u32, h as u32, |p| {
        let desktop = shot::landscape(p, w as u32 / 2, h as u32 / 2, DESKTOP);
        p.image(&desktop, RectF { x: 0.0, y: 0.0, w, h }, 0.0);
        let theme = theme.clone();
        let mut own = shot::as_if(p, &theme);
        f(&mut own);
    });
}

/// A sheet of the theme's glass at `r`, with a shadow. What is behind it is only
/// about right: here nothing is really blurred.
pub fn glass(p: &mut Painter, r: RectF, radius: f32) {
    let dark = frosted::is_dark(p.theme);
    for i in 0..12 {
        let far = 34.0 * (1.0 - i as f32 / 12.0);
        p.round_rect(RectF { y: r.y + 8.0, ..r }.inset(-far), radius + far, Rgba(0, 0, 0, if dark { 7 } else { 4 }));
    }
    let clear = liquid::of(p.theme);
    // Hardly any pixels, made large: that is a blur.
    let px = if clear.is_some() { (r.w as u32 / 3, r.h as u32 / 3) } else { (12, 8) };
    let behind = shot::landscape(p, px.0.max(4), px.1.max(4), DESKTOP);
    p.image(&behind, r, radius);
    let (top, bottom) = clear.map_or_else(|| frosted::shades(p.theme.tint, dark), |l| liquid::shades(p.theme, l));
    p.wash(r, radius, top, bottom, (0.0, r.y), (0.0, r.y + r.h));
    p.round_rect_stroke(r, radius, if clear.is_some() { 1.5 } else { 1.0 }, frosted::rim(dark));
}

/// Draws with `f` as if (`x`, `y`) were the corner.
pub fn at(p: &mut Painter, x: f32, y: f32, f: impl FnOnce(&mut Painter)) {
    unsafe {
        let mut was = Matrix3x2::default();
        p.ctx.GetTransform(&mut was);
        p.ctx.SetTransform(&(Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: x, m32: y } * was));
        f(p);
        p.ctx.SetTransform(&was);
    }
}
