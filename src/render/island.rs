//! The compositor visual tree for the island.
//!
//! ```text
//! root (ContainerVisual, as large as the window, on a stage behind it: stage.rs)
//! ├── shadow (SpriteVisual; see shade.rs)
//! └── island (ContainerVisual, rounded geometric clip)
//!     ├── backdrop (SpriteVisual: host-backdrop blur, or solid colour)
//!     ├── tint     (SpriteVisual: theme tint colour over the blur)
//!     ├── pages    (ContainerVisual)
//!     │   └── content (what is drawn and what moves on it, see page.rs; two of
//!     │                them while one takes the place of the other)
//!     ├── hl_layer (ContainerVisual, pinned to the window like content)
//!     │   └── hl   (SpriteVisual: the light under the pointer. On top, so that
//!     │             a button that is filled lights up too)
//!     ├── blooms   (light spreading from a click; only once there was one)
//!     ├── rim      (ShapeVisual: a thin line of light, see glass.rs)
//!     └── bar      (the thin scrollbar)
//! ├── shoulders (two corner pieces for the hanging notch; see shoulder.rs)
//! └── hopper (icons off the ground; only once asked for, see hopper.rs)
//! ```
//!
//! Size, offset and corner radius are animated by the compositor itself
//! (Smooth's springs, see spring.rs), so the app does no per-frame work.

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::UI::Color;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{
    AnimationDelayBehavior, CompositionBatchTypes, CompositionBrush, CompositionDrawingSurface, CompositionNineGridBrush, CompositionPropertySet,
    CompositionRoundedRectangleGeometry, ContainerVisual, ExpressionAnimation, SpriteVisual,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, Interface, Result};

use std::cell::Cell;
use std::time::Instant;

use crate::config::{Backdrop, Liquid, Rgba, Theme};
use crate::events::WM_APP_ANIM_DONE;
use crate::render::device::RenderDevice;
use crate::render::glass::{self, Rim};
use crate::render::hopper::Hopper;
use crate::render::liquid::{self, Lens};
use crate::render::list::List;
use crate::render::marks;
use crate::render::page::{self, Framed, Page};
use crate::render::fades;
use crate::render::play::{BARS, Bars, Blooms, Lap, Marquee, Shines, Wave};
use crate::render::segments;
use crate::render::shade;
use crate::render::shoulder::{Edge, Shoulders, body_clip};
use crate::render::stage::Stage;
use crate::render::wall;
use crate::layout::RectF;
use crate::render::spring::{self, Move, Track, at_once2, at_once3, ease, ease_in, grows_or_shrinks};

/// Everything a shape springs on: the island's own numbers and its clip's.
struct Shape {
    size: Track,
    offset: Track,
    clip_size: Track,
    clip_offset: Track,
    radius: Track,
}

/// How much a dock that comes over the edge swings: one hanging from it
/// hardly, or a gap would show there.
const SWING_FLOATING: f32 = 0.6;
const SWING_HANGING: f32 = 0.0;

const ZERO: Vector2 = Vector2 { x: 0.0, y: 0.0 };

pub struct IslandVisual {
    /// Its own window behind the one that takes the pointer, or what it is
    /// drawn on in that one.
    stage: Option<Stage>,
    _target: Option<DesktopWindowTarget>,
    dev: RenderDevice,
    /// The shadow, how dark it is, the corner its picture is for, and the one it
    /// gets once the glass is there, if that is another one.
    shadow: SpriteVisual,
    shadow_dark: f32,
    shadow_corner: f32,
    shadow_next: Option<f32>,
    root: ContainerVisual,
    island: ContainerVisual,
    geometry: CompositionRoundedRectangleGeometry,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    /// Holds the page, and the one before it while that goes out.
    pages: ContainerVisual,
    page: Page,
    /// Which point of the glass a new page opens from: 0 to 1 across and down.
    opens_from: (f32, f32),
    /// The glass highlight under the hovered taskbar icon.
    hl: SpriteVisual,
    hl_geo: CompositionRoundedRectangleGeometry,
    hl_on: bool,
    /// Where it is or glides to, and its corners.
    hl_at: (RectF, f32),
    /// The button is down on it.
    hl_pressed: bool,
    blooms: Option<Blooms>,
    /// Lights behind what is drawn (see `shines`).
    shines: Option<Shines>,
    /// Keeps a layer in the content's frame, whatever the island does.
    pin: ExpressionAnimation,
    /// The thin scrollbar over a scrolling tab.
    bar: SpriteVisual,
    bar_geo: CompositionRoundedRectangleGeometry,
    /// Whether the island is drawn (see `set_seen`).
    seen: bool,
    /// It has gone over the edge (see `sink`).
    sunk: bool,
    hwnd: isize,
    dev_compositor: windows::UI::Composition::Compositor,
    shoulders: Shoulders,
    /// `at`: where the content's corner is in the window. The content stays
    /// there while the island's offset springs.
    anchor: CompositionPropertySet,
    content_at: Vector3,
    /// The content is drawn from the island's corner (see
    /// `content_from_island`), not the window's.
    content_from_island: bool,
    /// The glass has shrunk away from its content, which stays where it was.
    left_behind: bool,
    /// The next shape goes with its content at once (see
    /// `snap_content_next_shape`).
    snap_content: bool,
    /// The island's size and place as last set.
    shape_size: Vector2,
    shape_at: Vector2,
    /// The closed island gives way under the button (see `give_way`), and has
    /// come this far towards the pointer (see `lift`).
    pressed: bool,
    lifted: f32,
    /// Where the springs have got to.
    shape: Shape,
    hl_offset: Track,
    hl_size: Track,
    /// How far the whole visual has slid from its place.
    slid: Cell<Track>,
    rim: Rim,
    rim_light: Rgba,
    lens: Lens,
    /// The corner its lens is for, or will be once it has grown (px).
    lens_corner: f32,
    /// It is liquid, and dark or light.
    liquid: Option<(Liquid, bool)>,
    hang: Option<Edge>,
    /// How long its animations take next to the usual ones.
    pace: f32,
    /// How the next shape is gone to, when not as its size says.
    next: Option<Move>,
    hopper: Option<Hopper>,
}

fn color(c: Rgba) -> Color {
    Color { A: c.3, R: c.0, G: c.1, B: c.2 }
}

/// The closed island's fade when it is hidden, and back.
const SEEN_IN_MS: i64 = 80;
const SEEN_OUT_MS: i64 = 250;
/// The hover highlight's fade in and out.
const HIGHLIGHT_FADE_MS: i64 = 120;
const OPEN_SCALE: f32 = 0.95;
/// How far the light under the pointer draws in when it is pressed (DIP).
const SQUEEZE: f32 = 2.0;
/// The closed island gets this small under the button.
const GIVES_WAY: f32 = 0.955;
/// A popup's entrance: it grows from this scale while fading in, and leaves
/// shrinking back toward its anchor while fading out.
const POP_SCALE: f32 = 0.93;
const POP_OUT_SCALE: f32 = 0.84;
const POP_IN_MS: i64 = 140;
/// A panel or menu springs out of its button: it starts this small, swings this
/// much, and what is on it follows a moment later.
const OUT_SCALE: f32 = 0.5;
const OUT_SWING: f32 = 0.55;
const OUT_FADE_MS: i64 = 110;
const OUT_CONTENT_SCALE: f32 = 0.86;
const OUT_CONTENT_AFTER_MS: i64 = 40;
const FADE_CONTENT_MS: i64 = 150;
/// And goes back into it this small.
const BACK_SCALE: f32 = 0.55;
/// Small margin after a close animation ends before the window is destroyed (ms).
const CLOSE_PAD_MS: i64 = 30;
/// A sliding dock's fade.
const SLIDE_FADE_MS: i64 = 200;

/// How long a floating dock panel, flyout or menu takes to shrink and fade out (ms).
pub fn close_out_ms(m: smooth_motion::Motion) -> i64 {
    ((m.popover() + m.content_out()).as_secs_f32() * 1000.0).round() as i64
}

/// How long a hover preview or tooltip takes to tuck back in (ms).
pub fn pop_out_ms(m: smooth_motion::Motion) -> i64 {
    (m.popover().as_secs_f32() * 1000.0).round() as i64
}

fn fade(c: &windows::UI::Composition::Compositor, pace: f32, to: f32, ms: i64) -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(c)?)?;
    a.SetDuration(spring::span_ms(ms as f32, pace))?;
    Ok(a)
}

/// Late-fading opacity animation so a closing panel visibly shrinks before dissolving.
fn fade_out(c: &windows::UI::Composition::Compositor, pace: f32, ms: i64) -> Result<windows::UI::Composition::ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrameWithEasingFunction(1.0, 0.0, &ease_in(c)?)?;
    a.SetDuration(spring::span_ms(ms as f32, pace))?;
    Ok(a)
}

impl IslandVisual {
    /// Glass with its shadow, on a stage of its own behind the window `hwnd`.
    pub fn new(dev: &RenderDevice, hwnd: HWND) -> Result<Self> {
        let stage = Stage::new(&dev.compositor, hwnd)?;
        let made = Self::build(dev, hwnd)?;
        stage.base().Children()?.InsertAtTop(&made.root)?;
        Ok(Self { stage: Some(stage), ..made })
    }

    /// In no window at all, for tests: 500 by 300 px.
    #[cfg(test)]
    pub fn nowhere(dev: &RenderDevice) -> Self {
        let mut v = Self::build(dev, HWND::default()).unwrap();
        v.content_from_island();
        v.resize_content(dev, 500.0, 300.0).unwrap();
        v
    }

    /// The one colour its glass is made of, where the theme has it plain.
    #[cfg(test)]
    pub fn behind_it(&self) -> Option<(u8, u8, u8)> {
        let c = self.backdrop.Brush().ok()?.cast::<windows::UI::Composition::CompositionColorBrush>().ok()?.Color().ok()?;
        Some((c.R, c.G, c.B))
    }

    /// Drawn beneath what Windows itself puts on the window (live previews
    /// of other windows).
    pub fn beneath(dev: &RenderDevice, hwnd: HWND) -> Result<Self> {
        let interop: ICompositorDesktopInterop = dev.compositor.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let made = Self::build(dev, hwnd)?;
        target.SetRoot(&made.root)?;
        Ok(Self { _target: Some(target), ..made })
    }

    fn build(dev: &RenderDevice, hwnd: HWND) -> Result<Self> {
        let c = &dev.compositor;
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        let shadow = c.CreateSpriteVisual()?;
        root.Children()?.InsertAtBottom(&shadow)?;

        let island = c.CreateContainerVisual()?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        let clip = c.CreateGeometricClipWithGeometry(&geometry)?;
        island.SetClip(&clip)?;
        root.Children()?.InsertAtTop(&island)?;

        let full = Vector2 { x: 1.0, y: 1.0 };
        let backdrop = c.CreateSpriteVisual()?;
        backdrop.SetRelativeSizeAdjustment(full)?;
        let tint = c.CreateSpriteVisual()?;
        tint.SetRelativeSizeAdjustment(full)?;
        let pages = c.CreateContainerVisual()?;
        let page = Page::new(c, dev)?;
        pages.Children()?.InsertAtTop(&page.content)?;
        let hl_layer = c.CreateContainerVisual()?;
        let hl = c.CreateSpriteVisual()?;
        hl.SetOpacity(0.0)?;
        let hl_geo = c.CreateRoundedRectangleGeometry()?;
        hl.SetClip(&c.CreateGeometricClipWithGeometry(&hl_geo)?)?;
        // The clip follows the highlight's (animated) size.
        let follow = c.CreateExpressionAnimationWithExpression(&HSTRING::from("hl.Size"))?;
        follow.SetReferenceParameter(&HSTRING::from("hl"), &hl)?;
        hl_geo.StartAnimation(&HSTRING::from("Size"), &follow)?;
        hl_layer.Children()?.InsertAtTop(&hl)?;
        let kids = island.Children()?;
        kids.InsertAtTop(&backdrop)?;
        kids.InsertAtTop(&tint)?;
        kids.InsertAtTop(&pages)?;
        kids.InsertAtTop(&hl_layer)?;
        let rim = Rim::new(c, &geometry)?;
        kids.InsertAtTop(&rim.visual)?;
        let lens = Lens::new(c)?;
        kids.InsertAtTop(&lens.visual)?;
        for v in [backdrop.cast()?, lens.visual.cast()?] {
            liquid::lay_over(c, &v, &geometry)?;
        }
        // The scrollbar lies over the content, in the content's frame.
        let bar_layer = c.CreateContainerVisual()?;
        let bar = c.CreateSpriteVisual()?;
        bar.SetOpacity(0.0)?;
        let bar_geo = c.CreateRoundedRectangleGeometry()?;
        bar.SetClip(&c.CreateGeometricClipWithGeometry(&bar_geo)?)?;
        let follow_bar = c.CreateExpressionAnimationWithExpression(&HSTRING::from("bar.Size"))?;
        follow_bar.SetReferenceParameter(&HSTRING::from("bar"), &bar)?;
        bar_geo.StartAnimation(&HSTRING::from("Size"), &follow_bar)?;
        bar_layer.Children()?.InsertAtTop(&bar)?;
        kids.InsertAtTop(&bar_layer)?;

        // Keep the content where the island is going while the island's
        // offset animates, so the clip reveals/hides it instead of sliding it.
        let shoulders = Shoulders::new(c, &dev.d2d_factory, &root, &island)?;
        let anchor = c.CreatePropertySet()?;
        anchor.InsertVector3(&HSTRING::from("at"), Vector3::default())?;
        let pin = pinned(c, &island, &anchor)?;
        page.content.StartAnimation(&HSTRING::from("Offset"), &pin)?;
        hl_layer.StartAnimation(&HSTRING::from("Offset"), &pin)?;
        bar_layer.StartAnimation(&HSTRING::from("Offset"), &pin)?;

        Ok(Self {
            stage: None,
            _target: None,
            dev: dev.clone(),
            shadow,
            shadow_dark: shade::strength(true),
            shadow_corner: 0.0,
            shadow_next: None,
            root,
            island,
            geometry,
            backdrop,
            tint,
            pages,
            page,
            opens_from: (0.5, 0.0),
            hl,
            hl_geo,
            hl_on: false,
            hl_at: (RectF::default(), 0.0),
            hl_pressed: false,
            blooms: None,
            shines: None,
            pin,
            bar,
            bar_geo,
            seen: true,
            sunk: false,
            hwnd: hwnd.0 as isize,
            dev_compositor: c.clone(),
            shoulders,
            anchor,
            content_at: Vector3::default(),
            content_from_island: false,
            left_behind: false,
            snap_content: false,
            shape_size: ZERO,
            shape_at: ZERO,
            pressed: false,
            lifted: 0.0,
            shape: Shape { size: Track::new(ZERO), offset: Track::new(ZERO), clip_size: Track::new(ZERO), clip_offset: Track::new(ZERO), radius: Track::new(ZERO) },
            hl_offset: Track::new(ZERO),
            hl_size: Track::new(ZERO),
            slid: Cell::new(Track::new(ZERO)),
            rim,
            rim_light: glass::rim(true),
            lens,
            lens_corner: 1.0,
            liquid: None,
            hang: None,
            pace: 1.0,
            next: None,
            hopper: None,
        })
    }

    /// The content is drawn from the island's own corner and goes where the
    /// island goes (the notch, whose window has room for every size). Others
    /// draw from the window's corner.
    pub fn content_from_island(&mut self) {
        self.content_from_island = true;
    }

    /// The next `set_shape` moves the content to its new place at once, even
    /// when the shape shrinks. For new content (a popup) drawn for the new
    /// size: waiting for the shrink would show it at the old place first.
    pub fn snap_content_next_shape(&mut self) {
        self.snap_content = true;
    }

    /// The next `set_shape` springs there like this, and not as glass that grows or
    /// shrinks does: it goes on to a neighbour.
    pub fn goes(&mut self, way: Move) {
        self.next = Some(way);
    }

    /// Where the content's corner is in the window from now on.
    fn anchor_at(&mut self, at: Vector3) -> Result<()> {
        self.content_at = at;
        self.anchor.InsertVector3(&HSTRING::from("at"), at)
    }

    /// Makes its animations take `pace` times as long (1 is the usual).
    pub fn set_pace(&mut self, pace: f32) {
        self.pace = pace.clamp(0.25, 4.0);
        if let Some(h) = &mut self.hopper {
            h.set_pace(self.pace);
        }
    }

    /// How long `ms` really takes with its pace, for what waits for a fade.
    pub fn takes(&self, ms: i64) -> u32 {
        (spring::span_ms(ms as f32, self.pace).duration / 10_000) as u32
    }

    /// How long to wait before destroying a window closed with `come_out(_, false)` (ms).
    pub fn close_wait(&self) -> u32 {
        self.takes(close_out_ms(spring::motion()) + CLOSE_PAD_MS)
    }

    /// How long to wait before destroying a window closed with `retreat_to_drop` (ms).
    pub fn drop_wait(&self) -> u32 {
        self.takes(SEEN_OUT_MS + CLOSE_PAD_MS)
    }

    /// How long to wait before destroying a window closed with `pop(_, false)` (ms).
    pub fn pop_wait(&self) -> u32 {
        self.takes(pop_out_ms(spring::motion()) + CLOSE_PAD_MS)
    }

    /// The icons that hop. They lie over the glass and aren't cut off by it
    /// (only by the window), in the window's pixels, and go where the whole
    /// visual slides.
    pub fn hopper(&mut self) -> Result<&mut Hopper> {
        if self.hopper.is_none() {
            let mut h = Hopper::new(&self.dev_compositor, &self.root)?;
            h.set_pace(self.pace);
            self.hopper = Some(h);
        }
        self.hopper.as_mut().ok_or_else(windows::core::Error::empty)
    }

    pub fn set_theme(&mut self, t: &Theme) -> Result<()> {
        let c = &self.dev_compositor;
        let dark = glass::is_dark(t);
        self.rim_light = glass::rim(dark);
        self.rim.light(c, self.rim_light, self.hang)?;
        self.liquid = liquid::made_with(c, t).map(|l| (l, dark));
        self.shadow_dark = if self.liquid.is_some() { liquid::shadow(dark) } else { shade::strength(dark) };
        self.tie_shadow()?;
        self.wear_lens()?;
        let c = &self.dev_compositor;
        match t.backdrop {
            // Shoulders match the liquid glass backdrop and tint seamlessly.
            Backdrop::Glass if let Some((l, _)) = self.liquid => {
                let shades = liquid::shades(t, l);
                self.tint.SetBrush(&glass::tint(c, shades)?)?;
                self.shoulders.set_brushes(Some(&liquid::behind(c, dark)?), Some(shades))?;
            }
            // The desktop's picture, blurred once, whatever is behind.
            Backdrop::Glass if t.wall && let Some(stage) = &self.stage => {
                let shades = glass::shades(t.tint, dark);
                self.backdrop.SetBrush(&wall::brush(&self.dev, stage.place(), &[self.root.cast()?, self.island.cast()?, self.backdrop.cast()?])?)?;
                self.tint.SetBrush(&glass::tint(c, shades)?)?;
                // The two small corners are too far from being seen through.
                self.shoulders.set_brushes(None, Some(shades))?;
            }
            // No blur behind (transparency effects off, or Windows 10): show
            // the desktop through a denser tint instead.
            Backdrop::Glass if !super::blur_behind() => {
                let shades = glass::shades(super::glass_tint(t.tint, t.chosen), dark);
                self.backdrop.SetBrush(None::<&CompositionBrush>)?;
                self.tint.SetBrush(&glass::tint(c, shades)?)?;
                self.shoulders.set_brushes(None, Some(shades))?;
            }
            Backdrop::Glass => {
                let back = glass::behind(c, dark)?;
                let shades = glass::shades(t.tint, dark);
                self.backdrop.SetBrush(&back)?;
                self.tint.SetBrush(&glass::tint(c, shades)?)?;
                self.shoulders.set_brushes(Some(&back), Some(shades))?;
            }
            Backdrop::Solid => {
                let back: CompositionBrush = c.CreateColorBrushWithColor(color(t.tint))?.cast()?;
                self.backdrop.SetBrush(&back)?;
                self.tint.SetBrush(None::<&CompositionBrush>)?;
                self.shoulders.set_brushes(Some(&back), None)?;
            }
        }
        Ok(())
    }

    /// Pixels in a DIP, where it has a stage.
    fn scale(&self) -> f32 {
        self.stage.as_ref().map_or(1.0, Stage::scale)
    }

    /// The shadow goes where the glass goes, in formulas of it.
    fn tie_shadow(&self) -> Result<()> {
        if self.stage.is_none() {
            return self.shadow.SetIsVisible(false);
        }
        let picture = self.shadow.Brush().ok().and_then(|b| b.cast::<CompositionNineGridBrush>().ok());
        let of = picture.as_ref().map(|b| (b, self.shadow_corner));
        shade::follow(&self.dev_compositor, &self.shadow, &self.geometry, Some(&self.island.cast()?), of, self.shadow_dark, self.scale())
    }

    /// Its shadow for glass of this size, which is there at once or `moves` there.
    fn cast_shadow(&mut self, size: Vector2, radius: f32, moves: bool) -> Result<()> {
        // A lens for rounder corners has to wait for the room as well.
        self.lens_corner = liquid::corner((size.x, size.y), radius);
        if !moves || self.lens.corner().is_none_or(|worn| self.lens_corner < worn) {
            self.wear_lens()?;
        }
        if self.stage.is_none() {
            return Ok(());
        }
        // Glass hanging from the edge is one with it, and casts none.
        self.shadow.SetIsVisible(self.hang.is_none())?;
        let scale = self.scale();
        let want = shade::corner((size.x, size.y), radius, scale);
        self.shadow_next = None;
        // The closed island as a line shows none either.
        if shade::is_thin((size.x, size.y), scale) {
            return Ok(());
        }
        let worn = if moves { shade::on_the_way(self.shadow_corner, want) } else { want };
        if worn != self.shadow_corner {
            self.wear_shadow(worn, scale)?;
        }
        // A rounder one that has got just as small there can stay.
        if (worn * shade::fits(worn, (size.x, size.y)) - want).abs() > 1.0 {
            self.shadow_next = Some(want);
        }
        Ok(())
    }

    fn wear_lens(&mut self) -> Result<()> {
        let Some((l, dark)) = self.liquid else { return self.lens.put_off(&self.rim) };
        let scale = self.scale();
        self.lens.wear(&self.dev, &self.backdrop, &self.rim, self.lens_corner, scale, l, dark)
    }

    fn wear_shadow(&mut self, corner: f32, scale: f32) -> Result<()> {
        self.shadow_corner = corner;
        self.shadow.SetBrush(&shade::brush(&self.dev, corner, scale)?)?;
        self.tie_shadow()
    }

    /// The glass has arrived: a lens for rounder corners has room now, and the shadow
    /// gets the corner that belongs here.
    pub fn arrived(&mut self) -> Result<()> {
        let scale = self.scale();
        self.wear_lens()?;
        self.shadow_next.take().map_or(Ok(()), |c| self.wear_shadow(c, scale))
    }

    /// Shows or hides the whole island (fullscreen apps, tray "Pause").
    pub fn set_visible(&self, visible: bool) -> Result<()> {
        self.root.SetIsVisible(visible)
    }

    pub fn is_seen(&self) -> bool {
        self.seen
    }

    /// Fades the whole island out or in; its window stays, so the pointer can
    /// still call it. Without `animate`, at once.
    pub fn set_seen(&mut self, seen: bool, animate: bool) -> Result<()> {
        if seen == self.seen {
            return Ok(());
        }
        self.seen = seen;
        if seen {
            self.surface_again()?;
        }
        // Coming back is quick: a popup or the open island is on its way.
        let ms = if !animate { 1 } else if seen { SEEN_IN_MS } else { SEEN_OUT_MS };
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(&self.dev_compositor, self.pace, if seen { 1.0 } else { 0.0 }, ms)?)
    }

    /// Sets the island's size, its offset inside the window and its corner
    /// radius (all physical pixels). An island that `hang`s from an edge has
    /// square corners on that edge (flush with the screen) and, with
    /// `shoulder` > 0, curved shoulders at both ends of the body there.
    /// With `animate`, the compositor springs to the new values and
    /// `WM_APP_ANIM_DONE` is posted when it settles.
    pub fn set_shape(&mut self, size: Vector2, offset: Vector2, radius: f32, hang: Option<Edge>, shoulder: f32, animate: bool) -> Result<()> {
        let r = Vector2 { x: radius, y: radius };
        let off3 = Vector3 { x: offset.x, y: offset.y, z: 0.0 };
        let (geo_off, geo_size) = body_clip(hang, size, radius, shoulder);
        let sh = if hang.is_some() { shoulder } else { 0.0 };
        self.shoulders.set_size(hang.unwrap_or(Edge::Top), sh)?;
        let snap = std::mem::take(&mut self.snap_content);
        if self.content_from_island {
            let shrinks = animate && !snap && size.x * size.y < self.shape_size.x * self.shape_size.y;
            self.left_behind = shrinks;
            if !shrinks {
                self.anchor_at(off3)?;
            }
        }
        let way = self.next.take().unwrap_or(grows_or_shrinks(self.shape_size, size));
        self.shape_size = size;
        self.shape_at = offset;
        let c = &self.dev_compositor;
        self.hang = hang;
        self.rim.light(c, self.rim_light, hang)?;
        self.cast_shadow(geo_size, radius, animate)?;
        let c = &self.dev_compositor;
        let s = &mut self.shape;
        if !animate {
            for (track, at) in [(&mut s.size, size), (&mut s.offset, offset), (&mut s.clip_size, geo_size), (&mut s.clip_offset, geo_off), (&mut s.radius, r)] {
                track.put(at);
            }
            self.island.SetSize(size)?;
            self.island.SetOffset(off3)?;
            self.geometry.SetSize(geo_size)?;
            self.geometry.SetOffset(geo_off)?;
            self.geometry.SetCornerRadius(r)?;
            self.island.StartAnimation(&HSTRING::from("Size"), &at_once2(c, size)?)?;
            self.island.StartAnimation(&HSTRING::from("Offset"), &at_once3(c, off3)?)?;
            self.geometry.StartAnimation(&HSTRING::from("Size"), &at_once2(c, geo_size)?)?;
            self.geometry.StartAnimation(&HSTRING::from("Offset"), &at_once2(c, geo_off)?)?;
            return self.geometry.StartAnimation(&HSTRING::from("CornerRadius"), &at_once2(c, r)?);
        }

        let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        // One spring for all of it: no part can lag behind another.
        let (on, now) = (spring::spring(way, self.pace), Instant::now());
        s.size.go2(&self.island, "Size", size, on, now)?;
        s.offset.go3(&self.island, "Offset", offset, on, now)?;
        s.clip_size.go2(&self.geometry, "Size", geo_size, on, now)?;
        s.clip_offset.go2(&self.geometry, "Offset", geo_off, on, now)?;
        s.radius.go2(&self.geometry, "CornerRadius", r, on, now)?;
        batch.End()?;

        let hwnd = self.hwnd;
        batch.Completed(&TypedEventHandler::new(move |_, _| {
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0));
            }
            Ok(())
        }))?;
        Ok(())
    }

    /// Moves the hover highlight to `r` (physical px, window coordinates),
    /// gliding there with the island's spring if it is already showing;
    /// `None` fades it out.
    pub fn set_highlight(&mut self, r: Option<RectF>, radius: f32, col: Rgba) -> Result<()> {
        self.highlight(r, radius, col, Some(Move::Follow), HIGHLIGHT_FADE_MS)
    }

    /// As `set_highlight`, but it jumps to its new place at once instead of
    /// gliding: a menu's row keeps up with a pointer run down its lines.
    pub fn set_highlight_now(&mut self, r: Option<RectF>, radius: f32, col: Rgba) -> Result<()> {
        self.highlight(r, radius, col, None, HIGHLIGHT_FADE_MS)
    }

    /// The highlight under the pointer in the open island: it appears where
    /// the pointer is, and only with `glide` comes over from where it was (a
    /// neighbour, see `ui::hover::neighbours`). Without `animate` (Windows' own
    /// animation switch is off) it also appears and goes at once.
    pub fn set_hover(&mut self, r: Option<RectF>, radius: f32, col: Rgba, glide: bool, animate: bool) -> Result<()> {
        let way = (glide && animate).then_some(Move::Feedback);
        self.highlight(r, radius, col, way, if animate { HIGHLIGHT_FADE_MS } else { 1 })
    }

    /// The button is down at `at` (in the highlight's frame): the light under
    /// the pointer gives way, and a round light spreads from there. Does
    /// nothing where nothing is lit.
    pub fn press(&mut self, at: (f32, f32), scale: f32, light: Rgba) -> Result<()> {
        if !self.hl_on || spring::still() {
            return Ok(());
        }
        self.hl_pressed = true;
        self.squeeze(SQUEEZE * scale, Move::Feedback)?;
        if self.blooms.is_none() {
            let b = Blooms::new(&self.dev_compositor)?;
            // Over the other light, and under the rim.
            self.island.Children()?.InsertBelow(&b.layer, &self.rim.visual)?;
            b.layer.StartAnimation(&HSTRING::from("Offset"), &self.pin)?;
            self.blooms = Some(b);
        }
        let time = spring::span(spring::motion().bloom(), self.pace);
        let (r, radius) = self.hl_at;
        match &mut self.blooms {
            Some(b) => b.spread(r, radius, at, light, time),
            None => Ok(()),
        }
    }

    /// Lights on the glass, behind all that is drawn; in the window's pixels.
    pub fn shines(&mut self) -> Result<&mut Shines> {
        if self.shines.is_none() {
            let new = Shines::new(&self.dev_compositor)?;
            self.island.Children()?.InsertBelow(&new.layer, &self.pages)?;
            new.layer.StartAnimation(&HSTRING::from("Offset"), &self.pin)?;
            self.shines = Some(new);
        }
        self.shines.as_mut().ok_or_else(windows::core::Error::empty)
    }

    /// The button is let go: the light springs back.
    pub fn release(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.hl_pressed) || !self.hl_on {
            return Ok(());
        }
        self.squeeze(0.0, Move::Bounce)
    }

    fn squeeze(&mut self, by: f32, way: Move) -> Result<()> {
        let r = self.hl_at.0.inset(by);
        let (on, now) = (spring::spring(way, self.pace), Instant::now());
        self.hl_offset.go3(&self.hl, "Offset", Vector2 { x: r.x, y: r.y }, on, now)?;
        self.hl_size.go2(&self.hl, "Size", Vector2 { x: r.w, y: r.h }, on, now)
    }

    /// The closed island gives way a little under the button, and springs back
    /// once it is let go.
    pub fn give_way(&mut self, down: bool) -> Result<()> {
        if std::mem::replace(&mut self.pressed, down) == down {
            return Ok(());
        }
        // One that hangs from the edge stays on it.
        let mid = if self.hang.is_some() { 0.0 } else { self.shape_size.y / 2.0 };
        self.root.SetCenterPoint(Vector3 { x: self.shape_at.x + self.shape_size.x / 2.0, y: self.shape_at.y + mid, z: 0.0 })?;
        let (to, way) = if down { (GIVES_WAY, Move::Feedback) } else { (1.0, Move::Bounce) };
        spring::scale(&self.root, to, spring::spring(way, self.pace))
    }

    /// Something has landed on the closed island: it gives way at once, and springs
    /// back.
    pub fn nudge(&mut self) -> Result<()> {
        if self.pressed || spring::still() {
            return Ok(());
        }
        let mid = if self.hang.is_some() { 0.0 } else { self.shape_size.y / 2.0 };
        self.root.SetCenterPoint(Vector3 { x: self.shape_at.x + self.shape_size.x / 2.0, y: self.shape_at.y + mid, z: 0.0 })?;
        spring::scale_from(&self.root, Some(GIVES_WAY), 1.0, spring::spring(Move::Bounce, self.pace))
    }

    /// The closed island comes `by` px towards the pointer; 0 to lie down
    /// again. Whether that is new.
    pub fn lift(&mut self, by: f32, way: Move) -> Result<bool> {
        if self.lifted == by {
            return Ok(false);
        }
        self.lifted = by;
        let mut slid = self.slid.get();
        slid.go3(&self.root, "Offset", Vector2 { x: 0.0, y: by }, spring::spring(way, self.pace), Instant::now())?;
        self.slid.set(slid);
        Ok(true)
    }

    /// How far it has come towards the pointer (px).
    pub fn lifted(&self) -> f32 {
        self.lifted
    }

    /// Moves the active-tab indicator dot to `r` (physical px, from the
    /// content's corner), or hides it. With `animate` it springs there, as the
    /// light under the pointer does, and on its way it is up to `stretch_w` long.
    /// Turned on quickly with the wheel it goes on from where it is.
    /// One already there, or on its way, is left alone: the tab is redrawn for
    /// other reasons while the dot slides.
    pub fn set_tab_dot(&self, r: Option<RectF>, radius: f32, stretch_w: f32, col: Rgba, animate: bool) -> Result<()> {
        let before = self.page.tab_dot_at.replace(r.map(|r| (r, col)));
        let Some(r) = r else {
            return if before.is_some() { self.page.tab_dot.SetIsVisible(false) } else { Ok(()) };
        };
        if before == Some((r, col)) {
            return Ok(());
        }
        // One that wasn't shown has nowhere to slide from.
        let animate = animate && before.is_some();
        let c = &self.dev_compositor;
        let off = Vector3 { x: r.x + r.w / 2.0, y: r.y, z: 0.0 };
        let size = Vector2 { x: r.w, y: r.h };
        let rest_r = Vector2 { x: radius, y: radius };
        self.page.tab_dot.SetBrush(&c.CreateColorBrushWithColor(color(col))?)?;
        self.page.tab_dot.SetIsVisible(true)?;
        if animate {
            let s = spring::spring(Move::Follow, self.pace);
            let mut way = self.page.tab_dot_way.get();
            way.go3(&self.page.tab_dot, "Offset", Vector2 { x: off.x, y: off.y }, s, Instant::now())?;
            self.page.tab_dot_way.set(way);
            // Pushed off this fast, a spring gets that far before it turns back.
            let push = (stretch_w - r.w) * s.omega * std::f32::consts::E;
            self.page.tab_dot_geo.SetCornerRadius(rest_r)?;
            spring::push1(&self.page.tab_dot, "Size.X", r.w, push, s)
        } else {
            self.page.tab_dot_way.set(Track::new(Vector2 { x: off.x, y: off.y }));
            self.page.tab_dot.SetOffset(off)?;
            self.page.tab_dot.SetSize(size)?;
            self.page.tab_dot_geo.SetCornerRadius(rest_r)?;
            self.page.tab_dot.StartAnimation(&HSTRING::from("Offset"), &at_once3(c, off)?)?;
            self.page.tab_dot.StartAnimation(&HSTRING::from("Size"), &at_once2(c, size)?)?;
            self.page.tab_dot_geo.StartAnimation(&HSTRING::from("CornerRadius"), &at_once2(c, rest_r)?)
        }
    }

    /// Puts the scrollbar's thumb at `r` (physical px, from the content's
    /// corner), or hides it. With `wake` it shows at once and fades out again
    /// a moment later; without, it keeps what it is doing. The compositor
    /// does the fading, so the app has no timer for it.
    pub fn set_scrollbar(&self, r: Option<RectF>, radius: f32, col: Rgba, wake: bool, animate: bool) -> Result<()> {
        let c = &self.dev_compositor;
        let opacity = HSTRING::from("Opacity");
        let Some(r) = r else {
            return self.bar.StartAnimation(&opacity, &fade(c, self.pace, 0.0, if animate { HIGHLIGHT_FADE_MS } else { 1 })?);
        };
        let off = Vector3 { x: r.x, y: r.y, z: 0.0 };
        let size = Vector2 { x: r.w, y: r.h };
        self.bar.SetBrush(&c.CreateColorBrushWithColor(color(col))?)?;
        self.bar_geo.SetCornerRadius(Vector2 { x: radius, y: radius })?;
        self.bar.SetOffset(off)?;
        self.bar.SetSize(size)?;
        self.bar.StartAnimation(&HSTRING::from("Offset"), &at_once3(c, off)?)?;
        self.bar.StartAnimation(&HSTRING::from("Size"), &at_once2(c, size)?)?;
        if wake {
            // Fully there for a while, then gone.
            let ms = if animate { 1300 } else { 600 };
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, 1.0)?;
            a.InsertKeyFrame(if animate { 0.7 } else { 0.999 }, 1.0)?;
            a.InsertKeyFrame(1.0, 0.0)?;
            a.SetDuration(TimeSpan { duration: ms * 10_000 })?;
            self.bar.StartAnimation(&opacity, &a)?;
        }
        Ok(())
    }

    /// Without `way` it is where it belongs at once.
    fn highlight(&mut self, r: Option<RectF>, radius: f32, col: Rgba, way: Option<Move>, fade_ms: i64) -> Result<()> {
        let c = &self.dev_compositor;
        let Some(r) = r else {
            if self.hl_on {
                self.hl_on = false;
                self.hl_pressed = false;
                self.hl.StartAnimation(&HSTRING::from("Opacity"), &fade(c, self.pace, 0.0, fade_ms)?)?;
            }
            return Ok(());
        };
        self.hl.SetBrush(&c.CreateColorBrushWithColor(color(col))?)?;
        self.hl_geo.SetCornerRadius(Vector2 { x: radius, y: radius })?;
        self.hl_at = (r, radius);
        self.hl_pressed = false;
        let off = Vector3 { x: r.x, y: r.y, z: 0.0 };
        let size = Vector2 { x: r.w, y: r.h };
        let at = Vector2 { x: r.x, y: r.y };
        if let Some(way) = way.filter(|_| self.hl_on) {
            let (on, now) = (spring::spring(way, self.pace), Instant::now());
            self.hl_offset.go3(&self.hl, "Offset", at, on, now)?;
            self.hl_size.go2(&self.hl, "Size", size, on, now)?;
        } else {
            self.hl_offset.put(at);
            self.hl_size.put(size);
            self.hl.SetOffset(off)?;
            self.hl.SetSize(size)?;
            self.hl.StartAnimation(&HSTRING::from("Offset"), &at_once3(c, off)?)?;
            self.hl.StartAnimation(&HSTRING::from("Size"), &at_once2(c, size)?)?;
            if !self.hl_on {
                self.hl.StartAnimation(&HSTRING::from("Opacity"), &fade(c, self.pace, 1.0, fade_ms)?)?;
            }
            self.hl_on = true;
        }
        Ok(())
    }

    /// Springs the whole visual to `by` px from its place, fading to
    /// `opacity`. With `notify`, `WM_APP_ANIM_DONE` is posted when it
    /// settles.
    pub fn slide(&self, by: Vector2, opacity: f32, notify: bool) -> Result<()> {
        let c = &self.dev_compositor;
        let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        let way = if by != ZERO { Move::Sink } else { Move::Emerge(if self.hang.is_some() { SWING_HANGING } else { SWING_FLOATING }) };
        let mut slid = self.slid.get();
        slid.go3(&self.root, "Offset", by, spring::spring(way, self.pace), Instant::now())?;
        self.slid.set(slid);
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(c, self.pace, opacity, SLIDE_FADE_MS)?)?;
        batch.End()?;
        if notify {
            let hwnd = self.hwnd;
            batch.Completed(&TypedEventHandler::new(move |_, _| {
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }))?;
        }
        Ok(())
    }

    /// Shrinks the glass back into its button drop while fading content first
    /// and holding the glass visible until near the end of the shrink.
    pub fn retreat_to_drop(&mut self, size: Vector2, at: Vector2, radius: f32) -> Result<()> {
        self.set_shape(size, at, radius, None, 0.0, true)?;
        self.seen = false;
        let content_ms = spring::motion().content_out().as_millis() as i64;
        self.fade_content(0.0, content_ms, 0)?;
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade_out(&self.dev_compositor, self.pace, SEEN_OUT_MS)?)
    }

    /// Springs the whole visual in from `origin` (px, from the window's
    /// corner), growing and fading in; with `open` false, shrinks it back
    /// toward `origin` and fades it out.
    pub fn pop(&self, origin: Vector2, open: bool) -> Result<()> {
        let c = &self.dev_compositor;
        self.root.SetCenterPoint(Vector3 { x: origin.x, y: origin.y, z: 0.0 })?;
        if open {
            let a = c.CreateVector3KeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, Vector3 { x: POP_SCALE, y: POP_SCALE, z: 1.0 })?;
            a.InsertKeyFrameWithEasingFunction(1.0, Vector3 { x: 1.0, y: 1.0, z: 1.0 }, &ease(c)?)?;
            a.SetDuration(spring::span_ms(POP_IN_MS as f32, self.pace))?;
            self.root.SetOpacity(0.0)?;
            self.root.StartAnimation(&HSTRING::from("Scale"), &a)?;
            self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(c, self.pace, 1.0, POP_IN_MS)?)
        } else {
            let to = Vector3 { x: POP_OUT_SCALE, y: POP_OUT_SCALE, z: 1.0 };
            spring::send3(&self.root, "Scale", None, to, spring::spring(Move::Shrink, self.pace), std::time::Duration::ZERO)?;
            self.root.StartAnimation(&HSTRING::from("Opacity"), &fade_out(c, self.pace, pop_out_ms(spring::motion()))?)
        }
    }

    /// Not to be seen until it `comes_out`, while its window is shown already: an
    /// animation begun before that is over before anybody can see it.
    pub fn wait_inside(&self) -> Result<()> {
        self.root.StartAnimation(&HSTRING::from("Opacity"), &spring::at_once1(&self.dev_compositor, 0.0)?)?;
        self.page.content.StartAnimation(&HSTRING::from("Opacity"), &spring::at_once1(&self.dev_compositor, 0.0)?)
    }

    /// Springs out of the button at `origin` (px, from the window's corner), what
    /// is on it a moment later; with `out` false it shrinks smoothly back into it.
    pub fn come_out(&self, origin: Vector2, out: bool) -> Result<()> {
        let c = &self.dev_compositor;
        let even = |k: f32| Vector3 { x: k, y: k, z: 1.0 };
        self.root.SetCenterPoint(Vector3 { x: origin.x, y: origin.y, z: 0.0 })?;
        if !out {
            spring::send3(&self.root, "Scale", None, even(BACK_SCALE), spring::spring(Move::Shrink, self.pace), std::time::Duration::ZERO)?;
            return self.root.StartAnimation(&HSTRING::from("Opacity"), &fade_out(c, self.pace, close_out_ms(spring::motion()))?);
        }
        let on = spring::spring(Move::Emerge(OUT_SWING), self.pace);
        spring::send3(&self.root, "Scale", Some(even(OUT_SCALE)), even(1.0), on, std::time::Duration::ZERO)?;
        self.root.StartAnimation(&HSTRING::from("Opacity"), &fade(c, self.pace, 1.0, OUT_FADE_MS)?)?;
        self.fade_content(1.0, FADE_CONTENT_MS, OUT_CONTENT_AFTER_MS)?;
        // The same point, as the content counts.
        self.page.content.SetCenterPoint(Vector3 { x: origin.x - self.content_at.x, y: origin.y - self.content_at.y, z: 0.0 })?;
        self.zoom_in(&self.page.content, OUT_CONTENT_SCALE, OUT_CONTENT_AFTER_MS)
    }

    /// Sets the content layer's opacity at once (stops any running fade).
    pub fn set_content_opacity(&self, v: f32) -> Result<()> {
        self.page.content.StopAnimation(&HSTRING::from("Opacity"))?;
        self.page.content.SetOpacity(v)
    }

    /// Fades the content layer to `to` over `duration_ms`, after `delay_ms`
    /// (both at its pace).
    pub fn fade_content(&self, to: f32, duration_ms: i64, delay_ms: i64) -> Result<()> {
        let a = self.dev_compositor.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(1.0, to)?;
        a.SetDuration(spring::span_ms(duration_ms as f32, self.pace))?;
        if delay_ms > 0 {
            a.SetDelayTime(spring::span_ms(delay_ms as f32, self.pace))?;
        }
        self.page.content.StartAnimation(&HSTRING::from("Opacity"), &a)
    }

    /// Up to its own size from `from`, for as long as Smooth's pages take: three
    /// times as long as they fade.
    fn zoom_in(&self, v: &impl Interface, from: f32, delay_ms: i64) -> Result<()> {
        let v: windows::UI::Composition::Visual = v.cast()?;
        let c = &self.dev_compositor;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrame(0.0, from)?;
        a.InsertKeyFrameWithEasingFunction(1.0, 1.0, &ease(c)?)?;
        a.SetDuration(spring::span(spring::motion().content_in() * 3, self.pace))?;
        if delay_ms > 0 && !spring::still() {
            a.SetDelayTime(spring::span_ms(delay_ms as f32, self.pace))?;
            a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
        }
        ["Scale.X", "Scale.Y"].iter().try_for_each(|side| v.StartAnimation(&HSTRING::from(*side), &a))
    }

    /// The bars stand as high as the sound is (0..=1 each).
    pub fn set_bar_levels(&mut self, levels: &[f32; BARS]) -> Result<()> {
        match &mut self.page.bars {
            Some(w) => w.heard(levels),
            None => Ok(()),
        }
    }

    /// Shows the bars at `r` (px, from the content's corner), in `col`; `None`
    /// takes them away. `way`: what they do there.
    pub fn set_bars(&mut self, place: Option<(RectF, Rgba)>, way: Bars) -> Result<()> {
        // Not while the old content fades out: they'd be at its place.
        let Some((r, col)) = place.filter(|_| !self.left_behind) else {
            self.page.bars_was = None;
            return match self.page.bars.take() {
                Some(mut w) => w.stop().and_then(|()| self.page.content.Children()?.Remove(&w.visual)),
                None => Ok(()),
            };
        };
        if self.page.bars.as_ref().is_some_and(|w| w.size() != (r.w, r.h))
            && let Some(w) = self.page.bars.take()
        {
            self.page.bars_was = Some(w.handoff());
            self.page.content.Children()?.Remove(&w.visual)?;
        }
        let fresh = self.page.bars.is_none();
        if fresh {
            let w = Wave::with_brush(&self.dev_compositor, (r.w, r.h), self.page.bars_was.take())?;
            self.page.content.Children()?.InsertAtTop(&w.visual)?;
            self.page.bars = Some(w);
        }
        let Some(w) = &mut self.page.bars else { return Ok(()) };
        w.visual.SetOffset(Vector3 { x: r.x, y: r.y, z: 0.0 })?;
        w.colour(col, self.pace)?;
        match way {
            Bars::Rest => w.rest(),
            // Until the first sound is heard they look alive too.
            Bars::Heard if !fresh && !w.rests() => Ok(()),
            Bars::Heard | Bars::Alone => w.alone(),
        }
    }

    /// Shows a line of text passing by at `r` (px, from the content's corner),
    /// from the drawing `picture` (see `Lap`), instead of the one before;
    /// `None` takes it away.
    pub fn set_marquee(&mut self, line: Option<(&CompositionDrawingSurface, Lap, RectF)>, scale: f32) -> Result<()> {
        if let Some(m) = self.page.marquee.take() {
            self.page.content.Children()?.Remove(&m.visual)?;
        }
        if let Some((picture, lap, r)) = line {
            let m = Marquee::new(&self.dev_compositor, picture, lap, r, scale)?;
            self.page.content.Children()?.InsertAtTop(&m.visual)?;
            self.page.marquee = Some(m);
        }
        Ok(())
    }

    /// Resizes the content drawing surface (physical pixels) and the visual showing it.
    pub fn resize_content(&mut self, dev: &RenderDevice, w: f32, h: f32) -> Result<()> {
        self.clear_leaving()?;
        self.page.resize(dev, w, h)
    }

    /// Takes away the pages that still go out, so that tabs turned quickly never pile
    /// up. They are looked for where they are: a list of them would keep the last
    /// one's pictures, and the device they were drawn with, until the next turn.
    fn clear_leaving(&self) -> Result<()> {
        let kids = self.pages.Children()?;
        let here: windows::UI::Composition::Visual = self.page.content.cast()?;
        let old: Vec<_> = (&kids).into_iter().filter(|v| *v != here).collect();
        old.iter().try_for_each(|v| kids.Remove(v))
    }

    pub fn content_surface(&self) -> &CompositionDrawingSurface {
        &self.page.surface
    }
}

/// What stands on the island besides its drawing, and how one drawing takes the
/// place of another.
impl IslandVisual {
    /// Something else comes in the place of what is there: draw it on
    /// `content_surface` right after this, `w` by `h` px. What was there goes out
    /// where it stands, within `content_out()`; from half of that on the new page
    /// comes in and opens from a little smaller. Call it before `set_shape` when
    /// the shape changes too: the new page is then at its new place at once, and
    /// the old one stays at its own.
    pub fn turn_page(&mut self, dev: &RenderDevice, w: f32, h: f32) -> Result<()> {
        self.turn(dev, w, h, 0.0, 0.0)
    }

    /// The same below the upper `keep` px, which both pages have alike (the row
    /// of tabs): that part is simply there. With non-zero `slide_px`, the new
    /// body slides in horizontally from `slide_px` to `0` while fading in.
    pub fn turn_page_below(&mut self, dev: &RenderDevice, keep: f32, w: f32, h: f32, slide_px: f32) -> Result<()> {
        self.turn(dev, w, h, keep, slide_px)
    }

    /// Which point of the glass new pages open from, 0 to 1 across and down: the
    /// one that stays put while it grows. At first the middle of its upper edge.
    pub fn opens_from(&mut self, x: f32, y: f32) {
        self.opens_from = (x, y);
    }

    fn turn(&mut self, dev: &RenderDevice, w: f32, h: f32, keep: f32, slide_px: f32) -> Result<()> {
        self.clear_leaving()?;
        let c = self.dev_compositor.clone();
        let mut next = Page::new(&c, dev)?;
        next.resize(dev, w, h)?;
        self.page.retire(&mut next)?;
        // Freeze any still-running entrance on the outgoing body so it only fades out in place.
        let _ = self.page.body.StopAnimation(&HSTRING::from("Opacity"));
        let _ = self.page.body.StopAnimation(&HSTRING::from("Offset"));
        // The old page stays where it is, wherever the island goes meanwhile.
        let stays = c.CreatePropertySet()?;
        stays.InsertVector3(&HSTRING::from("at"), self.content_at)?;
        self.page.content.StartAnimation(&HSTRING::from("Offset"), &pinned(&c, &self.island, &stays)?)?;
        next.content.StartAnimation(&HSTRING::from("Offset"), &self.pin)?;
        self.pages.Children()?.InsertAtTop(&next.content)?;
        if keep > 0.0 {
            self.page.behead(keep)?;
            next.split(keep)?;
            self.page.hand_over_dot(&mut next)?;
        }
        let old = std::mem::replace(&mut self.page, next);
        self.left_behind = false;
        self.snap_content = self.content_from_island;
        let m = spring::motion();
        marks::leave(&c, &self.pages, &old.content, m.content_out(), self.pace)?;
        if m.content_in().is_zero() {
            return Ok(());
        }
        let comes = if keep > 0.0 { &self.page.body } else { &self.page.content };
        let ms = |t: std::time::Duration| t.as_secs_f32() * 1000.0 * self.pace;
        let delay = m.content_out().mul_f32(self.pace / 2.0);
        comes.StartAnimation(&HSTRING::from("Opacity"), &fades::fade(&c, Some(0.0), 1.0, ms(m.content_in()), ms(m.content_out()) / 2.0)?)?;
        if keep > 0.0 && slide_px.abs() > 0.01 {
            // Slide body alone (content.Offset is owned by `pin`); skip scale zoom to keep text crisp.
            spring::send3(
                &self.page.body,
                "Offset",
                Some(Vector3 { x: slide_px, y: 0.0, z: 0.0 }),
                Vector3::default(),
                spring::spring(Move::Follow, self.pace),
                delay,
            )
        } else {
            let middle = (w * self.opens_from.0, keep + (h - keep) * self.opens_from.1);
            page::opens(comes, OPEN_SCALE, middle, spring::span(m.content_in() * 3, self.pace))
        }
    }

    /// Selection frame stroke width in physical pixels.
    fn ring_line(&self) -> f32 {
        (marks::RING * self.scale()).max(1.0)
    }

    /// The frame around what is chosen: at this place (px, from the content's
    /// corner) with these corners. It glides there from where it was, also from
    /// the page before; `None` takes it away.
    pub fn set_ring(&mut self, at: Framed, colour: Rgba) -> Result<()> {
        let line = self.ring_line();
        self.page.set_ring(at, colour, line, self.pace)
    }

    /// The same around where the keyboard is.
    pub fn set_focus(&mut self, at: Framed, colour: Rgba) -> Result<()> {
        let line = self.ring_line();
        self.page.set_focus(at, colour, line, self.pace)
    }

    /// The blinking line in the box that is typed in (px, from the content's
    /// corner): `r` says where and how high.
    pub fn set_caret(&mut self, r: Option<RectF>, colour: Rgba) -> Result<()> {
        let scale = self.scale();
        self.page.set_caret(r, colour, scale)
    }

    /// The switches of the drawing (px, from the content's corner), and whether
    /// each is on (`Painter::take_switches`). Tell it with each drawing: one that
    /// was flipped springs over.
    pub fn set_switches(&mut self, all: &[(RectF, bool)], t: &Theme) -> Result<()> {
        let scale = self.scale();
        self.page.set_switches(all, t, scale, self.pace)
    }

    /// The part of the drawing in `view` (px, from the content's corner) scrolls,
    /// and fades out at an end that has more: `before` px above what shows,
    /// `after` px below. Tell it with each drawing. `None`: nothing scrolls.
    /// Not for what lies on a card, which would fade with it.
    pub fn soft_ends(&mut self, view: Option<(RectF, f32, f32)>) -> Result<()> {
        let soft = marks::SOFT * self.scale();
        self.page.soft_ends(view, soft)
    }

    /// A list on this page, which scrolls by itself. `scale`: pixels in a DIP.
    /// It goes with the page when that is turned.
    pub fn list(&self, dev: &RenderDevice, scale: f32) -> Result<List> {
        List::new(dev, &self.page.body, &self.page.paper, scale, self.pace)
    }

    /// It comes over the upper edge of the screen to where it belongs, from under
    /// a pointer at `from` (px in the window) or the middle. On its way out, it
    /// just turns around. With `notify`, `WM_APP_ANIM_DONE` is posted when it is
    /// there.
    pub fn emerge(&mut self, from: Option<f32>, notify: bool) -> Result<()> {
        let (at, scale) = (self.glass_at(), self.scale());
        let x = from.unwrap_or(at.x + at.w / 2.0);
        let away = std::mem::take(&mut self.sunk);
        self.seen = true;
        self.lifted = 0.0;
        let on = spring::spring(Move::Emerge(segments::nearness(segments::far(at, x, scale))), self.pace);
        let (pull, small) = segments::sets_out(at, x, scale);
        self.over_the_edge(notify, |v, c, slid| {
            if away {
                slid.put(Vector2 { x: pull, y: -segments::AWAY * scale });
            }
            slid.go3(&v.root, "Offset", ZERO, on, Instant::now())?;
            spring::scale_from(&v.root, away.then_some(small), 1.0, on)?;
            let ms = spring::motion().content_out().as_secs_f32() * 1000.0;
            v.root.StartAnimation(&HSTRING::from("Opacity"), &fades::fade(c, away.then_some(0.0), 1.0, ms * v.pace, 0.0)?)
        })
    }

    /// It isn't on the screen, and is to come over the edge next time (`emerge`).
    pub fn tuck(&mut self) {
        self.sunk = true;
        self.seen = false;
    }

    /// It goes back over it, and is out of sight until `emerge`.
    pub fn sink(&mut self, from: Option<f32>, notify: bool) -> Result<()> {
        let (at, scale) = (self.glass_at(), self.scale());
        let x = from.unwrap_or(at.x + at.w / 2.0);
        self.sunk = true;
        self.seen = false;
        let on = spring::spring(Move::Sink, self.pace);
        let to = Vector2 { x: segments::pull(at, x, scale) * segments::PULL_LEAVING, y: -segments::AWAY * scale };
        self.over_the_edge(notify, |v, c, slid| {
            slid.go3(&v.root, "Offset", to, on, Instant::now())?;
            spring::scale(&v.root, segments::SMALL_LEAVING, on)?;
            let ms = spring::motion().popover().as_secs_f32() * 1000.0;
            v.root.StartAnimation(&HSTRING::from("Opacity"), &fades::fade(c, None, 0.0, ms * v.pace, 0.0)?)
        })
    }

    fn glass_at(&self) -> RectF {
        RectF { x: self.shape_at.x, y: self.shape_at.y, w: self.shape_size.x, h: self.shape_size.y }
    }

    fn over_the_edge(&mut self, notify: bool, moves: impl FnOnce(&Self, &windows::UI::Composition::Compositor, &mut Track) -> Result<()>) -> Result<()> {
        let c = self.dev_compositor.clone();
        let at = self.glass_at();
        self.root.SetCenterPoint(Vector3 { x: at.x + at.w / 2.0, y: at.y + at.h / 2.0, z: 0.0 })?;
        let batch = c.CreateScopedBatch(CompositionBatchTypes::Animation)?;
        let mut slid = self.slid.get();
        let moved = moves(self, &c, &mut slid);
        self.slid.set(slid);
        batch.End()?;
        if notify {
            let hwnd = self.hwnd;
            batch.Completed(&TypedEventHandler::new(move |_, _| {
                unsafe {
                    let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_APP_ANIM_DONE, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }))?;
        }
        moved
    }

    /// It was over the edge and is to be seen again without coming over it: it
    /// is in its place at once.
    fn surface_again(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.sunk) {
            return Ok(());
        }
        self.slid.set(Track::new(ZERO));
        self.lifted = 0.0;
        self.root.StartAnimation(&HSTRING::from("Offset"), &at_once3(&self.dev_compositor, Vector3::default())?)?;
        ["Scale.X", "Scale.Y"].iter().try_for_each(|side| self.root.StartAnimation(&HSTRING::from(*side), &spring::at_once1(&self.dev_compositor, 1.0)?))
    }
}

/// Keeps something at `anchor.at` in the window, wherever the island springs.
fn pinned(c: &windows::UI::Composition::Compositor, island: &ContainerVisual, anchor: &CompositionPropertySet) -> Result<ExpressionAnimation> {
    let pin = c.CreateExpressionAnimationWithExpression(&HSTRING::from("anchor.at - island.Offset"))?;
    pin.SetReferenceParameter(&HSTRING::from("island"), island)?;
    pin.SetReferenceParameter(&HSTRING::from("anchor"), anchor)?;
    Ok(pin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::RectI;
    use windows::core::Interface;

    const PAGE: (f32, f32) = (500.0, 300.0);

    /// Glass with Windows' own compositor, but in no window.
    fn nowhere() -> (RenderDevice, IslandVisual, windows::System::DispatcherQueueController) {
        let queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let v = IslandVisual::nowhere(&dev);
        (dev, v, queue)
    }

    fn order(v: &IslandVisual) -> Vec<windows::UI::Composition::Visual> {
        v.island.Children().unwrap().into_iter().collect()
    }

    #[test]
    fn the_light_under_the_pointer_lies_over_what_is_drawn() {
        let (_dev, mut v, _queue) = nowhere();
        v.set_hover(Some(RectF { x: 5.0, y: 5.0, w: 40.0, h: 20.0 }), 8.0, RED, false, true).unwrap();
        v.press((10.0, 10.0), 1.0, RED).unwrap();
        let all = order(&v);
        let at = |w: &windows::UI::Composition::Visual| all.iter().position(|x| x == w).unwrap();
        let (pages, light) = (at(&v.pages.cast().unwrap()), at(&v.hl.Parent().unwrap().cast().unwrap()));
        let (bloom, rim) = (at(&v.blooms.as_ref().unwrap().layer.cast().unwrap()), at(&v.rim.visual.cast().unwrap()));
        let (lens, bar) = (at(&v.lens.visual.cast().unwrap()), at(&v.bar.Parent().unwrap().cast().unwrap()));
        assert!(pages < light && light < bloom && bloom < rim && rim < lens && lens < bar, "{pages} {light} {bloom} {rim} {lens} {bar}");
        // But that of an app that was started lies behind its icon, on the glass.
        let behind = v.shines().unwrap().layer.clone().cast().unwrap();
        let all = order(&v);
        let at = |w: &windows::UI::Composition::Visual| all.iter().position(|x| x == w).unwrap();
        assert!(at(&v.tint.cast().unwrap()) < at(&behind) && at(&behind) < at(&v.pages.cast().unwrap()));
    }

    #[test]
    fn liquid_glass_keeps_its_lens_while_pages_turn() {
        let (dev, mut v, _queue) = nowhere();
        let (small, large) = (Vector2 { x: 200.0, y: 46.0 }, Vector2 { x: PAGE.0, y: PAGE.1 });
        v.set_shape(small, ZERO, 23.0, None, 0.0, false).unwrap();
        // As `set_theme` does where Windows lets one see what is behind.
        v.liquid = Some((Liquid { strength: 0.5, edge: true }, true));
        v.wear_lens().unwrap();
        let rims = |v: &IslandVisual| (v.lens.visual.IsVisible().unwrap(), v.rim.visual.IsVisible().unwrap());
        assert_eq!((v.lens.corner(), rims(&v)), (Some(23.0), (true, false)), "the lens in the place of the thin line");
        v.turn_page(&dev, large.x, large.y).unwrap();
        v.set_shape(large, ZERO, 28.0, None, 0.0, true).unwrap();
        assert_eq!(v.lens.corner(), Some(23.0), "rounder corners wait for their room");
        v.arrived().unwrap();
        assert_eq!(v.lens.corner(), Some(28.0));
        v.turn_page(&dev, small.x, small.y).unwrap();
        v.set_shape(small, ZERO, 23.0, None, 0.0, true).unwrap();
        assert_eq!(v.lens.corner(), Some(23.0), "smaller ones don't");
        v.liquid = None;
        v.wear_lens().unwrap();
        assert_eq!((v.lens.corner(), rims(&v)), (None, (false, true)));
    }

    #[test]
    fn a_page_goes_out_where_it_stands_while_the_next_one_comes_in() {
        let (dev, mut v, _queue) = nowhere();
        let (small, large) = (Vector2 { x: 200.0, y: 46.0 }, Vector2 { x: PAGE.0, y: PAGE.1 });
        v.set_shape(small, Vector2 { x: 150.0, y: 8.0 }, 23.0, None, 0.0, false).unwrap();
        v.set_ring(Some((RectF { x: 1.0, y: 2.0, w: 30.0, h: 10.0 }, 5.0)), RED).unwrap();
        let (first, surface) = (v.page.content.clone(), v.content_surface().clone());
        v.turn_page(&dev, large.x, large.y).unwrap();
        assert!(v.page.content != first && *v.content_surface() != surface, "something else to draw on");
        assert_eq!(v.pages.Children().unwrap().Count().unwrap(), 2, "both are there");
        assert_eq!(v.content_at, Vector3 { x: 150.0, y: 8.0, z: 0.0 });
        v.set_shape(large, Vector2 { x: 0.0, y: 8.0 }, 28.0, None, 0.0, true).unwrap();
        assert_eq!(v.content_at, Vector3 { x: 0.0, y: 8.0, z: 0.0 }, "at its new place at once");
        // Back again before the first has gone: also when it shrinks.
        v.turn_page(&dev, small.x, small.y).unwrap();
        v.set_shape(small, Vector2 { x: 150.0, y: 8.0 }, 23.0, None, 0.0, true).unwrap();
        assert!(!v.left_behind && v.content_at.x == 150.0);
        // The old ones are let go of once they are out.
        wait(400);
        assert_eq!(v.pages.Children().unwrap().Count().unwrap(), 1);
        assert_eq!(v.pages.Children().unwrap().First().unwrap().Current().unwrap(), v.page.content.cast().unwrap());
    }

    #[test]
    fn the_row_of_tabs_stays_while_the_page_below_it_turns() {
        let (dev, mut v, _queue) = nowhere();
        let dot = RectF { x: 40.0, y: 30.0, w: 4.0, h: 4.0 };
        v.set_tab_dot(Some(dot), 2.0, 14.0, RED, false).unwrap();
        let was = v.page.tab_dot.clone();
        v.turn_page_below(&dev, 40.0, PAGE.0, PAGE.1, 12.0).unwrap();
        assert!(v.page.tab_dot == was && v.page.tab_dot_at.get() == Some((dot, RED)), "the dot slides on from where it is");
        // The marks and a view with soft ends are the new page's.
        v.set_caret(Some(RectF { x: 3.0, y: 50.0, w: 2.0, h: 18.0 }), RED).unwrap();
        v.set_caret(None, RED).unwrap();
        v.set_focus(Some((RectF { x: 3.0, y: 50.0, w: 90.0, h: 18.0 }, 6.0)), RED).unwrap();
        v.set_focus(None, RED).unwrap();
        let view = RectF { x: 10.0, y: 60.0, w: 480.0, h: 200.0 };
        for (before, after) in [(0.0, 90.0), (40.0, 50.0)] {
            v.soft_ends(Some((view, before, after))).unwrap();
        }
        assert_eq!(v.page.paper.Children().unwrap().Count().unwrap(), 6, "the view, what is around it, and the whole one hidden");
        // Switches and lists lie over all of that, and come in with it.
        v.set_switches(&[(RectF { x: 400.0, y: 60.0, w: 42.0, h: 24.0 }, true)], &Theme::default()).unwrap();
        let mut list = v.list(&dev, 1.0).unwrap();
        list.lay(RectF { x: 10.0, y: 60.0, w: 300.0, h: 200.0 }, 900.0).unwrap();
        assert_eq!(v.page.body.Children().unwrap().Count().unwrap(), 3);
        assert_eq!(v.page.body.Children().unwrap().First().unwrap().Current().unwrap(), v.page.paper.cast().unwrap(), "at the bottom");
        v.soft_ends(None).unwrap();
        assert_eq!(v.page.paper.Children().unwrap().Count().unwrap(), 1);
    }

    #[test]
    fn rapid_tab_turns_never_stack_or_leave_old_pages_behind() {
        let (dev, mut v, _queue) = nowhere();
        let dot = RectF { x: 40.0, y: 30.0, w: 4.0, h: 4.0 };
        v.set_tab_dot(Some(dot), 2.0, 14.0, RED, false).unwrap();
        let dot_visual = v.page.tab_dot.clone();
        for step in 0..12 {
            let slide = if step % 3 == 0 { -12.0 } else { 12.0 };
            v.turn_page_below(&dev, 40.0, PAGE.0, PAGE.1, slide).unwrap();
            assert!(v.pages.Children().unwrap().Count().unwrap() <= 2, "step {step}: never more than outgoing + incoming");
            assert!(v.page.tab_dot == dot_visual, "tab dot stays across rapid turns");
        }
        wait(400);
        assert_eq!(v.pages.Children().unwrap().Count().unwrap(), 1, "all outgoing pages cleaned up");
        assert_eq!(v.pages.Children().unwrap().First().unwrap().Current().unwrap(), v.page.content.cast().unwrap());
    }

    /// How many hold on to it, besides the one that asks.
    fn held_by(o: &impl Interface) -> u32 {
        let all: windows::core::IUnknown = o.cast().unwrap();
        // One more and one less again, which says how many there are.
        let n = unsafe {
            (all.vtable().AddRef)(all.as_raw());
            (all.vtable().Release)(all.as_raw())
        };
        n - 2
    }

    /// The open island draws with a device of its own, which gives its memory back once
    /// the island is closed: a page that is kept would keep that too.
    #[test]
    fn a_page_that_went_out_is_kept_by_nobody() {
        let (dev, mut v, _queue) = nowhere();
        v.turn_page(&dev, PAGE.0, PAGE.1).unwrap();
        wait(400);
        let large = v.page.content.clone();
        assert!(held_by(&large) > 0, "it is there");
        v.turn_page(&dev, 200.0, 46.0).unwrap();
        assert!(held_by(&large) > 0, "it still goes out");
        wait(400);
        assert_eq!(held_by(&large), 0, "its pictures are gone too, not only out of sight");
    }

    #[test]
    fn close_out_and_pop_out_durations_follow_motion_and_are_zero_when_reduced() {
        use smooth_motion::{Motion, Speed, Style};
        let normal = Motion::default();
        assert_eq!((close_out_ms(normal), pop_out_ms(normal)), (220, 140));
        let calm = Motion { style: Style::Calm, ..normal };
        assert_eq!((close_out_ms(calm), pop_out_ms(calm)), (220, 140));
        let fast = Motion { speed: Speed::Snappy, ..normal };
        assert!(close_out_ms(fast) < close_out_ms(normal) && pop_out_ms(fast) < pop_out_ms(normal));
        let still = Motion { reduced: true, ..normal };
        assert_eq!((close_out_ms(still), pop_out_ms(still)), (0, 0));
    }

    #[test]
    fn bars_carry_their_brush_across_song_turns_and_reset_when_hidden() {
        let (dev, mut v, _queue) = nowhere();
        let at = RectF { x: 70.0, y: 8.0, w: 20.0, h: 14.0 };
        v.set_bars(Some((at, RED)), Bars::Alone).unwrap();
        let brush = v.page.bars.as_ref().unwrap().brush().clone();
        // Turning to the next song hands over the same live brush.
        v.turn_page(&dev, PAGE.0, PAGE.1).unwrap();
        v.set_bars(Some((at, Rgba(40, 140, 240, 255))), Bars::Alone).unwrap();
        assert!(v.page.bars.as_ref().unwrap().brush() == &brush, "song turn reuses the live brush");
        // Another immediate turn (back-to-back skip) keeps the same brush.
        v.turn_page(&dev, PAGE.0, PAGE.1).unwrap();
        v.set_bars(Some((at, Rgba(50, 200, 120, 255))), Bars::Alone).unwrap();
        assert!(v.page.bars.as_ref().unwrap().brush() == &brush, "consecutive skips keep the live brush");
        // Hiding the bars clears the handoff so a later wave starts fresh without stale colour.
        v.set_bars(None, Bars::Alone).unwrap();
        v.turn_page(&dev, PAGE.0, PAGE.1).unwrap();
        v.set_bars(Some((at, RED)), Bars::Alone).unwrap();
        assert!(v.page.bars.as_ref().unwrap().brush() != &brush, "hidden bars start with a fresh brush");
    }

    #[test]
    fn what_went_over_the_edge_comes_back_from_there_or_is_simply_there() {
        let (_dev, mut v, _queue) = nowhere();
        v.set_shape(Vector2 { x: 200.0, y: 46.0 }, Vector2 { x: 150.0, y: 8.0 }, 23.0, None, 0.0, false).unwrap();
        v.sink(None, false).unwrap();
        assert!(!v.is_seen() && v.sunk);
        wait(400);
        assert!(v.slid.get().value(Instant::now()).y < -70.0);
        v.emerge(Some(900.0), false).unwrap();
        let from = v.slid.get().value(Instant::now());
        assert!(from.x > 30.0 && from.y < -60.0, "from under the pointer: {from:?}");
        assert!(v.is_seen() && !v.sunk);
        v.sink(None, false).unwrap();
        v.set_seen(true, false).unwrap();
        assert_eq!(v.slid.get().value(Instant::now()), ZERO);
    }
    use std::time::{Duration, Instant};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    const W: i32 = 420;
    const H: i32 = 60;

    /// Lets the compositor work for `ms`.
    fn wait(ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The box around everything red in the window.
    fn red(at: RectI) -> Option<(i32, i32, i32, i32)> {
        let shot = crate::tools::capture::grab(at).unwrap();
        let mut b: Option<(i32, i32, i32, i32)> = None;
        for (k, p) in shot.px.chunks_exact(4).enumerate() {
            if p[2] > 200 && p[1] < 60 && p[0] < 60 {
                let (x, y) = (k as i32 % W, k as i32 / W);
                b = Some(b.map_or((x, y, x + 1, y + 1), |b| (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1))));
            }
        }
        b
    }

    /// A small black window with nothing in it, in the corner of the screen.
    struct Stage {
        dev: RenderDevice,
        hwnd: HWND,
        at: RectI,
        _queue: windows::System::DispatcherQueueController,
    }

    impl Stage {
        fn new() -> (Stage, IslandVisual) {
            let _queue = crate::ui_thread().unwrap();
            let dev = RenderDevice::new().unwrap();
            let at = RectI { left: 40, top: 200, right: 40 + W, bottom: 200 + H };
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
            let hwnd =
                unsafe { CreateWindowExW(ex, w!("Static"), w!("Halong test"), WS_POPUP, at.left, at.top, W, H, None, None, None, None).unwrap() };
            let mut v = IslandVisual::new(&dev, hwnd).unwrap();
            v.resize_content(&dev, W as f32, H as f32).unwrap();
            unsafe {
                SetWindowPos(hwnd, Some(HWND_TOPMOST), at.left, at.top, W, H, SWP_SHOWWINDOW | SWP_NOACTIVATE).unwrap();
            }
            (Stage { dev, hwnd, at, _queue }, v)
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }

    /// Where the memory goes that scrolling takes. Run:
    /// cargo test live_memory_of_scrolling -- --ignored --nocapture
    #[test]
    #[ignore = "measures memory, for a minute"]
    fn live_memory_of_scrolling() {
        use crate::render::device::tests::{graphics_mb, memory};
        use crate::ui::painter::{TextCache, TextStyle, draw_on};
        println!("at first: {}", memory());
        let (stage, mut v) = Stage::new();
        println!("device: {}", memory());
        v.resize_content(&stage.dev, 1400.0, 620.0).unwrap();
        let (cache, theme) = (TextCache::default(), Theme::default());
        let draw = |from: usize, n: usize, what: u32| {
            for f in from..from + n {
                draw_on(v.content_surface(), &stage.dev.dwrite, &cache, &theme, 2.0, |p| {
                    for k in 0..14 {
                        let y = k as f32 * 22.0 - (f % 97) as f32 * 0.37;
                        let r = RectF { x: 10.0, y, w: 600.0, h: 20.0 };
                        if what & 1 != 0 {
                            p.round_rect(r, 6.0, Rgba(60, 60, 60, 255));
                        }
                        if what & 2 != 0 {
                            p.text(&format!("A line of a list, number {}", k + f / 40), r, &TextStyle { size: 12.5, ..TextStyle::default() });
                        }
                    }
                })
                .unwrap();
                wait(4);
            }
        };
        for (what, name) in [(0, "nothing"), (1, "boxes"), (2, "text"), (3, "both")] {
            for part in 0..2 {
                draw(part * 400, 400, what);
                println!("{name}, {} frames: graphics {:.1}, {}", (part + 1) * 400, graphics_mb(&stage.dev), memory());
            }
        }
        stage.dev.rest();
        println!("rested: graphics {:.1}, {}", graphics_mb(&stage.dev), memory());
        wait(3000);
        println!("3 s later: {}", memory());
    }

    fn solid(c: Rgba) -> Theme {
        Theme { backdrop: Backdrop::Solid, tint: c, ..Theme::default() }
    }

    const RED: Rgba = Rgba(255, 0, 0, 255);

    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_highlight_is_where_it_was_put() {
        let (stage, mut v) = Stage::new();
        v.set_theme(&solid(Rgba(0, 0, 0, 255))).unwrap();
        v.set_shape(Vector2 { x: W as f32, y: H as f32 }, Vector2 { x: 0.0, y: 0.0 }, 0.0, None, 0.0, false).unwrap();
        let mut show = |r: Option<(f32, f32, f32)>, ms: u64| {
            v.set_highlight(r.map(|(x, y, side)| RectF { x, y, w: side, h: side }), 8.0, RED).unwrap();
            wait(ms);
        };
        let mut wrong = Vec::new();
        // On one button, on to the next, off it for a moment, on a third.
        for (rest, gap) in [(0, 0), (0, 30), (0, 125), (130, 0), (130, 30), (130, 125), (400, 0), (400, 125)] {
            show(Some((20.0, 4.0, 48.0)), 300);
            show(Some((100.0, 4.0, 48.0)), rest);
            show(None, gap);
            show(Some((170.0, 12.0, 34.0)), 450);
            let seen = red(stage.at);
            if seen != Some((170, 12, 204, 46)) {
                wrong.push((rest, gap, seen));
            }
            show(None, 150);
        }
        assert!(wrong.is_empty(), "(rested, gap, seen): {wrong:?}");
    }

    /// The pointer going along the dock a hundred times at each speed. Takes
    /// six minutes.
    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_highlight_follows_the_pointer_at_every_speed() {
        let (stage, mut v) = Stage::new();
        v.set_theme(&solid(Rgba(0, 0, 0, 255))).unwrap();
        v.set_shape(Vector2 { x: W as f32, y: H as f32 }, Vector2 { x: 0.0, y: 0.0 }, 0.0, None, 0.0, false).unwrap();
        // Xorshift: the same moves every time.
        let mut seed = 0x2545_F491u32;
        let mut pick = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed % n
        };
        let mut wrong = Vec::new();
        // How long it stays on a button, or between two (ms).
        let speeds = [("fast", 0, 60, 12), ("medium", 60, 190, 6), ("slow", 250, 650, 3)];
        for (speed, least, more, steps) in speeds.iter().flat_map(|s| std::iter::repeat_n(*s, 100)) {
            let mut last = None;
            for _ in 0..2 + pick(steps) {
                last = (pick(4) > 0).then(|| {
                    let (k, side) = (pick(8) as i32, if pick(2) == 0 { 34 } else { 48 });
                    (10 + k * 50, (H - side) / 2, side)
                });
                v.set_highlight(last.map(|(x, y, s)| RectF { x: x as f32, y: y as f32, w: s as f32, h: s as f32 }), 8.0, RED).unwrap();
                wait(u64::from(least + pick(more)));
            }
            wait(500);
            let seen = red(stage.at);
            if seen != last.map(|(x, y, s)| (x, y, x + s, y + s)) {
                wrong.push((speed, last, seen));
            }
        }
        assert!(wrong.is_empty(), "(speed, wanted, seen): {wrong:?}");
    }

    /// Put somewhere, then sprung on from there at once (the island opening
    /// from its slim line): it never starts from anywhere else.
    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_a_spring_starts_where_the_shape_was_put() {
        let (stage, mut v) = Stage::new();
        v.set_theme(&solid(RED)).unwrap();
        let mut wrong = Vec::new();
        for settled in [true, false] {
            v.set_shape(Vector2 { x: 60.0, y: 20.0 }, Vector2 { x: 300.0, y: 30.0 }, 0.0, None, 0.0, false).unwrap();
            wait(if settled { 300 } else { 0 });
            v.set_shape(Vector2 { x: 80.0, y: 10.0 }, Vector2 { x: 200.0, y: 40.0 }, 0.0, None, 0.0, false).unwrap();
            v.set_shape(Vector2 { x: 200.0, y: 50.0 }, Vector2 { x: 100.0, y: 5.0 }, 0.0, None, 0.0, true).unwrap();
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(400) {
                // It goes from 200 to 100, overshooting a little. Until the next
                // frame (60 Hz) the screen may still show what was there.
                let before = settled && start.elapsed() < Duration::from_millis(17);
                if let Some(seen) = red(stage.at).filter(|s| (s.0 < 85 || s.0 > 201) && !(before && s.0 == 300)) {
                    wrong.push((settled, start.elapsed().as_millis(), seen));
                }
                wait(4);
            }
            wait(600);
        }
        assert!(wrong.is_empty(), "(settled, ms, seen): {wrong:?}");
    }

    /// Turned around while it still grows, the glass goes on growing for a
    /// moment: it keeps its speed, where a new spring would stop it dead.
    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_a_shape_turned_around_keeps_its_speed() {
        let (stage, mut v) = Stage::new();
        v.set_theme(&solid(RED)).unwrap();
        let mut seen = Vec::new();
        for _ in 0..5 {
            v.set_shape(Vector2 { x: 60.0, y: 40.0 }, ZERO, 0.0, None, 0.0, false).unwrap();
            wait(250);
            v.set_shape(Vector2 { x: 400.0, y: 40.0 }, ZERO, 0.0, None, 0.0, true).unwrap();
            wait(70);
            let turned = v.shape.size.value(Instant::now()).x;
            v.set_shape(Vector2 { x: 60.0, y: 40.0 }, ZERO, 0.0, None, 0.0, true).unwrap();
            let start = Instant::now();
            let mut most = 0;
            while start.elapsed() < Duration::from_millis(250) {
                most = most.max(red(stage.at).map_or(0, |r| r.2));
                wait(3);
            }
            wait(600);
            assert_eq!(red(stage.at).map(|r| r.2), Some(60), "and arrives");
            seen.push((turned.round() as i32, most));
        }
        println!("(width as it turned, widest after): {seen:?}");
        assert!(seen.iter().filter(|(turned, most)| *most >= turned + 12).count() >= 4, "{seen:?}");
    }

    /// The glass over stripes of our own, written to the folder NP_SHOTS as
    /// raw BGRA: nothing of the screen is in the picture. (Not called
    /// "picture_": those only draw, and are run by that name.)
    #[test]
    #[ignore = "shows a window and takes a picture of it"]
    fn live_glass_as_it_looks() {
        use crate::ui::painter::{TextCache, TextStyle, draw_on};
        let (back, mut stripes) = Stage::new();
        let cache = TextCache::default();
        stripes.set_theme(&solid(Rgba(30, 60, 120, 255))).unwrap();
        stripes.set_shape(Vector2 { x: W as f32, y: H as f32 }, ZERO, 0.0, None, 0.0, false).unwrap();
        draw_on(stripes.content_surface(), &back.dev.dwrite, &cache, &Theme::default(), 1.0, |p| {
            for (i, c) in [Rgba(220, 70, 60, 255), Rgba(240, 180, 40, 255), Rgba(60, 170, 90, 255), Rgba(50, 120, 220, 255), Rgba(170, 80, 200, 255)].into_iter().enumerate() {
                p.round_rect(RectF { x: i as f32 * 84.0, y: 0.0, w: 84.0, h: H as f32 }, 0.0, c);
            }
            // Words, to see how sharp they are behind it.
            for y in 0..4 {
                p.text("What is written behind the glass, line by line, sharp or blurred", RectF { x: 4.0, y: y as f32 * 16.0, w: W as f32, h: 16.0 }, &TextStyle { size: 12.0, color: Rgba(255, 255, 255, 255), ..TextStyle::default() });
            }
        })
        .unwrap();
        let light = Theme { tint: Rgba(0xF4, 0xF4, 0xF8, 0x90), text: Rgba(0x1C, 0x1C, 0x1E, 0xFF), ..Theme::default() };
        let liquid = |t: &Theme, strength: f32, edge: bool| Theme { liquid: Some(Liquid { strength, edge }), ..t.clone() };
        let kinds = [
            ("dark", Theme::default(), None),
            ("light", light.clone(), None),
            ("notch", Theme::default(), Some(Edge::Top)),
            ("liquid-clear", liquid(&light, 0.2, true), None),
            ("liquid", liquid(&light, 0.5, true), None),
            ("liquid-tinted", liquid(&light, 0.9, true), None),
            ("liquid-dark", liquid(&Theme::default(), 0.5, true), None),
            ("liquid-thin", liquid(&light, 0.5, false), None),
            ("liquid-notch", liquid(&Theme::default(), 0.5, true), Some(Edge::Top)),
        ];
        for (name, theme, hang) in kinds {
            let hwnd = unsafe {
                let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
                CreateWindowExW(ex, w!("Static"), w!("Halong test"), WS_POPUP, back.at.left, back.at.top, W, H, None, None, None, None).unwrap()
            };
            let on = windows::core::BOOL(1);
            unsafe {
                use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
            }
            let mut v = IslandVisual::new(&back.dev, hwnd).unwrap();
            v.resize_content(&back.dev, W as f32, H as f32).unwrap();
            v.set_theme(&theme).unwrap();
            let (y, sh) = if hang.is_some() { (0.0, 12.0) } else { (8.0, 0.0) };
            v.set_shape(Vector2 { x: 340.0, y: 44.0 }, Vector2 { x: 40.0, y }, 20.0, hang, sh, false).unwrap();
            draw_on(v.content_surface(), &back.dev.dwrite, &cache, &theme, 1.0, |p| {
                p.text("Smooth glass 12:01", RectF { x: 80.0, y, w: 260.0, h: 44.0 }, &TextStyle { size: 15.0, color: theme.text, ..TextStyle::default() });
            })
            .unwrap();
            unsafe {
                SetWindowPos(hwnd, Some(HWND_TOPMOST), back.at.left, back.at.top, W, H, SWP_SHOWWINDOW | SWP_NOACTIVATE).unwrap();
            }
            wait(500);
            let shot = crate::tools::capture::grab(back.at).unwrap();
            if let Some(dir) = std::env::var_os("NP_SHOTS") {
                std::fs::write(std::path::Path::new(&dir).join(format!("glass-{name}-{W}x{H}.bgra")), &shot.px).unwrap();
            }
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }

    /// Liquid and frosted glass over white text, dark text and vivid colour,
    /// written to NP_SHOTS for visual comparison.
    #[test]
    #[ignore = "shows a window and takes a picture of it"]
    fn live_liquid_glass_on_white_dark_and_colour() {
        use crate::config::palette;
        use crate::ui::painter::{TextCache, TextStyle, draw_on};
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cache = TextCache::default();
        let (w, h) = (780i32, 180i32);
        let at = RectI { left: 40, top: 200, right: 40 + w, bottom: 200 + h };
        let make_win = || unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
            let hwnd = CreateWindowExW(ex, w!("Static"), w!("Halong liquid test"), WS_POPUP, at.left, at.top, w, h, None, None, None, None).unwrap();
            let on = windows::core::BOOL(1);
            use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
            hwnd
        };
        let bg_hwnd = make_win();
        let mut bg = IslandVisual::new(&dev, bg_hwnd).unwrap();
        bg.resize_content(&dev, w as f32, h as f32).unwrap();
        bg.set_theme(&solid(Rgba(255, 255, 255, 255))).unwrap();
        bg.set_shape(Vector2 { x: w as f32, y: h as f32 }, ZERO, 0.0, None, 0.0, false).unwrap();
        draw_on(bg.content_surface(), &dev.dwrite, &cache, &Theme::default(), 1.0, |p| {
            // Left: pure white app with sharp dark text.
            p.round_rect(RectF { x: 0.0, y: 0.0, w: 260.0, h: h as f32 }, 0.0, Rgba(255, 255, 255, 255));
            for i in 0..9 {
                p.text("Dark words on a white page, as sharp as they come", RectF { x: 6.0, y: i as f32 * 20.0, w: 250.0, h: 18.0 }, &TextStyle { size: 12.0, color: Rgba(24, 24, 28, 255), ..TextStyle::default() });
            }
            // Middle: dark IDE with sharp white text.
            p.round_rect(RectF { x: 260.0, y: 0.0, w: 260.0, h: h as f32 }, 0.0, Rgba(20, 20, 24, 255));
            for i in 0..9 {
                p.text("fn light_words(on: Dark) -> Sharp { as_ever() }", RectF { x: 266.0, y: i as f32 * 20.0, w: 250.0, h: 18.0 }, &TextStyle { size: 12.0, color: Rgba(238, 240, 246, 255), ..TextStyle::default() });
            }
            // Right: vivid colourful wallpaper bands.
            for (i, c) in [Rgba(235, 85, 65, 255), Rgba(245, 185, 45, 255), Rgba(45, 185, 110, 255), Rgba(45, 130, 240, 255), Rgba(175, 80, 225, 255)].into_iter().enumerate() {
                p.round_rect(RectF { x: 520.0 + i as f32 * 52.0, y: 0.0, w: 52.0, h: h as f32 }, 0.0, c);
            }
        })
        .unwrap();
        unsafe { SetWindowPos(bg_hwnd, Some(HWND_TOPMOST), at.left, at.top, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE).unwrap() };
        wait(200);
        let dark = palette::glass(true, palette::FALLBACK);
        let light = palette::glass(false, palette::FALLBACK);
        let liq = |t: &Theme, strength: f32| Theme { liquid: Some(Liquid { strength, edge: true }), ..t.clone() };
        let kinds = [
            ("frosted-dark-62", dark.clone()),
            ("liquid-dark-30", liq(&dark, 0.30)),
            ("liquid-dark-50", liq(&dark, 0.50)),
            ("frosted-light-62", light.clone()),
            ("liquid-light-30", liq(&light, 0.30)),
            ("liquid-light-50", liq(&light, 0.50)),
        ];
        for (name, theme) in kinds {
            let hwnd = make_win();
            let mut v = IslandVisual::new(&dev, hwnd).unwrap();
            v.resize_content(&dev, w as f32, h as f32).unwrap();
            v.set_theme(&theme).unwrap();
            v.set_shape(Vector2 { x: 700.0, y: 120.0 }, Vector2 { x: 40.0, y: 30.0 }, 28.0, None, 0.0, false).unwrap();
            draw_on(v.content_surface(), &dev.dwrite, &cache, &theme, 1.0, |p| {
                p.round_rect(RectF { x: 64.0, y: 48.0, w: 652.0, h: 84.0 }, 16.0, theme.card());
                p.text(name, RectF { x: 84.0, y: 56.0, w: 240.0, h: 24.0 }, &TextStyle { size: 16.0, weight: 600, color: theme.text, ..TextStyle::default() });
                p.text("Quiet words · 40% CPU · 12.4 GB", RectF { x: 84.0, y: 84.0, w: 610.0, h: 20.0 }, &TextStyle { size: 13.0, color: theme.dim(), ..TextStyle::default() });
                p.text("The quietest words, over white, dark and coloured windows", RectF { x: 84.0, y: 106.0, w: 610.0, h: 18.0 }, &TextStyle { size: 12.0, color: theme.faint(), ..TextStyle::default() });
            })
            .unwrap();
            unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), at.left, at.top, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE).unwrap() };
            wait(450);
            let shot = crate::tools::capture::grab(at).unwrap();
            if let Some(dir) = std::env::var_os("NP_SHOTS") {
                std::fs::write(std::path::Path::new(&dir).join(format!("scene-{name}-{w}x{h}.bgra")), &shot.px).unwrap();
            }
            unsafe { let _ = DestroyWindow(hwnd); }
        }
        unsafe { let _ = DestroyWindow(bg_hwnd); }
    }

    /// How much darker it gets again on the way out of dark glass over a white window,
    /// past each of its four corners (0 to 255). It only gets lighter where the shadow
    /// begins right beside the glass; light between the two is seen as a white corner.
    fn light_in_the_corners(px: &[u8], (w, h): (i32, i32)) -> i32 {
        let at = |x: i32, y: i32| if (0..w).contains(&x) && (0..h).contains(&y) { i32::from(px[((y * w + x) * 4 + 1) as usize]) } else { 255 };
        const GLASS: i32 = 125;
        // The glass, by its darkest column and row.
        let count = |line: &dyn Fn(i32) -> i32, n: i32| (0..n).filter(|i| line(*i) < GLASS).count();
        let Some(x) = (0..w).max_by_key(|x| count(&|y| at(*x, y), h)) else { return 0 };
        let Some(y) = (0..h).max_by_key(|y| count(&|x| at(x, *y), w)) else { return 0 };
        let ends = |line: &dyn Fn(i32) -> i32, n: i32| ((0..n).find(|i| line(*i) < GLASS), (0..n).rev().find(|i| line(*i) < GLASS));
        let ((Some(l), Some(r)), (Some(t), Some(b))) = (ends(&|i| at(i, y), w), ends(&|i| at(x, i), h)) else { return 0 };
        let mut most = 0;
        for (x, y, dx, dy) in [(l, t, -1, -1), (r, t, 1, -1), (l, b, -1, 1), (r, b, 1, 1)] {
            let mut lightest = 0;
            for k in -24..24 {
                let here = at(x + k * dx, y + k * dy);
                lightest = lightest.max(here);
                most = most.max(lightest - here);
            }
        }
        most
    }

    /// Glass that turns from an island of the dock into a panel and back, over a white
    /// window of our own, looked at all the while.
    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_no_light_shines_through_the_corners_of_glass_that_grows() {
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let (w, h) = (520, 480);
        let at = RectI { left: 40, top: 200, right: 40 + w, bottom: 200 + h };
        let window = || unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
            let hwnd = CreateWindowExW(ex, w!("Static"), w!("Halong test"), WS_POPUP, at.left, at.top, w, h, None, None, None, None).unwrap();
            let on = windows::core::BOOL(1);
            use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&raw const on).cast(), size_of_val(&on) as u32);
            hwnd
        };
        let show = |hwnd| unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), at.left, at.top, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE).unwrap() };
        let v2 = |x: f32, y: f32| Vector2 { x, y };
        let (below, above) = (window(), window());
        let mut white = IslandVisual::new(&dev, below).unwrap();
        white.resize_content(&dev, w as f32, h as f32).unwrap();
        white.set_theme(&solid(Rgba(255, 255, 255, 255))).unwrap();
        white.set_shape(v2(w as f32, h as f32), ZERO, 0.0, None, 0.0, false).unwrap();
        show(below);
        let mut v = IslandVisual::new(&dev, above).unwrap();
        v.resize_content(&dev, w as f32, h as f32).unwrap();
        v.set_theme(&Theme::default()).unwrap();
        let island = |v: &mut IslandVisual, moves: bool| v.set_shape(v2(160.0, 52.0), v2(180.0, 370.0), 26.0, None, 0.0, moves).unwrap();
        island(&mut v, false);
        show(above);
        wait(600);
        let look = |name: &str, since: Instant, seen: &mut Vec<(String, u128, i32)>| {
            let ms = since.elapsed().as_millis();
            let shot = crate::tools::capture::grab(at).unwrap();
            let light = light_in_the_corners(&shot.px, (w, h));
            if let Some(dir) = std::env::var_os("NP_SHOTS") {
                std::fs::write(std::path::Path::new(&dir).join(format!("corner-{name}-{ms:04}-{light:03}-{w}x{h}.raw")), &shot.px).unwrap();
            }
            seen.push((name.into(), ms, light));
        };
        let mut seen = Vec::new();
        look("island", Instant::now(), &mut seen);
        for name in ["grows", "shrinks"] {
            let since = Instant::now();
            if name == "grows" { v.set_shape(v2(360.0, 380.0), v2(80.0, 42.0), 35.0, None, 0.0, true).unwrap() } else { island(&mut v, true) };
            while since.elapsed() < Duration::from_millis(900) {
                wait(12);
                look(name, since, &mut seen);
            }
            v.arrived().unwrap();
            wait(120);
            look(&format!("{name}-there"), since, &mut seen);
        }
        unsafe {
            let _ = (DestroyWindow(above), DestroyWindow(below));
        }
        let wrong: Vec<_> = seen.iter().filter(|(_, _, light)| *light > 24).collect();
        assert!(wrong.is_empty(), "{} of {} looks, (when, ms, how much): {wrong:?}", wrong.len(), seen.len());
    }

    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_shape_is_where_it_was_put() {
        let (stage, mut v) = Stage::new();
        v.set_theme(&solid(RED)).unwrap();
        let mut shape = |x: f32, y: f32, w: f32, h: f32, animate: bool, ms: u64| {
            v.set_shape(Vector2 { x: w, y: h }, Vector2 { x, y }, 0.0, None, 0.0, animate).unwrap();
            wait(ms);
        };
        let mut wrong = Vec::new();
        for gap in [0, 30, 125, 300, 600] {
            shape(20.0, 4.0, 100.0, 40.0, false, 100);
            shape(120.0, 4.0, 140.0, 40.0, true, gap);
            shape(200.0, 14.0, 90.0, 36.0, false, 450);
            let seen = red(stage.at);
            if seen != Some((200, 14, 290, 50)) {
                wrong.push((gap, seen));
            }
            // To the very place a spring is heading for.
            shape(60.0, 8.0, 120.0, 30.0, true, gap);
            shape(60.0, 8.0, 120.0, 30.0, false, 450);
            let seen = red(stage.at);
            if seen != Some((60, 8, 180, 38)) {
                wrong.push((gap, seen));
            }
        }
        assert!(wrong.is_empty(), "(gap, seen): {wrong:?}");
    }

    #[test]
    #[ignore = "shows a window and reads its pixels"]
    fn live_bars_stay_put_while_the_island_shrinks() {
        let (stage, mut v) = Stage::new();
        v.content_from_island();
        v.set_theme(&solid(Rgba(0, 0, 0, 255))).unwrap();
        v.set_shape(Vector2 { x: 400.0, y: 50.0 }, Vector2 { x: 10.0, y: 5.0 }, 0.0, None, 0.0, false).unwrap();
        wait(300);
        v.snap_content_next_shape();
        v.set_shape(Vector2 { x: 100.0, y: 30.0 }, Vector2 { x: 160.0, y: 10.0 }, 0.0, None, 0.0, true).unwrap();
        v.set_bars(Some((RectF { x: 70.0, y: 8.0, w: 20.0, h: 14.0 }, RED)), Bars::Alone).unwrap();
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < Duration::from_millis(600) {
            if let Some(r) = red(stage.at) {
                seen.push((start.elapsed().as_millis(), r.0));
            }
            wait(4);
        }
        assert!(!seen.is_empty(), "no bars seen");
        // The first bar stands a little in from the left of their place.
        assert!(seen.iter().all(|s| s.1 == seen[0].1 && (230..233).contains(&s.1)), "(ms, left): {seen:?}");
    }

    /// The running app's island, opened by putting the pointer on it for a
    /// moment (it goes back after): it grows where it is, never first moving
    /// aside. Prints edges only.
    #[test]
    #[ignore = "moves the pointer onto the running app's island"]
    fn live_the_running_island_opens_where_it_is() {
        use windows::Win32::Foundation::{POINT, RECT};
        let hwnd = unsafe { FindWindowW(crate::window::overlay::CLASS_NAME, None) }.expect("Halong is running");
        let mut r = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut r).unwrap() };
        let at = RectI { left: r.left - 40, top: r.top, right: r.right + 40, bottom: r.top + 70 };
        // The island against the wallpaper: brighter than black.
        let edges = || {
            let shot = crate::tools::capture::grab(at).unwrap();
            let w = at.width() as usize;
            let mut cols = (0..w).filter(|x| (0..70usize).any(|y| {
                let p = &shot.px[(y * w + x) * 4..][..4];
                p[0].max(p[1]).max(p[2]) > 14
            }));
            let left = cols.next();
            (left, cols.last().or(left))
        };
        let mut was = POINT::default();
        unsafe { GetCursorPos(&mut was).unwrap() };
        let before = edges();
        let centre = ((r.left + r.right) / 2, r.top + 12);
        unsafe { SetCursorPos(centre.0, centre.1).unwrap() };
        let start = Instant::now();
        let mut seen = Vec::new();
        while start.elapsed() < Duration::from_millis(500) {
            seen.push((start.elapsed().as_millis(), edges()));
        }
        unsafe { SetCursorPos(was.x, was.y).unwrap() };
        println!("closed: {before:?}");
        let (Some(l0), Some(r0)) = before else { panic!("no island seen") };
        let mut jumped = Vec::new();
        for (ms, e) in &seen {
            if let (Some(l), Some(rt)) = e {
                if *rt + 6 < r0 || *l > l0 + 6 {
                    jumped.push((*ms, *l, *rt));
                }
            }
        }
        println!("frames: {}, last: {:?}, aside: {jumped:?}", seen.len(), seen.last());
        assert!(jumped.is_empty(), "moved aside: (ms, left, right) {jumped:?}");
    }
}
