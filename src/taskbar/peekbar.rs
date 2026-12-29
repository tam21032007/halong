//! When the previews (see `peek`) open and close, and clicks on them. One that
//! is dragged goes on as a `haul`.

use smooth_core::tasks::media_owner;
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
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

/// The player whose keys belong under the windows of the button `key`. The
/// previews are of a whole app, so it is only there when one player is sure to be
/// that app's: nothing is guessed between two, and the player the island shows
/// stands in for nobody. `windows`: each one's button, app id and program.
fn player_for<'a>(players: &'a [Player], key: &str, windows: &[(&str, &str, &str)]) -> Option<&'a Player> {
    let mut its = players.iter().filter(|p| media_owner(&p.app, windows.iter().copied()) == Some(key));
    let p = its.next()?;
    (its.next().is_none() && (p.can_previous || p.can_toggle || p.can_next)).then_some(p)
}

impl Host {
    /// Opens the previews of app `g` beside its button on dock `i`. Whether
    /// it did: an app without windows, or with too many, has none.
    pub(super) fn show_peek(&mut self, i: usize, g: usize) -> bool {
        let Some(group) = self.bar_groups(i).get(g).cloned() else { return false };
        let (key, windows) = (group.key, group.windows);
        let Some(anchor) = self.bars[i].part_on_screen(BarHit::Task(g)) else { return false };
        if self.peek.as_ref().is_some_and(|p| p.key == key && p.bar == i && p.windows == windows) {
            return true;
        }
        self.open_peek(i, key, windows, anchor)
    }

    fn open_peek(&mut self, i: usize, key: String, windows: Vec<isize>, anchor: RectI) -> bool {
        let mon = self.bars[i].monitor.clone();
        let vertical = self.side.is_vertical();
        let room = (mon.rect.width() as f32 / mon.scale, mon.rect.height() as f32 / mon.scale);
        let player = self.player_of(&key);
        if !peek::fits(windows.len(), vertical, player.is_some(), room) {
            self.close_peek();
            return false;
        }
        self.tip.hide();
        let of = || PeekOf { key: &key, bar: i, anchor, monitor: &mon, side: self.side, windows: windows.clone(), player: player.clone() };
        // The glass that is there goes on to it.
        if let Some(mut p) = self.peek.take() {
            match p.turn(of()) {
                Ok(true) => {
                    self.draw_peek(&p);
                    self.peek = Some(p);
                    return true;
                }
                Ok(false) => {}
                Err(e) => log::debug(&format!("taskbar previews don't turn: {e}")),
            }
        }
        match Peek::open(&self.dev, &self.theme, of()) {
            Ok(p) => {
                self.draw_peek(&p);
                p.show();
                self.peek = Some(p);
                unsafe {
                    SetTimer(Some(self.bars[i].hwnd), TIMER_PEEK, PEEK_MS, None);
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

    pub(super) fn close_peek(&mut self) {
        let Some(mut p) = self.peek.take() else { return };
        // What it is fades out by itself, and takes the pointer no more.
        p.leave();
        let bar = p.bar;
        self.peeks_going.push(p);
        if let Some(b) = self.bars.first() {
            unsafe {
                SetTimer(Some(b.hwnd), super::TIMER_FADE, super::flyout::FADE_MS, None);
            }
        }
        // The dock stayed as it was for them (see `on_bar_left`).
        let left = self.bars.get(bar).is_some_and(|b| !pointer_in(b.body()));
        if left && self.hover.is_none() {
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
        if self.peek.as_ref().is_some_and(|p| p.bar == i) {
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

    /// Keeps open previews in step with the app's windows.
    pub(super) fn refresh_peek(&mut self) {
        let Some(p) = &self.peek else { return };
        let now = self.bar_groups(p.bar).into_iter().find(|g| g.key == p.key).map(|g| g.windows).unwrap_or_default();
        let player = self.player_of(&p.key);
        // A row for keys comes or goes: the previews take another size.
        if now == p.windows && player.is_some() == p.player.is_some() {
            if let Some(p) = &mut self.peek {
                p.player = player;
            }
            self.draw_peek_again();
        } else if now.is_empty() {
            self.close_peek();
        } else {
            let (i, key, anchor) = (p.bar, p.key.clone(), p.anchor);
            self.open_peek(i, key, now, anchor);
        }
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
        self.aim_wait = None;
        let Some(shown) = &self.peek else { return };
        let Some(BarHit::Task(g)) = part else { return };
        let aims = from.zip(now).is_some_and(|(f, t)| aims_at(f, t, shown.rect, self.side));
        self.aim_wait = Some((i, g));
        unsafe {
            SetTimer(Some(self.bars[i].hwnd), TIMER_AIM, if aims { AIM_MS } else { NEXT_MS }, None);
        }
    }

    /// The pointer stayed on a button it crossed: its previews show now,
    /// unless it went on into the previews.
    pub(super) fn on_aim_timer(&mut self, i: usize) {
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_AIM);
        }
        let Some((b, g)) = self.aim_wait.take() else { return };
        let still = self.hover == Some((self.bars[b].hwnd.0 as isize, BarHit::Task(g)));
        if still && self.peek.as_ref().is_some_and(|p| !pointer_in(p.rect)) && !self.show_peek(b, g) {
            self.close_peek();
        }
    }

    pub(super) fn on_peek_timer(&mut self, i: usize) {
        if let Some(p) = &mut self.peek {
            // Pulled at, but not far enough yet to come along.
            let held = matches!(p.pressed, Some((_, false))) && unsafe { GetCapture() } == p.hwnd;
            p.away = if held || pointer_in(p.rect) || pointer_in(p.anchor) { 0 } else { p.away + 1 };
            if p.away < AWAY_LOOKS {
                return;
            }
        }
        unsafe {
            let _ = KillTimer(Some(self.bars[i].hwnd), TIMER_PEEK);
        }
        self.close_peek();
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
                    Some(Clicked::Close(k)) => {
                        match winwatch::request_close(*p.windows.get(k)?) {
                            Ok(()) => {
                                if p.windows.len() == 1 { self.close_peek(); }
                            }
                            Err(e) => {
                                log::debug(&format!("taskbar close request failed: {e}"));
                                p.failed_close = Some(k);
                                self.draw_peek_again();
                            }
                        }
                        self.look_again();
                    }
                    Some(Clicked::Open(k)) => {
                        let (h, from, bar) = (*p.windows.get(k)?, p.hwnd, p.bar);
                        // The previews go last: a minimised window may not come
                        // back once they are gone (#285).
                        self.note_button(h, bar);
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
        let (cards, _) = peek::cards(1, false, false);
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
