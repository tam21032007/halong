//! Over the upper edge of the screen: the island comes from there at the start,
//! after what filled the screen, and where the pointer went to another screen;
//! and it goes back the same way. For a game it is gone at once: nothing of ours
//! may move over that.

use super::*;
use crate::render::spring;

/// The island has gone over the edge, or is to come for the first time.
pub(super) const TIMER_EDGE: usize = 22;
/// The dock comes first, and the island after its wave.
const START_MS: u32 = 350;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) enum Edge {
    /// The program has just begun.
    #[default]
    Before,
    Here,
    /// On its way out, for what fills the screen or as it was paused.
    Leaving,
    /// On its way out, to come again on the pointer's screen.
    Going,
    Away,
}

/// What is to happen when the island should be seen, or not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Nothing,
    Come,
    Sink,
    /// Out of sight, without a movement.
    Vanish,
}

/// `moves`: there is something to be seen, and Windows wants movement. `at_once`:
/// a game wants the screen.
fn step(at: Edge, show: bool, moves: bool, at_once: impl FnOnce() -> bool) -> Step {
    match (at, show) {
        (Edge::Before, _) | (Edge::Here | Edge::Going, true) | (Edge::Leaving | Edge::Away, false) => Step::Nothing,
        (Edge::Leaving | Edge::Away, true) => Step::Come,
        (Edge::Here | Edge::Going, false) => if moves && !at_once() { Step::Sink } else { Step::Vanish },
    }
}

impl App {
    /// At the start: once the dock has come.
    pub(super) fn come_after_dock(&self) {
        self.edge_timer(Some(START_MS));
    }

    fn edge_timer(&self, ms: Option<u32>) {
        unsafe {
            match ms {
                Some(ms) => _ = SetTimer(Some(self.hwnd()), TIMER_EDGE, ms, None),
                None => _ = KillTimer(Some(self.hwnd()), TIMER_EDGE),
            }
        }
    }

    /// The island is to be seen, or not: paused, or behind what fills the screen.
    pub(super) fn show_or_hide(&mut self, show: bool) {
        let moves = self.visual.is_seen() && crate::ui::hover::animations_on();
        let game = || foreground::game_in_front(&self.cfg.current.island.games);
        match step(self.edge, show, moves, game) {
            Step::Nothing => {}
            Step::Come => self.come(),
            Step::Sink => self.sink(Edge::Leaving),
            Step::Vanish => {
                self.edge_timer(None);
                self.edge = Edge::Away;
                self.in_sight(false);
            }
        }
    }

    fn in_sight(&self, on: bool) {
        let _ = self.visual.set_visible(on);
        unsafe {
            let _ = ShowWindow(self.hwnd(), if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }

    fn come(&mut self) {
        self.edge_timer(None);
        self.edge = Edge::Here;
        let seen = !unseen(self.size, self.is_live(), self.cfg.current.island.idle);
        if seen && crate::ui::hover::animations_on() {
            self.visual.tuck();
        }
        self.in_sight(true);
        let came = if !seen || self.visual.is_seen() { Ok(()) } else { self.visual.emerge(None, false) };
        if let Err(e) = came {
            log::debug(&format!("coming over the edge failed: {e}"));
        }
    }

    fn sink(&mut self, to: Edge) {
        if let Err(e) = self.visual.sink(None, false) {
            log::debug(&format!("going over the edge failed: {e}"));
        }
        self.edge = to;
        // Out of sight as soon as it has faded: Windows says much later that a
        // spring has ended.
        self.edge_timer(Some(self.visual.takes(spring::motion().popover().as_millis() as i64) + 16));
    }

    /// The pointer is on another screen (`follow_cursor`): the island goes there.
    pub(super) fn go_to_pointer(&mut self) {
        match self.edge {
            Edge::Going => {}
            Edge::Here if self.visual.is_seen() && crate::ui::hover::animations_on() => self.sink(Edge::Going),
            _ => {
                self.refresh_monitor();
                self.on_foreground();
            }
        }
    }

    pub(super) fn on_edge_timer(&mut self) {
        self.edge_timer(None);
        match self.edge {
            Edge::Before => {
                self.edge = Edge::Away;
                self.apply_visibility();
            }
            Edge::Leaving => {
                self.edge = Edge::Away;
                self.in_sight(false);
            }
            Edge::Going if self.size == SizeClass::Expanded => self.edge = Edge::Here,
            Edge::Going => {
                self.edge = Edge::Away;
                self.in_sight(false);
                self.refresh_monitor();
                self.on_foreground();
                // The same there: nobody has shown it yet.
                self.apply_visibility();
                self.refresh_rest();
            }
            Edge::Here | Edge::Away => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_island_goes_over_the_edge_but_is_gone_at_once_for_a_game() {
        let calm = |at, show| step(at, show, true, || false);
        assert_eq!((calm(Edge::Here, false), calm(Edge::Away, true), calm(Edge::Leaving, true)), (Step::Sink, Step::Come, Step::Come));
        assert_eq!(step(Edge::Here, false, true, || true), Step::Vanish);
        assert_eq!(step(Edge::Here, false, false, || false), Step::Vanish, "nothing to be seen, or no movement wanted");
    }

    #[test]
    fn it_neither_comes_nor_goes_twice() {
        for (at, show) in [(Edge::Here, true), (Edge::Going, true), (Edge::Away, false), (Edge::Leaving, false)] {
            assert_eq!(step(at, show, true, || panic!("nobody asks for a game then")), Step::Nothing);
        }
        // Before the dock has come neither.
        assert_eq!((step(Edge::Before, true, true, || false), step(Edge::Before, false, true, || false)), (Step::Nothing, Step::Nothing));
    }
}
