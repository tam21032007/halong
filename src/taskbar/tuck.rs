//! Carries out the docks' hiding (see `hide`): reads the windows on each
//! screen, slides docks in and out, and watches the pointer while one is
//! out over a window.

use std::collections::HashSet;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GWL_STYLE, GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic,
    IsWindowArranged, IsWindowVisible, IsZoomed, KillTimer, SM_CXSCREEN, SM_CYSCREEN, SetTimer, WS_CAPTION, WS_POPUP, WS_THICKFRAME,
};
use windows::core::{BOOL, w};

use super::flyout::FlyoutKind;
use super::hide::{Hiding, Place, Seen, around, cover_of};
use super::touch::Touch;
use super::{Host, winwatch};
use crate::config::BarWidth;
use crate::layout::RectI;
use crate::{log, monitors};

/// The pointer has rested against a tucked dock's edge.
pub(super) const TIMER_EDGE: usize = 3;
/// Looks whether the pointer has left a dock that is out over a window.
pub(super) const TIMER_AWAY: usize = 4;
/// How long the pointer must rest at the edge before that shows there
/// (`touch.rs`), and then until the dock comes while that light is at its
/// brightest. Apps have buttons down there: whoever passes by, or presses one,
/// doesn't call the dock.
const FELT_MS: u32 = 120;
const EDGE_MS: u32 = 130;
/// The light at the edge has gone out.
pub(super) const TIMER_TOUCH: usize = 24;
const AWAY_MS: u32 = 250;

/// The desktop (there are small helper windows of its class too).
fn is_whole_desktop(hwnd: HWND) -> bool {
    let mut r = RECT::default();
    unsafe {
        IsWindowVisible(hwnd).as_bool()
            && monitors::is_desktop(&winwatch::class_of(hwnd))
            && GetWindowRect(hwnd, &mut r).is_ok()
            && r.right - r.left >= GetSystemMetrics(SM_CXSCREEN)
            && r.bottom - r.top >= GetSystemMetrics(SM_CYSCREEN)
    }
}

/// How near a dock a menu may end and still be one opened from it (px).
const MENU_REACH: i32 = 8;

/// Whether `menu` lies on `dock` or against its edge.
fn touches(dock: RectI, menu: RectI) -> bool {
    menu.left < dock.right + MENU_REACH && menu.right > dock.left - MENU_REACH && menu.top < dock.bottom + MENU_REACH && menu.bottom > dock.top - MENU_REACH
}

/// Small enough to be a menu: no wider than half `screen`, no taller than
/// three quarters (a borderless game or video is neither).
fn menu_sized(r: RectI, screen: RectI) -> bool {
    (r.right - r.left) * 2 <= screen.right - screen.left && (r.bottom - r.top) * 4 <= (screen.bottom - screen.top) * 3
}

pub(super) fn rect_of(hwnd: HWND) -> Option<RectI> {
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r) }.ok()?;
    Some(RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom })
}

/// A menu is open on or against the dock at `dock` (#53): one of Windows'
/// own menus, or another app's own small popup in front (many tray icons
/// draw their menus themselves). Windows' taskbar stays while one is.
pub(super) fn menu_against(dock: RectI, screen: RectI) -> bool {
    let near = |h: HWND| unsafe { IsWindowVisible(h) }.as_bool() && rect_of(h).is_some_and(|r| touches(dock, r) && menu_sized(r, screen));
    let mut after = None;
    while let Ok(m) = unsafe { FindWindowExW(None, after, w!("#32768"), None) } {
        if near(m) {
            return true;
        }
        after = Some(m);
    }
    let front = unsafe { GetForegroundWindow() };
    if front.is_invalid() {
        return false;
    }
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(front, Some(&mut pid)) };
    let style = unsafe { GetWindowLongW(front, GWL_STYLE) } as u32;
    let popup = style & WS_POPUP.0 != 0 && style & WS_CAPTION.0 != WS_CAPTION.0;
    pid != unsafe { GetCurrentProcessId() } && popup && near(front)
}

pub(super) fn pointer_in(r: RectI) -> bool {
    let mut p = POINT::default();
    let ok = unsafe { GetCursorPos(&mut p) }.is_ok();
    ok && p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// `wanted` windows that are on screen and the desktop, the front one first.
fn in_front_order(wanted: &HashSet<isize>) -> Vec<HWND> {
    struct Walk<'a>(&'a HashSet<isize>, Vec<HWND>);
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        let on_screen = if walk.0.contains(&(hwnd.0 as isize)) { !unsafe { IsIconic(hwnd) }.as_bool() } else { is_whole_desktop(hwnd) };
        if on_screen {
            walk.1.push(hwnd);
        }
        BOOL(1)
    }
    let mut walk = Walk(wanted, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    walk.1
}

/// These windows from the front to the back, those that are minimised last.
pub(super) fn behind_each_other(all: &[isize]) -> Vec<isize> {
    struct Walk<'a>(&'a [isize], Vec<isize>);
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> BOOL {
        // SAFETY: lp is the &mut Walk passed below, alive for the call.
        let walk = unsafe { &mut *(lp.0 as *mut Walk) };
        if walk.0.contains(&(hwnd.0 as isize)) {
            walk.1.push(hwnd.0 as isize);
        }
        BOOL(1)
    }
    let mut walk = Walk(all, Vec::new());
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut walk as *mut Walk as isize));
    }
    let (up, down): (Vec<isize>, Vec<isize>) = walk.1.into_iter().partition(|w| !winwatch::is_minimised(*w));
    [up, down].concat()
}

/// Whether a dock runs along its screen's whole edge (#21): always, never,
/// or while a window on that screen is maximised.
pub(super) fn wants_full(width: BarWidth, maximised_here: bool) -> bool {
    match width {
        BarWidth::Fit => false,
        BarWidth::Full => true,
        BarWidth::Maximized => maximised_here,
    }
}

/// Whether Windows' own Start or Search is open in front on the screen `id`.
fn panel_here(id: &str) -> bool {
    winwatch::shell_panel_in_front().is_some()
        && winwatch::foreground().and_then(|h| see(HWND(h as *mut _))).is_some_and(|(on, _)| on == id)
}

/// Whether a dock is out with Start: while that is `open` on it, and one that `was`
/// out with it until its glass, which `goes`, is back in the mark.
fn out_with_start(open: bool, was: bool, goes: bool) -> bool {
    open || was && goes
}

/// Windows, each with the screen it is on.
pub(super) type SeenOn = Vec<(isize, String, Seen)>;

/// A window and the screen it is on.
fn see(hwnd: HWND) -> Option<(String, Seen)> {
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut r).ok()?;
        let mut shown = RECT::default();
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut shown).cast(), size_of::<RECT>() as u32).is_err() {
            shown = r;
        }
        let screen = monitors::info_for(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST))?;
        let whole = |r: RECT| RectI { left: r.left, top: r.top, right: r.right, bottom: r.bottom };
        let seen = Seen {
            rect: whole(r),
            shown: whole(shown),
            maximised: IsZoomed(hwnd).as_bool(),
            snapped: IsWindowArranged(hwnd).as_bool(),
            framed: GetWindowLongW(hwnd, GWL_STYLE) as u32 & (WS_THICKFRAME.0 | WS_CAPTION.0) != 0,
            class: winwatch::class_of(hwnd),
        };
        Some((screen.id, seen))
    }
}

impl Host {
    /// Whether dock `i` is out with Start or Search, ours or Windows' own.
    fn is_with_start(&self, i: usize) -> bool {
        let open = self.flyout.as_ref().is_some_and(|f| f.is_launcher() && f.bar == i) || panel_here(&self.bars[i].monitor.id);
        out_with_start(open, self.bars[i].hiding.with_panel(), self.fading.iter().any(|(f, _)| f.kind == FlyoutKind::Start))
    }

    /// Our Start is about to open on dock `i`, which comes first when it is away:
    /// Start comes out of its mark and stands in its row, and on one that is away
    /// both are as they were when it was seen last.
    pub(super) fn out_for_start(&mut self, i: usize) {
        let next = self.bars[i].hiding.set_panel(true, false);
        self.apply_hiding(i, next);
    }

    /// The windows changed: docks go or come back as `hide` says.
    pub(super) fn refresh_hiding(&mut self) {
        let seen = self.windows_seen();
        if self.note_screens(&seen) {
            self.redraw_all();
        }
        self.hide_for(seen);
    }

    /// The windows that are on a screen now and the desktop, the front one first.
    pub(super) fn windows_seen(&self) -> SeenOn {
        let wanted: HashSet<isize> = self.tasks.handles().collect();
        in_front_order(&wanted).into_iter().filter_map(|h| see(h).map(|(id, s)| (h.0 as isize, id, s))).collect()
    }

    /// Docks go or come back for these windows.
    pub(super) fn hide_for(&mut self, seen: SeenOn) {
        let windows: Vec<(String, Seen)> = seen.into_iter().map(|(_, id, s)| (id, s)).collect();
        let game = monitors::game_holds_screen();
        let mut reshaped = false;
        for i in 0..self.bars.len() {
            let Some(dock) = self.bars[i].dock() else { continue };
            let screen = &self.bars[i].monitor;
            // The desktop is one window over all screens.
            let here: Vec<Seen> = windows.iter().filter(|(id, s)| *id == screen.id || monitors::is_desktop(&s.class)).map(|(_, s)| s.clone()).collect();
            let cover = cover_of(&here, screen.rect, dock, self.cfg.hiding(), game);
            let busy = self.in_use(i);
            let alert = self.bar_has_alert(i);
            let start = self.is_with_start(i);
            let next = self.bars[i]
                .hiding
                .set_cover(cover, busy)
                .set_panel(start, busy)
                .set_alert(alert, busy);
            self.apply_hiding(i, next);
            let full = wants_full(self.cfg.width, here.iter().any(|s| s.maximised));
            if self.bars[i].full != full {
                self.bars[i].full = full;
                // Flat on the edge it keeps a thinner strip (#37).
                if let Err(e) = self.bars[i].place(&self.dev) {
                    crate::log::debug(&format!("taskbar: re-placing a dock failed: {e}"));
                }
                reshaped = true;
                self.redraw(i);
            }
        }
        if reshaped {
            self.raise_later();
            self.keep_space();
        }
    }

    /// Where the windows on screen are now. Minimised ones stay with the
    /// screen they were last on. True when a dock shows other apps for it.
    pub(super) fn note_screens(&mut self, seen: &SeenOn) -> bool {
        let mut next = self.screens.clone();
        next.extend(seen.iter().filter(|(_, _, s)| !monitors::is_desktop(&s.class)).map(|(h, id, _)| (*h, id.clone())));
        next.retain(|h, _| self.tasks.window(*h).is_some());
        let others = next != self.screens;
        self.screens = next;
        others && self.apart()
    }

    /// The pointer is on dock `i` or still at the edge that called it, or a
    /// menu of it is open (its own, or a tray icon's).
    fn in_use(&self, i: usize) -> bool {
        let b = &self.bars[i];
        let out = b.hiding.place() == Place::Out;
        (out && pointer_in(b.body()))
            || (out && b.hiding.watching() && pointer_in(around(b.body(), b.monitor.scale)))
            || (out && pointer_in(b.keep_open_strip()))
            || self.flyout.as_ref().is_some_and(|f| f.bar == i)
            || b.panel.is_some()
            || crate::ui::menu::owner() == Some(b.hwnd.0 as isize)
            || self.peek.as_ref().is_some_and(|p| p.dock == b.hwnd)
            || self.is_hauling(i)
            || self.drags_on(i)
            || self.ring_on(i)
            || (out && menu_against(b.body(), b.monitor.rect))
    }

    fn apply_hiding(&mut self, i: usize, next: Hiding) {
        let was = std::mem::replace(&mut self.bars[i].hiding, next);
        if was.watching() != next.watching() {
            let hwnd = Some(self.bars[i].hwnd);
            unsafe {
                if next.watching() {
                    SetTimer(hwnd, TIMER_AWAY, AWAY_MS, None);
                } else {
                    let _ = KillTimer(hwnd, TIMER_AWAY);
                }
            }
        }
        if was.place() == next.place() {
            return;
        }
        self.mind_ring_key();
        if next.place() != Place::Out && self.ring_on(i) {
            super::ring::on(self, super::ring::Event::Gone);
        }
        self.raise_later();
        let done = if next.place() == Place::Out {
            // Drawn before it slides in: it may be out of date.
            let ready = self.bars[i].open_up();
            self.redraw(i);
            self.wake_gauges();
            ready.and_then(|_| self.bars[i].slide_in())
        } else {
            self.tip.hide();
            self.close_peek();
            self.set_hover(i, None);
            self.break_off_in(self.bars[i].hwnd.0 as isize);
            if self.flyout.as_ref().is_some_and(|f| f.bar == i) {
                self.close_flyout();
            }
            self.close_panels();
            // Its buttons can't be pressed any more.
            self.tell_readers(i);
            self.bars[i].put_away(was.place())
        };
        if let Err(e) = done {
            log::debug(&format!("taskbar hide failed: {e}"));
        }
    }

    /// The pointer touched the window of a tucked dock. The time runs from
    /// the first touch: a hand is never quite still, and starting again with
    /// every move would keep the dock away for as long as it pushes.
    pub(super) fn on_edge_touch(&mut self, i: usize) {
        let b = &mut self.bars[i];
        if !b.edge_touched && b.hiding.place() == Place::Tucked && !monitors::button_down() && pointer_in(b.strip()) {
            b.edge_touched = unsafe { SetTimer(Some(b.hwnd), TIMER_EDGE, FELT_MS, None) } != 0;
            b.edge_lit = false;
        }
    }

    /// Lights up the edge at the pointer.
    fn light_edge(&mut self, i: usize) {
        let mut p = POINT::default();
        let b = &mut self.bars[i];
        if unsafe { GetCursorPos(&mut p) }.is_err() {
            return;
        }
        match Touch::show(&self.dev, b.hwnd, (p.x, p.y), b.monitor.rect, b.monitor.scale, b.side, self.theme.accent) {
            Ok(None) => {}
            Ok(Some((light, time))) => {
                b.touch = Some(light);
                unsafe {
                    SetTimer(Some(b.hwnd), TIMER_TOUCH, time.as_millis() as u32, None);
                }
            }
            Err(e) => log::debug(&format!("taskbar: no light at the edge: {e}")),
        }
    }

    pub(super) fn on_touch_timer(&mut self, i: usize) {
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_TOUCH);
        }
        self.bars[i].touch = None;
    }

    /// Still pushing after a moment: the dock comes.
    pub(super) fn on_edge_timer(&mut self, i: usize) {
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_EDGE);
        }
        let b = &mut self.bars[i];
        let rests = pointer_in(b.strip()) && !monitors::button_down();
        if rests && !std::mem::replace(&mut b.edge_lit, true) {
            b.edge_touched = unsafe { SetTimer(Some(b.hwnd), TIMER_EDGE, EDGE_MS, None) } != 0;
            return self.light_edge(i);
        }
        b.edge_touched = false;
        if rests {
            self.call_out(i);
        }
    }

    /// Brings a tucked dock out over the window.
    pub(super) fn call_out(&mut self, i: usize) {
        let next = self.bars[i].hiding.call();
        self.apply_hiding(i, next);
    }

    /// Whether an app on dock `i` has an unread notification or is flashing
    /// while `show_on_notification` is enabled.
    pub(super) fn bar_has_alert(&self, i: usize) -> bool {
        if !self.cfg.show_on_notification {
            return false;
        }
        self.bar_groups(i)
            .iter()
            .any(|g| g.flashing || self.badges.count(&self.app_ids(g)) > 0)
    }

    /// Updates each dock's notification hold without re-enumerating windows.
    pub(super) fn sync_alerts(&mut self) {
        for i in 0..self.bars.len() {
            let alert = self.bar_has_alert(i);
            let busy = self.in_use(i);
            let next = self.bars[i].hiding.set_alert(alert, busy);
            self.apply_hiding(i, next);
        }
    }

    /// Window `w` began to flash: the tucked docks with its button come out
    /// for a moment (or stay out while `show_on_notification` is on). The one
    /// in front needs no showing.
    pub(super) fn show_flash(&mut self, w: isize) {
        if self.tasks.active() == Some(w) {
            return;
        }
        if self.cfg.show_on_notification {
            self.sync_alerts();
            return;
        }
        for i in 0..self.bars.len() {
            if self.bar_groups(i).iter().any(|g| g.windows.contains(&w)) {
                let next = self.bars[i].hiding.flash();
                self.apply_hiding(i, next);
            }
        }
    }

    pub(super) fn on_away_timer(&mut self, i: usize) {
        let used = self.in_use(i);
        let mut next = self.bars[i].hiding.look(used);
        // Pressed on something else: the dock isn't wanted any more, and may lie on it.
        if !used && monitors::button_down() {
            next = next.look(false);
        }
        self.apply_hiding(i, next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
    const DOCK: RectI = RectI { left: 600, top: 1020, right: 1320, bottom: 1072 };

    #[test]
    fn a_menu_opened_from_the_dock_keeps_it_out() {
        // A tray icon's menu, opened upward from where the pointer was.
        let menu = RectI { left: 1100, top: 760, right: 1340, bottom: 1040 };
        assert!(touches(DOCK, menu));
        // Just above it, as menus that open at the dock's edge are.
        assert!(touches(DOCK, RectI { top: 800, bottom: 1016, ..menu }));
        // A menu somewhere else on the screen is not the dock's.
        assert!(!touches(DOCK, RectI { left: 100, top: 100, right: 300, bottom: 400 }));
        assert!(!touches(DOCK, RectI { top: 700, bottom: 1000, ..menu }));
    }

    #[test]
    fn a_dock_that_came_with_start_goes_once_that_is_back_in_its_mark() {
        use super::super::hide::Cover;
        // Over a maximised window, the pointer anywhere else.
        let away = Hiding::default().set_cover(Cover::Window, false);
        let step = |h: Hiding, open, goes, busy| h.set_panel(out_with_start(open, h.with_panel(), goes), busy);
        let open = step(away, true, false, true);
        assert_eq!((away.place(), open.place()), (Place::Tucked, Place::Out));
        let goes = step(open, false, true, false);
        assert_eq!(goes.place(), Place::Out, "its glass is still on its way");
        assert_eq!(step(goes, false, false, false).place(), Place::Tucked);
        // Closed by a click on the mark, or with another panel in its place, it stays
        // until it is left.
        let used = step(goes, false, false, true);
        assert_eq!((used.place(), used.watching()), (Place::Out, true));
        // That it goes elsewhere calls no dock.
        assert_eq!(step(away, false, true, false).place(), Place::Tucked);
    }

    #[test]
    fn only_something_menu_sized_counts_as_a_menu() {
        assert!(menu_sized(RectI { left: 1100, top: 760, right: 1340, bottom: 1040 }, SCREEN));
        // A borderless game or a video over the whole screen is no menu.
        assert!(!menu_sized(SCREEN, SCREEN));
        assert!(!menu_sized(RectI { left: 0, top: 500, right: 1920, bottom: 1080 }, SCREEN));
    }

    #[test]
    fn the_dock_goes_full_width_as_its_setting_says() {
        use crate::config::BarWidth;
        assert!(!wants_full(BarWidth::Fit, true));
        assert!(wants_full(BarWidth::Full, false));
        assert!(wants_full(BarWidth::Maximized, true));
        assert!(!wants_full(BarWidth::Maximized, false));
    }
}
