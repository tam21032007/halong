//! Dragging app buttons, tray icons and what stands beside them along the dock
//! to put them in another order. The others make way as the pointer passes them.
//! Pinned apps, tray icons, gauges and Windows' signs keep their new order for
//! good; the rest, until they close. Only letting go of the button keeps it: after
//! Esc, or when something takes the pointer away, all is as it was. So it is when an
//! app is let go of beyond the line between pinned apps and the others, where the
//! pointer says that it can't be: nothing is pinned or unpinned by dragging.
//!
//! On islands a whole island hangs on the pointer (that of the apps by Start's
//! mark), above the others; with Ctrl it is the one sign, as on a long dock.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, IDC_ARROW, IDC_NO, KillTimer, LoadCursorW, SM_CXDRAG, SetCursor, SetTimer};

use super::Host;
use super::bar::BarHit;
use super::clicks::Press;
use super::haul::esc_pressed;
use super::tasks::Group;
use super::tray::order_key;
use crate::config::{StatusItem, TaskbarCfg, normalize_status_order};
use crate::layout::RectF;
use crate::settings::edit::toml_array;

/// Looks for Esc while something is dragged, on the window it is dragged in.
pub(super) const TIMER_DRAG: usize = 25;
const LOOK_MS: u32 = 60;

/// What is held.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum What {
    /// An app, by its group's key.
    App(String),
    /// A tray icon, by its order key.
    Tray(String),
    /// A gauge, a sign, the clock; the "^" button takes all tray icons along.
    Status(StatusItem),
    /// A whole island: what stands on it, and how far from its start the pointer is
    /// (px).
    Island(Vec<StatusItem>, f32),
}

/// The order that something is dragged in.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Order {
    /// The pins, as they are in the settings.
    Pins(Vec<String>),
    /// Apps that aren't pinned: nobody but `TaskList` knows it.
    Apps,
    Tray(Vec<String>),
    Status(Vec<StatusItem>),
}

/// How a drag ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Ending {
    /// The button came up: what was dragged stays there.
    LetGo,
    /// Esc, another window has the pointer, or the dock is made anew.
    BrokenOff,
}

impl Ending {
    /// The setting that is written, and its value, for a drag that found the order `was`
    /// and leaves it as it is `now`.
    pub fn writes(self, was: &Order, now: &Order) -> Option<(&'static str, String)> {
        if self == Ending::BrokenOff || was == now {
            return None;
        }
        match (was, now) {
            (_, Order::Pins(list)) => Some(("pinned", toml_array(list))),
            (_, Order::Tray(list)) => Some(("tray_order", toml_array(list))),
            (Order::Status(was), Order::Status(now)) => {
                let now = normalize_status_order(now);
                let names: Vec<String> = now.iter().map(|i| name_of(*i).to_string()).collect();
                (normalize_status_order(was) != now).then(|| ("status_order", toml_array(&names)))
            }
            _ => None,
        }
    }
}

/// The settings as they are but for a drag that found the order `was`.
fn without_drag(cfg: &TaskbarCfg, was: &Order) -> TaskbarCfg {
    let mut cfg = cfg.clone();
    match was {
        Order::Pins(list) => cfg.pinned = Some(list.clone()),
        Order::Apps => {}
        Order::Tray(list) => cfg.tray_order = list.clone(),
        Order::Status(list) => cfg.status_order = list.clone(),
    }
    cfg
}

/// Which of `now` stands where once those still there of `was` stand as they did, and
/// what has come since follows them.
pub(super) fn back_in_order<T: PartialEq>(was: &[T], now: &[T]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..now.len()).collect();
    let mut way = Vec::with_capacity(now.len());
    for w in was {
        if let Some(k) = left.iter().position(|i| now[*i] == *w) {
            way.push(left.remove(k));
        }
    }
    way.extend(left);
    way
}

/// A whole island comes along only after this (DIP): Start's mark is clicked in a
/// hurry.
const ISLAND_DRAG: f32 = 12.0;

/// What stands beside the apps, as the settings name it.
pub(super) fn item_of(hit: BarHit) -> Option<StatusItem> {
    Some(match hit {
        BarHit::Mic => StatusItem::Mic,
        BarHit::Lang => StatusItem::Language,
        BarHit::Net => StatusItem::Network,
        BarHit::Sound => StatusItem::Sound,
        BarHit::Quick => StatusItem::Quick,
        BarHit::Battery => StatusItem::Battery,
        BarHit::Clock => StatusItem::Clock,
        BarHit::Camera => StatusItem::Camera,
        BarHit::Gauge(g) => g.item(),
        BarHit::Chevron | BarHit::Tray(_) | BarHit::TrayMore => StatusItem::Tray,
        BarHit::Start | BarHit::Search | BarHit::Task(_) | BarHit::More | BarHit::Bin | BarHit::Desktop => return None,
    })
}

/// Its name in `[taskbar] status_order`.
fn name_of(item: StatusItem) -> &'static str {
    match item {
        StatusItem::Tray => "tray",
        StatusItem::Mic => "mic",
        StatusItem::Network => "network",
        StatusItem::Sound => "sound",
        StatusItem::Language => "language",
        StatusItem::Battery => "battery",
        StatusItem::Quick => "quick",
        StatusItem::Clock => "clock",
        StatusItem::Memory => "memory",
        StatusItem::Cpu => "cpu",
        StatusItem::Disk => "disk",
        StatusItem::Weather => "weather",
        StatusItem::Screentime => "screentime",
        StatusItem::Limits => "limits",
        StatusItem::Camera => "camera",
        StatusItem::Traffic => "traffic",
        StatusItem::GitHub => "github",
        StatusItem::Wallpaper => "wallpaper",
        StatusItem::Apps => "apps",
    }
}

/// Which item is where along the dock (its middle): each once, the tray icons
/// together.
fn items_along(hits: &[(RectF, BarHit)], vertical: bool) -> Vec<(StatusItem, f32)> {
    let mut spans: Vec<(StatusItem, f32, f32)> = Vec::new();
    for (r, h) in hits {
        let Some(item) = item_of(*h) else { continue };
        let (a, b) = if vertical { (r.y, r.y + r.h) } else { (r.x, r.x + r.w) };
        match spans.iter_mut().find(|s| s.0 == item) {
            Some(s) => (s.1, s.2) = (s.1.min(a), s.2.max(b)),
            None => spans.push((item, a, b)),
        }
    }
    spans.into_iter().map(|(i, a, b)| (i, (a + b) / 2.0)).collect()
}

/// `order` once `item` is held at `pos`: it comes before the first other whose
/// middle is further along, else after the last one. What doesn't show stays
/// beside the neighbour it had.
fn order_at(order: &[StatusItem], along: &[(StatusItem, f32)], item: StatusItem, pos: f32) -> Vec<StatusItem> {
    let place = |list: &[StatusItem], i: StatusItem| list.iter().position(|o| *o == i);
    let mut list: Vec<StatusItem> = order.iter().copied().filter(|o| *o != item).collect();
    let others = along.iter().filter(|(i, _)| *i != item);
    let next = others.clone().filter(|(_, m)| *m > pos).min_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(i, _)| place(&list, *i));
    let last = others.max_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(i, _)| place(&list, *i)).map(|i| i + 1);
    let at = next.or(last).unwrap_or(list.len());
    list.insert(at, item);
    list
}

/// `order` once an island with the items `held` has its middle at `pos`, among
/// `others` (what stands on each, and its middle): all of it comes before the
/// first of them that is further along, else after the last one.
fn order_with_island(order: &[StatusItem], others: &[(Vec<StatusItem>, f32)], held: &[StatusItem], pos: f32) -> Vec<StatusItem> {
    let mut list: Vec<StatusItem> = order.iter().copied().filter(|o| !held.contains(o)).collect();
    let its: Vec<StatusItem> = order.iter().copied().filter(|o| held.contains(o)).collect();
    let places = |items: &[StatusItem]| list.iter().enumerate().filter(|(_, o)| items.contains(o)).map(|(i, _)| i).collect::<Vec<_>>();
    let next = others.iter().filter(|(_, m)| *m > pos).min_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(items, _)| places(items).into_iter().min());
    let last = others.iter().max_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(items, _)| places(items).into_iter().max()).map(|i| i + 1);
    let at = next.or(last).unwrap_or(list.len());
    list.splice(at..at, its);
    list
}

/// The button a pointer at `pos` (along the dock) is on, the ends reaching
/// to infinity.
pub fn slot_at(cells: &[RectF], pos: f32, vertical: bool) -> Option<usize> {
    let end = |r: &RectF| if vertical { r.y + r.h } else { r.x + r.w };
    let last = cells.len().checked_sub(1)?;
    Some(cells.iter().position(|r| pos < end(r)).unwrap_or(last))
}

/// The tray order after icon `from` is dragged to `to`, on the dock or (`in_more`)
/// in the "^" flyout: the dock's icons, then the flyout's, then those of apps
/// not running now, as `before` had them.
pub fn tray_order_after(dock: &[String], more: &[String], before: &[String], in_more: bool, from: usize, to: usize) -> Vec<String> {
    let (dock, more) = if in_more { (dock.to_vec(), moved(more, from, to)) } else { (moved(dock, from, to), more.to_vec()) };
    let mut all = [dock, more].concat();
    let away: Vec<String> = before.iter().filter(|k| !all.contains(k)).cloned().collect();
    all.extend(away);
    all
}

/// What becomes of the row of apps while one is dragged.
#[derive(Clone, PartialEq, Debug)]
enum Step {
    /// It stands where the pointer is.
    Stays,
    /// Pinned apps stay in front of the others: it can't go there.
    Blocked,
    /// The pin in this place goes to that one: places among all pins, of which a dock
    /// may show only some.
    Pin(usize, usize),
    /// It goes where the app with this key is; neither is pinned.
    App(String),
}

/// The app `key` is dragged, and the pointer is over button `to` of the `groups` the
/// dock shows.
fn step(groups: &[Group], key: &str, to: usize) -> Step {
    let (Some(from), Some(target)) = (groups.iter().position(|g| g.key == key), groups.get(to)) else { return Step::Stays };
    match (groups[from].pin, target.pin) {
        _ if from == to => Step::Stays,
        (Some(a), Some(b)) => Step::Pin(a, b),
        (None, None) => Step::App(target.key.clone()),
        _ => Step::Blocked,
    }
}

/// `list` with the item at `from` moved to `to`.
pub fn moved<T: Clone>(list: &[T], from: usize, to: usize) -> Vec<T> {
    let mut v = list.to_vec();
    if from < v.len() && to < v.len() {
        let item = v.remove(from);
        v.insert(to, item);
    }
    v
}

/// The pointer says that something can't be let go of there. Nobody else changes it
/// while a window of ours holds it (`SetCapture`).
fn show_pointer(blocked: bool) {
    unsafe {
        if let Ok(c) = LoadCursorW(None, if blocked { IDC_NO } else { IDC_ARROW }) {
            SetCursor(Some(c));
        }
    }
}

impl Host {
    /// Whether what is pressed in this window hangs on the pointer, which is now at `at`
    /// (client px): from some way off it does. `Some(true)`: from this moment on.
    fn hangs(&mut self, hwnd: HWND, at: (i32, i32), scale: f32) -> Option<bool> {
        let p = self.clicks.now().filter(|p| p.window == hwnd.0 as isize)?;
        let what = p.what.clone()?;
        if p.is_drag() {
            return Some(false);
        }
        let far = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(4) * 2;
        let far = if matches!(what, What::Island(..)) { far.max((ISLAND_DRAG * scale) as i32) } else { far };
        if (at.0 - p.at.0).abs().max((at.1 - p.at.1).abs()) < far {
            return None;
        }
        let was = self.order_of(&what);
        self.clicks.hang(was);
        // An earlier press doesn't count.
        esc_pressed();
        unsafe {
            SetCapture(hwnd);
            SetTimer(Some(hwnd), TIMER_DRAG, LOOK_MS, None);
        }
        self.tip.hide();
        Some(true)
    }

    /// The order that `what` is about to be dragged in.
    fn order_of(&mut self, what: &What) -> Order {
        match what {
            What::App(key) if self.tasks.groups().iter().any(|g| g.key == *key && g.pin.is_some()) => Order::Pins(self.cfg.pinned.clone().unwrap_or_default()),
            What::App(_) => {
                self.tasks.hold_order();
                Order::Apps
            }
            What::Tray(_) => Order::Tray(self.cfg.tray_order.clone()),
            What::Status(_) | What::Island(..) => Order::Status(self.cfg.status_order.clone()),
        }
    }

    /// The same order as it is now.
    fn order_now(&self, was: &Order) -> Order {
        match was {
            Order::Pins(_) => Order::Pins(self.cfg.pinned.clone().unwrap_or_default()),
            Order::Apps => Order::Apps,
            Order::Tray(_) => Order::Tray(self.cfg.tray_order.clone()),
            Order::Status(_) => Order::Status(self.cfg.status_order.clone()),
        }
    }

    /// The pointer moved in the "^" flyout with the button down on an icon, and is over
    /// icon `over`.
    pub(super) fn flyout_drag(&mut self, hwnd: HWND, at: (i32, i32), over: Option<usize>) {
        if self.hangs(hwnd, at, 1.0).is_none() {
            return;
        }
        let Some(What::Tray(key)) = self.clicks.now().and_then(|p| p.what.as_ref()) else { return };
        let from = self.tray_view.more.iter().position(|ic| order_key(ic) == *key);
        if let (Some(from), Some(to)) = (from, over) {
            self.move_tray_icon(true, from, to);
        }
    }

    /// What of dock `i` comes along when it is pressed on `hit`, at `x` (client px),
    /// and pulled.
    pub(super) fn can_drag(&self, i: usize, hit: BarHit, x: i32) -> Option<What> {
        match hit {
            BarHit::Task(g) => self.bar_groups(i).get(g).map(|g| What::App(g.key.clone())),
            BarHit::Tray(k) => self.tray_view.shown.get(k).map(|ic| What::Tray(order_key(ic))),
            hit => {
                let alone = !self.bars[i].is_islands() || crate::ui::focus::is_held(VK_CONTROL);
                let island = || {
                    let (g, from) = self.bars[i].island_begins(hit)?;
                    let items = self.bars[i].items_on(g);
                    (!items.is_empty()).then(|| What::Island(items, x as f32 - from))
                };
                if alone || hit == BarHit::Search { item_of(hit).map(What::Status) } else { island() }
            }
        }
    }

    /// Whether a whole island hangs on the pointer: that isn't over any icon then.
    pub(super) fn drags_island(&self) -> bool {
        self.clicks.now().is_some_and(|p| p.is_drag() && matches!(p.what, Some(What::Island(..))))
    }

    /// Whether something of dock `i` is being dragged: it stays out for that.
    pub(super) fn drags_on(&self, i: usize) -> bool {
        self.clicks.now().is_some_and(|p| p.is_drag() && p.window == self.bars[i].hwnd.0 as isize)
    }

    /// The pointer moved with the button down; whether a drag is on.
    pub(super) fn on_drag(&mut self, i: usize, x: i32, y: i32) -> bool {
        let Some(begins) = self.hangs(self.bars[i].hwnd, (x, y), self.bars[i].monitor.scale) else { return false };
        if begins {
            self.close_peek();
            self.close_panels();
            self.bars[i].press(None, &self.theme);
            if self.drags_island() {
                self.move_lens(i, None);
            }
        }
        self.drag_to(i, x, y);
        true
    }

    fn drag_to(&mut self, i: usize, x: i32, y: i32) {
        let Some(what) = self.clicks.now().and_then(|p| p.what.clone()) else { return };
        let vertical = self.side.is_vertical();
        let pos = if vertical { y } else { x } as f32 / self.bars[i].monitor.scale;
        let key = match what {
            What::App(key) => {
                self.bars[i].carry(&self.dev, &self.text, &self.theme, &key, x);
                key
            }
            What::Tray(key) => return self.drag_tray_to(i, &key, pos, vertical),
            What::Status(item) => return self.drag_item_to(i, item, pos, vertical),
            What::Island(items, grip) => return self.drag_island_to(i, &items, x as f32 - grip),
        };
        let Some(to) = slot_at(&self.bars[i].parts.tasks, pos - self.bars[i].apps_aside(), vertical) else { return };
        let step = step(&self.bar_groups(i), &key, to);
        if self.clicks.block(step == Step::Blocked) {
            show_pointer(step == Step::Blocked);
        }
        match step {
            Step::Stays | Step::Blocked => return,
            Step::Pin(a, b) => {
                self.cfg.pinned = Some(moved(&self.cfg.pinned.clone().unwrap_or_default(), a, b));
                // The same pins in another order: nothing to read again, which
                // could hold up the drag at every step (#183).
                self.tasks.move_pin(a, b);
            }
            Step::App(target) => self.tasks.move_group(&key, &target),
        }
        self.redraw_all();
        self.set_hover(i, Some(BarHit::Task(to)));
    }

    fn drag_tray_to(&mut self, i: usize, key: &str, pos: f32, vertical: bool) {
        let Some(to) = slot_at(&self.bars[i].parts.tray, pos, vertical) else { return };
        let Some(from) = self.tray_view.shown.iter().position(|ic| order_key(ic) == key) else { return };
        if from == to {
            return;
        }
        self.move_tray_icon(false, from, to);
        self.redraw_tray_bars();
        self.set_hover(i, Some(BarHit::Tray(to)));
    }

    /// A gauge or a sign goes to where the pointer is; its neighbours make way,
    /// which on islands is a movement of their glass.
    fn drag_item_to(&mut self, i: usize, item: StatusItem, pos: f32, vertical: bool) {
        let order = normalize_status_order(&self.cfg.status_order);
        let new = order_at(&order, &items_along(&self.bars[i].hits, vertical), item, pos);
        if new != order {
            self.take_order(new);
        }
    }

    /// The island with `items` hangs on the pointer and begins at `left` (px): the
    /// others glide aside as its middle passes theirs.
    fn drag_island_to(&mut self, i: usize, items: &[StatusItem], left: f32) {
        let b = &mut self.bars[i];
        let Some(first) = items.first() else { return };
        b.carry_island(Some((*first, left)));
        let others: Vec<_> = b.islands_along().into_iter().filter(|(on, _)| !on.contains(first)).collect();
        let half = b.island_width(*first).unwrap_or_default() / 2.0;
        let order = normalize_status_order(&self.cfg.status_order);
        let new = order_with_island(&order, &others, items, left + half);
        if new != order {
            self.take_order(new);
        }
    }

    fn take_order(&mut self, new: Vec<StatusItem>) {
        self.cfg.status_order = new;
        for b in &mut self.bars {
            b.set_status_layout(&self.cfg);
        }
        self.redraw_all();
    }

    /// What hangs on the pointer is let go of. `p` is over already (`Clicks::take`), or
    /// giving the pointer back would end it once more.
    pub(super) fn end_drag(&mut self, p: Press, how: Ending) {
        let hwnd = HWND(p.window as *mut _);
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_DRAG);
            // Another window may have it by now.
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        if p.blocked {
            show_pointer(false);
        }
        let Some(was) = p.was else { return };
        if let Some((key, value)) = how.writes(&was, &self.order_now(&was)) {
            self.save(key, &value);
        }
        match how {
            Ending::LetGo => self.tasks.keep_order(),
            Ending::BrokenOff => self.put_back(was),
        }
        // Now it swings into its place, wherever that is.
        for b in &mut self.bars {
            b.put_down();
            b.carry_island(None);
        }
        // Something else may be under the pointer: its next move says what.
        if how == Ending::BrokenOff
            && let Some(i) = self.bar_index(hwnd)
        {
            self.set_hover(i, None);
        }
    }

    /// Everything is where it was before the drag, but for what has come or gone since.
    fn put_back(&mut self, was: Order) {
        if was != Order::Apps && was == self.order_now(&was) {
            return;
        }
        match was {
            Order::Pins(was) => {
                let now = self.cfg.pinned.clone().unwrap_or_default();
                let way = back_in_order(&was, &now);
                self.cfg.pinned = Some(way.iter().filter_map(|i| now.get(*i).cloned()).collect());
                self.tasks.order_pins(&way);
                self.redraw_all();
            }
            Order::Apps => {
                self.tasks.put_order_back();
                self.redraw_all();
            }
            Order::Tray(was) => {
                self.cfg.tray_order = was;
                self.refresh_tray();
                self.refresh_overflow();
                self.redraw_tray_bars();
            }
            Order::Status(was) => self.take_order(was),
        }
    }

    /// Whether a drag goes on with these settings: they are what they were when it began.
    /// So does the next one when the settings come back that the last one has written.
    pub(super) fn drag_goes_on(&self, cfg: &TaskbarCfg) -> bool {
        self.clicks.now().and_then(|p| p.was.as_ref()).is_some_and(|was| without_drag(&self.cfg, was) == *cfg)
    }

    /// Esc by itself breaks a drag off. Where the hook runs it takes the key
    /// (`numkeys`); this is for a copy without one, and for keys no hook is told of.
    pub(super) fn on_drag_timer(&mut self) {
        let held = |k: &VIRTUAL_KEY| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0;
        if esc_pressed() && ![VK_CONTROL, VK_MENU, VK_SHIFT].iter().any(held) {
            self.break_off_drag();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::taskbar::tasks::{PinKeys, TaskList};

    #[test]
    fn the_pointer_is_always_over_some_button() {
        let cells: Vec<RectF> = (0..3).map(|i| RectF { x: 0.0, y: 50.0 + 36.0 * i as f32, w: 36.0, h: 36.0 }).collect();
        assert_eq!(slot_at(&cells, 0.0, true), Some(0));
        assert_eq!(slot_at(&cells, 100.0, true), Some(1));
        assert_eq!(slot_at(&cells, 900.0, true), Some(2));
        assert_eq!(slot_at(&[], 10.0, true), None);
    }

    #[test]
    fn a_tray_drag_keeps_the_order_of_the_other_place_and_of_apps_not_running() {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let (dock, more, before) = (v(&["a", "b"]), v(&["c", "d", "e"]), v(&["gone", "a", "b", "c", "d", "e"]));
        // In the "^" flyout: e goes first there.
        assert_eq!(tray_order_after(&dock, &more, &before, true, 2, 0), v(&["a", "b", "e", "c", "d", "gone"]));
        // On the dock.
        assert_eq!(tray_order_after(&dock, &more, &before, false, 0, 1), v(&["b", "a", "c", "d", "e", "gone"]));
    }

    use StatusItem::*;

    #[test]
    fn a_gauge_goes_where_the_pointer_is_and_hidden_neighbours_stay_together() {
        let order = crate::config::DEFAULT_STATUS_ORDER;
        // On the dock: processor, memory, network, clock, plans.
        let along = [(Cpu, 60.0), (Memory, 200.0), (Network, 300.0), (Clock, 400.0), (Limits, 500.0)];
        let shown = |list: &[StatusItem]| list.iter().copied().filter(|i| along.iter().any(|a| a.0 == *i)).collect::<Vec<_>>();
        assert_eq!(order_at(&order, &along, Cpu, 60.0), order, "it hasn't left its place");
        assert_eq!(shown(&order_at(&order, &along, Cpu, 190.0)), [Cpu, Memory, Network, Clock, Limits], "not past its middle yet");
        let moved = order_at(&order, &along, Cpu, 210.0);
        assert_eq!(shown(&moved), [Memory, Cpu, Network, Clock, Limits]);
        assert_eq!(moved.len(), order.len(), "nothing is lost");
        assert_eq!(shown(&order_at(&order, &along, Cpu, 900.0)), [Memory, Network, Clock, Limits, Cpu]);
        assert_eq!(shown(&order_at(&order, &along, Limits, 0.0)), [Limits, Cpu, Memory, Network, Clock]);
        // Back again: as before, the drive beside the memory too.
        let back = order_at(&moved, &[(Memory, 60.0), (Cpu, 200.0), (Network, 300.0)], Cpu, 10.0);
        assert_eq!(back, order);
    }

    #[test]
    fn a_whole_island_goes_past_the_others_with_all_that_stands_on_it() {
        let order = crate::config::DEFAULT_STATUS_ORDER;
        let signs = vec![Weather, Network, Sound, Battery, Clock];
        let others = [(vec![Apps], 300.0), (vec![Cpu, Memory], 700.0), (vec![Limits], 1200.0)];
        let shown = |list: &[StatusItem]| list.iter().copied().filter(|i| signs.contains(i) || others.iter().any(|o| o.0.contains(i))).collect::<Vec<_>>();
        let to = |pos| shown(&order_with_island(&order, &others, &signs, pos));
        assert_eq!(to(1000.0), [Apps, Cpu, Memory, Weather, Network, Sound, Battery, Clock, Limits], "where it was");
        assert_eq!(to(690.0), [Apps, Weather, Network, Sound, Battery, Clock, Cpu, Memory, Limits]);
        assert_eq!(to(10.0), [Weather, Network, Sound, Battery, Clock, Apps, Cpu, Memory, Limits], "before the apps too");
        assert_eq!(to(2000.0), [Apps, Cpu, Memory, Limits, Weather, Network, Sound, Battery, Clock]);
        assert_eq!(order_with_island(&order, &others, &signs, 10.0).len(), order.len(), "nothing is lost");
        // The apps themselves.
        let others = [(vec![Cpu, Memory], 700.0), (signs.clone(), 1000.0), (vec![Limits], 1200.0)];
        assert_eq!(order_with_island(&order, &others, &[Apps], 1100.0).iter().position(|i| *i == Apps), order.iter().position(|i| *i == Clock));
    }

    #[test]
    fn the_tray_icons_go_together_and_every_name_can_be_read_back() {
        let r = |x: f32| RectF { x, y: 0.0, w: 30.0, h: 40.0 };
        let hits = [(r(0.0), BarHit::Task(0)), (r(100.0), BarHit::Chevron), (r(130.0), BarHit::Tray(0)), (r(160.0), BarHit::Tray(1)), (r(190.0), BarHit::Clock)];
        assert_eq!(items_along(&hits, false), [(Tray, 145.0), (Clock, 205.0)]);
        for item in crate::config::DEFAULT_STATUS_ORDER {
            let c = crate::config::parse(&format!("[taskbar]\nstatus_order = [\"{}\"]", name_of(item))).unwrap();
            assert_eq!(c.taskbar.status_order, [item]);
        }
    }

    #[test]
    fn a_broken_off_drag_leaves_what_came_and_went_meanwhile() {
        let back = |was: &str, now: &str| {
            let now: Vec<char> = now.chars().collect();
            back_in_order(&was.chars().collect::<Vec<_>>(), &now).into_iter().map(|i| now[i]).collect::<String>()
        };
        assert_eq!(back("abc", "bca"), "abc");
        assert_eq!(back("abc", "bda"), "abd", "c has gone, d is new");
        assert_eq!((back("abc", ""), back("", "ba")), (String::new(), "ba".into()));
        assert_eq!(back("aba", "baa"), "aba", "one that is there twice stays there twice");
    }

    /// Pins as a drag has them: the list in the settings, and what the dock knows of it.
    struct Pins {
        list: Vec<String>,
        tasks: TaskList,
        hidden: Vec<String>,
    }

    impl Pins {
        /// Those in `named` say which app they are, the others nothing at all.
        fn new(all: &str, named: &str, hidden: &str) -> Pins {
            let list: Vec<String> = all.chars().map(String::from).collect();
            let keys = list.iter().map(|p| PinKeys { aumid: named.contains(p.as_str()).then(|| p.clone()), exe: None }).collect();
            let mut tasks = TaskList::new();
            tasks.set_pins(keys, &list);
            let hidden = tasks.groups().iter().filter(|g| hidden.contains(&list[g.pin.unwrap()])).map(|g| g.key.clone()).collect();
            Pins { list, tasks, hidden }
        }

        fn shown(&self) -> Vec<Group> {
            crate::taskbar::tasks::without_hidden(self.tasks.groups(), &self.hidden)
        }

        /// What the buttons open, one after the other.
        fn row(&self) -> String {
            self.shown().iter().map(|g| self.list[g.pin.unwrap()].as_str()).collect()
        }

        /// As `Host::drag_to` does it, with the key the press has had all the time.
        fn drag(&mut self, key: &str, to: usize) {
            if let Step::Pin(a, b) = step(&self.shown(), key, to) {
                self.list = moved(&self.list, a, b);
                self.tasks.move_pin(a, b);
            }
        }

        /// As `Host::put_back`.
        fn cancel(&mut self, was: &[String]) {
            let way = back_in_order(was, &self.list);
            self.list = way.iter().map(|i| self.list[*i].clone()).collect();
            self.tasks.order_pins(&way);
        }
    }

    #[test]
    fn a_positional_pin_survives_two_moves() {
        // None of them names an app; then one does.
        for named in ["", "y"] {
            let mut p = Pins::new("xyz", named, "");
            let (was, x) = (p.list.clone(), p.shown()[0].key.clone());
            p.drag(&x, 1);
            assert_eq!(p.row(), "yxz", "{named:?}");
            p.drag(&x, 2);
            assert_eq!((p.row().as_str(), p.list.concat().as_str()), ("yzx", "yzx"), "{named:?}: it is still x");
            p.cancel(&was);
            assert_eq!((p.row().as_str(), p.list.concat().as_str()), ("xyz", "xyz"), "{named:?}");
        }
        // One between them isn't on the dock, and stays among the pins.
        let mut p = Pins::new("xhyz", "h", "h");
        let (was, x) = (p.list.clone(), p.shown()[0].key.clone());
        assert_eq!(p.row(), "xyz");
        p.drag(&x, 1);
        p.drag(&x, 2);
        assert_eq!((p.row().as_str(), p.list.concat().as_str()), ("yzx", "hyzx"));
        p.cancel(&was);
        assert_eq!((p.row().as_str(), p.list.concat().as_str()), ("xyz", "xhyz"));
    }

    #[test]
    fn pin_boundary_is_symmetric() {
        let g = |key: &str, pin| Group { key: key.into(), pin, windows: vec![1], flashing: false };
        let row = [g("p", Some(0)), g("q", Some(1)), g("a", None), g("b", None)];
        assert_eq!((step(&row, "q", 2), step(&row, "a", 1)), (Step::Blocked, Step::Blocked), "either way");
        assert_eq!((step(&row, "p", 3), step(&row, "b", 0)), (Step::Blocked, Step::Blocked));
        // Back among its own it goes on, and where it stands is no line.
        assert_eq!((step(&row, "q", 0), step(&row, "a", 3)), (Step::Pin(1, 0), Step::App("b".into())));
        assert_eq!((step(&row, "q", 1), step(&row, "a", 2)), (Step::Stays, Step::Stays));
        // Nobody is there, or the app has closed meanwhile.
        assert_eq!((step(&row, "q", 9), step(&row, "gone", 1)), (Step::Stays, Step::Stays));
    }

    #[test]
    fn a_new_order_is_written_once_it_is_another_one() {
        let order = |first: &[StatusItem]| Order::Status(first.to_vec());
        assert_eq!(Ending::LetGo.writes(&order(&[]), &order(&crate::config::DEFAULT_STATUS_ORDER)), None, "the usual order, written out");
        let (key, value) = Ending::LetGo.writes(&order(&[]), &order(&[Clock, Apps])).unwrap();
        assert!(key == "status_order" && value.starts_with(r#"["clock", "apps""#), "{value}");
        assert_eq!(Ending::BrokenOff.writes(&order(&[]), &order(&[Clock, Apps])), None);
        assert_eq!(Ending::LetGo.writes(&Order::Apps, &Order::Apps), None, "apps that aren't pinned: until they close");
    }

    #[test]
    fn what_the_last_drag_wrote_does_not_end_the_next() {
        let v = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
        // "a" went to the end and was written; now "b" is on its way there too.
        let written = TaskbarCfg { pinned: Some(v("bca")), ..TaskbarCfg::default() };
        let now = TaskbarCfg { pinned: Some(v("cba")), ..written.clone() };
        assert_eq!(without_drag(&now, &Order::Pins(v("bca"))), written, "it goes on");
        assert_ne!(without_drag(&now, &Order::Pins(v("bca"))), TaskbarCfg { zoom: !written.zoom, ..written.clone() });
        let tray = TaskbarCfg { tray_order: v("yx"), ..written.clone() };
        assert_eq!(without_drag(&tray, &Order::Tray(Vec::new())), written);
        let status = TaskbarCfg { status_order: vec![Clock, Apps], ..written.clone() };
        assert_eq!(without_drag(&status, &Order::Status(written.status_order.clone())), written);
        assert_eq!(without_drag(&written, &Order::Apps), written);
    }

    #[test]
    fn the_others_make_way() {
        assert_eq!(moved(&["a", "b", "c", "d"], 0, 2), ["b", "c", "a", "d"]);
        assert_eq!(moved(&["a", "b", "c", "d"], 3, 1), ["a", "d", "b", "c"]);
        assert_eq!(moved(&["a"], 0, 4), ["a"]);
    }
}
