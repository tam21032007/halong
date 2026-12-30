//! Keys that ask something of the island, and opening it on a tab from
//! elsewhere: hotkeys, the keys taken over from Windows (`[keys]`), Caps Lock,
//! the dock and Search. And the open island without a mouse: one opened with a
//! key has the keyboard until it is closed; Tab and the arrows go through what
//! can be clicked, Enter and Space click it, Esc closes.

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_APPS, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_F10, VK_LMENU, VK_RCONTROL, VK_RETURN, VK_RMENU, VK_SHIFT, VK_SPACE, VK_TAB};

use super::*;
use crate::controls::panel::CtlAction;
use crate::taskbar::numkeys::{self, Ask, Wants};
use crate::ui::field::Keyboard;
use crate::ui::focus;
use crate::ui::hover::{Shape, look};
use crate::ui::scroll::ScrollInfo;

/// What it remembers.
#[derive(Default)]
pub(super) struct State {
    /// The keyboard, while the island was opened with a key.
    keyboard: Keyboard,
    by_key: bool,
    /// Where the ring is.
    ring: Option<Ring>,
    /// The key did something: what it types isn't meant.
    used: bool,
}

/// The ring around what Enter would click.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Ring {
    rect: RectF,
    action: Action,
}

impl Ring {
    /// Finds that thing where it is now, or forgets it when it is gone. What the
    /// ring goes around, and its corners: the compositor has the ring itself, which
    /// glides there.
    pub fn settle(ring: &mut Option<Ring>, hits: &[HitRegion], shapes: &[Shape]) -> Option<(RectF, f32)> {
        let was = ring.take()?;
        let now: Vec<(RectF, &Action)> = hits.iter().map(|h| (h.rect, &h.action)).collect();
        let i = focus::again(&now, &(was.rect, &was.action))?;
        *ring = Some(Ring::around(&hits[i]));
        Some(look(hits[i].rect, shapes))
    }

    fn around(h: &HitRegion) -> Ring {
        Ring { rect: h.rect, action: h.action.clone() }
    }
}

/// What on the open island is typed into just now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Typing {
    Nothing,
    /// A box of one line, which knows no Tab.
    Line,
    /// A note.
    Page,
}

/// What a key means on the open island.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Meant {
    /// The ring goes on, or back.
    Step(isize),
    Go((f32, f32)),
    Click,
    /// The next tab, or the one before.
    Turn(isize),
    /// The island's menu, as a right click has it: the way to Settings.
    Menu,
    Close,
    /// The open tab's own.
    Theirs,
}

/// `own`: the open tab goes through its list by itself (`Panel::own_keys`).
fn meant(key: VIRTUAL_KEY, ring: bool, own: bool, typing: Typing, shift: bool, ctrl: bool, mirrored: bool) -> Meant {
    let by = if shift { -1 } else { 1 };
    match key {
        VK_TAB if ctrl => Meant::Turn(by),
        VK_TAB | VK_APPS if own && !ring => Meant::Theirs,
        // In a note it is typed.
        VK_TAB if typing != Typing::Page || ring => Meant::Step(by),
        VK_ESCAPE if typing == Typing::Nothing => Meant::Close,
        VK_RETURN | VK_SPACE if ring => Meant::Click,
        VK_APPS => Meant::Menu,
        _ => match focus::arrow(key, mirrored) {
            Some(way) if ring => Meant::Go(way),
            _ => Meant::Theirs,
        },
    }
}

/// Whether a system key is Shift+F10.
pub(super) fn asks_menu(wparam: WPARAM) -> bool {
    wparam.0 as u16 == VK_F10.0 && focus::is_held(VK_SHIFT)
}

/// Which of `hits` Tab stops at, by their places: the open tab's button stands
/// for all of them (the arrows go through the others), and what can't be
/// clicked is no stop.
fn stops(hits: &[HitRegion], open: PanelId) -> Vec<usize> {
    let rects: Vec<RectF> = hits.iter().map(|h| h.rect).collect();
    focus::uncovered(&rects).into_iter().filter(|&i| !matches!(hits[i].action, Action::SelectTab(t) if t != open)).collect()
}

/// Where Tab begins with no ring yet (a place in `stops`): behind the box that
/// is typed into, or with the first thing on the tab, not the row above it.
fn begins(hits: &[HitRegion], stops: &[usize], box_open: bool, by: isize) -> Option<usize> {
    if by < 0 {
        return focus::step(None, by, stops.len());
    }
    let place = |f: &dyn Fn(&Action) -> bool| stops.iter().position(|&i| f(&hits[i].action));
    let boxed = place(&is_typing_box).filter(|_| box_open).map(|i| (i + 1) % stops.len());
    boxed.or_else(|| place(&|a| !matches!(a, Action::SelectTab(_) | Action::Update))).or_else(|| focus::step(None, by, stops.len()))
}

/// Whether the ring at `from` first scrolls the tab before it goes to `to`: it
/// is in the part that scrolls, there is more that way, and `to` (if there is
/// any) isn't in it. How far, then. Pages with dots of their own aren't
/// scrolled: their dots can be pressed.
fn scrolls(info: Option<ScrollInfo>, from: RectF, to: Option<RectF>, forward: bool) -> Option<f32> {
    let info = info.filter(|i| i.bar)?;
    let inside = |r: RectF| info.view.contains(r.x + r.w / 2.0, r.y + r.h / 2.0);
    if !inside(from) || to.is_some_and(inside) {
        return None;
    }
    let room = if forward { info.max() - info.offset } else { info.offset };
    // Not so far that what is lit gets out of sight.
    let len = if info.horizontal { info.view.w } else { info.view.h };
    (room > 0.5).then(|| room.min(len * 0.4) * if forward { 1.0 } else { -1.0 })
}

/// What asking for a tab from elsewhere does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The island opens straight onto it.
    Open(usize),
    /// It is open on another one.
    Turn,
    /// Asked for a second time, it closes, as Windows' own panels do.
    Close,
    /// The tab is switched off, or the island may not open now.
    Cannot,
}

/// `tab`: its place, if it is there; `may`: the island may open; `open`: the
/// tab the island is open on.
fn step(tab: Option<usize>, may: bool, open: Option<usize>) -> Step {
    match (tab.filter(|_| may), open) {
        (None, _) => Step::Cannot,
        (Some(t), Some(o)) if t == o => Step::Close,
        (Some(_), Some(_)) => Step::Turn,
        (Some(t), None) => Step::Open(t),
    }
}

/// Whether to listen for Caps Lock at `size`. Not on the open island, which
/// shows no popups: Windows doesn't call a program's own keyboard hooks while
/// it listens like this and has the keyboard, so Win+1 to Win+9 would go to
/// the hidden taskbar. The same goes for our other windows (`ours_in_front`:
/// the dock's Start and Search, Settings) while we take keys at all: the
/// Windows key pressed twice would close our Start and open Windows'.
fn listens_for_caps(popup: bool, size: SizeClass, ours_in_front: bool) -> bool {
    popup && size != SizeClass::Expanded && !ours_in_front
}

/// Which of Windows' keys open ours: those switched on, each only while there is
/// something for it to open. `tabs`: those there are; `may`: the island may open
/// now; `dock`: ours is in the place of Windows' taskbar.
fn wants(cfg: &Config, tabs: &[PanelId], may: bool, dock: bool) -> Wants {
    let (k, has) = (&cfg.keys, |id| may && tabs.contains(&id));
    Wants::default()
        .and(Wants::CLIPS, k.clips && cfg.clipboard.enabled && has(PanelId::Clipboard))
        .and(Wants::QUICK, k.quick && has(PanelId::Controls))
        .and(Wants::NOTES, k.notifications && has(PanelId::Notifications))
        .and(Wants::SOUND, k.sound && has(PanelId::Controls))
        // A window, with or without a dock; over a game it stays Windows' too.
        .and(Wants::SETTINGS, k.settings && may)
        // Otherwise Windows' own taskbar is there, and has them.
        .and(Wants::TRAY, k.tray && dock)
}

/// Ends what takes keys, before the app does: a thread still there then can't
/// be waited for any more.
pub(super) fn stop() {
    numkeys::stop();
}

/// The key that is to be the Windows key.
fn stand_in(from: crate::config::WinFrom) -> Option<VIRTUAL_KEY> {
    use crate::config::WinFrom;
    match from {
        WinFrom::Off => None,
        WinFrom::RightAlt => Some(VK_RMENU),
        WinFrom::LeftAlt => Some(VK_LMENU),
        WinFrom::RightCtrl => Some(VK_RCONTROL),
    }
}

impl App {
    /// The settings changed: takes the keys that are wanted now.
    pub(super) fn sync_keys(&mut self) {
        self.update_hotkeys();
        self.sync_asks();
    }

    /// Takes Windows' keys, or gives them back: over a game or a film, where the
    /// island can't open, they are Windows' again at once.
    pub(super) fn sync_asks(&mut self) {
        use crate::setup::smooth;
        let tabs: Vec<PanelId> = self.panels.iter().map(|p| p.id()).collect();
        let may = allows_island_action(self.paused, self.presence);
        let mut all = wants(&self.cfg.current, &tabs, may, taskbar::enabled());
        // A copy for trying things takes none.
        if crate::trial::on() {
            all = Wants::default();
        }
        // Smooth answers the same ones: two would open.
        if all.any() && smooth::in_the_way() {
            smooth::watch(&self.tx);
            all = Wants::default();
        }
        numkeys::island(all, &self.tx);
        // Over a film too: a real Windows key works there as well.
        numkeys::stand_in(stand_in(self.cfg.current.keys.win_from).filter(|_| !self.paused && !crate::trial::on()));
        self.update_caps_lock();
    }

    /// One of Windows' keys that open ours instead (`[keys]`).
    pub(super) fn on_ask(&mut self, ask: Ask) {
        // Something is being picked from the screen.
        if self.picker.is_some() {
            return;
        }
        // At the dock, when that is out and has the place for it.
        if self.desk_takes(ask) {
            return;
        }
        match ask {
            // Its list takes the keyboard as it opens (`clips_by_key`), and what
            // is chosen goes into the window that had it.
            Ask::Clips => {
                if self.only_seen(PanelId::Clipboard) {
                    self.keys.by_key = true;
                    self.clips_by_key();
                } else {
                    self.ask_tab(PanelId::Clipboard);
                }
            }
            Ask::Quick | Ask::Notes => {
                let on = if ask == Ask::Quick { self.only_seen(PanelId::Controls) || self.ask_tab(PanelId::Controls) } else { self.ask_messages() };
                if on {
                    self.take_keyboard();
                }
            }
            Ask::Sound => self.ask_sound(),
            // The dock's (`taskbar::on_event`).
            Ask::Tray => {}
            Ask::Settings => self.ask_settings(),
        }
        // It waits for no pointer then.
        if self.holds_open() {
            self.held_until = None;
        }
    }

    /// Opens the tab, closes it, or leaves the key to Windows; whether the
    /// island is open on it now.
    pub(super) fn ask_tab(&mut self, id: PanelId) -> bool {
        self.open_tab_or_windows(id);
        self.keys.by_key = self.is_on(id);
        self.keys.by_key
    }

    /// Settings in front, with the keyboard; asked for there, it closes.
    fn ask_settings(&mut self) {
        use crate::settings::window;
        if window::close_in_front() {
            return;
        }
        self.close_desk();
        if self.size == SizeClass::Expanded {
            self.collapse();
        }
        self.open_settings();
        window::take_keyboard();
    }

    /// Quick Controls with the volume of each app; asked for again, it closes.
    fn ask_sound(&mut self) {
        if !self.is_on(PanelId::Controls) && !self.open_tab(PanelId::Controls) {
            return crate::controls::system::send_keys(&[VK_LWIN.0, VK_CONTROL.0, u16::from(b'V')]);
        }
        if !self.is_on(PanelId::Controls) {
            return;
        }
        if self.with_active(|p, ctx| p.on_action(&Action::Ctl(CtlAction::Sound), ctx)) {
            self.redraw();
            self.take_keyboard();
        } else {
            self.collapse();
        }
    }

    /// Open on this tab, but only as the pointer is there: its key gives it the
    /// keyboard then, and closes it when pressed once more.
    pub(super) fn only_seen(&mut self, id: PanelId) -> bool {
        self.is_on(id) && !self.holds_open()
    }

    fn is_on(&self, id: PanelId) -> bool {
        self.size == SizeClass::Expanded && self.panels[self.active].id() == id
    }

    /// Opened with a key, the island is used with keys.
    pub(super) fn take_keyboard(&mut self) {
        if self.size == SizeClass::Expanded {
            let hwnd = self.hwnd();
            self.keys.keyboard.focus(hwnd);
            self.keys.by_key = true;
            if self.keys.keyboard.has_keyboard() {
                self.held_until = None;
            }
        }
    }

    /// A key has turned to another tab. The box of the one before gave the
    /// keyboard back, and without it nothing would hold the island open.
    fn stay_by_key(&mut self) {
        self.take_keyboard();
        self.clips_by_key();
    }

    /// The island closes: whoever had the keyboard gets it back, unless it has
    /// gone elsewhere since.
    pub(super) fn leave_keyboard(&mut self) {
        self.keys.keyboard.release();
        self.keys = State::default();
    }

    /// In use though the pointer is elsewhere: the island stays open.
    pub(super) fn holds_open(&mut self) -> bool {
        let i = self.typist();
        let open = &mut self.panels[i];
        self.keys.keyboard.has_keyboard() || open.holds_open() || open.field().is_some_and(|f| f.has_keyboard())
    }

    fn typing(&mut self) -> Typing {
        let i = self.typist();
        let open = &mut self.panels[i];
        if open.field().is_some_and(|f| f.active()) {
            Typing::Line
        } else if open.id() == PanelId::Notes && open.holds_open() {
            Typing::Page
        } else {
            Typing::Nothing
        }
    }

    /// The ring as it is to be drawn, taken out for that.
    pub(super) fn take_ring(&mut self) -> Option<Ring> {
        self.keys.ring.take().filter(|_| self.size == SizeClass::Expanded)
    }

    pub(super) fn keep_ring(&mut self, ring: Option<Ring>) {
        self.keys.ring = ring;
    }

    /// Where it is, as drawn last.
    pub(super) fn ring_at(&self) -> Option<RectF> {
        self.keys.ring.as_ref().map(|r| r.rect)
    }

    /// The mouse is used, or the keyboard went elsewhere: no ring.
    pub(super) fn drop_ring(&mut self) {
        if self.keys.ring.take().is_some() {
            self.redraw();
        }
    }

    /// A key on the open island. What it types comes after it (`on_typed`).
    pub(super) fn on_island_key(&mut self, key: VIRTUAL_KEY) {
        self.keys.used = false;
        let typing = self.typing();
        let ring = self.keys.ring.is_some();
        let writes = self.typist();
        let own = self.panels[writes].own_keys();
        let does = meant(key, ring, own, typing, focus::is_held(VK_SHIFT), focus::is_held(VK_CONTROL), crate::i18n::rtl());
        self.keys.used = !matches!(does, Meant::Theirs);
        match does {
            Meant::Step(by) => self.step_ring(by),
            Meant::Go(way) => self.move_ring(way),
            Meant::Click => self.click_ring(),
            Meant::Turn(by) => {
                let to = (self.active as isize + by).rem_euclid(self.panels.len() as isize) as usize;
                self.select_tab(self.panels[to].id());
                self.stay_by_key();
            }
            Meant::Menu => self.menu_by_key(),
            Meant::Close => self.collapse(),
            Meant::Theirs => {
                // Down leaves a box for what is under it.
                let begins = match typing {
                    Typing::Nothing => focus::arrow(key, false).is_some(),
                    Typing::Line => key == VK_DOWN,
                    Typing::Page => false,
                };
                // What the tab has no use for is the box's that is typed in.
                if self.with_panel(writes, |p, ctx| p.on_key(key, ctx)) || self.panels[writes].field().is_some_and(|f| f.active() && f.on_key(key)) {
                    self.redraw();
                    self.glide_request();
                } else if key == VK_APPS {
                    self.menu_by_key();
                } else if begins {
                    self.step_ring(1);
                }
            }
        }
    }

    /// The menu, on the island: the pointer may be anywhere.
    pub(super) fn menu_by_key(&mut self) {
        let r = self.target_rect;
        self.show_island_menu(Some(((r.left + r.right) / 2, r.top + r.height() / 2)));
    }

    /// The island's own menu, at the pointer or `at`. It needs the island in
    /// front: whoever had the keyboard gets it back afterwards.
    pub(super) fn show_island_menu(&mut self, at: Option<(i32, i32)>) {
        let mut keyboard = Keyboard::default();
        keyboard.focus(self.hwnd());
        self.show_app_menu(at);
        keyboard.release();
    }

    /// What a key typed on the open island.
    pub(super) fn on_typed(&mut self, unit: u16) {
        // The first half of two, or not meant.
        let Some(c) = joined(&mut self.half_char, unit).filter(|_| !std::mem::take(&mut self.keys.used)) else { return };
        let writes = self.typist();
        if self.with_panel(writes, |p, ctx| p.on_char(c, ctx)) {
            // Typing goes on where it was.
            self.keys.ring = None;
            self.redraw();
            self.glide_request();
        }
        // Esc in the box: done, and nobody holds what a key had opened.
        if c == '\u{1b}' && self.keys.by_key && !self.holds_open() {
            self.collapse();
        }
    }

    /// Tab: the ring goes to the next stop, and what is out of sight comes in.
    fn step_ring(&mut self, by: isize) {
        // Each turn scrolls a bit further, or gets there.
        for _ in 0..MOST_SCROLLS {
            let open = self.panels[self.active].id();
            let all = stops(&self.hits, open);
            let now = self.keys.ring.as_ref().and_then(|r| all.iter().position(|&i| self.hits[i].rect == r.rect && self.hits[i].action == r.action));
            let box_open = self.typing() == Typing::Line;
            let next = match now {
                Some(_) => focus::step(now, by, all.len()),
                None => begins(&self.hits, &all, box_open, by),
            };
            let Some(next) = next.map(|n| self.hits[all[n]].clone()) else { return };
            let from = now.map(|n| self.hits[all[n]].rect);
            match from.and_then(|r| scrolls(self.scroll, r, Some(next.rect), by > 0)) {
                Some(far) => self.scroll_for_ring(far),
                None => return self.put_ring(&next),
            }
        }
    }

    /// An arrow: a slider moves, or the ring goes to the nearest thing there.
    fn move_ring(&mut self, way: (f32, f32)) {
        for _ in 0..MOST_SCROLLS {
            let Some(ring) = self.keys.ring.clone() else { return };
            let slides = way.0 != 0.0 && self.hits.iter().any(|h| h.action == ring.action && h.drag && drag_out(&h.action).is_none());
            let whose = self.meant_for(&ring.action);
            if slides && let Some(v) = self.panels[whose].value_of(&ring.action) {
                let to = (v + way.0 * focus::NUDGE).clamp(0.0, 1.0);
                return self.panel_action(&drag_action(&ring.action, to, true));
            }
            let rects: Vec<RectF> = self.hits.iter().map(|h| h.rect).collect();
            let all = focus::uncovered(&rects);
            let to = focus::go(&all.iter().map(|&i| rects[i]).collect::<Vec<_>>(), ring.rect, way).map(|n| self.hits[all[n]].clone());
            let along = self.scroll.filter(|i| i.horizontal == (way.0 != 0.0));
            match scrolls(along, ring.rect, to.as_ref().map(|h| h.rect), way.0 + way.1 > 0.0) {
                Some(far) => self.scroll_for_ring(far),
                None => return if let Some(h) = to { self.put_ring(&h) },
            }
        }
    }

    fn scroll_for_ring(&mut self, by: f32) {
        let Some(info) = self.scroll else { return };
        let to = crate::ui::glide::on_pixel((info.offset + by).clamp(0.0, info.max()), self.monitor.scale);
        self.glide.jump(to);
        let i = self.handles();
        self.panels[i].set_scroll(to);
        // The ring is with what it was around.
        self.redraw();
    }

    /// Puts it around `h`, all of which comes into sight.
    fn put_ring(&mut self, h: &HitRegion) {
        self.keys.ring = Some(Ring::around(h));
        let (x, y) = (h.rect.x + h.rect.w / 2.0, h.rect.y + h.rect.h / 2.0);
        let by = self.scroll.filter(|i| i.bar && i.over(x, y)).map_or(0.0, |i| if i.horizontal { focus::reveal((h.rect.x, h.rect.w), (i.view.x, i.view.w)) } else { focus::reveal((h.rect.y, h.rect.h), (i.view.y, i.view.h)) });
        if by.abs() > 0.5 { self.scroll_for_ring(by) } else { self.redraw() }
    }

    /// Enter or Space: what the mouse would do there.
    fn click_ring(&mut self) {
        let Some(ring) = self.keys.ring.clone() else { return };
        let Some(hit) = self.hits.iter().find(|h| h.rect == ring.rect && h.action == ring.action).cloned() else { return };
        if hit.drag && drag_out(&hit.action).is_none() {
            // A slider: the arrows move it.
            return;
        }
        let before = self.typing();
        self.click_on(&hit);
        if matches!(hit.action, Action::SelectTab(_)) {
            self.stay_by_key();
        }
        // A box shows its own cursor.
        if self.size == SizeClass::Expanded && (is_typing_box(&hit.action) || self.typing() != before) {
            self.drop_ring();
        }
    }

    /// Listens for Caps Lock only while its popup can show.
    pub(super) fn update_caps_lock(&mut self) {
        let takes_keys = taskbar::enabled() || numkeys::runs() || self.cfg.current.general.alt_tab == crate::config::Opens::Own;
        let ours_in_front = takes_keys && taskbar::winwatch::foreground().is_some_and(taskbar::winwatch::is_this_program);
        let want = listens_for_caps(self.cfg.current.popups.caps_lock, self.size, ours_in_front);
        if want == self.caps_registered {
            return;
        }
        if want {
            self.caps_registered = sources::register_caps_lock(self.hwnd()).is_ok();
        } else {
            // Refused: still listening, and the next call tries again.
            self.caps_registered = sources::unregister_caps_lock().is_err();
        }
    }

    /// Asks Windows for the keys in the settings.
    pub(super) fn update_hotkeys(&mut self) {
        if crate::trial::on() {
            return;
        }
        let hwnd = self.hwnd();
        let mut refused = Vec::new();
        for job in JOBS {
            let has = |id| self.panels.iter().any(|p| p.id() == id);
            let key = match job {
                Job::Search if has(PanelId::Search) => self.cfg.current.search.key,
                Job::Screenshot if has(PanelId::Tools) => self.cfg.current.screenshots.key,
                Job::ToggleIsland => self.cfg.current.island.key,
                Job::AllWindows => self.cfg.current.general.all_windows_key,
                _ => Default::default(),
            };
            if !self.hotkeys.set(hwnd, job, key) {
                refused.push(key);
            }
        }
        for key in self.refused.note(&refused) {
            self.push_popup(PopupKind::Error(trf("{} is taken by another app. Pick other keys in Settings.", &[&key])));
        }
        unsafe {
            match self.refused.wait() {
                Some(ms) => {
                    SetTimer(Some(hwnd), TIMER_KEYS, ms, None);
                }
                None => {
                    let _ = KillTimer(Some(hwnd), TIMER_KEYS);
                }
            }
        }
    }

    pub(super) fn toggle_island(&mut self) {
        match toggle_action(self.size == SizeClass::Expanded, self.paused) {
            ToggleDecision::Collapse => self.collapse(),
            ToggleDecision::Expand if self.presence != Presence::Hidden => {
                self.open_from_closed();
                if self.size == SizeClass::Expanded {
                    self.held_until = Some(Self::now_ms() + DOCK_HOLD_MS);
                    self.take_keyboard();
                }
            }
            ToggleDecision::Expand | ToggleDecision::Ignore => {}
        }
    }

    /// The search key: opens the Search tab ready to type, or closes it.
    pub(super) fn toggle_search(&mut self) {
        let Some(idx) = self.panels.iter().position(|p| p.id() == PanelId::Search) else { return };
        if self.size == SizeClass::Expanded && self.active == idx && self.panels[idx].holds_open() {
            self.collapse();
            return;
        }
        if self.show_tab(PanelId::Search) {
            self.keys.by_key = true;
            self.panel_action(&Action::Search(SearchAction::Focus));
        }
    }

    /// Opens the island on a tab; false when it can't open now.
    pub(super) fn show_tab(&mut self, id: PanelId) -> bool {
        if self.size == SizeClass::Expanded {
            self.select_tab(id);
        } else if let Some(idx) = self.panels.iter().position(|p| p.id() == id) {
            // Straight onto the tab (expanding opens it).
            self.active = idx;
            self.expand();
        }
        self.size == SizeClass::Expanded && self.panels[self.active].id() == id
    }

    /// The tab `id`, asked for from elsewhere: opens the island on it, or
    /// closes it when it is open there. False: it can't be shown just now.
    pub(super) fn open_tab(&mut self, id: PanelId) -> bool {
        let tab = self.panels.iter().position(|p| p.id() == id);
        let open = (self.size == SizeClass::Expanded).then_some(self.active);
        match step(tab, allows_island_action(self.paused, self.presence), open) {
            Step::Cannot => return false,
            Step::Close => self.collapse(),
            Step::Turn => {
                let by_key = self.keys.by_key;
                self.select_tab(id);
                if by_key {
                    self.take_keyboard();
                } else {
                    // Asked for on the dock, say: the pointer is on its way.
                    self.held_until = Some(Self::now_ms() + DOCK_HOLD_MS);
                }
            }
            Step::Open(i) => {
                // Straight onto the tab (expanding opens it).
                self.active = i;
                self.expand();
                if self.size == SizeClass::Expanded {
                    self.held_until = Some(Self::now_ms() + DOCK_HOLD_MS);
                }
            }
        }
        // Its list is there for the hands that are on the keyboard.
        if id == PanelId::Clipboard {
            self.clips_by_key();
        }
        true
    }

    /// The same, or what Windows has in its place when that can't be.
    pub(super) fn open_tab_or_windows(&mut self, id: PanelId) {
        if self.open_tab(id) {
            return;
        }
        let win = |key: u8| crate::controls::system::send_keys(&[VK_LWIN.0, u16::from(key)]);
        match id {
            PanelId::Controls => win(b'A'),
            PanelId::Notifications => win(b'N'),
            PanelId::Clipboard => win(b'V'),
            PanelId::TaskMgr => crate::controls::system::open("taskmgr.exe"),
            // A gauge of the dock leads there: where the tab is switched on.
            PanelId::Widgets | PanelId::ScreenTime if !self.panels.iter().any(|p| p.id() == id) => self.open_settings_on("Tabs"),
            _ => {}
        }
    }

    /// The dock's battery was clicked: the notch's Quick Controls, or
    /// Windows' own quick settings when the notch can't show them.
    pub(super) fn open_controls(&mut self) {
        self.open_tab_or_windows(PanelId::Controls);
    }
}

/// How often the ring scrolls on before it gives up: past more than a screen
/// of things that can't be clicked.
const MOST_SCROLLS: usize = 12;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clipboard::panel::ClipAction;

    #[test]
    fn each_key_is_taken_only_while_it_has_something_to_open() {
        let mut c = Config::default();
        let tabs = [PanelId::Music, PanelId::Clipboard, PanelId::Controls, PanelId::Notifications];
        let all = wants(&c, &tabs, true, true);
        for w in [Wants::CLIPS, Wants::QUICK, Wants::NOTES, Wants::SOUND, Wants::TRAY, Wants::SETTINGS] {
            assert!(all.has(w), "{w:?}");
        }
        // Win+V also without the dock; the tray icons are on it.
        let alone = wants(&c, &tabs, true, false);
        assert!(alone.has(Wants::CLIPS) && alone.has(Wants::QUICK) && alone.has(Wants::SETTINGS) && !alone.has(Wants::TRAY));
        // A tab that is switched off, and a game over the whole screen.
        assert_eq!(wants(&c, &[PanelId::Music], true, false), Wants::default().and(Wants::SETTINGS, true));
        assert_eq!(wants(&c, &tabs, false, true), Wants::default().and(Wants::TRAY, true));
        c.clipboard.enabled = false;
        assert!(!wants(&c, &tabs, true, true).has(Wants::CLIPS), "Windows' own list does it then");
        c.keys = crate::config::KeysCfg { clips: false, quick: false, notifications: false, sound: false, tray: false, ..Default::default() };
        assert_eq!(wants(&c, &tabs, true, true), Wants::default().and(Wants::SETTINGS, true));
        c.keys.settings = false;
        assert!(!wants(&c, &tabs, true, true).any(), "Windows' own look at the desktop is back");
    }

    #[test]
    fn a_key_goes_to_what_is_typed_into_first() {
        let m = |key, ring, typing| meant(key, ring, false, typing, false, false, false);
        assert_eq!(m(VK_TAB, false, Typing::Nothing), Meant::Step(1));
        assert_eq!(m(VK_TAB, false, Typing::Line), Meant::Step(1), "a box of one line has no use for it");
        assert_eq!(m(VK_TAB, false, Typing::Page), Meant::Theirs, "a note has");
        assert_eq!(m(VK_ESCAPE, true, Typing::Nothing), Meant::Close);
        assert_eq!(m(VK_ESCAPE, false, Typing::Line), Meant::Theirs, "it empties the box");
        // Without a ring Enter, Space and the arrows are the tab's.
        for k in [VK_RETURN, VK_SPACE, VIRTUAL_KEY(0x26)] {
            assert_eq!(m(k, false, Typing::Nothing), Meant::Theirs);
        }
        assert_eq!((m(VK_SPACE, true, Typing::Line), m(VIRTUAL_KEY(0x26), true, Typing::Line)), (Meant::Click, Meant::Go((0.0, -1.0))));
        assert_eq!(meant(VK_TAB, true, false, Typing::Nothing, true, false, false), Meant::Step(-1));
        assert_eq!(meant(VK_TAB, true, false, Typing::Page, true, true, false), Meant::Turn(-1), "Ctrl+Shift+Tab");
        assert_eq!(m(VIRTUAL_KEY(u16::from(b'A')), true, Typing::Nothing), Meant::Theirs);
        assert_eq!((m(VK_APPS, true, Typing::Nothing), m(VK_APPS, false, Typing::Line)), (Meant::Menu, Meant::Menu));
        // The clipboard's list has a card of its own that is chosen.
        let own = |key, ring, ctrl| meant(key, ring, true, Typing::Line, false, ctrl, false);
        assert_eq!((own(VK_TAB, false, false), own(VK_APPS, false, false)), (Meant::Theirs, Meant::Theirs));
        assert_eq!((own(VK_TAB, false, true), own(VK_TAB, true, false)), (Meant::Turn(1), Meant::Step(1)));
    }

    fn hit(x: f32, y: f32, action: Action) -> HitRegion {
        HitRegion { rect: RectF { x, y, w: 30.0, h: 20.0 }, action, drag: false }
    }

    #[test]
    fn tab_begins_on_the_open_tab_and_its_row_is_one_stop() {
        let hits = [
            hit(0.0, 0.0, Action::SelectTab(PanelId::Music)),
            hit(40.0, 0.0, Action::SelectTab(PanelId::Clipboard)),
            hit(0.0, 40.0, Action::Clip(ClipAction::FocusSearch)),
            hit(40.0, 40.0, Action::Clip(ClipAction::TogglePause)),
        ];
        let all = stops(&hits, PanelId::Clipboard);
        assert_eq!(all, [1, 2, 3]);
        assert_eq!(begins(&hits, &all, false, 1), Some(1), "the first thing on the tab");
        assert_eq!(begins(&hits, &all, true, 1), Some(2), "behind the box that is typed into");
        assert_eq!(begins(&hits, &all, false, -1), Some(2));
        let bare = stops(&hits[..2], PanelId::Music);
        assert_eq!((begins(&hits, &bare, false, 1), begins(&hits, &[], false, 1)), (Some(0), None), "an empty tab has its button");
    }

    #[test]
    fn the_ring_scrolls_a_list_before_it_leaves_it() {
        let list = |offset| Some(ScrollInfo { view: RectF { x: 0.0, y: 50.0, w: 300.0, h: 100.0 }, offset, content: 400.0, horizontal: false, step: 40.0, bar: true });
        let (inside, below) = (RectF { x: 0.0, y: 120.0, w: 30.0, h: 20.0 }, RectF { x: 0.0, y: 160.0, w: 30.0, h: 20.0 });
        assert_eq!(scrolls(list(0.0), inside, Some(below), true), Some(40.0));
        assert_eq!(scrolls(list(0.0), inside, None, true), Some(40.0));
        assert_eq!(scrolls(list(290.0), inside, Some(below), true), Some(10.0), "to its end");
        assert_eq!(scrolls(list(300.0), inside, Some(below), true), None, "at its end the ring goes on");
        assert_eq!(scrolls(list(0.0), inside, Some(below), false), None);
        assert_eq!(scrolls(list(100.0), inside, Some(inside), true), None, "the next one is in sight");
        assert_eq!(scrolls(list(100.0), below, None, true), None, "it isn't in the list");
        assert_eq!(scrolls(None, inside, None, true), None);
        let pages = list(0.0).map(|i| ScrollInfo { bar: false, ..i });
        assert_eq!(scrolls(pages, inside, Some(below), true), None, "half a page would stay on view");
    }

    /// The ring on the open island, on a tile and on a tab's button. Run alone
    /// with NP_SHOTS set: it changes the app's language.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_island_ring() {
        use crate::i18n::{Lang, set};
        use crate::ui::painter::shot;
        set(Lang::Vi);
        let order = [PanelId::Music, PanelId::Tools, PanelId::Clipboard, PanelId::Notifications, PanelId::Controls];
        for theme in ["glass", "light"] {
            let cfg = Config { theme: theme.into(), ..Config::default() };
            let look: &'static crate::config::Theme = Box::leak(Box::new(cfg.active_theme().clone()));
            for (name, way) in [("tile", 1), ("tab", -1)] {
                let mut panel = tools::panel::ToolsPanel::new();
                shot::take(&format!("ring-{theme}-{name}"), 600, 260, |p| {
                    p.theme = look;
                    let full = RectF { x: 0.0, y: 0.0, w: 600.0, h: 260.0 };
                    p.round_rect(full, 26.0, crate::config::Rgba(look.tint.0, look.tint.1, look.tint.2, 0xFF));
                    p.keep_shapes();
                    let mut hits = Vec::new();
                    let area = draw_tabs(p, full, &order, PanelId::Tools, &mut hits);
                    panel.draw(p, area, &mut hits);
                    let shapes = p.take_shapes();
                    let all = stops(&hits, PanelId::Tools);
                    let first = begins(&hits, &all, false, 1).unwrap();
                    let at = if way > 0 { first + 1 } else { 0 };
                    let mut ring = Some(Ring::around(&hits[all[at]]));
                    // On the island the compositor has it.
                    let (r, radius) = Ring::settle(&mut ring, &hits, &shapes).expect("it is still there");
                    p.round_rect_stroke(r.inset(-focus::LINE), radius + focus::LINE, focus::LINE, look.text);
                });
            }
        }
        set(Lang::En);
    }

    #[test]
    fn caps_lock_is_not_listened_for_while_the_island_is_open() {
        for size in SizeClass::ALL {
            assert_eq!(listens_for_caps(true, size, false), size != SizeClass::Expanded, "{size:?}");
            assert!(!listens_for_caps(false, size, false), "{size:?}");
            // Nor while the dock's Start or Settings has the keyboard.
            assert!(!listens_for_caps(true, size, true), "{size:?}");
        }
    }

    #[test]
    fn a_tab_asked_for_from_elsewhere_opens_turns_or_closes_the_island() {
        assert_eq!(step(Some(3), true, None), Step::Open(3));
        assert_eq!(step(Some(3), true, Some(1)), Step::Turn);
        assert_eq!(step(Some(3), true, Some(3)), Step::Close);
        assert_eq!(step(None, true, Some(1)), Step::Cannot, "it is switched off");
        assert_eq!(step(Some(3), false, None), Step::Cannot, "a fullscreen app, or paused");
    }
}
