//! The dock's side of its own Start: opening its window from the button or a key,
//! putting the glass where it belongs, passing messages on, and doing what is
//! asked for.

use std::collections::HashSet;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, CreateRectRgn, DeleteObject, SetWindowRgn};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_HOVER, TME_LEAVE, TRACKMOUSEEVENT, TRACKMOUSEEVENT_FLAGS, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, KillTimer, SetForegroundWindow, SetTimer, WM_CLOSE, WM_GETOBJECT, WM_LBUTTONDOWN, WM_MOUSEMOVE};

use super::sheet::On;
use super::{Launcher, Todo, layout, power};
use crate::config::{BarPanels, Opens, TaskbarCfg};
use crate::events::{AppEvent, WM_APP_ANIM_DONE};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::panels::{self, Open};
use crate::render::device::{NEXT_REST_MS, RESTS};
use crate::search::News;
use crate::settings::edit::{save_key, toml_array};
use crate::taskbar::bar::BarHit;
use crate::taskbar::buttons::{OpenFlyout, now_ms};
use crate::taskbar::flyout::{self, Flyout, FlyoutKind};
use crate::taskbar::geometry::Side;
use crate::taskbar::layout::Who;
use crate::taskbar::shortcuts::ShellUi;
use crate::taskbar::tip::Named;
use crate::taskbar::{Host, TIMER_REST, pins, tasks, winwatch};
use crate::ui::painter::mirror_x;

/// How far it floats from the dock, also from one whose icons grow (DIP).
const FROM_DOCK: f32 = 10.0;
const FROM_GROWING: f32 = 16.0;
/// How long after it closes its memory is given back (ms). Who opens it again soon
/// doesn't wait for another graphics device.
const REST_AFTER_MS: u32 = 20_000;
/// The pointer rests this long on a button until it is named (ms).
const TIP_AFTER_MS: u32 = 450;

/// Whether ours opens for this button or key, if the settings say so. One switch
/// is for both: they lead to the same panel.
pub fn ours(cfg: &TaskbarCfg, ui: ShellUi) -> bool {
    matches!(ui, ShellUi::Start | ShellUi::Search) && cfg.start_opens == Opens::Own
}

/// The Windows keys that the dock itself answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// The Windows key by itself, or Ctrl+Esc.
    Win,
    /// Win+S and Win+Q.
    Search,
    /// Win+D, where Windows doesn't get to see it.
    Desktop,
}

/// What a key for Start does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Open,
    Close,
    /// It is open on another screen than the pointer.
    Move,
}

/// `here`: what of ours is open on the screen the pointer is on. The Windows key
/// closes all of that; Win+S closes only Start itself.
fn answer(key: Key, here: &[Open], elsewhere: bool) -> Answer {
    if here.contains(&Open::Start) || (key == Key::Win && !here.is_empty()) {
        Answer::Close
    } else if elsewhere {
        Answer::Move
    } else {
        Answer::Open
    }
}

/// `r` (px in the window) is all that can be clicked: beside it the click is for
/// what is behind.
fn cut_to(hwnd: HWND, r: RectF) {
    unsafe {
        let shape = CreateRectRgn(r.x as i32, r.y as i32, (r.x + r.w).ceil() as i32, (r.y + r.h).ceil() as i32);
        if SetWindowRgn(hwnd, Some(shape), false) == 0 {
            let _ = DeleteObject(shape.into());
        }
    }
}

/// Asks to be told when the pointer leaves, and when it rests on something.
fn track(hwnd: HWND, flags: TRACKMOUSEEVENT_FLAGS) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: TIP_AFTER_MS };
    unsafe {
        let _ = TrackMouseEvent(&mut t);
    }
}

/// Where Start is, for as long as it is open: it floats over its button, or stands
/// in the dock's row beside the apps.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    anchor: RectI,
    screen: RectI,
    side: Side,
    gap: f32,
    row: Option<Row>,
    /// Its window, which has room for every size.
    window: RectI,
}

/// A place in the dock's row (px on the screen).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    /// The edge it stands on: the lower one of the islands, or the upper one along
    /// the top of the screen.
    edge: i32,
    /// Where it begins, and for which width (DIP) the dock has made room.
    left: i32,
    wide: f32,
    /// How large it can get (DIP).
    room: (f32, f32),
}

impl Place {
    /// `button` is what opened it, on a dock whose glass is `dock` (all px).
    fn over(button: RectI, dock: RectI, screen: RectI, scale: f32, gap: f32, side: Side) -> Place {
        // As far from the glass of the dock as from its button.
        let anchor = if side.is_vertical() { RectI { left: dock.left, right: dock.right, ..button } } else { RectI { top: dock.top, bottom: dock.bottom, ..button } };
        let mut p = Place { anchor, screen, side, gap, row: None, window: RectI::default() };
        let [a, b] = layout::largest(p.room(scale)).map(|size| p.at(size, scale));
        p.window = layout::around(a, b);
        p
    }

    /// Beside the apps, which are at `apps` and leave `wide` (DIP) of the row; it
    /// comes out of `mark`. `None`: there is too little room for that.
    fn beside(mark: RectI, apps: RectI, wide: f32, screen: RectI, scale: f32, side: Side) -> Option<Place> {
        let (edge, along) = if side == Side::Top { (apps.top, screen.bottom - apps.top) } else { (apps.bottom, apps.bottom - screen.top) };
        let room = layout::room_beside(wide, along, scale)?;
        // As wide as the screen: where in the row it stands can change.
        let far = ((layout::FAR - layout::AWAY / 2.0) * scale).round() as i32;
        let window = if side == Side::Top { RectI { bottom: screen.bottom - far, ..screen } } else { RectI { top: screen.top + far, ..screen } };
        Some(Place { anchor: mark, screen, side, gap: 0.0, row: Some(Row { edge, left: mark.left, wide: 0.0, room }), window })
    }

    fn room(&self, scale: f32) -> (f32, f32) {
        self.row.map_or_else(|| layout::room(self.anchor, self.screen, scale, self.gap, self.side), |r| r.room)
    }

    /// Where on the screen glass of this size (DIP) is (px).
    fn at(&self, size: (f32, f32), scale: f32) -> RectI {
        let Some(r) = self.row else { return layout::floats(self.anchor, size, self.screen, scale, self.gap, self.side) };
        let (w, h) = ((size.0 * scale).round() as i32, (size.1 * scale).round() as i32);
        let top = if self.side == Side::Top { r.edge } else { r.edge - h };
        RectI { left: r.left, top, right: r.left + w, bottom: top + h }
    }

    /// Glass of this size (DIP), as px in the window.
    fn inside(&self, size: (f32, f32), scale: f32) -> RectF {
        self.in_window(self.at(size, scale))
    }

    fn in_window(&self, r: RectI) -> RectF {
        RectF { x: (r.left - self.window.left) as f32, y: (r.top - self.window.top) as f32, w: r.width() as f32, h: r.height() as f32 }
    }
}

impl Host {
    /// It hangs from the button, or from the start of a dock that has none.
    fn launcher_anchor(&self, i: usize) -> RectI {
        let b = &self.bars[i];
        b.part_on_screen(BarHit::Start).or_else(|| b.part_on_screen(BarHit::Search)).unwrap_or_else(|| {
            let (r, side) = (b.body(), b.side);
            if side.is_vertical() { RectI { bottom: r.top + r.width(), ..r } } else { RectI { right: r.left + r.height(), ..r } }
        })
    }

    /// Where Start opens on dock `i`: beside the apps where the dock's panels grow out
    /// of it and there is room, else over its button.
    fn launcher_place(&mut self, i: usize) -> Place {
        // Whatever grows there now is about to close.
        self.bars[i].give_room(None);
        let (anchor, bar) = (self.launcher_anchor(i), &self.bars[i]);
        let (screen, scale, side) = (bar.monitor.rect, bar.monitor.scale, bar.side);
        let beside = (self.cfg.panels == BarPanels::Grow).then(|| bar.beside_apps()).flatten();
        beside.and_then(|(wide, apps)| Place::beside(anchor, apps, wide, screen, scale, side)).unwrap_or_else(|| {
            let gap = if self.cfg.zoom { FROM_GROWING } else { FROM_DOCK };
            Place::over(anchor, bar.body(), screen, scale, gap, side)
        })
    }

    /// Beside the apps it asks the dock for as much of the row as it needs now, and
    /// the other islands make way.
    fn ask_the_row(&mut self) {
        let (Some(l), Some(f)) = (&self.launcher, self.flyout.as_ref().filter(|f| f.is_launcher())) else { return };
        let (wide, Some(b)) = (l.size().0, self.bars.get_mut(f.bar)) else { return };
        let Some(row) = self.launcher_place.as_mut().and_then(|p| p.row.as_mut()).filter(|r| r.wide != wide) else { return };
        if let Some(((x, dip), (left, _))) = b.ask_room(Who::Guest, wide, 1.0) {
            row.left = left;
            b.give_room(Some((Who::Guest, x, dip)));
        } else {
            // More apps have come meanwhile: it keeps the end that is next to them.
            row.left += ((row.wide - wide) * b.monitor.scale).round() as i32;
        }
        row.wide = wide;
    }

    /// Its button on dock `i` was clicked. When it has only just closed, that click
    /// did it, and doesn't open it again; a key pressed again means it.
    pub(in crate::taskbar) fn click_launcher(&mut self, i: usize) {
        let last = self.last_close.as_ref().filter(|(_, b, _)| *b == i).map(|(k, _, t)| (k, *t));
        if self.launcher_open() || flyout::should_reopen(last, &FlyoutKind::Start, now_ms()) {
            self.toggle_launcher(i);
        }
    }

    /// Opens Start on dock `i`, or closes it when it is open there.
    pub(in crate::taskbar) fn toggle_launcher(&mut self, i: usize) {
        if let Some(bar) = self.flyout.as_ref().filter(|f| f.is_launcher()).map(|f| f.bar) {
            self.leave_launcher(true);
            if bar == i {
                return;
            }
        }
        self.open_launcher(i);
    }

    /// The buttons of the apps that have a window.
    fn open_apps(&self) -> HashSet<String> {
        self.tasks.groups().iter().filter(|g| !g.windows.is_empty()).map(|g| g.key.clone()).collect()
    }

    fn open_launcher(&mut self, i: usize) {
        // Whoever has the keyboard gets it back when nothing is opened.
        self.before_launcher = winwatch::had_keyboard();
        self.close_flyout();
        self.tip.hide();
        self.out_for_start(i);
        let place = self.launcher_place(i);
        let scale = self.bars[i].monitor.scale;
        let open = self.open_apps();
        let mut l = self.launcher.take().unwrap_or_else(|| Box::new(Launcher::new(&self.whole, &self.tx)));
        l.prepare(&self.dev, self.cfg.start_pinned.as_deref(), self.cfg.pinned.as_deref().unwrap_or_default(), open);
        let dev = self.launcher_dev.get_or_insert_with(|| {
            let own = self.dev.own();
            l.bring_back(&own);
            own
        });
        match Flyout::roomy(dev, &self.theme, FlyoutKind::Start, place.window, place.anchor, scale) {
            Ok(f) => {
                let hwnd = f.hwnd;
                l.opened(place.room(scale));
                let drop = place.row.map(|_| place.in_window(place.anchor));
                if let Some(at) = drop {
                    l.grows_from(at);
                }
                self.launcher = Some(l);
                self.launcher_place = Some(place);
                self.replace_flyout(OpenFlyout::launcher(f, i, place.anchor));
                if let (Some(at), Some(f)) = (drop, &mut self.flyout) {
                    // A movement begun before its window is there is over before it is seen.
                    f.flyout.show_drop(at, if place.side == Side::Top { 0.0 } else { 1.0 });
                }
                self.show_launcher();
                if let Some(f) = &self.flyout {
                    if drop.is_some() { f.flyout.appear() } else { f.flyout.show() }
                }
                winwatch::come_to_front(hwnd);
                if let Some(l) = &mut self.launcher {
                    l.search.take_keyboard(hwnd);
                    // The caret is there from now on.
                    l.chrome_old = true;
                }
                self.show_launcher();
                self.refresh_hiding();
                self.show_start_open(true);
            }
            Err(e) => {
                self.launcher = Some(l);
                log::debug(&format!("taskbar: Start failed to open: {e}"));
                self.refresh_hiding();
            }
        }
    }

    pub(in crate::taskbar) fn launcher_open(&self) -> bool {
        self.launcher_hwnd().is_some()
    }

    pub(in crate::taskbar) fn launcher_hwnd(&self) -> Option<HWND> {
        self.flyout.as_ref().filter(|f| f.is_launcher()).map(|f| f.flyout.hwnd)
    }

    /// Brings its glass in step with what there is to show.
    pub(in crate::taskbar) fn show_launcher(&mut self) {
        self.ask_the_row();
        let (Some(l), Some(f), Some(place)) = (self.launcher.as_mut(), self.flyout.as_mut().filter(|f| f.is_launcher()), self.launcher_place) else { return };
        let (scale, hwnd) = (f.flyout.scale(), f.flyout.hwnd);
        let at = place.inside(l.size(), scale);
        let on = On { dev: self.launcher_dev.as_deref().unwrap_or(&self.dev), text: &self.launcher_text, theme: &self.theme, scale };
        let drew = l.chrome_old;
        match l.show_on(f.flyout.glass(), &on, at) {
            Ok(caret) => {
                if drew {
                    let corner = (at.x.round() as i32, at.y.round() as i32);
                    l.cursor.drawn(hwnd, caret.map(|c| crate::ui::ime::in_window(c, scale, corner)));
                }
            }
            Err(e) => log::debug(&format!("taskbar: drawing Start failed: {e}")),
        }
        if f.flyout.size != l.size() {
            f.flyout.size = l.size();
            cut_to(hwnd, at);
        }
        l.tell_readers(hwnd, (at.x, at.y), scale);
    }

    /// Something in it may have changed: a picture, what is pinned.
    pub(in crate::taskbar) fn refresh_launcher(&mut self) {
        if self.launcher_hwnd().is_some() {
            self.show_launcher();
        }
    }

    /// The point `lp` of its window from the corner of the glass (DIP).
    fn launcher_point(&self, lp: LPARAM) -> (f32, f32) {
        let (Some(f), Some(place), Some(l)) = (&self.flyout, self.launcher_place, &self.launcher) else { return (0.0, 0.0) };
        let s = f.flyout.scale();
        let at = place.inside(l.size(), s);
        let (x, y) = crate::taskbar::point(lp);
        let x = (x as f32 - at.x) / s;
        (if crate::i18n::rtl() { l.size().0 - x } else { x }, (y as f32 - at.y) / s)
    }

    /// A point of the glass (DIP) on the screen (px).
    fn on_the_screen(&self, hwnd: HWND, (x, y): (f32, f32)) -> (i32, i32) {
        let (Some(f), Some(place), Some(l)) = (&self.flyout, self.launcher_place, &self.launcher) else { return (0, 0) };
        let s = f.flyout.scale();
        let at = place.inside(l.size(), s);
        let x = if crate::i18n::rtl() { l.size().0 - x } else { x };
        let mut p = POINT { x: (at.x + x * s).round() as i32, y: (at.y + y * s).round() as i32 };
        let _ = unsafe { ClientToScreen(hwnd, &mut p) };
        (p.x, p.y)
    }

    /// Messages of its window.
    pub(in crate::taskbar) fn on_launcher(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        if msg == WM_CLOSE {
            // The keyboard went elsewhere.
            self.leave_launcher(false);
            return Some(LRESULT(0));
        }
        let hwnd = self.launcher_hwnd()?;
        match msg {
            WM_GETOBJECT => {
                if crate::access::comes(hwnd, lp) {
                    self.show_launcher();
                }
                return crate::access::answer(hwnd, wp, lp);
            }
            super::super::WM_MOUSEHOVER => {
                self.name_button(hwnd);
                return Some(LRESULT(0));
            }
            super::super::WM_MOUSELEAVE => {
                self.tip.hide();
                self.flyout.as_mut()?.tracking = false;
            }
            WM_LBUTTONDOWN => self.tip.hide(),
            WM_APP_ANIM_DONE => {
                self.launcher_arrived();
                return Some(LRESULT(0));
            }
            WM_MOUSEMOVE if !self.flyout.as_ref()?.tracking => {
                track(hwnd, TME_LEAVE);
                self.flyout.as_mut()?.tracking = true;
            }
            _ => {}
        }
        let at = self.launcher_point(lp);
        let l = self.launcher.as_mut()?;
        let was = l.hover.clone();
        let reply = l.on_message(self.launcher_dev.as_deref().unwrap_or(&self.dev), hwnd, msg, wp, lp, |_| at);
        if msg == WM_MOUSEMOVE && l.hover != was {
            self.tip.hide();
            // One question names one button: it is asked again for each.
            track(hwnd, TME_HOVER | TME_LEAVE);
        }
        if reply.redraw {
            self.show_launcher();
        }
        if let Some(todo) = reply.todo {
            self.do_for_launcher(todo, hwnd);
        }
        reply.result
    }

    /// Its glass has got to its size: the shadow for that has room now.
    pub(in crate::taskbar) fn launcher_arrived(&mut self) {
        if let Some(f) = self.flyout.as_mut().filter(|f| f.is_launcher())
            && let Err(e) = f.flyout.glass().arrived()
        {
            log::debug(&format!("taskbar: Start's shadow failed: {e}"));
        }
    }

    /// The pointer rests on something: a button that is only a sign says its name.
    fn name_button(&mut self, hwnd: HWND) {
        let Some((words, r)) = self.launcher.as_ref().and_then(|l| l.tip()) else { return };
        let Some(bar) = self.flyout.as_ref().map(|f| f.bar) else { return };
        let shown = if crate::i18n::rtl() { mirror_x(r, self.launcher.as_ref().map_or(0.0, |l| l.size().0)) } else { r };
        let s = self.bars[bar].monitor.scale;
        let Some(place) = self.launcher_place else { return };
        let at = place.inside(self.launcher.as_ref().map_or((0.0, 0.0), |l| l.size()), s);
        let mut p = POINT { x: (at.x + shown.x * s) as i32, y: (at.y + shown.y * s) as i32 };
        let _ = unsafe { ClientToScreen(hwnd, &mut p) };
        let anchor = RectI { left: p.x, top: p.y, right: p.x + (shown.w * s) as i32, bottom: p.y + (shown.h * s) as i32 };
        let b = &self.bars[bar];
        self.tip.show(&self.dev, &self.text, &self.theme, &Named { text: &words, anchor, mon: &b.monitor, side: Side::Bottom, grown: false, dock: b.hwnd.0 as isize });
    }

    /// Line `id` of a menu it opened was chosen.
    pub(in crate::taskbar) fn on_launcher_picked(&mut self, id: u32) {
        let Some(hwnd) = self.launcher_hwnd() else { return };
        let Some(l) = &mut self.launcher else { return };
        let reply = l.picked(id, hwnd);
        if reply.redraw {
            self.show_launcher();
        }
        if let Some(todo) = reply.todo {
            self.do_for_launcher(todo, hwnd);
        }
    }

    /// The app `entry` was taken off this PC: it leaves the dock and Start too.
    pub(in crate::taskbar) fn app_gone(&mut self, entry: &str) {
        self.break_off_drag();
        let known = pins::Known::new(pins::keys_for);
        let is_it = |p: &String| super::goes_too((p, &known.keys(p)), (entry, &known.keys(entry)));
        let without = |list: &Option<Vec<String>>| {
            let list = list.as_ref()?;
            list.iter().any(is_it).then(|| list.iter().filter(|p| !is_it(p)).cloned().collect::<Vec<String>>())
        };
        let (dock, start) = (without(&self.cfg.pinned), without(&self.cfg.start_pinned));
        if let Some(list) = dock {
            // Off Windows' own taskbar too, or it would come back.
            pins::unpin_from_windows(entry);
            self.set_pinned(list);
        }
        if let Some(list) = start {
            self.keep_start_pins(list);
        }
        // What was kept about its button too: installed again, it is a new one.
        if let Some(key) = tasks::app_key(&known.keys(entry)) {
            self.forget_icon(&key);
            if self.cfg.hidden_apps.iter().any(|k| tasks::same_button(k, &key)) {
                self.cfg.hidden_apps.retain(|k| !tasks::same_button(k, &key));
                self.save("hidden_apps", &toml_array(&self.cfg.hidden_apps));
            }
        }
        if let Some(l) = &mut self.launcher {
            l.gone(entry);
        }
        self.refresh_launcher();
    }

    /// Start's own pins are these from now on.
    fn keep_start_pins(&mut self, list: Vec<String>) {
        if let Err(e) = save_key("taskbar", "start_pinned", &toml_array(&list)) {
            log::debug(&format!("taskbar: {e}"));
        }
        self.cfg.start_pinned = Some(list);
    }

    fn do_for_launcher(&mut self, todo: Todo, hwnd: HWND) {
        match todo {
            Todo::Close => self.leave_launcher(true),
            Todo::Opened(app) => {
                self.leave_launcher(false);
                self.opens(app.as_deref());
            }
            Todo::SavePins(list) => self.keep_start_pins(list),
            Todo::Dock(entry, on) => {
                let now = self.cfg.pinned.clone().unwrap_or_default();
                let list = if on {
                    pins::pinned_with(&now, &entry)
                } else {
                    let known = pins::Known::new(pins::keys_for);
                    // Off Windows' own taskbar too, or it would come back.
                    pins::unpin_from_windows(&entry);
                    now.into_iter().filter(|p| !known.same_app(p, &entry)).collect()
                };
                self.set_pinned(list);
            }
            Todo::Power(p) => {
                let main = self.bars.first().map_or(hwnd, |b| b.hwnd);
                self.leave_launcher(false);
                power::run(p, main);
            }
            Todo::Menu(of, lines, at) => {
                self.tip.hide();
                crate::ui::menu::show(hwnd, of, lines, Some(self.on_the_screen(hwnd, at)), &self.theme, &self.tx);
            }
        }
    }

    /// Closes it. With `back`, the window that had the keyboard before gets
    /// it again.
    pub(in crate::taskbar) fn leave_launcher(&mut self, back: bool) {
        let Some(hwnd) = self.launcher_hwnd() else { return };
        let ours = unsafe { GetForegroundWindow() } == hwnd;
        self.close_flyout();
        if let Some(h) = self.before_launcher.take().filter(|h| back && ours && winwatch::is_open(*h)) {
            unsafe {
                let _ = SetForegroundWindow(HWND(h as *mut _));
            }
        }
    }

    /// Its window is about to go, whatever for (a click on the dock, a menu in
    /// its place, another screen): what was typed goes too, or the next time
    /// a click would open something else than it shows.
    pub(in crate::taskbar) fn launcher_closes(&mut self) {
        if let (Some(hwnd), Some(l)) = (self.launcher_hwnd(), &mut self.launcher) {
            self.tip.hide();
            l.closed(&self.dev, hwnd);
            self.rests_left = RESTS;
            self.rest_in(REST_AFTER_MS);
            self.show_start_open(false);
            self.back_into_the_mark();
        }
    }

    /// From beside the apps it goes back into Start's mark, and the others come back
    /// to where they were.
    fn back_into_the_mark(&mut self) {
        let (Some(place), Some(i)) = (self.launcher_place.filter(|p| p.row.is_some()), self.flyout.as_ref().map(|f| f.bar)) else { return };
        let Some(b) = self.bars.get_mut(i) else { return };
        b.take_back(Who::Guest);
        let mark = self.launcher_anchor(i);
        if let Some(f) = &mut self.flyout {
            f.flyout.turns_into(Some(place.in_window(mark)));
        }
    }

    fn rest_in(&self, ms: u32) {
        if let Some(b) = self.bars.first() {
            unsafe {
                SetTimer(Some(b.hwnd), TIMER_REST, ms, None);
            }
        }
    }

    /// The clock was on the window of the first dock, which may be another one now:
    /// it is set again if there is still something to give back.
    pub(in crate::taskbar) fn rest_goes_on(&self) {
        if rest_waits(self.rests_left, self.launcher_hwnd().is_some()) {
            self.rest_in(REST_AFTER_MS);
        }
    }

    /// Start has been closed for a while: the memory its pictures and its glass
    /// took goes back to Windows.
    pub(in crate::taskbar) fn on_rest_timer(&mut self) {
        if let Some(b) = self.bars.first() {
            unsafe {
                let _ = KillTimer(Some(b.hwnd), TIMER_REST);
            }
        }
        if !rest_waits(self.rests_left, self.launcher_hwnd().is_some()) {
            return;
        }
        if let Some(l) = &mut self.launcher {
            l.slim();
        }
        self.launcher_text = Default::default();
        self.launcher_dev = None;
        self.dev.rest();
        self.rests_left -= 1;
        self.rest_in(NEXT_REST_MS);
    }

    pub(in crate::taskbar) fn on_launcher_news(&mut self, news: News) {
        let hwnd = self.launcher_hwnd();
        let removal = matches!(news, News::Removal { .. });
        let dev = self.launcher_dev.as_deref().unwrap_or(&self.dev);
        let changed = self.launcher.as_mut().is_some_and(|l| l.on_news(news, dev, hwnd.unwrap_or_default()));
        let Some(hwnd) = hwnd.filter(|_| changed) else { return };
        self.show_launcher();
        if removal && let Some(todo) = self.launcher.as_ref().and_then(|l| l.asks()) {
            self.do_for_launcher(todo, hwnd);
        }
    }

    /// The Windows key, or Win+S: on the screen the pointer is on.
    pub(in crate::taskbar) fn on_launcher_key(&mut self, key: Key) {
        crate::taskbar::ring::on(self, crate::taskbar::ring::Event::Used);
        let here = crate::monitors::cursor_monitor().map(|m| m.id);
        let i = self.bars.iter().position(|b| Some(&b.monitor.id) == here.as_ref()).or_else(|| self.main_bar());
        let Some(i) = i else { return };
        if key == Key::Desktop {
            return self.open_windows_ui(i, ShellUi::Desktop);
        }
        self.close_peek();
        let screen = here.unwrap_or_else(|| self.bars[i].monitor.id.clone());
        let open = panels::open_here(&screen);
        let elsewhere = self.launcher_open() && !open.contains(&Open::Start);
        match answer(key, &open, elsewhere) {
            Answer::Open | Answer::Move => self.toggle_launcher(i),
            Answer::Close => {
                // It belongs to neither of the two.
                crate::ui::menu::close();
                if self.launcher_open() {
                    self.leave_launcher(true);
                } else {
                    self.close_flyout();
                }
                // The island, and what grew out of the dock, are the App's.
                if key == Key::Win && open.iter().any(|o| matches!(o, Open::Island | Open::DockPanel)) {
                    self.tx.send(AppEvent::CloseIsland);
                }
            }
        }
    }
}

/// Whether Start still has memory to give back, in so many steps. While it is
/// `open` nothing is taken from it: it rests once it is closed.
fn rest_waits(steps: u32, open: bool) -> bool {
    steps > 0 && !open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_goes_on_giving_back_its_memory_on_a_dock_that_was_made_anew() {
        assert!((1..=RESTS).all(|steps| rest_waits(steps, false)), "whichever step was next");
        assert!(!rest_waits(0, false), "all of it is given back: no clock for nothing");
        assert!(!rest_waits(RESTS, true), "it is open");
    }

    #[test]
    fn the_button_the_magnifier_and_every_key_lead_to_the_same_panel() {
        let t = TaskbarCfg::default();
        assert!(ours(&t, ShellUi::Start) && ours(&t, ShellUi::Search));
        assert!(!ours(&t, ShellUi::QuickLinks), "a right click has a menu of its own");
        let t = TaskbarCfg { start_opens: Opens::Windows, search_opens: Opens::Own, ..t };
        assert!(!ours(&t, ShellUi::Start) && !ours(&t, ShellUi::Search), "one switch is for both");
        for key in [Key::Win, Key::Search] {
            assert_eq!(answer(key, &[], false), Answer::Open);
            assert_eq!(answer(key, &[Open::Start], false), Answer::Close);
            assert_eq!(answer(key, &[], true), Answer::Move);
        }
    }

    #[test]
    fn the_windows_key_closes_whatever_is_open_on_its_screen() {
        for open in [Open::Menu, Open::DockPanel, Open::Island] {
            assert_eq!(answer(Key::Win, &[open], false), Answer::Close, "{open:?}");
            assert_eq!(answer(Key::Search, &[open], false), Answer::Open, "{open:?}: Win+S means Start");
        }
        assert_eq!(answer(Key::Search, &[Open::Menu, Open::Start], false), Answer::Close);
        assert_eq!(answer(Key::Search, &[Open::Island], true), Answer::Move);
    }

    #[test]
    fn beside_the_apps_it_stands_on_the_edge_of_the_islands_and_keeps_its_end() {
        let screen = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let apps = RectI { left: 1300, top: 1528, right: 2000, bottom: 1588 };
        let mark = RectI { left: 1312, top: 1534, right: 1368, bottom: 1582 };
        let mut p = Place::beside(mark, apps, 1200.0, screen, 1.5, Side::Bottom).unwrap();
        // The dock says where, for each width.
        let ends = |p: &mut Place, w: f32, h: f32| {
            p.row.as_mut().unwrap().left = 1288 - (w * 1.5) as i32;
            p.at((w, h), 1.5)
        };
        let (home, found) = (ends(&mut p, 640.0, 700.0), ends(&mut p, 800.0, 480.0));
        assert_eq!((home.right, found.right, home.bottom, found.bottom), (1288, 1288, 1588, 1588));
        assert!(p.window.top > screen.top + 72 && p.window.bottom == screen.bottom, "never like a full-screen window");
        assert_eq!(p.room(1.5).0, 1200.0);
        let most = p.room(1.5).1;
        let highest = ends(&mut p, 640.0, most);
        assert!(highest.top >= p.window.top, "all of it is in the window");
        // Too many apps, or a very low screen: over the button, as ever.
        assert!(Place::beside(mark, apps, 600.0, screen, 1.5, Side::Bottom).is_none());
        assert!(Place::beside(mark, apps, 1200.0, RectI { top: 900, ..screen }, 1.5, Side::Bottom).is_none());
        let top = Place::beside(mark, RectI { top: 12, bottom: 72, ..apps }, 1200.0, screen, 1.5, Side::Top).unwrap();
        assert_eq!((top.at((640.0, 700.0), 1.5).top, top.window.top), (12, 0));
    }

    #[test]
    fn start_and_its_results_stand_on_the_same_edge() {
        let screen = RectI { left: 0, top: 0, right: 2560, bottom: 1600 };
        let dock = RectI { left: 800, top: 1528, right: 1700, bottom: 1588 };
        let button = RectI { left: 812, top: 1534, right: 868, bottom: 1582 };
        let p = Place::over(button, dock, screen, 1.5, FROM_DOCK, Side::Bottom);
        assert_eq!(p.window.bottom, dock.top - 15, "ten from the dock's glass, not from the button in it");
        let (home, found) = (p.inside((640.0, 700.0), 1.5), p.inside((800.0, 480.0), 1.5));
        assert_eq!((home.y + home.h, found.y + found.h), (p.window.height() as f32, p.window.height() as f32));
        assert!((home.x + home.w / 2.0 - found.x - found.w / 2.0).abs() <= 1.0, "it grows to both sides");
        assert!(home.y >= 0.0 && found.x >= 0.0 && found.x + found.w <= p.window.width() as f32);
        // A dock along the top: the upper edges are the same.
        let top = Place::over(RectI { top: 12, bottom: 60, ..button }, RectI { top: 8, bottom: 68, ..dock }, screen, 1.5, FROM_DOCK, Side::Top);
        assert_eq!((top.inside((640.0, 700.0), 1.5).y, top.inside((800.0, 480.0), 1.5).y), (0.0, 0.0));
        assert_eq!(top.window.top, 68 + 15);
    }
}
