//! The colours of the usual glass, dark and light: Smooth's. Its tint is hardly
//! a colour, but it has the hue of the accent, and that comes from the desktop's
//! picture, so the glass belongs to what it lies on. `general.accent` or
//! Windows' own colour (`accent`) take the picture's place.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::Mutex;

use super::{Backdrop, INK, Rgba, Theme, WHITE, accent};

/// Until the picture was looked at, or when there is no colour in it.
pub const FALLBACK: Rgba = Rgba(0x7A, 0xA2, 0xF7, 0xFF);
/// How solid the glass is, unless it was chosen.
pub const STRENGTH: f32 = 0.62;
/// White glass needs more body than black, or a dark window behind it makes it
/// look dirty: only this part of what is missing to solid is left open.
const OPEN_LIGHT: f32 = 0.62;
/// Words said more quietly.
const DIM_DARK: u8 = 168;
const DIM_LIGHT: u8 = 158;

/// The desktop picture's colour, once it was looked at.
static PICTURE: Mutex<Option<Rgba>> = Mutex::new(None);

/// Keeps it for every config read from now on; whether it is new.
pub fn set_picture(now: Rgba) -> bool {
    PICTURE.lock().unwrap_or_else(|e| e.into_inner()).replace(now) != Some(now)
}

/// The colour the glass and the accent are made from when nobody chose one.
pub fn seed() -> Rgba {
    PICTURE.lock().unwrap_or_else(|e| e.into_inner()).unwrap_or(FALLBACK)
}

/// Dark or light glass in the hue of `seed`, which is its accent too.
pub fn glass(dark: bool, seed: Rgba) -> Theme {
    let (h, _, _) = hsl(seed);
    let (tint, text, subtext) = if dark {
        (from_hsl(h, 0.16, 0.075), Rgba(0xF6, 0xF6, 0xF8, 0xFF), Rgba(WHITE.0, WHITE.1, WHITE.2, DIM_DARK))
    } else {
        (from_hsl(h, 0.30, 0.97), INK, Rgba(0, 0, 0, DIM_LIGHT))
    };
    let tint = Rgba(tint.0, tint.1, tint.2, alpha_of(STRENGTH, dark));
    Theme { backdrop: Backdrop::Glass, tint, text, subtext, accent: accent::readable_on(seed, tint), chosen: false, liquid: None, wall: false }
}

/// How opaque a tint is for glass `strength` (0 to 1) solid.
pub fn alpha_of(strength: f32, dark: bool) -> u8 {
    let s = strength.clamp(0.0, 1.0);
    let a = if dark { s } else { 1.0 - (1.0 - s) * OPEN_LIGHT };
    (a * 255.0).round() as u8
}

/// The way back.
pub fn strength_of(alpha: u8, dark: bool) -> f32 {
    let a = f32::from(alpha) / 255.0;
    if dark { a } else { (1.0 - (1.0 - a) / OPEN_LIGHT).clamp(0.0, 1.0) }
}

/// The colour there is most of in a picture (BGRA), as one that can be an
/// accent; colours that look like colours count for more. `None` for a grey one.
pub fn of_picture(bgra: &[u8]) -> Option<Rgba> {
    const BOXES: usize = 36;
    let mut boxes = [(0f32, [0f32; 3]); BOXES];
    let mut n = 0f32;
    for p in bgra.chunks_exact(4).filter(|p| p[3] > 128) {
        let c = Rgba(p[2], p[1], p[0], 0xFF);
        let (h, s, l) = hsl(c);
        n += 1.0;
        let k = s * (1.0 - (2.0 * l - 1.0).abs()).powf(0.7);
        if k < 0.06 {
            continue;
        }
        let b = &mut boxes[(h / 10.0) as usize % BOXES];
        b.0 += k;
        for (sum, v) in b.1.iter_mut().zip([c.0, c.1, c.2]) {
            *sum += f32::from(v) * k;
        }
    }
    // With its neighbours, so a colour on the edge of two boxes isn't halved.
    let around = |i: usize| boxes[i].0 + 0.6 * (boxes[(i + 1) % BOXES].0 + boxes[(i + BOXES - 1) % BOXES].0);
    let (w, sum) = boxes[(0..BOXES).max_by(|a, b| around(*a).total_cmp(&around(*b)))?];
    if w == 0.0 || w < n * 0.004 {
        return None;
    }
    let [r, g, b] = sum.map(|v| (v / w).round() as u8);
    Some(vivid(Rgba(r, g, b, 0xFF)))
}

/// The same hue, where it works as an accent on dark glass. Blues and violets
/// look darker than their lightness says.
fn vivid(c: Rgba) -> Rgba {
    let (h, s, l) = hsl(c);
    let mut out = from_hsl(h, s.clamp(0.55, 0.85), l.clamp(0.58, 0.68));
    for _ in 0..8 {
        if accent::contrast(out, Rgba(0x13, 0x13, 0x18, 0xFF)) >= 5.0 {
            break;
        }
        out = accent::mix(out, WHITE, 0.08);
    }
    out
}

/// Hue (degrees), saturation and lightness (0 to 1).
pub fn hsl(c: Rgba) -> (f32, f32, f32) {
    let [r, g, b] = [c.0, c.1, c.2].map(|v| f32::from(v) / 255.0);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((most + least) / 2.0, most - least);
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if most == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if most == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s.min(1.0), l)
}

pub fn from_hsl(h: f32, s: f32, l: f32) -> Rgba {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let part = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (part % 2.0 - 1.0).abs());
    let (r, g, b) = match part as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to8 = |v: f32| ((v + l - c / 2.0).clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba(to8(r), to8(g), to8(b), 0xFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(c: Rgba, n: usize) -> Vec<u8> {
        [c.2, c.1, c.0, 255].repeat(n)
    }

    #[test]
    fn a_colour_comes_back_from_its_hue() {
        for c in [Rgba(12, 200, 90, 255), Rgba(200, 40, 40, 255), Rgba(7, 7, 7, 255), Rgba(250, 240, 230, 255), Rgba(90, 20, 200, 255)] {
            let (h, s, l) = hsl(c);
            let b = from_hsl(h, s, l);
            assert!(c.0.abs_diff(b.0) < 2 && c.1.abs_diff(b.1) < 2 && c.2.abs_diff(b.2) < 2, "{c:?} {b:?}");
        }
    }

    #[test]
    fn the_glass_leans_towards_the_pictures_hue() {
        for h in (0..360).step_by(30) {
            let seed = from_hsl(h as f32, 0.7, 0.6);
            for dark in [true, false] {
                let t = glass(dark, seed);
                let (of, s, l) = hsl(t.tint);
                let off = (of - h as f32).rem_euclid(360.0);
                assert!(off.min(360.0 - off) < 14.0, "{h}: {of}");
                assert!(s < 0.35 && if dark { l < 0.1 } else { l > 0.95 }, "hardly a colour: {t:?}");
                assert!(accent::contrast(t.accent, t.tint) >= 4.4, "{h} {dark}: {t:?}");
            }
        }
    }

    #[test]
    fn as_solid_as_smooths_and_light_glass_more_so() {
        assert_eq!((alpha_of(0.62, true), alpha_of(0.62, false)), (158, 195));
        for p in [20, 50, 62, 95, 100] {
            for dark in [true, false] {
                let back = strength_of(alpha_of(p as f32 / 100.0, dark), dark);
                assert_eq!((back * 100.0).round() as i32, p, "{dark}");
            }
        }
        assert_eq!(alpha_of(1.0, false), 0xFF);
    }

    #[test]
    fn a_picture_gives_the_colour_there_is_most_of_and_a_grey_one_none() {
        let px = [fill(Rgba(200, 110, 30, 255), 30), fill(Rgba(20, 90, 200, 255), 70)].concat();
        let c = of_picture(&px).unwrap();
        assert!((200.0..235.0).contains(&hsl(c).0), "{c:?}");
        assert!(accent::contrast(c, Rgba(0x13, 0x13, 0x18, 255)) >= 5.0);
        assert_eq!(of_picture(&fill(Rgba(90, 90, 90, 255), 16)), None);
        assert_eq!(of_picture(&[]), None);
    }
}
