//! The music on the closed island beyond what is drawn there (`closed::draw`):
//! the bars and whom they listen to, a title passing by, and how one song
//! gives way to the next. Also how the closed island itself answers the
//! pointer: it comes a little towards it, and gives way under the button.

use super::closed::{Passing, live_bars};
use super::*;
use crate::config::Rgba;
use crate::music::levels;
use crate::render::play::Bars;
use crate::render::spring::{self, Move};

/// How far the closed island comes towards the pointer (DIP).
const LIFT_DIP: f32 = 3.0;
/// A new song has been shown for long enough over a maximised window.
pub(super) const TIMER_SONG: usize = 14;
const SHOWN_MS: u32 = 5000;
/// With the pointer on it, it is looked at again after this.
const STILL_LOOKED_AT_MS: u32 = 800;

#[derive(Default)]
pub(super) struct State {
    /// The title passing by, as it was drawn: only another one is drawn anew.
    passing: Option<(Passing, f32)>,
    /// The song has just begun: over a maximised window it is told for a moment
    /// (`Dodge::Briefly`). So is a timer, where there is only the thin line.
    pub is_new: bool,
    /// The timer that was told last.
    timer: u64,
}

/// What tells one song from the next.
pub(super) type Song = Option<(String, String)>;

/// Whether the new song comes in with a fade: when another one was there
/// already, and it can be seen.
fn turns_over(before: &Song, after: &Song, size: SizeClass) -> bool {
    matches!(size, SizeClass::Music | SizeClass::Collapsed) && before.is_some() && after.is_some() && before != after
}

/// Whether a song has begun: another one, or music after silence.
fn begins(before: &Song, after: &Song) -> bool {
    after.is_some() && before != after
}

/// Whether a timer has begun that nobody was told of. `run` counts starts, also
/// that after a pause.
fn began(told: u64, now: crate::widgets::timer::Timer) -> bool {
    now.running() && now.run != told
}

/// What the bars listen to: the player, while they can be seen, unless that
/// is switched off or the battery is to be saved.
fn heard<'a>(player: Option<&'a str>, wanted: bool, moves: bool, saving: bool) -> Option<&'a str> {
    player.filter(|_| wanted && moves && !saving)
}

impl App {
    pub(super) fn song(&self) -> Song {
        self.live().map(|l| (l.title, l.artist))
    }

    /// After an event: if another song plays now, the closed island tells it even
    /// where it usually is a thin line, and gets out of the way again.
    pub(super) fn show_new_song(&mut self, before: &Song) {
        let plays = self.live().is_some_and(|l| l.playing);
        if self.cfg.current.island.dodge != crate::config::Dodge::Briefly || !plays || !begins(before, &self.song()) {
            return;
        }
        self.tell_for_a_moment();
        // Only from line to pill: the rest is as it was a moment ago.
        if self.presence == Presence::Slim {
            self.presence = self.compute_presence();
        }
    }

    fn tell_for_a_moment(&mut self) {
        self.closed.song.is_new = true;
        unsafe {
            SetTimer(Some(self.hwnd()), TIMER_SONG, SHOWN_MS, None);
        }
    }

    /// Whoever has started a timer sees that it runs, also where the closed island
    /// is only a line otherwise.
    pub(super) fn show_new_timer(&mut self) {
        let now = crate::widgets::timer::current();
        if began(self.closed.song.timer, now) && self.rest_size() == SizeClass::Slim {
            self.tell_for_a_moment();
        }
        self.closed.song.timer = now.run;
    }

    pub(super) fn song_was_shown(&mut self) {
        let mut pt = POINT::default();
        let looked_at = self.size != SizeClass::Expanded && unsafe { GetCursorPos(&mut pt) }.is_ok() && self.hot_zone().contains(pt.x, pt.y);
        unsafe {
            if looked_at {
                SetTimer(Some(self.hwnd()), TIMER_SONG, STILL_LOOKED_AT_MS, None);
                return;
            }
            let _ = KillTimer(Some(self.hwnd()), TIMER_SONG);
        }
        self.closed.song.is_new = false;
        self.on_foreground();
        self.refresh_rest();
    }

    /// The bars beside the music on the closed island, and what they follow.
    pub(super) fn update_bars(&mut self) {
        let show = matches!(self.size, SizeClass::Collapsed | SizeClass::Music) && allows_island_action(self.paused, self.presence);
        let Some(l) = self.song_shown().filter(|_| show) else { return self.hide_bars() };
        let cfg = &self.cfg.current;
        let (w, h) = self.dip;
        let sh = crate::layout::shoulder_dip(&cfg.island, self.size);
        let s = self.monitor.scale;
        let r = live_bars(RectF { x: sh, y: 0.0, w: w - 2.0 * sh, h });
        let r = if crate::i18n::rtl() { mirror_x(r, w) } else { r };
        let px = |v: f32| (v * s).round();
        let place = RectF { x: px(r.x), y: px(r.y), w: px(r.w), h: px(r.h) };
        let saving = crate::controls::system::energy_saver() == Some(true);
        let player = heard(l.playing.then_some(l.app.as_str()), cfg.music.live_bars, crate::ui::hover::animations_on(), saving);
        levels::follow(player, &self.tx);
        let colour = bar_colour(&l, cfg.active_theme(), cfg.music.cover_colour);
        let way = match player {
            _ if !l.playing => Bars::Rest,
            Some(_) => Bars::Heard,
            None => Bars::Alone,
        };
        if let Err(e) = self.visual.set_bars(Some((place, colour)), way) {
            log::debug(&format!("bars failed: {e}"));
        }
    }

    pub(super) fn hide_bars(&mut self) {
        levels::follow(None, &self.tx);
        let _ = self.visual.set_bars(None, Bars::Alone);
    }

    /// The music is louder or quieter now.
    pub(super) fn on_levels(&mut self) {
        if let Some(v) = levels::heard()
            && let Err(e) = self.visual.set_bar_levels(&v)
        {
            log::debug(&format!("bars failed: {e}"));
        }
    }

    /// A title too long for its place passes by, on a picture of its own.
    pub(super) fn pass_by(&mut self, line: Option<Passing>) {
        let s = self.monitor.scale;
        let want = line.map(|l| (l, s));
        if want == self.closed.song.passing {
            return;
        }
        let shown = match &want {
            Some((l, _)) => self.draw_passing(l),
            None => self.visual.set_marquee(None, s),
        };
        if let Err(e) = shown {
            log::debug(&format!("title failed: {e}"));
        }
        self.closed.song.passing = want;
    }

    /// The page it was on has gone.
    pub(super) fn forget_passing(&mut self) {
        self.closed.song.passing = None;
    }

    fn draw_passing(&mut self, l: &Passing) -> Result<()> {
        let s = self.monitor.scale;
        let lap = l.lap();
        let picture = self.dev.create_surface((lap.picture() * s).ceil(), (l.rect.h * s).ceil())?;
        draw_on(&picture, &self.dev.dwrite, &self.text, self.cfg.current.active_theme(), s, |p| l.draw(p, &lap))?;
        let r = RectF { x: l.rect.x * s, y: l.rect.y * s, w: l.rect.w * s, h: (l.rect.h * s).ceil() };
        self.visual.set_marquee(Some((&picture, lap, r)), s)
    }

    /// Another song plays: the old one goes out as the new one comes in. False:
    /// it is simply drawn.
    pub(super) fn turn_song(&mut self, before: &Song) -> bool {
        let turns = turns_over(before, &self.song(), self.size);
        if turns {
            self.turn_to(self.size, true, false);
        }
        turns
    }

    /// The closed island comes a little towards the pointer, or lies down again.
    pub(super) fn lift(&mut self, near: bool) {
        let floats = self.cfg.current.island.shape == crate::config::Shape::Floating && self.size != SizeClass::Slim;
        let up = near && floats && self.size != SizeClass::Expanded && !self.idle_hidden() && !spring::still();
        let by = if up { (LIFT_DIP * self.monitor.scale).round() } else { 0.0 };
        // Opening, it goes at once where the open island belongs.
        let way = if self.size == SizeClass::Expanded { Move::Feedback } else { Move::Follow };
        match self.visual.lift(by, way) {
            Ok(true) if self.size != SizeClass::Expanded => self.sync_closed_input(),
            Ok(_) => {}
            Err(e) => log::debug(&format!("lift failed: {e}")),
        }
    }

    /// What is under the button gives way, and comes back once that is let go.
    /// What the click does is decided elsewhere.
    pub(super) fn feel(&mut self, msg: u32, lparam: LPARAM) {
        match msg {
            WM_LBUTTONDOWN if self.size == SizeClass::Expanded => self.press_light(lparam),
            // The screenshot is large, and has buttons and a picture to take hold of.
            WM_LBUTTONDOWN if self.size != SizeClass::Shot && !spring::still() => self.give_way(true),
            WM_LBUTTONUP | WM_CAPTURECHANGED => {
                self.give_way(false);
                if let Err(e) = self.visual.release() {
                    log::debug(&format!("release failed: {e}"));
                }
            }
            _ => {}
        }
    }

    pub(super) fn give_way(&mut self, down: bool) {
        if let Err(e) = self.visual.give_way(down) {
            log::debug(&format!("press failed: {e}"));
        }
    }

    fn press_light(&mut self, lparam: LPARAM) {
        let r = island_region(self.target_rect, self.window_rect);
        let px = |v: isize, from: i32| ((v & 0xFFFF) as i16 as i32 - from) as f32;
        let at = (px(lparam.0, r.left), px(lparam.0 >> 16, r.top));
        let light = crate::render::play::light_on(self.cfg.current.active_theme());
        if let Err(e) = self.visual.press(at, self.monitor.scale, light) {
            log::debug(&format!("press failed: {e}"));
        }
    }

    /// How everything of ours moves, as the settings have it.
    pub(super) fn set_movement(&mut self) {
        let cfg = &self.cfg.current;
        spring::set_movement(cfg.general.movement);
        self.visual.set_pace(cfg.taskbar.speed.pace());
    }
}

/// The bars take the picture's colour, or the accent where there is none or
/// where that isn't wanted (`[music] cover_colour`); it reads on light glass too.
pub(super) fn bar_colour(l: &crate::panels::Live, theme: &crate::config::Theme, cover: bool) -> Rgba {
    let own = if cover && l.art.is_some() { l.color } else { theme.accent };
    config::accent::readable_on(own, theme.tint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str) -> Song {
        Some((title.into(), "Somebody".into()))
    }

    #[test]
    fn a_song_is_new_after_another_and_after_silence_but_not_when_it_ends() {
        let (a, b) = (song("One"), song("Two"));
        assert!(begins(&a, &b) && begins(&None, &a));
        assert!(!begins(&a, &a) && !begins(&a, &None) && !begins(&None, &None));
    }

    #[test]
    fn a_timer_is_told_once_and_again_when_it_goes_on() {
        use crate::widgets::timer::Timer;
        let t = Timer::default().start(60_000, false, 0);
        assert!(began(0, t) && !began(t.run, t));
        let paused = t.pause_or_go_on(1000);
        assert!(!began(t.run, paused) && began(t.run, paused.pause_or_go_on(2000)) && !began(0, t.stop()));
    }

    #[test]
    fn one_song_gives_way_to_the_next_only_where_both_can_be_seen() {
        let (a, b) = (song("One"), song("Two"));
        assert!(turns_over(&a, &b, SizeClass::Music) && turns_over(&a, &b, SizeClass::Collapsed));
        assert!(!turns_over(&a, &a, SizeClass::Music), "its picture came later");
        assert!(!turns_over(&None, &b, SizeClass::Music), "the island grows for it");
        assert!(!turns_over(&a, &b, SizeClass::Expanded) && !turns_over(&a, &b, SizeClass::Slim));
    }

    #[test]
    fn nobody_listens_unless_it_is_wanted_and_can_be_seen() {
        assert_eq!(heard(Some("player"), true, true, false), Some("player"));
        assert_eq!(heard(None, true, true, false), None, "nothing plays, or the bars don't show");
        assert_eq!(heard(Some("player"), false, true, false), None, "switched off");
        assert_eq!(heard(Some("player"), true, false, false), None, "Windows shows no animations");
        assert_eq!(heard(Some("player"), true, true, true), None, "the battery is to be saved");
    }
}
