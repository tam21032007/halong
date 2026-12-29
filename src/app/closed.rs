//! The closed island: what it says while nothing is asked of it, how wide it is
//! for that, and how it is drawn. What it says is put together in `closed_now`,
//! from the tabs, the timer and the settings; `wide` measures it and `draw` puts
//! it on the island, both by going through the same row of things (`Row`).
//!
//! What is to be said, the first there is: the music that plays, a login code or
//! the next event, the timer, agents that wait, a paused song, a greeting. (The
//! volume and the like come before all of it, as popups.) The timer only needs
//! little room, so it stands beside the music or the next event. The signs behind
//! it: a time of focus, camera, microphone, unread messages, agents.

use super::*;
use crate::ai::agents;
use crate::config::{Idle, Rgba, Theme};
use crate::controls::in_use::InUse;
use crate::layout::{CLOSED_LEAST, LOW_H};
use crate::panels::{ClosedLine, Glance, Live, StripIndicator};
use crate::widgets::panel::{GLYPH_FOCUS, WidgetAction};
use crate::widgets::timer;
use smooth_core::agents::{Agent, Phase};

/// What it remembers.
#[derive(Default)]
pub(super) struct State {
    pub(super) song: super::song::State,
    /// The agents that wait for somebody.
    waiting: Vec<Agent>,
}

/// The idle island's text (DIP), and the gap between time and day.
const IDLE_TEXT: f32 = 12.5;
const IDLE_GAP: f32 = 8.0;
/// Room kept at each end of the closed clock at least, and as it should be.
const IDLE_PAD: f32 = 8.0;
const IDLE_END: f32 = 18.0;
/// The clock gets this much smaller at most before the day is left out.
const IDLE_MIN_SCALE: f32 = 0.82;
/// Smooth's pill is this high (DIP). What is on ours is as large next to it as
/// it is there, whatever height was chosen.
const PILL_H: f32 = 46.0;
/// From this height on the artist stands under the title, below it beside.
const TWO_ROWS_FROM: f32 = 38.0;
/// How much of the width the artist beside a long title may take, and the room
/// between them.
const ARTIST_SHARE: f32 = 0.34;
const ARTIST_GAP: f32 = 7.0;
/// Between the text and the cover or the bars beside a lyric, which needs the
/// room most.
const LIVE_LYRIC_GAP: f32 = 6.0;
/// The room a song's title and artist get: no less, and no more.
const SONG_TEXT: std::ops::RangeInclusive<f32> = 60.0..=210.0;
const EVENT_TEXT: f32 = 210.0;
const AGENT_TEXT: std::ops::RangeInclusive<f32> = 60.0..=230.0;

/// A timer that runs, or was paused.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Count {
    /// Both in ms.
    left: u64,
    total: u64,
    focus: bool,
    paused: bool,
}

impl Count {
    fn now() -> Option<Count> {
        let t = timer::current();
        let left = t.left(timer::now_ms())?;
        Some(Count { left, total: t.total_ms, focus: t.focus, paused: !t.running() })
    }

    fn text(self) -> String {
        timer::left_text(self.left)
    }

    /// As wide as it ever gets.
    fn like(self) -> String {
        timer::left_text(self.total.max(self.left))
    }
}

/// Agents in T3 Code that can't go on alone.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Waits {
    title: String,
    what: &'static str,
    several: usize,
}

impl Waits {
    fn of(all: &[Agent]) -> Option<Waits> {
        let first = all.first()?;
        let what = if first.phase == Phase::Question { k!("Waiting for your answer") } else { k!("Waiting for your permission") };
        Some(Waits { title: first.title.clone(), what, several: all.len() })
    }
}

/// Everything the closed island may show just now.
pub(super) struct Closed {
    /// The song that plays, or was paused a moment ago.
    pub live: Option<Live>,
    /// The time beside the music too (#57), or the timer in its place.
    pub clock_on: bool,
    pub date: ClockDate,
    pub timer: Option<Count>,
    /// One line about what comes next (`Panel::closed_line`), while nothing plays.
    pub line: Option<ClosedLine>,
    pub agents: Option<Waits>,
    /// In the place of the clock.
    pub greeting: Option<String>,
    /// The weather in short (`Panel::glance`), beside the clock.
    pub glance: Option<Glance>,
    /// Small signs, the most important first.
    pub signs: Vec<StripIndicator>,
    /// The size of its clock.
    pub scale: f32,
    /// The thin line's colour, while music lends it one.
    pub glow: Option<Rgba>,
    /// A long title passes by.
    pub moves: bool,
}

/// What it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum About {
    Song,
    Line,
    Timer,
    Agents,
    Nothing,
}

/// The first there is. Who has paused a song may be waiting for something else.
fn about(playing: bool, paused: bool, line: bool, timer: bool, agents: bool) -> About {
    match () {
        _ if playing => About::Song,
        _ if line => About::Line,
        _ if timer => About::Timer,
        _ if agents => About::Agents,
        _ if paused => About::Song,
        _ => About::Nothing,
    }
}

impl App {
    /// The music, also when it was paused a moment ago.
    pub(super) fn live(&self) -> Option<Live> {
        self.panels.iter().find_map(|p| p.live())
    }

    /// The song, while the closed island is about it.
    pub(super) fn song_shown(&self) -> Option<Live> {
        self.live().filter(|_| self.about() == About::Song)
    }

    fn about(&self) -> About {
        let (playing, paused) = self.live().map_or((false, false), |l| (l.playing, !l.playing));
        about(playing, paused, self.line_now().is_some(), Count::now().is_some(), !self.closed.waiting.is_empty())
    }

    /// What there is to show at `size`, from the tabs and the settings.
    pub(super) fn closed_now(&self, size: SizeClass) -> Closed {
        let cfg = &self.cfg.current;
        let about = self.about();
        let live = self.song_shown();
        let timer = Count::now();
        Closed {
            glow: slim_glow(live.as_ref().filter(|l| l.playing).map(|l| l.color), cfg.music.tint),
            live,
            clock_on: clock_beside_music(size, cfg.music.clock, timer.is_some()),
            date: cfg.island.clock_date,
            timer,
            line: self.line_now().filter(|_| about == About::Line),
            agents: Waits::of(&self.closed.waiting).filter(|_| about == About::Agents),
            greeting: greets(cfg, self.presence).then(crate::home::hello::greeting),
            glance: self.panels.iter().find_map(|p| p.glance()),
            signs: self.signs_now(),
            scale: cfg.island.clock_scale(),
            moves: cfg.music.title_moves,
        }
    }

    /// The one line the closed island says while nothing plays.
    fn line_now(&self) -> Option<ClosedLine> {
        let events = self.cfg.current.calendar.next_on_island;
        let all = self.panels.iter().filter(|p| events || p.id() != PanelId::Calendar);
        first_line(all.filter_map(|p| Some((p.id(), p.closed_line()?))))
    }

    fn signs_now(&self) -> Vec<StripIndicator> {
        let in_use = if self.cfg.current.island.in_use { in_use_signs(&self.alerts.in_use, self.cfg.current.active_theme()) } else { Vec::new() };
        // Beside its countdown: why nobody is heard.
        let accent = self.cfg.current.active_theme().accent;
        let focus = (timer::in_focus() && self.about() == About::Song).then_some(StripIndicator { glyph: GLYPH_FOCUS, color: accent, badge: None });
        signs_in_order(focus.into_iter().chain(in_use).collect(), self.panels.iter().filter_map(|p| Some((p.id(), p.strip_indicator()?))).collect())
    }

    /// The size the island takes while closed.
    pub(super) fn rest_size(&self) -> SizeClass {
        let island = &self.cfg.current.island;
        let music = &self.cfg.current.music;
        let (about, live) = (self.about(), self.live());
        // A paused song stays where there is room, and isn't told over a
        // maximised window.
        let on = about == About::Song && live.as_ref().is_some_and(|l| l.playing || self.presence == Presence::Normal);
        let closed_lyrics = music.lyrics && music.closed_lyrics;
        let pin_lyrics = should_pin_lyrics(
            self.presence,
            on,
            live.as_ref().is_some_and(|l| l.has_lyrics),
            closed_lyrics && music.pin_closed_lyrics,
            island.music_line,
        );
        let size = rest_size_for(self.presence, on, island.idle, island.music_line, island.music_title || closed_lyrics, pin_lyrics);
        with_line(size, self.presence, on, matches!(about, About::Line | About::Timer | About::Agents), self.closed.song.is_new)
    }

    /// Whether the closed island changes with the time: it shows the clock or
    /// the timer, or an event may come near.
    pub(super) fn shows_clock(&self) -> bool {
        let live = self.live();
        let cfg = &self.cfg.current;
        let events = cfg.calendar.next_on_island && self.panels.iter().any(|p| p.id() == PanelId::Calendar);
        // A paused song goes some day.
        let paused = live.as_ref().is_some_and(|l| !l.playing) && self.size == SizeClass::Collapsed;
        paused || moves_with_time(self.size, live.is_some_and(|l| l.playing), cfg.music.clock, Count::now().is_some_and(|c| !c.paused), events)
    }

    /// Which tab has the login code the closed island says: it opens there, to
    /// copy it.
    pub(super) fn tab_of_code(&self) -> Option<usize> {
        let says = self.size == SizeClass::Music && self.about() == About::Line;
        self.panels.iter().position(|p| says && p.id() == PanelId::Notifications && p.closed_line().is_some())
    }

    /// How long the closed island stays as it was drawn (ms): to the timer's
    /// next second or the next minute, or until its line is over.
    pub(super) fn idle_wait(&self) -> u32 {
        let clock = match Count::now().filter(|c| !c.paused) {
            // A little into it: a timer of Windows' may be early.
            Some(c) => (c.left % 1000) as u32 + 16,
            None => clock::delay_now(),
        };
        self.panels.iter().filter_map(|p| p.closed_line_ms()).fold(clock, u32::min).max(1)
    }

    /// The next minute, or the timer's next second (redrawing sets the wait
    /// for the one after it). An event comes and goes with it.
    pub(super) fn on_idle_timer(&mut self) {
        self.redraw();
        self.refresh_rest();
    }

    /// T3 Code's agents are others now.
    pub(super) fn on_agents(&mut self, all: &[Agent]) {
        self.closed.waiting = all.iter().filter(|a| a.phase.waits()).cloned().collect();
    }

    /// How wide and high the closed island is at `size`, which is one of a pill.
    pub(super) fn closed_size(&self, size: SizeClass) -> (f32, f32) {
        let island = &self.cfg.current.island;
        let most = island_size_dip(island, size);
        let low = size != SizeClass::Idle && matches!(self.presence, Presence::Slim | Presence::SlimButMusic);
        let h = if low { most.1.min(LOW_H) } else { most.1 };
        let shoulders = 2.0 * crate::layout::shoulder_dip(island, size);
        let more = (island.collapsed_w - crate::config::CLOSED_W).max(0.0);
        let on = |s: &str, size: f32, weight: u16| self.text.width(&self.dev.dwrite, s, size, weight);
        let w = wide(&on, h, size, &self.closed_now(size), more).unwrap_or(most.0 - shoulders);
        // Whatever it says: never as wide as the open one.
        ((w.max(CLOSED_LEAST) + shoulders).min(island.expanded_w.max(crate::layout::OPEN_WIDTH_MIN)), h)
    }

    /// The button was let go on something of the closed island's own: the
    /// timer's pause, or an agent, whose thread it opens. True: it was that.
    pub(super) fn click_closed(&mut self, x: f32, y: f32) -> bool {
        if let Some(Action::Widget(WidgetAction::PauseOrGoOn)) = hit_test(&self.hits, x, y).map(|h| &h.action) {
            timer::pause_or_go_on(&self.tx);
            self.update_volume_keys();
            self.redraw();
            return true;
        }
        if self.size == SizeClass::Music && self.about() == About::Agents
            && let [one] = self.closed.waiting.as_slice()
        {
            let link = agents::link(&one.id);
            if !link.is_empty() {
                crate::controls::system::open(&link);
                return true;
            }
        }
        false
    }

    /// Whether the pointer at this place of the closed island is there for a
    /// button on it, not to open it.
    pub(super) fn on_closed_button(&self, x: i32, y: i32) -> bool {
        let s = self.monitor.scale;
        let (x, y) = ((x - self.target_rect.left) as f32 / s, (y - self.target_rect.top) as f32 / s);
        let x = if crate::i18n::rtl() { self.dip.0 - x } else { x };
        self.size == SizeClass::Music && hit_test(&self.hits, x, y).is_some()
    }
}

/// Whether the closed island greets where it would say the time: the dock says
/// that already. Over a fullscreen app only the clock was asked for.
fn greets(cfg: &Config, presence: Presence) -> bool {
    cfg.island.idle == Idle::Greeting && cfg.taskbar.enabled && cfg.taskbar.clock && presence != Presence::FullscreenClock
}

/// How wide a text is in a size and weight.
type Wide<'a> = &'a dyn Fn(&str, f32, u16) -> f32;

/// Things side by side: the closed island is gone through once to see how wide
/// they are together, and once to draw them.
enum Row<'a, 'p> {
    Measure { on: Wide<'a>, x: f32 },
    Draw { p: &'a mut Painter<'p>, x: f32, at: RectF },
}

impl<'p> Row<'_, 'p> {
    /// How far it has got.
    fn x(&self) -> f32 {
        match self {
            Row::Measure { x, .. } | Row::Draw { x, .. } => *x,
        }
    }

    fn gap(&mut self, w: f32) {
        self.add(w, |_, _| {});
    }

    /// Something `w` wide, drawn by `f` when it comes to that.
    fn add(&mut self, w: f32, f: impl FnOnce(&mut Painter<'p>, RectF)) {
        match self {
            Row::Measure { x, .. } => *x += w,
            Row::Draw { p, x, at } => {
                f(p, RectF { x: *x, w, ..*at });
                *x += w;
            }
        }
    }

    /// No line that has this much room is cut.
    fn wide(&self, s: &str, size: f32, weight: u16) -> f32 {
        match self {
            Row::Measure { on, .. } => on(s, size, weight),
            Row::Draw { p, .. } => p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() }),
        }
        .ceil()
            + 1.0
    }

    fn icon(&mut self, glyph: char, w: f32, size: f32, color: Rgba) {
        self.add(w, |p, r| p.icon(glyph, r, size, color));
    }

    /// A text in the room it needs, no more than `most`.
    fn text(&mut self, s: &str, size: f32, weight: u16, color: Rgba, most: f32) {
        let w = self.wide(s, size, weight).min(most);
        self.add(w, |p, r| p.text(s, r, &TextStyle { size, weight, color, ..TextStyle::default() }));
    }

    fn signs(&mut self, signs: &[StripIndicator], before: f32, slot: f32, accent: Rgba) {
        if signs.is_empty() {
            return;
        }
        self.gap(before);
        for s in signs {
            let w = match &s.badge {
                Some(n) => strip_badge_rect(0.0, 0.0, self.wide(n, STRIP_BADGE_TEXT, 600) - 1.0).w.max(slot),
                None => slot,
            };
            self.add(w, |p, r| draw_indicator(p, s, r, SIGN_TEXT * slot / SIGN, accent));
        }
    }

    /// The timer beside something else: a small ring, and what is left.
    fn counts(&mut self, c: Count, accent: Rgba) {
        let (text, like) = (c.text(), c.like());
        self.add(SMALL_RING, |p, r| ring(p, r, SMALL_RING / 2.0 - 1.5, 2.4, c, accent));
        self.gap(5.0);
        let w = self.wide(&like, 12.5, 600);
        self.add(w, |p, r| p.text(&text, r, &TextStyle { size: 12.5, weight: 600, color: accent, ..TextStyle::default() }));
    }
}

/// How large the timer's ring is beside something else.
const SMALL_RING: f32 = 18.0;
/// The button that pauses it.
const PAUSE: f32 = 30.0;
const GLYPH_TIMER: char = '\u{E916}';
const GLYPH_PLAY: char = '\u{E768}';
const GLYPH_PAUSE: char = '\u{E769}';
const GLYPH_CODE: char = '\u{E943}';

/// A ring in the middle of `r` that empties as the time goes; paused, it waits
/// in a quieter colour.
fn ring(p: &mut Painter, r: RectF, radius: f32, line: f32, c: Count, accent: Rgba) {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (track, faint) = (p.theme.track(), p.theme.faint());
    p.stroke(&crate::ui::curves::arc(cx, cy, radius, 1.0), line, track);
    let part = c.left as f32 / c.total.max(1) as f32;
    if part > 0.004 {
        p.stroke(&crate::ui::curves::arc(cx, cy, radius, part.min(1.0)), line, if c.paused { faint } else { accent });
    }
}

/// How wide the body of the island is for what it says at `size`, `h` high;
/// `None`: as wide as it can be. `more`: it was made larger in the settings.
pub(super) fn wide(on: Wide, h: f32, size: SizeClass, c: &Closed, more: f32) -> Option<f32> {
    let theme = Theme::default();
    let mut row = Row::Measure { on, x: 0.0 };
    match (size, &c.live) {
        (SizeClass::Music, Some(l)) => {
            // A line comes every few seconds: it doesn't breathe with each.
            if l.has_lyrics {
                return None;
            }
            let probe = RectF { x: 0.0, y: 0.0, w: 1000.0, h };
            let spare = probe.w - live_title_area(probe).w;
            let text = song_text(&row, h, l).clamp(*SONG_TEXT.start(), *SONG_TEXT.end() + more);
            beside_music(&mut row, c, &theme);
            let beside = row.x() + if row.x() > 0.0 { LINE_GAP } else { 0.0 };
            let time = if c.clock_on { row.wide(&like_time(&clock::clock_text().0), 12.5, 600) + CLOCK_GAP } else { 0.0 };
            return Some((spare + text + beside + time).max(if more > 0.0 { crate::config::CLOSED_W + more } else { 0.0 }));
        }
        (SizeClass::Music, None) => says(&mut row, c, &theme, &mut Vec::new()),
        (SizeClass::Idle, _) => rests(&mut row, c, &theme),
        _ => return None,
    }
    Some(row.x().max(if more > 0.0 && size == SizeClass::Music { crate::config::CLOSED_W + more } else { 0.0 }))
}

/// A time with every digit as wide as the widest, so that a minute later it
/// needs no other room.
fn like_time(t: &str) -> String {
    t.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

/// What the title and the artist need, over or beside each other.
fn song_text(row: &Row, h: f32, l: &Live) -> f32 {
    let (title, artist) = (row.wide(&l.title, 13.0, 600), row.wide(&l.artist, 11.5, 400));
    match () {
        _ if l.artist.is_empty() => title,
        _ if h >= TWO_ROWS_FROM => title.max(artist),
        _ => title + ARTIST_GAP + artist,
    }
}

/// Draws the closed island at `size` into `full`, and where it can be clicked.
/// What comes back is a title too long for its place: it isn't drawn, but passes
/// by there.
pub(super) fn draw(p: &mut Painter, full: RectF, size: SizeClass, c: &Closed, hits: &mut Vec<HitRegion>) -> Option<Passing> {
    let theme = p.theme.clone();
    let mut passing = None;
    match (size, &c.live) {
        (SizeClass::Slim, _) => {
            // No room for art here: the line may glow in the music's colour.
            if let Some(c) = c.glow {
                p.round_rect(full, full.h / 2.0, c);
            }
        }
        (SizeClass::Idle, _) if c.greeting.is_some() => in_the_middle(p, full, |row| rests(row, c, &theme)),
        (SizeClass::Idle, _) => draw_idle(p, full, &theme, c),
        (_, Some(l)) => {
            // What is left of it for the music.
            let full = if size == SizeClass::Music { make_room(p, full, c, &theme) } else { full };
            draw_cover(p, live_cover(full), l, &theme);
            match live_middle(size, c.clock_on) {
                LiveMiddle::Title => passing = draw_live_title(p, full, l, &theme, c.moves),
                LiveMiddle::TitleAndClock => passing = draw_live_title_and_clock(p, full, l, &theme, c.moves),
                LiveMiddle::Clock => {
                    let small = Closed { live: None, line: None, agents: None, greeting: None, glance: None, signs: Vec::new(), scale: 1.0, glow: None, clock_on: true, ..*c };
                    draw_idle(p, live_title_area(full), &theme, &small);
                }
                LiveMiddle::Empty => {}
            }
        }
        (SizeClass::Music, None) => in_the_middle(p, full, |row| says(row, c, &theme, hits)),
        (_, None) => in_the_middle(p, full, |row| row.signs(&c.signs, 0.0, SIGN, theme.accent)),
    }
    passing
}

/// Draws a row in the middle of `r`, which can be wider than it.
fn in_the_middle(p: &mut Painter, r: RectF, mut f: impl FnMut(&mut Row)) {
    let w = {
        let on = |s: &str, size: f32, weight: u16| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() });
        let mut row = Row::Measure { on: &on, x: 0.0 };
        f(&mut row);
        row.x()
    };
    f(&mut Row::Draw { p, x: r.x + ((r.w - w) / 2.0).max(0.0), at: r });
}

/// The pill without music: the next event, the timer, or agents that wait.
fn says(row: &mut Row, c: &Closed, theme: &Theme, hits: &mut Vec<HitRegion>) {
    let ends = |row: &mut Row, end: f32| {
        row.signs(&c.signs, 6.0, SIGN, theme.accent);
        row.gap(end);
    };
    if let Some(line) = &c.line {
        row.gap(16.0);
        row.icon(line.glyph, 16.0, 15.0, line.color.unwrap_or(theme.accent));
        row.gap(10.0);
        row.text(&line.title, 13.0, 600, theme.text, EVENT_TEXT);
        row.gap(IDLE_GAP);
        row.text(&line.detail, 12.5, 400, theme.dim(), EVENT_TEXT);
        if let Some(t) = c.timer {
            row.gap(12.0);
            row.counts(t, theme.accent);
        }
        return ends(row, IDLE_END);
    }
    if let Some(t) = c.timer {
        row.gap(10.0);
        row.add(28.0, |p, r| {
            ring(p, r, 12.0, 3.0, t, theme.accent);
            p.icon(if t.focus { GLYPH_FOCUS } else { GLYPH_TIMER }, r, 11.0, theme.dim());
        });
        row.gap(10.0);
        let (left, w) = (t.text(), row.wide(&t.like(), 15.0, 600));
        row.add(w, |p, r| p.text(&left, r, &TextStyle { size: 15.0, weight: 600, color: theme.text, ..TextStyle::default() }));
        row.gap(IDLE_GAP);
        row.text(if t.paused { tr("Paused") } else if t.focus { tr("Focus") } else { tr("Timer") }, 12.5, 400, theme.dim(), EVENT_TEXT);
        row.signs(&c.signs, 6.0, SIGN, theme.accent);
        row.gap(10.0);
        row.add(PAUSE, |p, r| {
            let b = RectF { y: r.y + (r.h - PAUSE) / 2.0, h: PAUSE, ..r };
            crate::ui::parts::icon_button(p, b, if t.paused { GLYPH_PLAY } else { GLYPH_PAUSE });
            hits.push(HitRegion { rect: b, action: Action::Widget(WidgetAction::PauseOrGoOn), drag: false });
        });
        return row.gap(IDLE_GAP);
    }
    let Some(a) = &c.agents else { return ends(row, 14.0) };
    row.gap(14.0);
    row.icon(GLYPH_CODE, 20.0, 16.0, theme.warn());
    row.gap(10.0);
    if a.several > 1 {
        row.text(&trf("{} agents wait for you", &[&a.several]), 13.0, 600, theme.warn(), *AGENT_TEXT.end());
    } else {
        let what = tr(a.what);
        let w = row.wide(&a.title, 13.0, 600).max(row.wide(what, 11.5, 400)).clamp(*AGENT_TEXT.start(), *AGENT_TEXT.end());
        row.add(w, |p, r| {
            let mid = r.y + r.h / 2.0;
            p.text(&a.title, RectF { y: mid - 17.0, h: 18.0, ..r }, &TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() });
            p.text(what, RectF { y: mid, h: 16.0, ..r }, &TextStyle { size: 11.5, color: theme.warn(), ..TextStyle::default() });
        });
    }
    ends(row, IDLE_END);
}

/// Nothing goes on: the greeting with a dot in the accent, or the clock.
fn rests(row: &mut Row, c: &Closed, theme: &Theme) {
    let Some(hello) = &c.greeting else {
        let k = c.scale;
        let time = like_time(&clock::clock_text().0);
        row.gap(IDLE_END * k);
        row.text(&time, IDLE_TEXT * k, 600, theme.text, f32::MAX);
        let day = c.timer.map_or_else(|| clock::day_text(c.date), Count::like);
        if !day.is_empty() {
            row.gap(IDLE_GAP * k);
            row.text(&day, IDLE_TEXT * k, 400, theme.dim(), f32::MAX);
        }
        if let Some(g) = c.glance.as_ref().filter(|_| c.timer.is_none()) {
            row.gap((IDLE_GAP + SKY + SKY_GAP) * k);
            row.text(&g.text, IDLE_TEXT * k, 400, theme.dim(), f32::MAX);
        }
        row.signs(&c.signs, IDLE_GAP * k, SIGN_BY_CLOCK * k, theme.accent);
        return row.gap(IDLE_END * k);
    };
    let k = c.scale;
    row.gap(IDLE_END);
    row.add(8.0, |p, r| p.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, 3.5, theme.accent));
    row.gap(9.0);
    row.text(hello, 13.5 * k, 600, theme.text, 2.0 * EVENT_TEXT);
    if let Some(g) = &c.glance {
        row.gap(12.0);
        let sky = SKY;
        row.add(sky, |p, r| crate::widgets::sky::draw(p, r, g.sky, g.is_day));
        row.gap(SKY_GAP);
        row.text(&g.text, IDLE_TEXT, 400, theme.dim(), f32::MAX);
    }
    row.signs(&c.signs, 8.0, SIGN, theme.accent);
    row.gap(20.0);
}

/// How large things are on an island as high as `full`, next to Smooth's pill.
fn live_scale(full: RectF) -> f32 {
    (full.h / PILL_H).clamp(0.5, 1.0)
}

/// The cover, as far from the round end as from above and below.
fn live_cover(full: RectF) -> RectF {
    let side = (30.0 * live_scale(full)).round();
    let pad = (full.h - side) / 2.0;
    RectF { x: full.x + pad, y: full.y + pad, w: side, h: side }
}

/// The bars at the other end.
pub(super) fn live_bars(full: RectF) -> RectF {
    let k = live_scale(full);
    let (w, h) = (26.0 * k, 20.0 * k);
    RectF { x: full.x + full.w - 16.0 * k - w, y: full.y + (full.h - h) / 2.0, w, h }
}

/// The picture of the song with its corners rounded, or a note in its place.
fn draw_cover(p: &mut Painter, r: RectF, l: &Live, theme: &Theme) {
    let round = r.w * 0.3;
    match &l.art {
        Some(bmp) => {
            p.image(bmp, r, round);
            // A dark picture on dark glass would have no edge.
            p.round_rect_stroke(r, round, 1.0, theme.line());
        }
        None => {
            p.round_rect(r, round, theme.track());
            p.icon('\u{E8D6}', r, r.w * 0.55, theme.text);
        }
    }
}

// ------------------------------------------- signs, the timer and the line

/// At most this many signs stand on the closed island.
const MOST_SIGNS: usize = 4;
/// A sign's own width beside others, and the size of its glyph (DIP).
const SIGN: f32 = 16.0;
const SIGN_TEXT: f32 = 11.0;
/// Beside the clock they stand closer.
const SIGN_BY_CLOCK: f32 = 14.0;
const GLYPH_CAMERA: char = '\u{E722}';
const GLYPH_MIC: char = '\u{E720}';
/// The weather beside the clock, and between its picture and the degrees.
const SKY: f32 = 15.0;
const SKY_GAP: f32 = 3.0;
/// Between the parts beside the music.
const LINE_GAP: f32 = 8.0;

/// What listens is a warning, what watches has a light of its own.
fn in_use_signs(now: &InUse, t: &Theme) -> Vec<StripIndicator> {
    let sign = |on: bool, glyph, color| on.then_some(StripIndicator { glyph, color, badge: None });
    [sign(!now.camera.is_empty(), GLYPH_CAMERA, t.good()), sign(!now.microphone.is_empty(), GLYPH_MIC, t.warn())].into_iter().flatten().collect()
}

/// What goes on now (focus, camera, microphone), unread messages, then what
/// other tabs have to say.
fn signs_in_order(in_use: Vec<StripIndicator>, mut tabs: Vec<(PanelId, StripIndicator)>) -> Vec<StripIndicator> {
    tabs.sort_by_key(|(id, _)| *id != PanelId::Notifications);
    in_use.into_iter().chain(tabs.into_iter().map(|(_, s)| s)).take(MOST_SIGNS).collect()
}

/// A login code before the next event, and both before what others say.
fn first_line(all: impl Iterator<Item = (PanelId, ClosedLine)>) -> Option<ClosedLine> {
    let rank = |id: PanelId| match id {
        PanelId::Notifications => 0,
        PanelId::Calendar => 1,
        _ => 2,
    };
    all.min_by_key(|(id, _)| rank(*id)).map(|(_, line)| line)
}

/// Whether the clock's place beside the music is taken. A running timer always
/// shows: on the wide island it has a place of its own (`beside_music`), on the
/// narrow one it needs the clock's.
fn clock_beside_music(size: SizeClass, clock: bool, counting: bool) -> bool {
    if size == SizeClass::Music { clock && !counting } else { clock || counting }
}

/// Whether the closed island at `size` looks different a minute or a second
/// later. `live`: something plays. `events`: the next one may be said.
fn moves_with_time(size: SizeClass, live: bool, clock: bool, counting: bool, events: bool) -> bool {
    match size {
        SizeClass::Idle => true,
        // The next event, or a paused song, which goes some day.
        SizeClass::Music if !live => true,
        // The empty pill: an event may come near.
        SizeClass::Collapsed if !live => events,
        SizeClass::Music | SizeClass::Collapsed => clock || counting,
        _ => false,
    }
}

/// How wide the signs are together, each at least `slot`.
fn signs_width(p: &mut Painter, signs: &[StripIndicator], slot: f32) -> f32 {
    signs.iter().map(|s| indicator_width(p, s, slot).max(slot)).sum()
}

/// The signs side by side from the start of `area`.
fn draw_signs(p: &mut Painter, signs: &[StripIndicator], area: RectF, slot: f32, accent: Rgba) {
    let mut x = area.x;
    for s in signs {
        let w = indicator_width(p, s, slot).max(slot);
        draw_indicator(p, s, RectF { x, w, ..area }, SIGN_TEXT * slot / SIGN, accent);
        x += w;
    }
}

/// What stands before the moving bars: a timer, and the signs.
fn beside_music(row: &mut Row, c: &Closed, theme: &Theme) {
    if let Some(t) = c.timer {
        row.counts(t, theme.accent);
    }
    let between = if c.timer.is_some() { LINE_GAP / 2.0 } else { 0.0 };
    row.signs(&c.signs, between, SIGN, theme.accent);
}

/// Draws that. What comes back is `full` as the music sees it: narrower by that
/// much.
fn make_room(p: &mut Painter, full: RectF, c: &Closed, theme: &Theme) -> RectF {
    let taken = {
        let on = |s: &str, size: f32, weight: u16| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() });
        let mut row = Row::Measure { on: &on, x: 0.0 };
        beside_music(&mut row, c, theme);
        row.x()
    };
    if taken <= 0.0 {
        return full;
    }
    let end = live_title_area(full);
    beside_music(&mut Row::Draw { p, x: end.x + end.w - taken, at: full }, c, theme);
    RectF { w: full.w - taken - LINE_GAP, ..full }
}

/// How much room the weather takes beside the clock.
fn glance_width(p: &mut Painter, g: &Glance, st: &TextStyle, scale: f32) -> f32 {
    (SKY + SKY_GAP) * scale + p.text_width(&g.text, st).ceil() + 1.0
}

fn draw_glance(p: &mut Painter, g: &Glance, area: RectF, st: &TextStyle, scale: f32) {
    let sky = SKY * scale;
    crate::widgets::sky::draw(p, RectF { w: sky, ..area }, g.sky, g.is_day);
    let x = area.x + sky + SKY_GAP * scale;
    p.text(&g.text, RectF { x, w: area.x + area.w - x, ..area }, st);
}

// ----------------------------------------------------- the music's own part

/// What fills the closed island between the cover and the bars while
/// something plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LiveMiddle {
    Title,
    /// The song, and the time at the end (#409).
    TitleAndClock,
    Clock,
    Empty,
}

/// The wider island shows the song, the narrow one nothing; both the time
/// too, if chosen (#57).
fn live_middle(size: SizeClass, clock: bool) -> LiveMiddle {
    match (size, clock) {
        (SizeClass::Music, false) => LiveMiddle::Title,
        (SizeClass::Music, true) => LiveMiddle::TitleAndClock,
        (_, true) => LiveMiddle::Clock,
        (_, false) => LiveMiddle::Empty,
    }
}

/// Between the cover and the moving bars, which stay where they are: a lyric
/// comes a little closer to both, as it needs the room most (#427).
fn live_content_area(full: RectF, has_lyric: bool) -> RectF {
    let k = live_scale(full);
    let (before, after) = if has_lyric { (LIVE_LYRIC_GAP, LIVE_LYRIC_GAP) } else { (10.0, (14.0 * k).max(10.0)) };
    let cover = live_cover(full);
    let x = cover.x + cover.w + before;
    RectF { x, w: (live_bars(full).x - after - x).max(0.0), ..full }
}

/// Where the song's title goes, or the clock in its place.
fn live_title_area(full: RectF) -> RectF {
    live_content_area(full, false)
}

/// The lyric line sung now, if there is one with words in it.
fn live_lyric(l: &Live) -> Option<&str> {
    l.lyric.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// How a text on the closed music island looks, before the theme's colours.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LiveFont {
    size: f32,
    weight: u16,
    /// In the theme's text colour, else in the dimmer one.
    bright: bool,
    align: Align,
}

impl LiveFont {
    fn style(self, theme: &Theme) -> TextStyle {
        let color = if self.bright { theme.text } else { theme.subtext };
        TextStyle { size: self.size, weight: self.weight, color, align: self.align, ..TextStyle::default() }
    }
}

/// The clock beside the song. Under a lyric it is as quiet as the title there.
fn live_clock_font(has_lyric: bool) -> LiveFont {
    if has_lyric {
        LiveFont { size: 10.0, weight: 600, bright: false, align: Align::Right }
    } else {
        LiveFont { size: 12.5, weight: 600, bright: true, align: Align::Left }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LiveLine<'a> {
    text: &'a str,
    rect: RectF,
    font: LiveFont,
}

/// What stands where on the closed music island.
#[derive(Clone, Copy, Debug, PartialEq)]
struct LiveTextLayout<'a> {
    primary: LiveLine<'a>,
    secondary: Option<LiveLine<'a>>,
    clock: Option<(RectF, LiveFont)>,
}

/// Between the song and the time beside it.
const CLOCK_GAP: f32 = 10.0;

/// How wide the song's title and artist are in a style (DIP).
type Widths<'a> = &'a dyn Fn(&str, LiveFont) -> f32;

/// The lyric over the song's title. Without one the title over the artist, or
/// beside it where the island is too low for both.
/// `clock_w` is the room the time needs, when it is shown: beside both lines,
/// or under a lyric only beside the title, so the lyric keeps the whole width.
fn live_text_layout<'a>(area: RectF, l: &'a Live, clock_w: Option<f32>, wide: Widths) -> LiveTextLayout<'a> {
    /// How much of the width a title under a lyric may take.
    const TITLE_SHARE: f32 = 0.65;
    let mid = area.y + area.h / 2.0;
    let lyric = live_lyric(l);
    let clock_w = clock_w.map(|w| w.min(area.w / 2.0));
    let beside_clock = clock_w.map(|w| (area.w - w - CLOCK_GAP).max(0.0));
    let clock_at = |row: RectF| clock_w.map(|w| (RectF { x: row.x + row.w - w, w, ..row }, live_clock_font(lyric.is_some())));
    let line = |text, rect, size, weight, bright| LiveLine { text, rect, font: LiveFont { size, weight, bright, align: Align::Left } };

    if let Some(lyric) = lyric {
        let row = RectF { y: mid, h: 14.0, ..area };
        let title = RectF { w: beside_clock.unwrap_or(area.w * TITLE_SHARE), ..row };
        return LiveTextLayout {
            primary: line(lyric, RectF { y: mid - 16.0, h: 16.0, ..area }, 12.5, 600, true),
            secondary: (!l.title.is_empty()).then(|| line(&l.title, title, 10.0, 400, false)),
            clock: clock_at(row),
        };
    }
    // As in Smooth's pill.
    let song = RectF { w: beside_clock.unwrap_or(area.w), ..area };
    let title = |rect| line(l.title.as_str(), rect, 13.0, 600, true);
    let artist = |rect| line(l.artist.as_str(), rect, 11.5, 400, false);
    let (primary, secondary) = if l.artist.is_empty() {
        (title(RectF { y: mid - 9.0, h: 18.0, ..song }), None)
    } else if area.h >= TWO_ROWS_FROM {
        (title(RectF { y: mid - 17.0, h: 18.0, ..song }), Some(artist(RectF { y: mid, h: 16.0, ..song })))
    } else {
        let whole = RectF { y: mid - 9.0, h: 18.0, ..song };
        let [t, a] = side_by_side(song.w, wide(&l.title, title(whole).font), wide(&l.artist, artist(whole).font));
        // On one line their letters stand on the same height.
        let beside = RectF { x: whole.x + t + ARTIST_GAP, y: whole.y + 0.6, w: a, ..whole };
        (title(RectF { w: t, ..whole }), (a > 0.0).then(|| artist(beside)))
    };
    LiveTextLayout { primary, secondary, clock: clock_at(area) }
}

/// The room a title and an artist this wide get beside each other in `room`:
/// all they need if there is enough, else the title comes first and the artist
/// keeps a part.
fn side_by_side(room: f32, title: f32, artist: f32) -> [f32; 2] {
    let both = room - ARTIST_GAP;
    if both < 60.0 {
        return [room.max(0.0), 0.0];
    }
    let artist = artist.min((both - title).max(both * ARTIST_SHARE));
    [title.min(both - artist), artist]
}

/// A title that is too long for its place.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Passing {
    text: String,
    /// Its place, as it is on the screen (mirrored or not).
    pub rect: RectF,
    font: LiveFont,
    colour: Rgba,
    wide: f32,
}

impl Passing {
    pub fn lap(&self) -> crate::render::play::Lap {
        crate::render::play::Lap::new(self.wide, self.rect.w, crate::ui::painter::right_to_left(&self.text))
    }

    /// Draws it, twice in a row, on a picture of its own.
    pub fn draw(&self, p: &mut Painter, lap: &crate::render::play::Lap) {
        let style = TextStyle { size: self.font.size, weight: self.font.weight, color: self.colour, ..TextStyle::default() };
        for x in lap.texts() {
            p.text(&self.text, RectF { x, y: 0.0, w: self.wide, h: self.rect.h }, &style);
        }
    }
}

/// One-shot wait (ms) until the closed island's next lyric line, only while
/// closed in `SizeClass::Music`, visible, not paused, and playing.
pub(super) fn closed_lyric_delay(size: SizeClass, paused: bool, presence: Presence, live: Option<&Live>) -> Option<u32> {
    if size != SizeClass::Music || paused || presence.blocks_island() {
        return None;
    }
    live.filter(|l| l.playing)?.next_lyric_ms
}

/// How wide `s` is as it is drawn: no line that has this much room is cut.
fn room_for(p: &Painter, s: &str, font: LiveFont, theme: &Theme) -> f32 {
    p.text_width(s, &font.style(theme)).ceil() + 1.0
}

/// The lines of the song, each cut short with "…"; only its title passes by
/// when it is too long, where that is wanted (`moves`).
fn draw_live_lines(p: &mut Painter, lines: &LiveTextLayout, theme: &Theme, moves: bool) -> Option<Passing> {
    let title = &lines.primary;
    let w = room_for(p, title.text, title.font, theme);
    let passes = moves && title.rect.w > 0.0 && w > title.rect.w;
    if !passes {
        p.text(title.text, title.rect, &title.font.style(theme));
    }
    if let Some(line) = &lines.secondary {
        p.text(line.text, line.rect, &line.font.style(theme));
    }
    let rect = p.mirrored().map_or(title.rect, |all| mirror_x(title.rect, all));
    passes.then(|| Passing { text: title.text.to_string(), rect, font: title.font, colour: title.font.style(theme).color, wide: w })
}

/// Whether a title that is too long passes by. A lyric doesn't: the next line
/// is there before it has. Nor does one that isn't heard.
fn title_moves(l: &Live, wanted: bool) -> bool {
    wanted && l.playing && live_lyric(l).is_none() && crate::render::spring::lively()
}

/// The song on the closed island `full`. `moves`: a long title may pass by.
fn draw_live_title(p: &mut Painter, full: RectF, l: &Live, theme: &Theme, moves: bool) -> Option<Passing> {
    let area = live_content_area(full, live_lyric(l).is_some());
    let lines = live_text_layout(area, l, None, &|s, font| room_for(p, s, font, theme));
    draw_live_lines(p, &lines, theme, title_moves(l, moves))
}

/// The song with the time at its end, which takes the room it needs.
fn draw_live_title_and_clock(p: &mut Painter, full: RectF, l: &Live, theme: &Theme, moves: bool) -> Option<Passing> {
    let has_lyric = live_lyric(l).is_some();
    let time = clock::clock_text().0;
    let w = room_for(p, &time, live_clock_font(has_lyric), theme);
    let lines = live_text_layout(live_content_area(full, has_lyric), l, Some(w), &|s, font| room_for(p, s, font, theme));
    let passing = draw_live_lines(p, &lines, theme, title_moves(l, moves));
    if let Some((rect, font)) = lines.clock {
        p.text(&time, rect, &font.style(theme));
    }
    passing
}

/// The unread count on the closed island (#73): small, in the accent colour.
const STRIP_BADGE_H: f32 = 13.0;
const STRIP_BADGE_TEXT: f32 = 8.5;

/// A badge whose text is `text_w` wide, from `x`, centred on the line at `mid`.
fn strip_badge_rect(x: f32, mid: f32, text_w: f32) -> RectF {
    let w = (text_w + 6.0).max(STRIP_BADGE_H);
    RectF { x, y: mid - STRIP_BADGE_H / 2.0, w, h: STRIP_BADGE_H }
}

fn strip_badge_style(ink: Rgba) -> TextStyle {
    TextStyle { size: STRIP_BADGE_TEXT, weight: 600, color: ink, align: Align::Center, ..TextStyle::default() }
}

fn accent_ink(p: &Painter) -> Rgba {
    p.theme.on_accent()
}

/// How wide an indicator is drawn: `glyph_w` for a glyph, else its badge.
fn indicator_width(p: &mut Painter, ind: &StripIndicator, glyph_w: f32) -> f32 {
    match &ind.badge {
        Some(n) => strip_badge_rect(0.0, 0.0, p.text_width(n, &strip_badge_style(accent_ink(p))).ceil()).w,
        None => glyph_w,
    }
}

/// An indicator in `slot`: its glyph at `size`, or its count as a badge.
fn draw_indicator(p: &mut Painter, ind: &StripIndicator, slot: RectF, size: f32, accent: Rgba) {
    match &ind.badge {
        Some(n) => {
            let st = strip_badge_style(accent_ink(p));
            let r = strip_badge_rect(slot.x, slot.y + slot.h / 2.0, p.text_width(n, &st).ceil());
            p.round_rect(r, STRIP_BADGE_H / 2.0, accent);
            p.text(n, r, &st);
        }
        None => p.icon(ind.glyph, slot, size, ind.color),
    }
}

/// The closed island as a clock: the time, the day (or what is left of a
/// timer), the weather and the signs. Without room for all, the day goes first.
fn draw_idle(p: &mut Painter, area: RectF, theme: &Theme, c: &Closed) {
    let (signs, scale) = (c.signs.as_slice(), c.scale);
    // The timer comes before the weather.
    let glance = c.glance.as_ref().filter(|_| c.timer.is_none());
    let countdown = c.timer.map(Count::text);
    let time = clock::clock_text().0;
    let soft_color = if countdown.is_some() { theme.accent } else { theme.subtext };
    let day = countdown.unwrap_or_else(|| clock::day_text(c.date));
    let base_text = IDLE_TEXT * scale;
    let base_gap = IDLE_GAP * scale;
    let base_pad = IDLE_PAD * scale;
    let bold = TextStyle { size: base_text, weight: 600, color: theme.text, ..TextStyle::default() };
    let soft = TextStyle { size: base_text, color: soft_color, ..TextStyle::default() };
    let slot = SIGN_BY_CLOCK * scale;
    let signs_w = signs_width(p, signs, slot);
    let (sky_gap, sky_w) = glance.map_or((0.0, 0.0), |g| (base_gap, glance_width(p, g, &soft, scale)));
    let mark = sky_gap + sky_w + if signs.is_empty() { 0.0 } else { base_gap + signs_w };
    let width = |p: &mut Painter, s: &str, st: &TextStyle| p.text_width(s, st).ceil() + 1.0;
    let (tw, dw) = (width(p, &time, &bold), if day.is_empty() { 0.0 } else { width(p, &day, &soft) });
    // Longer words in some languages: smaller, then without the day (#47).
    let (k, show_day) = idle_fit_scaled(area.w, tw, dw, mark, base_gap, base_pad);
    let (bold, soft) = (TextStyle { size: base_text * k, ..bold }, TextStyle { size: base_text * k, ..soft });
    let tw = width(p, &time, &bold);
    let (gap, dw) = if show_day { (base_gap * k, width(p, &day, &soft)) } else { (0.0, 0.0) };
    let x = area.x + ((area.w - tw - gap - dw - mark) / 2.0).max(base_pad);
    p.text(&time, RectF { x, y: area.y, w: tw, h: area.h }, &bold);
    if show_day {
        p.text(&day, RectF { x: x + tw + gap, y: area.y, w: dw, h: area.h }, &soft);
    }
    let after = x + tw + gap + dw;
    if let Some(g) = glance {
        draw_glance(p, g, RectF { x: after + sky_gap, w: sky_w, ..area }, &soft, scale);
    }
    draw_signs(p, signs, RectF { x: after + sky_gap + sky_w + base_gap, w: signs_w, ..area }, slot, theme.accent);
}

/// How the closed clock fits in `w`: the text's scale, and whether the day
/// still shows. `tw` and `dw` are the time's and day's widths at full size.
#[cfg(test)]
fn idle_fit(w: f32, tw: f32, dw: f32, mark: f32) -> (f32, bool) {
    idle_fit_scaled(w, tw, dw, mark, IDLE_GAP, IDLE_PAD)
}

fn idle_fit_scaled(w: f32, tw: f32, dw: f32, mark: f32, gap: f32, pad: f32) -> (f32, bool) {
    let room = w - 2.0 * pad;
    // Only the time is wanted (#163).
    if dw <= 0.0 {
        return ((room / (tw + mark)).min(1.0), false);
    }
    let all = tw + gap + dw + mark;
    if all <= room {
        return (1.0, true);
    }
    let k = room / all;
    if k >= IDLE_MIN_SCALE {
        return (k, true);
    }
    ((room / (tw + mark)).min(1.0), false)
}

/// The thin line's glow: the music's colour, only when the island is asked
/// to take it (Settings, Music); otherwise it keeps its own colour (#7).
fn slim_glow(music: Option<Rgba>, on: bool) -> Option<Rgba> {
    music.filter(|_| on).map(|c| Rgba(c.0, c.1, c.2, 0xCC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unread_badge_is_a_small_pill_centred_on_its_line() {
        // #73: smaller than the old 11 pt dot's line, round for one digit.
        let one = strip_badge_rect(10.0, 17.0, 5.0);
        assert_eq!((one.w, one.h), (STRIP_BADGE_H, STRIP_BADGE_H));
        assert!((one.y + one.h / 2.0 - 17.0).abs() < 0.01);
        let two = strip_badge_rect(10.0, 17.0, 11.0);
        assert!(two.w > two.h, "\"9+\" is a pill");
        assert_eq!(two.x, 10.0);
    }

    #[test]
    fn the_middle_of_the_music_island_shows_the_title_the_clock_or_nothing() {
        // #57: with the title off, the clock may fill the empty middle.
        assert_eq!(live_middle(SizeClass::Music, true), LiveMiddle::TitleAndClock, "#409: the clock stays beside the song");
        assert_eq!(live_middle(SizeClass::Music, false), LiveMiddle::Title);
        assert_eq!(live_middle(SizeClass::Collapsed, true), LiveMiddle::Clock);
        assert_eq!(live_middle(SizeClass::Collapsed, false), LiveMiddle::Empty);
    }

    #[test]
    fn the_clock_fits_between_the_cover_and_the_bars_of_the_closed_island() {
        let full = RectF { x: 0.0, y: 0.0, w: crate::config::IslandCfg::default().collapsed_w, h: 34.0 };
        let mid = live_title_area(full);
        let (k, _) = idle_fit(mid.w, 40.0, 30.0, 0.0);
        assert!(k >= IDLE_MIN_SCALE, "the time stays readable");
    }

    #[test]
    fn the_song_title_goes_between_the_cover_and_the_bars() {
        let full = RectF { x: 12.0, y: 0.0, w: 326.0, h: 34.0 };
        let (t, cover) = (live_title_area(full), live_cover(full));
        assert!(t.x > cover.x + cover.w, "after the cover");
        assert!(t.x + t.w < live_bars(full).x, "before the bars");
        assert!(t.w > 200.0, "room for a title");
    }

    #[test]
    fn what_is_on_the_music_island_is_as_large_next_to_it_as_in_smooths_pill() {
        let at = |h| RectF { x: 0.0, y: 0.0, w: 300.0, h };
        // Smooth's own numbers.
        assert_eq!(live_cover(at(46.0)), RectF { x: 8.0, y: 8.0, w: 30.0, h: 30.0 });
        assert_eq!(live_bars(at(46.0)), RectF { x: 258.0, y: 13.0, w: 26.0, h: 20.0 });
        for h in [26.0, 34.0, 38.0, 44.0, 60.0] {
            let (cover, bars) = (live_cover(at(h)), live_bars(at(h)));
            assert!(cover.y > 3.0 && (cover.x - cover.y).abs() < 0.01 && (h - cover.y - cover.h - cover.y).abs() < 0.01, "{h}: as far from each side");
            assert!(bars.x + bars.w < 300.0 && bars.y > 4.0 && bars.h < cover.h, "{h}: {bars:?}");
        }
    }

    #[test]
    fn the_clock_stands_beside_a_long_song_and_its_lyrics() {
        let live = Live {
            app: String::new(),
            art: None,
            color: Rgba(0x7A, 0xC8, 0xFF, 0xFF),
            playing: true,
            title: "A song with quite a long name that goes on and on".into(),
            artist: "Artist".into(),
            has_lyrics: true,
            lyric: Some("and a line of its lyrics that is longer than the island".into()),
            next_lyric_ms: None,
        };
        let cfg = crate::config::IslandCfg::default();
        let theme = Config::default().active_theme().clone();
        let (w, h) = island_size_dip(&cfg, SizeClass::Music);
        crate::ui::painter::shot::take("closed-song-clock", w as u32, 2 * h as u32, |p| {
            let full = RectF { x: 0.0, y: 0.0, w, h };
            assert!(draw_live_title_and_clock(p, full, &live, &theme, true).is_none(), "a lyric is cut, it doesn't pass by");
            draw_live_title(p, RectF { y: h, ..full }, &live, &theme, true);
        });
    }

    fn song(lyric: Option<&str>) -> Live {
        Live {
            app: String::new(),
            art: None,
            color: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            playing: true,
            title: "Song".into(),
            artist: "Artist".into(),
            has_lyrics: lyric.is_some(),
            lyric: lyric.map(String::from),
            next_lyric_ms: None,
        }
    }

    const SONG_AREA: RectF = RectF { x: 40.0, y: 0.0, w: 240.0, h: 34.0 };
    /// The same on an island with room for two rows.
    const TALL_AREA: RectF = RectF { h: 44.0, ..SONG_AREA };

    /// Every letter half as wide as it is high.
    fn even(s: &str, f: LiveFont) -> f32 {
        s.chars().count() as f32 * f.size / 2.0
    }

    #[test]
    fn a_lyric_stands_out_over_the_song_title() {
        // #427: the line being sung is what people look for.
        let live = song(Some(" Current lyric line "));
        let t = live_text_layout(SONG_AREA, &live, None, &even);
        let (lyric, title) = (t.primary, t.secondary.unwrap());
        assert_eq!((lyric.text, title.text), ("Current lyric line", "Song"));
        assert_eq!((lyric.font.size, lyric.font.weight), (12.5, 600));
        assert_eq!((title.font.size, title.font.weight), (10.0, 400));
        assert_eq!((lyric.rect.x, lyric.rect.w), (SONG_AREA.x, SONG_AREA.w), "the whole width");
        assert!(title.rect.w <= SONG_AREA.w * 0.65);
        assert!(lyric.rect.y >= SONG_AREA.y && lyric.rect.y + lyric.rect.h <= title.rect.y);
        assert!(title.rect.y + title.rect.h <= SONG_AREA.y + SONG_AREA.h);
        assert_eq!(t.clock, None);
        let theme = Config::default().active_theme().clone();
        let (lyric, title) = (lyric.font.style(&theme), title.font.style(&theme));
        assert_eq!((lyric.color, title.color), (theme.text, theme.subtext));
        assert!(lyric.ellipsis && title.ellipsis, "one line each");
    }

    #[test]
    fn without_a_lyric_the_title_stands_over_the_artist_where_there_is_room() {
        for lyric in [None, Some(""), Some("  ")] {
            let live = song(lyric);
            let t = live_text_layout(TALL_AREA, &live, None, &even);
            let (title, artist) = (t.primary, t.secondary.unwrap());
            assert_eq!((title.text, artist.text), ("Song", "Artist"), "{lyric:?}");
            assert_eq!((title.font.size, title.font.weight, title.font.bright), (13.0, 600, true));
            assert_eq!((artist.font.size, artist.font.weight, artist.font.bright), (11.5, 400, false));
            assert_eq!(title.rect, RectF { y: 5.0, h: 18.0, ..TALL_AREA });
            assert_eq!(artist.rect, RectF { y: 22.0, h: 16.0, ..TALL_AREA });

            let t = live_text_layout(TALL_AREA, &live, Some(40.0), &even);
            let (clock, font) = t.clock.unwrap();
            assert_eq!(clock, RectF { x: 240.0, w: 40.0, ..TALL_AREA }, "beside both lines");
            assert_eq!((font.size, font.weight, font.bright), (12.5, 600, true));
            assert_eq!((t.primary.rect.w, t.secondary.unwrap().rect.w), (190.0, 190.0));
        }
        let live = Live { artist: String::new(), ..song(None) };
        let t = live_text_layout(SONG_AREA, &live, None, &even);
        assert_eq!((t.primary.rect, t.secondary), (RectF { y: 8.0, h: 18.0, ..SONG_AREA }, None), "alone in the middle");
    }

    #[test]
    fn on_a_low_island_the_artist_stands_beside_the_title() {
        let live = song(None);
        let t = live_text_layout(SONG_AREA, &live, None, &even);
        let (title, artist) = (t.primary.rect, t.secondary.unwrap().rect);
        assert_eq!((title.x, title.w), (40.0, 26.0), "as wide as it is");
        assert_eq!((artist.x, artist.w), (40.0 + 26.0 + ARTIST_GAP, 34.5));
        // Beside the clock too, and never under it.
        for clock_w in [40.0, 100.0, 500.0] {
            let t = live_text_layout(SONG_AREA, &live, Some(clock_w), &even);
            let end = t.secondary.map_or(t.primary.rect.x + t.primary.rect.w, |a| a.rect.x + a.rect.w);
            assert!(end < t.clock.unwrap().0.x, "{clock_w}");
        }
    }

    #[test]
    fn a_long_title_leaves_a_part_for_the_artist_and_takes_what_that_doesnt_need() {
        // Enough for both.
        assert_eq!(side_by_side(200.0, 80.0, 60.0), [80.0, 60.0]);
        // The title is too long: the artist is whole if it is short, else cut.
        assert_eq!(side_by_side(207.0, 500.0, 40.0), [160.0, 40.0]);
        assert_eq!(side_by_side(207.0, 500.0, 300.0), [200.0 - 200.0 * ARTIST_SHARE, 200.0 * ARTIST_SHARE]);
        // The artist is the long one: it gets all the title leaves.
        assert_eq!(side_by_side(207.0, 50.0, 500.0), [50.0, 150.0]);
        // Hardly any room: the title alone.
        assert_eq!(side_by_side(50.0, 80.0, 60.0), [50.0, 0.0]);
        assert_eq!(side_by_side(-5.0, 80.0, 60.0), [0.0, 0.0]);
    }

    #[test]
    fn a_lyric_gets_more_room_between_the_cover_and_the_bars() {
        let full = RectF { x: 12.0, y: 0.0, w: 326.0, h: 34.0 };
        let (lyric, title) = (live_content_area(full, true), live_content_area(full, false));
        assert_eq!(title, live_title_area(full));
        assert!(lyric.w > title.w);
        let cover = live_cover(full);
        assert!(lyric.x > cover.x + cover.w, "after the cover");
        assert!(lyric.x + lyric.w < live_bars(full).x, "before the bars");
    }

    #[test]
    fn under_a_lyric_the_clock_takes_room_from_the_title_only() {
        let live = song(Some("Current lyric line"));
        // The last one needs more than there is.
        for clock_w in [30.0, 60.0, 500.0] {
            let t = live_text_layout(SONG_AREA, &live, Some(clock_w), &even);
            let (title, (clock, font)) = (t.secondary.unwrap(), t.clock.unwrap());
            assert_eq!((t.primary.rect.x, t.primary.rect.w), (SONG_AREA.x, SONG_AREA.w));
            assert!(title.rect.w > 0.0 && title.rect.x + title.rect.w < clock.x, "a gap between them");
            assert_eq!(clock.x + clock.w, SONG_AREA.x + SONG_AREA.w, "at the end");
            assert_eq!((clock.y, clock.h), (title.rect.y, title.rect.h), "on the title's line");
            assert_eq!(font, LiveFont { size: 10.0, weight: 600, bright: false, align: Align::Right });
        }
    }

    #[test]
    fn closed_lyric_timer_only_arms_while_closed_visible_and_playing() {
        let live = Live {
            app: String::new(),
            art: None,
            color: Rgba(0xFF, 0xFF, 0xFF, 0xFF),
            playing: true,
            title: "Song".into(),
            artist: "Artist".into(),
            has_lyrics: true,
            lyric: Some("Line".into()),
            next_lyric_ms: Some(1_800),
        };
        assert_eq!(closed_lyric_delay(SizeClass::Music, false, Presence::Slim, Some(&live)), Some(1_800));
        assert_eq!(closed_lyric_delay(SizeClass::Music, false, Presence::FullscreenClock, Some(&live)), None);
        assert_eq!(closed_lyric_delay(SizeClass::Music, false, Presence::Normal, Some(&live)), Some(1_800));
        assert_eq!(closed_lyric_delay(SizeClass::Expanded, false, Presence::Normal, Some(&live)), None);
        assert_eq!(closed_lyric_delay(SizeClass::Collapsed, false, Presence::Normal, Some(&live)), None);
        assert_eq!(closed_lyric_delay(SizeClass::Slim, false, Presence::Slim, Some(&live)), None);
        assert_eq!(closed_lyric_delay(SizeClass::Music, true, Presence::Normal, Some(&live)), None);
        assert_eq!(closed_lyric_delay(SizeClass::Music, false, Presence::Hidden, Some(&live)), None);
        let paused = Live { playing: false, ..live };
        assert_eq!(closed_lyric_delay(SizeClass::Music, false, Presence::Normal, Some(&paused)), None);
    }

    #[test]
    fn a_long_clock_shrinks_to_fit_then_lets_the_day_go() {
        // Fits: as it is.
        assert_eq!(idle_fit(150.0, 50.0, 40.0, 14.0), (1.0, true));
        // A little too long (Spanish "06:43 p. m." and "sab. 12 dic.", #47): smaller.
        let (k, day) = idle_fit(150.0, 70.0, 62.0, 14.0);
        assert!(day && k < 1.0 && k >= IDLE_MIN_SCALE);
        assert!((70.0 + IDLE_GAP + 62.0 + 14.0) * k <= 150.0 - 2.0 * IDLE_PAD + 0.01);
        // Far too long: the day goes, the time and dot stay whole.
        assert_eq!(idle_fit(150.0, 70.0, 140.0, 14.0), (1.0, false));
        // Scaled clock (#62) uses scaled gap and padding, and still drops a very long day.
        assert_eq!(idle_fit_scaled(222.0, 75.0, 60.0, 0.0, IDLE_GAP * 1.5, IDLE_PAD * 1.5), (1.0, true));
        assert_eq!(idle_fit_scaled(222.0, 90.0, 180.0, 14.0, IDLE_GAP * 1.5, IDLE_PAD * 1.5), (1.0, false));
        // Only the time is wanted: no room is kept for a day.
        assert_eq!(idle_fit(150.0, 70.0, 0.0, 14.0), (1.0, false));
    }
    #[test]
    fn the_thin_line_takes_the_music_colour_only_when_asked() {
        let song = Rgba(0xE0, 0xE0, 0xE0, 0xFF);
        assert_eq!(slim_glow(Some(song), true), Some(Rgba(0xE0, 0xE0, 0xE0, 0xCC)));
        assert_eq!(slim_glow(Some(song), false), None, "off: the line keeps the island's own colour");
        assert_eq!(slim_glow(None, true), None, "nothing playing");
    }

    const MIC_ON: Rgba = Rgba(0xFF, 0x9F, 0x0A, 0xFF);

    fn sign(glyph: char) -> StripIndicator {
        StripIndicator { glyph, color: MIC_ON, badge: None }
    }

    fn unread(n: &str) -> StripIndicator {
        StripIndicator { badge: Some(n.into()), ..sign('u') }
    }

    #[test]
    fn camera_and_microphone_come_before_what_is_unread() {
        let both = InUse { microphone: vec!["Chat".into()], camera: vec!["Chat".into()] };
        let glyphs = |s: Vec<StripIndicator>| s.iter().map(|s| s.glyph).collect::<Vec<_>>();
        assert!(in_use_signs(&InUse::default(), &Theme::default()).is_empty());
        let t = Theme::default();
        let in_use_signs = |now: &InUse| in_use_signs(now, &t);
        assert_eq!(glyphs(in_use_signs(&InUse { camera: vec![], ..both.clone() })), [GLYPH_MIC]);
        let tabs = vec![(PanelId::Ai, sign('a')), (PanelId::Calendar, sign('b')), (PanelId::Notifications, unread("3"))];
        assert_eq!(glyphs(signs_in_order(in_use_signs(&both), tabs.clone())), [GLYPH_CAMERA, GLYPH_MIC, 'u', 'a'], "no more than fit");
        assert_eq!(glyphs(signs_in_order(vec![], tabs)), ['u', 'a', 'b']);
    }

    #[test]
    fn a_login_code_is_said_before_the_next_event() {
        let line = |title: &str| ClosedLine { glyph: 'x', title: title.into(), detail: String::new(), color: None };
        let all = || [(PanelId::Ai, line("agent")), (PanelId::Calendar, line("event")), (PanelId::Notifications, line("code"))].into_iter();
        let said = |l: Option<ClosedLine>| l.map(|l| l.title);
        assert_eq!(said(first_line(all())).as_deref(), Some("code"));
        assert_eq!(said(first_line(all().take(2))).as_deref(), Some("event"));
        assert_eq!(said(first_line(all().take(1))).as_deref(), Some("agent"));
        assert!(first_line(all().take(0)).is_none());
    }

    #[test]
    fn a_running_timer_shows_beside_the_music_with_and_without_the_clock() {
        // The wide island has a place for it, so the song keeps its own.
        assert_eq!(live_middle(SizeClass::Music, clock_beside_music(SizeClass::Music, true, true)), LiveMiddle::Title);
        assert_eq!(live_middle(SizeClass::Music, clock_beside_music(SizeClass::Music, true, false)), LiveMiddle::TitleAndClock);
        assert_eq!(live_middle(SizeClass::Collapsed, clock_beside_music(SizeClass::Collapsed, false, true)), LiveMiddle::Clock);
        assert_eq!(live_middle(SizeClass::Collapsed, clock_beside_music(SizeClass::Collapsed, false, false)), LiveMiddle::Empty);
    }

    #[test]
    fn it_is_only_drawn_again_with_the_time_when_that_shows() {
        let moves = |size, live, clock, counting, events| moves_with_time(size, live, clock, counting, events);
        assert!(moves(SizeClass::Idle, false, false, false, false));
        assert!(moves(SizeClass::Music, false, false, false, false), "the next event");
        assert!(!moves(SizeClass::Music, true, false, false, true), "a song without the clock costs nothing");
        assert!(moves(SizeClass::Music, true, false, true, false) && moves(SizeClass::Collapsed, true, true, false, false));
        assert!(!moves(SizeClass::Collapsed, false, true, true, false) && moves(SizeClass::Collapsed, false, false, false, true));
        assert!(!moves(SizeClass::Slim, false, true, true, true) && !moves(SizeClass::Expanded, true, true, true, true));
    }

    /// Nothing at all goes on.
    fn nothing() -> Closed {
        Closed { live: None, clock_on: false, date: ClockDate::Day, timer: None, line: None, agents: None, greeting: None, glance: None, signs: Vec::new(), scale: 1.0, glow: None, moves: true }
    }

    fn count(left_s: u64, total_s: u64) -> Option<Count> {
        Some(Count { left: left_s * 1000, total: total_s * 1000, focus: false, paused: false })
    }

    fn event(title: &str) -> Option<ClosedLine> {
        Some(ClosedLine { glyph: '\u{E787}', title: title.into(), detail: "in 25 min".into(), color: Some(MIC_ON) })
    }

    /// Every letter half as wide as it is high.
    fn plain(s: &str, size: f32, _: u16) -> f32 {
        s.chars().count() as f32 * size / 2.0
    }

    fn how_wide(size: SizeClass, h: f32, c: &Closed) -> f32 {
        wide(&plain, h, size, c, 0.0).unwrap()
    }

    #[test]
    fn the_first_there_is_to_say_is_said() {
        assert_eq!(about(true, false, true, true, true), About::Song);
        assert_eq!(about(false, true, true, true, true), About::Line, "a code, or the next event");
        assert_eq!(about(false, true, false, true, true), About::Timer);
        assert_eq!(about(false, true, false, false, true), About::Agents);
        assert_eq!((about(false, true, false, false, false), about(false, false, false, false, false)), (About::Song, About::Nothing));
    }

    #[test]
    fn the_pill_is_as_wide_as_the_song_but_within_bounds() {
        let song = |title: &str| Closed { live: Some(Live { title: title.into(), artist: "A".into(), ..song(None) }), ..nothing() };
        let w = |title: &str| how_wide(SizeClass::Music, 46.0, &song(title));
        // Smooth's own numbers: 104 beside the words, which get 60 to 210.
        assert_eq!((w("Hi"), w(&"x".repeat(100))), (104.0 + 60.0, 104.0 + 210.0));
        assert_eq!(w(&"x".repeat(20)), 104.0 + 131.0);
        // Low, the artist stands beside the title.
        assert!(how_wide(SizeClass::Music, LOW_H, &song(&"x".repeat(20))) > how_wide(SizeClass::Music, LOW_H, &song(&"x".repeat(16))));
        // A line of the lyrics comes every few seconds: it stays as it is then.
        let mut sung = song("Hi");
        sung.live.as_mut().unwrap().has_lyrics = true;
        assert_eq!(wide(&plain, 46.0, SizeClass::Music, &sung, 0.0), None);
        // Made larger in the settings, it never gets smaller than that.
        assert_eq!(wide(&plain, 46.0, SizeClass::Music, &song("Hi"), 60.0), Some(crate::config::CLOSED_W + 60.0));
    }

    #[test]
    fn digits_never_move_the_island() {
        for size in [SizeClass::Music, SizeClass::Idle] {
            let with = |left| Closed { timer: count(left, 3600), ..nothing() };
            assert_eq!(how_wide(size, 46.0, &with(3599)), how_wide(size, 46.0, &with(7)), "{size:?}");
        }
        let beside = |left| Closed { live: Some(song(None)), timer: count(left, 1500), ..nothing() };
        let one = how_wide(SizeClass::Music, 46.0, &beside(1200));
        assert_eq!(one, how_wide(SizeClass::Music, 46.0, &beside(59)));
        assert!(one > how_wide(SizeClass::Music, 46.0, &Closed { live: Some(song(None)), ..nothing() }) + SMALL_RING);
        assert_eq!(like_time("1:59 PM"), "0:00 PM");
    }

    #[test]
    fn a_long_event_is_cut_and_a_greeting_is_said_whole() {
        let line = |title: &str| how_wide(SizeClass::Music, 46.0, &Closed { line: event(title), ..nothing() });
        assert_eq!(line(&"x".repeat(100)), line(&"x".repeat(200)));
        assert!(line("Dentist") < line("The dentist"));
        let hello = |s: &str| how_wide(SizeClass::Idle, 40.0, &Closed { greeting: Some(s.into()), ..nothing() });
        assert_eq!(hello(&"x".repeat(20)), 55.0 + 136.0, "Smooth's own numbers");
    }

    #[test]
    fn what_was_measured_is_what_is_drawn() {
        let theme = Theme::default();
        let states = [
            Closed { timer: count(90, 1500), signs: vec![sign(GLYPH_MIC), unread("9+")], ..nothing() },
            Closed { line: event("Dentist"), timer: count(90, 1500), signs: vec![unread("3")], ..nothing() },
            Closed { agents: Some(Waits { title: "Payment page".into(), what: "Waiting for your answer", several: 1 }), ..nothing() },
            Closed { agents: Some(Waits { title: "Payment page".into(), what: "Waiting for your answer", several: 3 }), ..nothing() },
        ];
        crate::ui::painter::shot::take("closed-measured", 400, 46, |p| {
            for c in &states {
                let want = wide(&|s, size, weight| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() }), 46.0, SizeClass::Music, c, 0.0).unwrap();
                let mut row = Row::Draw { p, x: 0.0, at: RectF { x: 0.0, y: 0.0, w: 400.0, h: 46.0 } };
                says(&mut row, c, &theme, &mut Vec::new());
                assert!((row.x() - want).abs() < 0.01);
            }
        });
    }

    #[test]
    fn a_running_timer_can_be_paused_on_the_closed_island() {
        let c = Closed { timer: count(90, 1500), ..nothing() };
        crate::ui::painter::shot::take("closed-pause", 260, 46, |p| {
            let mut hits = Vec::new();
            draw(p, RectF { x: 0.0, y: 0.0, w: 260.0, h: 46.0 }, SizeClass::Music, &c, &mut hits);
            assert_eq!(hits.iter().map(|h| h.action.clone()).collect::<Vec<_>>(), [Action::Widget(WidgetAction::PauseOrGoOn)]);
            assert!(hits[0].rect.x > 130.0 && hits[0].rect.x + PAUSE < 260.0);
        });
    }

    #[test]
    fn the_music_gives_way_to_the_signs_and_the_timer() {
        let theme = Config::default().active_theme().clone();
        let full = RectF { x: 0.0, y: 0.0, w: 350.0, h: 46.0 };
        crate::ui::painter::shot::take("closed-signs", 350, 46, |p| {
            let left = |p: &mut Painter, c: &Closed| make_room(p, full, c, &theme).w;
            assert_eq!(left(p, &nothing()), full.w, "nothing to give way to");
            let one = left(p, &Closed { signs: vec![sign(GLYPH_MIC)], ..nothing() });
            assert_eq!(one, full.w - SIGN - LINE_GAP);
            let more = left(p, &Closed { signs: vec![sign(GLYPH_MIC)], timer: count(1499, 1500), ..nothing() });
            assert!(more < one && live_title_area(RectF { w: more, ..full }).w > 120.0, "and a title still fits");
        });
    }

    /// Everything the closed island can say, each as wide as it is, one below the
    /// other: `NP_THEME`, `NP_GLASS`, `NP_LANG`.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_closed_says() {
        use crate::home::shots;
        shots::words();
        let t = shots::theme();
        let line = |glyph, title: &str, detail: &str, color: Rgba| Some(ClosedLine { glyph, title: title.into(), detail: detail.into(), color: Some(color) });
        let mic_and_unread = || vec![StripIndicator { color: t.warn(), ..sign(GLYPH_MIC) }, unread("3")];
        let hello = |name: &str| Some(format!("{}, {name}", tr("Good afternoon")));
        let ms = |m: u64, s: u64| (m * 60 + s) * 1000;
        let timer = |left, focus, paused| Some(Count { left, total: ms(25, 0), focus, paused });
        let waits = |several| Some(Waits { title: "Payment page".into(), what: k!("Waiting for your answer"), several });
        let sung = |title: &str, artist: &str, playing| Some(Live { title: title.into(), artist: artist.into(), playing, color: Rgba(0xFA, 0x8C, 0x78, 0xFF), ..song(None) });
        let long = "The Long and Winding Story of a Lighthouse Keeper";
        let all: Vec<(SizeClass, f32, Closed)> = vec![
            (SizeClass::Idle, 40.0, Closed { greeting: hello("Ada"), ..nothing() }),
            (SizeClass::Idle, 40.0, Closed { greeting: hello("Ada"), signs: mic_and_unread(), glance: Some(Glance { sky: crate::widgets::sky::Sky::Partly, is_day: true, text: "12°".into() }), ..nothing() }),
            (SizeClass::Idle, 40.0, Closed { signs: mic_and_unread(), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { live: sung("Northern Lights", "The Quiet Hours", true), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { live: sung("Northern Lights", "The Quiet Hours", false), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { live: sung(long, "The Quiet Hours", true), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { live: sung("Northern Lights", "The Quiet Hours", true), timer: timer(ms(17, 30), true, false), signs: mic_and_unread(), ..nothing() }),
            (SizeClass::Music, LOW_H, Closed { live: sung("Northern Lights", "The Quiet Hours", true), ..nothing() }),
            (SizeClass::Music, LOW_H, Closed { live: sung(long, "The Quiet Hours", true), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { live: sung("Northern Lights", "The Quiet Hours", true), clock_on: true, ..nothing() }),
            (SizeClass::Music, 46.0, Closed { timer: timer(ms(17, 30), false, false), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { timer: timer(ms(17, 30), true, false), signs: mic_and_unread(), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { timer: timer(ms(4, 2), false, true), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { line: line('\u{E8D7}', "482 913", "Bank", t.accent), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { line: line('\u{E787}', "Dentist", &trf("in {} min", &[&25]), t.accent), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { line: line('\u{E787}', "A meeting with a name that is much longer than the island", &trf("in {} min", &[&5]), t.accent), timer: timer(ms(17, 30), false, false), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { agents: waits(1), ..nothing() }),
            (SizeClass::Music, 46.0, Closed { agents: waits(3), ..nothing() }),
        ];
        const STEP: f32 = 58.0;
        shots::take("closed-says", (520.0, 12.0 + all.len() as f32 * STEP), |p| {
            for (i, (size, h, c)) in all.iter().enumerate() {
                let w = wide(&|s, size, weight| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() }), *h, *size, c, 0.0).unwrap();
                let (x, y) = (((520.0 - w) / 2.0).round(), 12.0 + i as f32 * STEP);
                let full = RectF { x: 0.0, y: 0.0, w, h: *h };
                // The cover is a picture, whatever song it is.
                let art = c.live.is_some().then(|| crate::ui::painter::shot::landscape(p, 96, 96, 0));
                let c = Closed { live: c.live.as_ref().map(|l| Live { art, title: l.title.clone(), artist: l.artist.clone(), app: String::new(), lyric: None, ..*l }), signs: c.signs.clone(), line: c.line.clone(), agents: c.agents.clone(), greeting: c.greeting.clone(), glance: c.glance.clone(), ..*c };
                shots::glass(p, RectF { x, y, ..full }, h / 2.0);
                p.moved(1.0, (x, y), |p| {
                    let passing = draw(p, full, *size, &c, &mut Vec::new());
                    if let Some(l) = &passing {
                        p.push_clip(l.rect);
                        p.moved(1.0, (l.rect.x, l.rect.y), |p| l.draw(p, &l.lap()));
                        p.pop_clip();
                    }
                    let Some(l) = &c.live else { return };
                    // The bars, as loud as in the middle of a song, or at rest.
                    let r = live_bars(full);
                    let ink = super::super::song::bar_colour(l, t, true);
                    let (bar, at) = crate::render::play::bars_in(r.w);
                    for (x, level) in at.into_iter().zip([0.62, 0.95, 0.5, 0.74, 0.28]) {
                        let tall = crate::render::play::bar_height(if l.playing { level } else { 0.0 }, bar, r.h);
                        p.round_rect(RectF { x: r.x + x, y: r.y + (r.h - tall) / 2.0, w: bar, h: tall }, bar / 2.0, ink);
                    }
                });
            }
        });
    }
}
