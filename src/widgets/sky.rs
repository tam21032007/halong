//! The weather's signs: Windows' own coloured ones, which can be told on dark
//! and on light glass, from the size of a word up to that of a picture.
//!
//! From Smooth (GPL-3.0-only), changed since.

use crate::layout::RectF;
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    Clear,
    Partly,
    Cloudy,
    Fog,
    Rain,
    Snow,
    Storm,
}

/// How large a sign is written to fill a square of 1.
const FILLS: f32 = 0.78;
/// How dark the line around it is on light glass.
const EDGE: f32 = 0.42;
const EDGE_FOR: f32 = 26.0;
/// The lines of mist, as parts of the sign: how far down, from where to where.
const MIST: [(f32, f32, f32); 2] = [(0.72, 0.14, 0.86), (0.87, 0.28, 0.72)];
const MIST_H: f32 = 0.065;

/// At night the moon for the sun. Windows' own sign for fog is a picture in a
/// frame: it is a cloud here, above two lines of mist.
fn sign(sky: Sky, day: bool) -> &'static str {
    match sky {
        Sky::Clear if day => "\u{2600}\u{FE0F}",
        Sky::Clear => "\u{1F319}",
        Sky::Partly if day => "\u{26C5}",
        Sky::Partly | Sky::Cloudy | Sky::Fog => "\u{2601}\u{FE0F}",
        Sky::Rain => "\u{1F327}\u{FE0F}",
        Sky::Snow => "\u{1F328}\u{FE0F}",
        Sky::Storm => "\u{26C8}\u{FE0F}",
    }
}

/// The sign for `sky` in the middle of `r`, as large as fits.
pub fn draw(p: &mut Painter, r: RectF, sky: Sky, day: bool) {
    let mut side = r.w.min(r.h);
    let mut r = RectF { x: r.x + (r.w - side) / 2.0, y: r.y + (r.h - side) / 2.0, w: side, h: side };
    if sky == Sky::Fog {
        let ink = p.theme.dim();
        for (y, from, to) in MIST {
            p.round_rect(RectF { x: r.x + side * from, y: r.y + side * y, w: side * (to - from), h: side * MIST_H }, side * MIST_H / 2.0, ink);
        }
        r = RectF { x: r.x + side * 0.09, y: r.y - side * 0.08, w: side * 0.82, h: side * 0.82 };
        side = r.w;
    }
    let st = TextStyle { size: side * FILLS, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
    // Its line is wider and higher than what is seen of it. Words beside it say
    // the same to screen readers.
    let line = RectF { x: r.x - side, y: r.y - side * 0.5, w: 3.0 * side, h: 2.0 * side };
    if !p.theme.is_dark() && sky != Sky::Clear {
        // Clouds are nearly white: on light glass a line around them says where they are.
        // The larger the sign, the less it needs.
        let edge = TextStyle { color: p.theme.text.alpha(EDGE * (EDGE_FOR / side).clamp(0.4, 1.0)), ..st };
        for (x, y) in [(-0.5, 0.0), (0.5, 0.0), (0.0, -0.5), (0.0, 0.7)] {
            p.emoji_lines(sign(sky, day), RectF { x: line.x + x, y: line.y + y, ..line }, &edge);
        }
    }
    p.untold(|p| p.text(sign(sky, day), line, &st));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgba;
    use crate::ui::painter::shot;

    const ALL: [Sky; 7] = [Sky::Clear, Sky::Partly, Sky::Cloudy, Sky::Fog, Sky::Rain, Sky::Snow, Sky::Storm];

    #[test]
    fn every_sky_has_a_sign_and_only_a_clear_or_half_clear_one_knows_the_night() {
        let days: std::collections::HashSet<_> = ALL.map(|s| sign(s, true)).into();
        assert_eq!(days.len(), ALL.len() - 1, "fog is a cloud, with lines below it");
        let same: Vec<Sky> = ALL.into_iter().filter(|s| sign(*s, true) == sign(*s, false)).collect();
        assert_eq!(same, [Sky::Cloudy, Sky::Fog, Sky::Rain, Sky::Snow, Sky::Storm]);
    }

    #[test]
    fn a_sign_has_colours_and_stays_near_its_place() {
        let px = shot::drawn(&shot::device(), (80, 80), 1.0, (0, 0), Rgba(0x80, 0x80, 0x80, 0xFF), |p| draw(p, RectF { x: 20.0, y: 20.0, w: 40.0, h: 40.0 }, Sky::Clear, true));
        let at = |x: usize, y: usize| { let i = (y * 80 + x) * 4; [px[i + 2], px[i + 1], px[i]] };
        let [r, g, b] = at(40, 40);
        assert!(r > 200 && g > 100 && b < 160, "a yellow sun: {:?}", at(40, 40));
        // Nothing of it far outside.
        for i in 0..80 {
            assert!([at(i, 3), at(i, 76), at(3, i), at(76, i)].iter().all(|c| *c == [0x80; 3]), "{i}");
        }
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_sky_signs() {
        for (name, day) in [("day", true), ("night", false)] {
            shot::tall(&format!("sky-{name}"), 440.0, 150.0, |p, area| {
                for (i, s) in ALL.into_iter().enumerate() {
                    let x = area.x + 16.0 + 59.0 * i as f32;
                    for (y, side) in [(18.0, 20.0), (50.0, 26.0), (86.0, 56.0)] {
                        draw(p, RectF { x: x + (56.0 - side) / 2.0, y, w: side, h: side }, s, day);
                    }
                }
            });
        }
    }
}
