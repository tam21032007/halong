//! Whether the island should be hidden, slim or normal, and hover dwell.
//! Pure logic; the Win32 side lives in `app.rs`.

use crate::config::{Dodge, Idle, IslandCfg, OpenOn};
use crate::layout::{RectI, SizeClass};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Presence {
    /// Not shown at all (fullscreen app, with `hide_in_fullscreen`).
    Hidden,
    /// A fullscreen app is open, but `fullscreen_clock` keeps the clock pill visible.
    FullscreenClock,
    /// A maximised window calls for a thin line unless lyrics are pinned.
    Slim,
    /// The same, but the pill stays while music plays and it says what.
    SlimButMusic,
    Normal,
}

impl Presence {
    /// Whether fullscreen suppression is active: no popups, hover-expand or
    /// volume-key capture (both `Hidden` and clock-only `FullscreenClock`).
    pub fn blocks_island(self) -> bool {
        matches!(self, Presence::Hidden | Presence::FullscreenClock)
    }
}

/// Decides how the island shows given what is on its monitor. `new_song`: one has
/// just begun.
pub fn presence(fullscreen: bool, maximized: bool, new_song: bool, cfg: &IslandCfg) -> Presence {
    if fullscreen {
        if cfg.fullscreen_clock {
            return Presence::FullscreenClock;
        }
        if cfg.hide_in_fullscreen {
            return Presence::Hidden;
        }
    }
    match cfg.dodge {
        Dodge::Off => Presence::Normal,
        // Over a video on the whole screen, what plays is that video.
        Dodge::Music if maximized && !fullscreen => Presence::SlimButMusic,
        Dodge::Briefly if maximized && !fullscreen && new_song => Presence::SlimButMusic,
        _ if fullscreen || maximized => Presence::Slim,
        _ => Presence::Normal,
    }
}

/// Only a track with synced lyrics can keep the island wide over a maximised window.
pub fn should_pin_lyrics(presence: Presence, live: bool, has_lyrics: bool, pinned: bool, music_line: bool) -> bool {
    matches!(presence, Presence::Slim | Presence::SlimButMusic) && live && has_lyrics && pinned && !music_line
}

/// The size the island takes while closed; `live` is whether something
/// (music) is going on, and `music_line` keeps the thin line through it.
#[cfg(test)]
pub fn rest_size(presence: Presence, live: bool, idle: Idle, music_line: bool, music_title: bool) -> SizeClass {
    rest_size_for(presence, live, idle, music_line, music_title, false)
}

pub fn rest_size_for(presence: Presence, live: bool, idle: Idle, music_line: bool, music_title: bool, pin_lyrics: bool) -> SizeClass {
    if presence == Presence::FullscreenClock {
        return SizeClass::Idle;
    }
    match (presence, live, idle) {
        (Presence::Slim | Presence::SlimButMusic, true, _) if pin_lyrics && !music_line => SizeClass::Music,
        (Presence::SlimButMusic, true, _) if music_title && !music_line => SizeClass::Music,
        (Presence::Slim | Presence::SlimButMusic, _, _) | (_, false, Idle::Line | Idle::Hidden) => SizeClass::Slim,
        (_, true, _) if music_line => SizeClass::Slim,
        (_, true, _) if music_title => SizeClass::Music,
        // The greeting has the clock's place until the island has it.
        (_, false, Idle::Clock | Idle::Greeting) => SizeClass::Idle,
        _ => SizeClass::Collapsed,
    }
}

/// With something to say (the next event, a timer, `line`), the closed island is
/// the pill for it while nothing plays. The thin line and the hidden island stay
/// as they were chosen, as does the clock over a fullscreen app; only what has
/// `just` begun is told there too, for a moment.
pub fn with_line(size: SizeClass, presence: Presence, live: bool, line: bool, just: bool) -> SizeClass {
    match size {
        SizeClass::Idle | SizeClass::Collapsed if line && !live && presence == Presence::Normal => SizeClass::Music,
        SizeClass::Slim if line && just && !presence.blocks_island() => SizeClass::Music,
        _ => size,
    }
}

/// Whether the island in `size` is not drawn at all: nothing is going on
/// (`live`) and that should show nothing. Its window stays where the thin
/// line is, so pointing there opens it.
pub fn unseen(size: SizeClass, live: bool, idle: Idle) -> bool {
    size == SizeClass::Slim && !live && idle == Idle::Hidden
}

pub fn opens_on_hover(open_on: OpenOn) -> bool {
    open_on == OpenOn::Hover
}

/// Whether a click on the closed island goes to the window below: on the thin
/// line, which lies over other things, and where there is nothing to see. The
/// pill always takes it, whether pointing opens it or not.
pub fn closed_click_through(size: SizeClass, idle_hidden: bool) -> bool {
    idle_hidden || size == SizeClass::Slim
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToggleDecision {
    Expand,
    Collapse,
    Ignore,
}

pub fn toggle_action(is_open: bool, paused: bool) -> ToggleDecision {
    if paused {
        ToggleDecision::Ignore
    } else if is_open {
        ToggleDecision::Collapse
    } else {
        ToggleDecision::Expand
    }
}

/// Tracks how long the pointer has rested on the closed island.
#[derive(Default)]
pub struct HoverDwell {
    since: Option<u64>,
    fired: bool,
    /// Set after the island closes: the pointer must leave before it can
    /// open again (otherwise a pointer resting on the closed island would
    /// reopen it straight away, over and over).
    blocked: bool,
}

impl HoverDwell {
    /// Feed the pointer state at `now_ms`; returns true once per stay, when
    /// the pointer has been inside for at least `delay_ms`.
    pub fn update(&mut self, inside: bool, now_ms: u64, delay_ms: u32) -> bool {
        if !inside {
            *self = Self::default();
            return false;
        }
        if self.blocked {
            return false;
        }
        let since = *self.since.get_or_insert(now_ms);
        if !self.fired && now_ms - since >= delay_ms as u64 {
            self.fired = true;
            return true;
        }
        false
    }

    pub fn block_until_leave(&mut self) {
        self.blocked = true;
    }

    /// The pointer hasn't left since then.
    pub fn is_blocked(&self) -> bool {
        self.blocked
    }
}

/// The area that counts as "on the island" while it is open: its window
/// plus the strip above it up to the monitor's top edge (where the slim line
/// and the screen edge are), so resting there doesn't close it.
pub fn hover_zone(window: RectI, monitor_top: i32) -> RectI {
    RectI { top: monitor_top.min(window.top), ..window }
}

/// The area that counts as "on" the closed island. At the screen's top edge
/// that is the island: the edge stops the pointer on it. Below a bar
/// (`area_top` lower than `monitor_top`) nothing stops it there, and the slim
/// line is a few px tall, so the strip runs from the bar's edge (`clear` px
/// up) to at least `catch` px below the island's top.
pub fn catch_zone(island: RectI, area_top: i32, monitor_top: i32, clear: i32, catch: i32) -> RectI {
    if area_top <= monitor_top {
        return island;
    }
    RectI { top: area_top - clear, bottom: island.bottom.max(area_top + catch), ..island }
}

/// Over a maximised window the island is a short line, a few px high: whoever goes
/// to it hits the edge of the screen beside it as often. So the line is as wide
/// for the pointer as the pill (`wide`), and no lower: below are other windows'
/// tabs.
pub fn line_zone(line: RectI, wide: i32) -> RectI {
    let more = ((wide - line.width()) / 2).max(0);
    RectI { left: line.left - more, right: line.right + more, ..line }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thin_line_is_as_wide_as_the_pill_for_the_pointer() {
        let line = RectI { left: 885, top: 0, right: 1035, bottom: 5 };
        assert_eq!(line_zone(line, 390), RectI { left: 765, top: 0, right: 1155, bottom: 5 });
        // One made wider than the pill in the file stays as it is.
        assert_eq!(line_zone(line, 100), line);
    }

    #[test]
    fn below_a_bar_the_closed_island_catches_the_pointer_in_a_taller_strip() {
        let line = RectI { left: 900, top: 53, right: 1020, bottom: 57 };
        // At the screen's top edge the edge stops the pointer: the island as it is.
        assert_eq!(catch_zone(line, 0, 0, 5, 35), line);
        // Below a bar: from the bar's edge down to `catch` below it.
        assert_eq!(catch_zone(line, 53, 0, 5, 35), RectI { top: 48, bottom: 88, ..line });
        // An island taller than that keeps its own height.
        let tall = RectI { bottom: 120, ..line };
        assert_eq!(catch_zone(tall, 53, 0, 5, 35), RectI { top: 48, ..tall });
    }

    fn cfg(hide: bool, dodge: Dodge) -> IslandCfg {
        IslandCfg { hide_in_fullscreen: hide, dodge, ..IslandCfg::default() }
    }

    #[test]
    fn fullscreen_hides_when_enabled() {
        assert_eq!(presence(true, false, false, &cfg(true, Dodge::Slim)), Presence::Hidden);
    }

    #[test]
    fn fullscreen_clock_keeps_the_clock_pill_even_when_hidden_in_fullscreen() {
        let c = IslandCfg { hide_in_fullscreen: true, fullscreen_clock: true, dodge: Dodge::Slim, ..IslandCfg::default() };
        assert_eq!(presence(true, false, false, &c), Presence::FullscreenClock);
        assert_eq!(rest_size(Presence::FullscreenClock, true, Idle::Hidden, true, true), SizeClass::Idle);
        assert!(Presence::FullscreenClock.blocks_island());
        assert!(Presence::Hidden.blocks_island());
        assert!(!Presence::Slim.blocks_island());
        assert!(!Presence::Normal.blocks_island());
    }

    #[test]
    fn fullscreen_without_hide_falls_back_to_dodge() {
        assert_eq!(presence(true, false, false, &cfg(false, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(true, false, false, &cfg(false, Dodge::Off)), Presence::Normal);
    }

    #[test]
    fn with_nothing_going_on_the_empty_pill_goes() {
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock, false, false), SizeClass::Idle);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Line, false, false), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Pill, false, false), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, false, false), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Slim, true, Idle::Clock, false, false), SizeClass::Slim);
    }

    #[test]
    fn the_next_event_widens_the_closed_island_unless_something_else_was_chosen() {
        let size = |presence, live, idle, line| with_line(rest_size(presence, live, idle, false, false), presence, live, line, false);
        assert_eq!(size(Presence::Normal, false, Idle::Clock, true), SizeClass::Music);
        assert_eq!(size(Presence::Normal, false, Idle::Pill, true), SizeClass::Music);
        assert_eq!(size(Presence::Normal, false, Idle::Clock, false), SizeClass::Idle, "nothing to say");
        assert_eq!(size(Presence::Normal, true, Idle::Clock, true), SizeClass::Collapsed, "the music comes first");
        for idle in [Idle::Line, Idle::Hidden] {
            assert_eq!(size(Presence::Normal, false, idle, true), SizeClass::Slim);
        }
        assert_eq!(size(Presence::Slim, false, Idle::Clock, true), SizeClass::Slim);
        assert_eq!(size(Presence::FullscreenClock, false, Idle::Clock, true), SizeClass::Idle);
    }

    #[test]
    fn what_has_just_begun_is_told_where_there_is_only_a_line() {
        let told = |presence, line, just| with_line(SizeClass::Slim, presence, false, line, just);
        assert_eq!(told(Presence::Normal, true, true), SizeClass::Music);
        assert_eq!(told(Presence::Slim, true, true), SizeClass::Music, "over a maximised window too");
        assert_eq!(told(Presence::Normal, true, false), SizeClass::Slim, "and then it is the line again");
        assert_eq!(told(Presence::Normal, false, true), SizeClass::Slim, "stopped meanwhile");
        assert_eq!(told(Presence::Hidden, true, true), SizeClass::Slim);
    }

    #[test]
    fn hidden_leaves_nothing_on_the_screen_while_nothing_plays() {
        let seen = |presence, live, music_line| !unseen(rest_size(presence, live, Idle::Hidden, music_line, false), live, Idle::Hidden);
        assert!(!seen(Presence::Normal, false, false));
        assert!(!seen(Presence::Slim, false, false), "over a maximised window too");
        // With music on it shows as its other settings say: the pill, or the line.
        assert!(seen(Presence::Normal, true, false));
        assert!(seen(Presence::Slim, true, false), "the thin line over a maximised window");
        assert!(seen(Presence::Normal, true, true), "the thin line while music plays");
        // Open and popups are always drawn, and the plain thin line too.
        assert!(!unseen(SizeClass::Expanded, false, Idle::Hidden) && !unseen(SizeClass::Popup, false, Idle::Hidden));
        assert!(!unseen(SizeClass::Slim, false, Idle::Line));
    }

    #[test]
    fn music_can_keep_the_thin_line() {
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, true, false), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Clock, true, false), SizeClass::Slim);
        // Without music the idle choice still decides.
        assert_eq!(rest_size(Presence::Normal, false, Idle::Clock, true, false), SizeClass::Idle);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Line, false, false), SizeClass::Collapsed);
    }

    #[test]
    fn music_can_show_its_title_on_a_wider_closed_island() {
        assert_eq!(rest_size(Presence::Normal, true, Idle::Clock, false, true), SizeClass::Music);
        assert_eq!(rest_size(Presence::Normal, true, Idle::Pill, false, true), SizeClass::Music);
        // The thin line, asked for, still wins; and without music nothing changes.
        assert_eq!(rest_size(Presence::Normal, true, Idle::Clock, true, true), SizeClass::Slim);
        assert_eq!(rest_size(Presence::Normal, false, Idle::Pill, false, true), SizeClass::Collapsed);
        assert_eq!(rest_size(Presence::Slim, true, Idle::Clock, false, true), SizeClass::Slim);
    }

    #[test]
    fn told_to_the_music_stays_over_a_maximised_window() {
        let c = cfg(true, Dodge::Music);
        let over = presence(false, true, false, &c);
        let size = |live, line| rest_size(over, live, c.idle, line, c.music_title);
        assert_eq!(size(true, false), SizeClass::Music, "cover, title and artist");
        assert_eq!(size(false, false), SizeClass::Slim, "nothing plays: it covers no tabs");
        assert_eq!(size(true, true), SizeClass::Slim, "the thin line was asked for");
        // Without its title there is nothing to say.
        assert_eq!(rest_size(over, true, c.idle, false, false), SizeClass::Slim);
        assert_eq!(with_line(size(false, false), over, false, true, false), SizeClass::Slim);
        // A video on the whole screen, for those who don't hide the island there.
        let seen = IslandCfg { hide_in_fullscreen: false, ..c };
        assert_eq!(presence(true, true, false, &seen), Presence::Slim);
        assert!(!over.blocks_island());
    }

    #[test]
    fn only_pinned_lyrics_stay_wide_over_a_maximised_window() {
        let slim = presence(false, true, false, &cfg(true, Dodge::Slim));
        let size = |live, has_lyrics, pinned, music_line| {
            let pin = should_pin_lyrics(slim, live, has_lyrics, pinned, music_line);
            rest_size_for(slim, live, Idle::Clock, music_line, true, pin)
        };
        assert_eq!(size(true, true, false, false), SizeClass::Slim);
        assert_eq!(size(true, true, true, false), SizeClass::Music);
        assert_eq!(size(true, false, true, false), SizeClass::Slim);
        assert_eq!(size(false, true, true, false), SizeClass::Slim);
        assert_eq!(size(true, true, true, true), SizeClass::Slim);

        // Even a pin passed in directly must respect pause and the thin line.
        assert!(!should_pin_lyrics(slim, false, true, true, false));
        assert!(!should_pin_lyrics(slim, true, true, true, true));
        assert_eq!(rest_size_for(slim, false, Idle::Clock, false, true, true), SizeClass::Slim);
        assert_eq!(rest_size_for(slim, true, Idle::Clock, true, true, true), SizeClass::Slim);
        assert_eq!(rest_size_for(slim, true, Idle::Clock, false, false, true), SizeClass::Music);
    }

    #[test]
    fn pinning_lyrics_never_overrides_fullscreen_or_changes_the_normal_island() {
        for p in [Presence::Hidden, Presence::FullscreenClock, Presence::Normal] {
            assert!(!should_pin_lyrics(p, true, true, true, false));
            assert_eq!(rest_size_for(p, true, Idle::Clock, false, false, true), rest_size(p, true, Idle::Clock, false, false));
        }
        assert!(Presence::Hidden.blocks_island());
        assert_eq!(rest_size_for(Presence::FullscreenClock, true, Idle::Clock, false, true, true), SizeClass::Idle);
    }

    #[test]
    fn over_a_maximised_window_a_new_song_shows_for_a_moment() {
        let c = IslandCfg::default();
        assert_eq!((presence(false, true, true, &c), presence(false, true, false, &c)), (Presence::SlimButMusic, Presence::Slim));
        assert_eq!(presence(false, false, true, &c), Presence::Normal);
        assert_eq!(presence(false, true, true, &cfg(true, Dodge::Slim)), Presence::Slim, "the line was asked for");
        assert_ne!(presence(true, true, true, &c), Presence::SlimButMusic, "never over a video on the whole screen");
    }

    #[test]
    fn maximized_goes_slim_unless_dodge_off() {
        assert_eq!(presence(false, true, false, &cfg(true, Dodge::Slim)), Presence::Slim);
        assert_eq!(presence(false, true, false, &cfg(true, Dodge::Off)), Presence::Normal);
        assert_eq!(presence(false, false, false, &cfg(true, Dodge::Slim)), Presence::Normal);
    }

    #[test]
    fn pointing_at_the_island_only_opens_it_in_hover_mode() {
        assert!(opens_on_hover(OpenOn::Hover));
        assert!(!opens_on_hover(OpenOn::Click));
    }

    #[test]
    fn the_pill_takes_clicks_and_the_line_lets_them_through() {
        for size in [SizeClass::Idle, SizeClass::Music, SizeClass::Collapsed] {
            assert!(!closed_click_through(size, false), "{size:?}");
            assert!(closed_click_through(size, true), "hidden or paused");
        }
        assert!(closed_click_through(SizeClass::Slim, false));
    }

    #[test]
    fn the_key_opens_or_closes_the_island_unless_paused() {
        assert_eq!(toggle_action(false, false), ToggleDecision::Expand);
        assert_eq!(toggle_action(true, false), ToggleDecision::Collapse);
        assert_eq!(toggle_action(false, true), ToggleDecision::Ignore);
        assert_eq!(toggle_action(true, true), ToggleDecision::Ignore);
    }

    #[test]
    fn dwell_fires_once_after_delay_and_resets_on_leave() {
        let mut d = HoverDwell::default();
        assert!(!d.update(true, 1000, 250));
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1250, 250));
        assert!(!d.update(true, 1400, 250), "fires once per stay");
        assert!(!d.update(false, 1500, 250));
        assert!(!d.update(true, 1600, 250));
        assert!(d.update(true, 1850, 250));
    }

    #[test]
    fn blocked_dwell_needs_a_leave_before_firing_again() {
        let mut d = HoverDwell::default();
        d.block_until_leave();
        assert!(!d.update(true, 0, 0));
        assert!(!d.update(true, 1000, 250), "still blocked while the pointer never left");
        assert!(d.is_blocked());
        assert!(!d.update(false, 1100, 250));
        assert!(!d.is_blocked());
        assert!(!d.update(true, 1200, 250));
        assert!(d.update(true, 1450, 250));
    }

    #[test]
    fn hover_zone_reaches_the_monitor_top() {
        let w = RectI { left: 600, top: 10, right: 1300, bottom: 335 };
        let z = hover_zone(w, 0);
        assert_eq!(z, RectI { left: 600, top: 0, right: 1300, bottom: 335 });
        assert!(z.contains(900, 3), "pointer on the slim line counts as inside the open island");
    }

    #[test]
    fn zero_delay_fires_immediately() {
        let mut d = HoverDwell::default();
        assert!(d.update(true, 5, 0));
    }
}
