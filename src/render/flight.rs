//! A picture on its way across the screen: a screenshot from the pointer into the
//! island, and whatever is dragged out of a window of ours, which hangs on the
//! pointer and leans back from the way it goes.
//!
//! Each has a window of its own that only shows, as `render::stage` has, and that
//! lives no longer than the picture is in the air. `AppEvent::Landed` says when it
//! is there.
//!
//! From Smooth (GPL-3.0-only), changed since: its compose/src/play.rs.

use std::cell::{Cell, RefCell};
use std::sync::Once;
use std::time::{Duration, Instant};

use windows::Foundation::Numerics::{Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{Compositor, CompositionStretch, ContainerVisual, CubicBezierEasingFunction, SpriteVisual};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, HWND_TOPMOST, KillTimer, LWA_ALPHA, RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetTimer, SetWindowPos, WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use super::device::RenderDevice;
use super::fades::fade;
use super::spring;
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::layout::{RectF, RectI};
use crate::ui::painter::{Painter, TextCache, draw_on};

const CLASS: PCWSTR = w!("PixelPerchFlight");
/// The picture has arrived; what hung on the pointer has faded out.
const TIMER_THERE: usize = 1;
const TIMER_GONE: usize = 2;
/// Around it, for its shadow and for the curve it flies in (DIP).
const ROOM: f32 = 60.0;
/// It keeps this far from the edge of the screen where it sets out (DIP).
const AWAY: f32 = 12.0;
/// What hangs on the pointer sets out this large, and is held by its lower part,
/// so that where it goes can be seen.
const SETS_OUT: f32 = 1.18;
const GRIP: f32 = 0.86;
/// How far it leans at most (degrees), and for each pixel a second.
const LEANS: f32 = 10.0;
const LEANS_FOR: f32 = 0.006;
/// Single steps of a mouse say little about how fast it is: over this long (s).
const OVER: f32 = 0.05;

thread_local! {
    /// Told when something has landed.
    static TOLD: RefCell<Option<EventSender>> = const { RefCell::new(None) };
    /// What was let go of, while it fades.
    static LEAVING: RefCell<Vec<Carried>> = const { RefCell::new(Vec::new()) };
}

/// A window that only shows, on top of everything; clicks and drops go through.
struct Air {
    hwnd: HWND,
    _target: DesktopWindowTarget,
    base: ContainerVisual,
    at: RectI,
}

impl Air {
    fn over(c: &Compositor, at: RectI) -> Result<Air> {
        register_class();
        unsafe {
            let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
            let instance = GetModuleHandleW(None)?;
            let hwnd = CreateWindowExW(ex, CLASS, w!(""), WS_POPUP, at.left, at.top, at.width(), at.height(), None, None, Some(instance.into()), None)?;
            let made = (|| -> Result<(DesktopWindowTarget, ContainerVisual)> {
                // Without this a layered window shows nothing.
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
                let target = c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, true)?;
                let base = c.CreateContainerVisual()?;
                target.SetRoot(&base)?;
                Ok((target, base))
            })();
            let (target, base) = made.inspect_err(|_| {
                let _ = DestroyWindow(hwnd);
            })?;
            Ok(Air { hwnd, _target: target, base, at })
        }
    }

    /// Shows it, with everything in it from the first moment on.
    fn show(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
}

impl Drop for Air {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(air_proc), hInstance: instance.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn air_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TIMER {
        unsafe {
            let _ = KillTimer(Some(hwnd), wp.0);
        }
        if wp.0 == TIMER_THERE {
            TOLD.with_borrow(|t| {
                if let Some(tx) = t {
                    tx.send(AppEvent::Landed);
                }
            });
        } else {
            // Its window goes with it, once nothing is borrowed any more.
            let gone = LEAVING.with_borrow_mut(|all| all.iter().position(|c| c.air.hwnd == hwnd).map(|i| all.remove(i)));
            drop(gone);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn v3(x: f32, y: f32) -> Vector3 {
    Vector3 { x, y, z: 0.0 }
}

/// Something in the air, `w` x `h` px, with its shadow.
fn afloat(dev: &RenderDevice, theme: &Theme, (w, h): (f32, f32), scale: f32, draw: impl FnOnce(&mut Painter, RectF)) -> Result<ContainerVisual> {
    let c = &dev.compositor;
    let surface = dev.create_surface(w.ceil(), h.ceil())?;
    draw_on(&surface, &dev.dwrite, &TextCache::default(), theme, scale, |p| draw(p, RectF { x: 0.0, y: 0.0, w: w / scale, h: h / scale }))?;
    let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
    brush.SetStretch(CompositionStretch::Fill)?;
    let sprite: SpriteVisual = c.CreateSpriteVisual()?;
    sprite.SetSize(Vector2 { x: w, y: h })?;
    sprite.SetBrush(&brush)?;
    let shadow = c.CreateDropShadow()?;
    shadow.SetMask(&brush)?;
    shadow.SetBlurRadius(26.0 * scale)?;
    shadow.SetOffset(v3(0.0, 8.0 * scale))?;
    shadow.SetOpacity(0.45)?;
    sprite.SetShadow(&shadow)?;
    let v = c.CreateContainerVisual()?;
    v.Children()?.InsertAtTop(&sprite)?;
    Ok(v)
}

/// Where a picture as wide as this (px) and `shape` times as high sets out from:
/// around the pointer at `at`, all of it on `screen`.
pub fn sets_out(at: (i32, i32), width: f32, shape: f32, screen: RectI, scale: f32) -> RectF {
    let w = width.min(screen.width() as f32 / 3.0);
    let h = w * shape;
    let on = |at: i32, size: f32, from: i32, all: i32| {
        let near = from as f32 + AWAY * scale;
        (at as f32 - size / 2.0).clamp(near, (from as f32 + all as f32 - size - AWAY * scale).max(near))
    };
    RectF { x: on(at.0, w, screen.left, screen.width()), y: on(at.1, h, screen.top, screen.height()), w, h }
}

/// The part of all screens that its way needs.
fn room(from: RectF, to: RectF, around: f32, all: RectI) -> RectI {
    RectI {
        left: ((from.x.min(to.x) - around) as i32).max(all.left),
        top: ((from.y.min(to.y) - around) as i32).max(all.top),
        right: (((from.x + from.w).max(to.x + to.w) + around) as i32).min(all.right),
        bottom: (((from.y + from.h).max(to.y + to.h) + around) as i32).min(all.bottom),
    }
}

fn all_screens() -> RectI {
    let of = |what| unsafe { GetSystemMetrics(what) };
    let (left, top) = (of(SM_XVIRTUALSCREEN), of(SM_YVIRTUALSCREEN));
    RectI { left, top, right: left + of(SM_CXVIRTUALSCREEN), bottom: top + of(SM_CYVIRTUALSCREEN) }
}

/// A picture that flies from one place to another and gets smaller on the way.
/// Dropped, it is gone.
pub struct Flight {
    _air: Air,
}

/// How a picture flies.
pub struct Course {
    /// On the screen (px). Both have the same shape.
    pub from: RectF,
    pub to: RectF,
    /// The corners of the place it lands on (px).
    pub radius: f32,
    /// It pops up where it sets out.
    pub fresh: bool,
    pub scale: f32,
}

impl Flight {
    /// `None` for those who like it calm: then it is there at once.
    pub fn start(dev: &RenderDevice, theme: &Theme, picture: &ID2D1Bitmap1, course: &Course, tx: &EventSender) -> Result<Option<Flight>> {
        let time = spring::motion().flight();
        if time.is_zero() {
            return Ok(None);
        }
        let (k, c) = (course.scale, &dev.compositor);
        let air = Air::over(c, room(course.from, course.to, ROOM * k, all_screens()))?;
        let mine = |r: RectF| RectF { x: r.x - air.at.left as f32, y: r.y - air.at.top as f32, ..r };
        let (from, to) = (mine(course.from), mine(course.to));
        // It lands with the corners of the place it lands on.
        let q = course.radius * from.w / to.w.max(1.0) / k;
        let v = afloat(dev, theme, (from.w, from.h), k, |p, a| {
            p.image(picture, a, q);
            p.round_rect_stroke(a, q, 1.0, Rgba(0xFF, 0xFF, 0xFF, 0x47));
        })?;
        fly(c, &v, from, to, course.fresh, time)?;
        air.base.Children()?.InsertAtTop(&v)?;
        air.show();
        TOLD.set(Some(tx.clone()));
        unsafe {
            SetTimer(Some(air.hwnd), TIMER_THERE, time.as_millis() as u32, None);
        }
        Ok(Some(Flight { _air: air }))
    }
}

/// The way starts slowly and ends fast on one axis, the other way round on the
/// other: a curve.
fn fly(c: &Compositor, v: &ContainerVisual, from: RectF, to: RectF, fresh: bool, time: Duration) -> Result<()> {
    let ease = |a: (f32, f32), b: (f32, f32)| c.CreateCubicBezierEasingFunction(Vector2 { x: a.0, y: a.1 }, Vector2 { x: b.0, y: b.1 });
    let (pop, side, down) = (ease((0.2, 0.9), (0.3, 1.0))?, ease((0.5, 0.0), (0.3, 1.0))?, ease((0.6, -0.12), (0.45, 1.0))?);
    let small = to.w / from.w.max(1.0);
    let keys = |name: &str, start: f32, there: f32, end: f32, on: &CubicBezierEasingFunction| -> Result<()> {
        let a = c.CreateScalarKeyFrameAnimation()?;
        if fresh {
            a.InsertKeyFrame(0.0, start)?;
            a.InsertKeyFrameWithEasingFunction(0.24, there, &pop)?;
        } else {
            a.InsertKeyFrame(0.0, there)?;
        }
        a.InsertKeyFrameWithEasingFunction(1.0, end, on)?;
        a.SetDuration(spring::span(time, 1.0))?;
        v.StartAnimation(&HSTRING::from(name), &a)
    };
    let (x, y) = (from.x + from.w * 0.15, from.y + from.h * 0.15);
    keys("Offset.X", x, from.x, to.x, &side)?;
    keys("Offset.Y", y, from.y, to.y, &down)?;
    keys("Scale.X", 0.7, 1.0, small, &side)?;
    keys("Scale.Y", 0.7, 1.0, small, &side)?;
    if fresh {
        let a = c.CreateScalarKeyFrameAnimation()?;
        [(0.0, 0.0), (0.12, 1.0), (1.0, 1.0)].iter().try_for_each(|(t, o)| a.InsertKeyFrame(*t, *o))?;
        a.SetDuration(spring::span(time, 1.0))?;
        v.StartAnimation(&HSTRING::from("Opacity"), &a)?;
    }
    Ok(())
}

/// How fast the pointer goes to the right (px a second), and how far what hangs
/// on it leans for that.
#[derive(Clone, Copy, Debug)]
struct Swing {
    at: (i32, i32),
    when: Instant,
    speed: f32,
    lean: f32,
}

impl Swing {
    /// The pointer is at `to` now. The lean, when it is another one.
    fn go(&mut self, to: (i32, i32), now: Instant) -> Option<f32> {
        let secs = now.saturating_duration_since(self.when).as_secs_f32().max(0.001);
        self.speed += ((to.0 - self.at.0) as f32 / secs - self.speed) * (secs / OVER).min(1.0);
        (self.at, self.when) = (to, now);
        let lean = (self.speed * -LEANS_FOR).clamp(-LEANS, LEANS);
        // Small differences are not worth a new start of the spring, but in the
        // end it hangs straight.
        let other = (lean - self.lean).abs() > 1.0 || lean.abs() < 0.1 && self.lean != 0.0;
        other.then(|| {
            self.lean = if lean.abs() < 0.1 { 0.0 } else { lean };
            self.lean
        })
    }
}

/// What hangs on the pointer while it is dragged.
pub struct Carried {
    air: Air,
    /// Its origin is the pointer.
    root: ContainerVisual,
    body: ContainerVisual,
    size: (f32, f32),
    swing: Cell<Swing>,
}

impl Carried {
    /// `size`: on the screen (DIP), at `scale`.
    pub fn new(dev: &RenderDevice, theme: &Theme, size: (f32, f32), scale: f32, draw: impl FnOnce(&mut Painter, RectF)) -> Result<Carried> {
        let c = &dev.compositor;
        let air = Air::over(c, all_screens())?;
        let (w, h) = ((size.0 * scale).round(), (size.1 * scale).round());
        let body = afloat(dev, theme, (w, h), scale, draw)?;
        body.SetCenterPoint(v3(w / 2.0, h * GRIP))?;
        body.SetOffset(v3(-w / 2.0, -h * GRIP))?;
        // The place below it can still be made out.
        body.SetOpacity(0.92)?;
        spring::scale_from(&body, Some(SETS_OUT), 1.0, spring::spring(spring::Move::Follow, 1.0))?;
        let root = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&body)?;
        air.base.Children()?.InsertAtTop(&root)?;
        let held = Carried { air, root, body, size: (w, h), swing: Cell::new(Swing { at: pointer(), when: Instant::now(), speed: 0.0, lean: 0.0 }) };
        held.follow();
        held.air.show();
        Ok(held)
    }

    /// It is where the pointer is, and leans back from the way that goes.
    pub fn follow(&self) {
        let mut swing = self.swing.get();
        let lean = swing.go(pointer(), Instant::now());
        self.swing.set(swing);
        let moved = self.root.SetOffset(v3((swing.at.0 - self.air.at.left) as f32, (swing.at.1 - self.air.at.top) as f32));
        let how = spring::motion();
        let leans = match (lean, how.swing()) {
            (Some(to), Some(s)) if !how.flight().is_zero() => spring::send1(&self.body, "RotationAngleInDegrees", to, s),
            _ => Ok(()),
        };
        if let Err(e) = moved.and(leans) {
            crate::log::debug(&format!("what is dragged stays behind: {e}"));
        }
    }

    /// Where it hangs now, upright (px on the screen).
    pub fn place(&self) -> RectF {
        let at = self.swing.get().at;
        RectF { x: at.0 as f32 - self.size.0 / 2.0, y: at.1 as f32 - self.size.1 * GRIP, w: self.size.0, h: self.size.1 }
    }

    /// It goes into what it was dropped on.
    pub fn leave(self) {
        let (time, held) = (spring::motion().popover(), self);
        if time.is_zero() {
            return;
        }
        let gone = spring::scale(&held.body, 0.35, spring::spring(spring::Move::Shrink, 1.0)).and_then(|()| {
            let out = fade(&held.air.base.Compositor()?, None, 0.0, time.as_secs_f32() * 1000.0, 0.0)?;
            held.body.StartAnimation(&HSTRING::from("Opacity"), &out)
        });
        if gone.is_err() {
            return;
        }
        unsafe {
            SetTimer(Some(held.air.hwnd), TIMER_GONE, time.as_millis() as u32 + 20, None);
        }
        LEAVING.with_borrow_mut(|all| all.push(held));
    }
}

/// Where the pointer is on the screen (px).
pub fn pointer() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// How large a picture hangs on the pointer (DIP).
pub fn carried_size((w, h): (u32, u32)) -> (f32, f32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = (200.0 / w).min(150.0 / h).min(1.0);
    ((w * k).max(24.0), (h * k).max(24.0))
}

/// A picture on the pointer.
pub fn carry_picture(dev: &RenderDevice, theme: &Theme, picture: &ID2D1Bitmap1, scale: f32) -> Option<Carried> {
    let px = unsafe { picture.GetPixelSize() };
    let line = theme.line();
    carried(Carried::new(dev, theme, carried_size((px.width, px.height)), scale, |p, a| {
        p.image(picture, a, 12.0);
        p.round_rect_stroke(a, 12.0, 1.0, line);
    }))
}

/// A scrap with a sign and a name on it, for what has no picture.
pub fn carry_name(dev: &RenderDevice, theme: &Theme, glyph: char, name: &str, scale: f32) -> Option<Carried> {
    use crate::ui::painter::TextStyle;
    let words: String = name.trim().chars().take(60).collect();
    let w = (TextCache::default().width(&dev.dwrite, &words, 13.0, 400).ceil() + 62.0).clamp(90.0, 280.0);
    let paper = if theme.is_dark() { Rgba(0x26, 0x26, 0x2B, 0xFF) } else { Rgba(0xF6, 0xF6, 0xF8, 0xFF) };
    let (ink, dim, track) = (theme.text, theme.dim(), theme.track());
    carried(Carried::new(dev, theme, (w, 44.0), scale, |p, a| {
        p.round_rect(a, 13.0, paper);
        let tile = RectF { x: a.x + 7.0, y: a.y + 7.0, w: 30.0, h: 30.0 };
        p.round_rect(tile, 9.0, track);
        p.icon(glyph, tile, 13.0, dim);
        p.text(&words, RectF { x: tile.x + 39.0, w: a.w - 55.0, ..a }, &TextStyle { size: 13.0, color: ink, ..TextStyle::default() });
    }))
}

fn carried(made: Result<Carried>) -> Option<Carried> {
    made.inspect_err(|e| crate::log::debug(&format!("nothing hangs on the pointer: {e}"))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 1920, top: 0, right: 4480, bottom: 1440 };

    #[test]
    fn a_picture_sets_out_around_the_pointer_and_all_of_it_on_the_screen() {
        let r = sets_out((3000, 700), 345.0, 0.5, SCREEN, 1.5);
        assert_eq!((r.w, r.h, r.x + r.w / 2.0, r.y + r.h / 2.0), (345.0, 172.5, 3000.0, 700.0));
        let corner = sets_out((1920, 1439), 345.0, 0.5, SCREEN, 1.5);
        assert_eq!((corner.x, corner.y + corner.h), (1938.0, 1422.0));
        // On a small screen it takes no more than a third of it.
        assert_eq!(sets_out((300, 300), 345.0, 0.5, RectI { left: 0, top: 0, right: 600, bottom: 600 }, 1.5).w, 200.0);
        // Higher than the screen: from its top.
        assert_eq!(sets_out((3000, 700), 345.0, 9.0, SCREEN, 1.0).y, 12.0);
    }

    #[test]
    fn its_window_is_no_larger_than_its_way_and_ends_with_the_screens() {
        let (from, to) = (RectF { x: 2800.0, y: 600.0, w: 300.0, h: 200.0 }, RectF { x: 3100.0, y: 10.0, w: 60.0, h: 40.0 });
        let r = room(from, to, 90.0, RectI { left: 0, top: 0, right: 4480, bottom: 1440 });
        assert_eq!((r.left, r.top, r.right, r.bottom), (2710, 0, 3250, 890));
    }

    #[test]
    fn what_is_carried_leans_back_from_the_way_it_goes_and_hangs_straight_again() {
        let start = Instant::now();
        let mut s = Swing { at: (0, 0), when: start, speed: 0.0, lean: 0.0 };
        let mut leans = Vec::new();
        for i in 1..=10 {
            leans.extend(s.go((i * 12, 0), start + Duration::from_millis(i as u64 * 10)));
        }
        assert!(leans.iter().all(|l| *l < 0.0) && s.lean < -5.0 && s.lean >= -LEANS, "{leans:?}");
        // The pointer stays where it is.
        for i in 1..=20 {
            s.go((120, 0), start + Duration::from_millis(100 + i * 25));
        }
        assert_eq!(s.lean, 0.0);
        let mut fast = Swing { at: (0, 0), when: start, speed: 0.0, lean: 0.0 };
        assert_eq!(fast.go((-900, 0), start + Duration::from_millis(60)), Some(LEANS), "never further");
    }

    #[test]
    fn a_picture_on_the_pointer_is_small_but_never_a_speck() {
        assert_eq!(carried_size((1920, 1080)), (200.0, 112.5));
        let (w, h) = carried_size((400, 900));
        assert!((w - 66.67).abs() < 0.01 && h == 150.0);
        assert_eq!(carried_size((60, 40)), (60.0, 40.0), "not blown up");
        assert_eq!(carried_size((3000, 20)).1, 24.0);
    }
}
