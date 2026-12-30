//! How the dock looks as islands: Smooth's sizes, words side by side instead of
//! over each other, and its colours for what is quiet, high or nearly full.
//! Where each piece of glass goes is in `layout.rs`, the glass itself in
//! `render/segments.rs`.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::bar::{self, BarHit, BarScene, Look, Mic, TaskCell, picture, signs};
use super::clock;
use super::gauges::{How, percent};
use super::geometry::Side;
use super::lang::LangLabel;
use super::layout::{DockParts, Gauge};
use super::spring::{BADGE_ROOM, MARK, SEARCH};
use crate::config::{Rgba, StartLogo, Theme};
use crate::controls::panel::battery_glyph;
use crate::layout::RectF;
use crate::render::hopper::{LEAP, STRETCHED};
use crate::render::lens::GROWTH;
use crate::ui::painter::{Painter, TextStyle};

/// `[taskbar] height` as it is usually, and at its least; islands are as thick as
/// Smooth's with the usual one: thinner than one long dock, whose glass has two
/// lines to hold.
const USUAL: f32 = 48.0;
const LEAST: f32 = 32.0;
const THICK: f32 = 40.0;
/// Room in the strip beside the glass on the side of the screen's middle, for
/// what stands out of it: icons that grow, glass that swings. Maximised windows
/// keep clear of it; an icon that hops goes higher (`full_head`).
pub(super) const HEAD: f32 = 10.0;
/// The row never comes nearer to the ends of its edge than this.
pub(super) const MARGIN: f32 = 8.0;
/// An app's button and its icon.
pub(super) const SLOT: f32 = 42.0;

/// How long the buttons are next to that, for icons of this size: those smaller than
/// usual only leave room.
pub(super) fn slots(icons: f32) -> f32 {
    icons.max(1.0)
}
pub(super) const ICON: f32 = 26.0;
/// Room between an icon and the glass's two sides, together, on the thinnest.
const ICON_ROOM: f32 = 8.0;
/// The light under the pointer behind an icon.
const LIT: (f32, f32) = (38.0, 34.0);
const LIT_RADIUS: f32 = 11.0;
/// And behind a sign: this far from the glass's sides.
const SIGN_INSET: f32 = 4.0;
/// It reaches a little further to both sides than they do.
const SIGN_MORE: f32 = 3.0;
/// The dot under a running app: its length with one window, with several, and
/// for the app in front.
const DOT_ONE: f32 = 4.0;
const DOT_MORE: f32 = 9.0;
const DOT_ACTIVE: f32 = 16.0;
const DOT_THICK: f32 = 3.4;
/// From the glass's side at the screen's edge to the dot's middle.
const DOT_FROM_EDGE: f32 = 4.3;
/// Icons stand this much nearer to the middle of the screen: the dot is below.
const RAISED: f32 = 1.0;
/// Of the square of an icon, squares like Windows' take so much on Start's button.
const LOGO: f32 = 0.71;
const SEARCH_ICON: f32 = 20.0;
const GLYPH_SEARCH: char = '\u{E721}';
const GLYPH_MORE: char = '\u{E712}';
const GLYPH_DESKTOP: char = '\u{E7F4}';
/// Under this much a battery that isn't charging is in red.
const BATTERY_LOW: u8 = 10;

/// How wide text is, by its size and weight (DIP).
pub(super) type Width<'a> = &'a dyn Fn(&str, f32, u16) -> f32;

/// How thick the glass is for the size chosen and icons `k` times as large as
/// usual: it grows with them, so every step of both sliders can be seen.
pub(super) fn thickness(height: f32, k: f32) -> f32 {
    let usual = THICK - ICON;
    let room = if height < USUAL {
        ICON_ROOM + (usual - ICON_ROOM) * (height - LEAST) / (USUAL - LEAST)
    } else {
        usual + height - USUAL
    };
    ICON * k + room.max(ICON_ROOM)
}

/// How far an icon that has grown the most stands out of its glass, with a badge
/// on it (DIP).
fn stands_out(thick: f32, k: f32) -> f32 {
    let glass = RectF { x: 0.0, y: 0.0, w: SLOT * k, h: thick };
    BADGE_ROOM - icon_rect(glass, Side::Bottom, k, 1.0 + GROWTH).y
}

/// The room above the glass the dock always uses, and that of its window: a full
/// hop higher.
pub(super) fn rest_head(thick: f32, k: f32) -> f32 {
    stands_out(thick, k).max(HEAD).ceil()
}

pub(super) fn full_head(thick: f32, k: f32) -> f32 {
    let grown = 1.0 + GROWTH;
    rest_head(thick, k) + (LEAP * grown + (STRETCHED - 1.0) * ICON * k * grown).ceil()
}

/// Smooth's colours, dark on light glass and light on dark.
#[derive(Clone, Copy, Debug)]
pub struct Shades {
    pub text: Rgba,
    /// What is said more quietly, and what is there only for its shape.
    pub dim: Rgba,
    pub faint: Rgba,
    /// The empty part of a ring.
    pub track: Rgba,
    pub accent: Rgba,
    pub warn: Rgba,
    pub bad: Rgba,
}

impl Default for Shades {
    fn default() -> Self {
        Shades::of(&Theme::default())
    }
}

impl Shades {
    pub(super) fn of(t: &Theme) -> Shades {
        Shades { text: t.text, dim: t.dim(), faint: t.faint(), track: t.track(), accent: t.accent, warn: t.warn(), bad: t.bad() }
    }

    /// For something `v` full (0 to 1).
    pub(super) fn load(&self, v: f32) -> Rgba {
        if v > 0.92 {
            self.bad
        } else if v > 0.8 {
            self.warn
        } else {
            self.accent
        }
    }

    /// The empty part next to it. That is all there is to see of a plan with
    /// nothing left, so it has to say so.
    pub(super) fn load_track(&self, v: f32) -> Rgba {
        if v > 0.8 {
            let c = self.load(v);
            Rgba(c.0, c.1, c.2, 0x4D)
        } else {
            self.track
        }
    }
}

/// Lays things out from left to right. Without a painter it only measures, so
/// what is measured and what is drawn can't differ.
pub struct Flow<'a, 'p> {
    p: Option<&'a mut Painter<'p>>,
    width: Width<'a>,
    /// How far it has come (DIP).
    pub x: f32,
    y: f32,
    h: f32,
    /// How large everything is next to the usual size.
    pub k: f32,
}

impl<'a, 'p> Flow<'a, 'p> {
    pub(super) fn measuring(width: Width<'a>, k: f32) -> Self {
        Flow { p: None, width, x: 0.0, y: 0.0, h: 0.0, k }
    }

    /// From the start of `cell`, in the middle of its height.
    pub(super) fn drawing(p: &'a mut Painter<'p>, width: Width<'a>, k: f32, cell: RectF) -> Self {
        Flow { p: Some(p), width, x: cell.x, y: cell.y, h: cell.h, k }
    }

    pub(super) fn gap(&mut self, w: f32) {
        self.x += w * self.k;
    }

    /// Something `w` wide that `f` draws.
    pub(super) fn add(&mut self, w: f32, f: impl FnOnce(&mut Painter, RectF)) {
        self.place(w * self.k, f);
    }

    fn place(&mut self, w: f32, f: impl FnOnce(&mut Painter, RectF)) {
        let r = RectF { x: self.x, y: self.y, w, h: self.h };
        if let Some(p) = &mut self.p {
            f(p, r);
        }
        self.x += w;
    }

    pub(super) fn icon(&mut self, glyph: char, size: f32, c: Rgba) {
        let k = self.k;
        self.add(size + 2.0, |p, r| p.icon(glyph, r, size * k, c));
    }

    /// Text in the room `like` would take, if that is more.
    pub(super) fn sized(&mut self, s: &str, like: &str, (size, weight): (f32, u16), c: Rgba) {
        let size = size * self.k;
        let w = (self.width)(s, size, weight).max((self.width)(like, size, weight)).ceil() + 1.0;
        let st = TextStyle { size, weight, color: c, ..TextStyle::default() };
        self.place(w, |p, r| p.text(s, r, &st));
    }
}

/// The battery and its percentage, `BATTERY_LIKE` wide at least.
fn battery(f: &mut Flow, (pct, charging): (u8, bool), c: &Shades) {
    let colour = if pct <= BATTERY_LOW && !charging { c.bad } else { c.text };
    f.gap(4.0);
    f.icon(battery_glyph(pct, charging), 17.0, colour);
    f.gap(3.0);
    f.sized(&percent(f32::from(pct) / 100.0), "88%", (12.5, 400), c.dim);
    f.gap(5.0);
}

/// The keyboard language, and quietly for which country, side by side.
fn language(f: &mut Flow, l: &LangLabel, c: &Shades) {
    f.gap(6.0);
    f.sized(&l.lang, "ENG", (12.5, 400), c.text);
    if !l.region.is_empty() {
        f.gap(3.0);
        f.sized(&l.region, &l.region, (11.0, 400), c.dim);
    }
    f.gap(5.0);
}

/// Whether the microphone's sign shows: on islands only while it says something.
/// One long dock has a button for it, whatever it does.
pub(super) fn shows_mic(islands: bool, m: Mic) -> bool {
    !islands || m.muted || m.in_use
}

/// The day, quietly, and the time.
fn time(f: &mut Flow, (time, day): &(String, String), c: &Shades) {
    f.gap(8.0);
    f.sized(day, day, (13.0, 400), c.dim);
    f.gap(7.0);
    f.sized(time, &clock::time_of(20 * 60), (13.5, 600), c.text);
    f.gap(6.0);
}

/// How long the language is, the battery and the clock (0 for what isn't there).
pub(super) fn signs_len(scene: &BarScene, k: f32, width: Width) -> (f32, f32, f32) {
    let c = Shades::default();
    let len = |draw: &dyn Fn(&mut Flow)| {
        let mut f = Flow::measuring(width, k);
        draw(&mut f);
        f.x.ceil()
    };
    let lang = scene.lang.as_ref().map_or(0.0, |l| len(&|f| language(f, l, &c)));
    (lang, scene.battery.map_or(0.0, |b| len(&|f| battery(f, b, &c))), scene.clock.as_ref().map_or(0.0, |t| len(&|f| time(f, t, &c))))
}

/// Where the icon of the button `cell` is, grown `zoom` times: it stands on the
/// side of the screen's edge and grows away from it.
pub(super) fn icon_rect(cell: RectF, side: Side, k: f32, zoom: f32) -> RectF {
    let (rest, size) = (ICON * k, ICON * k * zoom);
    let x = cell.x + (cell.w - size) / 2.0;
    let middle = cell.y + cell.h / 2.0;
    let y = if side == Side::Top { middle + RAISED - rest / 2.0 } else { middle - RAISED + rest / 2.0 - size };
    RectF { x, y, w: size, h: size }
}

/// Where Start's mark and the magnifier are in their buttons, grown as the icons
/// are: a square as large as an icon.
pub(super) fn mark_rect(start: RectF, side: Side, k: f32, grown: f32) -> RectF {
    bar::centred(up(start, side, k, grown), ICON * k * grown)
}

/// The line icons stand on and grow from, across the dock (DIP in the window).
pub(super) fn base_line(cell: RectF, side: Side, k: f32) -> f32 {
    let r = icon_rect(cell, side, k, 1.0);
    if side == Side::Top { r.y } else { r.y + r.h }
}

/// Start's mark in the square of an icon.
pub(super) fn mark(p: &mut Painter, at: RectF, logo: StartLogo, accent: Rgba) {
    bar::start_mark(p, at, LOGO, logo, accent);
}

pub(super) fn magnifier(p: &mut Painter, at: RectF, c: Rgba) {
    p.icon(GLYPH_SEARCH, at, SEARCH_ICON * at.w / ICON, c);
}

/// What stands where the icons do grows away from the edge with them.
fn up(cell: RectF, side: Side, k: f32, grown: f32) -> RectF {
    let by = (grown - 1.0) * ICON * k / 2.0;
    RectF { y: if side == Side::Top { cell.y + by } else { cell.y - by }, ..cell }
}

/// The dots of the running apps, by the apps' keys: how long each says how many
/// windows there are and which is in front.
pub(super) fn dots<'a>(parts: &'a DockParts, scene: &'a BarScene, side: Side, c: &'a Shades) -> impl Iterator<Item = (&'a str, RectF, Rgba)> {
    parts.tasks.iter().zip(&scene.tasks).filter(|(_, t)| t.running).map(move |(cell, t)| {
        let (len, colour) = match (t.flashing, t.active) {
            (true, _) => (DOT_ACTIVE, c.warn),
            (_, true) => (DOT_ACTIVE, c.accent),
            // As on a dock of one piece (`bar::task`): so thin a line has to be seen.
            _ => (if t.several { DOT_MORE } else { DOT_ONE }, c.dim),
        };
        (t.key.as_str(), dot_rect(*cell, side, len), colour)
    })
}

/// The dot of a running app.
fn dot_rect(cell: RectF, side: Side, len: f32) -> RectF {
    let y = if side == Side::Top { cell.y + DOT_FROM_EDGE } else { cell.y + cell.h - DOT_FROM_EDGE };
    RectF { x: cell.x + (cell.w - len) / 2.0, y: y - DOT_THICK / 2.0, w: len, h: DOT_THICK }
}

/// The light under the pointer for the part `hit` in `cell`, on an island at
/// `island`: where, and its corners. What fills an island alone lights up as a
/// whole.
pub(super) fn lit(hit: BarHit, cell: RectF, island: RectF, k: f32) -> (RectF, f32) {
    let centred = |w: f32, h: f32| RectF { x: cell.x + (cell.w - w) / 2.0, y: cell.y + (cell.h - h) / 2.0, w, h };
    match hit {
        // Those that say something in words begin and end close to them.
        BarHit::Gauge(Gauge::Weather) | BarHit::Clock | BarHit::Lang | BarHit::Mic | BarHit::Camera | BarHit::Net | BarHit::Sound | BarHit::Quick | BarHit::Battery => {
            let h = cell.h - 2.0 * SIGN_INSET;
            (RectF { x: cell.x - SIGN_MORE, y: cell.y + SIGN_INSET, w: cell.w + 2.0 * SIGN_MORE, h }, h / 2.0)
        }
        // Two that share one light up one at a time.
        BarHit::Gauge(_) if island.w > cell.w + 1.0 => {
            let h = cell.h - 2.0 * SIGN_INSET;
            (RectF { x: cell.x + SIGN_INSET, y: cell.y + SIGN_INSET, w: cell.w - 2.0 * SIGN_INSET, h }, h / 2.0)
        }
        BarHit::Gauge(_) | BarHit::Desktop => (island, island.h / 2.0),
        BarHit::Start | BarHit::Search | BarHit::Task(_) | BarHit::More | BarHit::Bin => (centred((LIT.0 * k).min(cell.w - 2.0), (LIT.1 * k).min(cell.h - 4.0)), LIT_RADIUS * k),
        BarHit::Tray(_) | BarHit::Chevron | BarHit::TrayMore => (centred(cell.w - 2.0, cell.h - 2.0 * SIGN_INSET), LIT_RADIUS * k),
    }
}

/// One app: its icon, and how many are waiting to be read.
fn app(p: &mut Painter, cell: RectF, t: &TaskCell, c: &Shades, look: &Look) {
    let (k, zoom) = (look.icons, look.grown(cell));
    let at = icon_rect(cell, look.side, look.pictures, zoom);
    if t.flashing {
        let (r, radius) = lit(BarHit::Task(0), cell, cell, k);
        p.round_rect(r, radius, Rgba(c.warn.0, c.warn.1, c.warn.2, 0x40));
    }
    if !look.away.has(&t.key) {
        picture(p, t, at, zoom, c.dim);
    }
}

/// All of the dock's drawing but the glass.
pub(super) fn paint(p: &mut Painter, parts: &DockParts, scene: &BarScene, look: &Look) {
    let c = Shades { accent: scene.accent, ..Shades::of(look.theme) };
    let k = look.icons;
    if parts.start.w > 0.0 && !look.away.has(MARK) {
        mark(p, mark_rect(parts.start, look.side, look.pictures, look.grown(parts.start)), scene.start_logo, scene.accent);
    }
    if let Some(cell) = parts.search.filter(|_| !look.away.has(SEARCH)) {
        magnifier(p, mark_rect(cell, look.side, look.pictures, look.grown(cell)), c.text);
    }
    for (cell, t) in parts.tasks.iter().zip(&scene.tasks) {
        app(p, *cell, t, &c, look);
    }
    if look.dots {
        for (_, r, colour) in dots(parts, scene, look.side, &c) {
            p.round_rect(r, DOT_THICK / 2.0, colour);
        }
    }
    if let Some(cell) = parts.more {
        // One that doesn't fit may be calling.
        let calls = scene.tasks.iter().skip(parts.tasks.len()).any(|t| t.flashing);
        p.icon(GLYPH_MORE, cell, 16.0 * k, if calls { c.warn } else { c.dim });
    }
    if let Some(d) = parts.bin_divider {
        p.round_rect(RectF { x: d.x + d.w / 2.0 - 0.5, y: d.y + d.h * 0.28, w: 1.0, h: d.h * 0.44 }, 0.5, c.track);
    }
    if let (Some(cell), Some(bin)) = (parts.bin, &scene.bin) {
        app(p, cell, bin, &c, look);
    }
    for (g, cell) in &parts.gauges {
        if let Some((_, face)) = scene.gauges.iter().find(|(of, _)| of == g) {
            face.draw(p, *cell, How::Island, k, &c, look.width);
        }
    }
    signs(p, parts, scene, look);
    if let (Some(cell), Some(l)) = (parts.lang, &scene.lang) {
        language(&mut Flow::drawing(p, look.width, k, cell), l, &c);
    }
    if let (Some(cell), Some(level)) = (parts.battery, scene.battery) {
        battery(&mut Flow::drawing(p, look.width, k, cell), level, &c);
    }
    if let (Some(cell), Some(now)) = (parts.clock, &scene.clock) {
        time(&mut Flow::drawing(p, look.width, k, cell), now, &c);
    }
    if let Some(cell) = parts.desktop {
        p.icon(GLYPH_DESKTOP, cell, 18.0 * k, if scene.desktop_line { c.text } else { c.faint });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_pictures_keep_the_slot_radius() {
        use crate::render::lens::reach;
        assert_eq!([0.6, 0.8, 1.0].map(|k| reach(slots(k))), [92.0; 3], "their buttons are as far apart as ever");
        assert_eq!(reach(slots(1.25)), 115.0);
        // In buttons it is the same at each size.
        assert!([0.8, 1.0, 1.25, 1.5].iter().all(|k| (reach(slots(*k)) / (SLOT * slots(*k)) - 92.0 / 42.0).abs() < 1e-4));
    }

    #[test]
    fn with_the_usual_setting_islands_are_as_thick_as_smooths() {
        let usual = crate::config::TaskbarCfg::default();
        assert_eq!((thickness(usual.height_dip(), usual.icon_scale()), HEAD), (40.0, 10.0));
        assert_eq!((thickness(32.0, 1.0), thickness(72.0, 1.0)), (34.0, 64.0));
    }

    #[test]
    fn every_step_of_both_sliders_shows() {
        // As Settings offers them.
        let sizes: Vec<f32> = (0..=20).map(|i| 32.0 + 2.0 * i as f32).collect();
        let icons: Vec<f32> = (0..=5).map(|i| 1.0 + 0.1 * i as f32).collect();
        for k in &icons {
            assert!(sizes.windows(2).all(|s| thickness(s[1], *k) - thickness(s[0], *k) >= 0.7), "size, with icons {k}");
        }
        for h in &sizes {
            assert!(icons.windows(2).all(|k| thickness(*h, k[1]) > thickness(*h, k[0])), "icon size, at {h}");
            // They fit, however large: over the dot, and not beside the glass.
            for k in &icons {
                let cell = RectF { x: 0.0, y: 0.0, w: SLOT * k, h: thickness(*h, *k) };
                let icon = icon_rect(cell, Side::Bottom, *k, 1.0);
                assert!(icon.y >= 2.0 && cell.h - icon.y - icon.h >= DOT_FROM_EDGE, "{h} {k}: {icon:?}");
            }
        }
    }

    #[test]
    fn an_icon_that_has_grown_stays_in_the_room_the_dock_takes_the_pointer_in() {
        let (usual, large) = (thickness(48.0, 1.0), thickness(32.0, 1.5));
        assert!(rest_head(usual, 1.0) <= HEAD + 1.0, "as much as maximised windows keep clear of, but for a badge");
        assert!(rest_head(large, 1.5) > HEAD);
        assert!((28.0..=38.0).contains(&full_head(usual, 1.0)), "{}", full_head(usual, 1.0));
    }

    #[test]
    fn icons_grow_away_from_the_edge_and_leave_their_dot_alone() {
        let cell = RectF { x: 100.0, y: 10.0, w: SLOT, h: 40.0 };
        for (side, room) in [(Side::Bottom, cell.y), (Side::Top, 10.0)] {
            let (rest, grown) = (icon_rect(cell, side, 1.0, 1.0), icon_rect(cell, side, 1.0, 1.35));
            let dot = dot_rect(cell, side, DOT_ACTIVE);
            assert!((rest.x + rest.w / 2.0 - grown.x - grown.w / 2.0).abs() < 1e-3);
            assert_eq!((dot.x + dot.w / 2.0, dot.h), (cell.x + cell.w / 2.0, DOT_THICK));
            if side == Side::Bottom {
                assert!((rest.y + rest.h - grown.y - grown.h).abs() < 1e-3, "it stands where it stood");
                assert!(grown.y >= cell.y - room, "inside the window");
                assert!(dot.y > rest.y + rest.h && dot.y + dot.h < cell.y + cell.h);
            } else {
                assert!((rest.y - grown.y).abs() < 1e-3);
                assert!(grown.y + grown.h <= cell.y + cell.h + room);
                assert!(dot.y + dot.h < rest.y && dot.y > cell.y);
            }
        }
    }

    #[test]
    fn what_fills_an_island_lights_up_as_a_whole_and_the_rest_inside_it() {
        let island = RectF { x: 0.0, y: 10.0, w: 134.0, h: 40.0 };
        let gauge = BarHit::Gauge(super::super::layout::Gauge::Cpu);
        assert_eq!(lit(gauge, island, island, 1.0), (island, 20.0));
        let cell = RectF { x: 5.0, y: 10.0, w: SLOT, h: 40.0 };
        for (hit, more) in [(BarHit::Task(0), 0.0), (BarHit::Net, SIGN_MORE), (BarHit::Tray(0), 0.0), (BarHit::Clock, SIGN_MORE), (BarHit::Start, 0.0)] {
            let (r, radius) = lit(hit, cell, island, 1.0);
            assert!(r.x >= cell.x - more && r.y > cell.y && r.x + r.w <= cell.x + cell.w + more && r.y + r.h < cell.y + cell.h, "{hit:?}");
            assert!(r.x > island.x, "{hit:?}: it stays inside the glass");
            assert!((r.y + r.h / 2.0 - 30.0).abs() < 1e-3 && radius <= r.h / 2.0, "{hit:?}");
        }
    }

    #[test]
    fn the_colours_warn_before_the_end_and_say_so_on_an_empty_ring() {
        let c = Shades::default();
        assert_eq!([0.5, 0.85, 0.95].map(|v| c.load(v)), [c.accent, c.warn, c.bad]);
        assert_eq!(c.load_track(0.5), c.track);
        assert_eq!((c.load_track(1.0).0, c.load_track(1.0).3), (c.bad.0, 0x4D));
        let light = Shades::of(&Theme { text: Rgba(0x1C, 0x1C, 0x1E, 0xFF), ..Theme::default() });
        assert!(light.warn.0 < c.warn.0, "darker on light glass");
    }

    #[test]
    fn the_microphone_shows_only_while_it_says_something_and_the_language_on_one_line() {
        let mic = |muted, in_use| Mic { muted, in_use };
        assert!(!shows_mic(true, mic(false, false)) && shows_mic(true, mic(true, false)) && shows_mic(true, mic(false, true)));
        assert!(shows_mic(false, mic(false, false)), "on one long dock it is a button");
        let width = |s: &str, size: f32, _: u16| s.chars().count() as f32 * size * 0.6;
        let len = |l: LangLabel| {
            let mut f = Flow::measuring(&width, 1.0);
            language(&mut f, &l, &Shades::default());
            f.x
        };
        let label = |region: &str| LangLabel { lang: "ENG".into(), region: region.into() };
        assert!(len(label("US")) > len(label("")) + width("US", 11.0, 400), "beside it, not under it");
    }

    #[test]
    fn what_is_measured_is_what_is_drawn() {
        let width = |s: &str, _: f32, _: u16| s.chars().count() as f32 * 7.0;
        let mut f = Flow::measuring(&width, 2.0);
        f.gap(4.0);
        f.icon('x', 15.0, Rgba(0, 0, 0, 0));
        assert_eq!(f.x, 2.0 * 21.0);
        f.sized("7%", "88%", (13.0, 600), Rgba(0, 0, 0, 0));
        assert_eq!(f.x, 42.0 + 22.0, "as long as the longer one");
        f.add(10.0, |_, _| unreachable!("nothing is drawn"));
        assert_eq!(f.x, 84.0);
    }

    use super::super::bar::{Net, Sound};
    use super::super::gauges::{Face, Share, lengths};
    use super::super::layout::{BUTTON_W, Contents, Gauge, Group, layout_dock, layout_islands};
    use super::super::lens::Lens;
    use super::super::spring::Springs;
    use crate::config::StartLogo;
    use crate::ui::painter::{TextCache, shot};
    use smooth_core::config::Detail;
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory};

    /// The themes people get, with an accent of Smooth's own.
    fn theme(name: &str, accent: Rgba) -> Theme {
        Theme { accent, ..crate::config::parse(&format!("theme = \"{name}\"")).unwrap().active_theme().clone() }
    }

    fn light() -> Theme {
        theme("light", Rgba(0x7A, 0x5C, 0xF0, 0xFF))
    }

    fn dark() -> Theme {
        theme("glass", Rgba(0x8F, 0x7C, 0xFF, 0xFF))
    }

    fn made_up_apps(p: &mut Painter, n: usize) -> Vec<TaskCell> {
        let looks = [
            ('\u{E8B7}', Rgba(0xEA, 0xB3, 0x08, 0xFF)),
            ('\u{E774}', Rgba(0x3B, 0x82, 0xF6, 0xFF)),
            ('\u{E715}', Rgba(0x0E, 0xA5, 0xA5, 0xFF)),
            ('\u{E8D6}', Rgba(0xF9, 0x73, 0x55, 0xFF)),
            ('\u{E91B}', Rgba(0xA8, 0x55, 0xF7, 0xFF)),
            ('\u{E70B}', Rgba(0x64, 0x74, 0x8B, 0xFF)),
        ];
        (0..n)
            .map(|i| {
                let (glyph, c) = looks[i % looks.len()];
                TaskCell {
                    key: i.to_string(),
                    icon: Some(shot::app_icon(p, 52, glyph, c)),
                    px: 52,
                    large: Some(shot::app_icon(p, 80, glyph, c)),
                    badge: (i == 2).then(|| "3".into()),
                    running: i != 4,
                    several: i == 0,
                    active: i == 1,
                    flashing: i == 3,
                    pinned: true,
                }
            })
            .collect()
    }

    fn made_up_gauges(detail: Detail, used: f32) -> Vec<(Gauge, Face)> {
        let points: Vec<f32> = (0..30).map(|i| 0.2 + 0.14 * (i as f32 * 0.9).sin() + 0.1 * (i as f32 * 2.3).cos()).collect();
        let share = |name: &str, used: f32| Share { used, shown: 1.0 - used, name: name.into() };
        vec![
            (Gauge::Cpu, Face::Chart { load: 0.23, points }),
            (Gauge::Memory, Face::Ring { load: used, glyph: '\u{EEA0}', text: percent(used), more: "13.8 GB".into(), like: "15.7 GB".into() }),
            (Gauge::Limits, Face::Plans { list: vec![share("Claude", 0.38), share("Codex", 0.84)], detail }),
        ]
    }

    fn made_up(p: &mut Painter, apps: usize, theme: &Theme) -> BarScene {
        BarScene {
            tray_more: 0,
            clock: Some(("12:01 AM".into(), "Tue 29".into())),
            accent: theme.accent,
            hover: None,
            search: false,
            mic: None,
            lang: None,
            start_logo: StartLogo::Accent,
            start: true,
            battery: Some((100, false)),
            net: Some(Net::Wifi(Some(4))),
            net_rates: None,
            sound: Some(Sound::of(0.8, false)),
            quick: false,
            tasks: made_up_apps(p, apps),
            bin: None,
            tray: Vec::new(),
            chevron: None,
            desktop: false,
            desktop_line: true,
            highlight: true,
            gauges: made_up_gauges(Detail::Rings, 0.88),
            camera: false,
        }
    }

    fn contents(scene: &BarScene, gauges: [f32; super::super::layout::GAUGES], (lang_len, battery_len, clock_len): (f32, f32, f32)) -> Contents {
        Contents {
            no_start: !scene.start,
            search: scene.search,
            tasks: scene.tasks.len(),
            bin: scene.bin.is_some(),
            tray: scene.tray.len(),
            chevron: scene.chevron.is_some(),
            mic: scene.mic.is_some(),
            lang: scene.lang.is_some(),
            net: scene.net.is_some(),
            net_speed: scene.net_rates.is_some(),
            sound: scene.sound.is_some(),
            quick: scene.quick,
            battery: scene.battery.is_some(),
            clock: scene.clock.is_some(),
            desktop: scene.desktop,
            tray_more: scene.tray_more > 0,
            camera: scene.camera,
            gauges,
            lang_len,
            battery_len,
            clock_len,
            ..Contents::default()
        }
    }

    /// Something like Smooth's own pictures behind the dock, and the glass in its
    /// own colours, though nothing behind it is blurred here.
    fn behind(p: &mut Painter, all: RectF, islands: &[Group], theme: &Theme, radius: Option<f32>) {
        let is_dark = crate::render::glass::is_dark(theme);
        let (a, b) = if is_dark { (Rgba(0x3A, 0x2A, 0x9E, 0xFF), Rgba(0x1E, 0x62, 0xD0, 0xFF)) } else { (Rgba(0xF6, 0xD2, 0xC4, 0xFF), Rgba(0xC4, 0xD6, 0xF8, 0xFF)) };
        p.blend_rect(all, 0.0, a, b);
        for g in islands {
            let q = radius.unwrap_or(g.rect.h / 2.0);
            let (top, bottom) = super::super::peek::pictures::tint(theme);
            p.wash(g.rect, q, top, bottom, (0.0, g.rect.y), (0.0, g.rect.y + g.rect.h));
            p.round_rect_stroke(g.rect, q, 1.0, crate::render::glass::rim(is_dark));
        }
    }

    /// The whole row in a strip `room` long, as the window has it.
    fn picture(name: &str, room: f32, theme: &Theme, change: impl FnOnce(&mut Painter, &mut BarScene), lens: impl FnOnce(&DockParts) -> Lens, hover: Option<BarHit>) {
        picture_started(name, room, theme, change, lens, hover, (&[], None));
    }

    /// The same with lights behind apps that were started, each this far up, and the frame
    /// around the one that the keyboard is on.
    #[allow(clippy::type_complexity)]
    fn picture_started(name: &str, room: f32, theme: &Theme, change: impl FnOnce(&mut Painter, &mut BarScene), lens: impl FnOnce(&DockParts) -> Lens, hover: Option<BarHit>, (lit_up, ringed): (&[(usize, f32)], Option<usize>)) {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        let cache = TextCache::default();
        let width = |s: &str, size: f32, weight: u16| cache.width(&dwrite, s, size, weight);
        shot::take(name, room as u32, 58, |p| {
            let p = &mut shot::as_if(p, theme);
            let mut scene = made_up(p, 4, theme);
            change(p, &mut scene);
            let c = contents(&scene, lengths(&scene.gauges, How::Island, 1.0, &width), signs_len(&scene, 1.0, &width));
            let (parts, groups) = layout_islands(40.0, room - 2.0 * MARGIN, c, SLOT, 1.0);
            let (dx, dy) = (((room - parts.len) / 2.0).round(), HEAD);
            let parts = parts.moved(dx, dy);
            let groups: Vec<Group> = groups.into_iter().map(|g| Group { rect: RectF { x: g.rect.x + dx, y: g.rect.y + dy, ..g.rect }, ..g }).collect();
            behind(p, RectF { x: 0.0, y: 0.0, w: room, h: 58.0 }, &groups, theme, None);
            let hits = super::super::bar::hits_of(&parts);
            if let Some((r, h)) = hits.iter().find(|(_, h)| Some(*h) == hover).map(|(r, h)| (super::super::bar::together(&hits, *h, *r), *h)) {
                let on = groups.iter().find(|g| r.x >= g.rect.x && r.x < g.rect.x + g.rect.w).unwrap();
                let (r, radius) = lit(h, r, on.rect, 1.0);
                p.round_rect(r, radius, theme.glow());
            }
            for (g, k) in lit_up {
                let (r, radius) = lit(BarHit::Task(*g), parts.tasks[*g], parts.tasks[*g], 1.0);
                let c = crate::render::play::started_on(theme);
                p.round_rect(r, radius, c.alpha(f32::from(c.3) / 255.0 * k));
            }
            if let Some(cell) = ringed.map(|g| parts.tasks[g]) {
                let (r, radius) = lit(BarHit::Task(0), cell, cell, 1.0);
                p.round_rect_stroke(r, radius, crate::render::marks::RING, theme.accent);
            }
            let lens = lens(&parts);
            let look = Look { theme, side: Side::Bottom, lens, hair: 0.5, icons: 1.0, pictures: 1.0, radius: 0.0, width: &width, away: &Springs::default(), dots: true };
            paint(p, &parts, &scene, &look);
        });
    }

    /// The light behind an app that was started, half way up and at its brightest, beside
    /// one that calls and one under the pointer.
    #[test]
    #[ignore = "pictures of the dock as islands"]
    fn picture_started_apps() {
        for (name, theme) in super::super::peek::pictures::themes() {
            let apps = |p: &mut Painter, s: &mut BarScene| {
                s.tasks = made_up_apps(p, 6);
                s.tasks[1].active = false;
            };
            picture_started(&format!("islands-started-{name}"), 1000.0, &theme, apps, |_| Lens::default(), Some(BarHit::Task(5)), (&[(0, 0.5), (1, 1.0)], Some(2)));
        }
    }

    #[test]
    #[ignore = "pictures of the dock as islands"]
    fn picture_islands() {
        let still = |_: &DockParts| Lens::default();
        for (name, theme) in [("dark", dark()), ("light", light())] {
            picture(&format!("islands-{name}"), 1000.0, &theme, |_, _| {}, still, None);
            // Everything there is, the pointer on the second app.
            picture(
                &format!("islands-{name}-all"),
                1500.0,
                &theme,
                |p, s| {
                    s.search = true;
                    s.tasks = made_up_apps(p, 6);
                    s.bin = Some(TaskCell { icon: Some(shot::app_icon(p, 52, '\u{E74D}', Rgba(0x64, 0x74, 0x8B, 0xFF))), ..TaskCell::default() });
                    s.tray = vec![Some(shot::app_icon(p, 32, '\u{E753}', Rgba(0x64, 0x74, 0x8B, 0xFF))), Some(shot::app_icon(p, 32, '\u{E8BD}', Rgba(0x22, 0xC5, 0x5E, 0xFF)))];
                    s.chevron = Some(false);
                    s.mic = Some(Mic { muted: false, in_use: true });
                    s.camera = true;
                    s.lang = Some(LangLabel { lang: "ENG".into(), region: "US".into() });
                    s.desktop = true;
                    s.gauges.push((Gauge::Weather, Face::Sky { sky: crate::widgets::sky::Sky::Partly, day: true, text: "17°".into() }));
                    s.gauges.push((Gauge::Disk, Face::Ring { load: 0.42, glyph: '\u{EDA2}', text: "296.0 GB".into(), more: "free".into(), like: "free".into() }));
                    s.gauges[2].1 = Face::Plans { list: vec![Share { used: 0.38, shown: 0.62, name: "Claude".into() }, Share { used: 0.95, shown: 0.05, name: "Codex".into() }], detail: Detail::Names };
                },
                |parts| Lens { at: parts.tasks[1].x + 21.0, strength: 1.0, on: true },
                Some(BarHit::Task(1)),
            );
        }
        // What comes with nothing changed in Settings, on a laptop with two
        // keyboard layouts, while nothing listens and while something does.
        for (name, mic) in [("rest", Mic { muted: false, in_use: false }), ("listening", Mic { muted: false, in_use: true })] {
            let usual = crate::config::TaskbarCfg::default();
            picture(&format!("islands-usual-{name}"), 1100.0, &dark(), |p, s| {
                s.search = usual.search;
                s.tasks = made_up_apps(p, 5);
                s.chevron = Some(false);
                s.mic = Some(mic).filter(|m| usual.mic && shows_mic(true, *m));
                s.lang = Some(LangLabel { lang: "ENG".into(), region: "US".into() }).filter(|_| usual.language);
                s.battery = Some((82, true));
                s.clock = Some(("20:47".into(), "Tue 29".into()));
            }, still, None);
        }
        // Nine apps on a small screen: gauges go, then apps.
        for room in [760.0, 560.0, 460.0] {
            picture(&format!("islands-narrow-{room}"), room, &dark(), |p, s| s.tasks = made_up_apps(p, 9), still, Some(BarHit::Clock));
        }
        picture("islands-24h", 1000.0, &light(), |_, s| {
            s.clock = Some(("20:47".into(), "Di 29".into()));
            s.battery = Some((8, false));
            s.gauges = made_up_gauges(Detail::Numbers, 0.95);
        }, still, Some(BarHit::Gauge(Gauge::Memory)));
    }

    /// NP_LANG: in another language.
    fn in_its_language() {
        if let Some(l) = std::env::var("NP_LANG").ok().and_then(|c| crate::i18n::Lang::from_code(&c)) {
            crate::i18n::set(l);
        }
    }

    /// What the third wave brought to the row, with the light on Windows' signs.
    #[test]
    #[ignore = "pictures of the dock as islands"]
    fn picture_islands_with_all_the_gauges() {
        in_its_language();
        for (name, theme) in super::super::peek::pictures::themes() {
            picture(&format!("islands-more-{name}"), 1536.0, &theme, |p, s| {
                s.start_logo = StartLogo::Drops;
                s.clock = Some(clock::clock_text_words());
                s.tray = vec![Some(shot::app_icon(p, 32, '\u{E753}', Rgba(0x64, 0x74, 0x8B, 0xFF))), Some(shot::app_icon(p, 32, '\u{E8BD}', Rgba(0x22, 0xC5, 0x5E, 0xFF)))];
                s.tray_more = 2;
                s.mic = Some(Mic { muted: false, in_use: true });
                s.camera = true;
                s.desktop = true;
                let desk = shot::landscape(p, 168, 94, 1);
                s.gauges = vec![
                    (Gauge::Weather, Face::Sky { sky: crate::widgets::sky::Sky::Partly, day: true, text: "17°".into() }),
                    (Gauge::Traffic, Face::Speeds { down: "3.4 MB/s".into(), up: "120 KB/s".into() }),
                    (Gauge::GitHub, Face::Days { count: "12".into(), levels: [0, 1, 0, 2, 3, 0, 4] }),
                    (Gauge::Wallpaper, Face::Picture(Some(desk))),
                    (Gauge::Limits, Face::Quiet { glyph: '\u{E945}', text: crate::i18n::tr("AI limits").into() }),
                ];
            }, |_| Lens::default(), Some(BarHit::Sound));
        }
    }

    /// The row while Home has grown out of the clock, and while Start stands beside the
    /// apps (its sheet is left empty), on a screen like this and on a small one.
    #[test]
    #[ignore = "pictures of the dock as islands"]
    fn picture_islands_beside_a_grown_panel() {
        in_its_language();
        use super::super::layout::{Kind, Who, make_room};
        use crate::home;
        use crate::panels::HomePart;
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        let cache = TextCache::default();
        let width = |s: &str, size: f32, weight: u16| cache.width(&dwrite, s, size, weight);
        let parts_of_home: Vec<HomePart> = HomePart::ALL.into_iter().filter(|p| *p != HomePart::Music).collect();
        for (name, theme) in super::super::peek::pictures::themes() {
            for (what, room, h) in [("home", 1536.0f32, 864.0f32), ("home", 1280.0, 720.0), ("start", 1536.0, 864.0), ("start", 1280.0, 720.0)] {
                let mut tabs = home::panel::sample(false);
                let who = if what == "home" { Who::Island(Kind::Signs, 0) } else { Who::Guest };
                let panel = if what == "home" { (456.0, home::size(&parts_of_home, &tabs, (420.0, h - 120.0)).1 + 36.0) } else { (640.0, (h - 88.0).min(740.0)) };
                shot::take(&format!("grown-{what}-{name}-{room}"), room as u32, h as u32, |p| {
                    let p = &mut shot::as_if(p, &theme);
                    let mut scene = made_up(p, 6, &theme);
                    scene.start_logo = StartLogo::Drops;
                    scene.clock = Some(clock::clock_text_words());
                    let c = Contents { load_together: true, ..contents(&scene, lengths(&scene.gauges, How::Island, 1.0, &width), signs_len(&scene, 1.0, &width)) };
                    let (parts, groups) = layout_islands(40.0, room - 2.0 * MARGIN, c, SLOT, 1.0);
                    let (dx, dy) = (((room - parts.len) / 2.0).round(), h - MARGIN - 40.0);
                    let parts = parts.moved(dx, dy);
                    let groups: Vec<Group> = groups.into_iter().map(|g| Group { rect: RectF { x: g.rect.x + dx, y: g.rect.y + dy, ..g.rect }, ..g }).collect();
                    let made = make_room(&groups, who, panel.0, if what == "home" { 0.0 } else { 1.0 }, room, MARGIN).unwrap();
                    let grown = RectF { x: made.x, y: h - MARGIN - panel.1, w: panel.0, h: panel.1 };
                    let stays = |g: &Group| who == Who::Guest || g.kind != Kind::Signs;
                    let stand: Vec<(Group, f32)> = groups.iter().zip(&made.moves).filter(|(g, _)| stays(g)).filter_map(|(g, m)| Some((*g, (*m)?))).collect();
                    let moved: Vec<Group> = stand.iter().map(|(g, by)| Group { rect: RectF { x: g.rect.x + by, ..g.rect }, ..*g }).collect();
                    behind(p, RectF { x: 0.0, y: 0.0, w: room, h }, &moved, &theme, None);
                    behind_one(p, grown, &theme, super::super::grow::GROWN_RADIUS);
                    let look = Look { theme: &theme, side: Side::Bottom, lens: Lens::default(), hair: 0.5, icons: 1.0, pictures: 1.0, radius: 0.0, width: &width, away: &Springs::default(), dots: true };
                    // Each its part of the one drawing, there where it stands now.
                    for (g, by) in &stand {
                        p.push_clip(RectF { x: g.rect.x + by, ..g.rect });
                        p.look_at(-by, 0.0);
                        paint(p, &parts, &scene, &look);
                        p.look_at(*by, 0.0);
                        p.pop_clip();
                    }
                    println!("GROWN {what} {name} {room}: {grown:?}");
                    if what == "home" {
                        home::panel::dress(p, &mut tabs);
                        home::draw(p, grown.inset(18.0), &mut tabs, &parts_of_home, &mut Vec::new());
                    }
                });
            }
        }
    }

    fn behind_one(p: &mut Painter, r: RectF, theme: &Theme, radius: f32) {
        let is_dark = crate::render::glass::is_dark(theme);
        let (top, bottom) = super::super::peek::pictures::tint(theme);
        p.wash(r, radius, top, bottom, (0.0, r.y), (0.0, r.y + r.h));
        p.round_rect_stroke(r, radius, 1.0, crate::render::glass::rim(is_dark));
    }

    /// One long dock and one down a side, with the gauges.
    #[test]
    #[ignore = "pictures of the gauges on the other shapes"]
    fn picture_gauges_on_one_dock() {
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        let cache = TextCache::default();
        let width = |s: &str, size: f32, weight: u16| cache.width(&dwrite, s, size, weight);
        for (side, theme) in [(Side::Bottom, dark()), (Side::Bottom, light()), (Side::Left, dark()), (Side::Right, light())] {
            let (vertical, how) = (side.is_vertical(), if side.is_vertical() { How::Side } else { How::Long });
            let name = format!("dock-{}-{}", if vertical { "side" } else { "long" }, if crate::render::glass::is_dark(&theme) { "dark" } else { "light" });
            const THICK: f32 = 58.0;
            // Its length first.
            let fill = |s: &mut BarScene| {
                s.clock = Some(if vertical { ("12:01".into(), "29/12".into()) } else { ("12:01 AM".into(), "12/29/2026".into()) });
            };
            let lay = |s: &BarScene| layout_dock(THICK, 1400.0, vertical, contents(s, lengths(&s.gauges, how, 1.0, &width), (0.0, 0.0, 0.0)), BUTTON_W);
            let mut len = 0.0;
            shot::drawn(&shot::device(), (8, 8), 1.0, (0, 0), Rgba(0, 0, 0, 0), |p| {
                let mut s = made_up(p, 4, &theme);
                fill(&mut s);
                len = lay(&s).len;
            });
            let (w, h) = if vertical { (THICK, len) } else { (len, THICK) };
            shot::take(&name, w.ceil() as u32, h.ceil() as u32, |p| {
                let mut s = made_up(p, 4, &theme);
                fill(&mut s);
                let all = RectF { x: 0.0, y: 0.0, w, h };
                behind(p, all, &[Group { kind: super::super::layout::Kind::Apps, nth: 0, rect: all }], &theme, Some(14.0));
                let look = Look { theme: &theme, side, lens: Lens::default(), hair: 0.5, icons: 1.0, pictures: 1.0, radius: 14.0, width: &width, away: &Springs::default(), dots: true };
                super::super::bar::paint(p, &lay(&s), all, &s, &look);
            });
        }
    }
}
