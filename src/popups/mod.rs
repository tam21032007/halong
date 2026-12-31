//! Short popups (volume, mic, caps lock, brightness, Bluetooth, errors,
//! notifications), one at a time: levels, single words and login codes in a
//! pill, the rest a little higher, with two lines of words and a cross. Each is
//! as wide as what it says (`size`).

pub mod osd;
pub mod sources;
pub mod volume_keys;

use std::collections::VecDeque;
use std::mem::discriminant;

use crate::i18n::{tr, trf};
use crate::config::{PopupsCfg, Rgba};
use crate::layout::{RectF, SizeClass};
use crate::notifications::store::Key;
use crate::panels::PanelId;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};

#[derive(Clone, Debug, PartialEq)]
pub enum PopupKind {
    Volume { level: f32, muted: bool },
    Mic(bool),
    Caps(bool),
    Brightness(u8),
    Bluetooth { name: String, battery: Option<u8> },
    /// A Bluetooth device went away (#74).
    BluetoothGone { name: String },
    /// A Wi-Fi network joined, or left (#74).
    Wifi { name: String, connected: bool },
    Error(String),
    /// The timer ran out after `ms`; `focus`: it was a time of focus.
    Timer { ms: u64, focus: bool },
    /// A reminder from the Calendar tab.
    Reminder { what: String, when: String },
    /// `key`: which one in the Notifications tab, and as it was. `aumid`: the app
    /// it came from, opened by a click (empty: unknown). `face`: a picture of who
    /// wrote it.
    Notification { key: Key, app: String, title: String, body: String, aumid: String, face: Option<smooth_core::toast::Face> },
    /// A login code in the message `key` from `from`; a click copies it.
    Code { key: Key, code: String, from: String, copied: bool },
    /// A limit of an AI plan is nearly used up, or free again (`back`).
    Limit { title: String, detail: String, back: bool },
    /// An agent in T3 Code is done, or can't go on alone (`waits`). A click
    /// opens `link`.
    Agent { title: String, detail: String, link: String, waits: bool },
    /// The screenshot `file` waits for `secs`; large while the pointer is
    /// `near` (`tools::waiting`).
    Shot { file: String, secs: u32, near: bool },
    /// Something the Tools tab has done (or couldn't do).
    Note { glyph: char, title: String, detail: String },
}

const ERROR_MS: u64 = 5000;
const TIMER_MS: u64 = 8000;
const REMINDER_MS: u64 = 12_000;
const LONG_MS: u64 = 3000;
/// A code is read, and clicked or typed.
const CODE_MS: u64 = 12_000;
/// How long it says that something was copied.
pub const COPIED_MS: u64 = 1800;
const AI_MS: u64 = 8000;
/// A message can be read in no less, and one forgotten there goes some day.
const MESSAGE_MS: std::ops::RangeInclusive<u64> = 2_000..=60_000;
/// So long a message shows before the next one takes its place, and so long where
/// many wait.
const LEAST_MS: u64 = 2_000;
const LEAST_OF_MANY_MS: u64 = 1_000;
const MANY: usize = 3;
/// One interrupted by the volume comes back for at least this long.
const BACK_MS: u64 = 1000;

/// Pointed at, a message stays at least so much longer.
pub const LINGER_MS: u64 = 2000;

pub const GLYPH_CODE: char = '\u{E8D7}';
pub const GLYPH_COPY: char = '\u{E8C8}';
pub const GLYPH_COPIED: char = '\u{E73E}';

/// What a click on a popup does (`app/alerts.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum Click {
    /// Goes to what this message is about.
    Notification(Key),
    CopyCode,
    Tab(PanelId),
    /// Opens a link.
    Open(String),
    /// What is under the pointer decides (`Action::Shot`).
    Shot,
}

/// What became of what a popup says (`Panel::fate`).
#[derive(Clone, Debug, PartialEq)]
pub enum Fate {
    Same,
    /// It says this now.
    Now(PopupKind),
    /// It is no more: another message has its number.
    Gone,
}

impl PopupKind {
    /// The message it says, for those that say one.
    pub fn message(&self) -> Option<Key> {
        match self {
            PopupKind::Notification { key, .. } | PopupKind::Code { key, .. } => Some(*key),
            _ => None,
        }
    }

    /// Whether a click that began on `other` may end on this one: the same
    /// message in the same words, or something of the same kind that leads to
    /// the same place.
    pub fn answers_for(&self, other: &PopupKind) -> bool {
        let same_place = || self.message().is_some() || self.click() == other.click();
        discriminant(self) == discriminant(other) && self.message() == other.message() && same_place()
    }

    /// The time the settings give this kind, for `PopupQueue::push`.
    pub fn configured(&self, c: &PopupsCfg) -> u64 {
        match self {
            PopupKind::Notification { .. } => u64::from(c.notification_ms).clamp(*MESSAGE_MS.start(), *MESSAGE_MS.end()),
            _ => u64::from(c.duration_ms),
        }
    }

    /// How long this kind shows; `configured`: its time in the settings, for
    /// those that have one there.
    fn duration(&self, configured: u64) -> u64 {
        match self {
            PopupKind::Error(_) => ERROR_MS,
            PopupKind::Timer { .. } => TIMER_MS,
            PopupKind::Reminder { .. } => REMINDER_MS,
            PopupKind::Code { copied, .. } => if *copied { COPIED_MS } else { CODE_MS },
            PopupKind::Limit { .. } | PopupKind::Agent { .. } => AI_MS,
            PopupKind::Shot { secs, .. } => u64::from(*secs) * 1000,
            PopupKind::Bluetooth { .. } | PopupKind::BluetoothGone { .. } | PopupKind::Wifi { .. } | PopupKind::Note { .. } => LONG_MS,
            _ => configured,
        }
    }

    /// The island's size for it.
    pub fn size(&self) -> SizeClass {
        match self {
            PopupKind::Volume { .. } | PopupKind::Brightness(_) | PopupKind::Mic(_) | PopupKind::Caps(_) => SizeClass::Level,
            PopupKind::Bluetooth { .. } | PopupKind::BluetoothGone { .. } | PopupKind::Wifi { .. } | PopupKind::Error(_) | PopupKind::Timer { .. } | PopupKind::Reminder { .. } | PopupKind::Notification { .. } | PopupKind::Code { .. } | PopupKind::Limit { .. } | PopupKind::Agent { .. } | PopupKind::Note { .. } => {
                SizeClass::Popup
            },
            PopupKind::Shot { near, .. } => if *near { SizeClass::Shot } else { SizeClass::Popup },
        }
    }

    /// Windows has a popup of its own for it.
    pub fn doubles_windows(&self) -> bool {
        matches!(self, PopupKind::Volume { .. } | PopupKind::Brightness(_))
    }

    /// Waits until it can be seen, when the island is hidden or open.
    pub fn can_wait(&self) -> bool {
        matches!(self, PopupKind::Reminder { .. } | PopupKind::Limit { .. } | PopupKind::Agent { waits: true, .. })
    }

    /// What a click on it does; the other popups let clicks through.
    pub fn click(&self) -> Option<Click> {
        match self {
            PopupKind::Notification { key, aumid, .. } if !aumid.is_empty() => Some(Click::Notification(*key)),
            PopupKind::Code { copied: false, .. } => Some(Click::CopyCode),
            PopupKind::Limit { .. } => Some(Click::Tab(PanelId::Ai)),
            PopupKind::Agent { link, .. } if !link.is_empty() => Some(Click::Open(link.clone())),
            PopupKind::Shot { .. } => Some(Click::Shot),
            _ => None,
        }
    }

    /// The pointer comes to click it, or to put it away: pointing doesn't open
    /// the island over it. Only the volume and the like have nothing to click.
    pub fn asks(&self) -> bool {
        self.size() != SizeClass::Level
    }

    /// One in the place of `other` is drawn over it, as it only says another
    /// number or word; anything else melts into it.
    pub fn same_page(&self, other: &PopupKind) -> bool {
        match (self, other) {
            (PopupKind::Code { code: a, .. }, PopupKind::Code { code: b, .. }) => a == b,
            (PopupKind::Notification { key: a, .. }, PopupKind::Notification { key: b, .. }) => a.same_message(*b),
            (PopupKind::Shot { near: a, .. }, PopupKind::Shot { near: b, .. }) => a == b,
            _ => self == other || self.size() == SizeClass::Level && discriminant(self) == discriminant(other),
        }
    }

    /// The tab it is about: the island opens there while it shows.
    pub fn tab(&self) -> Option<PanelId> {
        match self {
            PopupKind::Notification { .. } | PopupKind::Code { .. } => Some(PanelId::Notifications),
            PopupKind::Limit { .. } | PopupKind::Agent { .. } => Some(PanelId::Ai),
            _ => None,
        }
    }

    /// Not while Windows wants quiet. A code is waited for, so it shows even then.
    pub fn keeps_quiet(&self) -> bool {
        matches!(self, PopupKind::Notification { .. } | PopupKind::Limit { .. } | PopupKind::Agent { .. })
    }

    /// Which of two comes first: the lower one. The volume and the like answer to
    /// a key that was just pressed, and for a login code or one's own screenshot
    /// somebody is waiting; these come even before a popup that already shows.
    /// Then what has its time, and last what others have to say.
    fn rank(&self) -> u8 {
        match self {
            PopupKind::Volume { .. } | PopupKind::Brightness(_) | PopupKind::Mic(_) | PopupKind::Caps(_) => 0,
            PopupKind::Code { .. } | PopupKind::Shot { .. } => 1,
            PopupKind::Timer { .. } | PopupKind::Reminder { .. } | PopupKind::Agent { waits: true, .. } => 2,
            PopupKind::Bluetooth { .. } | PopupKind::BluetoothGone { .. } | PopupKind::Wifi { .. } | PopupKind::Error(_) | PopupKind::Notification { .. }
            | PopupKind::Limit { .. } | PopupKind::Agent { .. } | PopupKind::Note { .. } => 3,
        }
    }

    /// Whether it comes before `showing` at once, which then waits.
    fn interrupts(&self, showing: &PopupKind) -> bool {
        self.rank() < 2 && self.rank() < showing.rank()
    }

    /// `other` takes its place; two reminders both show, and so do two messages.
    fn same_variant(&self, other: &PopupKind) -> bool {
        if let (PopupKind::Notification { key: a, .. }, PopupKind::Notification { key: b, .. }) = (self, other) {
            return a.same_message(*b);
        }
        discriminant(self) == discriminant(other) && (!self.can_wait() || self == other)
    }

    /// What somebody else has written, or an app.
    pub fn is_words(&self) -> bool {
        matches!(self, PopupKind::Notification { .. })
    }
}

/// One popup at a time. A popup of the same kind replaces the showing one
/// (or a waiting one) and restarts its timer; other kinds wait, the important
/// ones first (`PopupKind::rank`) and else in the order they came. A waiting
/// popup's time starts when the one before it ends.
///
/// The volume and the like, and a login code, come before a message that shows,
/// which then comes back for the time it had left.
///
/// A message doesn't wait for the end of the one before it, but until that could be
/// read: Windows' own banner is out of sight, and nobody else says it.
#[derive(Default)]
pub struct PopupQueue {
    showing: Option<(PopupKind, u64)>,
    /// Since when that one shows.
    since: u64,
    waiting: VecDeque<Waiting>,
}

struct Waiting {
    kind: PopupKind,
    ms: u64,
    /// It was showing when something else came first.
    seen: bool,
}

impl PopupQueue {
    pub fn push(&mut self, k: PopupKind, now_ms: u64, duration_ms: u64) {
        let dur = k.duration(duration_ms);
        let Some((cur, deadline)) = &mut self.showing else {
            self.showing = Some((k, now_ms + dur));
            self.since = now_ms;
            return;
        };
        if cur.same_variant(&k) {
            *cur = k;
            *deadline = now_ms + dur;
            self.since = now_ms;
            return;
        }
        if k.interrupts(cur) {
            self.since = now_ms;
            if let Some((kind, deadline)) = self.showing.replace((k, now_ms + dur)) {
                self.waiting.push_front(Waiting { kind, ms: deadline.saturating_sub(now_ms).max(BACK_MS), seen: true });
            }
            return;
        }
        let new = Waiting { kind: k, ms: dur, seen: false };
        // One that was seen already needn't come back before a new one.
        match self.waiting.iter_mut().find(|w| w.kind.same_variant(&new.kind) || w.seen && w.kind.is_words() && new.kind.is_words()) {
            Some(slot) => *slot = new,
            None => {
                let at = self.waiting.iter().position(|w| w.kind.rank() > new.kind.rank()).unwrap_or(self.waiting.len());
                self.waiting.insert(at, new);
            }
        }
        let least = self.least();
        if let Some((_, deadline)) = self.showing.as_mut().filter(|(k, _)| k.is_words())
            && self.waiting.front().is_some_and(|w| w.kind.is_words())
        {
            *deadline = (*deadline).min((self.since + least).max(now_ms));
        }
    }

    /// How long a message shows at the least while others wait.
    fn least(&self) -> u64 {
        if self.waiting.iter().filter(|w| w.kind.is_words()).count() > MANY { LEAST_OF_MANY_MS } else { LEAST_MS }
    }

    /// The next one, from `at` on.
    fn take_next(&mut self, at: u64) {
        let Some(w) = self.waiting.pop_front() else {
            self.showing = None;
            return;
        };
        let others = w.kind.is_words() && self.waiting.front().is_some_and(|n| n.kind.is_words());
        let ms = if others { w.ms.min(self.least()) } else { w.ms };
        self.showing = Some((w.kind, at + ms));
        self.since = at;
    }

    /// The popup to show at `now_ms`, advancing past expired ones.
    pub fn current(&mut self, now_ms: u64) -> Option<&PopupKind> {
        self.current_allowed(now_ms, |_| true)
    }

    /// As `current`, but checks `allow` before a waiting popup starts showing:
    /// Do Not Disturb may have come on while a notification waited. One dropped
    /// takes none of the time of the next. Already-showing popups are not
    /// re-checked on every redraw frame.
    pub fn current_allowed(&mut self, now_ms: u64, mut allow: impl FnMut(&PopupKind) -> bool) -> Option<&PopupKind> {
        while let Some((_, deadline)) = self.showing {
            if now_ms < deadline {
                break;
            }
            while self.waiting.front().is_some_and(|w| !allow(&w.kind)) {
                self.waiting.pop_front();
            }
            self.take_next(deadline);
        }
        self.showing()
    }

    /// The popup that shows, as `current` last left it.
    pub fn showing(&self) -> Option<&PopupKind> {
        self.showing.as_ref().map(|(k, _)| k)
    }

    /// When the showing popup ends (for arming a one-shot timer).
    pub fn deadline(&self) -> Option<u64> {
        self.showing.as_ref().map(|(_, d)| *d)
    }

    /// Whoever points at the one that shows is reading it: it stays at least
    /// `ms` more. Whether its end has moved.
    pub fn linger(&mut self, now_ms: u64, ms: u64) -> bool {
        match &mut self.showing {
            Some((k, end)) if k.asks() && *end < now_ms + ms => {
                *end = now_ms + ms;
                true
            }
            _ => false,
        }
    }

    /// Whether one like this shows, or waits.
    pub fn any(&self, like: impl Fn(&PopupKind) -> bool) -> bool {
        self.showing().is_some_and(&like) || self.waiting.iter().any(|w| like(&w.kind))
    }

    /// Those like this have nothing new to say any more: the next one comes.
    pub fn drop_those(&mut self, like: impl Fn(&PopupKind) -> bool, now_ms: u64) {
        self.waiting.retain(|w| !like(&w.kind));
        if self.showing().is_some_and(like) {
            self.take_next(now_ms);
        }
    }

    /// Asks of each what became of it: one that says something else now says
    /// that in its place and for the time it had, and one that is no more goes.
    /// Whether another one shows, or the same one says something else.
    pub fn revise(&mut self, now_ms: u64, fate: impl Fn(&PopupKind) -> Fate) -> bool {
        let before = self.showing().cloned();
        self.drop_those(|k| fate(k) == Fate::Gone, now_ms);
        let showing = self.showing.iter_mut().map(|(k, _)| k);
        for k in showing.chain(self.waiting.iter_mut().map(|w| &mut w.kind)) {
            if let Fate::Now(new) = fate(k) {
                *k = new;
            }
        }
        self.showing() != before.as_ref()
    }

    /// Empties it; those that hadn't shown yet and must be seen come back, and what
    /// others have written.
    pub fn clear(&mut self) -> Vec<PopupKind> {
        self.showing = None;
        self.waiting.drain(..).filter(|w| !w.seen && (w.kind.can_wait() || w.kind.is_words())).map(|w| w.kind).collect()
    }
}

/// What can't be said while the island is open, and is as soon as it is closed.
///
/// A message is only for so long, and only the last few: it is in the list all the
/// same, and counted on the island.
#[derive(Default)]
pub struct Later(Vec<(PopupKind, u64)>);

/// So long after it came a message is still news.
const NEWS_MS: u64 = 120_000;
/// So many messages are said one after the other as the island closes.
const MOST_NEWS: usize = 4;

impl Later {
    pub fn push(&mut self, k: PopupKind, now_ms: u64) {
        self.0.retain(|(o, _)| !(o.is_words() && o.same_variant(&k)));
        self.0.push((k, now_ms));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// It is time for them.
    pub fn take(&mut self, now_ms: u64) -> Vec<PopupKind> {
        let mut all = std::mem::take(&mut self.0);
        all.retain(|(k, at)| !k.is_words() || now_ms.saturating_sub(*at) <= NEWS_MS);
        let mut left = all.iter().filter(|(k, _)| k.is_words()).count();
        all.retain(|(k, _)| {
            left -= usize::from(k.is_words());
            !k.is_words() || left < MOST_NEWS
        });
        all.into_iter().map(|(k, _)| k).collect()
    }
}

/// What a popup shows: an icon, a title, a detail line and optionally a level bar.
#[derive(Clone, Debug, PartialEq)]
pub struct PopupContent {
    pub glyph: char,
    pub title: String,
    pub detail: String,
    /// 0..=1 for level popups (volume, brightness).
    pub level: Option<f32>,
    /// Muted: its level bar is dimmed.
    pub muted: bool,
}

fn on_off(b: bool) -> String {
    if b { tr("On").into() } else { tr("Off").into() }
}

/// A code in two halves, as it is read: "482 913".
pub fn spaced(code: &str) -> String {
    let n = code.chars().count();
    if n < 5 || code.contains(['-', ' ']) {
        return code.into();
    }
    code.chars().take(n / 2).chain([' ']).chain(code.chars().skip(n / 2)).collect()
}

/// A notification's two lines: who it is from, and what it says (#284). The app
/// is named only where nobody else is: its picture stands beside it.
fn notification_lines(app: &str, title: &str, body: &str) -> (String, String) {
    let said = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" · ");
    match (title.is_empty(), said.is_empty()) {
        (true, true) => (app.into(), String::new()),
        (true, false) => (app.into(), said),
        (false, true) => (title.into(), if title == app { String::new() } else { app.into() }),
        (false, false) => (title.into(), said),
    }
}

pub fn popup_content(k: &PopupKind) -> PopupContent {
    let (glyph, title, detail, level) = match k {
        PopupKind::Volume { level, muted } => {
            let glyph = match (*muted, *level) {
                (true, _) => '\u{E74F}',
                (_, l) if l < 0.01 => '\u{E992}',
                (_, l) if l < 0.34 => '\u{E993}',
                (_, l) if l < 0.67 => '\u{E994}',
                _ => '\u{E995}',
            };
            let detail = if *muted { tr("Muted").into() } else { format!("{}%", (level * 100.0).round() as u32) };
            (glyph, tr("Volume").into(), detail, Some(*level))
        }
        PopupKind::Mic(muted) => {
            let glyph = if *muted { '\u{EC54}' } else { '\u{E720}' };
            (glyph, tr("Microphone").into(), if *muted { tr("Muted").into() } else { tr("On").into() }, None)
        }
        PopupKind::Caps(on) => ('\u{E765}', tr("Caps Lock").into(), on_off(*on), None),
        PopupKind::Brightness(b) => ('\u{E706}', tr("Brightness").into(), format!("{b}%"), Some(*b as f32 / 100.0)),
        PopupKind::Bluetooth { name, battery } => {
            let detail = match battery {
                Some(b) => format!("{} · {b}%", tr("Connected")),
                None => tr("Connected").into(),
            };
            ('\u{E702}', name.clone(), detail, None)
        }
        PopupKind::BluetoothGone { name } => ('\u{E702}', name.clone(), tr("Disconnected").into(), None),
        PopupKind::Wifi { name, connected } => {
            let word = if *connected { tr("Connected") } else { tr("Disconnected") };
            ('\u{E701}', name.clone(), word.into(), None)
        }
        PopupKind::Error(msg) => ('\u{E783}', tr("Settings error").into(), msg.clone(), None),
        PopupKind::Timer { ms, focus } => {
            let whole = ms % 60_000 == 0;
            let long = match focus {
                true if whole => format!("{} {}", ms / 60_000, tr("min")),
                false if whole => trf("Your {} minute timer", &[&(ms / 60_000)]),
                _ => crate::widgets::timer::left_text(*ms),
            };
            if *focus { (crate::widgets::panel::GLYPH_FOCUS, tr("Focus is over").into(), long, None) } else { ('\u{E916}', tr("Time's up").into(), long, None) }
        }
        PopupKind::Reminder { what, when } => ('\u{E787}', what.clone(), when.clone(), None),
        PopupKind::Notification { app, title, body, .. } => {
            let (head, line) = notification_lines(app, title, body);
            ('\u{EA8F}', head, line, None)
        }
        PopupKind::Code { code, copied: true, .. } => (GLYPH_COPIED, spaced(code), tr("Copied").into(), None),
        PopupKind::Code { code, from, .. } if from.is_empty() => (GLYPH_CODE, spaced(code), tr("Click to copy").into(), None),
        PopupKind::Code { code, from, .. } => (GLYPH_CODE, spaced(code), format!("{} · {from}", tr("Click to copy")), None),
        PopupKind::Limit { title, detail, .. } => ('\u{E945}', title.clone(), detail.clone(), None),
        PopupKind::Agent { title, detail, .. } => ('\u{E99A}', title.clone(), detail.clone(), None),
        // Drawn by `tools::waiting`.
        PopupKind::Shot { .. } => ('\u{E722}', String::new(), String::new(), None),
        PopupKind::Note { glyph, title, detail } => (*glyph, title.clone(), detail.clone(), None),
    };
    let muted = matches!(k, PopupKind::Volume { muted: true, .. });
    PopupContent { glyph, title, detail, level, muted }
}

/// How wide a text is in a size and weight.
pub type Wide<'a> = &'a dyn Fn(&str, f32, u16) -> f32;

/// The pills, and the higher ones with two lines (DIP).
const PILL_H: f32 = 46.0;
const HIGH_H: f32 = 62.0;
/// The bar of a level, and between the parts of a pill.
const BAR: (f32, f32) = (130.0, 6.0);
const GAP: f32 = 12.0;
const PAD: f32 = 16.0;
/// The words of a message get no less room than this, and no more.
const WORDS: std::ops::RangeInclusive<f32> = 150.0..=330.0;
const PICTURE: f32 = 34.0;
const SIGN_GAP: f32 = 13.0;
/// The cross: its own size, the room it has, and what is left beside it.
const CROSS: f32 = 28.0;
const CROSS_ROOM: f32 = 30.0;
const CROSS_GAPS: (f32, f32) = (8.0, 12.0);
const GLYPH_CLOSE: char = '\u{E711}';
/// Of the note that says which colour was picked.
pub const GLYPH_COLOUR: char = '\u{EF3C}';

/// What a level's number needs, whatever it is: as much as the longest one.
fn level_text_w(c: &PopupContent, on: Wide) -> f32 {
    on(&c.detail, 13.0, 600).max(on("100%", 13.0, 600)).ceil() + 1.0
}

/// How large the island is for it (DIP), without a hanging one's shoulders.
pub fn size(k: &PopupKind, on: Wide) -> (f32, f32) {
    let text = |s: &str, size, weight| on(s, size, weight).ceil() + 1.0;
    match k {
        PopupKind::Shot { near, .. } => crate::tools::waiting::size(*near),
        PopupKind::Code { code, .. } => (18.0 + 14.0 + 9.0 + text(&spaced(code), 16.0, 600) + 10.0 + 14.0 + 18.0, PILL_H),
        _ if k.size() == SizeClass::Level => {
            let c = popup_content(k);
            let says = match c.level {
                Some(_) => BAR.0 + GAP + level_text_w(&c, on),
                None => text(&c.title, 13.0, 600) + 8.0 + text(&c.detail, 12.5, 400),
            };
            (PAD + 16.0 + GAP + says + PAD, PILL_H)
        }
        _ => {
            let c = popup_content(k);
            let words = on(&c.title, 13.5, 600).max(on(&c.detail, 12.5, 400)).ceil() + 2.0;
            (PAD + PICTURE + SIGN_GAP + words.clamp(*WORDS.start(), *WORDS.end()) + CROSS_GAPS.0 + CROSS_ROOM + CROSS_GAPS.1, HIGH_H)
        }
    }
}

/// The small pill: an icon, then a bar and its number, or a name and a word.
fn draw_small(p: &mut Painter, r: RectF, c: &PopupContent) {
    let theme = p.theme.clone();
    p.icon(c.glyph, RectF { x: r.x + PAD, w: 16.0, ..r }, 16.0, theme.text);
    let x = r.x + PAD + 16.0 + GAP;
    let end = r.x + r.w - PAD;
    let bold = TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() };
    let Some(level) = c.level else {
        let w = (p.text_width(&c.title, &bold).ceil() + 1.0).min(end - x);
        p.text(&c.title, RectF { x, w, ..r }, &bold);
        let from = x + w + 8.0;
        return p.text(&c.detail, RectF { x: from, w: (end - from).max(0.0), ..r }, &TextStyle { size: 12.5, color: theme.dim(), ..TextStyle::default() });
    };
    p.progress(RectF { x, y: r.y + (r.h - BAR.1) / 2.0, w: BAR.0, h: BAR.1 }, level, if c.muted { theme.faint() } else { theme.accent });
    let from = x + BAR.0 + GAP;
    p.text(&c.detail, RectF { x: from, w: (end - from).max(0.0), ..r }, &TextStyle { align: Align::Right, ..bold });
}

/// A login code: larger, as it may be typed on another device. The sign says
/// what a click does, and then that it is done.
fn draw_code(p: &mut Painter, r: RectF, code: &str, copied: bool) {
    let theme = p.theme.clone();
    p.icon(GLYPH_CODE, RectF { x: r.x + 18.0, w: 14.0, ..r }, 14.0, theme.dim());
    let end = r.x + r.w - 18.0 - 14.0;
    let x = r.x + 18.0 + 14.0 + 9.0;
    p.text(&spaced(code), RectF { x, w: end - 10.0 - x, ..r }, &TextStyle { size: 16.0, weight: 600, color: theme.text, ..TextStyle::default() });
    let (glyph, ink) = if copied { (GLYPH_COPIED, theme.good()) } else { (GLYPH_COPY, theme.dim()) };
    p.icon(glyph, RectF { x: end, w: 14.0, ..r }, 14.0, ink);
}

/// "#RRGGBB" as a colour.
fn colour_of(hex: &str) -> Option<Rgba> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6 && d.is_ascii())?;
    let part = |i: usize| u8::from_str_radix(&digits[i..i + 2], 16).ok();
    Some(Rgba(part(0)?, part(2)?, part(4)?, 0xFF))
}

/// What stands before the words: who wrote it, the app, the colour that was
/// picked, or a sign.
fn draw_sign(p: &mut Painter, at: RectF, k: &PopupKind, glyph: char) {
    let picked = match k {
        PopupKind::Note { glyph: GLYPH_COLOUR, detail, .. } => colour_of(detail),
        _ => None,
    };
    if let Some(c) = picked {
        let r = at.inset(2.0);
        p.round_rect(r, 9.0, c);
        return p.round_rect_stroke(r, 9.0, 1.0, p.theme.line());
    }
    // A notification shows who wrote it, or its app's own picture (#24), once
    // that is ready.
    if let PopupKind::Notification { aumid, face, .. } = k
        && crate::ui::app_icons::sender(p, aumid, face.as_ref(), at, at)
    {
        return;
    }
    let ink = match k {
        PopupKind::Error(_) => p.theme.bad(),
        PopupKind::Limit { back: true, .. } => p.theme.good(),
        PopupKind::Limit { .. } | PopupKind::Agent { waits: true, .. } => p.theme.warn(),
        PopupKind::Timer { .. } | PopupKind::Reminder { .. } => p.theme.accent,
        _ => p.theme.dim(),
    };
    p.icon(glyph, at, 20.0, ink);
}

/// Draws a popup filling `r` (the island at the popup's size). `hits`: what
/// can be clicked on it besides the whole.
pub fn draw(p: &mut Painter, r: RectF, k: &PopupKind, hits: &mut Vec<HitRegion>) {
    match k {
        PopupKind::Shot { near, .. } => return crate::tools::waiting::draw(p, r, *near, hits),
        PopupKind::Code { code, copied, .. } => {
            draw_code(p, r, code, *copied);
            return p.say(r, if *copied { tr("Copied") } else { tr("Click to copy") });
        }
        _ if k.size() == SizeClass::Level => return draw_small(p, r, &popup_content(k)),
        _ => {}
    }
    let c = popup_content(k);
    let theme = p.theme.clone();
    let mid = r.y + r.h / 2.0;
    let sign = RectF { x: r.x + PAD, y: mid - PICTURE / 2.0, w: PICTURE, h: PICTURE };
    draw_sign(p, sign, k, c.glyph);
    let cross = RectF { x: r.x + r.w - CROSS_GAPS.1 - (CROSS_ROOM + CROSS) / 2.0, y: mid - CROSS / 2.0, w: CROSS, h: CROSS };
    let x = sign.x + PICTURE + SIGN_GAP;
    let words = RectF { x, w: (cross.x - CROSS_GAPS.0 - x).max(0.0), ..r };
    let title = TextStyle { size: 13.5, weight: 600, color: theme.text, ..TextStyle::default() };
    if c.detail.is_empty() {
        p.text(&c.title, words, &title);
    } else {
        p.text(&c.title, RectF { y: mid - 20.0, h: 20.0, ..words }, &title);
        p.text(&c.detail, RectF { y: mid, h: 18.0, ..words }, &TextStyle { size: 12.5, color: theme.dim(), ..TextStyle::default() });
    }
    // Behind the cross: the words are the whole one's button for a reader.
    hits.push(HitRegion { rect: RectF { w: cross.x - r.x, ..r }, action: Action::Popup(true), drag: false });
    p.light_as(cross, CROSS / 2.0);
    p.icon(GLYPH_CLOSE, cross, 11.0, theme.dim());
    p.call(cross, tr("Close"), None);
    hits.push(HitRegion { rect: cross, action: Action::Popup(false), drag: false });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notification_says_who_it_is_from_and_what() {
        let lines = |title, body| {
            let (a, b) = notification_lines("QQ", title, body);
            format!("{a}|{b}")
        };
        assert_eq!(lines("My phone", "123"), "My phone|123");
        assert_eq!(lines("My phone", "\n first \nsecond"), "My phone|first · second");
        assert_eq!(lines("My phone", ""), "My phone|QQ");
        assert_eq!((lines("QQ", ""), lines("", "")), ("QQ|".into(), "QQ|".into()));
        assert_eq!(lines("QQ", "123"), "QQ|123");
        assert_eq!(lines("", "123"), "QQ|123");
    }

    #[test]
    fn volume_content_shows_percent_and_mute_glyph() {
        let c = popup_content(&PopupKind::Volume { level: 0.42, muted: false });
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.level), ("Volume", "42%", Some(0.42)));
        let m = popup_content(&PopupKind::Volume { level: 0.42, muted: true });
        assert_eq!((m.glyph, m.detail.as_str()), ('\u{E74F}', "Muted"));
    }

    #[test]
    fn a_device_or_network_that_goes_away_says_disconnected() {
        // #74, with names made up here.
        let b = popup_content(&PopupKind::BluetoothGone { name: "Buds".into() });
        assert_eq!((b.glyph, b.title.as_str(), b.detail.as_str()), ('\u{E702}', "Buds", "Disconnected"));
        let on = popup_content(&PopupKind::Wifi { name: "Home".into(), connected: true });
        assert_eq!((on.title.as_str(), on.detail.as_str()), ("Home", "Connected"));
        let off = popup_content(&PopupKind::Wifi { name: "Home".into(), connected: false });
        assert_eq!(off.detail, "Disconnected");
        for k in [PopupKind::BluetoothGone { name: "x".into() }, PopupKind::Wifi { name: "x".into(), connected: true }] {
            assert_eq!(k.size(), SizeClass::Popup);
        }
    }

    #[test]
    fn bluetooth_content_shows_battery_when_known() {
        let c = popup_content(&PopupKind::Bluetooth { name: "Buds".into(), battery: Some(80) });
        assert_eq!((c.title.as_str(), c.detail.as_str(), c.level), ("Buds", "Connected · 80%", None));
        let n = popup_content(&PopupKind::Bluetooth { name: "Mouse".into(), battery: None });
        assert_eq!(n.detail, "Connected");
    }

    #[test]
    fn caps_and_mic_content() {
        assert_eq!(popup_content(&PopupKind::Caps(true)).detail, "On");
        assert_eq!(popup_content(&PopupKind::Mic(true)).glyph, '\u{EC54}');
        assert_eq!(popup_content(&PopupKind::Brightness(70)).level, Some(0.7));
    }

    #[test]
    fn same_kind_replaces_and_extends() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Volume { level: 0.2, muted: false }, 0, 1500);
        q.push(PopupKind::Volume { level: 0.4, muted: false }, 1000, 1500);
        assert_eq!(q.current(2400), Some(&PopupKind::Volume { level: 0.4, muted: false }));
        assert_eq!(q.current(2600), None);
    }

    #[test]
    fn different_kind_queues_fifo() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, 1500);
        q.push(PopupKind::Mic(true), 100, 1500);
        assert_eq!(q.current(200), Some(&PopupKind::Caps(true)));
        assert_eq!(q.current(1600), Some(&PopupKind::Mic(true)));
        assert_eq!(q.current(3200), None);
    }

    #[test]
    fn two_reminders_for_the_same_time_both_show() {
        let r = |what: &str| PopupKind::Reminder { what: what.into(), when: "Today, 18:00".into() };
        let mut q = PopupQueue::default();
        q.push(r("a"), 0, 1000);
        q.push(r("b"), 0, 1000);
        q.push(r("c"), 0, 1000);
        assert_eq!(q.current(REMINDER_MS - 1), Some(&r("a")));
        assert_eq!(q.current(REMINDER_MS + 1), Some(&r("b")));
        assert_eq!(q.current(2 * REMINDER_MS + 1), Some(&r("c")));
    }

    #[test]
    fn opening_the_island_keeps_the_reminders_not_shown_yet() {
        let r = |what: &str| PopupKind::Reminder { what: what.into(), when: "Today, 18:00".into() };
        let mut q = PopupQueue::default();
        q.push(r("seen"), 0, 1000);
        q.push(PopupKind::Timer { ms: 300_000, focus: false }, 0, 1000);
        q.push(r("next"), 0, 1000);
        assert_eq!(q.clear(), [r("next")]);
        assert_eq!(q.current(0), None);
    }

    fn words(id: u32) -> PopupKind {
        PopupKind::Notification { key: Key::nth(id), app: "Chat".into(), title: id.to_string(), body: "Hi".into(), aumid: "a.b".into(), face: None }
    }

    #[test]
    fn opening_the_island_keeps_the_messages_not_shown_yet_too() {
        let mut q = PopupQueue::default();
        [1, 2, 3].into_iter().for_each(|i| q.push(words(i), 0, 5000));
        assert_eq!(q.clear(), [words(2), words(3)], "the first was there to be read");
    }

    #[test]
    fn what_came_while_the_island_was_open_is_said_once_it_is_closed() {
        let r = PopupKind::Reminder { what: "Call".into(), when: "Today, 18:00".into() };
        let mut l = Later::default();
        assert!(l.is_empty() && l.take(0).is_empty());
        l.push(words(1), 0);
        l.push(r.clone(), 10);
        l.push(words(2), 20);
        l.push(words(1), 30);
        assert_eq!(l.take(5000), [r.clone(), words(2), words(1)], "each message once");
        assert!(l.is_empty());
        // The island was open for long: they are no news any more, a reminder is.
        l.push(words(1), 0);
        l.push(r.clone(), 0);
        l.push(words(2), NEWS_MS);
        assert_eq!(l.take(NEWS_MS + 1), [r.clone(), words(2)]);
        // Of many only the last few.
        l.push(r.clone(), 0);
        (0..9).for_each(|i| l.push(words(i), 100));
        assert_eq!(l.take(200), [r, words(5), words(6), words(7), words(8)]);
    }

    #[test]
    fn a_timer_says_its_minutes_or_its_exact_length() {
        let said = |ms| popup_content(&PopupKind::Timer { ms, focus: false }).detail;
        assert_eq!((said(300_000), said(90_000)), ("Your 5 minute timer".into(), "1:30".into()));
        let focus = |ms| popup_content(&PopupKind::Timer { ms, focus: true });
        assert_eq!((focus(1_500_000).title.as_str(), focus(1_500_000).detail.as_str(), focus(90_000).detail.as_str()), ("Focus is over", "25 min", "1:30"));
    }

    #[test]
    fn each_popup_knows_what_a_click_on_it_does_and_when_it_may_show() {
        let notice = |aumid: &str| PopupKind::Notification { key: Key::nth(7), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: aumid.into(), face: None };
        let code = |copied| PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied };
        let limit = PopupKind::Limit { title: "Claude".into(), detail: "10 %".into(), back: false };
        let agent = |link: &str, waits| PopupKind::Agent { title: "Fix".into(), detail: "asks".into(), link: link.into(), waits };
        let shot = |near| PopupKind::Shot { file: "a.png".into(), secs: 6, near };
        assert_eq!(notice("a.b").click(), Some(Click::Notification(Key::nth(7))));
        assert_eq!((notice("").click(), PopupKind::Caps(true).click(), code(true).click(), agent("", true).click()), (None, None, None, None));
        assert_eq!((code(false).click(), shot(false).click()), (Some(Click::CopyCode), Some(Click::Shot)));
        assert_eq!((limit.click(), agent("t3code://x", false).click()), (Some(Click::Tab(PanelId::Ai)), Some(Click::Open("t3code://x".into()))));
        // Going there to click, or to put it away, doesn't open the island.
        assert!(code(false).asks() && shot(true).asks() && notice("a.b").asks() && !PopupKind::Caps(true).asks());
        // Do Not Disturb holds back what others say, but no code somebody waits for.
        assert!(notice("a.b").keeps_quiet() && limit.keeps_quiet() && !code(false).keeps_quiet() && !PopupKind::Caps(true).keeps_quiet());
        assert!(limit.can_wait() && agent("", true).can_wait() && !agent("", false).can_wait() && !code(false).can_wait());
        assert_eq!((shot(false).size(), shot(true).size(), shot(true).duration(0)), (SizeClass::Popup, SizeClass::Shot, 6000));
        assert_eq!((code(false).duration(0), code(true).duration(0)), (CODE_MS, COPIED_MS));
        assert_eq!((code(false).tab(), limit.tab(), shot(true).tab()), (Some(PanelId::Notifications), Some(PanelId::Ai), None));
    }

    #[test]
    fn expired_popup_advances() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Brightness(50), 0, 1000);
        q.push(PopupKind::Caps(false), 0, 1000);
        assert_eq!(q.current(1001), Some(&PopupKind::Caps(false)));
        assert!(q.deadline().is_some());
    }

    #[test]
    fn error_uses_5000ms() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Error("bad".into()), 0, 1500);
        assert!(q.current(4999).is_some());
        assert!(q.current(5001).is_none());
    }

    #[test]
    fn a_message_stays_as_long_as_it_is_set_to_within_reason() {
        let notice = PopupKind::Notification { key: Key::nth(1), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None };
        let ms = |notification_ms| notice.configured(&PopupsCfg { notification_ms, ..PopupsCfg::default() });
        assert_eq!((ms(5000), ms(0), ms(9_999_999)), (5000, 2000, 60_000));
        assert_eq!(notice.duration(ms(20_000)), 20_000);
        // The others keep the time they had.
        assert_eq!(PopupKind::Caps(true).configured(&PopupsCfg { duration_ms: 1200, ..PopupsCfg::default() }), 1200);
    }

    #[test]
    fn a_code_is_read_in_two_halves_and_says_what_a_click_does() {
        assert_eq!((spaced("482913"), spaced("1234"), spaced("AB-12-CD"), spaced("12345")), ("482 913".into(), "1234".into(), "AB-12-CD".into(), "12 345".into()));
        let said = |from: &str, copied| popup_content(&PopupKind::Code { key: Key::default(), code: "482913".into(), from: from.into(), copied });
        assert_eq!((said("Bank", false).title.as_str(), said("Bank", false).detail.as_str()), ("482 913", "Click to copy · Bank"));
        assert_eq!((said("", false).detail.as_str(), said("Bank", true).detail.as_str()), ("Click to copy", "Copied"));
        assert_eq!(said("Bank", true).glyph, GLYPH_COPIED);
    }

    #[test]
    fn the_volume_interrupts_a_message_which_comes_back_for_the_rest_of_its_time() {
        let volume = |level| PopupKind::Volume { level, muted: false };
        let code = PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied: false };
        let mut q = PopupQueue::default();
        q.push(code.clone(), 0, 1500);
        q.push(volume(0.2), 4_000, 1500);
        assert_eq!((q.current(4_001).cloned(), q.deadline()), (Some(volume(0.2)), Some(5_500)), "at once");
        // Turned further: the message still waits.
        q.push(volume(0.3), 5_000, 1500);
        assert_eq!(q.current(6_499), Some(&volume(0.3)));
        assert_eq!((q.current(6_500).cloned(), q.deadline()), (Some(code.clone()), Some(6_500 + CODE_MS - 4_000)));
        // One nearly over comes back for a moment, not for nothing.
        let end = 6_500 + CODE_MS - 4_000;
        q.push(volume(0.4), end - 10, 1500);
        assert_eq!((q.current(end + 1_490).cloned(), q.deadline()), (Some(code), Some(end + 1_490 + BACK_MS)));
    }

    #[test]
    fn a_login_code_comes_before_what_others_say_and_a_reminder_before_what_waits() {
        let notice = PopupKind::Notification { key: Key::nth(1), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None };
        let code = PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied: false };
        let limit = PopupKind::Limit { title: "Claude".into(), detail: String::new(), back: false };
        let reminder = PopupKind::Reminder { what: "Stand up".into(), when: "10:00".into() };
        let mut q = PopupQueue::default();
        q.push(notice.clone(), 0, 5000);
        q.push(limit.clone(), 0, 1500);
        // It has its time, but whoever reads the message goes on reading.
        q.push(reminder.clone(), 1_000, 1500);
        assert_eq!(q.current(1_001), Some(&notice));
        q.push(code.clone(), 2_000, 1500);
        assert_eq!(q.current(2_001), Some(&code), "somebody waits for it");
        // Not over the volume, but next.
        q.push(PopupKind::Caps(true), 3_000, 1000);
        assert_eq!(q.current(3_001), Some(&PopupKind::Caps(true)));
        let mut now = 4_000;
        let mut then = Vec::new();
        while let Some(k) = q.current(now).cloned() {
            then.push(k);
            now = q.deadline().unwrap();
        }
        assert_eq!(then, [code, notice, reminder, limit]);
    }

    #[test]
    fn a_second_key_is_answered_before_the_message_comes_back() {
        let code = PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied: false };
        let mut q = PopupQueue::default();
        q.push(code.clone(), 0, 1500);
        q.push(PopupKind::Caps(true), 100, 1000);
        q.push(PopupKind::Mic(true), 200, 1000);
        assert_eq!(q.current(1_100), Some(&PopupKind::Mic(true)));
        assert_eq!(q.current(2_100), Some(&code));
    }

    #[test]
    fn a_message_interrupted_is_not_said_again_after_the_island_was_open() {
        let r = |what: &str| PopupKind::Reminder { what: what.into(), when: "Today, 18:00".into() };
        let mut q = PopupQueue::default();
        q.push(r("seen"), 0, 1000);
        q.push(r("next"), 0, 1000);
        q.push(PopupKind::Mic(true), 100, 1000);
        assert_eq!(q.clear(), [r("next")]);
    }

    #[test]
    fn a_new_message_takes_the_place_of_the_one_interrupted() {
        let say = |id| PopupKind::Notification { key: Key::nth(id), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None };
        let mut q = PopupQueue::default();
        q.push(say(1), 0, 5000);
        q.push(PopupKind::Caps(true), 100, 1000);
        q.push(say(2), 200, 5000);
        assert_eq!((q.current(1_100).cloned(), q.deadline()), (Some(say(2)), Some(6_100)));
        assert_eq!(q.current(6_100), None);
    }

    #[test]
    fn what_has_nothing_new_to_say_goes_showing_or_not() {
        let say = |aumid: &str| PopupKind::Notification { key: Key::nth(1), app: "A".into(), title: "T".into(), body: String::new(), aumid: aumid.into(), face: None };
        let shot = PopupKind::Shot { file: "a.png".into(), secs: 6, near: false };
        let old = |k: &PopupKind| matches!(k, PopupKind::Notification { aumid, .. } if aumid == "old");
        let mut q = PopupQueue::default();
        q.push(say("old"), 0, 5000);
        q.drop_those(old, 50);
        q.push(shot.clone(), 100, 0);
        assert_eq!((q.current(101).cloned(), q.any(|k| *k == shot)), (Some(shot.clone()), true));
        // It doesn't come back after the screenshot either.
        assert_eq!(q.current(6_200), None);
        assert!(!q.any(old));
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, 1000);
        q.push(say("old"), 0, 5000);
        q.push(say("new"), 0, 5000);
        // Two of a kind don't wait: the newer one has taken the place.
        assert!(q.any(|k| *k == say("new")) && !q.any(old));
        q.drop_those(|k| matches!(k, PopupKind::Caps(_)), 500);
        assert_eq!((q.current(501).cloned(), q.deadline()), (Some(say("new")), Some(5_500)));
    }

    #[test]
    fn a_device_shows_for_three_seconds() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Bluetooth { name: "Buds".into(), battery: Some(80) }, 0, 1500);
        assert!(q.current(2999).is_some());
        assert!(q.current(3001).is_none());
    }

    #[test]
    fn same_kind_waiting_in_queue_is_updated_in_place() {
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, 1000);
        q.push(PopupKind::Volume { level: 0.1, muted: false }, 0, 1000);
        q.push(PopupKind::Volume { level: 0.9, muted: false }, 10, 1000);
        assert_eq!(q.current(1001), Some(&PopupKind::Volume { level: 0.9, muted: false }));
    }

    #[test]
    fn waiting_notification_is_dropped_when_dnd_turns_on_while_reminders_stay() {
        let notice = PopupKind::Notification { key: Key::nth(1), face: None, app: "Mail".into(), title: "Private".into(), body: "Body".into(), aumid: "a.b".into() };
        let reminder = PopupKind::Reminder { what: "Stand up".into(), when: "10:00".into() };
        let mut q = PopupQueue::default();
        q.push(PopupKind::Volume { level: 0.5, muted: false }, 0, 1000);
        q.push(notice, 100, 1000);
        q.push(reminder.clone(), 200, 1000);

        let no_notices = |k: &PopupKind| !matches!(k, PopupKind::Notification { .. });
        // Still showing volume: no check yet.
        assert_eq!(q.current_allowed(999, no_notices), Some(&PopupKind::Volume { level: 0.5, muted: false }));
        // Volume expires after DND turned on: waiting notification is dropped,
        // and the waiting reminder shows right away with its full duration.
        assert_eq!(q.current_allowed(1000, no_notices), Some(&reminder));
        assert_eq!(q.deadline(), Some(1000 + REMINDER_MS));
    }

    #[test]
    fn waiting_notification_shows_when_dnd_stays_off_and_does_not_recheck_every_frame() {
        let notice = PopupKind::Notification { key: Key::nth(1), face: None, app: "Mail".into(), title: "Hello".into(), body: String::new(), aumid: "a.b".into() };
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, 1000);
        q.push(notice.clone(), 100, 1000);

        let mut checks = 0;
        assert_eq!(q.current_allowed(1000, |_| { checks += 1; true }), Some(&notice));
        assert_eq!(checks, 1);
        assert_eq!(q.deadline(), Some(1000 + 1000));
        // Redraw frames while showing must not re-query Windows.
        for t in [1016, 1500, 1999] {
            assert_eq!(q.current_allowed(t, |_| { checks += 1; false }), Some(&notice));
        }
        assert_eq!(checks, 1);
    }

    #[test]
    fn waiting_notification_alone_leaves_queue_empty_when_suppressed() {
        let notice = PopupKind::Notification { key: Key::nth(1), face: None, app: "Mail".into(), title: "Private".into(), body: String::new(), aumid: "a.b".into() };
        let mut q = PopupQueue::default();
        q.push(PopupKind::Caps(true), 0, 1000);
        q.push(notice, 100, 1000);
        assert_eq!(q.current_allowed(1000, |k| !matches!(k, PopupKind::Notification { .. })), None);
        assert_eq!(q.deadline(), None);
    }

    #[test]
    fn of_messages_that_come_together_each_can_be_read() {
        let say = |id| PopupKind::Notification { key: Key::nth(id), app: "Chat".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None };
        let mut q = PopupQueue::default();
        for id in 1..4 {
            q.push(say(id), 1000, 5000);
        }
        let mut at = |ms| q.current(ms).cloned();
        assert_eq!((at(1000), at(2999)), (Some(say(1)), Some(say(1))));
        assert_eq!((at(3000), at(4999)), (Some(say(2)), Some(say(2))));
        assert_eq!((at(5000), at(9999), at(10_000)), (Some(say(3)), Some(say(3)), None), "the last one has all its time");
        // One that was there long enough makes way at once, and one alone keeps its time.
        q.push(say(4), 20_000, 5000);
        q.push(say(5), 23_000, 5000);
        assert_eq!((q.current(23_000).cloned(), q.deadline()), (Some(say(5)), Some(28_000)));
        // Many go faster.
        for id in 6..12 {
            q.push(say(id), 23_100, 5000);
        }
        assert_eq!(q.deadline(), Some(24_000));
        // The same one once more is no other message.
        let mut q = PopupQueue::default();
        q.push(say(1), 0, 5000);
        q.push(say(1), 1000, 5000);
        assert_eq!((q.deadline(), q.current(6000)), (Some(6000), None));
    }

    #[test]
    fn whoever_points_at_a_message_can_read_it_to_its_end() {
        let notice = PopupKind::Notification { key: Key::nth(1), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None };
        let mut q = PopupQueue::default();
        q.push(notice.clone(), 0, 5000);
        assert!(!q.linger(1_000, LINGER_MS), "there is time enough");
        assert!(q.linger(4_000, LINGER_MS));
        assert_eq!((q.current(5_500).cloned(), q.deadline()), (Some(notice), Some(6_000)));
        let mut q = PopupQueue::default();
        q.push(PopupKind::Volume { level: 0.5, muted: false }, 0, 1500);
        assert!(!q.linger(1_400, LINGER_MS), "the volume has nothing to read");
        assert!(!PopupQueue::default().linger(0, 1));
    }

    #[test]
    fn a_popup_is_as_wide_as_what_it_says_and_a_number_never_moves_it() {
        // Every letter half as wide as it is high.
        let on = |s: &str, size: f32, _: u16| s.chars().count() as f32 * size / 2.0;
        let w = |k: &PopupKind| size(k, &on).0;
        let level = |level, muted| PopupKind::Volume { level, muted };
        assert_eq!(size(&level(0.07, false), &on), size(&level(1.0, false), &on));
        assert_eq!(size(&level(0.07, false), &on), (16.0 + 16.0 + 12.0 + 130.0 + 12.0 + 27.0 + 16.0, 46.0));
        let of = |id, title: &str, body: &str| PopupKind::Notification { key: Key::nth(id), app: "A".into(), title: title.into(), body: body.into(), aumid: String::new(), face: None };
        let say = |title: &str, body: &str| of(1, title, body);
        assert_eq!(size(&say("Anna", "Hi"), &on), (113.0 + 150.0, 62.0), "never narrower");
        assert_eq!(w(&say("Anna", &"x".repeat(200))), 113.0 + 330.0, "never wider");
        assert!(w(&say("Anna", &"x".repeat(40))) > w(&say("Anna", &"x".repeat(30))));
        let code = |copied| PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied };
        assert_eq!((size(&code(false), &on), code(true).same_page(&code(false))), (size(&code(true), &on), true));
        assert!(!say("Anna", "Hi").same_page(&of(2, "Anna", "Hello")) && level(0.2, false).same_page(&level(0.3, true)));
        assert!(say("Anna", "Hi").same_page(&say("Anna", "Hello")), "the same message in other words is written over it");
    }

    #[test]
    fn a_message_that_changes_says_so_in_its_place_and_for_the_time_it_had() {
        let of = |id, words: &str| PopupKind::Notification { key: Key::nth(id), app: "Chat".into(), title: words.into(), body: String::new(), aumid: "chat".into(), face: None };
        let fate = |k: &PopupKind| if k.message() == Some(Key::nth(7)) { Fate::Now(of(7, "v2")) } else { Fate::Same };
        let mut q = PopupQueue::default();
        q.push(of(7, "v1"), 0, 5000);
        assert!(q.revise(1_000, fate));
        assert_eq!((q.current(1_001).cloned(), q.deadline()), (Some(of(7, "v2")), Some(5_000)));
        assert!(!q.revise(1_100, fate), "nothing new");
        // Also while it waits behind the volume.
        let mut q = PopupQueue::default();
        q.push(PopupKind::Volume { level: 0.5, muted: false }, 0, 1000);
        q.push(of(7, "v1"), 0, 5000);
        assert!(!q.revise(500, fate), "what shows is the same");
        assert_eq!((q.current(1_000).cloned(), q.deadline()), (Some(of(7, "v2")), Some(6_000)));
    }

    #[test]
    fn a_message_whose_number_is_anothers_now_goes_and_the_next_one_comes() {
        let of = |id| PopupKind::Notification { key: Key::nth(id), app: "Chat".into(), title: "Hi".into(), body: String::new(), aumid: "chat".into(), face: None };
        let gone = |k: &PopupKind| if k.message().is_some() { Fate::Gone } else { Fate::Same };
        let reminder = PopupKind::Reminder { what: "Stand up".into(), when: "10:00".into() };
        let mut q = PopupQueue::default();
        q.push(of(7), 0, 5000);
        q.push(reminder.clone(), 0, 1000);
        assert!(q.revise(1_000, gone));
        assert_eq!((q.current(1_001).cloned(), q.deadline()), (Some(reminder.clone()), Some(1_000 + REMINDER_MS)));
        q.push(of(7), 1_100, 5000);
        assert!(!q.revise(1_200, gone));
        assert_eq!(q.current(1_000 + REMINDER_MS), None, "nor does it come after what showed");
    }

    #[test]
    fn a_click_ends_on_what_it_began_on() {
        let of = |id, says| PopupKind::Notification { key: Key { says, ..Key::nth(id) }, app: "Chat".into(), title: "Hi".into(), body: String::new(), aumid: "chat".into(), face: None };
        assert!(of(7, 1).answers_for(&of(7, 1)) && !of(7, 2).answers_for(&of(7, 1)) && !of(8, 1).answers_for(&of(7, 1)));
        let code = |copied| PopupKind::Code { key: Key::nth(7), code: "482913".into(), from: "Bank".into(), copied };
        assert!(code(true).answers_for(&code(false)), "pressed twice");
        let agent = |link: &str| PopupKind::Agent { title: "Fix".into(), detail: "asks".into(), link: link.into(), waits: true };
        assert!(agent("a:1").answers_for(&agent("a:1")) && !agent("a:2").answers_for(&agent("a:1")));
        let shot = |near| PopupKind::Shot { file: "a.png".into(), secs: 6, near };
        assert!(shot(true).answers_for(&shot(false)) && !shot(true).answers_for(&of(7, 1)));
    }

    #[test]
    fn the_colour_that_was_picked_is_shown() {
        assert_eq!((colour_of("#FF8000"), colour_of("FF8000"), colour_of("#FF80"), colour_of("#xyxyxy")), (Some(Rgba(0xFF, 0x80, 0, 0xFF)), None, None, None));
    }

    /// Messages, login codes and levels, one below the other, on glass:
    /// `NP_THEME`, `NP_LANG`.
    #[test]
    #[ignore = "a picture to look at"]
    fn picture_popups() {
        use crate::home::shots;
        let code = |copied| PopupKind::Code { key: Key::default(), code: "482913".into(), from: "Bank".into(), copied };
        shots::words();
        let all = [
            PopupKind::Notification { key: Key::nth(1), app: "Chat".into(), title: "Anna".into(), body: "Shall we take the one about the lighthouse next?".into(), aumid: "chat".into(), face: None },
            PopupKind::Notification { key: Key::nth(1), app: "Mail".into(), title: "Hi".into(), body: String::new(), aumid: String::new(), face: None },
            code(false),
            code(true),
            PopupKind::Note { glyph: '\u{E722}', title: "Video call".into(), detail: tr("Camera in use").into() },
            PopupKind::Note { glyph: GLYPH_COLOUR, title: tr("Copied").into(), detail: "#E27D5F".into() },
            PopupKind::Reminder { what: "Dentist".into(), when: "10:00".into() },
            PopupKind::Timer { ms: 1_500_000, focus: true },
            PopupKind::Agent { title: "Payment page".into(), detail: tr("Waiting for your answer").into(), link: "x".into(), waits: true },
            PopupKind::Error("line 3: expected a value".into()),
            PopupKind::Volume { level: 0.42, muted: false },
            PopupKind::Volume { level: 0.42, muted: true },
            PopupKind::Brightness(100),
            PopupKind::Mic(true),
            PopupKind::Caps(true),
        ];
        let (w, rows) = (480.0, all.len() as f32);
        shots::take("popups", (w, 12.0 + rows * 74.0), |p| {
            let icon = crate::ui::painter::shot::app_icon(p, 68, '\u{E8BD}', Rgba(0x3B, 0x82, 0xF6, 0xFF));
            crate::ui::app_icons::pretend("chat", false, icon);
            for (i, k) in all.iter().enumerate() {
                let (pw, ph) = size(k, &|s, size, weight| p.text_width(s, &TextStyle { size, weight, ..TextStyle::default() }));
                let r = RectF { x: ((w - pw) / 2.0).round(), y: 12.0 + i as f32 * 74.0, w: pw, h: ph };
                shots::glass(p, r, (ph / 2.0).min(24.0));
                draw(p, r, k, &mut Vec::new());
            }
        });
    }
}
