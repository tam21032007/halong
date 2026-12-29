//! The Music tab: the song as a card (`card`), here with volume, lyrics and the
//! other players, on Home without them; and the song on the closed island.

use crate::i18n::tr;
use std::collections::VecDeque;
use std::sync::Arc;

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::SystemInformation::GetTickCount64;

use super::lyrics::{LyricLine, TrackQuery, current_line, fetch};
use super::session::MusicService;
use super::timeline::{estimate_position, steady_position};
use super::{MediaSnapshot, MusicAction, card, empty};
use crate::config::{Rgba, Theme};
use crate::controls::audio::{AppVolume, Audio};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectF;
use crate::log;
use crate::panels::{AtHome, Ctx, HomePart, Live, Panel, PanelId};
use crate::render::image::decode_art;
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;

/// Decoded art size (px); big enough for the tab at 200 % scaling.
const ART_DECODE_PX: u32 = 256;
/// A song that was paused so long ago has gone from the closed island (ms): a
/// forgotten page in a browser would stand there all day.
const PAUSED_MS: u64 = 10 * 60_000;
const NO_LYRICS: &str = k!("No lyrics for this track");
/// Shortest one-shot wait before the closed island redraws for the next lyric line.
const MIN_LYRIC_DELAY_MS: u32 = 150;

/// Current non-empty synced lyric line and delay (ms) until the next line timestamp.
pub fn live_lyric(lines: &[LyricLine], pos_ms: u64) -> (Option<String>, Option<u32>) {
    if lines.is_empty() {
        return (None, None);
    }
    let (lyric, search_from) = match current_line(lines, pos_ms) {
        Some(i) => {
            let text = lines[i].text.trim();
            ((!text.is_empty()).then(|| text.to_string()), i + 1)
        }
        None => (None, 0),
    };
    let next_ms = lines[search_from..]
        .iter()
        .find(|l| u64::from(l.at_ms) > pos_ms)
        .map(|next| {
            u64::from(next.at_ms)
                .saturating_sub(pos_ms)
                .clamp(u64::from(MIN_LYRIC_DELAY_MS), u64::from(u32::MAX)) as u32
        });
    (lyric, next_ms)
}

/// The note shown in place of lyrics once a lookup found none.
fn lyric_note(on: bool, lines: Option<&Vec<LyricLine>>) -> Option<&'static str> {
    (on && lines.is_some_and(|l| l.is_empty())).then_some(NO_LYRICS)
}
/// Optimistic local change after a button press, so the panel reacts
/// before the app reports back; the next snapshot replaces it.
fn local_update(s: &mut MediaSnapshot, a: MusicAction, now: u64) {
    match a {
        MusicAction::PlayPause => {
            s.position_ms = estimate_position(s, now);
            s.updated_at_ms = now;
            s.playing = !s.playing;
        }
        MusicAction::Seek(f) => {
            s.position_ms = (f.clamp(0.0, 1.0) as f64 * s.duration_ms as f64) as u64;
            s.updated_at_ms = now;
        }
        MusicAction::Next | MusicAction::Prev => {
            s.position_ms = 0;
            s.updated_at_ms = now;
        }
        MusicAction::Switch => {}
    }
}

/// Lyrics kept for this many recent tracks.
const LYRICS_CACHE: usize = 20;

type TrackKey = (String, String);

pub fn fmt_time(ms: u64) -> String {
    let s = ms / 1000;
    let (h, m, s) = (s / 3600, (s / 60) % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// A short name for the app behind a media session (its AppUserModelID).
pub fn app_name(app_id: &str) -> String {
    let lower = app_id.to_ascii_lowercase();
    let known = [
        ("spotify", "Spotify"),
        ("chrome", "Chrome"),
        ("msedge", "Edge"),
        ("opera", "Opera"),
        ("brave", "Brave"),
        ("vivaldi", "Vivaldi"),
        ("308046b0af4a39cb", "Firefox"),
        ("firefox", "Firefox"),
        ("zunemusic", "Media Player"),
        ("applemusic", "Apple Music"),
        ("youtube", "YouTube"),
    ];
    if let Some((_, name)) = known.iter().find(|(k, _)| lower.contains(k)) {
        return (*name).to_string();
    }
    let last = app_id.rsplit(['!', '\\', '/']).next().unwrap_or(app_id);
    let stem = last.strip_suffix(".exe").or_else(|| last.strip_suffix(".EXE")).unwrap_or(last);
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c.flat_map(|ch| ch.to_lowercase())).collect(),
        None => String::new(),
    }
}

/// The audio row of the player behind a media session, matched by program
/// name: the session's AppUserModelID names it ("Spotify.exe", "Chrome",
/// "SpotifyAB.SpotifyMusic_...!Spotify"), while a row's key is its exe path.
/// None when nothing matches, and the caller keeps the master volume.
/// While music plays, a player that isn't heard itself is skipped: its sound
/// comes from another program of its own. One it started itself (`started`)
/// takes its place while it is heard, and keeps it through a silent moment or
/// a pause (`last`: the row before); or else only the main volume reaches it
/// (#236).
fn player_row<'a>(apps: &'a [AppVolume], app_id: &str, playing: bool, last: Option<&str>, started: &dyn Fn(&AppVolume, &AppVolume) -> bool) -> Option<&'a AppVolume> {
    let id = app_id.to_ascii_lowercase();
    // Firefox publishes a hash of its install path instead of its name.
    let id = if id == "308046b0af4a39cb" { "firefox".to_string() } else { id };
    let tokens: Vec<&str> = id.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty()).collect();
    let named = |a: &&AppVolume| {
        let exe = a.key.rsplit(['\\', '/']).next().unwrap_or(&a.key).to_ascii_lowercase();
        let stem = exe.strip_suffix(".exe").unwrap_or(&exe);
        !stem.is_empty() && tokens.iter().any(|t| *t == stem || (stem.len() >= 4 && t.starts_with(stem)))
    };
    let own = apps.iter().filter(|a| a.active || !playing).find(named);
    if own.is_some_and(|a| a.peak > 0.0) {
        return own;
    }
    // Its stream may run and still be silent, as Spotifast's does.
    let player = apps.iter().find(named)?;
    let sounds = |a: &AppVolume| (playing && a.active && a.peak > 0.0) || last == Some(a.key.as_str());
    apps.iter().find(|a| a.key != player.key && sounds(a) && started(player, a)).or(own)
}

/// Whether a program of `player`'s started one of `helper`'s, itself or
/// through another. `all`: the running programs, with their parents.
fn started_by(all: &[(u32, u32, String)], player: &AppVolume, helper: &AppVolume) -> bool {
    helper.pids.iter().any(|pid| descends(*pid, &player.pids, &|p| all.iter().find(|(id, ..)| *id == p).map(|(_, parent, _)| *parent)))
}

/// Whether one of `from` is `pid`'s parent, or its parent's, a few steps up.
fn descends(pid: u32, from: &[u32], parent: &dyn Fn(u32) -> Option<u32>) -> bool {
    const STEPS: usize = 4;
    std::iter::successors(parent(pid), |p| parent(*p)).take(STEPS).any(|p| from.contains(&p))
}

/// How often the program that makes the sound is looked for (ms).
const LOOK_AGAIN_MS: u64 = 1000;

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub struct MusicPanel {
    svc: MusicService,
    snap: Option<MediaSnapshot>,
    art_src: Option<Arc<Vec<u8>>>,
    art: Option<ID2D1Bitmap1>,
    art_accent: Option<Rgba>,
    /// Seek fraction while the user drags the bar.
    drag: Option<f32>,
    lyrics_on: bool,
    closed_lyrics_on: bool,
    pin_closed_lyrics: bool,
    /// Recent tracks' lyrics (empty = looked up, none found).
    lyrics: VecDeque<(TrackKey, Vec<LyricLine>)>,
    lyrics_pending: Option<TrackKey>,
    /// Since when the song is paused.
    paused_at: Option<u64>,
    /// Its colour may be the cover's (`[music] cover_colour`).
    cover_colour: bool,
    /// The position last shown, for the track it belongs to.
    shown_pos: Option<(TrackKey, u64)>,
    /// The volume row's level and mute: the player's own when its audio
    /// session is found (`volume_key` is then its exe path), else the
    /// speakers' master volume.
    audio: Option<Audio>,
    volume: Option<(f32, bool)>,
    volume_key: Option<String>,
    /// Music plays and the row's program isn't heard: as a song starts nobody
    /// is yet, so it is looked at again (`looked`: when it was).
    unheard: bool,
    looked: u64,
    volume_bar: Option<RectF>,
    over_volume: bool,
    /// The tab itself is open, not only its card on Home.
    open: bool,
    /// For while nothing plays.
    last: Option<empty::Last>,
    places: Vec<empty::Place>,
    brands: Brands,
}

impl MusicPanel {
    pub fn new(tx: EventSender) -> Self {
        MusicPanel {
            svc: MusicService::start(tx),
            snap: None,
            art_src: None,
            art: None,
            art_accent: None,
            drag: None,
            lyrics_on: false,
            closed_lyrics_on: false,
            pin_closed_lyrics: false,
            lyrics: VecDeque::new(),
            lyrics_pending: None,
            paused_at: None,
            cover_colour: true,
            shown_pos: None,
            audio: None,
            volume: None,
            volume_key: None,
            unheard: false,
            looked: 0,
            volume_bar: None,
            over_volume: false,
            open: false,
            last: None,
            places: Vec::new(),
            brands: Brands::default(),
        }
    }

    /// With a song made up in it. Its cover comes with the first drawing.
    #[cfg(test)]
    pub fn for_picture() -> Self {
        let (tx, _rx) = EventSender::new(Default::default());
        let mut m = MusicPanel::new(tx);
        m.snap = Some(MediaSnapshot { app_id: "Spotify.exe".into(), title: "Evening over the hills".into(), artist: "The Paper Lanterns".into(), playing: true, position_ms: 83_000, duration_ms: 214_000, updated_at_ms: now_ms(), rate: 1.0, players: 2, ..MediaSnapshot::default() });
        m.art_accent = Some(Rgba(0xFF, 0xA8, 0x8C, 0xFF));
        m
    }

    /// Re-reads the default speaker (it may have changed) and the volume
    /// row: the followed player's own level when its session is found, so
    /// the slider moves that player and not everything; else the master.
    fn refresh_volume(&mut self) {
        self.audio = Audio::new().ok();
        self.looked = now_ms();
        let last = self.volume_key.take();
        self.volume = self.audio.as_ref().and_then(Audio::volume);
        let row = match (&self.audio, &self.snap) {
            (Some(audio), Some(snap)) => {
                // Read once, and only for a player that is silent itself.
                let all = std::cell::OnceCell::new();
                let started = |p: &AppVolume, h: &AppVolume| started_by(all.get_or_init(crate::tools::office::processes), p, h);
                player_row(&audio.apps(), &snap.app_id, snap.playing, last.as_deref(), &started).map(|r| (r.level, r.muted, r.key.clone(), r.peak))
            }
            _ => None,
        };
        let playing = self.snap.as_ref().is_some_and(|s| s.playing);
        self.unheard = playing && row.as_ref().is_none_or(|(.., peak)| *peak <= 0.0);
        if let Some((level, muted, key, _)) = row {
            self.volume = Some((level, muted));
            self.volume_key = Some(key);
        }
    }

    /// Looks for the program that makes the sound once more, while none was
    /// found that does (#236).
    fn look_again(&mut self) {
        if self.unheard && now_ms().saturating_sub(self.looked) >= LOOK_AGAIN_MS {
            self.refresh_volume();
        }
    }

    fn apply_volume(&mut self, f: f32) {
        self.look_again();
        let f = f.clamp(0.0, 1.0);
        if let Some(a) = &self.audio {
            let done = match &self.volume_key {
                Some(key) => a.set_app_volume(key, f),
                None => a.set_volume(f),
            };
            if let Err(e) = done {
                log::debug(&format!("music volume: {e}"));
            }
        }
        if let Some(v) = &mut self.volume {
            v.0 = f;
            if f > 0.0 {
                v.1 = false;
            }
        }
    }

    fn lines_for(&self, key: &TrackKey) -> Option<&Vec<LyricLine>> {
        self.lyrics.iter().find(|(k, _)| k == key).map(|(_, l)| l)
    }

    /// Asks LRCLIB once per track, only when lyrics are turned on.
    fn maybe_fetch_lyrics(&mut self, ctx: &Ctx) {
        self.lyrics_on = ctx.cfg.music.lyrics;
        self.closed_lyrics_on = ctx.cfg.music.closed_lyrics;
        self.pin_closed_lyrics = ctx.cfg.music.pin_closed_lyrics;
        let Some(s) = &self.snap else { return };
        if !self.lyrics_on || s.title.is_empty() {
            return;
        }
        let key = (s.title.clone(), s.artist.clone());
        if self.lines_for(&key).is_some() || self.lyrics_pending.as_ref() == Some(&key) {
            return;
        }
        self.lyrics_pending = Some(key.clone());
        fetch(ctx.tx.clone(), TrackQuery { key, album: s.album.clone(), duration_ms: s.duration_ms });
    }

    /// The current and next lyric lines, when lyrics are on and known.
    fn lyric_pair(&self, s: &MediaSnapshot, pos_ms: u64) -> Option<(String, String)> {
        if !self.lyrics_on {
            return None;
        }
        let lines = self.lines_for(&(s.title.clone(), s.artist.clone()))?;
        let i = current_line(lines, pos_ms)?;
        let next = lines.get(i + 1).map(|l| l.text.clone()).unwrap_or_default();
        Some((lines[i].text.clone(), next))
    }

    /// What the card and its line are in: the cover's colour, so that it reads on
    /// this glass, or the accent.
    fn colour(&self, theme: &Theme) -> Rgba {
        self.art_accent.filter(|_| self.cover_colour).map_or(theme.accent, |c| crate::config::accent::readable_on(c, theme.tint))
    }

    /// Follows the settings.
    fn follow(&mut self, ctx: &Ctx) {
        self.cover_colour = ctx.cfg.music.cover_colour;
        self.maybe_fetch_lyrics(ctx);
    }

    /// Where the song is now, and how far that is (0 to 1): under the hand while
    /// the line is dragged.
    fn place(&mut self, s: &MediaSnapshot) -> (u64, f32) {
        let key = (s.title.clone(), s.artist.clone());
        let last = self.shown_pos.as_ref().filter(|(k, _)| *k == key).map(|(_, p)| *p);
        let pos = steady_position(last, estimate_position(s, now_ms()), s.playing);
        self.shown_pos = Some((key, pos));
        match (self.drag, s.duration_ms) {
            (_, 0) => (pos, 0.0),
            (Some(f), d) => ((f64::from(f.clamp(0.0, 1.0)) * d as f64) as u64, f),
            (None, d) => (pos, (pos as f64 / d as f64) as f32),
        }
    }

    /// Notes when the song was paused.
    fn note_pause(&mut self) {
        match &self.snap {
            Some(s) if !s.playing => {
                self.paused_at.get_or_insert(now_ms());
            }
            _ => self.paused_at = None,
        }
    }

    fn update_art(&mut self, ctx: &Ctx) {
        let src = self.snap.as_ref().and_then(|s| s.art.clone());
        let same = match (&src, &self.art_src) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.art = None;
        self.art_accent = None;
        if let Some(bytes) = &src {
            match decode_art(ctx.dev, bytes, ART_DECODE_PX) {
                Ok(a) => {
                    self.art = Some(a.bitmap);
                    self.art_accent = a.accent;
                }
                Err(e) => log::debug(&format!("album art decode failed: {e}")),
            }
        }
        self.art_src = src;
    }

    /// Optimistic local update so buttons feel instant; the next snapshot
    /// from the session replaces it.
    fn apply_local(&mut self, a: MusicAction) {
        let now = now_ms();
        if let Some(s) = &mut self.snap {
            local_update(s, a, now);
        }
        self.note_pause();
        // A seek or track change is a real jump: don't hold the old time.
        self.shown_pos = None;
    }
}

impl Panel for MusicPanel {
    fn id(&self) -> PanelId {
        PanelId::Music
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.open = true;
        self.follow(ctx);
        if self.snap.is_none() {
            self.places = empty::places(ctx.dev, &ctx.cfg.music.player, ctx.cfg.taskbar.pinned.as_deref().unwrap_or_default(), ctx.cfg.music.icons_only);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.open = false;
        self.drag = None;
        self.volume_bar = None;
        self.over_volume = false;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.volume_bar = None;
        let Some(s) = self.snap.clone() else {
            self.over_volume = false;
            return empty::draw(p, area, self.last.as_ref(), &self.places, &mut self.brands, hits);
        };
        self.look_again();
        let (at_ms, part) = self.place(&s);
        let key = (s.title.clone(), s.artist.clone());
        let lyric = self.lyric_pair(&s, at_ms);
        let note = lyric_note(self.lyrics_on, self.lines_for(&key));
        let app = app_name(&s.app_id);
        let more = card::More {
            app: &app,
            opens: crate::taskbar::pins::valid_app_id(&s.app_id),
            volume: self.volume,
            pin: (self.lyrics_on && self.closed_lyrics_on).then_some(self.pin_closed_lyrics),
            lyrics: lyric.as_ref().map(|(now, next)| (now.as_str(), next.as_str())).or(note.map(|n| (tr(n), ""))),
        };
        let song = card::Song { s: &s, art: self.art.as_ref(), colour: self.colour(p.theme), part, at_ms };
        self.volume_bar = card::draw_tab(p, area, &song, &more, hits);
    }

    fn home_height(&self, _part: HomePart, _width: f32) -> f32 {
        if self.snap.is_some() { card::HEIGHT } else { 0.0 }
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        let Some(s) = self.snap.clone() else { return };
        #[cfg(test)]
        if self.art.is_none() {
            self.art = Some(crate::ui::painter::shot::landscape(p, 192, 192, 0));
        }
        let (at_ms, part) = self.place(&s);
        let song = card::Song { s: &s, art: self.art.as_ref(), colour: self.colour(p.theme), part, at_ms };
        card::draw(p, area, &song, &app_name(&s.app_id), hits);
    }

    /// There is nothing of it on Home while nothing plays, so where something could
    /// be started isn't looked up for that: it takes a while.
    fn on_home(&mut self, how: AtHome, ctx: &mut Ctx) {
        match how {
            AtHome::Seen => self.follow(ctx),
            AtHome::Gone => self.on_close(ctx),
            AtHome::Counted => {}
        }
    }

    fn home_tick(&self) -> Option<u32> {
        self.tick_ms()
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        match a {
            Action::Listen(i) => {
                if let Some(place) = self.places.get(*i) {
                    crate::controls::system::open(&place.target);
                    ctx.tx.send(AppEvent::CloseIsland);
                }
                false
            }
            Action::TogglePinLyrics => {
                let pinned = !self.pin_closed_lyrics;
                let value = if pinned { "true" } else { "false" };
                if let Err(e) = crate::settings::edit::save_key("music", "pin_closed_lyrics", value) {
                    log::debug(&format!("pin lyrics: {e}"));
                    return false;
                }
                self.pin_closed_lyrics = pinned;
                crate::settings::window::reread();
                ctx.tx.send(AppEvent::ConfigChanged);
                true
            }
            Action::OpenPlayer => {
                if let Some(s) = &self.snap {
                    // Checked and opened as a shell item, never as a command line.
                    crate::search::running::go_to(&s.app_id, &app_name(&s.app_id));
                    ctx.tx.send(AppEvent::CloseIsland);
                }
                false
            }
            Action::Music(m) => {
                self.drag = None;
                self.svc.act(*m);
                self.apply_local(*m);
                true
            }
            Action::SeekPreview(f) => {
                self.drag = Some(f.clamp(0.0, 1.0));
                true
            }
            Action::SetVolume(f) => {
                self.apply_volume(*f);
                true
            }
            Action::ToggleMute => {
                if let (Some(a), Some(v)) = (&self.audio, &mut self.volume) {
                    let m = !v.1;
                    let done = match &self.volume_key {
                        Some(key) => a.set_app_mute(key, m),
                        None => a.set_speaker_mute(m),
                    };
                    match done {
                        Ok(()) => v.1 = m,
                        Err(e) => log::debug(&format!("music mute: {e}")),
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::Media(snap) => {
                let before = std::mem::replace(&mut self.snap, snap.clone());
                if let (Some(s), None) = (before, snap) {
                    self.last = Some(empty::Last { title: s.title, artist: s.artist, art: self.art.clone() });
                    if self.open {
                        self.places = empty::places(ctx.dev, &ctx.cfg.music.player, ctx.cfg.taskbar.pinned.as_deref().unwrap_or_default(), ctx.cfg.music.icons_only);
                    }
                }
                self.note_pause();
                self.update_art(ctx);
                self.follow(ctx);
                self.refresh_volume();
                true
            }
            AppEvent::Volume { level, muted, .. } => {
                // The master volume moved; the row shows the player's own
                // level when it has one, and that did not change.
                if self.volume_key.is_some() {
                    false
                } else {
                    self.volume = Some((*level, *muted));
                    self.snap.is_some()
                }
            }
            AppEvent::ConfigChanged => {
                self.follow(ctx);
                self.snap.is_some()
            }
            AppEvent::Lyrics { key, lines } => {
                if self.lyrics_pending.as_ref() == Some(key) {
                    self.lyrics_pending = None;
                }
                if self.lyrics.len() >= LYRICS_CACHE {
                    self.lyrics.pop_front();
                }
                self.lyrics.push_back((key.clone(), lines.clone()));
                true
            }
            _ => false,
        }
    }

    fn on_hover(&mut self, x: f32, y: f32) {
        self.over_volume = self.volume_bar.is_some_and(|r| r.contains(x, y));
    }

    fn value_of(&self, a: &Action) -> Option<f32> {
        match a {
            Action::VolumeBar => self.volume.map(|(level, _)| level),
            Action::Music(MusicAction::Seek(_)) => {
                let s = self.snap.as_ref().filter(|s| s.duration_ms > 0)?;
                Some((estimate_position(s, now_ms()) as f64 / s.duration_ms as f64).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        if !self.over_volume || delta == 0 {
            return false;
        }
        let Some((cur, _)) = self.volume else { return false };
        let next = step_volume(cur, delta);
        self.apply_volume(next);
        true
    }

    /// With the song's next second: nothing else moves here.
    fn tick_ms(&self) -> Option<u32> {
        let s = self.snap.as_ref().filter(|s| s.playing && s.duration_ms > 0)?;
        Some(to_next_second(estimate_position(s, now_ms()), s.rate))
    }

    fn live(&self) -> Option<Live> {
        let s = self.snap.as_ref()?;
        if !stays(s.playing, self.paused_at.map(|at| now_ms().saturating_sub(at))) {
            return None;
        }
        let lines = if self.lyrics_on && self.closed_lyrics_on {
            self.lines_for(&(s.title.clone(), s.artist.clone()))
        } else {
            None
        };
        let (lyric, next_lyric_ms) = lines.map(|l| live_lyric(l, estimate_position(s, now_ms()))).unwrap_or((None, None));
        Some(Live {
            app: s.app_id.clone(),
            art: self.art.clone(),
            color: self.art_accent.unwrap_or(Rgba(0xFF, 0xFF, 0xFF, 0xFF)),
            playing: s.playing,
            title: s.title.clone(),
            artist: s.artist.clone(),
            lyric,
            has_lyrics: lines.is_some_and(|l| !l.is_empty()),
            next_lyric_ms,
        })
    }
}

/// How long until the shown time changes (ms), and a little into it, as Windows'
/// timers may be early.
fn to_next_second(pos_ms: u64, rate: f64) -> u32 {
    let rate = if rate.is_finite() && rate > 0.1 { rate } else { 1.0 };
    ((1000 - pos_ms % 1000) as f64 / rate) as u32 + 16
}

/// Whether the closed island still has the song: while it plays, and some time
/// after it was paused.
fn stays(playing: bool, paused_for: Option<u64>) -> bool {
    playing || paused_for.is_some_and(|ms| ms < PAUSED_MS)
}

/// One wheel detent (`120`) moves the music volume by 2% (matching `taskbar::VOLUME_PER_NOTCH`).
const VOLUME_WHEEL_STEP: f32 = 0.02;

fn step_volume(current: f32, delta: i32) -> f32 {
    (current + (delta as f32 / 120.0) * VOLUME_WHEEL_STEP).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;

    #[test]
    fn no_lyrics_note_shows_only_after_a_lookup_found_none() {
        let line = LyricLine { at_ms: 0, text: "la".into() };
        assert_eq!(lyric_note(true, Some(&Vec::new())), Some(NO_LYRICS));
        assert_eq!(lyric_note(true, Some(&vec![line])), None);
        assert_eq!(lyric_note(true, None), None);
        assert_eq!(lyric_note(false, Some(&Vec::new())), None);
    }

    #[test]
    fn live_lyric_handles_before_first_mid_track_instrumental_and_last_line() {
        let l = |at_ms, text: &str| LyricLine { at_ms, text: text.into() };
        let lines = [
            l(5_000, "First line"),
            l(9_000, "   "),
            l(12_000, "Second line"),
            l(15_000, "Final line"),
        ];
        // Empty input yields nothing.
        assert_eq!(live_lyric(&[], 1_000), (None, None));
        // Before first timestamp: no line yet, one-shot wait until first line.
        assert_eq!(live_lyric(&lines, 2_000), (None, Some(3_000)));
        // Exact boundary on first line: shows line and exact wait to next.
        assert_eq!(live_lyric(&lines, 5_000), (Some("First line".into()), Some(4_000)));
        // Very close to next boundary: wait is clamped to MIN_LYRIC_DELAY_MS.
        assert_eq!(live_lyric(&lines, 8_950), (Some("First line".into()), Some(MIN_LYRIC_DELAY_MS)));
        // Empty/whitespace instrumental line falls back to None while still scheduling next.
        assert_eq!(live_lyric(&lines, 9_500), (None, Some(2_500)));
        // Last line has no next boundary.
        assert_eq!(live_lyric(&lines, 15_000), (Some("Final line".into()), None));
        assert_eq!(live_lyric(&lines, 25_000), (Some("Final line".into()), None));
    }

    #[test]
    fn closed_island_live_lyric_requires_both_flags_and_playing() {
        let mut m = playing();
        // Disabled by default (closed_lyrics_on == false): no lyric or timer.
        let live = m.live().expect("playing");
        assert_eq!(live.lyric, None);
        assert_eq!(live.next_lyric_ms, None);

        // Both flags on while playing: populates current lyric and delay to next line.
        m.closed_lyrics_on = true;
        let live = m.live().expect("playing");
        assert_eq!(live.lyric.as_deref(), Some("And the lights come on below"));
        assert!(live.next_lyric_ms.is_some());

        // Main lyrics flag off: clears closed lyric even if closed_lyrics_on is true.
        m.lyrics_on = false;
        let live = m.live().expect("playing");
        assert_eq!(live.lyric, None);
        assert_eq!(live.next_lyric_ms, None);

    }

    #[test]
    fn a_paused_song_stays_for_a_while() {
        let mut m = playing();
        m.apply_local(MusicAction::PlayPause);
        let live = m.live().expect("still there");
        assert!(!live.playing && live.title == "Evening over the hills");
        assert_eq!(m.tick_ms(), None, "nothing moves");
        m.apply_local(MusicAction::PlayPause);
        assert!(m.live().unwrap().playing && m.paused_at.is_none() && m.tick_ms().is_some());
        assert!(stays(false, Some(PAUSED_MS - 1)) && !stays(false, Some(PAUSED_MS)) && !stays(false, None) && stays(true, None));
    }

    #[test]
    fn the_time_is_drawn_once_a_second_when_it_changes() {
        assert_eq!((to_next_second(83_250, 1.0), to_next_second(84_000, 1.0)), (766, 1016));
        assert_eq!(to_next_second(83_000, 2.0), 516, "twice as fast");
        assert_eq!(to_next_second(83_000, 0.0), 1016);
    }

    #[test]
    fn only_the_current_tracks_synced_lines_count_for_pinning() {
        let mut m = playing();
        m.closed_lyrics_on = true;
        m.snap.as_mut().unwrap().position_ms = 0;
        // The song has lyrics even before the first line.
        let live = m.live().unwrap();
        assert!(live.has_lyrics);
        assert!(live.lyric.is_none());
        m.snap.as_mut().unwrap().title = "Another song".into();
        assert!(!m.live().unwrap().has_lyrics);
        m.lyrics.push_back((("Another song".into(), "The Paper Lanterns".into()), Vec::new()));
        assert!(!m.live().unwrap().has_lyrics);
    }

    #[test]
    fn the_pin_is_only_offered_for_closed_lyrics() {
        let mut m = playing();
        for (lyrics, closed) in [(false, false), (false, true), (true, false), (true, true)] {
            m.lyrics_on = lyrics;
            m.closed_lyrics_on = closed;
            assert_eq!(m.live().unwrap().has_lyrics, lyrics && closed);
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                let pins = hits.iter().filter(|h| h.action == Action::TogglePinLyrics).count();
                assert_eq!(pins, usize::from(lyrics && closed));
            });
        }
    }

    /// Where a button stands on the card that fills the tab, `w` wide.
    fn found(m: &mut MusicPanel, w: f32) -> Vec<HitRegion> {
        let mut hits = Vec::new();
        shot::take("music-tab", w as u32 + 32, 230, |p| m.draw(p, RectF { x: 16.0, y: 16.0, w, h: 198.0 }, &mut hits));
        hits
    }

    #[test]
    fn nothing_on_the_card_covers_anything_else_at_any_width() {
        for (w, pinned, players) in [(464.0, true, 8), (464.0, false, 1), (528.0, true, 3), (760.0, false, 8)] {
            let mut m = playing();
            m.closed_lyrics_on = true;
            m.pin_closed_lyrics = pinned;
            let s = m.snap.as_mut().unwrap();
            (s.app_id, s.players) = ("A player with a very long name.exe".into(), players);
            let hits = found(&mut m, w);
            for (i, a) in hits.iter().enumerate() {
                assert!(a.rect.x >= 16.0 && a.rect.x + a.rect.w <= 16.01 + w, "{w} {:?}", a.action);
                for b in &hits[i + 1..] {
                    let apart = a.rect.x + a.rect.w <= b.rect.x + 0.01 || b.rect.x + b.rect.w <= a.rect.x + 0.01 || a.rect.y + a.rect.h <= b.rect.y + 0.01 || b.rect.y + b.rect.h <= a.rect.y + 0.01;
                    assert!(apart, "{w}: {:?} and {:?}", a.action, b.action);
                }
            }
            assert!(hits.iter().any(|h| h.action == Action::VolumeBar));
        }
    }

    #[test]
    fn home_looks_up_nothing_while_nothing_plays() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let (tx, _rx) = EventSender::new(Default::default());
        let cfg = crate::config::Config::default();
        let mut ctx = Ctx { cfg: &cfg, tx: &tx, hwnd: Default::default(), dev: &dev };
        let mut m = playing();
        m.snap = None;
        m.on_home(AtHome::Seen, &mut ctx);
        // On the tab there are always the two websites.
        assert!(m.places.is_empty() && !m.open && m.home_height(HomePart::Music, 420.0) == 0.0);
        m.on_home(AtHome::Gone, &mut ctx);
    }

    #[test]
    fn the_card_on_home_has_what_smooths_has() {
        let mut m = playing();
        assert_eq!(m.home_height(HomePart::Music, 420.0), 116.0);
        m.snap.as_mut().unwrap().players = 2;
        shot::take("music-card", 456, 152, |p| {
            let mut hits = Vec::new();
            m.draw_home(p, RectF { x: 18.0, y: 18.0, w: 420.0, h: 116.0 }, HomePart::Music, &mut hits);
            let has = |a: MusicAction| hits.iter().any(|h| h.action == Action::Music(a));
            assert!(has(MusicAction::Prev) && has(MusicAction::PlayPause) && has(MusicAction::Next) && has(MusicAction::Switch) && has(MusicAction::Seek(0.0)));
            assert!(!hits.iter().any(|h| h.action == Action::VolumeBar), "that is on the tab");
        });
        m.snap = None;
        assert_eq!(m.home_height(HomePart::Music, 420.0), 0.0);
    }

    #[test]
    fn skipping_restarts_the_bar_at_once() {
        for a in [MusicAction::Next, MusicAction::Prev] {
            let mut s = MediaSnapshot {
                playing: true,
                position_ms: 90_000,
                duration_ms: 200_000,
                updated_at_ms: 1_000,
                rate: 1.0,
                ..Default::default()
            };
            local_update(&mut s, a, 5_000);
            assert_eq!(estimate_position(&s, 5_000), 0);
        }
    }

    #[test]
    fn time_formats_as_minutes_and_hours() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(187_400), "3:07");
        assert_eq!(fmt_time(3_725_000), "1:02:05");
    }

    #[test]
    fn app_names_are_friendly() {
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(app_name("Chrome"), "Chrome");
        assert_eq!(app_name("Opera.exe"), "Opera");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(app_name("vlc.exe"), "Vlc");
    }

    #[test]
    fn the_player_row_is_found_by_program_name() {
        let app = |key: &str| AppVolume { key: key.into(), name: String::new(), level: 0.5, active: true, ..Default::default() };
        let apps = vec![app(r"c:\apps\Spotify.exe"), app(r"c:\apps\chrome.exe"), app(r"c:\apps\msedge.exe"), app(r"c:\apps\firefox.exe")];
        let key = |id| player_row(&apps, id, true, None, &|_, _| false).map(|r| r.key.as_str());
        assert_eq!(key("Spotify.exe"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), Some(r"c:\apps\Spotify.exe"));
        assert_eq!(key("Chrome"), Some(r"c:\apps\chrome.exe"));
        assert_eq!(key("MSEdge"), Some(r"c:\apps\msedge.exe"));
        assert_eq!(key("308046B0AF4A39CB"), Some(r"c:\apps\firefox.exe"));
        assert_eq!(key("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), None);
        assert_eq!(key(""), None);
    }

    #[test]
    fn a_playing_player_that_is_silent_itself_leaves_the_slider_on_the_main_volume() {
        let app = |active| AppVolume { key: r"c:\apps\Spotifast.exe".into(), name: String::new(), level: 0.5, active, ..Default::default() };
        let player_row = |apps: &[AppVolume], id: &str, playing| player_row(apps, id, playing, None, &|_, _| false).cloned();
        // Its sound comes from another program of its own (#236): only the main volume changes it.
        assert!(player_row(&[app(false)], "Spotifast.exe", true).is_none());
        assert!(player_row(&[app(true)], "Spotifast.exe", true).is_some());
        // Paused, nothing is heard from anyone: its own row stays.
        assert!(player_row(&[app(false)], "Spotifast.exe", false).is_some());
    }

    #[test]
    fn a_silent_players_slider_moves_the_program_it_started_for_the_sound() {
        let app = |key: &str, peak: f32, pid: u32| AppVolume { key: key.into(), level: 0.5, active: true, peak, pids: vec![pid], ..Default::default() };
        // As measured by the reporter (#236): running, at peak 0, and its child plays.
        let apps = [app(r"c:\a\chrome.exe", 0.4, 30), app(r"c:\s\soloist.exe", 0.3, 20), app(r"c:\s\spotifast.exe", 0.0, 10)];
        let started = |p: &AppVolume, h: &AppVolume| descends(h.pids[0], &p.pids, &|pid| (pid == 20).then_some(10));
        let after = |apps: &[AppVolume], last: Option<&str>| player_row(apps, "Spotifast.exe", true, last, &started).map(|a| a.key.clone());
        let row = |apps: &[AppVolume]| after(apps, None);
        assert_eq!(row(&apps).as_deref(), Some(r"c:\s\soloist.exe"), "never another app's sound");
        // A silent moment: the one that played keeps the slider, and one that
        // only happens to be running doesn't take it.
        let quiet = [app(r"c:\s\soloist.exe", 0.0, 20), app(r"c:\s\spotifast.exe", 0.0, 10)];
        assert_eq!(after(&quiet, Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(row(&quiet).as_deref(), Some(r"c:\s\spotifast.exe"));
        // Paused, and as it goes on: still the one that played, whose stream
        // Windows calls inactive meanwhile.
        let resting = [AppVolume { active: false, ..app(r"c:\s\soloist.exe", 0.0, 20) }, app(r"c:\s\spotifast.exe", 0.0, 10)];
        let paused = |last| player_row(&resting, "Spotifast.exe", false, last, &started).map(|a| a.key.clone());
        assert_eq!(paused(Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(after(&resting, Some(r"c:\s\soloist.exe")).as_deref(), Some(r"c:\s\soloist.exe"));
        assert_eq!(paused(None).as_deref(), Some(r"c:\s\spotifast.exe"));
        assert_eq!(paused(Some(r"c:\a\chrome.exe")).as_deref(), Some(r"c:\s\spotifast.exe"), "another player's from before");
        // Heard itself, it keeps its own slider.
        let loud = [app(r"c:\s\soloist.exe", 0.3, 20), app(r"c:\s\spotifast.exe", 0.2, 10)];
        assert_eq!(row(&loud).as_deref(), Some(r"c:\s\spotifast.exe"));
        // A quiet moment of an ordinary player.
        assert_eq!(row(&[app(r"c:\s\spotifast.exe", 0.0, 10)]).as_deref(), Some(r"c:\s\spotifast.exe"));
    }

    #[test]
    fn a_program_started_through_another_still_belongs_to_its_player() {
        let parent = |p: u32| match p { 5 => Some(4), 4 => Some(3), 3 => Some(1), 9 => Some(9), _ => None };
        assert!(descends(5, &[3], &parent) && descends(5, &[4], &parent));
        assert!(!descends(5, &[5], &parent) && !descends(5, &[7], &parent));
        assert!(!descends(9, &[1], &parent), "a loop ends");
    }

    fn playing() -> MusicPanel {
        let (tx, _rx) = EventSender::new(Default::default());
        let mut m = MusicPanel::new(tx);
        m.snap = Some(MediaSnapshot {
            app_id: String::new(),
            title: "Evening over the hills".into(),
            artist: "The Paper Lanterns".into(),
            album: "Slow Roads".into(),
            playing: true,
            position_ms: 83_000,
            duration_ms: 214_000,
            updated_at_ms: now_ms(),
            rate: 1.0,
            art: None,
            no_seek: false,
            player: 0,
            players: 1,
        });
        m.art_accent = Some(Rgba(0xFF, 0xA8, 0x8C, 0xFF));
        m.volume = Some((0.62, false));
        m.lyrics_on = true;
        let line = |at_ms, text: &str| LyricLine { at_ms, text: text.into() };
        m.lyrics.push_back((("Evening over the hills".into(), "The Paper Lanterns".into()), vec![line(80_000, "And the lights come on below"), line(88_000, "One by one by one")]));
        m
    }

    #[test]
    fn a_player_that_cant_seek_has_no_bar_to_drag() {
        let seek_bars = |no_seek: bool| {
            let mut m = playing();
            if let Some(s) = m.snap.as_mut() {
                s.no_seek = no_seek;
            }
            let mut n = 0;
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                n = hits.iter().filter(|h| matches!(h.action, Action::Music(MusicAction::Seek(_)))).count();
            });
            n
        };
        assert_eq!(seek_bars(false), 1, "a player that seeks: the bar can be dragged");
        assert_eq!(seek_bars(true), 0, "one that can't (#244): the bar only shows where it is");
    }

    #[test]
    fn several_players_can_be_switched_between() {
        let switches = |players: usize| {
            let mut m = playing();
            if let Some(s) = m.snap.as_mut() {
                (s.player, s.players) = (players - 1, players);
            }
            let mut n = 0;
            shot::tab(PanelId::Music, |p, area, hits| {
                m.draw(p, area, hits);
                n = hits.iter().filter(|h| h.action == Action::Music(MusicAction::Switch)).count();
            });
            n
        };
        assert_eq!([switches(1), switches(2), switches(9)], [0, 1, 1]);
    }

    #[test]
    fn a_click_on_the_players_name_or_the_cover_goes_to_it() {
        let ways = |app: &str| {
            let mut m = playing();
            m.snap.as_mut().unwrap().app_id = app.into();
            found(&mut m, 528.0).iter().filter(|h| h.action == Action::OpenPlayer).count()
        };
        // No app to go to, or an id that isn't sound.
        assert_eq!((ways("Spotify.exe"), ways(""), ways("a\"b")), (2, 0, 0));
    }

    /// The tab: with lyrics, with several players and paused, and with nothing on.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_music() {
        use crate::home::shots;
        shots::words();
        let mut m = playing();
        let looks = [("", true, 1, true), ("-players", false, 3, false), ("-lyrics", true, 2, true)];
        for (name, lyrics, players, plays) in looks {
            shots::tab(&format!("music{name}"), PanelId::Music, (560.0, 260.0), |p, area, hits| {
                m.art = Some(shot::landscape(p, 320, 320, 0));
                (m.lyrics_on, m.closed_lyrics_on) = (lyrics && name != "", true);
                let s = m.snap.as_mut().unwrap();
                (s.app_id, s.players, s.player, s.playing, s.updated_at_ms) = ("Spotify.exe".into(), players, players - 1, plays, now_ms());
                m.draw(p, area, hits);
            });
        }
    }

    #[test]
    fn step_volume_moves_by_two_percent_per_notch_and_clamps() {
        assert!((step_volume(0.50, 120) - 0.52).abs() < 1e-6);
        assert!((step_volume(0.50, -120) - 0.48).abs() < 1e-6);
        assert!((step_volume(0.50, 60) - 0.51).abs() < 1e-6);
        assert_eq!(step_volume(0.01, -120), 0.0);
        assert_eq!(step_volume(0.99, 120), 1.0);
    }

    #[test]
    fn scrolling_over_the_music_volume_bar_changes_and_unmutes_volume() {
        let mut m = playing();
        m.volume = Some((0.50, true));
        m.volume_bar = Some(RectF { x: 100.0, y: 60.0, w: 120.0, h: 22.0 });
        // Outside the volume bar: wheel does nothing.
        m.on_hover(10.0, 10.0);
        assert!(!m.on_wheel(120));
        assert_eq!(m.volume, Some((0.50, true)));
        // Inside the volume bar: scroll up raises level and unmutes.
        m.on_hover(150.0, 70.0);
        assert!(m.on_wheel(120));
        let (lvl, muted) = m.volume.unwrap();
        assert!((lvl - 0.52).abs() < 1e-6);
        assert!(!muted);
        // Fractional scroll down works and clamps at 0.0.
        assert!(m.on_wheel(-60));
        assert!((m.volume.unwrap().0 - 0.51).abs() < 1e-6);
        m.volume = Some((0.01, false));
        assert!(m.on_wheel(-120));
        assert_eq!(m.volume.unwrap().0, 0.0);
    }
}
