//! When the previews (see `peek`) open and close, and clicks on them. One that
//! is dragged goes on as a `haul`.

use std::time::{Duration, Instant};

use smooth_core::tasks::media_owner;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, GetDoubleClickTime, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, KillTimer, SetTimer, WM_CAPTURECHANGED, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_TIMER};

use super::bar::BarHit;
use super::geometry::Side;
use super::peek::{self, Peek, PeekHit, PeekOf};
use super::{Host, WM_MOUSELEAVE, haul, point, winwatch};
use crate::layout::RectI;
use crate::log;
use crate::music::session::{self, Player, PlayerButton};

/// Looks whether the pointer has left the previews and their button.
pub(super) const TIMER_PEEK: usize = 6;
const PEEK_MS: u32 = 130;
/// Waits on a button crossed on the way to the previews.
pub(super) const TIMER_AIM: usize = 10;
/// How long the pointer must stay on it for its previews to show.
const AIM_MS: u32 = 300;
/// And on a neighbour, with the previews of another app open: long enough for a
/// pointer that only runs along the dock.
const NEXT_MS: u32 = 60;
/// Looks in a row that must find it elsewhere: long enough to cross the gap
/// between the dock and the previews.
const AWAY_LOOKS: u32 = 2;
/// A timer may be this much too early for what it was set to.
const EARLY: Duration = Duration::from_millis(20);

/// What a timer's message means for what waits for it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tick {
    /// Nothing waits on this window any more: its timer can go.
    Stray,
    /// It was sent before the wait began anew. The timer goes on for that.
    Early,
    Due,
}

/// The timer on window `on` says so at `now`; the wait is on that window (raw HWND)
/// until then. A message may have been in the queue for a while: stopping the timer
/// doesn't take it back.
fn tick(waits: Option<(isize, Instant)>, on: isize, now: Instant) -> Tick {
    match waits {
        Some((dock, due)) if dock == on => if now + EARLY < due { Tick::Early } else { Tick::Due },
        _ => Tick::Stray,
    }
}

/// Looks every now and then whether the pointer is still at the previews.
#[derive(Clone, Copy, Debug)]
pub struct Watch {
    /// The dock whose timer it is (raw HWND).
    dock: isize,
    next: Instant,
    /// Looks in a row that found it elsewhere.
    away: u32,
}

/// What a look has found.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Looked {
    Stray,
    Stays,
    /// It has been away for long enough.
    Goes,
}

impl Watch {
    pub fn new(dock: HWND) -> Watch {
        Watch::from(dock.0 as isize, Instant::now())
    }

    fn from(dock: isize, now: Instant) -> Watch {
        Watch { dock, next: now + Duration::from_millis(PEEK_MS.into()), away: 0 }
    }

    fn look(&mut self, on: isize, now: Instant, there: impl FnOnce() -> bool) -> Looked {
        match tick(Some((self.dock, self.next)), on, now) {
            Tick::Stray => Looked::Stray,
            Tick::Early => Looked::Stays,
            Tick::Due => {
                *self = Watch { away: if there() { 0 } else { self.away + 1 }, ..Watch::from(self.dock, now) };
                if self.away < AWAY_LOOKS { Looked::Stays } else { Looked::Goes }
            }
        }
    }
}

/// A button the pointer has come to with the previews of another app up: its own come
/// if it is still there by then.
pub(super) struct Crossed {
    /// The dock (raw HWND), and whose button it is: by its number it could be another
    /// one's, or nobody's.
    dock: isize,
    key: String,
    due: Instant,
}

/// Which button shows its previews now: `rows` has the docks there are (raw HWND) with
/// the keys of their apps.
fn crossed_now(c: &Crossed, rows: &[(isize, Vec<String>)]) -> Option<(usize, usize)> {
    let i = rows.iter().position(|(dock, _)| *dock == c.dock)?;
    Some((i, rows[i].1.iter().position(|k| *k == c.key)?))
}

/// Whether the pointer, moving `from` → `to` (screen px), is heading for
/// previews at `target` beside a dock on `side`: it is inside the triangle
/// from where it was to their near edge. Crossing another button on the
/// way there then doesn't swap them.
pub(super) fn aims_at(from: (i32, i32), to: (i32, i32), target: RectI, side: Side) -> bool {
    if from == to {
        return false;
    }
    let (b, c) = match side {
        Side::Bottom => ((target.left, target.bottom), (target.right, target.bottom)),
        Side::Top => ((target.left, target.top), (target.right, target.top)),
        Side::Left => ((target.left, target.top), (target.left, target.bottom)),
        Side::Right => ((target.right, target.top), (target.right, target.bottom)),
    };
    in_triangle(to, from, b, c)
}

/// `p` inside or on the triangle `a`, `b`, `c`.
fn in_triangle(p: (i32, i32), a: (i32, i32), b: (i32, i32), c: (i32, i32)) -> bool {
    let turn = |o: (i32, i32), u: (i32, i32)| i64::from(u.0 - o.0) * i64::from(p.1 - o.1) - i64::from(u.1 - o.1) * i64::from(p.0 - o.0);
    let (d1, d2, d3) = (turn(a, b), turn(b, c), turn(c, a));
    let left = d1 < 0 || d2 < 0 || d3 < 0;
    let right = d1 > 0 || d2 > 0 || d3 > 0;
    !(left && right)
}

fn pointer_in(r: RectI) -> bool {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.is_ok() && r.contains(p.x, p.y)
}

/// What a click on the previews does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clicked {
    Open(usize),
    Close(usize),
    Key(PlayerButton),
}

/// A press dragged from a picture onto the X must not close it.
fn click_action(pressed: Option<(PeekHit, bool)>, hit: Option<PeekHit>, middle: bool) -> Option<Clicked> {
    let hit = hit?;
    if pressed != Some((hit, middle)) { return None; }
    match hit {
        PeekHit::Open(i) if !middle => Some(Clicked::Open(i)),
        PeekHit::Open(i) | PeekHit::Close(i) => Some(Clicked::Close(i)),
        PeekHit::Key(b) => (!middle).then_some(Clicked::Key(b)),
    }
}

/// The card that says so when its window can't even be asked to close.
fn refused<E>(k: usize, asked: &Result<(), E>) -> Option<usize> {
    asked.is_err().then_some(k)
}

/// Whether window `win` is asked to close at `now`, `last` having been asked before: only
/// once in the time of a double click (`twice`). With the question whether to save on
/// the screen a second request would bring another one.
fn asks(last: Option<(isize, Instant)>, win: isize, now: Instant, twice: Duration) -> bool {
    last.is_none_or(|(w, at)| w != win || now.duration_since(at) >= twice)
}

/// The player whose keys belong under the windows of the button `key`. The
/// previews are of a whole app, so it is only there when one player is sure to be
/// that app's: nothing is guessed between two, and the player the island shows
/// stands in for nobody. `windows`: each one's button, app id and program.
fn player_for<'a>(players: &'a [Player], key: &str, windows: &[(&str, &str, &str)]) -> Option<&'a Player> {
    let mut its = players.iter().filter(|p| media_owner(&p.app, windows.iter().copied()) == Some(key));
    let p = its.next()?;
    (its.next().is_none() && (p.can_previous || p.can_toggle || p.can_next)).then_some(p)
}

fn stop(dock: HWND, timer: usize) {
    unsafe {
        let _ = KillTimer(Some(dock), timer);
    }
}

/// What becomes of open previews.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Keeps {
    Stay,
    /// Their button is elsewhere.
    Move,
    /// They are of other windows: the glass takes another size.
    Turn,
    /// Their app has no window any more, or no button.
    Go,
}

/// `was`: the windows they show, whether a player's keys are under them, and where the
/// button stood; `now`: the same as it is, `None` without a button.
fn keeps(was: (&[isize], bool, RectI), now: Option<(&[isize], bool, RectI)>) -> Keeps {
    match now {
        Some((windows, ..)) if windows.is_empty() => Keeps::Go,
        Some((windows, keys, _)) if (windows, keys) != (was.0, was.1) => Keeps::Turn,
        Some((.., anchor)) if anchor != was.2 => Keeps::Move,
        Some(_) => Keeps::Stay,
        None => Keeps::Go,
    }
}

/// The button of app `key` in the row of `keys`, of which `shown` have room; not when
/// it is under "more".
fn slot_of(keys: &[String], shown: usize, key: &str) -> Option<usize> {
    keys.iter().take(shown).position(|k| k == key)
}

impl Host {
    /// Opens the previews of app `g` beside its button on dock `i`. Whether
    /// it did: an app without windows, or with too many, has none.
    pub(super) fn show_peek(&mut self, i: usize, g: usize) -> bool {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return false };
        let (key, windows) = (group.key, group.windows);
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Task(g)) else { return false };
        let dock = self.bars[i].hwnd;
        if self.peek.as_ref().is_some_and(|p| p.key == key && p.dock == dock && p.windows == windows) {
            return true;
        }
        self.open_peek(i, key, windows, anchor)
    }

    fn open_peek(&mut self, i: usize, key: String, windows: Vec<isize>, anchor: RectI) -> bool {
        let (mon, dock) = (self.bars[i].monitor.clone(), self.bars[i].hwnd);
        let (side, player) = (self.side, self.player_of(&key));
        let of = || PeekOf { key: &key, dock, anchor, monitor: &mon, side, windows: windows.clone(), player: player.clone() };
        if !peek::fits(&of()) {
            self.close_peek();
            return false;
        }
        self.tip.hide();
        // The glass that is there goes on to it.
        if let Some(mut p) = self.peek.take() {
            match p.turn(of()) {
                Ok(true) => {
                    self.draw_peek(&p);
                    p.fresh = true;
                    self.peek = Some(p);
                    return true;
                }
                Ok(false) => {}
                Err(e) => log::debug(&format!("taskbar previews don't turn: {e}")),
            }
            stop(p.dock, TIMER_PEEK);
        }
        match Peek::open(&self.dev, &self.theme, of()) {
            Ok(p) => {
                self.draw_peek(&p);
                p.show();
                self.peek = Some(p);
                unsafe {
                    SetTimer(Some(dock), TIMER_PEEK, PEEK_MS, None);
                }
                true
            }
            Err(e) => {
                log::debug(&format!("taskbar previews failed: {e}"));
                false
            }
        }
    }

    fn player_of(&self, key: &str) -> Option<Player> {
        let all = session::players();
        if all.is_empty() {
            return None;
        }
        let of = |g: &super::tasks::Group| g.windows.iter().filter_map(|h| self.tasks.window(*h)).map(|w| (g.key.clone(), w)).collect::<Vec<_>>();
        let windows: Vec<_> = self.tasks.groups().iter().flat_map(of).collect();
        let windows: Vec<(&str, &str, &str)> = windows.iter().map(|(key, w)| (key.as_str(), w.aumid.as_deref().unwrap_or_default(), w.exe.as_str())).collect();
        player_for(&all, key, &windows).cloned()
    }

    fn draw_peek(&mut self, p: &Peek) {
        let active = self.tasks.active();
        let group = self.tasks.groups().iter().find(|g| g.key == p.key).cloned();
        let px = super::icons::native_icon_px(peek::APP_ICON, p.scale());
        let shown = |me: &mut Host, (i, h): (usize, &isize)| peek::Shown {
            title: me.tasks.window(*h).map(|w| w.title.clone()).unwrap_or_default(),
            front: Some(*h) == active,
            // Only where there is no picture.
            icon: group.as_ref().filter(|_| !p.is_live(i)).and_then(|g| me.app_icon(g, px)),
        };
        let all: Vec<peek::Shown> = p.windows.iter().enumerate().map(|w| shown(self, w)).collect();
        p.draw(&self.text, &self.theme, &all);
    }

    /// The previews go at once, with what waits for them: their dock may go too.
    pub(super) fn drop_peek(&mut self) {
        self.stop_waiting();
        if let Some(p) = self.peek.take() {
            stop(p.dock, TIMER_PEEK);
        }
    }

    /// No button that was crossed shows its previews any more.
    pub(super) fn stop_waiting(&mut self) {
        if let Some(c) = self.aim_wait.take() {
            stop(HWND(c.dock as *mut _), TIMER_AIM);
        }
    }

    pub(super) fn close_peek(&mut self) {
        self.stop_waiting();
        let Some(mut p) = self.peek.take() else { return };
        stop(p.dock, TIMER_PEEK);
        // What it is fades out by itself, and takes the pointer no more.
        p.leave();
        let bar = self.bar_index(p.dock);
        self.peeks_going.push(p);
        if let Some(b) = self.bars.first() {
            unsafe {
                SetTimer(Some(b.hwnd), super::TIMER_FADE, super::flyout::FADE_MS, None);
            }
        }
        // The dock stayed as it was for them (see `on_bar_left`).
        if let Some(bar) = bar.filter(|i| !pointer_in(self.bars[*i].body()))
            && self.hover.is_none()
        {
            self.move_lens(bar, None);
            self.bars[bar].show_hover(None, &self.theme);
        }
    }

    /// On the way to the previews the icon stays large and the button lit.
    /// Forget the hover so coming back to the button tracks it again.
    pub(super) fn on_bar_left(&mut self, i: usize) {
        // Windows says so at once while something is dragged over the dock:
        // the drag itself tells when it leaves.
        if self.dragged_on == Some(self.bars[i].hwnd.0 as isize) {
            return;
        }
        if self.peek.as_ref().is_some_and(|p| p.dock == self.bars[i].hwnd) {
            self.hover = None;
            self.tip.hide();
            return;
        }
        self.move_lens(i, None);
        self.set_hover(i, None);
    }

    /// The players, or what they can do, are others (`music::session::players`).
    pub(super) fn on_players(&mut self) {
        self.refresh_peek();
    }

    /// Keeps open previews in step with the app's windows, and what they are called.
    pub(super) fn refresh_peek(&mut self) {
        if self.peek_keeps_up() == Some(Keeps::Stay) {
            let player = self.peek.as_ref().and_then(|p| self.player_of(&p.key));
            if let Some(p) = &mut self.peek {
                p.player = player;
            }
            self.draw_peek_again();
        }
    }

    /// The previews belong to an app, not to a place: they go along with its button, and
    /// go when that has gone. `None` without any.
    pub(super) fn peek_keeps_up(&mut self) -> Option<Keeps> {
        let p = self.peek.as_ref()?;
        let (key, was) = (p.key.clone(), (p.windows.clone(), p.player.is_some(), p.anchor));
        let now = self.bar_index(p.dock).and_then(|i| {
            let groups = self.bar_groups(i);
            let g = slot_of(&groups.iter().map(|g| g.key.clone()).collect::<Vec<_>>(), self.bars[i].shown_tasks(), &key)?;
            Some((i, groups[g].windows.clone(), self.player_of(&key).is_some(), self.bars[i].part_on_screen(BarHit::Task(g))?))
        });
        let does = keeps((&was.0, was.1, was.2), now.as_ref().map(|(_, w, keys, at)| (w.as_slice(), *keys, *at)));
        match (does, now) {
            (Keeps::Stay, _) => {}
            // One is held: they don't move away from under the button. They do once it is up.
            (Keeps::Move, _) if p.pressed.is_some() => {}
            (Keeps::Move | Keeps::Turn, Some((i, windows, _, at))) => {
                let stays = does == Keeps::Move && self.peek.as_mut().is_some_and(|p| p.hangs_from(at, &self.bars[i].monitor, self.side));
                if !stays {
                    self.open_peek(i, key, windows, at);
                }
            }
            _ => self.close_peek(),
        }
        Some(does)
    }

    /// Asks window `win` to close, as its own cross would, and looks what has become of it.
    pub(super) fn ask_to_close(&mut self, win: isize) -> windows::core::Result<()> {
        let (now, twice) = (Instant::now(), Duration::from_millis(unsafe { GetDoubleClickTime() }.into()));
        if !asks(self.asked_to_close, win, now, twice) {
            return Ok(());
        }
        let done = winwatch::request_close(win);
        match &done {
            Ok(()) => self.asked_to_close = Some((win, now)),
            Err(e) => log::debug(&format!("taskbar: a window can't be asked to close: {e}")),
        }
        self.look_again();
        done
    }

    fn draw_peek_again(&mut self) {
        if let Some(p) = self.peek.take() {
            self.draw_peek(&p);
            self.peek = Some(p);
        }
    }

    /// With previews up, another app's button shows its own in a moment, and later
    /// when the pointer may only be crossing it on its way to the previews.
    pub(super) fn peek_follows(&mut self, i: usize, part: Option<BarHit>) {
        let mut p = POINT::default();
        let now = unsafe { GetCursorPos(&mut p) }.is_ok().then_some((p.x, p.y));
        let from = std::mem::replace(&mut self.aim, now);
        self.stop_waiting();
        let Some(shown) = &self.peek else { return };
        let Some(BarHit::Task(g)) = part else { return };
        let aims = from.zip(now).is_some_and(|(f, t)| aims_at(f, t, shown.rect, self.side));
        let Some(key) = self.bar_groups(i).get(g).map(|g| g.key.clone()) else { return };
        let (dock, ms) = (self.bars[i].hwnd, if aims { AIM_MS } else { NEXT_MS });
        self.aim_wait = Some(Crossed { dock: dock.0 as isize, key, due: Instant::now() + Duration::from_millis(ms.into()) });
        unsafe {
            SetTimer(Some(dock), TIMER_AIM, ms, None);
        }
    }

    /// The pointer stayed on a button it crossed: its previews show now,
    /// unless it went on into the previews.
    pub(super) fn on_aim_timer(&mut self, dock: HWND) {
        let waits = self.aim_wait.as_ref().map(|c| (c.dock, c.due));
        let tick = tick(waits, dock.0 as isize, Instant::now());
        if tick == Tick::Early {
            return;
        }
        stop(dock, TIMER_AIM);
        let Some(c) = self.aim_wait.take_if(|_| tick == Tick::Due) else { return };
        let rows: Vec<_> = (0..self.bars.len()).map(|i| (self.bars[i].hwnd.0 as isize, self.bar_groups(i).into_iter().map(|g| g.key).collect())).collect();
        let Some((b, g)) = crossed_now(&c, &rows) else { return };
        let still = self.hover == Some((c.dock, BarHit::Task(g)));
        if still && self.peek.as_ref().is_some_and(|p| !pointer_in(p.rect)) && !self.show_peek(b, g) {
            self.close_peek();
        }
    }

    pub(super) fn on_peek_timer(&mut self, dock: HWND) {
        let looked = self.peek.as_mut().map_or(Looked::Stray, |p| {
            // Pulled at, but not far enough yet to come along.
            let held = matches!(p.pressed, Some((_, false))) && unsafe { GetCapture() } == p.hwnd;
            p.watch.look(dock.0 as isize, Instant::now(), || held || pointer_in(p.rect) || pointer_in(p.anchor))
        });
        match looked {
            Looked::Stray => stop(dock, TIMER_PEEK),
            Looked::Stays => {}
            Looked::Goes => self.close_peek(),
        }
    }

    /// Messages for the previews' window.
    pub(super) fn on_peek(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let theme = self.theme.clone();
        let p = self.peek.as_mut()?;
        let (x, y) = point(lp);
        match msg {
            WM_MOUSEMOVE => {
                if let Some((PeekHit::Open(k), false)) = p.pressed
                    && wp.0 & MK_LBUTTON.0 as usize != 0
                    && haul::is_drag(p.press_at, (x, y), p.scale())
                {
                    let at = p.press_at;
                    self.take_window(k, at);
                    return Some(LRESULT(0));
                }
                if !p.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: p.hwnd, dwHoverTime: 0 };
                    p.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
                }
                let hit = p.hit(x, y);
                if hit != p.hover {
                    p.hover = hit;
                    p.show_hover(&theme);
                }
            }
            WM_TIMER if wp.0 == peek::TIMER_THERE => p.there(),
            WM_MOUSELEAVE => {
                p.tracking = false;
                p.hover = None;
                // Nobody would tell of the middle button's end elsewhere.
                p.pressed = p.pressed.filter(|(_, middle)| !middle);
                p.show_hover(&theme);
            }
            WM_LBUTTONDOWN | WM_MBUTTONDOWN => {
                p.pressed = p.hit(x, y).map(|hit| (hit, msg == WM_MBUTTONDOWN));
                p.press_at = (x, y);
                if msg == WM_LBUTTONDOWN {
                    p.press(Some((x, y)), &theme);
                    // A quick pull at a window can leave the previews in one go.
                    unsafe {
                        SetCapture(p.hwnd);
                    }
                }
            }
            WM_CAPTURECHANGED => {
                p.pressed = None;
                p.press(None, &theme);
            }
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let hit = p.hit(x, y);
                let middle = msg == WM_MBUTTONUP;
                let pressed = p.pressed.take();
                if !middle {
                    p.press(None, &theme);
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                match click_action(pressed, hit, middle) {
                    // It is only asked to: its card goes with the window, the last one with
                    // the previews. One that asks whether to save may well stay.
                    Some(Clicked::Close(k)) => {
                        let win = *p.windows.get(k)?;
                        let failed = refused(k, &self.ask_to_close(win));
                        if let Some(p) = &mut self.peek
                            && std::mem::replace(&mut p.failed_close, failed) != failed
                        {
                            self.draw_peek_again();
                        }
                    }
                    Some(Clicked::Open(k)) => {
                        let (h, from, dock) = (*p.windows.get(k)?, p.hwnd, p.dock);
                        // The previews go last: a minimised window may not come
                        // back once they are gone (#285).
                        if let Some(bar) = self.bar_index(dock) {
                            self.note_button(h, bar);
                        }
                        winwatch::activate_from(from, h);
                        self.close_peek();
                    }
                    // The previews stay, for the next song after that.
                    Some(Clicked::Key(b)) => {
                        if let Some(player) = &p.player {
                            session::press_player(player.key, b);
                        }
                    }
                    None => {}
                }
                // Their button may have moved while one was held.
                self.peek_keeps_up();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_click_on_the_same_card_can_close_it() {
        let x = PeekHit::Close(1);
        let image = PeekHit::Open(1);
        assert_eq!(click_action(Some((x, false)), Some(x), false), Some(Clicked::Close(1)));
        assert_eq!(click_action(Some((image, true)), Some(image), true), Some(Clicked::Close(1)));
        assert_eq!(click_action(Some((image, false)), Some(image), false), Some(Clicked::Open(1)));
        assert_eq!(click_action(Some((image, false)), Some(x), false), None);
        assert_eq!(click_action(Some((x, false)), Some(PeekHit::Close(0)), false), None);
        assert_eq!(click_action(None, Some(x), false), None);
        // A key of the player closes nothing, whichever button pressed it.
        let next = PeekHit::Key(PlayerButton::Next);
        assert_eq!(click_action(Some((next, false)), Some(next), false), Some(Clicked::Key(PlayerButton::Next)));
        assert_eq!(click_action(Some((next, true)), Some(next), true), None);
        assert_eq!(click_action(Some((image, false)), Some(next), false), None);
    }

    #[test]
    fn posting_close_does_not_remove_the_last_card() {
        let at = RectI { left: 100, top: 1020, right: 140, bottom: 1060 };
        // The window was asked, and nothing more is known: it is there, and may ask whether
        // to save. The card stays, for as long as the pointer does.
        assert_eq!(refused(0, &Ok::<(), ()>(())), None);
        assert_eq!(keeps((&[5], false, at), Some((&[5], false, at))), Keeps::Stay);
        assert_eq!(keeps((&[5], false, at), Some((&[], false, at))), Keeps::Go, "it has closed");
        assert_eq!(keeps((&[5, 6], false, at), Some((&[6], false, at))), Keeps::Turn, "one of several: the others stay");
    }

    #[test]
    fn failed_close_keeps_the_card_actionable() {
        assert_eq!(refused(1, &Err::<(), ()>(())), Some(1), "that card says so");
        // And it can be clicked again, as nothing was asked.
        let hit = Some(PeekHit::Close(1));
        assert_eq!(click_action(hit.map(|h| (h, false)), hit, false), Some(Clicked::Close(1)));
        let (now, twice) = (Instant::now(), Duration::from_millis(500));
        assert!(asks(None, 6, now, twice));
    }

    #[test]
    fn a_double_click_on_a_cross_asks_once() {
        let (start, twice) = (Instant::now(), Duration::from_millis(500));
        let last = Some((5, start));
        assert!(!asks(last, 5, start + Duration::from_millis(200), twice));
        assert!(asks(last, 5, start + Duration::from_millis(900), twice), "later it is meant: the question was answered with no");
        assert!(asks(last, 6, start + Duration::from_millis(200), twice), "another window");
    }

    #[test]
    fn a_player_has_its_keys_only_under_the_app_that_is_surely_its_own() {
        let player = |key, app: &str| Player { key, app: app.into(), playing: true, can_toggle: true, can_previous: false, can_next: false };
        let windows = [("spotify", "Spotify", r"C:\S\Spotify.exe"), ("work", "Browser.Work", r"C:\B\browser.exe"), ("home", "Browser.Home", r"C:\B\browser.exe")];
        let all = [player(1, "Spotify.exe"), player(2, "Browser.Work")];
        assert_eq!(player_for(&all, "spotify", &windows).map(|p| p.key), Some(1), "by its program's name");
        assert_eq!(player_for(&all, "work", &windows).map(|p| p.key), Some(2));
        assert_eq!(player_for(&all, "home", &windows), None);
        assert_eq!(player_for(&[player(3, "browser.exe")], "work", &windows), None, "it could be either profile's");
        assert_eq!(player_for(&[player(1, "Spotify"), player(4, "spotify.exe")], "spotify", &windows), None, "two players");
        let quiet = Player { can_toggle: false, ..player(1, "Spotify") };
        assert_eq!(player_for(&[quiet], "spotify", &windows), None, "nothing can be done with it");
    }

    #[test]
    #[ignore = "creates one hidden test window"]
    fn close_at_150_percent_reaches_only_the_test_window() {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, DispatchMessageW, IsWindow, MSG, PM_REMOVE,
            PeekMessageW, SC_CLOSE, WM_SYSCOMMAND, WS_EX_NOACTIVATE, WS_POPUP,
        };
        use windows::core::w;
        // Hidden, owned by this test thread. Never send input to the desktop.
        let (cards, _) = peek::cards(1, 1, false);
        let c = cards[0].close;
        let hit = peek::hit(&cards, None, c.x + 5.0, c.y + 5.0);
        assert_eq!(click_action(hit.map(|h| (h, false)), hit, false), Some(Clicked::Close(0)));
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 8, 8, None, None, None, None).unwrap();
            winwatch::request_close(hwnd.0 as isize).unwrap();
            let mut m = MSG::default();
            assert!(PeekMessageW(&mut m, Some(hwnd), WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE).as_bool());
            assert_eq!(m.wParam.0, SC_CLOSE as usize);
            DispatchMessageW(&m);
            let open = IsWindow(Some(hwnd)).as_bool();
            if open { let _ = DestroyWindow(hwnd); }
            assert!(!open);
        }
    }

    const A: isize = 1;
    const B: isize = 2;

    #[test]
    fn a_late_peek_tick_cannot_age_another_bar() {
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        // They were on dock A, and stand on B now: the tick that was on its way from A
        // stops only the timer there, however often it comes.
        let mut w = Watch::from(B, start);
        assert_eq!([w.look(A, after(130), || false), w.look(A, after(260), || false)], [Looked::Stray; 2]);
        assert_eq!(w.away, 0);
        // Two looks of its own, and they go.
        assert_eq!((w.look(B, after(130), || false), w.look(B, after(260), || false)), (Looked::Stays, Looked::Goes));
        // One of B's from before they were opened there again counts as none.
        let mut w = Watch::from(B, after(300));
        assert_eq!((w.look(B, after(310), || panic!("nobody looks")), w.away), (Looked::Stays, 0));
        assert_eq!((w.look(B, after(425), || false), w.away), (Looked::Stays, 1), "timers are a little early at times");
        // Back in between, it counts from the beginning.
        assert_eq!((w.look(B, after(560), || true), w.away), (Looked::Stays, 0));
        assert_eq!(w.look(B, after(690), || false), Looked::Stays);
        assert_eq!(w.look(B, after(820), || false), Looked::Goes);
    }

    #[test]
    fn a_preview_tracks_its_key_after_insert() {
        let row = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        // B's previews are up as A comes in front of it.
        assert_eq!((slot_of(&row(&["b", "c"]), 2, "b"), slot_of(&row(&["a", "b", "c"]), 3, "b")), (Some(0), Some(1)));
        // Under "more" it has no button, nor when it is hidden or has closed.
        assert_eq!((slot_of(&row(&["a", "b", "c"]), 1, "b"), slot_of(&row(&["a", "c"]), 2, "b")), (None, None));
        let at = |left| RectI { left, top: 1020, right: left + 40, bottom: 1060 };
        let was = (&[5isize, 6][..], false, at(100));
        assert_eq!(keeps(was, Some((&[5, 6], false, at(140)))), Keeps::Move, "to where it is now");
        assert_eq!(keeps(was, None), Keeps::Go);
        assert_eq!(keeps(was, Some((&[], false, at(100)))), Keeps::Go, "its last window has closed");
        assert_eq!(keeps(was, Some((&[5], false, at(100)))), Keeps::Turn);
        assert_eq!(keeps(was, Some((&[5, 6], true, at(140)))), Keeps::Turn, "a row for a player's keys comes");
        // A badge or a title changes nothing about where they are.
        assert_eq!(keeps(was, Some(was)), Keeps::Stay);
    }

    #[test]
    fn a_removed_bar_cannot_consume_aim() {
        let start = Instant::now();
        let after = |ms: u64| start + Duration::from_millis(ms);
        let row = |keys: &[&str]| keys.iter().map(|k| k.to_string()).collect::<Vec<_>>();
        let on_b = Crossed { dock: B, key: "mail".into(), due: after(300) };
        let waits = Some((on_b.dock, on_b.due));
        // The second screen has gone: its timer's last message finds nobody, and A's app
        // with the same number stays as it is.
        assert_eq!(tick(waits, A, after(300)), Tick::Stray);
        assert_eq!(crossed_now(&on_b, &[(A, row(&["web", "mail"]))]), None);
        // Still there, it is found wherever its dock and its button stand by then.
        assert_eq!(crossed_now(&on_b, &[(B, row(&["web", "mail"]))]), Some((0, 1)));
        assert_eq!(crossed_now(&on_b, &[(A, row(&["mail"])), (B, row(&["mail", "web"]))]), Some((1, 0)));
        assert_eq!(crossed_now(&on_b, &[(B, row(&["web"]))]), None, "it has closed");
        // A message from before the pointer went on to this button doesn't end the wait.
        assert_eq!((tick(waits, B, after(60)), tick(waits, B, after(290)), tick(None, B, after(300))), (Tick::Early, Tick::Due, Tick::Stray));
    }

    /// Previews above a bottom dock: from x 400 to 800, their bottom at y 900.
    const ABOVE: RectI = RectI { left: 400, top: 600, right: 800, bottom: 900 };

    #[test]
    fn moving_up_and_across_towards_the_previews_is_aiming_at_them() {
        // From the button at (450, 1000), up and to the right.
        assert!(aims_at((450, 1000), (480, 980), ABOVE, Side::Bottom));
        // Straight along the dock to the next button is not.
        assert!(!aims_at((450, 1000), (500, 1000), ABOVE, Side::Bottom));
        // Down, away from them, is not.
        assert!(!aims_at((450, 1000), (460, 1010), ABOVE, Side::Bottom));
        // Not moving at all is not.
        assert!(!aims_at((450, 1000), (450, 1000), ABOVE, Side::Bottom));
    }

    #[test]
    fn on_a_side_dock_the_previews_are_aimed_at_sideways() {
        // Previews right of a left dock: their left edge at x 100.
        let right = RectI { left: 100, top: 300, right: 400, bottom: 700 };
        assert!(aims_at((30, 350), (50, 380), right, Side::Left));
        assert!(!aims_at((30, 350), (30, 400), right, Side::Left));
    }
}
