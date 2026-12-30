//! Tucking the dock away: into its edge while a maximised window (or one
//! snapped under it) has the screen, and altogether for a fullscreen app.
//! Pushing the pointer against the edge brings a tucked dock back; it goes
//! again once the pointer has left it. Over a fullscreen app it only comes
//! with Start or Search, and stays after them while it is in use.
//!
//! Window events drive it. The only timer runs while a dock is out over a
//! window or a fullscreen app, to notice the pointer leaving.

use crate::config::BarHide;
use crate::layout::RectI;
use crate::monitors::{is_desktop, is_fullscreen, is_only_large};

use super::geometry::Side;

/// What has a dock's screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Cover {
    /// Nothing that minds the dock.
    #[default]
    Clear,
    /// A window wants the dock's space.
    Window,
    /// A fullscreen app or game.
    Fullscreen,
}

/// Where the dock is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Place {
    #[default]
    Out,
    /// Inside its edge, listening for the pointer there.
    Tucked,
    /// Not on screen at all.
    Gone,
}

/// A window on the dock's screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub rect: RectI,
    /// Without the edges nobody sees, which are only there to be grabbed.
    pub shown: RectI,
    pub maximised: bool,
    /// Snapped to a side or corner.
    pub snapped: bool,
    /// Has a resizable border or a title bar, even one it draws itself.
    pub framed: bool,
    pub class: String,
}

/// What covers a screen showing `windows` (front one first) whose dock
/// lies on `dock`; `game` when Windows says a Direct3D game holds the
/// screen exclusively.
pub fn cover_of(windows: &[Seen], screen: RectI, dock: RectI, mode: BarHide, game: bool) -> Cover {
    // A maximised window only wants room, even one that is exactly the
    // screen (apps drawing their own title bar are, over a tucked dock);
    // one with no frame at all that is exactly the screen is a borderless
    // game, and so is any that covers it while Windows says a game has it.
    // One with a frame that is only as large as the screen wants no more either.
    let covers = |w: &Seen| is_fullscreen(w.rect, screen, &w.class);
    let whole = |w: &Seen| if w.maximised { !w.framed && w.rect == screen } else { !w.framed || !is_only_large(w.rect, screen) };
    let fills = |w: &Seen| covers(w) && (game || whole(w));
    // What is behind the desktop can't be seen.
    let windows = windows.split(|w| is_desktop(&w.class)).next().unwrap_or_default();
    if windows.first().is_some_and(fills) {
        return Cover::Fullscreen;
    }
    let touches = |r: RectI| r.left < dock.right && r.right > dock.left && r.top < dock.bottom && r.bottom > dock.top;
    let wants_room = |w: &Seen| w.maximised || covers(w) || (w.snapped && touches(w.rect));
    match mode {
        BarHide::Always => Cover::Window,
        BarHide::Maximized | BarHide::Touched if windows.iter().any(wants_room) => Cover::Window,
        BarHide::Touched if windows.iter().any(|w| touches(w.shown)) => Cover::Window,
        BarHide::Maximized | BarHide::Touched | BarHide::Off => Cover::Clear,
    }
}

/// How many looks in a row must find the pointer away before the dock goes.
const AWAY_LOOKS: u32 = 2;
/// How many looks a dock stays out to show an app that flashes (5 s).
const FLASH_LOOKS: u32 = 20;

/// One dock's hiding.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Hiding {
    cover: Cover,
    /// Out over the window because the pointer called it, or over whatever
    /// covers the screen because it was in use as Start or Search closed.
    called: bool,
    away: u32,
    /// Looks left to stay out for an app that flashes.
    hold: u32,
    /// Start or Search is open: the dock is out with it, as Windows' own
    /// taskbar is, even over a game.
    panel: bool,
    /// An app on the dock has an unread notification or is flashing while
    /// `show_on_notification` is on: keep a tucked dock out until cleared.
    alert: bool,
}

impl Hiding {
    pub fn place(&self) -> Place {
        if self.panel {
            return Place::Out;
        }
        match self.cover {
            Cover::Clear => Place::Out,
            Cover::Window if self.called || self.alert => Place::Out,
            Cover::Fullscreen if self.called => Place::Out,
            Cover::Window => Place::Tucked,
            Cover::Fullscreen => Place::Gone,
        }
    }

    /// Whether it is out with Start or Search.
    pub fn with_panel(&self) -> bool {
        self.panel
    }

    /// Whether the dock is out over a window or a fullscreen app, and so must
    /// notice the pointer leaving.
    pub fn watching(&self) -> bool {
        self.cover != Cover::Clear && self.called && !self.panel && !(self.cover == Cover::Window && self.alert)
    }

    /// The windows changed. A dock in use (`busy`: the pointer is on it, or
    /// a menu of it is open) isn't pulled away from under the pointer.
    pub fn set_cover(self, cover: Cover, busy: bool) -> Hiding {
        if cover == self.cover {
            return self;
        }
        Hiding { cover, called: cover == Cover::Window && busy, away: 0, hold: 0, ..self }
    }

    /// Start or Search opened or closed. Closing it with the dock in use
    /// (`busy`) leaves the dock out until it is left, even over a game: its
    /// menus close Start to come in front, and must not go with it (#357).
    pub fn set_panel(self, open: bool, busy: bool) -> Hiding {
        if open == self.panel {
            return self;
        }
        let called = if open { self.called } else { self.cover != Cover::Clear && busy };
        Hiding { panel: open, called, away: 0, hold: 0, ..self }
    }

    /// An app on the dock has an unread notification or is flashing while
    /// `show_on_notification` is on: keep a tucked dock out until cleared.
    /// Never brings the dock over a fullscreen app.
    pub fn set_alert(self, alert: bool, busy: bool) -> Hiding {
        if alert == self.alert {
            return self;
        }
        let called = if alert || self.cover == Cover::Fullscreen {
            self.called
        } else {
            self.cover == Cover::Window && busy
        };
        Hiding { alert, called, away: 0, hold: 0, ..self }
    }

    /// The pointer pushed against the edge. Never brings the dock over a
    /// fullscreen app, nor sends away one that is in use there.
    pub fn call(self) -> Hiding {
        Hiding { called: self.cover == Cover::Window || self.called, away: 0, ..self }
    }

    /// An app on it flashes for attention: out for a moment over a window, as
    /// nobody sees it on a tucked dock (#293). Never over a fullscreen app.
    pub fn flash(self) -> Hiding {
        let over = self.cover == Cover::Window;
        Hiding { hold: if over { FLASH_LOOKS } else { 0 }, ..self.call() }
    }

    /// A look at the pointer while the dock is `watching`.
    pub fn look(self, busy: bool) -> Hiding {
        let away = if busy || self.hold > 0 { 0 } else { self.away + 1 };
        Hiding { away, hold: self.hold.saturating_sub(1), called: self.called && away < AWAY_LOOKS, ..self }
    }
}

/// How far beside a dock that was called the pointer may be for it to stay out
/// (DIP): a hand that slips off it by a little doesn't lose it. No further, as
/// apps have what one types into right above it.
const SLIP: f32 = 8.0;

/// The dock with that room around it (px).
pub fn around(dock: RectI, scale: f32) -> RectI {
    let by = (SLIP * scale).round() as i32;
    RectI { left: dock.left - by, top: dock.top - by, right: dock.right + by, bottom: dock.bottom + by }
}

/// Once open, keep the dock out across the entire gap to its calling
/// edge. Use actual screen pixels, including rounding at fractional DPI.
/// This strip is only for pointer checks, never a window or a click target.
pub fn keep_open_strip(dock: RectI, screen: RectI, minimum: i32, side: Side) -> RectI {
    let gap = match side {
        Side::Bottom => screen.bottom - dock.bottom,
        Side::Top => dock.top - screen.top,
        Side::Left => dock.left - screen.left,
        Side::Right => screen.right - dock.right,
    };
    strip_rect(dock, screen, minimum.max(gap), side)
}

/// The strip of a tucked dock's window (physical px): `t` thick, against the
/// screen's edge. It is only as long as the dock: beside it windows have
/// buttons of their own down to the edge, and in the corners at the top.
pub fn strip_rect(dock: RectI, screen: RectI, t: i32, side: Side) -> RectI {
    match side {
        Side::Left => RectI { left: screen.left, right: screen.left + t, ..dock },
        Side::Right => RectI { left: screen.right - t, right: screen.right, ..dock },
        Side::Top => RectI { top: screen.top, bottom: screen.top + t, ..dock },
        Side::Bottom => RectI { top: screen.bottom - t, bottom: screen.bottom, ..dock },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: RectI = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
    const DOCK: RectI = RectI { left: 0, top: 310, right: 50, bottom: 770 };

    fn win(rect: RectI, maximised: bool, snapped: bool) -> Seen {
        Seen { rect, shown: rect, maximised, snapped, framed: true, class: "App".into() }
    }

    fn cover(windows: &[Seen], mode: BarHide) -> Cover {
        cover_of(windows, SCREEN, DOCK, mode, false)
    }

    #[test]
    fn a_called_bar_counts_consecutive_idle_looks() {
        let called = Hiding::default().set_cover(Cover::Window, false).call();
        assert_eq!((called.place(), called.watching()), (Place::Out, true));
        // Left, back on it, left again: only two looks in a row send it away.
        let mut h = called;
        let places = [false, true, false, false].map(|busy| {
            h = h.look(busy);
            h.place()
        });
        assert_eq!(places, [Place::Out, Place::Out, Place::Out, Place::Tucked]);
        assert!(!h.watching(), "nobody looks any more");
        // A look that finds a button held down elsewhere counts for both.
        assert_eq!(called.look(false).look(false).place(), Place::Tucked);
        // One that shows an app that flashes stays for that, whatever the looks find.
        assert_eq!(called.flash().look(false).look(false).look(false).place(), Place::Out);
    }

    #[test]
    fn slip_and_edge_gap_are_independent() {
        // At 125 %, 40 px off each edge.
        let docks = [
            (Side::Bottom, RectI { left: 600, top: 980, right: 1320, bottom: 1040 }, (900, 1070), (590, 1070)),
            (Side::Top, RectI { left: 600, top: 40, right: 1320, bottom: 100 }, (900, 10), (590, 10)),
            (Side::Left, RectI { left: 40, top: 300, right: 100, bottom: 800 }, (10, 500), (10, 290)),
            (Side::Right, RectI { left: 1820, top: 300, right: 1880, bottom: 800 }, (1910, 500), (1910, 290)),
        ];
        for (side, dock, in_the_gap, past_its_end) in docks {
            let near = around(dock, 1.25);
            assert_eq!((near.left, near.top, near.right, near.bottom), (dock.left - 10, dock.top - 10, dock.right + 10, dock.bottom + 10), "{side:?}");
            let strip = keep_open_strip(dock, SCREEN, 2, side);
            let stays = |(x, y): (i32, i32)| near.contains(x, y) || strip.contains(x, y);
            // The gap is wider than that, and its middle still keeps the dock out.
            assert!(stays(in_the_gap) && !near.contains(in_the_gap.0, in_the_gap.1), "{side:?}");
            assert!(!stays(past_its_end), "{side:?}: in the corner beside it are other things");
        }
    }

    #[test]
    fn a_called_dock_stays_only_with_the_pointer_on_it_or_just_beside_it() {
        let dock = RectI { left: 310, top: 1000, right: 1610, bottom: 1070 };
        let near = around(dock, 1.25);
        assert_eq!(near, RectI { left: 300, top: 990, right: 1620, bottom: 1080 });
        // The box one types into, right above the dock, and the corner beside it.
        assert!(!near.contains(900, 980) && !near.contains(100, 1060));
    }

    #[test]
    fn a_game_windows_says_holds_the_screen_removes_the_dock_even_with_a_frame() {
        // Older games: maximised, with a frame, exactly the screen (#37).
        let game = win(SCREEN, true, false);
        assert_eq!(cover_of(&[game.clone()], SCREEN, DOCK, BarHide::Maximized, false), Cover::Window);
        assert_eq!(cover_of(&[game.clone()], SCREEN, DOCK, BarHide::Maximized, true), Cover::Fullscreen);
        assert_eq!(cover_of(&[game], SCREEN, DOCK, BarHide::Off, true), Cover::Fullscreen);
        // A game on another screen doesn't send this one's dock away.
        let small = win(RectI { left: 100, top: 100, right: 800, bottom: 600 }, false, false);
        assert_eq!(cover_of(&[small], SCREEN, DOCK, BarHide::Off, true), Cover::Clear);
    }

    #[test]
    fn a_maximised_window_covers_the_dock_even_behind_a_small_one() {
        // Maximised windows hang a few pixels over the screen.
        let max = win(RectI { left: -8, top: -8, right: 1928, bottom: 1088 }, true, false);
        let small = win(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false, false);
        assert_eq!(cover(&[small.clone()], BarHide::Maximized), Cover::Clear);
        assert_eq!(cover(&[small, max.clone()], BarHide::Maximized), Cover::Window);
        assert_eq!(cover(&[max], BarHide::Off), Cover::Clear);
    }

    #[test]
    fn a_window_in_the_way_sends_the_dock_off_only_where_it_can_be_seen() {
        let beside = win(RectI { left: 50, top: 300, right: 900, bottom: 800 }, false, false);
        let over = win(RectI { left: 49, top: 300, right: 900, bottom: 800 }, false, false);
        assert_eq!(cover(&[beside.clone()], BarHide::Touched), Cover::Clear, "edge to edge is not in the way");
        assert_eq!(cover(&[beside.clone(), over.clone()], BarHide::Touched), Cover::Window, "one behind another counts too");
        assert_eq!(cover(&[over.clone()], BarHide::Maximized), Cover::Clear, "the usual way leaves it");
        // Its invisible edge alone reaches under the dock.
        let edge = Seen { rect: RectI { left: 42, ..beside.rect }, ..beside };
        assert_eq!(cover(&[edge], BarHide::Touched), Cover::Clear);
        // Behind the desktop nothing is seen, and a maximised one always wants room.
        let desktop = Seen { class: "Progman".into(), ..win(SCREEN, false, false) };
        assert_eq!(cover(&[desktop, over], BarHide::Touched), Cover::Clear);
        assert_eq!(cover(&[win(RectI { left: 60, ..SCREEN }, true, false)], BarHide::Touched), Cover::Window);
    }

    #[test]
    fn a_borderless_game_maximised_to_exactly_the_screen_removes_the_dock_in_every_mode() {
        // No frame at all: it is the whole screen, as a game is.
        let game = Seen { framed: false, ..win(SCREEN, true, false) };
        for mode in [BarHide::Off, BarHide::Maximized, BarHide::Always] {
            assert_eq!(cover(&[game.clone()], mode), Cover::Fullscreen, "{mode:?}");
        }
    }

    #[test]
    fn an_app_drawing_its_own_title_bar_maximised_over_a_tucked_dock_only_wants_room() {
        // VS Code and the like keep a resizable frame but hang nothing over
        // the edges: exactly the screen once the dock tucks. Counting that as
        // fullscreen sent the dock away and back, over and over.
        let code = win(SCREEN, true, false);
        assert_eq!(cover(&[code.clone()], BarHide::Maximized), Cover::Window);
        assert_eq!(cover(&[code], BarHide::Off), Cover::Clear);
    }

    #[test]
    fn a_window_as_large_as_the_screen_that_is_not_maximised_only_wants_room() {
        // Some apps keep the size of a maximised window as they go back from it. The
        // dock was gone altogether then, and the edge didn't bring it.
        let large = win(RectI { left: -9, top: -9, right: 1929, bottom: 1089 }, false, false);
        for mode in [BarHide::Touched, BarHide::Maximized, BarHide::Always] {
            assert_eq!(cover(&[large.clone()], mode), Cover::Window, "{mode:?}");
        }
        assert_eq!(cover(&[large.clone()], BarHide::Off), Cover::Clear, "as with a maximised one");
        let dock = Hiding::default().set_cover(cover(&[large.clone()], BarHide::Touched), false);
        assert_eq!((dock.place(), dock.call().place()), (Place::Tucked, Place::Out), "the edge brings it");
        // Without a frame it is a game or a film, and so it is when Windows says so.
        let film = Seen { framed: false, ..large.clone() };
        assert_eq!(cover(&[film], BarHide::Touched), Cover::Fullscreen);
        assert_eq!(cover_of(&[large], SCREEN, DOCK, BarHide::Touched, true), Cover::Fullscreen);
    }

    #[test]
    fn a_window_snapped_over_the_dock_covers_it_and_one_beside_it_does_not() {
        let left = win(RectI { left: 0, top: 0, right: 960, bottom: 1080 }, false, true);
        let right = win(RectI { left: 960, top: 0, right: 1920, bottom: 1080 }, false, true);
        assert_eq!(cover(&[left], BarHide::Maximized), Cover::Window);
        assert_eq!(cover(&[right], BarHide::Maximized), Cover::Clear);
    }

    #[test]
    fn a_fullscreen_app_in_front_removes_the_dock_in_every_mode() {
        let full = win(SCREEN, false, false);
        let small = win(RectI { left: 400, top: 200, right: 900, bottom: 600 }, false, false);
        for mode in [BarHide::Off, BarHide::Maximized, BarHide::Always] {
            assert_eq!(cover(&[full.clone(), small.clone()], mode), Cover::Fullscreen);
        }
        // With another window in front of it, the person is using that one.
        assert_eq!(cover(&[small.clone(), full.clone()], BarHide::Off), Cover::Clear);
        assert_eq!(cover(&[small, full], BarHide::Maximized), Cover::Window);
    }

    #[test]
    fn always_covers_an_empty_screen() {
        assert_eq!(cover(&[], BarHide::Always), Cover::Window);
        assert_eq!(cover(&[], BarHide::Maximized), Cover::Clear);
    }

    #[test]
    fn a_covered_dock_tucks_comes_when_called_and_goes_once_left() {
        let h = Hiding::default();
        assert_eq!(h.place(), Place::Out);
        let h = h.set_cover(Cover::Window, false);
        assert_eq!((h.place(), h.watching()), (Place::Tucked, false));
        let h = h.call();
        assert_eq!((h.place(), h.watching()), (Place::Out, true));
        // One look away, back on it, then away for good.
        let h = h.look(false).look(true).look(false);
        assert_eq!(h.place(), Place::Out);
        let h = h.look(false);
        assert_eq!((h.place(), h.watching()), (Place::Tucked, false));
        // The window goes: the dock is simply out.
        let h = h.call().set_cover(Cover::Clear, false);
        assert_eq!((h.place(), h.watching()), (Place::Out, false));
    }

    #[test]
    fn crossing_the_bottom_gap_never_hides_an_open_dock_while_moving() {
        let out = Hiding::default().set_cover(Cover::Window, false).call();
        for (screen, gap) in [
            (RectI { left: -2560, top: 0, right: 0, bottom: 1440 }, 6),
            (RectI { left: 2560, top: -154, right: 6400, bottom: 2006 }, 9),
        ] {
            let dock = RectI { left: screen.left + 400, top: screen.bottom - gap - 99, right: screen.right - 400, bottom: screen.bottom - gap };
            let strip = keep_open_strip(dock, screen, 2, Side::Bottom);
            let called = strip_rect(dock, screen, 2, Side::Bottom);
            assert_eq!(called.height(), 2);
            assert!(!called.contains(dock.left, dock.bottom));
            for x in [dock.left, dock.left + 100, dock.right - 1] {
                for y in dock.bottom..screen.bottom {
                    assert_eq!(out.look(strip.contains(x, y)).look(strip.contains(x, y)).place(), Place::Out);
                }
            }
            for (x, y) in [(dock.left - 1, dock.bottom), (dock.right, dock.bottom), (dock.left, screen.bottom), (dock.left, dock.bottom - 1)] {
                assert_eq!(out.look(strip.contains(x, y)).look(strip.contains(x, y)).place(), Place::Tucked);
            }
        }
    }

    #[test]
    fn the_gap_respects_side_dock_ends_and_flush_docks_keep_their_edge() {
        let left = RectI { left: 8, right: 58, ..DOCK };
        let right = RectI { left: 1862, right: 1912, ..DOCK };
        let top = RectI { left: 500, top: 8, right: 1000, bottom: 58 };
        assert_eq!(keep_open_strip(left, SCREEN, 2, Side::Left), RectI { left: 0, right: 8, ..left });
        assert_eq!(keep_open_strip(right, SCREEN, 2, Side::Right), RectI { left: 1912, right: 1920, ..right });
        assert_eq!(keep_open_strip(top, SCREEN, 2, Side::Top), RectI { top: 0, bottom: 8, ..top });
        assert_eq!(keep_open_strip(DOCK, SCREEN, 2, Side::Left), strip_rect(DOCK, SCREEN, 2, Side::Left));
    }

    #[test]
    fn a_dock_in_use_stays_until_it_is_left_and_window_events_do_not_hurry_it() {
        let h = Hiding::default().set_cover(Cover::Window, true);
        assert_eq!((h.place(), h.watching()), (Place::Out, true));
        // The same window moving again changes nothing.
        assert_eq!(h.set_cover(Cover::Window, false), h);
    }

    #[test]
    fn nothing_behind_the_lifted_desktop_hides_the_dock() {
        let desktop = Seen { class: "WorkerW".into(), ..win(SCREEN, false, false) };
        let game = win(SCREEN, false, false);
        assert_eq!(cover(&[desktop.clone(), game.clone()], BarHide::Maximized), Cover::Clear);
        assert_eq!(cover(&[game, desktop], BarHide::Maximized), Cover::Fullscreen);
    }

    #[test]
    fn a_fullscreen_app_cannot_be_interrupted() {
        let h = Hiding::default().set_cover(Cover::Fullscreen, true);
        assert_eq!((h.place(), h.call().place()), (Place::Gone, Place::Gone));
        // Back to a maximised window: tucked, not out.
        assert_eq!(h.set_cover(Cover::Window, false).place(), Place::Tucked);
    }

    #[test]
    fn a_flashing_app_brings_a_tucked_dock_out_for_a_moment() {
        let h = Hiding::default().set_cover(Cover::Window, false).flash();
        assert_eq!((h.place(), h.watching()), (Place::Out, true));
        // It stays for its time with the pointer elsewhere, then goes.
        let held = (0..FLASH_LOOKS).fold(h, |h, _| h.look(false));
        assert_eq!(held.place(), Place::Out);
        assert_eq!((0..AWAY_LOOKS).fold(held, |h, _| h.look(false)).place(), Place::Tucked);
        // The pointer on it keeps it after that.
        assert_eq!((0..FLASH_LOOKS * 2).fold(h, |h, _| h.look(true)).place(), Place::Out);
    }

    #[test]
    fn a_flashing_app_never_brings_the_dock_over_a_game_nor_moves_one_that_is_out() {
        let game = Hiding::default().set_cover(Cover::Fullscreen, false);
        assert_eq!(game.flash().place(), Place::Gone);
        // Nor once the game is left for a maximised window.
        assert_eq!(game.flash().set_cover(Cover::Window, false).place(), Place::Tucked);
        let out = Hiding::default().flash();
        assert_eq!((out.place(), out.watching()), (Place::Out, false));
    }

    #[test]
    fn start_or_search_brings_the_dock_out_even_over_a_game() {
        for cover in [Cover::Window, Cover::Fullscreen] {
            let h = Hiding::default().set_cover(cover, false);
            assert_ne!(h.place(), Place::Out, "{cover:?}");
            let open = h.set_panel(true, false);
            assert_eq!(open.place(), Place::Out, "{cover:?}");
            // The windows changing under Start keep it out.
            assert_eq!(open.set_cover(Cover::Window, false).place(), Place::Out, "{cover:?}");
            // Closed with the pointer away: the dock goes back.
            assert_eq!(open.set_panel(false, false).place(), h.place(), "{cover:?}");
        }
    }

    #[test]
    fn closing_start_with_the_pointer_on_the_dock_keeps_it_out_over_a_window() {
        let h = Hiding::default().set_cover(Cover::Window, false).set_panel(true, false);
        let closed = h.set_panel(false, true);
        assert_eq!((closed.place(), closed.watching()), (Place::Out, true));
    }

    #[test]
    fn closing_start_with_the_dock_in_use_keeps_it_out_over_a_game_until_it_is_left() {
        // A right-click on an app: its menu closes Start to come in front.
        let start = Hiding::default().set_cover(Cover::Fullscreen, false).set_panel(true, false);
        let menu = start.set_panel(false, true);
        assert_eq!((menu.place(), menu.watching()), (Place::Out, true));
        // Window events and an app that flashes don't pull it away.
        assert_eq!(menu.set_cover(Cover::Fullscreen, true).look(true).place(), Place::Out);
        assert_eq!(menu.flash().place(), Place::Out);
        // Left alone it goes altogether, and pushing the edge can't call it.
        let left = (0..AWAY_LOOKS).fold(menu, |h, _| h.look(false));
        assert_eq!((left.place(), left.watching()), (Place::Gone, false));
        assert_eq!(left.call().place(), Place::Gone);
    }

    #[test]
    fn the_strip_lies_on_the_screen_edge_beside_the_dock() {
        assert_eq!(strip_rect(DOCK, SCREEN, 2, Side::Left), RectI { right: 2, ..DOCK });
        // An island dock floats off the edge; its strip doesn't.
        let right = RectI { left: 1860, top: 310, right: 1910, bottom: 770 };
        assert_eq!(strip_rect(right, SCREEN, 2, Side::Right), RectI { left: 1918, right: 1920, ..right });
        let bottom = RectI { left: 700, top: 1030, right: 1200, bottom: 1080 };
        assert_eq!(strip_rect(bottom, SCREEN, 2, Side::Bottom), RectI { top: 1078, bottom: 1080, ..bottom });
        let top = RectI { left: 700, top: 0, right: 1200, bottom: 50 };
        assert_eq!(strip_rect(top, SCREEN, 2, Side::Top), RectI { bottom: 2, ..top });
    }

    #[test]
    fn an_alert_keeps_a_tucked_dock_out_continuously_until_cleared() {
        let tucked = Hiding::default().set_cover(Cover::Window, false);
        assert_eq!(tucked.place(), Place::Tucked);
        let alerting = tucked.set_alert(true, false);
        assert_eq!((alerting.place(), alerting.watching()), (Place::Out, false));
        // Even after many away looks, the dock stays out while the alert holds.
        let still = (0..FLASH_LOOKS * 3).fold(alerting, |h, _| h.look(false));
        assert_eq!(still.place(), Place::Out);
        // Once the notification/flash is cleared with the pointer elsewhere, it tucks again.
        let cleared = still.set_alert(false, false);
        assert_eq!((cleared.place(), cleared.watching()), (Place::Tucked, false));
    }

    #[test]
    fn clearing_an_alert_while_the_dock_is_in_use_waits_for_the_pointer_to_leave() {
        let alerting = Hiding::default().set_cover(Cover::Window, false).set_alert(true, false);
        let cleared = alerting.set_alert(false, true);
        assert_eq!((cleared.place(), cleared.watching()), (Place::Out, true));
        let left = (0..AWAY_LOOKS).fold(cleared, |h, _| h.look(false));
        assert_eq!((left.place(), left.watching()), (Place::Tucked, false));
    }

    #[test]
    fn an_alert_never_brings_the_dock_over_a_fullscreen_app_and_shows_once_left() {
        let game = Hiding::default().set_cover(Cover::Fullscreen, false).set_alert(true, false);
        assert_eq!((game.place(), game.watching()), (Place::Gone, false));
        // Leaving fullscreen for a maximised window brings the dock out while the alert is still active.
        let back = game.set_cover(Cover::Window, false);
        assert_eq!((back.place(), back.watching()), (Place::Out, false));
        // Clearing it tucks again.
        assert_eq!(back.set_alert(false, false).place(), Place::Tucked);
    }

    #[test]
    fn an_alert_survives_a_window_maximising_over_a_clear_screen() {
        let clear = Hiding::default().set_alert(true, false);
        assert_eq!(clear.place(), Place::Out);
        let max = clear.set_cover(Cover::Window, false);
        assert_eq!((max.place(), max.watching()), (Place::Out, false));
        assert_eq!(max.set_alert(false, false).place(), Place::Tucked);
    }
}
