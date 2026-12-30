//! The shades everything is drawn in. Each is white or black, more or less of
//! it, over whatever the glass shows: so a card is lighter than light glass, and
//! never a grey smudge on it. Nobody mixes a fill of their own from the colour
//! of the words.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::{Rgba, Theme, accent};

const WHITE: Rgba = Rgba(0xFF, 0xFF, 0xFF, 0xFF);
/// What is written on a bright colour.
const NIGHT: Rgba = Rgba(0x10, 0x10, 0x14, 0xFF);
/// Red enough to be seen from afar, and dark enough for small white words.
const UNREAD: Rgba = Rgba(0xDD, 0x2F, 0x42, 0xFF);

/// From here on something is nearly full, and from there on it is full (0 to 1).
const MUCH: f32 = 0.80;
const TOO_MUCH: f32 = 0.92;
/// How strong the empty part beside it is then.
const LOUD: f32 = 0.3;

impl Rgba {
    /// The same colour, this opaque (0 to 1).
    pub fn alpha(self, a: f32) -> Rgba {
        Rgba(self.0, self.1, self.2, (a.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}

/// White this opaque.
const fn white(a: u8) -> Rgba {
    Rgba(0xFF, 0xFF, 0xFF, a)
}

/// Black this opaque.
const fn black(a: u8) -> Rgba {
    Rgba(0, 0, 0, a)
}

const fn solid(rgb: u32) -> Rgba {
    Rgba((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, 0xFF)
}

impl Theme {
    fn either(&self, on_dark: Rgba, on_light: Rgba) -> Rgba {
        if self.is_dark() { on_dark } else { on_light }
    }

    /// What lies on the glass: cards, tiles, rows that belong together.
    pub fn card(&self) -> Rgba {
        self.either(white(17), white(117))
    }

    /// What fields and pickers sit in.
    pub fn well(&self) -> Rgba {
        self.either(white(17), black(14))
    }

    /// Buttons, and the empty part of sliders, rings and switches.
    pub fn track(&self) -> Rgba {
        self.either(white(31), black(30))
    }

    /// What lies on top in a well: the chosen cell, a field that is typed in.
    pub fn raised(&self) -> Rgba {
        self.either(white(43), white(224))
    }

    /// The light under the pointer.
    pub fn glow(&self) -> Rgba {
        self.either(white(17), black(18))
    }

    /// A thin line between two things.
    pub fn line(&self) -> Rgba {
        self.either(white(23), black(20))
    }

    /// Words said more quietly: a second line, a heading.
    pub fn dim(&self) -> Rgba {
        self.subtext
    }

    /// The quietest there are: hints, ages, what is over. Still words, so they can be
    /// read, and still quieter than `dim`.
    pub fn faint(&self) -> Rgba {
        self.either(white(136), black(140))
    }

    pub fn good(&self) -> Rgba {
        self.either(solid(0x4A_DE80), solid(0x15_803D))
    }

    pub fn warn(&self) -> Rgba {
        self.either(solid(0xFB_BF24), solid(0xB4_5309))
    }

    pub fn bad(&self) -> Rgba {
        self.either(solid(0xF8_7171), solid(0xB9_1C1C))
    }

    /// Words and signs on the accent. On light glass the accent is always dark
    /// enough for white ones.
    pub fn on_accent(&self) -> Rgba {
        if self.is_dark() { self.ink_on(self.accent) } else { WHITE }
    }

    /// The same on any other colour, such as an album cover's: whichever reads
    /// better.
    pub fn ink_on(&self, c: Rgba) -> Rgba {
        if accent::contrast(c, NIGHT) >= accent::contrast(c, WHITE) { NIGHT } else { WHITE }
    }

    /// The number of what waits to be read, on the corner of an app's icon: what it
    /// lies on, and what it is written in. The same on dark and on light glass, for it
    /// lies on the icon and not on the glass.
    pub fn unread(&self) -> (Rgba, Rgba) {
        (UNREAD, WHITE)
    }

    /// For something `v` full (0 to 1).
    pub fn load(&self, v: f32) -> Rgba {
        if v > TOO_MUCH {
            self.bad()
        } else if v > MUCH {
            self.warn()
        } else {
            self.accent
        }
    }

    /// The empty part beside it. That is all there is to see of something with
    /// nothing left, so it has to say so.
    pub fn load_track(&self, v: f32) -> Rgba {
        if v > MUCH { self.load(v).alpha(LOUD) } else { self.track() }
    }
}

#[cfg(test)]
mod tests {
    use super::super::palette;
    use super::*;

    fn both() -> [Theme; 2] {
        [true, false].map(|dark| palette::glass(dark, palette::FALLBACK))
    }

    /// `top` over an opaque colour.
    fn over(top: Rgba, below: Rgba) -> Rgba {
        let k = f32::from(top.3) / 255.0;
        let m = |t: u8, b: u8| (f32::from(t) * k + f32::from(b) * (1.0 - k)).round() as u8;
        Rgba(m(top.0, below.0), m(top.1, below.1), m(top.2, below.2), 0xFF)
    }

    /// The glass over a window in a middle grey.
    fn glass(t: &Theme) -> Rgba {
        over(t.tint, Rgba(0x80, 0x80, 0x80, 0xFF))
    }

    #[test]
    fn the_shades_are_smooths_but_for_those_nobody_could_see() {
        let [d, l] = both();
        // Smooth has 107 and 112 for `faint`; and on light glass 20 for `track`, 11 for
        // `glow`, a lighter green and a lighter red.
        let of = |t: &Theme| [t.card(), t.well(), t.track(), t.raised(), t.glow(), t.line(), t.faint()];
        assert_eq!(of(&d), [17, 17, 31, 43, 17, 23, 136].map(white));
        assert_eq!(of(&l), [white(117), black(14), black(30), white(224), black(18), black(20), black(140)]);
        assert_eq!((d.dim(), l.dim()), (d.subtext, l.subtext));
        assert_eq!((d.dim(), l.dim()), (white(168), black(158)), "two thirds of white and of black");
        assert_eq!([d.good(), d.warn(), d.bad()], [Rgba(0x4A, 0xDE, 0x80, 0xFF), Rgba(0xFB, 0xBF, 0x24, 0xFF), Rgba(0xF8, 0x71, 0x71, 0xFF)]);
        assert_eq!([l.good(), l.warn(), l.bad()], [Rgba(0x15, 0x80, 0x3D, 0xFF), Rgba(0xB4, 0x53, 0x09, 0xFF), Rgba(0xB9, 0x1C, 0x1C, 0xFF)]);
        assert_eq!(l.text, Rgba(0x16, 0x16, 0x1A, 0xFF));
        assert_eq!(Rgba(1, 2, 3, 0xFF).alpha(0.35), Rgba(1, 2, 3, 89));
    }

    #[test]
    fn a_card_is_lighter_than_light_glass_and_what_is_let_into_it_darker() {
        let [d, l] = both();
        let bright = |c: Rgba| accent::luminance(c);
        let light = glass(&l);
        for c in [l.card(), l.raised()] {
            assert!(bright(over(c, light)) > bright(light), "{c:?}");
        }
        for c in [l.track(), l.well(), l.glow(), l.line()] {
            assert!(bright(over(c, light)) < bright(light), "{c:?}");
        }
        // Dark glass gets lighter with everything that lies on it.
        for c in [d.card(), d.raised(), d.track(), d.well(), d.glow(), d.line()] {
            assert!(bright(over(c, glass(&d))) > bright(glass(&d)), "{c:?}");
        }
    }

    /// Over a window in a middle grey, at the strength the glass has at first.
    #[test]
    fn quiet_words_and_signs_can_be_told_from_the_glass() {
        for t in both() {
            let on = |c: Rgba| accent::contrast(over(c, glass(&t)), glass(&t));
            assert!(on(t.faint()) > 4.3, "hints are words: {}", on(t.faint()));
            assert!(on(t.dim()) > on(t.faint()) + 1.0, "and quieter than a second line: {} {}", on(t.dim()), on(t.faint()));
            // The red on dark glass is Smooth's: a deeper one is seen less, a paler one is pink.
            assert!(on(t.bad()) > if t.is_dark() { 3.9 } else { 4.5 }, "red words: {}", on(t.bad()));
            assert!(on(t.good()) > 3.0 && on(t.warn()) > 3.0, "signs: {} {}", on(t.good()), on(t.warn()));
        }
    }

    /// The light under the pointer, and the empty part of a slider, are seen about as
    /// well on light glass as on dark.
    #[test]
    fn light_glass_shows_the_pointer_and_an_empty_slider_as_dark_glass_does() {
        // How light something looks (0 to 100), not how much light it is.
        let light = |c: Rgba| 116.0 * accent::luminance(c).cbrt() - 16.0;
        let [d, l] = both().map(|t| [t.glow(), t.track()].map(|c| (light(over(c, glass(&t))) - light(glass(&t))).abs()));
        for (d, l) in d.into_iter().zip(l) {
            assert!((0.8..1.2).contains(&(l / d)), "{d} on dark, {l} on light");
        }
    }

    #[test]
    fn what_is_written_on_a_colour_can_be_read() {
        for h in (0..360).step_by(15) {
            let seed = palette::from_hsl(h as f32, 0.7, 0.62);
            for dark in [true, false] {
                let t = palette::glass(dark, seed);
                assert!(accent::contrast(t.on_accent(), t.accent) > 3.0, "{h} {dark}: {:?} on {:?}", t.on_accent(), t.accent);
                assert_eq!(dark || t.on_accent() == WHITE, true, "always white on light glass");
                let cover = palette::from_hsl(h as f32, 0.6, 0.5);
                assert!(accent::contrast(t.ink_on(cover), cover) > 4.0);
            }
        }
        let t = Theme::default();
        assert_eq!((t.ink_on(Rgba(0xFF, 0xF0, 0x40, 0xFF)), t.ink_on(Rgba(0x20, 0x20, 0x60, 0xFF))), (NIGHT, WHITE));
    }

    #[test]
    fn small_words_on_the_red_of_a_badge_can_be_read() {
        for t in both() {
            let (red, ink) = t.unread();
            assert!(accent::contrast(red, ink) >= 4.5, "{red:?}");
            assert!(red.0 > 0xD0 && red.1 < 0x40 && red.2 < 0x50, "still the red it was: {red:?}");
        }
    }

    #[test]
    fn what_is_nearly_full_says_so_and_so_does_the_room_beside_it() {
        for t in both() {
            assert_eq!([0.0, 0.8, 0.81, 0.92, 0.93, 1.0].map(|v| t.load(v)), [t.accent, t.accent, t.warn(), t.warn(), t.bad(), t.bad()]);
            assert_eq!((t.load_track(0.8), t.load_track(0.9), t.load_track(1.0)), (t.track(), t.warn().alpha(0.3), t.bad().alpha(0.3)));
        }
    }

    /// On light glass some of the text's colour is a grey smudge.
    #[test]
    fn no_panel_mixes_a_shade_of_its_own_from_the_colour_of_the_words() {
        fn look(at: &std::path::Path, found: &mut Vec<String>) {
            for f in std::fs::read_dir(at).unwrap().map(|f| f.unwrap().path()) {
                if f.is_dir() {
                    look(&f, found);
                } else if f.extension().is_some_and(|e| e == "rs") && !f.ends_with("config/shades.rs") {
                    let lines = std::fs::read_to_string(&f).unwrap();
                    let own = lines.lines().enumerate().filter(|(_, l)| ["text.0,", "text.1,"].iter().any(|s| l.contains(s)));
                    found.extend(own.map(|(i, l)| format!("{}:{}: {}", f.display(), i + 1, l.trim())));
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        for folder in ["config", "ui", "access", "controls", "taskmgr", "widgets", "ai", "screentime", "wallpaper"] {
            look(&src.join(folder), &mut found);
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
