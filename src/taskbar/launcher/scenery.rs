//! The colour of an icon, for the cards of Alt+Tab.

use crate::config::Rgba;
use crate::render::image::accent_from_pixels;

/// An icon's own colour, from what of it shows; none for a grey one.
pub fn shade_of(px: &[u8]) -> Option<Rgba> {
    const SHOWS: u8 = 0x80;
    let seen: Vec<u8> = px.chunks_exact(4).filter(|p| p[3] >= SHOWS).flatten().copied().collect();
    accent_from_pixels(&seen)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_has_the_colour_of_what_shows_of_it() {
        let clear = [0u8; 4 * 300];
        let red: Vec<u8> = [30, 30, 220, 255].repeat(100);
        let c = shade_of(&[clear.as_slice(), red.as_slice()].concat()).expect("mostly clear, and red");
        assert!(c.0 > 180 && c.1 < 90 && c.2 < 90, "{c:?}");
        assert_eq!(shade_of(&[120, 120, 120, 255].repeat(50)), None);
        assert_eq!(shade_of(&clear), None);
    }
}
