//! The dock as islands: several pieces of glass in one window that show one
//! drawing between them, each the part that belongs to it. So each moves by
//! itself, and the compositor does all of it: a piece springs to its new place
//! and width when its neighbours change, rises towards the pointer, gives way
//! when pressed, and comes over the edge of the screen one after the other,
//! starting at the pointer.
//!
//! From Smooth (GPL-3.0-only), changed since.
//!
//! ```text
//! root (ContainerVisual, on a stage behind the window: stage.rs)
//! └── carrier (one for each piece: over the edge of the screen and back)
//!     └── body (gives way when pressed, rises, pops up when it is new)
//!         ├── shadow (round the glass, not under it: shade.rs)
//!         ├── glass (cut to a pill; its place and size are what springs)
//!         │   ├── backdrop (host-backdrop blur, or solid colour)
//!         │   ├── tint
//!         │   ├── lights (behind an app that was started, under the pointer, of clicks)
//!         │   └── rim (a thin line of light)
//!         └── front (goes with the glass; cut at its sides, not above it)
//!             └── inner (as large as the piece is going to be)
//!                 ├── content (its part of the one drawing)
//!                 ├── dots under running apps (see dots.rs)
//!                 └── icons off the ground (see hopper.rs)
//! ```
//!
//! Everything is in physical pixels of the window, unless it says DIP.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::TypedEventHandler;
use windows::UI::Composition::{
    CompositionBatchTypes, CompositionBrush, CompositionDrawingSurface, CompositionObject, CompositionPropertySet, CompositionRoundedRectangleGeometry, CompositionScopedBatch, CompositionStretch, CompositionSurfaceBrush,
    Compositor, ContainerVisual, InsetClip, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Interface, Result};

use super::device::RenderDevice;
use super::dots::{Dots, as_visual};
use super::glass::{self, Rim};
use super::hopper::Hopper;
use super::liquid::{self, Lens};
use super::fades::{color, fade};
use super::marks::{Frame, RING};
use super::page::frame;
use super::play::Shines;
use super::shade;
use super::shoulder::Edge;
use super::spring::{self, Move, Track, at_once1, at_once2, at_once3, grows_or_shrinks, send3};
use super::stage::Stage;
use super::wall;
use crate::config::{Backdrop, Liquid, Rgba, Theme};
use crate::events::WM_APP_ANIM_DONE;
use crate::layout::RectF;

/// How far from its place a piece is while it is over the edge (DIP).
pub(super) const AWAY: f32 = 76.0;
/// Up to here from the pointer (DIP), pieces come in larger and swing more.
const NEAR: f32 = 600.0;
/// On their way they gather under the pointer: this part of the way, and never
/// further than this (DIP). They leave towards it by less.
const PULL: f32 = 0.24;
const PULL_MOST: f32 = 150.0;
pub(super) const PULL_LEAVING: f32 = 0.6;
/// How large they are as they set out: far from the pointer, how much less
/// right at it, and as they leave.
const SMALL: f32 = 0.66;
const SMALLER_NEAR: f32 = 0.36;
pub(super) const SMALL_LEAVING: f32 = 0.72;
/// Leaving, one waits for the other only this part of the time.
const WAVE_BACK: f32 = 0.4;
/// Glass under a finger, and how far it rises towards the pointer (DIP).
const PRESSED: f32 = 0.955;
const LIFT: f32 = 3.0;
/// The light under a finger draws in by this much on each side (DIP).
const SQUEEZE: f32 = 2.0;
/// A new piece starts this small, one that goes ends this small.
const POP_FROM: f32 = 0.93;
const POP_TO: f32 = 0.96;
/// The light of a click: how far it goes past the furthest corner, how small it
/// starts, and how strong it is next to the light under the pointer.
const BLOOM_REACH: f32 = 1.35;
const BLOOM_FROM: f32 = 0.12;
const BLOOM_LIGHT: f32 = 3.2;
const BLOOM_MOST: f32 = 0.5;
/// Nothing is cut off above and below a piece but by the window (px). At its
/// ends the round corners would let an icon show beside the glass while it
/// grows: there it ends this much earlier (DIP).
const FREE: f32 = -4096.0;
const ENDS: f32 = 5.0;

const ZERO2: Vector2 = Vector2 { x: 0.0, y: 0.0 };
const ZERO3: Vector3 = Vector3 { x: 0.0, y: 0.0, z: 0.0 };

/// Where a piece belongs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Piece<K> {
    /// By this it is known again.
    pub key: K,
    pub at: RectF,
    /// Its corner in the drawing: where it stands, unless it has made room for a
    /// panel. Then nothing is drawn again for that.
    pub from: (f32, f32),
    /// There is no room for it now. It isn't to be seen, but keeps what it has.
    pub away: bool,
    /// It hangs on the pointer: it is where that is, without a spring.
    pub held: bool,
    /// Rises towards the pointer and gives way as a whole.
    pub rises: bool,
    /// Which point of what is on it stays put while the glass grows or shrinks:
    /// 0 its start, 0.5 its middle.
    pub holds: f32,
}

/// The colours and brushes all pieces share.
#[derive(Clone)]
struct Skin {
    back: Option<CompositionBrush>,
    tint: Option<CompositionBrush>,
    rim: Rgba,
    /// Under the pointer.
    glow: Rgba,
    /// How dark the shadow is, 0 to 1.
    shadow: f32,
    /// It is liquid, and dark or light.
    liquid: Option<(Liquid, bool)>,
    /// It shows the desktop's picture: where the window is.
    wall: Option<CompositionPropertySet>,
}

/// The light under the pointer in one piece.
struct Light {
    visual: SpriteVisual,
    geometry: CompositionRoundedRectangleGeometry,
    offset: Track,
    size: Track,
    /// Where it is, from the piece's corner.
    at: Option<RectF>,
}

struct Seg<K> {
    piece: Piece<K>,
    carrier: ContainerVisual,
    body: ContainerVisual,
    shadow: SpriteVisual,
    glass: ContainerVisual,
    geometry: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    lights: ContainerVisual,
    light: Light,
    rim: Rim,
    lens: Lens,
    clip_ends: InsetClip,
    inner: ContainerVisual,
    content: SpriteVisual,
    brush: CompositionSurfaceBrush,
    offset: Track,
    size: Track,
    clip: Track,
    lifted: bool,
    pressed: bool,
    /// Something else stands in its place, and looks like it for now.
    lent: bool,
    hopper: Option<Hopper>,
    dots: Option<Dots>,
    shines: Option<Shines>,
    ring: Option<Frame>,
}

pub struct Segments<K> {
    /// Only a test has none.
    stage: Option<Stage>,
    dev: RenderDevice,
    c: Compositor,
    root: ContainerVisual,
    hwnd: isize,
    /// The edge of the screen they stand on.
    edge: Edge,
    /// Pixels in a DIP.
    scale: f32,
    pace: f32,
    surface: CompositionDrawingSurface,
    size: Vector2,
    /// The shadow of a pill as high as the pieces are, and how high that is.
    shadow: Option<(CompositionBrush, f32)>,
    list: Vec<Seg<K>>,
    /// What fades out, whose child it is, and when it is gone.
    fading: Vec<(ContainerVisual, ContainerVisual, Instant)>,
    skin: Option<Skin>,
    /// They are over the edge, out of sight from then on.
    gone: Option<Instant>,
    /// How many movements somebody waits for the end of.
    running: Arc<AtomicU32>,
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { x, y, z: 0.0 }
}

fn even(k: f32) -> Vector3 {
    Vector3 { x: k, y: k, z: 1.0 }
}

fn ms(t: Duration, pace: f32) -> f32 {
    t.as_secs_f32() * 1000.0 * pace
}

/// How far (DIP) the pointer at `x` is from a piece, along the dock.
pub(super) fn far(at: RectF, x: f32, scale: f32) -> f32 {
    (at.x - x).max(x - at.x - at.w).max(0.0) / scale
}

/// Where a piece sets out from (px from its place) when it comes in from under
/// a pointer at `x`, and how large it is there.
pub(super) fn sets_out(at: RectF, x: f32, scale: f32) -> (f32, f32) {
    let near = nearness(far(at, x, scale));
    (pull(at, x, scale), SMALL - SMALLER_NEAR * near)
}

pub(super) fn pull(at: RectF, x: f32, scale: f32) -> f32 {
    ((x - at.x - at.w / 2.0) / scale * PULL).clamp(-PULL_MOST, PULL_MOST) * scale
}

/// 1 at the pointer, 0 far from it.
pub(super) fn nearness(far: f32) -> f32 {
    (1.0 - far / NEAR).max(0.0)
}

/// Whether the light glides from `from` to `to`: only on to its neighbour of
/// the same size, as along a row of icons. Else it is there at once.
fn glides(from: RectF, to: RectF) -> bool {
    let (dx, dy) = ((to.x + to.w / 2.0 - from.x - from.w / 2.0).abs(), (to.y + to.h / 2.0 - from.y - from.h / 2.0).abs());
    (from.w - to.w).abs() < 1.0 && dx.min(dy) < 1.0 && dx.hypot(dy) < to.w.max(to.h) * 1.6
}

impl<K: Copy + PartialEq> Segments<K> {
    pub fn new(dev: &RenderDevice, hwnd: HWND, edge: Edge) -> Result<Self> {
        let stage = Stage::new(&dev.compositor, hwnd)?;
        let made = Self::build(dev, hwnd, edge)?;
        stage.base().Children()?.InsertAtTop(&made.root)?;
        Ok(Segments { stage: Some(stage), ..made })
    }

    /// In no window at all, for tests: 800 by 60 px.
    #[cfg(test)]
    pub fn nowhere(dev: &RenderDevice) -> Self {
        let mut s = Self::build(dev, HWND::default(), Edge::Bottom).unwrap();
        s.resize_content(dev, 800.0, 60.0, 1.0).unwrap();
        s.set_theme(&Theme::default()).unwrap();
        s
    }

    fn build(dev: &RenderDevice, hwnd: HWND, edge: Edge) -> Result<Self> {
        let c = dev.compositor.clone();
        let root = c.CreateContainerVisual()?;
        Ok(Segments {
            stage: None,
            dev: dev.clone(),
            c,
            root,
            hwnd: hwnd.0 as isize,
            edge,
            scale: 1.0,
            pace: 1.0,
            surface: dev.create_surface(1.0, 1.0)?,
            size: ZERO2,
            shadow: None,
            list: Vec::new(),
            fading: Vec::new(),
            skin: None,
            gone: Some(Instant::now()),
            running: Arc::new(AtomicU32::new(0)),
        })
    }

    /// Makes its movements take `pace` times as long (1 is the usual).
    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace.clamp(0.25, 4.0);
        for s in &mut self.list {
            if let Some(h) = &mut s.hopper {
                h.set_pace(self.pace);
            }
            if let Some(d) = &mut s.dots {
                d.set_pace(self.pace);
            }
        }
    }

    /// The one drawing, `w` by `h`: as large as the window. `scale`: pixels in
    /// a DIP.
    pub fn resize_content(&mut self, dev: &RenderDevice, w: f32, h: f32, scale: f32) -> Result<()> {
        self.surface = dev.create_surface(w, h)?;
        self.size = Vector2 { x: w, y: h };
        self.scale = scale;
        for s in &self.list {
            s.brush.SetSurface(&self.surface)?;
            s.show_part(self.size)?;
            s.clip_ends.SetLeftInset(ENDS * scale)?;
            s.clip_ends.SetRightInset(ENDS * scale)?;
            s.shade(self.skin.as_ref().map_or(0.0, |s| s.shadow), scale)?;
        }
        Ok(())
    }

    /// Draws the shadow for pieces `h` px high; they all are.
    pub fn cast_shadow(&mut self, dev: &RenderDevice, h: f32) -> Result<()> {
        if self.shadow.as_ref().is_some_and(|(_, of)| *of == h) {
            return Ok(());
        }
        // Each piece is at least as long as it is high.
        let brush = shade::brush(dev, shade::corner((h, h), h / 2.0, self.scale), self.scale)?.cast()?;
        for s in &self.list {
            s.shadow.SetBrush(&brush)?;
        }
        self.shadow = Some((brush, h));
        Ok(())
    }

    pub fn content_surface(&self) -> &CompositionDrawingSurface {
        &self.surface
    }

    pub fn set_theme(&mut self, t: &Theme) -> Result<()> {
        let dark = glass::is_dark(t);
        let liquid = liquid::made_with(&self.c, t);
        let (back, tint) = match t.backdrop {
            Backdrop::Glass if let Some(l) = liquid => (None, Some(glass::tint(&self.c, liquid::shades(t, l))?)),
            // Each piece has its own part of the desktop's picture (`wear`).
            Backdrop::Glass if t.wall => (None, Some(glass::tint(&self.c, glass::shades(t.tint, dark))?)),
            // No blur behind (transparency effects off, or Windows 10): what is
            // there shows through a denser tint instead.
            Backdrop::Glass if !super::blur_behind() => (None, Some(glass::tint(&self.c, glass::shades(super::glass_tint(t.tint, t.chosen), dark))?)),
            Backdrop::Glass => (Some(glass::behind(&self.c, dark)?), Some(glass::tint(&self.c, glass::shades(t.tint, dark))?)),
            Backdrop::Solid => (Some(self.c.CreateColorBrushWithColor(color(t.tint))?.cast()?), None),
        };
        let shadow = if liquid.is_some() { liquid::shadow(dark) } else { shade::strength(dark) };
        let skin = Skin { back, tint, rim: glass::rim(dark), glow: t.glow(), shadow, liquid: liquid.map(|l| (l, dark)), wall: self.stage.as_ref().filter(|_| t.wall && t.backdrop == Backdrop::Glass).map(|s| s.place().clone()) };
        for s in &mut self.list {
            s.wear(&self.dev, &skin, self.scale)?;
            s.shade(skin.shadow, self.scale)?;
        }
        self.skin = Some(skin);
        Ok(())
    }

    /// Whether nothing of them can be seen.
    pub fn out_of_sight(&self) -> bool {
        self.gone.is_some_and(|t| Instant::now() >= t)
    }

    /// Whether every movement somebody is told the end of has ended.
    pub fn stands_still(&self) -> bool {
        self.running.load(Ordering::Relaxed) == 0
    }

    /// Puts the pieces where they belong. With `moves` they spring there, a new
    /// one pops up in its place and one that is no longer there fades out, and
    /// `WM_APP_ANIM_DONE` is posted when all is still. `way`: they go along with
    /// something that moves like this.
    pub fn arrange(&mut self, pieces: &[Piece<K>], moves: bool, way: Option<Move>) -> Result<()> {
        let moves = moves && !self.out_of_sight();
        self.sweep();
        // First what is there for good: a formula runs without an end, and so
        // would the batch it was started in.
        let known = self.list.len();
        for p in pieces.iter().filter(|p| !self.list.iter().any(|s| s.piece.key == p.key)).copied().collect::<Vec<_>>() {
            let s = self.new_seg(p)?;
            if self.gone.is_some() {
                s.carrier.StartAnimation(&HSTRING::from("Opacity"), &at_once1(&self.c, 0.0)?)?;
            }
            if p.away {
                s.body.StartAnimation(&HSTRING::from("Opacity"), &at_once1(&self.c, 0.0)?)?;
            }
            self.root.Children()?.InsertAtTop(&s.carrier)?;
            self.list.push(s);
        }
        let (mut set_out, mut turned) = (Vec::new(), Vec::new());
        for (i, s) in self.list.iter_mut().enumerate().take(known) {
            let Some(p) = pieces.iter().find(|p| p.key == s.piece.key) else { continue };
            let was = std::mem::replace(&mut s.piece, *p);
            if was.away != p.away {
                turned.push((i, p.away));
            }
            // A piece returning from `away` may have had its target `at` updated while
            // hidden, leaving its visual at its pre-away place even when `was.at == p.at`.
            let returns = was.away && !p.away;
            if returns || was.at != p.at {
                s.hold()?;
                s.show_part(self.size)?;
                if let Some(skin) = &self.skin {
                    s.wear_lens(&self.dev, skin, self.scale)?;
                }
                if p.held || returns {
                    s.put()?;
                    continue;
                }
                if !p.away {
                    set_out.push((i, was.at));
                }
            } else if was.from != p.from {
                s.show_part(self.size)?;
            }
        }
        let leaves = self.list.iter().any(|s| !pieces.iter().any(|p| p.key == s.piece.key));
        if !moves {
            for (i, _) in set_out {
                self.list[i].put()?;
            }
            for (i, away) in turned {
                let s = &self.list[i];
                s.body.StartAnimation(&HSTRING::from("Opacity"), &at_once1(&self.c, if away { 0.0 } else { 1.0 })?)?;
                s.body.StartAnimation(&HSTRING::from("Scale"), &at_once3(&self.c, even(1.0))?)?;
            }
        } else if leaves || known < self.list.len() || !set_out.is_empty() || !turned.is_empty() {
            let batch = self.batch()?;
            let pop = spring::motion().popover();
            let comes = turned.iter().filter(|(_, away)| !away).map(|(i, _)| *i).chain((known..self.list.len()).filter(|&i| !self.list[i].piece.away));
            for s in comes.map(|i| &self.list[i]) {
                s.body.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, Some(0.0), 1.0, ms(pop, self.pace), 0.0)?)?;
                spring::zoom(&s.body, Some(POP_FROM), 1.0, spring::span(pop, self.pace))?;
            }
            for s in turned.iter().filter(|(_, away)| *away).map(|(i, _)| &self.list[*i]) {
                s.body.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, 0.0, ms(pop, self.pace), 0.0)?)?;
                spring::zoom(&s.body, None, POP_TO, spring::span(pop, self.pace))?;
            }
            for s in self.list.iter().filter(|s| !pieces.iter().any(|p| p.key == s.piece.key)) {
                s.body.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, 0.0, ms(pop, self.pace), 0.0)?)?;
                spring::zoom(&s.body, None, POP_TO, spring::span(pop, self.pace))?;
                self.fading.push((self.root.clone(), s.carrier.clone(), Instant::now() + pop.mul_f32(self.pace)));
            }
            let now = Instant::now();
            for (i, was) in set_out {
                let s = &mut self.list[i];
                let at = s.piece.at;
                let (offset, size) = (Vector2 { x: at.x, y: at.y }, Vector2 { x: at.w, y: at.h });
                // One spring for all of it: no part can lag behind another.
                let on = spring::spring(way.unwrap_or(grows_or_shrinks(Vector2 { x: was.w, y: was.h }, size)), self.pace);
                s.offset.go3(&s.glass, "Offset", offset, on, now)?;
                s.size.go2(&s.glass, "Size", size, on, now)?;
                s.clip.go2(&s.geometry, "Size", size, on, now)?;
            }
            self.end(batch)?;
        }
        let (stay, go): (Vec<_>, Vec<_>) = std::mem::take(&mut self.list).into_iter().partition(|s| pieces.iter().any(|p| p.key == s.piece.key));
        self.list = stay;
        for s in go.iter().filter(|_| !moves) {
            self.root.Children()?.Remove(&s.carrier)?;
        }
        Ok(())
    }

    /// Piece `key` lies over all the others from now on.
    pub fn raise(&self, key: K) -> Result<()> {
        let Some(s) = self.list.iter().find(|s| s.piece.key == key) else { return Ok(()) };
        let all = self.root.Children()?;
        all.Remove(&s.carrier)?;
        all.InsertAtTop(&s.carrier)
    }

    /// Something in another window takes the place of piece `key`, or gives it
    /// back, in this very moment: the two look alike, so nobody sees it.
    pub fn lend(&mut self, key: K, on: bool) -> Result<()> {
        let Some(s) = self.list.iter_mut().find(|s| s.piece.key == key) else { return Ok(()) };
        s.lent = on;
        s.body.SetIsVisible(!on)
    }

    /// Whether anything of piece `key` can be seen.
    #[cfg(test)]
    pub fn shows(&self, key: K) -> bool {
        self.list.iter().any(|s| s.piece.key == key && !s.lent && !s.piece.away)
    }

    /// Takes away what has faded out.
    pub fn sweep(&mut self) {
        let now = Instant::now();
        self.fading.retain(|(of, v, t)| {
            if now >= *t && let Err(e) = of.Children().and_then(|c| c.Remove(v)) {
                crate::log::debug(&format!("a piece of glass stays: {e}"));
            }
            now < *t
        });
    }

    /// From its place to just past its edge.
    fn past_the_edge(&self) -> f32 {
        if self.edge == Edge::Top { -AWAY * self.scale } else { AWAY * self.scale }
    }

    /// They come over the edge to where they belong, one after the other from
    /// the pointer at `from` (or the middle). Those not quite gone yet just
    /// turn around. `WM_APP_ANIM_DONE` is posted at the end.
    pub fn emerge(&mut self, from: Option<f32>) -> Result<()> {
        let hidden = self.out_of_sight();
        self.gone = None;
        let (m, x) = (spring::motion(), from.unwrap_or(self.size.x / 2.0));
        let first = self.list.iter().map(|s| far(s.piece.at, x, self.scale)).fold(f32::MAX, f32::min);
        let batch = self.batch()?;
        for s in &self.list {
            let far = far(s.piece.at, x, self.scale);
            let after = if hidden { m.wave(far - first).mul_f32(self.pace) } else { Duration::ZERO };
            let on = spring::spring(Move::Emerge(nearness(far)), self.pace);
            let (pull, small) = sets_out(s.piece.at, x, self.scale);
            send3(&s.carrier, "Offset", hidden.then_some(v3(pull, self.past_the_edge())), ZERO3, on, after)?;
            send3(&s.carrier, "Scale", hidden.then_some(even(small)), even(1.0), on, after)?;
            let seen = fade(&self.c, hidden.then_some(0.0), 1.0, ms(m.content_out(), self.pace), ms(after, 1.0))?;
            s.carrier.StartAnimation(&HSTRING::from("Opacity"), &seen)?;
        }
        self.end(batch)
    }

    /// They go back over it, the furthest from the pointer first.
    /// `WM_APP_ANIM_DONE` is posted at the end.
    pub fn sink(&mut self, from: Option<f32>) -> Result<()> {
        let (m, x) = (spring::motion(), from.unwrap_or(self.size.x / 2.0));
        let last = self.list.iter().map(|s| far(s.piece.at, x, self.scale)).fold(0.0, f32::max);
        let time = m.popover();
        let mut longest = Duration::ZERO;
        let batch = self.batch()?;
        for s in &self.list {
            let after = m.wave((last - far(s.piece.at, x, self.scale)) * WAVE_BACK).mul_f32(self.pace);
            longest = longest.max(after);
            let on = spring::spring(Move::Sink, self.pace);
            let pull = pull(s.piece.at, x, self.scale) * PULL_LEAVING;
            send3(&s.carrier, "Offset", None, v3(pull, self.past_the_edge()), on, after)?;
            send3(&s.carrier, "Scale", None, even(SMALL_LEAVING), on, after)?;
            s.carrier.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, 0.0, ms(time, self.pace), ms(after, 1.0))?)?;
        }
        self.gone = Some(Instant::now() + longest + time.mul_f32(self.pace));
        self.end(batch)
    }

    /// They are where they belong at once.
    pub fn appear(&mut self) -> Result<()> {
        self.gone = None;
        for s in &self.list {
            s.carrier.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.c, ZERO3)?)?;
            s.carrier.StartAnimation(&HSTRING::from("Scale"), &at_once3(&self.c, even(1.0))?)?;
            s.carrier.StartAnimation(&HSTRING::from("Opacity"), &at_once1(&self.c, 1.0)?)?;
        }
        Ok(())
    }

    /// Out of sight at once.
    pub fn stow(&mut self) -> Result<()> {
        self.gone = Some(Instant::now());
        for s in &self.list {
            s.carrier.StartAnimation(&HSTRING::from("Opacity"), &at_once1(&self.c, 0.0)?)?;
        }
        Ok(())
    }

    /// The piece under the pointer rises a little, the others lie down again.
    pub fn lift(&mut self, key: Option<K>) -> Result<()> {
        let by = if self.edge == Edge::Top { LIFT } else { -LIFT };
        let by = if spring::still() { 0.0 } else { (by * self.scale).round() };
        for s in &mut self.list {
            let up = s.piece.rises && key == Some(s.piece.key);
            if std::mem::replace(&mut s.lifted, up) != up {
                spring::send1(&s.body, "Offset.Y", if up { by } else { 0.0 }, spring::spring(Move::Follow, self.pace))?;
            }
        }
        Ok(())
    }

    /// The piece under the finger gives way, and the light in it draws in; with
    /// `None` all are let go of.
    pub fn press(&mut self, key: Option<K>) -> Result<()> {
        for s in &mut self.list {
            let down = key == Some(s.piece.key);
            if std::mem::replace(&mut s.pressed, down) == down {
                continue;
            }
            let on = spring::spring(if down { Move::Feedback } else { Move::Bounce }, self.pace);
            if s.piece.rises && !spring::still() {
                spring::scale(&s.body, if down { PRESSED } else { 1.0 }, on)?;
            }
            if let Some(at) = s.light.at {
                let by = if down { SQUEEZE * self.scale } else { 0.0 };
                s.light.go(at.inset(by), on)?;
            }
        }
        Ok(())
    }

    /// The light under the pointer: in this piece, there (in the window), with
    /// these corners. It goes on to a neighbour of its size, and is there at
    /// once anywhere else.
    pub fn light(&mut self, on: Option<(K, RectF, f32)>) -> Result<()> {
        let time = spring::motion().content_in().mul_f32(0.6);
        for s in &mut self.list {
            let here = on.filter(|(k, _, _)| *k == s.piece.key);
            let opacity = |to: f32| s.light.visual.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.c, None, to, ms(time, self.pace), 0.0)?);
            let Some((_, r, radius)) = here else {
                if s.light.at.is_some() {
                    opacity(0.0)?;
                    s.light.at = None;
                }
                continue;
            };
            let r = RectF { x: r.x - s.piece.at.x, y: r.y - s.piece.at.y, ..r };
            let was = s.light.at;
            if was == Some(r) {
                continue;
            }
            if was.is_none() {
                opacity(1.0)?;
            }
            s.light.at = Some(r);
            let q = radius.min(r.w / 2.0).min(r.h / 2.0);
            s.light.geometry.SetCornerRadius(Vector2 { x: q, y: q })?;
            match was.filter(|w| glides(*w, r)) {
                Some(_) => s.light.go(r, spring::spring(Move::Feedback, self.pace))?,
                None => s.light.put(r)?,
            }
        }
        Ok(())
    }

    /// Light spreads from the point (`x`, `y`) of a click, inside `r` with these
    /// corners.
    pub fn bloom(&mut self, key: K, r: RectF, radius: f32, (x, y): (f32, f32)) -> Result<()> {
        let time = spring::motion().bloom();
        let Some(skin) = self.skin.clone().filter(|_| !time.is_zero()) else { return Ok(()) };
        let Some(s) = self.list.iter().find(|s| s.piece.key == key) else { return Ok(()) };
        let c = &self.c;
        let spot = c.CreateContainerVisual()?;
        spot.SetOffset(v3(r.x - s.piece.at.x, r.y - s.piece.at.y))?;
        spot.SetSize(Vector2 { x: r.w, y: r.h })?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        geometry.SetSize(Vector2 { x: r.w, y: r.h })?;
        let q = radius.min(r.w / 2.0).min(r.h / 2.0);
        geometry.SetCornerRadius(Vector2 { x: q, y: q })?;
        spot.SetClip(&c.CreateGeometricClipWithGeometry(&geometry)?)?;
        let (x, y) = (x - r.x, y - r.y);
        let reach = x.max(r.w - x).hypot(y.max(r.h - y)) * BLOOM_REACH;
        let v = c.CreateSpriteVisual()?;
        v.SetSize(Vector2 { x: reach * 2.0, y: reach * 2.0 })?;
        v.SetOffset(v3(x - reach, y - reach))?;
        v.SetCenterPoint(v3(reach, reach))?;
        let strong = (f32::from(skin.glow.3) / 255.0 * BLOOM_LIGHT).min(BLOOM_MOST);
        let b = c.CreateRadialGradientBrush()?;
        for (at, k) in [(0.0, 1.0), (0.35, 0.62), (0.7, 0.18), (1.0, 0.0)] {
            let col = Rgba(skin.glow.0, skin.glow.1, skin.glow.2, (strong * k * 255.0).round() as u8);
            b.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, color(col))?)?;
        }
        v.SetBrush(&b)?;
        spot.Children()?.InsertAtTop(&v)?;
        s.lights.Children()?.InsertAtTop(&spot)?;
        let whole = spring::span(time, self.pace);
        spring::zoom(&v, Some(BLOOM_FROM), 1.0, whole)?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        for (t, k) in [(0.0, 0.7), (0.15, 1.0), (0.4, 0.75), (1.0, 0.0)] {
            a.InsertKeyFrame(t, k)?;
        }
        a.SetDuration(whole)?;
        v.StartAnimation(&HSTRING::from("Opacity"), &a)?;
        self.fading.push((s.lights.clone(), spot, Instant::now() + time.mul_f32(self.pace)));
        Ok(())
    }

    /// The icons that hop on piece `key`, counted from its corner. The glass
    /// doesn't cut them off, only the window does.
    pub fn hopper(&mut self, key: K) -> Result<&mut Hopper> {
        let s = self.list.iter_mut().find(|s| s.piece.key == key).ok_or_else(windows::core::Error::empty)?;
        if s.hopper.is_none() {
            let mut h = Hopper::new(&self.c, &s.inner)?;
            h.set_pace(self.pace);
            s.hopper = Some(h);
        }
        s.hopper.as_mut().ok_or_else(windows::core::Error::empty)
    }

    /// The dots on piece `key`, counted from its corner; `None` without it.
    pub fn dots(&mut self, key: K) -> Result<Option<&mut Dots>> {
        let Some(s) = self.list.iter_mut().find(|s| s.piece.key == key) else { return Ok(None) };
        if s.dots.is_none() {
            let mut d = Dots::new(&self.c, &s.inner, &as_visual(&s.content)?)?;
            d.set_pace(self.pace);
            s.dots = Some(d);
        }
        Ok(s.dots.as_mut())
    }

    /// The frame around where the keyboard is on piece `key`: there (px from its corner),
    /// with these corners. It lies on the glass and glides from place to place.
    pub fn ring(&mut self, key: K, at: Option<(RectF, f32)>, colour: Rgba) -> Result<()> {
        let line = (RING * self.scale).max(1.0);
        let Some(s) = self.list.iter_mut().find(|s| s.piece.key == key) else { return Ok(()) };
        frame(&self.c, &s.lights, &mut s.ring, None, at, colour, line, self.pace)
    }

    /// Lights behind what stands on piece `key`, counted from its corner. They lie under
    /// the one that goes with the pointer.
    pub fn shines(&mut self, key: K) -> Result<&mut Shines> {
        let s = self.list.iter_mut().find(|s| s.piece.key == key).ok_or_else(windows::core::Error::empty)?;
        if s.shines.is_none() {
            let new = Shines::new(&self.c)?;
            s.lights.Children()?.InsertAtBottom(&new.layer)?;
            s.shines = Some(new);
        }
        s.shines.as_mut().ok_or_else(windows::core::Error::empty)
    }

    fn batch(&self) -> Result<CompositionScopedBatch> {
        self.c.CreateScopedBatch(CompositionBatchTypes::Animation)
    }

    /// Tells the window once everything started since `batch` has ended.
    fn end(&self, batch: CompositionScopedBatch) -> Result<()> {
        batch.End()?;
        let (hwnd, running) = (self.hwnd, self.running.clone());
        running.fetch_add(1, Ordering::Relaxed);
        let told = batch.Completed(&TypedEventHandler::new(move |_, _| {
            running.fetch_sub(1, Ordering::Relaxed);
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0));
            }
            Ok(())
        }));
        if told.is_err() {
            self.running.fetch_sub(1, Ordering::Relaxed);
        }
        told.map(|_| ())
    }

    fn new_seg(&self, piece: Piece<K>) -> Result<Seg<K>> {
        let c = &self.c;
        let full = Vector2 { x: 1.0, y: 1.0 };
        let carrier = c.CreateContainerVisual()?;
        let body = c.CreateContainerVisual()?;
        carrier.Children()?.InsertAtTop(&body)?;
        let glass = c.CreateContainerVisual()?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        glass.SetClip(&c.CreateGeometricClipWithGeometry(&geometry)?)?;
        let sheet = || -> Result<SpriteVisual> {
            let s = c.CreateSpriteVisual()?;
            s.SetRelativeSizeAdjustment(full)?;
            Ok(s)
        };
        let (backdrop, tint) = (sheet()?, sheet()?);
        let lights = c.CreateContainerVisual()?;
        let light = Light::new(c)?;
        lights.Children()?.InsertAtTop(&light.visual)?;
        let rim = Rim::new(c, &geometry)?;
        let parts = glass.Children()?;
        parts.InsertAtTop(&backdrop)?;
        parts.InsertAtTop(&tint)?;
        parts.InsertAtTop(&lights)?;
        parts.InsertAtTop(&rim.visual)?;
        let lens = Lens::new(c)?;
        parts.InsertAtTop(&lens.visual)?;
        let front = c.CreateContainerVisual()?;
        let clip_ends = c.CreateInsetClip()?;
        clip_ends.SetTopInset(FREE)?;
        clip_ends.SetBottomInset(FREE)?;
        clip_ends.SetLeftInset(ENDS * self.scale)?;
        clip_ends.SetRightInset(ENDS * self.scale)?;
        front.SetClip(&clip_ends)?;
        let inner = c.CreateContainerVisual()?;
        let content = c.CreateSpriteVisual()?;
        let brush = c.CreateSurfaceBrushWithSurface(&self.surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        content.SetBrush(&brush)?;
        inner.Children()?.InsertAtTop(&content)?;
        front.Children()?.InsertAtTop(&inner)?;
        let shadow = c.CreateSpriteVisual()?;
        if let Some((b, _)) = &self.shadow {
            shadow.SetBrush(b)?;
        }
        body.Children()?.InsertAtTop(&shadow)?;
        body.Children()?.InsertAtTop(&glass)?;
        body.Children()?.InsertAtTop(&front)?;
        // What goes with the glass, in formulas of it: nothing can lag behind.
        let ground = if self.edge == Edge::Top { "" } else { " + g.Size.Y" };
        let ground = format!("Vector3(g.Offset.X + g.Size.X / 2, g.Offset.Y{ground}, 0)");
        for (v, name, formula) in [
            (&front, "Offset", "g.Offset"),
            (&front, "Size", "g.Size"),
            (&body, "CenterPoint", "Vector3(g.Offset.X + g.Size.X / 2, g.Offset.Y + g.Size.Y / 2, 0)"),
            (&carrier, "CenterPoint", ground.as_str()),
        ] {
            follow(c, v, name, formula, &glass, &[])?;
        }
        let mut s = Seg {
            piece,
            carrier,
            body,
            shadow,
            glass,
            geometry,
            backdrop,
            tint,
            lights,
            light,
            rim,
            lens,
            clip_ends,
            inner,
            content,
            brush,
            offset: Track::new(ZERO2),
            size: Track::new(ZERO2),
            clip: Track::new(ZERO2),
            lifted: false,
            pressed: false,
            lent: false,
            hopper: None,
            dots: None,
            shines: None,
            ring: None,
        };
        s.shade(self.skin.as_ref().map_or(0.0, |s| s.shadow), self.scale)?;
        s.hold()?;
        s.show_part(self.size)?;
        s.put()?;
        if let Some(skin) = &self.skin {
            s.wear(&self.dev, skin, self.scale)?;
        }
        Ok(s)
    }
}

/// Ties the property `name` of `v` to the visual `g` by a formula.
fn follow(c: &Compositor, v: &impl Interface, name: &str, formula: &str, g: &ContainerVisual, numbers: &[(&str, f32)]) -> Result<()> {
    let a = c.CreateExpressionAnimationWithExpression(&HSTRING::from(formula))?;
    a.SetReferenceParameter(&HSTRING::from("g"), g)?;
    for (n, x) in numbers {
        a.SetScalarParameter(&HSTRING::from(*n), *x)?;
    }
    v.cast::<CompositionObject>()?.StartAnimation(&HSTRING::from(name), &a)
}

impl<K> Seg<K> {
    /// While the glass grows or shrinks, what is on it is as large as it will
    /// be, held by one point: icons in a row by the first of them, so that they
    /// glide with the glass and a new one is uncovered at the end.
    fn hold(&self) -> Result<()> {
        let (c, at) = (self.glass.Compositor()?, self.piece.at);
        for v in [&self.inner, &self.lights] {
            follow(&c, v, "Offset", "Vector3((g.Size.X - w) * a, (g.Size.Y - h) / 2, 0)", &self.glass, &[("w", at.w), ("h", at.h), ("a", self.piece.holds)])?;
        }
        Ok(())
    }

    /// Its shadow goes with the glass, `dark` as it is under this kind.
    fn shade(&self, dark: f32, scale: f32) -> Result<()> {
        shade::follow(&self.glass.Compositor()?, &self.shadow, &self.glass, None, None, dark, scale)
    }

    /// Shows its part of a drawing this large: from the top of the window to its
    /// bottom, for what stands out of the glass.
    fn show_part(&self, all: Vector2) -> Result<()> {
        let (at, from) = (self.piece.at, self.piece.from);
        self.content.SetSize(Vector2 { x: at.w, y: all.y })?;
        self.content.SetOffset(v3(0.0, -from.1))?;
        self.brush.SetOffset(Vector2 { x: -from.0, y: 0.0 })
    }

    /// Puts the glass in its place at once.
    fn put(&mut self) -> Result<()> {
        let at = self.piece.at;
        let (offset, size) = (Vector2 { x: at.x, y: at.y }, Vector2 { x: at.w, y: at.h });
        self.offset.put(offset);
        self.size.put(size);
        self.clip.put(size);
        let c = self.glass.Compositor()?;
        self.glass.SetOffset(v3(at.x, at.y))?;
        self.glass.SetSize(size)?;
        self.geometry.SetSize(size)?;
        let q = at.w.min(at.h) / 2.0;
        self.geometry.SetCornerRadius(Vector2 { x: q, y: q })?;
        self.glass.StartAnimation(&HSTRING::from("Offset"), &at_once3(&c, v3(at.x, at.y))?)?;
        self.glass.StartAnimation(&HSTRING::from("Size"), &at_once2(&c, size)?)?;
        self.geometry.StartAnimation(&HSTRING::from("Size"), &at_once2(&c, size)?)
    }

    fn wear(&mut self, dev: &RenderDevice, skin: &Skin, scale: f32) -> Result<()> {
        let c = &dev.compositor;
        self.wear_lens(dev, skin, scale)?;
        if let Some(place) = &skin.wall {
            let inside = [self.carrier.cast()?, self.body.cast()?, self.glass.cast()?, self.backdrop.cast()?];
            self.backdrop.SetBrush(&wall::brush(dev, place, &inside)?)?;
        } else if skin.liquid.is_none() {
            self.backdrop.SetBrush(skin.back.as_ref())?;
        }
        self.tint.SetBrush(skin.tint.as_ref())?;
        self.light.visual.SetBrush(&c.CreateColorBrushWithColor(color(skin.glow))?)?;
        self.rim.light(c, skin.rim, None)
    }

    /// Liquid glass has a picture for its corners, which are half as high as it is.
    fn wear_lens(&mut self, dev: &RenderDevice, skin: &Skin, scale: f32) -> Result<()> {
        let Some((l, dark)) = skin.liquid else { return self.lens.put_off(&self.rim) };
        let at = self.piece.at;
        let corner = liquid::corner((at.w, at.h), at.w.min(at.h) / 2.0);
        self.lens.wear(dev, &self.backdrop, &self.rim, corner, scale, l, dark)
    }
}

impl Light {
    fn new(c: &Compositor) -> Result<Light> {
        let visual = c.CreateSpriteVisual()?;
        visual.SetOpacity(0.0)?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        visual.SetClip(&c.CreateGeometricClipWithGeometry(&geometry)?)?;
        let a = c.CreateExpressionAnimationWithExpression(&HSTRING::from("l.Size"))?;
        a.SetReferenceParameter(&HSTRING::from("l"), &visual)?;
        geometry.StartAnimation(&HSTRING::from("Size"), &a)?;
        Ok(Light { visual, geometry, offset: Track::new(ZERO2), size: Track::new(ZERO2), at: None })
    }

    fn go(&mut self, r: RectF, on: smooth_motion::Spring) -> Result<()> {
        let now = Instant::now();
        self.offset.go3(&self.visual, "Offset", Vector2 { x: r.x, y: r.y }, on, now)?;
        self.size.go2(&self.visual, "Size", Vector2 { x: r.w, y: r.h }, on, now)
    }

    fn put(&mut self, r: RectF) -> Result<()> {
        let size = Vector2 { x: r.w, y: r.h };
        self.offset.put(Vector2 { x: r.x, y: r.y });
        self.size.put(size);
        let c = self.visual.Compositor()?;
        self.visual.SetOffset(v3(r.x, r.y))?;
        self.visual.SetSize(size)?;
        self.visual.StartAnimation(&HSTRING::from("Offset"), &at_once3(&c, v3(r.x, r.y))?)?;
        self.visual.StartAnimation(&HSTRING::from("Size"), &at_once2(&c, size)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, w: f32) -> RectF {
        RectF { x, y: 10.0, w, h: 40.0 }
    }

    #[test]
    fn what_is_at_the_pointer_starts_smallest_and_straight_below_itself() {
        let (pull, small) = sets_out(at(100.0, 80.0), 140.0, 1.0);
        assert_eq!((pull, small), (0.0, SMALL - SMALLER_NEAR));
        // Further away it starts nearer to the pointer than it belongs, and larger.
        let (pull, small) = sets_out(at(500.0, 80.0), 140.0, 1.0);
        assert!(pull < 0.0 && small > SMALL - SMALLER_NEAR && small < SMALL);
        // Never from another corner of the screen.
        assert_eq!(sets_out(at(5000.0, 80.0), 0.0, 1.0), (-PULL_MOST, SMALL));
        assert_eq!(sets_out(at(5000.0, 80.0), 0.0, 2.0).0, -PULL_MOST * 2.0, "in pixels");
    }

    #[test]
    fn how_far_a_piece_is_counts_from_its_nearer_end_in_dip() {
        assert_eq!(far(at(100.0, 80.0), 130.0, 1.0), 0.0, "on it");
        assert_eq!(far(at(100.0, 80.0), 60.0, 1.0), 40.0);
        assert_eq!(far(at(100.0, 80.0), 230.0, 1.25), 40.0);
        assert!(nearness(0.0) == 1.0 && nearness(300.0) == 0.5 && nearness(9e9) == 0.0);
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn a_piece_without_room_keeps_what_it_has_and_one_that_is_lent_comes_back() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut s: Segments<u8> = Segments::nowhere(&dev);
        let piece = |key: u8, x: f32, away| Piece { key, at: at(x, 80.0), from: (x, 10.0), away, held: false, rises: true, holds: 0.5 };
        s.arrange(&[piece(1, 0.0, false), piece(2, 90.0, false)], false, None).unwrap();
        s.appear().unwrap();
        s.hopper(2).unwrap();
        // The second has to go, and comes back somewhere else.
        s.arrange(&[piece(1, 0.0, false), piece(2, 90.0, true)], true, Some(Move::Grow)).unwrap();
        assert!(s.shows(1) && !s.shows(2) && s.list.len() == 2 && s.list[1].hopper.is_some());
        s.arrange(&[piece(1, 0.0, false), piece(2, 190.0, false)], true, Some(Move::Shrink)).unwrap();
        assert!(s.shows(2) && s.list[1].hopper.is_some());
        assert_eq!(s.list[1].offset.value(Instant::now()).x, 190.0, "in its place at once");
        s.lend(1, true).unwrap();
        assert!(!s.shows(1));
        s.lend(1, false).unwrap();
        assert!(s.shows(1));
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn a_piece_that_changed_place_while_away_snaps_there_on_return() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut s: Segments<u8> = Segments::nowhere(&dev);
        let piece = |key: u8, x: f32, away| Piece { key, at: at(x, 80.0), from: (x, 10.0), away, held: false, rises: true, holds: 0.5 };
        s.arrange(&[piece(1, 0.0, false), piece(2, 200.0, false)], false, None).unwrap();
        s.appear().unwrap();
        // Piece 2 goes away while its layout target shifts to 120.0; piece 3 appears already away.
        s.arrange(&[piece(1, 0.0, false), piece(2, 120.0, true), piece(3, 220.0, true)], true, Some(Move::Grow)).unwrap();
        assert!(!s.shows(2) && !s.shows(3));
        // When both return at those exact same `at` targets, piece 2 must snap to 120.0 instead of staying at 200.0.
        s.arrange(&[piece(1, 0.0, false), piece(2, 120.0, false), piece(3, 220.0, false)], true, Some(Move::Shrink)).unwrap();
        assert!(s.shows(2) && s.shows(3));
        assert_eq!(s.list[1].offset.value(Instant::now()).x, 120.0, "snapped to its new place");
        assert_eq!(s.list[2].offset.value(Instant::now()).x, 220.0);
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn a_held_piece_is_where_the_pointer_is_while_the_others_glide_aside() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut s: Segments<u8> = Segments::nowhere(&dev);
        let piece = |key: u8, x: f32, held| Piece { key, at: at(x, 80.0), from: (x, 10.0), away: false, held, rises: true, holds: 0.5 };
        s.arrange(&[piece(1, 0.0, false), piece(2, 90.0, false)], false, None).unwrap();
        s.appear().unwrap();
        s.raise(1).unwrap();
        s.arrange(&[piece(1, 61.0, true), piece(2, 0.0, false)], true, None).unwrap();
        let x = |s: &Segments<u8>, i: usize| s.list[i].offset.value(Instant::now()).x;
        assert_eq!(x(&s, 0), 61.0, "at once");
        assert!(x(&s, 1) > 0.0, "on its way");
        // Let go of, it swings into its place.
        s.arrange(&[piece(1, 90.0, false), piece(2, 0.0, false)], true, Some(Move::Grow)).unwrap();
        assert!(x(&s, 0) < 90.0);
        s.raise(9).unwrap();
    }

    #[test]
    fn the_light_glides_only_to_a_neighbour_of_its_size() {
        let icon = |i: f32| RectF { x: i * 42.0, y: 3.0, w: 38.0, h: 34.0 };
        assert!(glides(icon(0.0), icon(1.0)));
        assert!(!glides(icon(0.0), icon(2.0)), "across the dock it is just there");
        assert!(!glides(icon(0.0), RectF { x: 42.0, y: 3.0, w: 90.0, h: 34.0 }));
    }
}
