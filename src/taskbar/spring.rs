//! The app icons give way when pressed, hop while their app starts and dip when
//! its window goes down (`[taskbar] bounce`). On islands they also glide to their
//! new place when others come or go, new ones pop up, one that is dragged hangs on
//! the pointer, and Start's mark turns while Start is open. An icon that moves has
//! a picture of its own over the dock (`render/hopper.rs`).
//!
//! On islands every icon has one all the time, twice as large as it is shown, and
//! grows under the pointer without anything being drawn again. On one long dock
//! the dock is drawn once without the icon that moves and once more when it stands
//! still again, and never in between.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::time::{Duration, Instant};

use windows::Foundation::Numerics::Vector2;
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::UI::WindowsAndMessaging::SetTimer;
use windows::core::Result;

use super::Host;
use super::bar::{Bar, BarHit, BarScene, TaskCell, edge_of, fine_picture, picture};
use super::geometry::Side;
use super::hide::Place;
use crate::config::{Rgba, StartLogo, Theme};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::hopper::{LEAP, Poke, STEP};
use crate::render::spring;
use crate::ui::painter::{Painter, TextCache, draw_on};

/// The next thing an icon does, on its own dock's window.
pub(super) const TIMER_SPRING: usize = 23;
/// How often an icon hops for an app that never opens; one that is open already
/// may only come to the front.
const TRIES: u8 = 8;
const TRIES_OPEN: u8 = 2;
/// Between two hops.
const BREATH: Duration = Duration::from_millis(40);
/// A badge stands out of its icon this far, and an icon's edge is soft (DIP).
pub(super) const BADGE_ROOM: f32 = 6.0;
const EDGE_ROOM: f32 = 1.0;
/// Start's mark and the bin among the keys of apps, none of which begins so.
pub(super) const MARK: &str = "\u{1}start";
pub(super) const BIN: &str = "\u{1}bin";
pub(super) const SEARCH: &str = "\u{1}search";
/// Pictures that can grow have so many times the pixels.
const FINE: f32 = 2.0;

/// What keeps an icon off the dock's drawing.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Hold {
    /// Only its movement.
    Free,
    /// The button is down on it.
    Pressed,
    /// It hangs on the pointer.
    Carried,
    /// Start is open, and the mark lies on its side for it.
    Open,
}

/// What an icon's picture was made from: anything else is another picture.
#[derive(Clone, PartialEq)]
struct Made {
    /// The bitmap it shows, kept so that no other one can be taken for it.
    of: Option<ID2D1Bitmap1>,
    badge: Option<String>,
    /// Those of Start's mark and the magnifier, or of a plain icon.
    logo: Option<StartLogo>,
    colours: [Rgba; 2],
    size: (f32, f32),
    fine: f32,
}

/// An icon that has a picture of its own.
struct Moving {
    key: String,
    surface: CompositionDrawingSurface,
    made: Made,
    /// Where it was put (px in the window).
    at: RectF,
    /// When it stands still again, if nothing else holds it.
    until: Instant,
    hold: Hold,
    /// It hops, and needs the window above the glass for that.
    flies: bool,
    /// Its app is gone, and it fades where it was.
    leaves: bool,
    /// It is here for good: the dock never draws it itself (islands).
    stays: bool,
}

impl Moving {
    /// When there is something to do about it. One that stays only has to leave the
    /// room in the air again.
    fn ends(&self) -> Option<Instant> {
        (self.hold == Hold::Free && (!self.stays || self.flies || self.leaves)).then_some(self.until)
    }

    /// It moves for `time` from now; what it did before goes on as well.
    fn goes_on(&mut self, time: Duration) {
        self.until = self.until.max(Instant::now() + time);
    }
}

/// An app that was started from its icon.
struct Starting {
    key: String,
    /// How many windows it had, and how often its icon still hops.
    had: usize,
    left: u8,
    next: Instant,
}

/// Where an app's icon stands before or after the dock is laid out again.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Stood {
    key: String,
    /// The middle of its button (px from the island's corner).
    middle: f32,
    /// The icon in the window (DIP), and how much it has grown.
    icon: RectF,
    zoom: f32,
}

/// What a new layout means for an icon.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    /// Its place is elsewhere: it is still this far (px) from the new one.
    Glides(f32),
    Comes,
    Goes,
}

/// Who has to move from the places `before` to those `now`.
fn ways(before: &[Stood], now: &[Stood]) -> Vec<(String, Way)> {
    let find = |list: &[Stood], key: &str| list.iter().find(|s| s.key == key).map(|s| s.middle);
    let gone = before.iter().filter(|b| find(now, &b.key).is_none()).map(|b| (b.key.clone(), Way::Goes));
    let here = now.iter().filter_map(|n| match find(before, &n.key) {
        None => Some((n.key.clone(), Way::Comes)),
        // Less than a pixel is only how the island was rounded.
        Some(was) => ((was - n.middle).abs() >= 1.0).then(|| (n.key.clone(), Way::Glides(was - n.middle))),
    });
    gone.chain(here).collect()
}

/// The icons of one dock that move.
#[derive(Default)]
pub struct Springs {
    moving: Vec<Moving>,
    starting: Vec<Starting>,
    /// The icon that is dragged, and where the pointer is (px in the window).
    held: Option<(String, f32)>,
    /// Start is open.
    turned: bool,
}

impl Springs {
    pub(super) fn has(&self, key: &str) -> bool {
        self.moving.iter().any(|m| m.key == key)
    }

    fn get(&mut self, key: &str) -> Option<&mut Moving> {
        self.moving.iter_mut().find(|m| m.key == key)
    }

    /// When something is to be done next.
    fn next(&self) -> Option<Instant> {
        self.moving.iter().filter_map(Moving::ends).chain(self.starting.iter().map(|s| s.next)).min()
    }

    /// The hops due at `now`, given how many windows an app has: each app's icon
    /// hops until there is one more, or it has hopped often enough.
    fn due(&mut self, now: Instant, windows: impl Fn(&str) -> usize) -> Vec<String> {
        let mut hops = Vec::new();
        self.starting.retain_mut(|s| {
            if s.next > now {
                return true;
            }
            let on = s.left > 0 && windows(&s.key) <= s.had;
            if on {
                s.left -= 1;
                hops.push(s.key.clone());
            }
            on
        });
        hops
    }

    fn start(&mut self, key: &str, had: usize, now: Instant) {
        self.starting.retain(|s| s.key != key);
        self.starting.push(Starting { key: key.into(), had, left: if had > 0 { TRIES_OPEN } else { TRIES }, next: now });
    }
}

/// `r` (px) in whole pixels, none of it lost.
fn around(r: RectF) -> RectF {
    let (x, y) = (r.x.floor(), r.y.floor());
    RectF { x, y, w: (r.x + r.w).ceil() - x, h: (r.y + r.h).ceil() - y }
}

/// How high (px) an icon at `at` may hop in a window `height` high.
fn no_higher(want: f32, at: RectF, height: f32, side: Side) -> f32 {
    let room = match side {
        Side::Top => height - at.y - at.h,
        Side::Bottom => at.y,
        Side::Left | Side::Right => want,
    };
    want.min(room).max(0.0)
}

/// The key of an icon whose app is gone: another of the same may come meanwhile.
fn gone(key: &str) -> String {
    format!("\u{1}gone {key}")
}

impl Bar {
    /// App `key`'s button (or the bin's), where its icon is (window DIPs) and how
    /// much that has grown.
    fn app_at(&self, key: &str) -> Option<(&TaskCell, RectF, RectF, f32)> {
        let scene = self.scene.as_ref()?;
        let bin = self.parts.bin.iter().zip(&scene.bin);
        let (cell, t) = self.parts.tasks.iter().zip(&scene.tasks).chain(bin).find(|(_, t)| t.key == key)?;
        let (icon, zoom) = self.icon_in(*cell);
        Some((t, *cell, icon, zoom))
    }

    /// The picture of an app's icon at `icon`: where it belongs (px in the
    /// window), with what stands out of it.
    fn picture_of(&self, t: &TaskCell, icon: RectF, zoom: f32) -> RectF {
        let s = self.monitor.scale;
        let size = match (&t.icon, &t.large) {
            (Some(b), _) => Some(unsafe { b.GetPixelSize() }).map(|px| (px.width, px.height)),
            (None, Some(_)) => Some((t.px as u32, t.px as u32)),
            (None, None) => None,
        };
        let drawn = match size {
            Some((w, h)) if zoom < super::bar::ZOOM_MIN => icon.centred_pixels(w, h, s),
            _ => icon,
        };
        let r = drawn.inset(-if t.badge.is_some() { BADGE_ROOM } else { EDGE_ROOM });
        around(RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s })
    }

    /// Where the picture of `key` belongs now, if it shows.
    fn picture_at(&self, key: &str) -> Option<RectF> {
        if key == MARK || key == SEARCH {
            let s = self.monitor.scale;
            let r = self.sign(key).filter(|_| self.is_islands())?.inset(-EDGE_ROOM);
            return Some(around(RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s }));
        }
        let (t, _, icon, zoom) = self.app_at(key)?;
        Some(self.picture_of(t, icon, zoom))
    }

    /// Start's mark or the magnifier (window DIPs), if it shows.
    fn sign(&self, key: &str) -> Option<RectF> {
        let cell = if key == MARK { Some(self.parts.start).filter(|r| r.w > 0.0) } else { self.parts.search }?;
        Some(super::islands::mark_rect(cell, self.side, self.icons(), 1.0))
    }

    /// What the picture of `key` is made from now.
    fn made_from(&self, key: &str, at: RectF, theme: &Theme) -> Option<Made> {
        let scene = self.scene.as_ref()?;
        let made = Made { of: None, badge: None, logo: None, colours: [scene.accent, theme.text], size: (at.w, at.h), fine: if self.is_islands() { FINE } else { 1.0 } };
        if key == MARK || key == SEARCH {
            return Some(Made { logo: (key == MARK).then_some(scene.start_logo), ..made });
        }
        let (t, ..) = self.app_at(key)?;
        Some(Made { of: t.large.clone().or_else(|| t.icon.clone()), badge: t.badge.clone(), ..made })
    }

    fn paint_one(&self, p: &mut Painter, key: &str, theme: &Theme) {
        let Some(scene) = &self.scene else { return };
        if let Some(r) = self.sign(key).filter(|_| key == MARK || key == SEARCH) {
            if key == MARK {
                super::islands::mark(p, r, scene.start_logo, scene.accent);
            } else {
                super::islands::magnifier(p, r, theme.text);
            }
        } else if let Some((t, _, icon, zoom)) = self.app_at(key) {
            if self.is_islands() {
                fine_picture(p, t, icon, FINE * self.monitor.scale, theme.dim());
            } else {
                picture(p, t, icon, zoom, theme.dim());
            }
        }
    }

    /// Draws the picture of `key` at `at` (px in the window) on `surface`.
    fn draw_one(&self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str, at: RectF, (surface, fine): (&CompositionDrawingSurface, f32)) -> Result<()> {
        let s = self.monitor.scale;
        draw_on(surface, &dev.dwrite, text, theme, s * fine, |p| {
            p.look_at(at.x / s, at.y / s);
            self.paint_one(p, key, theme);
        })
    }

    /// Gives `key` a picture of its own, as it is drawn now.
    fn take_off(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str) -> Result<bool> {
        let Some(at) = self.picture_at(key) else { return Ok(false) };
        let Some(made) = self.made_from(key, at, theme) else { return Ok(false) };
        let surface = dev.create_surface(at.w * made.fine, at.h * made.fine)?;
        self.draw_one(dev, text, theme, key, at, (&surface, made.fine))?;
        self.show_one(key, &surface, at)?;
        self.magnify_one(key, at)?;
        let stays = self.is_islands();
        self.springs.moving.push(Moving { key: key.into(), surface, made, at, until: Instant::now(), hold: Hold::Free, flies: false, leaves: false, stays });
        Ok(true)
    }

    fn show_one(&mut self, key: &str, surface: &CompositionDrawingSurface, at: RectF) -> Result<()> {
        // The mark turns round its middle, and stands on nothing.
        let (corner, ground) = (self.apps_corner(), (key != MARK).then(|| edge_of(self.side)));
        let (hopper, from) = self.visual.hopper(corner)?;
        hopper.show(key, surface, RectF { x: at.x - from.0, y: at.y - from.1, ..at }, ground)
    }

    /// It grows under the pointer from the line all icons stand on.
    fn magnify_one(&mut self, key: &str, at: RectF) -> Result<()> {
        let (corner, s) = (self.apps_corner(), self.monitor.scale);
        let base = super::islands::base_line(self.parts.start, self.side, self.icons()) * s - at.y;
        let Some(lens) = &self.magnifier else { return Ok(()) };
        match &mut self.visual {
            super::bar::Visual::Many(_) => self.visual.hopper(corner)?.0.magnify(key, lens, base, s),
            super::bar::Visual::One(_) => Ok(()),
        }
    }

    /// On islands every icon that shows has its own picture, as it looks now.
    pub(super) fn house_icons(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme) {
        if !self.is_islands() {
            return;
        }
        let Some(scene) = &self.scene else { return };
        let mut keys: Vec<String> = [MARK, SEARCH].map(String::from).into();
        keys.extend(scene.tasks.iter().take(self.parts.tasks.len()).chain(&scene.bin).map(|t| t.key.clone()));
        for key in keys {
            if let Err(e) = self.house_one(dev, text, theme, &key) {
                log::debug(&format!("taskbar: an icon isn't drawn: {e}"));
            }
        }
    }

    fn house_one(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str) -> Result<()> {
        if !self.springs.has(key) {
            return self.take_off(dev, text, theme, key).map(|_| ());
        }
        let Some(at) = self.picture_at(key) else { return Ok(()) };
        let Some(made) = self.made_from(key, at, theme) else { return Ok(()) };
        let Some(m) = self.springs.get(key).filter(|m| m.made != made) else { return Ok(()) };
        let same = m.made.size == made.size && m.made.fine == made.fine;
        let surface = if same { m.surface.clone() } else { dev.create_surface(at.w * made.fine, at.h * made.fine)? };
        self.draw_one(dev, text, theme, key, at, (&surface, made.fine))?;
        self.show_one(key, &surface, at)?;
        self.magnify_one(key, at)?;
        if let Some(m) = self.springs.get(key) {
            (m.surface, m.made, m.at) = (surface, made, at);
        }
        Ok(())
    }

    /// The icon of app `key` feels `what`; a hop's height is in DIP.
    pub(super) fn poke(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str, what: Poke, stays: Duration) {
        if let Err(e) = self.try_poke(dev, text, theme, key, what, stays) {
            log::debug(&format!("taskbar: an icon doesn't move: {e}"));
        }
        self.arm_springs();
    }

    fn try_poke(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str, what: Poke, stays: Duration) -> Result<()> {
        let fresh = !self.springs.has(key);
        // Nothing to let go of.
        if fresh && (what == Poke::Up || !self.take_off(dev, text, theme, key)?) {
            return Ok(());
        }
        let (corner, s, side) = (self.apps_corner(), self.monitor.scale, self.side);
        let height = self.rect.height() as f32;
        // One that has grown under the pointer hops that much higher, as in Smooth.
        let grown = self.app_at(key).map_or(1.0, |(_, cell, ..)| self.magnified(cell));
        let Some(at) = self.springs.get(key).map(|m| m.at) else { return Ok(()) };
        let high = if let Poke::Hop(up) = what { no_higher(up * grown * s, at, height, side) } else { 0.0 };
        let time = self.visual.hopper(corner)?.0.poke(key, what, high)?;
        if let Some(m) = self.springs.get(key) {
            m.flies |= matches!(what, Poke::Hop(_));
            m.goes_on(time + stays);
            m.hold = match (m.hold, what) {
                (Hold::Free | Hold::Pressed, Poke::Down) => Hold::Pressed,
                (Hold::Pressed, _) => Hold::Free,
                (other, _) => other,
            };
        }
        self.clip_again();
        // The dock is drawn without it.
        if fresh && !self.is_islands() {
            self.repaint(dev, text, theme);
        }
        Ok(())
    }

    /// The button came up, or the pointer left with it down.
    pub(super) fn let_go(&mut self) {
        let pressed: Vec<String> = self.springs.moving.iter().filter(|m| m.hold == Hold::Pressed).map(|m| m.key.clone()).collect();
        if pressed.is_empty() {
            return;
        }
        let corner = self.apps_corner();
        for key in pressed {
            let time = self.visual.hopper(corner).and_then(|(h, _)| h.poke(&key, Poke::Up, 0.0)).unwrap_or_default();
            if let Some(m) = self.springs.get(&key) {
                m.hold = Hold::Free;
                m.goes_on(time);
            }
        }
        self.arm_springs();
    }

    /// Where the apps stand, for what glides once they stand elsewhere. `None`
    /// when nothing would: on one long dock, before the first drawing, on another
    /// screen, out of sight, and when nothing is to move.
    pub(super) fn standing(&self) -> Option<Vec<Stood>> {
        if !self.is_islands() || self.dock().is_none() || self.jumps() || self.hiding.place() != Place::Out || spring::still() {
            return None;
        }
        let (scene, corner, s) = (self.scene.as_ref()?, self.apps_corner(), self.monitor.scale);
        let bin = self.parts.bin.iter().zip(&scene.bin);
        let of = |(cell, t): (&RectF, &TaskCell)| {
            let (icon, zoom) = self.icon_in(*cell);
            Stood { key: t.key.clone(), middle: (cell.x + cell.w / 2.0) * s - corner.0, icon, zoom }
        };
        Some(self.parts.tasks.iter().zip(&scene.tasks).chain(bin).map(of).collect())
    }

    /// After a new layout: icons glide from where they stood `before`, new ones
    /// pop up, and those that are gone (they are in the scene `old`, on the island
    /// whose corner was at `corner`) fade where they were.
    pub(super) fn shuffle(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, before: &[Stood], corner: (f32, f32), old: &BarScene) {
        let Some(now) = self.standing() else { return };
        for (key, way) in ways(before, &now) {
            let done = match way {
                Way::Glides(by) => self.glide(dev, text, theme, &key, by),
                Way::Comes => self.pop(dev, text, theme, &key),
                Way::Goes => match before.iter().find(|b| b.key == key).zip(old.tasks.iter().chain(&old.bin).find(|t| t.key == key)) {
                    Some((stood, t)) => self.fade_off(dev, text, theme, stood, corner, t),
                    None => Ok(()),
                },
            };
            if let Err(e) = done {
                log::debug(&format!("taskbar: an icon is just there: {e}"));
            }
        }
        self.arm_springs();
    }

    fn glide(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str, by: f32) -> Result<()> {
        // The one that is dragged stays under the pointer (`hang_on`).
        if self.springs.held.as_ref().is_some_and(|(k, _)| k == key) || !self.springs.has(key) && !self.take_off(dev, text, theme, key)? {
            return Ok(());
        }
        let corner = self.apps_corner();
        let time = self.visual.hopper(corner)?.0.slide(key, Vector2 { x: by, y: 0.0 })?;
        if let Some(m) = self.springs.get(key) {
            m.goes_on(time);
        }
        Ok(())
    }

    fn pop(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str) -> Result<()> {
        if self.springs.has(key) || !self.take_off(dev, text, theme, key)? {
            return Ok(());
        }
        let corner = self.apps_corner();
        let time = self.visual.hopper(corner)?.0.pop(key)?;
        if let Some(m) = self.springs.get(key) {
            m.goes_on(time);
        }
        Ok(())
    }

    /// The app `t` is gone. Its picture is made anew, whatever its icon was doing.
    fn fade_off(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, stood: &Stood, was: (f32, f32), t: &TaskCell) -> Result<()> {
        let (at, s, name) = (self.picture_of(t, stood.icon, stood.zoom), self.monitor.scale, gone(&t.key));
        let fine = if self.is_islands() { FINE } else { 1.0 };
        let surface = dev.create_surface(at.w * fine, at.h * fine)?;
        draw_on(&surface, &dev.dwrite, text, theme, s * fine, |p| {
            p.look_at(at.x / s, at.y / s);
            if fine > 1.0 { fine_picture(p, t, stood.icon, fine * s, theme.dim()) } else { picture(p, t, stood.icon, stood.zoom, theme.dim()) }
        })?;
        let (corner, edge) = (self.apps_corner(), edge_of(self.side));
        let hopper = self.visual.hopper(corner)?.0;
        for old in [t.key.as_str(), name.as_str()] {
            hopper.clear(old)?;
        }
        // Counted from the island, which moves too: it goes along with the rest.
        hopper.show(&name, &surface, RectF { x: at.x - was.0, y: at.y - was.1, ..at }, Some(edge))?;
        let time = hopper.leave(&name)?;
        self.springs.moving.retain(|m| m.key != t.key && m.key != name);
        let made = Made { of: None, badge: None, logo: None, colours: [theme.accent; 2], size: (at.w, at.h), fine };
        self.springs.moving.push(Moving { key: name, surface, made, at, until: Instant::now() + time, hold: Hold::Free, flies: false, leaves: true, stays: false });
        Ok(())
    }

    /// The icon of app `key` is dragged: from now on it hangs on the pointer, at
    /// `x` (px in the window).
    pub(super) fn carry(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, key: &str, x: i32) {
        if !self.is_islands() || spring::still() {
            return;
        }
        let fresh = !self.springs.has(key);
        match if fresh { self.take_off(dev, text, theme, key) } else { Ok(true) } {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => return log::debug(&format!("taskbar: an icon can't be held: {e}")),
        }
        if let Some(m) = self.springs.get(key) {
            m.hold = Hold::Carried;
        }
        // Where it is drawn, not where a panel has pushed it.
        self.springs.held = Some((key.into(), x as f32 - self.apps_aside() * self.monitor.scale));
        self.hang_on();
        if fresh && !self.is_islands() {
            self.repaint(dev, text, theme);
        }
    }

    /// Puts the dragged icon under the pointer, but not off its island.
    fn hang_on(&mut self) {
        let Some((key, x)) = self.springs.held.clone() else { return };
        let s = self.monitor.scale;
        let Some(cell) = self.app_at(&key).map(|a| a.1).filter(|_| self.springs.has(&key)) else {
            self.springs.held = None;
            return;
        };
        let Some(apps) = self.apps_island() else { return };
        let half = cell.w * s / 2.0;
        let middle = cell.x * s + half;
        let (from, to) = (apps.x * s + half, (apps.x + apps.w) * s - half);
        let by = Vector2 { x: x.max(from).min(to.max(from)) - middle, y: 0.0 };
        let corner = self.apps_corner();
        if let Err(e) = self.visual.hopper(corner).and_then(|(h, _)| h.hang(&key, by)) {
            log::debug(&format!("taskbar: an icon can't be held: {e}"));
        }
    }

    /// The dragged icon is let go of, and glides to its place.
    pub(super) fn put_down(&mut self) {
        let Some((key, _)) = self.springs.held.take() else { return };
        let corner = self.apps_corner();
        let time = self.visual.hopper(corner).and_then(|(h, _)| h.slide(&key, Vector2 { x: 0.0, y: 0.0 })).unwrap_or_default();
        if let Some(m) = self.springs.get(&key) {
            m.hold = Hold::Free;
            m.goes_on(time);
        }
        self.arm_springs();
    }

    /// Start's mark lies on its side while Start is open.
    pub(super) fn turn_mark(&mut self, dev: &RenderDevice, text: &TextCache, theme: &Theme, open: bool) {
        if std::mem::replace(&mut self.springs.turned, open) == open || spring::still() || self.hiding.place() != Place::Out {
            return;
        }
        let fresh = !self.springs.has(MARK);
        let done = (|| {
            if fresh && !(open && self.take_off(dev, text, theme, MARK)?) {
                return Ok(());
            }
            let corner = self.apps_corner();
            let time = self.visual.hopper(corner)?.0.turn(MARK, if open { 90.0 } else { 0.0 })?;
            if let Some(m) = self.springs.get(MARK) {
                m.hold = if open { Hold::Open } else { Hold::Free };
                m.goes_on(time);
            }
            if fresh && !self.is_islands() {
                self.repaint(dev, text, theme);
            }
            Ok(())
        })();
        if let Err(e) = done {
            let e: windows::core::Error = e;
            log::debug(&format!("taskbar: Start's mark doesn't turn: {e}"));
        }
        self.arm_springs();
    }

    /// Where icons off the ground need the window above the glass (px on the
    /// screen): only their own columns, or the dock would take the pointer from
    /// what is behind it.
    pub(super) fn air(&self) -> Option<RectI> {
        let all = self.springs.moving.iter().filter(|m| m.flies).map(|m| m.at);
        let (from, to) = all.fold((f32::MAX, f32::MIN), |(a, b), r| (a.min(r.x), b.max(r.x + r.w)));
        (self.is_islands() && from < to).then(|| {
            // They get a little wider as they land.
            let more = (to - from).min(self.monitor.scale * 40.0) * 0.06;
            let aside = self.apps_aside() * self.monitor.scale;
            let (from, to) = (from + aside, to + aside);
            RectI { left: self.rect.left + (from - more).floor() as i32, right: self.rect.left + (to + more).ceil() as i32, ..self.rect }
        })
    }

    /// Icons that move go where theirs would be drawn now: the dock was laid out
    /// again, or the pointer makes them grow. One whose app is gone goes too.
    pub(super) fn follow_icons(&mut self) {
        if self.springs.moving.is_empty() {
            return;
        }
        let (corner, edge) = (self.apps_corner(), edge_of(self.side));
        let places: Vec<Option<RectF>> = self.springs.moving.iter().map(|m| self.picture_at(&m.key)).collect();
        let mut places = places.into_iter();
        let mut moving = std::mem::take(&mut self.springs.moving);
        if let Ok((hopper, from)) = self.visual.hopper(corner) {
            moving.retain_mut(|m| match places.next().flatten() {
                _ if m.leaves => true,
                Some(at) => {
                    if at != m.at {
                        m.at = at;
                        let ground = (m.key != MARK).then_some(edge);
                        let _ = hopper.show(&m.key, &m.surface, RectF { x: at.x - from.0, y: at.y - from.1, ..at }, ground);
                    }
                    true
                }
                None => {
                    let _ = hopper.clear(&m.key);
                    false
                }
            });
        }
        self.springs.moving = moving;
        self.hang_on();
    }

    /// The dock draws its icons itself again: those that stand still by `now`,
    /// or all of them. Whether there were any.
    pub(super) fn land(&mut self, now: Option<Instant>) -> bool {
        let done = |m: &Moving| now.is_none_or(|now| m.ends().is_some_and(|t| t <= now));
        // Those that are here for good only stand on the ground again.
        for m in self.springs.moving.iter_mut().filter(|m| m.stays && done(m)) {
            m.flies = false;
        }
        let keys: Vec<String> = self.springs.moving.iter().filter(|m| !m.stays && done(m)).map(|m| m.key.clone()).collect();
        if now.is_none() {
            self.springs.starting.clear();
            self.springs.held = None;
        }
        self.clip_again();
        if keys.is_empty() {
            return false;
        }
        let corner = self.apps_corner();
        if let Ok((hopper, _)) = self.visual.hopper(corner) {
            for k in &keys {
                let _ = hopper.clear(k);
            }
        }
        self.springs.moving.retain(|m| !keys.contains(&m.key));
        self.clip_again();
        true
    }

    fn arm_springs(&self) {
        if let Some(t) = self.springs.next() {
            let wait = t.saturating_duration_since(Instant::now()).as_millis().clamp(1, 60_000) as u32;
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_SPRING, wait, None);
            }
        }
    }
}

impl Host {
    /// Lets the icon of app `key` feel something, on every dock that is out.
    fn poke(&mut self, key: &str, what: Poke) {
        if !self.cfg.bounce || spring::still() {
            return;
        }
        for b in self.bars.iter_mut().filter(|b| b.hiding.place() == Place::Out) {
            b.poke(&self.dev, &self.text, &self.theme, key, what, Duration::ZERO);
        }
    }

    /// The same for the app of window `w`: a small hop as it comes forward, a dip
    /// as it goes down to its button, a high hop when it calls.
    pub(super) fn poke_window(&mut self, w: isize, what: Poke) {
        if let Some(key) = self.tasks.group_of(w).map(|g| self.tasks.groups()[g].key.clone()) {
            self.poke(&key, what);
        }
    }

    pub(super) fn comes_forward(&mut self, w: isize) {
        self.poke_window(w, Poke::Hop(STEP));
    }

    pub(super) fn calls(&mut self, w: isize) {
        self.poke_window(w, Poke::Hop(LEAP));
    }

    /// The button is down on a part of dock `i`.
    pub(super) fn press_icon(&mut self, i: usize, part: Option<BarHit>) {
        let Some(BarHit::Task(g)) = part else { return };
        let Some(key) = self.bar_groups(i).get(g).map(|g| g.key.clone()) else { return };
        if self.cfg.bounce && !spring::still() {
            self.bars[i].poke(&self.dev, &self.text, &self.theme, &key, Poke::Down, Duration::ZERO);
        }
    }

    fn windows_of(&self, key: &str) -> usize {
        self.tasks.groups().iter().find(|g| g.key == key).map_or(0, |g| g.windows.len())
    }

    /// App `key` was started: its icon hops until it has a new window, or it
    /// takes too long.
    pub(super) fn starts(&mut self, key: &str) {
        // Those who like it calm see it give way, no more.
        if spring::motion().hop().is_zero() {
            return self.poke(key, Poke::Up);
        }
        if !self.cfg.bounce {
            return;
        }
        let had = self.windows_of(key);
        for i in 0..self.bars.len() {
            if self.bars[i].hiding.place() == Place::Out {
                self.bars[i].springs.start(key, had, Instant::now());
                self.on_spring_timer(i);
            }
        }
    }

    /// Start opened or closed, Windows' own or ours: its mark shows it.
    pub(super) fn show_start_open(&mut self, open: bool) {
        for b in &mut self.bars {
            b.turn_mark(&self.dev, &self.text, &self.theme, open);
        }
    }

    pub(super) fn on_spring_timer(&mut self, i: usize) {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(Some(self.bars[i].hwnd), TIMER_SPRING);
        }
        let now = Instant::now();
        let mut springs = std::mem::take(&mut self.bars[i].springs);
        let hops = springs.due(now, |key| self.windows_of(key));
        self.bars[i].springs = springs;
        for key in hops {
            // It stays in the air's picture until the next hop.
            self.bars[i].poke(&self.dev, &self.text, &self.theme, &key, Poke::Hop(LEAP), BREATH);
            let b = &mut self.bars[i];
            let next = b.springs.get(&key).map(|m| m.until);
            match next {
                Some(t) => b.springs.starting.iter_mut().filter(|s| s.key == key).for_each(|s| s.next = t),
                // Its icon doesn't show here.
                None => b.springs.starting.retain(|s| s.key != key),
            }
        }
        if self.bars[i].land(Some(now)) && !self.bars[i].is_islands() {
            self.bars[i].repaint(&self.dev, &self.text, &self.theme);
        }
        self.bars[i].arm_springs();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{geometry, islands};

    #[test]
    fn an_icon_hops_until_its_app_has_a_new_window_or_eight_times() {
        let t0 = Instant::now();
        let mut s = Springs::default();
        s.start("a", 0, t0);
        assert_eq!(s.next(), Some(t0));
        assert_eq!(s.due(t0, |_| 0), ["a"]);
        s.starting[0].next = t0 + Duration::from_millis(560);
        assert!(s.due(t0, |_| 0).is_empty(), "not before the last hop is over");
        assert!(s.due(t0 + Duration::from_secs(1), |_| 1).is_empty(), "there it is");
        assert!(s.starting.is_empty() && s.next().is_none());
        s.start("a", 0, t0);
        assert_eq!((0..20).map(|_| s.due(t0, |_| 0).len()).sum::<usize>(), usize::from(TRIES));
        assert!(s.starting.is_empty());
    }

    #[test]
    fn an_app_that_is_open_already_hops_twice_and_a_second_click_starts_over() {
        let t0 = Instant::now();
        let mut s = Springs::default();
        s.start("a", 3, t0);
        s.due(t0, |_| 3);
        s.start("a", 3, t0);
        assert_eq!(s.starting.len(), 1);
        assert_eq!((0..20).map(|_| s.due(t0, |_| 3).len()).sum::<usize>(), usize::from(TRIES_OPEN));
    }

    fn stood(row: &[&str], from: f32) -> Vec<Stood> {
        let at = |i: usize| RectF { x: from + 8.0 + 42.0 * i as f32, y: 0.0, w: 26.0, h: 26.0 };
        row.iter().enumerate().map(|(i, k)| Stood { key: k.to_string(), middle: from + 21.0 + 42.0 * i as f32, icon: at(i), zoom: 1.0 }).collect()
    }

    #[test]
    fn as_an_app_closes_the_ones_after_it_glide_and_it_goes() {
        let row = ["a", "b", "c", "d", "e"];
        let got = ways(&stood(&row, 0.0), &stood(&["a", "b", "d", "e"], 0.0));
        assert_eq!(got, [("c".into(), Way::Goes), ("d".into(), Way::Glides(42.0)), ("e".into(), Way::Glides(42.0))]);
        // Another one is opened: only it is new.
        assert_eq!(ways(&stood(&row, 0.0), &stood(&["a", "b", "c", "d", "e", "f"], 0.0)), [("f".into(), Way::Comes)]);
        // Dragged from the first place to the third: its neighbours make way.
        let got = ways(&stood(&["a", "b", "c", "d"], 0.0), &stood(&["b", "c", "a", "d"], 0.0));
        assert_eq!(got, [("b".into(), Way::Glides(42.0)), ("c".into(), Way::Glides(42.0)), ("a".into(), Way::Glides(-84.0))]);
        // The same row, rounded another way.
        assert!(ways(&stood(&row, 0.0), &stood(&row, 0.4)).is_empty());
    }

    #[test]
    fn a_hop_on_islands_has_all_the_room_it_needs() {
        use crate::render::lens::GROWTH;
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for size in [32.0, 48.0, 72.0] {
                for k in [1.0, 1.5] {
                    let thick = islands::thickness(size, k);
                    let head = islands::full_head(thick, k);
                    let window = geometry::islands_rect(RectI { left: 0, top: 0, right: 1920, bottom: 1080 }, scale, thick, 8.0, head, Side::Bottom);
                    for zoom in [1.0, 1.0 + GROWTH] {
                        let cell = RectF { x: 100.0, y: head, w: islands::SLOT * k, h: thick };
                        // One that has grown still hops from where it stood: the picture is squashed inside.
                        let icon = islands::icon_rect(cell, Side::Bottom, k, zoom);
                        for room in [BADGE_ROOM, EDGE_ROOM] {
                            let r = icon.inset(-room);
                            let at = around(RectF { x: r.x * scale, y: r.y * scale, w: r.w * scale, h: r.h * scale });
                            let high = no_higher(LEAP * zoom * scale, at, window.height() as f32, Side::Bottom);
                            assert!(high >= LEAP * scale, "size {size}, icons {k}, zoom {zoom}, scale {scale}, room {room}: {high}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_hop_never_leaves_the_window() {
        let icon = RectF { x: 100.0, y: 16.0, w: 32.0, h: 32.0 };
        assert_eq!(no_higher(15.0, icon, 72.0, Side::Bottom), 15.0);
        assert_eq!(no_higher(30.0, icon, 72.0, Side::Bottom), 16.0);
        assert_eq!(no_higher(30.0, icon, 72.0, Side::Top), 24.0);
        assert_eq!(no_higher(30.0, RectF { y: -4.0, ..icon }, 72.0, Side::Bottom), 0.0, "one that has grown");
    }

    #[test]
    fn a_picture_takes_whole_pixels_and_loses_none() {
        let r = around(RectF { x: 10.4, y: 3.0, w: 20.0, h: 20.2 });
        assert_eq!(r, RectF { x: 10.0, y: 3.0, w: 21.0, h: 21.0 });
    }
}
