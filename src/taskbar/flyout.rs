//! A glass popup beside the dock: the windows of an app with several, the apps
//! without room, the hidden tray icons, and Start. It springs out of the button
//! that opened it, takes focus, and closes (fading) as soon as it loses focus,
//! or on Esc. The host owns it and draws its content.

use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, IDC_ARROW, LoadCursorW, PostMessageW, RegisterClassExW,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_KEYDOWN, WNDCLASSEXW,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::geometry::{self, Side};
use crate::config::Theme;
use crate::ui::painter::mirror_x;
use crate::layout::{RectF, RectI};
use crate::monitors::MonitorInfo;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::ui::painter::{Painter, TextCache, draw_on};

pub const CLASS: PCWSTR = w!("PixelPerchFlyout");

/// The corners of what is small, those of the list of more apps, and the gap from
/// the dock (DIP).
const RADIUS: f32 = 18.0;
const LARGE_RADIUS: f32 = 24.0;
const GAP: f32 = 8.0;
/// A second click on the button that opened it, this soon after it
/// closed, means "close", not "open again" (ms).
const REOPEN_MS: u64 = 300;
/// The windows list (DIP): padding, row height and the close button.
pub const PAD: f32 = 7.0;
pub const ROW_H: f32 = 36.0;
pub const CLOSE_W: f32 = 32.0;
pub const LIST_W: f32 = 280.0;
/// How long a closed flyout takes to fade before it is dropped (ms); a
/// little longer than the fade itself.
pub const FADE_MS: u32 = 160;
/// And for one that turns back into a drop: a little longer than that fades.
const DROP_MS: u32 = 270;
/// The lines of a menu (`ui::menu`), for what fits on the screen (DIP).
pub const MENU_ROW_H: f32 = 34.0;
pub const MENU_HEADER_H: f32 = 28.0;
pub const MENU_SEP_H: f32 = 9.0;
/// The hover highlight, as on the dock.
const HOVER_RADIUS: f32 = 11.0;
const MORE_LIT: f32 = 14.0;

/// What a flyout shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlyoutKind {
    /// The windows of the app with this group key.
    Windows(String),
    /// The apps that didn't fit.
    More,
    TrayOverflow,
    /// The dock's own Start, which is Search too (`launcher`).
    Start,
}

/// Whether a click should open `kind`, given when a flyout last closed.
pub fn should_reopen(last_close: Option<(&FlyoutKind, u64)>, kind: &FlyoutKind, now_ms: u64) -> bool {
    !matches!(last_close, Some((k, t)) if k == kind && now_ms.saturating_sub(t) < REOPEN_MS)
}

/// The rows of a windows list `w` DIP wide.
pub fn row_rects(n: usize, w: f32) -> Vec<RectF> {
    (0..n).map(|i| RectF { x: PAD, y: PAD + i as f32 * ROW_H, w: w - 2.0 * PAD, h: ROW_H }).collect()
}

pub fn list_height(n: usize) -> f32 {
    2.0 * PAD + n as f32 * ROW_H
}

/// Maximum menu height in DIP between `anchor` and the screen's `monitor` edge
/// along `side`, keeping a `GAP` on both ends.
pub fn menu_max_height(anchor: RectI, monitor: RectI, scale: f32, side: Side) -> f32 {
    let px = match side {
        Side::Bottom => anchor.top - monitor.top,
        Side::Top => monitor.bottom - anchor.bottom,
        Side::Left | Side::Right => monitor.bottom - monitor.top,
    };
    (px as f32 / scale - 2.0 * GAP).max(0.0)
}

/// What a Jump List section has, for `fit_jump_sections`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpKind {
    Pinned,
    Tasks,
    Other,
}

/// Trims Jump List `sections` (`(item_count, kind, has_header)`) so the menu fits
/// within `max_h` DIP alongside what is `fixed` (DIP). Drops lines from the longest
/// section first, where what is pinned counts as half as long (#411), and
/// drops Tasks only when nothing else remains.
pub fn fit_jump_sections(sections: &[(usize, JumpKind, bool)], fixed: f32, max_h: f32) -> Vec<usize> {
    let mut keep: Vec<usize> = sections.iter().map(|s| s.0).collect();
    let total_h = |k: &[usize]| -> f32 {
        let mut jump_h = 0.0;
        for (i, &n) in k.iter().enumerate() {
            if n > 0 {
                jump_h += MENU_SEP_H + if sections[i].2 { MENU_HEADER_H } else { 0.0 } + n as f32 * MENU_ROW_H;
            }
        }
        2.0 * PAD + fixed + jump_h
    };
    while total_h(&keep) > max_h {
        let longest = |tasks: bool| {
            (0..keep.len())
                .filter(|&i| (sections[i].1 == JumpKind::Tasks) == tasks && keep[i] > 0)
                .max_by_key(|&i| (if sections[i].1 == JumpKind::Pinned { keep[i] } else { 2 * keep[i] }, i))
        };
        let Some(i) = longest(false).or_else(|| longest(true)) else { break };
        keep[i] -= 1;
    }
    keep
}

/// The tray icons kept off the dock: a grid of square cells.
pub const OVERFLOW_COLS: usize = 5;
pub const OVERFLOW_CELL: f32 = 36.0;

/// The cells of `n` icons under "^", row by row.
pub fn overflow_cells(n: usize) -> Vec<RectF> {
    (0..n)
        .map(|i| {
            let (col, row) = ((i % OVERFLOW_COLS) as f32, (i / OVERFLOW_COLS) as f32);
            RectF { x: PAD + col * OVERFLOW_CELL, y: PAD + row * OVERFLOW_CELL, w: OVERFLOW_CELL, h: OVERFLOW_CELL }
        })
        .collect()
}

/// The "^" flyout's size (DIP) for `n` icons.
pub fn overflow_size(n: usize) -> (f32, f32) {
    let cols = n.clamp(1, OVERFLOW_COLS) as f32;
    let rows = n.div_ceil(OVERFLOW_COLS).max(1) as f32;
    (2.0 * PAD + cols * OVERFLOW_CELL, 2.0 * PAD + rows * OVERFLOW_CELL)
}

/// The apps without room: up to so many in a row, each in a cell this large, that
/// far from the edges (DIP). Smooth's.
const MORE_COLS: usize = 5;
const MORE_CELL: (f32, f32) = (84.0, 86.0);
const MORE_PAD: f32 = 12.0;

pub fn more_cells(n: usize) -> Vec<RectF> {
    let (w, h) = MORE_CELL;
    (0..n).map(|i| RectF { x: MORE_PAD + (i % MORE_COLS) as f32 * w, y: MORE_PAD + (i / MORE_COLS) as f32 * h, w, h }).collect()
}

pub fn more_size(n: usize) -> (f32, f32) {
    let (w, h) = MORE_CELL;
    (2.0 * MORE_PAD + n.clamp(1, MORE_COLS) as f32 * w, 2.0 * MORE_PAD + n.div_ceil(MORE_COLS).max(1) as f32 * h)
}

/// A key that goes from one icon of the "^" flyout to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
    Up,
    Down,
    First,
    Last,
    Next,
    Previous,
}

/// The icon a key leads to from icon `at`, of `n` (at least one). From none, the
/// first. Only `Next` and `Previous` go round.
pub fn overflow_step(n: usize, at: Option<usize>, step: Step) -> usize {
    let last = n.saturating_sub(1);
    let Some(at) = at.map(|a| a.min(last)) else { return if step == Step::Last { last } else { 0 } };
    match step {
        Step::Left => at.saturating_sub(1),
        Step::Right => (at + 1).min(last),
        Step::Up => if at < OVERFLOW_COLS { at } else { at - OVERFLOW_COLS },
        // Into a last row that is not full: to its end.
        Step::Down => if at / OVERFLOW_COLS == last / OVERFLOW_COLS { at } else { (at + OVERFLOW_COLS).min(last) },
        Step::First => 0,
        Step::Last => last,
        Step::Next => if at == last { 0 } else { at + 1 },
        Step::Previous => if at == 0 { last } else { at - 1 },
    }
}

pub fn menu_hit(rows: &[RectF], x: f32, y: f32) -> Option<usize> {
    rows.iter().position(|r| r.contains(x, y))
}

/// Where a flyout grows from (px, from its corner): the middle of the
/// button that opened it, brought onto the flyout's nearest edge.
pub fn pop_origin(flyout: RectI, anchor: RectI) -> (f32, f32) {
    let cx = (anchor.left + anchor.right) as f32 / 2.0 - flyout.left as f32;
    let cy = (anchor.top + anchor.bottom) as f32 / 2.0 - flyout.top as f32;
    (cx.clamp(0.0, flyout.width() as f32), cy.clamp(0.0, flyout.height() as f32))
}

/// A part of a windows-list row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowHit {
    Open(usize),
    Close(usize),
}

pub fn row_hit(rows: &[RectF], x: f32, y: f32) -> Option<RowHit> {
    let i = rows.iter().position(|r| r.contains(x, y))?;
    let r = rows[i];
    Some(if x >= r.x + r.w - CLOSE_W { RowHit::Close(i) } else { RowHit::Open(i) })
}

/// The part of a row a hover lights up.
pub fn hit_rect(rows: &[RectF], h: RowHit) -> Option<RectF> {
    match h {
        RowHit::Open(i) => rows.get(i).map(|r| RectF { w: r.w - CLOSE_W, ..*r }),
        RowHit::Close(i) => rows.get(i).map(|r| RectF { x: r.x + r.w - CLOSE_W, w: CLOSE_W, ..*r }),
    }
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            // Double clicks on tray icons in the "^" flyout.
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // Start takes Esc itself: what is typed goes first.
    if msg == WM_KEYDOWN
        && let Some(r) = super::route(hwnd, msg, wp, lp)
    {
        return r;
    }
    let close = match msg {
        WM_ACTIVATE => (wp.0 & 0xFFFF) as u32 == WA_INACTIVE,
        WM_KEYDOWN => wp.0 as u16 == VK_ESCAPE.0,
        _ => false,
    };
    if close {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        return LRESULT(0);
    }
    if let Some(r) = super::route(hwnd, msg, wp, lp) {
        return r;
    }
    // The host owns the window: never let Windows destroy it on its own.
    if msg == WM_CLOSE {
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// A hidden window at `r` (screen px) that may show a blur of what is behind.
fn window(r: RectI) -> Result<HWND> {
    let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
    let on = BOOL(1);
    unsafe {
        let hwnd = CreateWindowExW(ex, CLASS, w!("Halong flyout"), WS_POPUP, r.left, r.top, r.width(), r.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)?;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32);
        Ok(hwnd)
    }
}

pub struct Flyout {
    pub hwnd: HWND,
    pub kind: FlyoutKind,
    visual: IslandVisual,
    scale: f32,
    /// Its size (DIP).
    pub size: (f32, f32),
    /// Where it grows from and shrinks back to (px, from its corner).
    origin: Vector2,
    /// What it turns back into instead, once it closes (px in its window).
    drop: Option<RectF>,
}

impl Flyout {
    /// A hidden flyout beside `anchor` (screen px). `show` puts it up.
    pub fn open(dev: &RenderDevice, theme: &Theme, kind: FlyoutKind, anchor: RectI, mon: &MonitorInfo, side: Side, size_dip: (f32, f32)) -> Result<Flyout> {
        register_class();
        let s = mon.scale;
        let (w, h) = ((size_dip.0 * s).round() as i32, (size_dip.1 * s).round() as i32);
        let gap = (GAP * s).round() as i32;
        let more = kind == FlyoutKind::More;
        let r = if more { geometry::beside(anchor, w, h, mon.rect, gap, side) } else { geometry::flyout_rect(anchor, w, h, mon.rect, gap, side) };
        let (ox, oy) = pop_origin(r, anchor);
        let hwnd = window(RectI { left: r.left, top: r.top, right: r.left + w, bottom: r.top + h })?;
        // From here, a failure destroys the window.
        let built = (|| {
            let mut visual = IslandVisual::new(dev, hwnd)?;
            visual.set_pace(super::pace());
            visual.set_theme(theme)?;
            visual.resize_content(dev, w as f32, h as f32)?;
            let size = Vector2 { x: w as f32, y: h as f32 };
            visual.set_shape(size, Vector2 { x: 0.0, y: 0.0 }, if more { LARGE_RADIUS } else { RADIUS } * s, None, 0.0, false)?;
            Ok(visual)
        })();
        match built {
            Ok(visual) => Ok(Flyout { hwnd, kind, visual, scale: s, size: size_dip, origin: Vector2 { x: ox, y: oy }, drop: None }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    /// A hidden window at `rect` (screen px) for a sheet of glass that changes its
    /// size and place in it (Start): whoever opens it puts it there. It springs
    /// out of `anchor`, and goes back there.
    pub fn roomy(dev: &RenderDevice, theme: &Theme, kind: FlyoutKind, rect: RectI, anchor: RectI, scale: f32) -> Result<Flyout> {
        register_class();
        let hwnd = window(rect)?;
        let built = (|| {
            let mut visual = IslandVisual::new(dev, hwnd)?;
            visual.set_pace(super::pace());
            visual.set_theme(theme)?;
            // Each page is drawn from the corner of the glass, no larger than that.
            visual.content_from_island();
            Ok(visual)
        })();
        match built {
            Ok(visual) => {
                let origin = Vector2 { x: (anchor.left + anchor.right) as f32 / 2.0 - rect.left as f32, y: (anchor.top + anchor.bottom) as f32 / 2.0 - rect.top as f32 };
                Ok(Flyout { hwnd, kind, visual, scale, size: (0.0, 0.0), origin, drop: None })
            }
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    pub fn glass(&mut self) -> &mut IslandVisual {
        &mut self.visual
    }

    /// Paints the content (DIP coordinates from the flyout's corner).
    pub fn draw(&self, dev: &RenderDevice, text: &TextCache, theme: &Theme, f: impl FnOnce(&mut Painter)) -> Result<()> {
        draw_on(self.visual.content_surface(), &dev.dwrite, text, theme, self.scale, |p| {
            if crate::i18n::rtl() {
                p.mirror(self.size.0);
            }
            f(p);
        })
    }

    /// Shows it, springing out of its button, and takes focus so a click
    /// elsewhere closes it.
    pub fn show(&self) {
        let waits = self.visual.wait_inside().is_ok();
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
        }
        if waits && let Err(e) = self.visual.come_out(self.origin, true) {
            crate::log::debug(&format!("taskbar flyout animation failed: {e}"));
        }
        super::winwatch::focus_flyout(self.hwnd);
    }

    /// Shows its window with nothing to be seen yet: a drop of glass lies at `drop`
    /// (px in the window), out of which grows what is drawn next. `up`: which point
    /// of its height stays where it is, 0 to 1. Then `appear`.
    pub fn show_drop(&mut self, drop: RectF, up: f32) {
        self.visual.opens_from(1.0, up);
        let (size, at) = (Vector2 { x: drop.w, y: drop.h }, Vector2 { x: drop.x, y: drop.y });
        if let Err(e) = self.visual.set_shape(size, at, drop.h / 2.0, None, 0.0, false).and_then(|()| self.visual.set_visible(false)) {
            crate::log::debug(&format!("taskbar: a drop of glass failed: {e}"));
        }
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE);
        }
        super::winwatch::focus_flyout(self.hwnd);
    }

    pub fn appear(&self) {
        let _ = self.visual.set_visible(true);
    }

    /// It is to turn back into this drop (px in the window) when it closes.
    pub fn turns_into(&mut self, drop: Option<RectF>) {
        self.drop = drop;
    }

    /// Shrinks it back toward its button and fades it out; the owner drops
    /// it once that is over: how long that takes (ms).
    pub fn fade_out(&mut self) -> u32 {
        let done = match self.drop {
            Some(r) => {
                // The islands come back to where it was, and can be clicked at once.
                unsafe { SetWindowRgn(self.hwnd, Some(CreateRectRgn(0, 0, 0, 0)), false) };
                let (size, at) = (Vector2 { x: r.w, y: r.h }, Vector2 { x: r.x, y: r.y });
                self.visual.set_shape(size, at, r.h / 2.0, None, 0.0, true).and_then(|()| self.visual.set_seen(false, true))
            }
            None => self.visual.come_out(self.origin, false),
        };
        if let Err(e) = done {
            crate::log::debug(&format!("taskbar flyout animation failed: {e}"));
        }
        if self.drop.is_some() { self.visual.takes(i64::from(DROP_MS)) } else { FADE_MS }
    }

    /// Lights up `r` (DIP), or fades the light out.
    pub fn show_hover(&mut self, r: Option<RectF>, theme: &Theme) {
        let s = self.scale;
        let px = r.map(|r| self.shown_at(r)).map(|r| RectF { x: r.x * s, y: r.y * s, w: r.w * s, h: r.h * s });
        let c = theme.glow();
        // Like Windows' menus, the row lights up under the pointer at once.
        if let Err(e) = self.visual.set_highlight_now(px, if self.kind == FlyoutKind::More { MORE_LIT } else { HOVER_RADIUS } * s, c) {
            crate::log::debug(&format!("taskbar flyout hover failed: {e}"));
        }
    }

    /// The button is down at this client point (px): the light there gives way,
    /// and another spreads from the click. `None`: let go of.
    pub fn press(&mut self, at: Option<(i32, i32)>, theme: &Theme) {
        let s = self.scale;
        let done = match at {
            Some((x, y)) => self.visual.press((x as f32, y as f32), s, crate::render::play::light_on(theme)),
            None => self.visual.release(),
        };
        if let Err(e) = done {
            crate::log::debug(&format!("taskbar flyout press failed: {e}"));
        }
    }

    /// Its monitor's scale.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// A client point (physical px) in DIP, as what is drawn counts it.
    pub fn to_dip(&self, x: i32, y: i32) -> (f32, f32) {
        let x = x as f32 / self.scale;
        (if crate::i18n::rtl() { self.size.0 - x } else { x }, y as f32 / self.scale)
    }

    /// The same on the screen (px), while its window is there.
    pub fn on_screen(&self, r: RectF) -> Option<RectI> {
        let (o, r, s) = (super::tuck::rect_of(self.hwnd)?, self.shown_at(r), self.scale);
        let px = |v: f32| (v * s).round() as i32;
        Some(RectI { left: o.left + px(r.x), top: o.top + px(r.y), right: o.left + px(r.x + r.w), bottom: o.top + px(r.y + r.h) })
    }

    /// Where something drawn at `r` is on screen: the other side when mirrored.
    pub fn shown_at(&self, r: RectF) -> RectF {
        if crate::i18n::rtl() { mirror_x(r, self.size.0) } else { r }
    }
}

impl Drop for Flyout {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flyout_reopens_only_after_a_real_close() {
        let k = FlyoutKind::TrayOverflow;
        assert!(should_reopen(None, &k, 1_000));
        assert!(!should_reopen(Some((&k, 900)), &k, 1_000));
        assert!(should_reopen(Some((&k, 500)), &k, 1_000));
        assert!(should_reopen(Some((&FlyoutKind::Windows("a".into()), 900)), &k, 1_000));
    }

    #[test]
    fn more_apps_stand_in_rows_of_five() {
        let cells = more_cells(7);
        assert_eq!((cells[4].y, cells[5].x, cells[5].y), (cells[0].y, cells[0].x, cells[0].y + 86.0));
        assert_eq!((more_size(7), more_size(2)), ((444.0, 196.0), (192.0, 110.0)));
        let (w, h) = more_size(7);
        assert!(cells.iter().all(|c| c.x + c.w <= w - 12.0 && c.y + c.h <= h - 12.0));
    }

    #[test]
    fn menu_max_height_respects_anchor_edge_and_scale() {
        let screen = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let bottom = RectI { left: 900, top: 1032, right: 948, bottom: 1080 };
        assert_eq!(menu_max_height(bottom, screen, 1.0, Side::Bottom), 1016.0);
        assert_eq!(menu_max_height(bottom, screen, 1.5, Side::Bottom), 672.0);
        let top = RectI { left: 900, top: 0, right: 948, bottom: 48 };
        assert_eq!(menu_max_height(top, screen, 1.0, Side::Top), 1016.0);
    }

    #[test]
    fn fit_jump_sections_drops_longest_non_tasks_first_and_tasks_last() {
        use JumpKind::{Other, Pinned, Tasks};
        const THREE: f32 = 3.0 * MENU_ROW_H;
        let sections = [(5, Other, true), (5, Other, true), (2, Tasks, true)];
        // Full height: 14 + 3*34 + 3*(28+9) + 12*34 = 635
        assert_eq!(fit_jump_sections(&sections, THREE, 640.0), vec![5, 5, 2], "fits");
        assert_eq!(fit_jump_sections(&sections, THREE, 540.0), vec![4, 3, 2], "lower longest non-tasks trimmed first");
        // With 1 section (Tasks=2) + 3 fixed: 14 + 102 + 37 + 68 = 221
        assert_eq!(fit_jump_sections(&sections, THREE, 224.0), vec![0, 0, 2], "tasks kept until last");
        assert_eq!(fit_jump_sections(&sections, THREE, 190.0), vec![0, 0, 1], "tasks trimmed if still too tall");
        assert_eq!(fit_jump_sections(&sections, THREE, 100.0), vec![0, 0, 0], "all trimmed on tiny space");

        // Headerless section omits MENU_HEADER_H (28): 14 + 3*34 + (9 + 2*34) = 193
        let headerless = [(2, Other, false)];
        assert_eq!(fit_jump_sections(&headerless, THREE, 193.0), vec![2], "headerless height skips header row");
        assert_eq!(fit_jump_sections(&headerless, THREE, 192.0), vec![1]);

        // Pinned folders give way last, but don't push the rest out.
        let pinned = [(12, Pinned, true), (5, Other, true)];
        assert_eq!(fit_jump_sections(&pinned, THREE, 768.0), vec![12, 5], "fits");
        assert_eq!(fit_jump_sections(&pinned, THREE, 640.0), vec![9, 4]);
        assert_eq!(fit_jump_sections(&pinned, THREE, 400.0), vec![4, 2]);
    }

    #[test]
    fn the_overflow_is_a_grid_of_five_columns() {
        let c = overflow_cells(7);
        assert_eq!(c.len(), 7);
        assert_eq!(c[0], RectF { x: 7.0, y: 7.0, w: 36.0, h: 36.0 });
        assert_eq!(c[5], RectF { x: 7.0, y: 43.0, w: 36.0, h: 36.0 });
        assert_eq!(c[6], RectF { x: 43.0, y: 43.0, w: 36.0, h: 36.0 });
        assert_eq!(overflow_size(7), (194.0, 86.0));
        assert_eq!(overflow_size(3), (122.0, 50.0));
        assert_eq!(menu_hit(&c, 50.0, 50.0), Some(6));
    }

    #[test]
    fn arrows_stay_among_the_icons_also_in_a_last_row_that_is_not_full() {
        // Seven: five, and two below them.
        let go = |at: usize, s| overflow_step(7, Some(at), s);
        assert_eq!((go(0, Step::Left), go(6, Step::Right), go(4, Step::Right)), (0, 6, 5));
        assert_eq!((go(1, Step::Down), go(3, Step::Down), go(6, Step::Down)), (6, 6, 6));
        assert_eq!((go(6, Step::Up), go(2, Step::Up)), (1, 2));
        assert_eq!((go(6, Step::Next), go(0, Step::Previous), go(3, Step::First), go(3, Step::Last)), (0, 6, 0, 6));
        assert_eq!((overflow_step(7, None, Step::Right), overflow_step(1, Some(0), Step::Next)), (0, 0));
        assert_eq!(overflow_step(3, Some(9), Step::Left), 1, "some have gone meanwhile");
    }

    #[test]
    fn a_flyout_springs_out_of_the_button_that_opened_it() {
        let r = |left, top, right, bottom| RectI { left, top, right, bottom };
        // Left dock: the popup is to the right of the button, so it grows
        // from its left side, level with the button.
        assert_eq!(pop_origin(r(100, 300, 320, 420), r(0, 380, 60, 425)), (0.0, 102.5));
        // Bottom dock: the popup is above, so it grows from its bottom edge.
        assert_eq!(pop_origin(r(400, 880, 620, 1000), r(500, 1020, 545, 1080)), (122.5, 120.0));
    }

    #[test]
    fn window_rows_stack_and_tell_open_from_close() {
        let rows = row_rects(3, 280.0);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], RectF { x: 7.0, y: 43.0, w: 266.0, h: 36.0 });
        assert_eq!(list_height(3), 122.0);
        assert_eq!(row_hit(&rows, 20.0, 50.0), Some(RowHit::Open(1)));
        assert_eq!(row_hit(&rows, 260.0, 10.0), Some(RowHit::Close(0)));
        assert_eq!(row_hit(&rows, 2.0, 2.0), None);
        assert_eq!(row_hit(&rows, 20.0, 119.0), None);
        assert_eq!(hit_rect(&rows, RowHit::Close(0)), Some(RectF { x: 241.0, y: 7.0, w: 32.0, h: 36.0 }));
    }
}
