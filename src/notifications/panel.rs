//! The Notifications tab: what Windows' notification centre holds, those of an
//! app together. Click opens what it is about, × dismisses (in Windows too). A
//! login code in a message is offered to copy; it is never written down
//! anywhere. Home shows the same list.

use std::collections::{HashMap, HashSet};

use super::windows_settings::{self, Allowed};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetTickCount64;

use smooth_core::config::Agents;

use super::activator::{self, Click, Handed};
use super::banner;
use super::listener::{self, Listener, has_package_identity};
use super::store::{DismissTracker, Key, NotifItem, NotifStore, is_muted, muted_with};
use super::swipe::{Lift, Swipe};

use crate::clipboard::panel::relative_time;
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{ClosedLine, Ctx, HomePart, Panel, PanelId, StripIndicator};
use crate::popups::{COPIED_MS, Fate, GLYPH_CODE, GLYPH_COPIED, GLYPH_COPY, PopupKind, spaced};
use crate::setup::identity::{self, Outcome};
use crate::ui::app_icons;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;
use crate::ui::pointed::Pointed;

const HEAD_H: f32 = 28.0;
/// The name of an app over its messages, where it has many of them.
const GROUP_H: f32 = 26.0;
const MANY: usize = 3;
const ITEM_H: f32 = 62.0;
/// The line under the last one on Home.
const FOOT_H: f32 = 34.0;
const WHEEL_STEP: f32 = ITEM_H;
const CLEAR_CONFIRM_MS: u64 = 3000;
/// How long an optimistic DND toggle holds before snapping back to live OS state.
const DND_PENDING_MS: u64 = 2500;
const GLYPH_BELL: char = '\u{EA8F}';
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_DOT: char = '\u{E91F}';
const GLYPH_MUTE: char = '\u{E7ED}';
/// Quiet Hours crescent moon glyph (present in both Segoe Fluent Icons and Win10 MDL2).
const GLYPH_DND: char = '\u{E708}';
/// The same words again within this time are said once: an app, and the phone
/// that shows the same message.
const SAID_MS: u64 = 4000;
/// So long after it came a login code stands on the closed island, the popup's
/// time included.
const CODE_MS: u64 = 45_000;
/// T3 Code's agents are told about by `ai`, which knows what they ask.
const AGENTS_APP: &str = "T3 Code";
/// Windows' page where reading notifications is allowed.
const ACCESS_PAGE: &str = "ms-settings:privacy-notifications";
/// The button at the end of a message with a login code (DIP).
const CODE_H: f32 = 24.0;
const CODE_TEXT: f32 = 12.0;

/// What is done with one message names it by its `Key`: the list may have
/// changed since it was drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotifAction {
    Open(Key),
    Dismiss(Key),
    DismissAll,
    /// Toggle Windows Do Not Disturb (Quiet Hours) on/off.
    ToggleDnd,
    /// Never pop up this item's app again.
    Mute(Key),
    /// Copy the login code in this message.
    CopyCode(Key),
    /// The code was copied elsewhere (from its popup).
    CodeTaken,
    /// Windows' page with the switch for it.
    AllowInWindows,
    /// Get the identity Windows asks for.
    SetUp,
}

/// Where the panel stands with Windows.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Access {
    /// Only a package identity helps, and the exe has none yet.
    NoIdentity,
    /// It is getting one.
    SettingUp,
    Waiting,
    /// Windows says no. `set_up`: an identity may be another way.
    Denied { set_up: bool },
    Allowed,
}

impl Access {
    /// Windows doesn't let us read. On Windows 11 its switch is all it takes,
    /// so the identity, for which it asks for an administrator, comes second.
    fn refused(identity: bool, win11: bool) -> Access {
        match (identity, win11) {
            (false, false) => Access::NoIdentity,
            _ => Access::Denied { set_up: !identity },
        }
    }

    fn refused_now() -> Access {
        Access::refused(has_package_identity(), crate::winver::is_11())
    }
}

/// A login code that has just come.
#[derive(Clone, Debug, PartialEq)]
struct Offer {
    key: Key,
    code: String,
    from: String,
    until: u64,
}

/// What the settings, and Windows just now, say about popups.
#[derive(Clone, Copy, Default)]
struct Rules<'a> {
    muted: &'a [String],
    /// Also from apps whose banners are off in Windows.
    without_banners: bool,
    popups: bool,
    /// Windows wants quiet.
    suppressed: bool,
    codes: bool,
    /// T3 Code's agents speak for themselves.
    agents: bool,
}

/// Items that should pop up: new since the last list, not muted, and only
/// after the first list (what was already there at start isn't news).
/// `known`: those there were (`Key::whose`), so one whose words changed isn't
/// new, but another sender's under the same number is. `banner`: whether
/// Windows lets the item's app show banners.
pub fn new_popups<'a>(known: &HashSet<(u32, u64)>, items: &'a [NotifItem], muted: &[String], primed: bool, banner: &dyn Fn(&NotifItem) -> bool) -> Vec<&'a NotifItem> {
    if !primed {
        return Vec::new();
    }
    items.iter().filter(|i| !known.contains(&i.key().whose()) && !is_muted(&i.app, muted) && banner(i)).collect()
}

/// Those Windows has a banner for as well, now: which are new, say something new
/// or were sent once more. `there`: the numbers of those it lets have one.
fn with_banners<'a>(before: &NotifStore, items: &'a [NotifItem], there: &HashSet<u32>) -> Vec<&'a NotifItem> {
    let is_news = |i: &&NotifItem| before.find(i.key()).is_none_or(|old| (old.key(), old.at_ms) != (i.key(), i.at_ms));
    items.iter().filter(|i| there.contains(&i.id)).filter(is_news).collect()
}

/// Where a click on a message leads.
#[derive(Clone, Debug, PartialEq)]
enum Way<'a> {
    /// An address the message gives itself.
    Link(&'a str),
    /// The place in its app that belongs to it, if the app goes by its name.
    Named(&'a str),
    App,
    Nowhere,
}

fn way(i: &NotifItem) -> Way<'_> {
    match (&i.link, &i.tag) {
        (Some(link), _) => Way::Link(link),
        _ if i.aumid.is_empty() => Way::Nowhere,
        (None, Some(tag)) => Way::Named(tag),
        (None, None) => Way::App,
    }
}

/// So long a click that was passed on isn't passed on again, if the app hasn't
/// answered; after that, somebody who clicks once more means it.
const PASSED_MS: u64 = 10_000;

/// What became of a click on a message.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Opened {
    /// It is there, or on its way.
    Yes,
    /// It says something else by now, or its number is another one's: nothing is
    /// opened that wasn't clicked, and nothing taken away.
    Stale,
    /// It isn't there any more.
    Gone,
}

/// Whether the panel should queue popup banners for new notifications.
fn allow_popups(cfg_enabled: bool, suppressed: bool) -> bool {
    cfg_enabled && !suppressed
}

/// Resolves displayed DND state from live OS state and an optional in-flight
/// optimistic toggle `(target, started_ms)`.
fn resolve_dnd_state(pending: &mut Option<(bool, u64)>, os_dnd: bool, now_ms: u64) -> bool {
    if let Some((target, at)) = *pending {
        if os_dnd == target || now_ms.saturating_sub(at) >= DND_PENDING_MS {
            *pending = None;
            return os_dnd;
        }
        return target;
    }
    os_dnd
}

/// Layout choice for the Do Not Disturb header button next to the Clear All button.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DndButton {
    Full(RectF),
    Compact(RectF),
    Hidden,
}

fn layout_dnd_button(left_end: f32, right_edge: f32, y: f32, h: f32, label_w: f32) -> DndButton {
    let avail = (right_edge - left_end).max(0.0);
    let full_w = label_w + 35.0;
    let compact_w = 28.0;
    if full_w <= avail {
        DndButton::Full(RectF { x: right_edge - full_w, y, w: full_w, h })
    } else if compact_w <= avail {
        DndButton::Compact(RectF { x: right_edge - compact_w, y, w: compact_w, h })
    } else {
        DndButton::Hidden
    }
}

/// The badge on the closed island counts at most this many (#73).
const BADGE_MOST: usize = 9;

/// The small count on the closed island; none while all are read.
fn unread_badge(n: usize) -> Option<String> {
    match n {
        0 => None,
        n if n > BADGE_MOST => Some(format!("{BADGE_MOST}+")),
        n => Some(n.to_string()),
    }
}

/// A card in view as last drawn: all of it, and the part the list shows.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Card {
    key: Key,
    whole: RectF,
    seen: RectF,
    /// Where its login code is copied.
    code: Option<RectF>,
}

/// The card a press at (`x`, `y`) may swipe: in its shown part, and not on
/// its buttons (placed by the whole card, scrolled partly out of view or not).
fn card_at(cards: &[Card], x: f32, y: f32) -> Option<Card> {
    cards.iter().copied().find(|c| c.seen.contains(x, y) && !card_buttons(c.whole).iter().chain(&c.code).any(|b| b.contains(x, y)))
}

/// The buttons of a card.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Button {
    Mute,
    Close,
    Code,
}

/// The button at (`x`, `y`), and whose it is.
fn button_at(cards: &[Card], x: f32, y: f32) -> Option<(Key, Button)> {
    let c = cards.iter().find(|c| c.seen.contains(x, y))?;
    let [mute, close] = card_buttons(c.whole);
    // The code is drawn first, so a press where they touch is the button's.
    let all = [(Some(mute), Button::Mute), (Some(close), Button::Close), (c.code, Button::Code)];
    all.into_iter().find(|(r, _)| r.is_some_and(|r| r.contains(x, y))).map(|(_, b)| (c.key, b))
}

/// A press on one of them. The list may move under it: it counts only where it
/// is let go on the same button of the same message.
#[derive(Clone, Copy)]
struct Held {
    on: (Key, Button),
    at: (f32, f32),
}

/// A card's mute and close buttons, at its end.
fn card_buttons(r: RectF) -> [RectF; 2] {
    let at = |from_right: f32| RectF { x: r.x + r.w - from_right, y: r.y + 5.0, w: BUTTON, h: BUTTON };
    [at(2.0 * BUTTON + 4.0), at(BUTTON + 4.0)]
}

const BUTTON: f32 = 28.0;

/// How high the messages of one app are, with its name over many of them.
fn group_height(n: usize) -> f32 {
    n as f32 * ITEM_H + if n >= MANY { GROUP_H } else { 0.0 }
}

/// Total height of the grouped list.
pub fn list_height(groups: &[(String, Vec<&NotifItem>)]) -> f32 {
    groups.iter().map(|(_, v)| group_height(v.len())).sum()
}

/// The picture of who wrote it, or of the app, in a notification's row (DIP).
const APP_ICON: f32 = 32.0;

pub struct NotifPanel {
    store: NotifStore,
    access: Access,
    listener: Option<Listener>,
    primed: bool,
    /// New since the tab was last open, and still there: one that was opened
    /// from its popup, or read on the phone, needn't be looked for.
    unread: HashSet<u32>,
    is_open: bool,
    scroll: f32,
    clear_armed: Option<u64>,
    popups: Vec<PopupKind>,
    /// A card being pressed or swiped (#73).
    swipe: Option<Swipe>,
    /// A card's button that is pressed.
    held: Option<Held>,
    /// The cards in view as last drawn, to find the one pressed.
    cards: Vec<Card>,
    /// Recently dismissed IDs suppressed against stale async WinRT snapshots.
    dismissed: DismissTracker,
    /// Windows Do Not Disturb (Quiet Hours) state shown on the header pill.
    dnd: bool,
    /// Optimistic DND toggle state while COM finishes applying the change.
    dnd_pending: Option<(bool, u64)>,
    /// What popped up last, and when.
    said: Option<(String, u64)>,
    /// The login code the closed island offers.
    offer: Option<Offer>,
    /// The message whose code was copied, and when.
    copied: Option<(Key, u64)>,
    /// The row the pointer is on has buttons.
    pointed: Pointed,
    /// Tells an app which of its messages was clicked; it answers later.
    tell: Box<dyn Fn(Click)>,
    /// What they were told and haven't answered yet, and since when.
    passed: Vec<(Click, u64)>,
}

impl NotifPanel {
    pub fn new(ctx_tx: &crate::events::EventSender) -> Self {
        app_icons::start(ctx_tx.clone());
        let tx = ctx_tx.clone();
        NotifPanel {
            listener: Some(Listener::start(ctx_tx.clone())),
            dnd: windows_settings::do_not_disturb(),
            tell: Box::new(move |c| activator::click(c, tx.clone())),
            ..Self::bare()
        }
    }

    /// Without anything that reads.
    fn bare() -> Self {
        NotifPanel {
            store: NotifStore::default(),
            access: Access::Waiting,
            listener: None,
            primed: false,
            unread: HashSet::new(),
            is_open: false,
            scroll: 0.0,
            clear_armed: None,
            popups: Vec::new(),
            swipe: None,
            held: None,
            cards: Vec::new(),
            dismissed: DismissTracker::default(),
            dnd: false,
            dnd_pending: None,
            said: None,
            offer: None,
            copied: None,
            pointed: Pointed::default(),
            tell: Box::new(|_| {}),
            passed: Vec::new(),
        }
    }

    /// With something made up in it.
    #[cfg(test)]
    pub fn for_picture(vi: bool) -> Self {
        let now = now_unix_ms();
        let of = |id: u32, app: &str, title: &str, en: &str, there: &str| NotifItem {
            id,
            app: app.into(),
            aumid: app.into(),
            title: title.into(),
            body: if vi { there } else { en }.into(),
            at_ms: now - i64::from(id) * 240_000,
            ..NotifItem::default()
        };
        let mut n = NotifPanel { access: Access::Allowed, primed: true, ..NotifPanel::bare() };
        let face = Some(smooth_core::toast::Face { path: "anna".into(), round: true });
        n.store.items = vec![
            NotifItem { face, ..of(0, "Chat", "Anna", "Shall we take the one about the lighthouse next? I could bring it along tomorrow.", "Lần tới mình đọc cuốn về ngọn hải đăng nhé? Mai mình mang theo được đấy.") },
            NotifItem { code: Some("482913".into()), ..of(1, "Mail", "Bank", "Your login code is 482913. Don't give it to anybody.", "Mã đăng nhập của bạn là 482913. Đừng đưa cho ai.") },
            of(2, "Mail", "Book club", "Two seats, row F. Doors open at 19:30.", "Hai ghế, hàng F. Mở cửa lúc 19:30."),
        ];
        n.unread.extend([0, 1]);
        n
    }

    fn refresh_dnd(&mut self) {
        let os_dnd = windows_settings::do_not_disturb();
        self.dnd = resolve_dnd_state(&mut self.dnd_pending, os_dnd, tick_ms());
    }

    fn take_list(&mut self, items: &[NotifItem], ctx: &Ctx) {
        let now_ms = tick_ms();
        let os_dnd = windows_settings::do_not_disturb();
        let user_quiet = windows_settings::user_notification_state_quiet();
        let suppressed = windows_settings::popups_suppressed(os_dnd, user_quiet) || crate::widgets::timer::focusing();
        self.dnd = resolve_dnd_state(&mut self.dnd_pending, os_dnd, now_ms);

        // What was turned off in Windows stays off here too.
        let mut looked: HashMap<String, Allowed> = HashMap::new();
        let mut allowed = |i: &NotifItem| *looked.entry(i.aumid.clone()).or_insert_with(|| windows_settings::for_app(&i.aumid));
        let rules = Rules {
            muted: &ctx.cfg.notifications.muted_apps,
            without_banners: ctx.cfg.notifications.without_banners,
            popups: ctx.cfg.popups.notifications,
            suppressed,
            codes: ctx.cfg.notifications.codes,
            agents: ctx.cfg.popups.agents != Agents::Off,
        };
        self.apply_snapshot(items, now_ms, &rules, &mut allowed);
    }

    fn apply_snapshot(&mut self, items: &[NotifItem], now_ms: u64, rules: &Rules, policy: &mut dyn FnMut(&NotifItem) -> Allowed) {
        let live = self.dismissed.filter(items.to_vec(), now_ms);
        let mut kept = Vec::with_capacity(live.len());
        let (mut banners, mut shown_there) = (HashSet::new(), HashSet::new());
        for mut item in live {
            if !rules.codes {
                item.code = None;
            }
            let allow = policy(&item);
            if allow == Allowed::Nothing {
                continue;
            }
            if windows_settings::pops(allow, rules.without_banners) {
                banners.insert(item.id);
            }
            if allow == Allowed::Banner {
                shown_there.insert(item.id);
            }
            kept.push(item);
        }
        if self.primed {
            with_banners(&self.store, &kept, &shown_there).into_iter().for_each(banner::note);
        }
        let known: HashSet<(u32, u64)> = self.store.items.iter().map(|i| i.key().whose()).collect();
        let mut fresh = new_popups(&known, &kept, rules.muted, self.primed, &|i| banners.contains(&i.id));
        // The newest last: it takes the place of those before it.
        fresh.sort_by_key(|i| (i.at_ms, i.id));
        for i in &fresh {
            self.pop_up(i, now_ms, rules);
        }
        // One that is gone needn't be looked for any more, though another
        // sender's may have its number.
        let ids: HashSet<u32> = kept.iter().map(|i| i.id).collect();
        let stay: HashSet<u32> = kept.iter().filter(|i| known.contains(&i.key().whose())).map(|i| i.id).collect();
        self.unread.retain(|id| stay.contains(id));
        if !self.is_open {
            self.unread.extend(fresh.iter().map(|i| i.id));
        }
        self.store.sync(&ids);
        for i in kept {
            self.store.upsert(i);
        }
        // So is a code whose message is gone, or says another one.
        self.offer = self.offer.take().and_then(|o| {
            let code = self.store.find(o.key)?.code.clone()?;
            Some(Offer { code, ..o })
        });
        // Each picture takes memory: it goes with the last message it is for.
        app_icons::keep_faces(&self.store.items.iter().filter_map(|i| i.face.as_ref()).map(|f| f.path.as_str()).collect());
        self.primed = true;
    }

    /// A new message: its popup, or that of the login code in it, for which
    /// somebody waits, so it shows even while Windows wants quiet.
    fn pop_up(&mut self, i: &NotifItem, now_ms: u64, rules: &Rules) {
        let words = format!("{}\n{}", i.title, i.body);
        let again = self.said.as_ref().is_some_and(|(last, at)| *last == words && now_ms.saturating_sub(*at) < SAID_MS);
        self.said = Some((words, now_ms));
        if again {
            return banner::repeats(i.key());
        }
        if rules.agents && i.app.starts_with(AGENTS_APP) {
            return banner::shown(i.key());
        }
        // Better answered in Windows' banner, if that is there.
        if i.answer && banner::says(i.key()) {
            return;
        }
        if let Some(popup) = Self::code_popup(i) {
            if let PopupKind::Code { code, from, .. } = &popup {
                self.offer = Some(Offer { key: i.key(), code: code.clone(), from: from.clone(), until: now_ms + CODE_MS });
            }
            self.popups.push(popup);
        } else if allow_popups(rules.popups, rules.suppressed) {
            self.popups.push(Self::words_popup(i));
        }
    }

    /// The popup of the login code in `i`, if there is one.
    fn code_popup(i: &NotifItem) -> Option<PopupKind> {
        let from = if i.title.is_empty() { &i.app } else { &i.title };
        i.code.as_ref().map(|code| PopupKind::Code { key: i.key(), code: code.clone(), from: from.clone(), copied: false })
    }

    /// The popup of what `i` says.
    fn words_popup(i: &NotifItem) -> PopupKind {
        PopupKind::Notification {
            key: i.key(),
            face: i.face.clone(),
            app: i.app.clone(),
            title: i.title.clone(),
            body: i.body.clone(),
            aumid: i.aumid.clone(),
        }
    }

    /// The closed island offers the code of `key` no longer.
    fn forget_offer(&mut self, key: Key) {
        self.offer = self.offer.take().filter(|o| !o.key.same_message(key));
    }

    /// Copies the code in `key`, marked as private, so that neither our history
    /// nor Windows' keeps it.
    fn copy_code(&mut self, key: Key, hwnd: windows::Win32::Foundation::HWND) {
        use crate::clipboard::watch::{Payload, write};
        let Some(code) = self.store.find(key).filter(|i| i.key() == key).and_then(|i| i.code.as_deref()) else { return };
        match write(hwnd, Payload::Text(code), true) {
            Ok(()) => {
                self.copied = Some((key, tick_ms()));
                self.forget_offer(key);
            }
            // Never the code itself.
            Err(e) => crate::log::debug(&format!("copying a login code failed: {e}")),
        }
    }

    /// Whether the code in `key` was copied a moment ago.
    fn was_copied(&self, key: Key) -> bool {
        self.copied.is_some_and(|(c, at)| c == key && tick_ms().saturating_sub(at) < COPIED_MS)
    }

    /// Opens what `key` is about, as it was when it was clicked: where it says
    /// itself, or its app. It is then read and leaves the list, as in Windows'
    /// notification centre (#73).
    fn open(&mut self, key: Key) -> Opened {
        let Some(i) = self.store.items.iter().find(|i| i.id == key.id) else { return Opened::Gone };
        if i.key() != key {
            return Opened::Stale;
        }
        // The link is one anybody can open (`toast::link`), and the app is
        // checked and opened as a shell item, never as a command line.
        match way(i) {
            Way::Link(link) => crate::controls::system::open(link),
            Way::Named(tag) => {
                let click = Click { key, aumid: i.aumid.clone(), app: i.app.clone(), tag: tag.to_string() };
                self.pass_on(click, tick_ms());
                // It stays until the app has it: told that it was taken away, the
                // app might forget what it was about.
                return Opened::Yes;
            }
            Way::App => crate::search::running::go_to(&i.aumid, &i.app),
            Way::Nowhere => {}
        }
        self.dismiss(key);
        Opened::Yes
    }

    /// Tells the app of a click, once.
    fn pass_on(&mut self, click: Click, now_ms: u64) {
        self.passed.retain(|(_, at)| now_ms.saturating_sub(*at) < PASSED_MS);
        if self.passed.iter().any(|(c, _)| c.key == click.key) {
            return;
        }
        self.passed.push((click.clone(), now_ms));
        (self.tell)(click);
    }

    /// The app was told, or couldn't be. What was clicked is read then and leaves
    /// the list, if it is still the same. Some: the app to go to instead, by its
    /// id and its name.
    fn told(&mut self, key: Key, handed: Handed) -> Option<(String, String)> {
        let at = self.passed.iter().position(|(c, _)| c.key == key)?;
        let (click, _) = self.passed.remove(at);
        if handed == Handed::Unknown {
            return None;
        }
        if self.store.find(key).is_some_and(|i| i.key() == key) {
            self.dismiss(key);
        }
        (handed == Handed::No).then_some((click.aumid, click.app))
    }

    /// Takes this message away, whatever it says by now, but never another one
    /// that has its number.
    fn dismiss(&mut self, key: Key) {
        if self.store.find(key).is_none() {
            return;
        }
        self.forget_offer(key);
        self.unread.remove(&key.id);
        self.store.remove(key.id);
        self.dismissed.mark(key.id, Some(key.from), tick_ms());
        if let Some(l) = &self.listener {
            l.dismiss(key);
        }
    }

    /// No popups any more from the app this message is from. False: it is gone.
    fn mute(&mut self, key: Key, muted: &[String]) -> bool {
        let Some(app) = self.store.find(key).map(|i| i.app.clone()) else { return false };
        let list = muted_with(muted, &app);
        if let Err(e) = crate::settings::edit::save_key("notifications", "muted_apps", &crate::settings::edit::toml_array(&list)) {
            crate::log::debug(&format!("mute failed: {e}"));
        }
        true
    }

    /// Buttons in the middle of `r`, the first one is meant to be pressed.
    fn draw_buttons(p: &mut Painter, r: RectF, buttons: &[(&str, NotifAction)], hits: &mut Vec<HitRegion>) {
        const GAP: f32 = 8.0;
        let widths: Vec<f32> = buttons.iter().map(|(label, _)| parts::button_width(p, None, label).max(92.0)).collect();
        let all = widths.iter().sum::<f32>() + GAP * (widths.len().saturating_sub(1)) as f32;
        let mut x = r.x + (r.w - all) / 2.0;
        for (i, ((label, action), w)) in buttons.iter().zip(widths).enumerate() {
            let b = RectF { x, w, ..r };
            parts::button(p, b, if i == 0 { parts::Kind::Primary } else { parts::Kind::Normal }, None, label);
            hits.push(HitRegion { rect: b, action: Action::Notif(*action), drag: false });
            x += w + GAP;
        }
    }

    /// The button that `h` pressed, if the pointer is still on it where the
    /// cards are now.
    fn let_go_on(&self, h: &Held) -> Option<(Key, Button)> {
        button_at(&self.cards, h.at.0, h.at.1).filter(|(key, b)| *b == h.on.1 && key.same_message(h.on.0))
    }

    /// Why there is no list, and what helps; false when there may be one.
    fn draw_trouble(&self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) -> bool {
        let (title, sub, buttons): (_, _, &[(&str, NotifAction)]) = match self.access {
            Access::NoIdentity => (tr("Notifications need your permission"), tr("Windows asks once; Halong then restarts"), &[(tr("Set up"), NotifAction::SetUp)]),
            Access::SettingUp => (tr("Setting up"), tr("Say Yes when Windows asks"), &[]),
            Access::Denied { set_up } => {
                let both = [(tr("Open Windows settings"), NotifAction::AllowInWindows), (tr("Set up"), NotifAction::SetUp)];
                self.draw_away(p, area, tr("Notification access is off"), tr("Allow it in Windows Settings › Privacy & security › Notifications"), &both[..if set_up { 2 } else { 1 }], hits);
                return true;
            }
            Access::Waiting | Access::Allowed => return false,
        };
        self.draw_away(p, area, title, sub, buttons, hits);
        true
    }

    fn draw_away(&self, p: &mut Painter, area: RectF, title: &str, sub: &str, buttons: &[(&str, NotifAction)], hits: &mut Vec<HitRegion>) {
        const H: f32 = 32.0;
        if buttons.is_empty() {
            return crate::home::empty(p, area, GLYPH_BELL, title, sub);
        }
        crate::home::empty(p, RectF { h: area.h - H - 6.0, ..area }, GLYPH_BELL, title, sub);
        let y = area.y + ((area.h - H - 6.0 + 78.0) / 2.0 + 8.0).min(area.h - H);
        Self::draw_buttons(p, RectF { y, h: H, ..area }, buttons, hits);
    }

    fn draw_head(&self, p: &mut Painter, r: RectF, count: usize, hits: &mut Vec<HitRegion>) {
        let (ink, dim, accent) = (p.theme.text, p.theme.dim(), p.theme.accent);
        let t = TextStyle { size: 14.0, weight: 600, color: ink, ..TextStyle::default() };
        let title = tr("Notifications");
        let tw = p.text_width(title, &t).ceil().min(r.w * 0.45);
        p.text(title, RectF { w: tw + 2.0, ..r }, &t);
        let c = TextStyle { size: 12.0, color: dim, ..TextStyle::default() };
        let count_text = count.to_string();
        let count_x = r.x + tw + 8.0;
        let count_w = p.text_width(&count_text, &c).ceil().max(14.0);
        p.text(&count_text, RectF { x: count_x, w: count_w + 4.0, ..r }, &c);
        let left_end = count_x + count_w + 10.0;

        let mut right_edge = r.x + r.w;
        if count > 0 {
            right_edge = self.draw_clear(p, r, right_edge, hits) - 6.0;
        }

        let (dnd_fg, dnd_bg) = if self.dnd { (p.theme.on_accent(), accent) } else { (dim, p.theme.track()) };
        let dnd_label = tr("Do not disturb");
        let dnd_st = TextStyle { size: 12.0, weight: 600, color: dnd_fg, align: Align::Left, ..TextStyle::default() };
        let label_w = p.text_width(dnd_label, &dnd_st).ceil();
        let round = parts::round(r.h);
        match layout_dnd_button(left_end, right_edge, r.y, r.h, label_w) {
            DndButton::Full(b) => {
                p.round_rect(b, round, dnd_bg);
                p.icon(GLYPH_DND, RectF { x: b.x + 8.0, w: 13.0, ..b }, 11.5, dnd_fg);
                p.text(dnd_label, RectF { x: b.x + 25.0, w: label_w + 2.0, ..b }, &dnd_st);
                hits.push(HitRegion { rect: b, action: Action::Notif(NotifAction::ToggleDnd), drag: false });
            }
            DndButton::Compact(b) => {
                p.round_rect(b, round, dnd_bg);
                p.icon(GLYPH_DND, b, 12.0, dnd_fg);
                hits.push(HitRegion { rect: b, action: Action::Notif(NotifAction::ToggleDnd), drag: false });
            }
            DndButton::Hidden => {}
        }
    }

    /// "Clear all", which asks once more, with its end at `right`. Where it begins.
    fn draw_clear(&self, p: &mut Painter, r: RectF, right: f32, hits: &mut Vec<HitRegion>) -> f32 {
        let armed = self.clear_armed.is_some_and(|t| tick_ms().saturating_sub(t) <= CLEAR_CONFIRM_MS);
        let (label, ink) = if armed { (tr("Clear all?"), p.theme.bad()) } else { (tr("Clear all"), p.theme.dim()) };
        let st = TextStyle { size: 12.0, weight: 600, color: ink, align: Align::Center, ..TextStyle::default() };
        // As wide with the question as without: it is clicked twice.
        let w = [tr("Clear all?"), tr("Clear all")].map(|l| p.text_width(l, &st).ceil()).into_iter().fold(0.0, f32::max) + 24.0;
        let b = RectF { x: right - w, w, ..r };
        p.round_rect(b, parts::round(r.h), if armed { ink.alpha(0.18) } else { p.theme.track() });
        p.text(label, b, &st);
        hits.push(HitRegion { rect: b, action: Action::Notif(NotifAction::DismissAll), drag: false });
        b.x
    }

    /// The button that copies a message's code, at the lower right of its card
    /// `r`. How far left it reaches is left to the words.
    fn draw_code(&self, p: &mut Painter, r: RectF, key: Key, code: &str, hits: &mut Vec<HitRegion>) -> RectF {
        let copied = self.was_copied(key);
        let st = TextStyle { size: CODE_TEXT, weight: 600, color: p.theme.text, ..TextStyle::default() };
        let words = spaced(code);
        let w = p.text_width(&words, &st).ceil();
        let b = RectF { x: r.x + r.w - 4.0 - (w + 38.0), y: r.y + r.h - 4.0 - CODE_H, w: w + 38.0, h: CODE_H };
        p.round_rect(b, CODE_H / 2.0, p.theme.track());
        p.text(&words, RectF { x: b.x + 11.0, w: w + 2.0, ..b }, &st);
        let ink = if copied { p.theme.good() } else { p.theme.accent };
        p.icon(if copied { GLYPH_COPIED } else { GLYPH_COPY }, RectF { x: b.x + b.w - 24.0, w: 16.0, ..b }, 11.0, ink);
        hits.push(HitRegion { rect: b, action: Action::Notif(NotifAction::CopyCode(key)), drag: false });
        b
    }

    /// Draws one, and says where its code is copied. `on`: with its buttons.
    fn draw_item(&self, p: &mut Painter, r: RectF, it: &NotifItem, on: bool, now: i64, hits: &mut Vec<HitRegion>) -> Option<RectF> {
        let key = it.key();
        // A card being swiped follows the pointer.
        let r = match self.swipe.filter(|s| s.key().same_message(key)) {
            Some(s) => RectF { x: r.x + s.offset(), ..r },
            None => r,
        };
        p.light_as(RectF { y: r.y + 1.0, h: r.h - 2.0, ..r }, parts::ROW);
        hits.push(HitRegion { rect: r, action: Action::Notif(NotifAction::Open(key)), drag: false });
        // The picture of who wrote it, or the app's own, says who sent it (#24).
        let pic = RectF { x: r.x + 8.0, y: r.y + (r.h - APP_ICON) / 2.0, w: APP_ICON, h: APP_ICON };
        if !app_icons::sender(p, &it.aumid, it.face.as_ref(), pic, pic) {
            parts::letter(p, pic, &it.app);
        }
        let code = it.code.as_ref().map(|c| self.draw_code(p, r, key, c, hits));
        let [mute, close] = card_buttons(r);
        let x = pic.x + pic.w + 12.0;
        let w = (mute.x - 6.0 - x).max(0.0);
        let title = if it.title.is_empty() { &it.app } else { &it.title };
        p.text(title, RectF { x, y: r.y + 6.0, w, h: 20.0 }, &TextStyle { size: 13.0, weight: 600, color: p.theme.text, ..TextStyle::default() });
        let body: String = if it.body.is_empty() { it.app.clone() } else { it.body.split_whitespace().take(80).collect::<Vec<_>>().join(" ") };
        let words_w = code.map_or(w, |b| w.min(b.x - 8.0 - x)).max(0.0);
        let st = TextStyle { size: 12.0, color: p.theme.dim(), ellipsis: false, ..TextStyle::default() };
        let place = RectF { x, y: r.y + 25.0, w: words_w, h: 32.0 };
        if let Some(lines) = p.lines(&body, words_w, &st).filter(|_| words_w > 0.0) {
            p.push_clip(place);
            p.draw_lines(&lines, place.x, place.y, st.color);
            p.pop_clip();
            p.say(place, &body);
        }
        if on {
            parts::icon_button(p, mute, GLYPH_MUTE);
            parts::icon_button(p, close, GLYPH_CLOSE);
        } else {
            let age = TextStyle { size: 11.5, color: p.theme.faint(), align: Align::Right, ..TextStyle::default() };
            p.text(&relative_time(now, it.at_ms), RectF { x: mute.x, y: r.y + 8.0, w: r.x + r.w - 8.0 - mute.x, h: 16.0 }, &age);
        }
        hits.push(HitRegion { rect: mute, action: Action::Notif(NotifAction::Mute(key)), drag: false });
        hits.push(HitRegion { rect: close, action: Action::Notif(NotifAction::Dismiss(key)), drag: false });
        code
    }

    /// The messages in `list`; `foot`: with "Clear all" under the last one.
    fn draw_list(&mut self, p: &mut Painter, list: RectF, foot: bool, hits: &mut Vec<HitRegion>) {
        let mut pointed = std::mem::take(&mut self.pointed);
        pointed.begin();
        let groups = self.store.grouped();
        if groups.is_empty() {
            self.pointed = pointed;
            return if listener::unreadable() {
                crate::home::empty(p, list, GLYPH_BELL, tr("Notifications can't be read"), tr("This Windows keeps them in another way than expected"));
            } else {
                crate::home::empty(p, list, GLYPH_BELL, tr("You're all caught up"), tr("New notifications from your apps show up here"));
            };
        }
        let all = list_height(&groups) + if foot { FOOT_H } else { 0.0 };
        self.scroll = self.scroll.clamp(0.0, (all - list.h).max(0.0));
        crate::ui::scroll::report(list, self.scroll, all, false, WHEEL_STEP);
        let now = now_unix_ms();
        let dim = p.theme.dim();
        let from = hits.len();
        p.push_clip(list);
        let mut y = list.y - self.scroll;
        let mut cards = Vec::new();
        for (app, items) in &groups {
            if items.len() >= MANY {
                let st = TextStyle { size: 12.0, weight: 600, color: dim, ..TextStyle::default() };
                p.text(app, RectF { x: list.x + 8.0, y, w: list.w - 16.0, h: GROUP_H }, &st);
                y += GROUP_H;
            }
            for it in items {
                let r = RectF { x: list.x, y, w: list.w, h: ITEM_H };
                if r.y + r.h > list.y && r.y < list.y + list.h {
                    let seen = RectF { y: r.y.max(list.y), h: (r.y + r.h).min(list.y + list.h) - r.y.max(list.y), ..r };
                    let on = pointed.row(seen);
                    let code = self.draw_item(p, r, it, on, now, hits);
                    cards.push(Card { key: it.key(), whole: r, seen, code });
                }
                y += ITEM_H;
            }
        }
        if foot && y < list.y + list.h - 6.0 {
            let w = parts::button_width(p, None, tr("Clear all?")) + 12.0;
            let b = RectF { x: list.x + (list.w - w) / 2.0, y: y + 3.0, w, h: 28.0 };
            self.draw_clear(p, b, b.x + w, hits);
        }
        p.pop_clip();
        clip_list_hits(hits, from, list);
        self.cards = cards;
        self.pointed = pointed;
    }
}

impl Panel for NotifPanel {
    fn id(&self) -> PanelId {
        PanelId::Notifications
    }

    fn on_open(&mut self, _ctx: &mut Ctx) {
        self.is_open = true;
        self.unread.clear();
        self.refresh_dnd();
        if let Some(l) = &self.listener {
            l.look();
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.is_open = false;
        self.clear_armed = None;
        self.swipe = None;
        self.held = None;
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        // Only what this drawing shows can be pressed.
        self.cards.clear();
        if self.draw_trouble(p, area, hits) {
            return;
        }
        self.refresh_dnd();
        self.draw_head(p, RectF { h: HEAD_H, ..area }, self.store.items.len(), hits);
        self.draw_list(p, RectF { y: area.y + HEAD_H + 6.0, h: area.h - HEAD_H - 6.0, ..area }, false, hits);
    }

    fn draw_home(&mut self, p: &mut Painter, area: RectF, _part: HomePart, hits: &mut Vec<HitRegion>) {
        self.cards.clear();
        if !self.draw_trouble(p, area, hits) {
            self.draw_list(p, area, true, hits);
        }
    }

    fn home_count(&self) -> usize {
        self.unread.len()
    }

    fn pointed(&mut self, at: Option<(f32, f32)>) -> bool {
        self.pointed.go(at)
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Notif(a) = a else { return false };
        match *a {
            // A click on what isn't there like that any more is dealt with too.
            NotifAction::Open(key) => return self.open(key) != Opened::Gone,
            NotifAction::Dismiss(key) => self.dismiss(key),
            NotifAction::Mute(key) => return self.mute(key, &ctx.cfg.notifications.muted_apps),
            NotifAction::CopyCode(key) => self.copy_code(key, ctx.hwnd),
            NotifAction::CodeTaken => self.offer = None,
            NotifAction::AllowInWindows => {
                crate::controls::system::open(ACCESS_PAGE);
                ctx.tx.send(AppEvent::CloseIsland);
            }
            NotifAction::SetUp => {
                self.access = Access::SettingUp;
                let tx = ctx.tx.clone();
                crate::net::spawn("identity", move || {
                    let exe = std::env::current_exe().unwrap_or_default();
                    tx.send(AppEvent::Identity(identity::set_up(&exe)));
                });
            }
            NotifAction::ToggleDnd => {
                let target = !self.dnd;
                self.dnd = target;
                self.dnd_pending = Some((target, tick_ms()));
                if let Some(l) = &self.listener {
                    l.set_dnd(target);
                } else {
                    crate::net::spawn("dnd-toggle", move || {
                        if let Err(e) = windows_settings::set_do_not_disturb(target) {
                            crate::log::debug(&format!("dnd toggle failed: {e}"));
                        }
                    });
                }
            }
            NotifAction::DismissAll => {
                let armed = self.clear_armed.is_some_and(|t| tick_ms().saturating_sub(t) <= CLEAR_CONFIRM_MS);
                if !armed {
                    self.clear_armed = Some(tick_ms());
                    return true;
                }
                self.clear_armed = None;
                self.offer = None;
                let all = self.store.clear();
                self.dismissed.mark_all(all.iter().copied(), tick_ms());
                self.unread.clear();
                if let Some(l) = &self.listener {
                    l.dismiss_all(all);
                }
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        match e {
            AppEvent::NotificationAccess(ok) => {
                self.access = if *ok { Access::Allowed } else { Access::refused_now() };
                self.refresh_dnd();
                true
            }
            AppEvent::BannerCame(turn) => {
                if let Some(l) = &self.listener {
                    l.banner(*turn);
                }
                false
            }
            AppEvent::NotificationTold { key, handed } => {
                if let Some((aumid, app)) = self.told(*key, *handed) {
                    crate::search::running::go_to(&aumid, &app);
                }
                true
            }
            AppEvent::Identity(how) if *how != Outcome::Done => {
                self.access = Access::refused_now();
                true
            }
            AppEvent::ConfigChanged if !ctx.cfg.notifications.codes => {
                self.offer = None;
                self.store.items.iter_mut().for_each(|i| i.code = None);
                true
            }
            AppEvent::Notifications(items) if ctx.cfg.notifications.enabled => {
                self.access = Access::Allowed;
                self.take_list(items, ctx);
                true
            }
            _ => false,
        }
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, v: f32) {
        self.scroll = v;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }

    fn on_visibility(&mut self, visible: bool) {
        if let Some(l) = &self.listener {
            l.set_active(visible);
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }

    /// One that isn't in the list any more stays for its time: it was read
    /// elsewhere, and a click on it goes to its app.
    fn fate(&self, k: &PopupKind) -> Fate {
        let Some(key) = k.message() else { return Fate::Same };
        let Some(i) = self.store.items.iter().find(|i| i.id == key.id) else { return Fate::Same };
        if !i.key().same_message(key) {
            return Fate::Gone;
        }
        let now = match k {
            PopupKind::Code { copied: true, .. } => return Fate::Same,
            // Without a code there is nothing left to copy.
            PopupKind::Code { .. } => match Self::code_popup(i) {
                Some(now) => now,
                None => return Fate::Gone,
            },
            _ => Self::words_popup(i),
        };
        if now == *k { Fate::Same } else { Fate::Now(now) }
    }

    fn is_unread(&self, message: Key) -> bool {
        self.unread.contains(&message.id) && self.store.find(message).is_some()
    }

    /// Until the tick by a copied code is a copy sign again.
    fn tick_ms(&self) -> Option<u32> {
        self.copied.filter(|(_, at)| tick_ms().saturating_sub(*at) < COPIED_MS).map(|_| COPIED_MS as u32 / 4)
    }

    /// The login code that came just now, once its popup is over.
    fn closed_line(&self) -> Option<ClosedLine> {
        let o = self.offer.as_ref().filter(|o| tick_ms() < o.until)?;
        Some(ClosedLine { glyph: GLYPH_CODE, title: spaced(&o.code), detail: o.from.clone(), color: None })
    }

    fn closed_line_ms(&self) -> Option<u32> {
        self.offer.as_ref().and_then(|o| o.until.checked_sub(tick_ms())).filter(|left| *left > 0).map(|left| left as u32)
    }

    /// A press on a card, not on its buttons, may become a swipe (#73).
    fn on_press(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        self.swipe = card_at(&self.cards, x, y).map(|c| Swipe::start(c.key, x, y, c.whole.w, self.scroll));
        self.held = button_at(&self.cards, x, y).map(|on| Held { on, at: (x, y) });
        self.swipe.is_some() || self.held.is_some()
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if let Some(h) = &mut self.held {
            h.at = (x, y);
        }
        if let Some(s) = &mut self.swipe {
            s.move_to(x, y);
            if let Some(to) = s.scroll() {
                self.scroll = to;
            }
        }
    }

    fn on_press_end(&mut self, let_go: bool, ctx: &mut Ctx) -> bool {
        if let Some(h) = self.held.take() {
            match self.let_go_on(&h).filter(|_| let_go) {
                Some((key, Button::Mute)) => {
                    self.mute(key, &ctx.cfg.notifications.muted_apps);
                }
                Some((key, Button::Close)) => self.dismiss(key),
                Some((key, Button::Code)) => self.copy_code(key, ctx.hwnd),
                None => {}
            }
            return true;
        }
        let Some(s) = self.swipe.take() else { return false };
        if let_go {
            match s.end() {
                Lift::Tap(key) => {
                    self.open(key);
                }
                Lift::Dismiss(key) => self.dismiss(key),
                Lift::Back => {}
            }
        }
        true
    }

    fn strip_indicator(&self) -> Option<StripIndicator> {
        unread_badge(self.unread.len()).map(|n| StripIndicator { glyph: GLYPH_DOT, color: Rgba(0xFF, 0x45, 0x3A, 0xFF), badge: Some(n) })
    }
}

pub(super) fn now_unix_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// Clips scrolled notification-row hit regions to the visible list bounds,
/// dropping any that lie completely outside. Without clipping, a card scrolled
/// partly behind the header extends over `Clear all` and steals its clicks.
/// `from`: the first of them.
fn clip_list_hits(hits: &mut Vec<HitRegion>, from: usize, list: RectF) {
    let top = list.y;
    let bot = list.y + list.h;
    let rows: Vec<HitRegion> = hits.split_off(from.min(hits.len()));
    hits.extend(rows.into_iter().filter_map(|mut h| {
        let y0 = h.rect.y.max(top);
        let y1 = (h.rect.y + h.rect.h).min(bot);
        if y1 <= y0 {
            return None;
        }
        h.rect.y = y0;
        h.rect.h = y1 - y0;
        Some(h)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notifications::store::DISMISS_TOMBSTONE_MS;

    fn n(id: u32, app: &str) -> NotifItem {
        NotifItem { id, app: app.into(), title: format!("t{id}"), at_ms: id as i64, ..NotifItem::default() }
    }

    /// The message `id` as the list has it.
    fn key(panel: &NotifPanel, id: u32) -> Key {
        panel.store.items.iter().find(|i| i.id == id).expect("in the list").key()
    }

    fn with_code(id: u32, app: &str, title: &str, code: &str) -> NotifItem {
        NotifItem { title: title.into(), body: format!("Your code is {code}"), code: Some(code.into()), ..n(id, app) }
    }

    fn panel_for_test() -> NotifPanel {
        NotifPanel { access: Access::Allowed, primed: true, ..NotifPanel::bare() }
    }

    const ON: Rules = Rules { muted: &[], without_banners: false, popups: true, suppressed: false, codes: true, agents: false };

    /// A list from Windows, which lets every app show banners.
    fn list(panel: &mut NotifPanel, items: &[NotifItem], now_ms: u64, rules: &Rules) -> Vec<PopupKind> {
        panel.apply_snapshot(items, now_ms, rules, &mut |_| Allowed::Banner);
        std::mem::take(&mut panel.popups)
    }

    fn ids(panel: &NotifPanel) -> Vec<u32> {
        panel.store.items.iter().map(|i| i.id).collect()
    }

    #[test]
    fn a_press_on_a_half_hidden_cards_buttons_is_not_a_swipe() {
        // The card's top is scrolled under the header; its buttons are where
        // the whole card puts them, not where its visible part starts.
        let whole = RectF { x: 0.0, y: 80.0, w: 400.0, h: 60.0 };
        let seen = RectF { y: 100.0, h: 40.0, ..whole };
        let code = RectF { x: 300.0, y: 115.0, w: 90.0, h: 19.0 };
        let cards = [Card { key: Key::nth(7), whole, seen, code: Some(code) }];
        let [mute, close] = card_buttons(whole);
        assert!(close.y + close.h > seen.y, "the close button still shows");
        assert_eq!(card_at(&cards, close.x + 5.0, seen.y + 2.0), None);
        assert_eq!(card_at(&cards, mute.x + 5.0, seen.y + 2.0), None);
        assert_eq!(card_at(&cards, 50.0, 120.0).map(|c| c.key.id), Some(7));
        assert_eq!(card_at(&cards, 50.0, 85.0), None, "hidden under the header");
        assert_eq!(card_at(&cards, 310.0, 120.0), None, "a click on the code copies it");
        let on = |x, y| button_at(&cards, x, y).map(|(_, b)| b);
        assert_eq!((on(close.x + 5.0, seen.y + 2.0), on(mute.x + 5.0, seen.y + 2.0), on(310.0, 120.0)), (Some(Button::Close), Some(Button::Mute), Some(Button::Code)));
        assert_eq!((on(close.x + 5.0, whole.y + 6.0), on(50.0, 120.0)), (None, None), "under the header, or on the words");
    }

    #[test]
    fn a_press_counts_for_the_message_it_began_on_though_the_list_moves() {
        let mut panel = panel_for_test();
        list(&mut panel, &[n(1, "A"), n(2, "B")], 0, &ON);
        let row = |i: f32| RectF { x: 0.0, y: i * ITEM_H, w: 400.0, h: ITEM_H };
        let card = |key, i| Card { key, whole: row(i), seen: row(i), code: None };
        let (one, two) = (key(&panel, 1), key(&panel, 2));
        panel.cards = vec![card(two, 0.0), card(one, 1.0)];
        let close = card_buttons(row(0.0))[1];
        let at = (close.x + 5.0, close.y + 5.0);
        let held = Held { on: button_at(&panel.cards, at.0, at.1).unwrap(), at };
        assert_eq!(panel.let_go_on(&held), Some((two, Button::Close)));
        assert_eq!(panel.let_go_on(&Held { at: (50.0, 20.0), ..held }), None, "let go beside it");
        // Another message comes above it, and its cross is under the pointer now.
        list(&mut panel, &[n(1, "A"), n(2, "B"), n(3, "C")], 10, &ON);
        panel.cards = vec![card(key(&panel, 3), 0.0), card(two, 1.0), card(one, 2.0)];
        assert_eq!(panel.let_go_on(&held), None);
        // A press on the words opens the one it began on, wherever that is now.
        let press = Swipe::start(two, 50.0, 20.0, 400.0, 0.0);
        assert_eq!(press.end(), Lift::Tap(two));
        assert_eq!(panel.open(two), Opened::Yes);
        assert_eq!(ids(&panel), [1, 3]);
    }

    #[test]
    fn scrolled_cards_are_clipped_to_the_list_so_clear_all_keeps_clicks() {
        use crate::ui::hit::hit_test;
        let open = |id| Action::Notif(NotifAction::Open(Key::nth(id)));
        let clear = RectF { x: 300.0, y: 10.0, w: 80.0, h: 24.0 };
        let list = RectF { x: 0.0, y: 40.0, w: 400.0, h: 120.0 };
        let mut hits = vec![
            HitRegion { rect: clear, action: Action::Notif(NotifAction::DismissAll), drag: false },
            // Partially scrolled under the header (overlaps `clear`).
            HitRegion { rect: RectF { x: 0.0, y: 10.0, w: 400.0, h: 60.0 }, action: open(1), drag: false },
            HitRegion { rect: RectF { x: 320.0, y: 14.0, w: 24.0, h: 24.0 }, action: Action::Notif(NotifAction::Mute(Key::nth(1))), drag: false },
            HitRegion { rect: RectF { x: 350.0, y: 14.0, w: 24.0, h: 24.0 }, action: Action::Notif(NotifAction::Dismiss(Key::nth(1))), drag: false },
            // Completely above / below the list.
            HitRegion { rect: RectF { x: 0.0, y: 0.0, w: 400.0, h: 30.0 }, action: open(2), drag: false },
            HitRegion { rect: RectF { x: 0.0, y: 170.0, w: 400.0, h: 40.0 }, action: open(3), drag: false },
            // Partially extending past the bottom of the list.
            HitRegion { rect: RectF { x: 0.0, y: 140.0, w: 400.0, h: 50.0 }, action: open(4), drag: false },
        ];
        clip_list_hits(&mut hits, 1, list);
        assert_eq!(hit_test(&hits, 340.0, 20.0).map(|h| &h.action), Some(&Action::Notif(NotifAction::DismissAll)));
        assert_eq!(hit_test(&hits, 50.0, 50.0).map(|h| &h.action), Some(&open(1)));
        assert!(!hits.iter().any(|h| matches!(h.action, Action::Notif(NotifAction::Mute(_) | NotifAction::Dismiss(_)))));
        assert!(!hits.iter().any(|h| h.action == open(2) || h.action == open(3)));
        let bottom = hits.iter().find(|h| h.action == open(4)).unwrap();
        assert_eq!(bottom.rect.y, 140.0);
        assert_eq!(bottom.rect.h, 20.0);
    }

    #[test]
    fn new_notifications_add_up_until_the_tab_is_opened() {
        let mut panel = panel_for_test();
        list(&mut panel, &[n(1, "A"), n(2, "A")], 0, &ON);
        list(&mut panel, &[n(1, "A"), n(2, "A"), n(3, "A")], 10, &ON);
        assert_eq!(panel.unread.len(), 3);
        // Opened from its popup, or read elsewhere: nothing left to look for.
        assert_eq!(panel.open(key(&panel, 3)), Opened::Yes);
        assert_eq!(panel.unread.len(), 2);
        list(&mut panel, &[n(2, "A")], 20, &ON);
        assert_eq!(panel.unread, HashSet::from([2]));
        panel.is_open = true;
        list(&mut panel, &[n(2, "A"), n(4, "A")], 30, &ON);
        assert_eq!(panel.unread, HashSet::from([2]), "seen while the tab is open");
    }

    #[test]
    fn the_unread_badge_is_a_small_number() {
        // #73: a count instead of a big red dot.
        assert_eq!(unread_badge(0), None);
        assert_eq!(unread_badge(3).as_deref(), Some("3"));
        assert_eq!(unread_badge(9).as_deref(), Some("9"));
        assert_eq!(unread_badge(12).as_deref(), Some("9+"));
    }

    #[test]
    fn nothing_pops_up_for_the_first_list() {
        let items = [n(1, "Mail")];
        assert!(new_popups(&HashSet::new(), &items, &[], false, &|_| true).is_empty());
    }

    #[test]
    fn only_new_unmuted_items_pop_up() {
        let items = [n(1, "Mail"), n(2, "Mail"), n(3, "Spam")];
        let got = new_popups(&HashSet::from([items[0].key().whose()]), &items, &["spam".to_string()], true, &|_| true);
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn apps_without_banners_in_windows_do_not_pop_up() {
        let items = [n(1, "Mail"), n(2, "Chat")];
        let got = new_popups(&HashSet::new(), &items, &[], true, &|i: &NotifItem| i.app != "Chat");
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn a_banner_of_windows_is_expected_for_what_is_new_or_sent_again() {
        let mut before = NotifStore::default();
        for i in [n(1, "Mail"), n(2, "Mail"), n(3, "Mail"), n(4, "Mail")] {
            before.upsert(i);
        }
        let now = [
            n(1, "Mail"),
            NotifItem { title: "Updated".into(), ..n(2, "Mail") },
            NotifItem { at_ms: 99, ..n(3, "Mail") },
            n(4, "Chat"),
            n(5, "Mail"),
            n(6, "Quiet"),
        ];
        let got = with_banners(&before, &now, &HashSet::from([1, 2, 3, 4, 5]));
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [2, 3, 4, 5]);
    }

    #[test]
    fn list_height_counts_headers_and_rows() {
        let (a, b) = (n(1, "A"), n(2, "A"));
        let g = vec![("A".to_string(), vec![&a, &b])];
        assert_eq!(list_height(&g), 2.0 * ITEM_H, "two need no heading");
    }

    #[test]
    fn what_was_cleared_stays_gone_and_what_is_new_still_comes() {
        let mut panel = panel_for_test();
        list(&mut panel, &[n(1, "Mail"), n(2, "Chat")], 1_000, &ON);

        // Simulate Clear All at t=2000.
        let all = panel.store.clear();
        panel.dismissed.mark_all(all, 2_000);
        panel.unread.clear();

        // A list from before arrives 50 ms later: neither back nor popping up.
        assert!(list(&mut panel, &[n(1, "Mail"), n(2, "Chat")], 2_050, &ON).is_empty());
        assert!(panel.store.items.is_empty());

        // A new one beside one that is still going.
        assert_eq!(list(&mut panel, &[n(2, "Chat"), n(3, "Slack")], 2_200, &ON).len(), 1);
        assert_eq!(ids(&panel), [3]);

        // Even if Windows stubbornly keeps #2, long after.
        assert!(list(&mut panel, &[n(2, "Chat"), n(3, "Slack")], 2_000 + 100 * DISMISS_TOMBSTONE_MS, &ON).is_empty());
        assert_eq!((ids(&panel), panel.unread.len()), (vec![3], 1));
    }

    #[test]
    fn dnd_suppresses_popups_while_keeping_notifications_in_list() {
        let mut panel = panel_for_test();
        let quiet = Rules { suppressed: true, ..ON };
        assert!(list(&mut panel, &[n(1, "Mail"), n(2, "Chat")], 1_000, &quiet).is_empty(), "DND must suppress popup banners");
        assert_eq!((panel.store.items.len(), panel.unread.len()), (2, 2), "items still appear quietly in the list");

        // When DND turns off, a brand-new notification pops up normally.
        assert_eq!(list(&mut panel, &[n(1, "Mail"), n(2, "Chat"), n(3, "Slack")], 1_100, &ON).len(), 1);
    }

    #[test]
    fn a_login_code_is_offered_instead_of_its_message_and_even_in_do_not_disturb() {
        let code = |i: &NotifItem, from: &str| PopupKind::Code { key: i.key(), code: "482913".into(), from: from.into(), copied: false };
        let bank = with_code(1, "Phone", "Bank", "482913");
        for rules in [ON, Rules { suppressed: true, ..ON }, Rules { popups: false, ..ON }] {
            let mut panel = panel_for_test();
            assert_eq!(list(&mut panel, &[bank.clone()], 1_000, &rules), [code(&bank, "Bank")]);
            assert_eq!(panel.offer.as_ref().map(|o| (o.key, o.until)), Some((bank.key(), 1_000 + CODE_MS)));
        }
        // Without a title, the app says where it is from.
        let bare = with_code(1, "Phone", "", "482913");
        assert_eq!(list(&mut panel_for_test(), &[bare.clone()], 0, &ON), [code(&bare, "Phone")]);
        // Not wanted, or from an app that is muted.
        let mut panel = panel_for_test();
        let off = list(&mut panel, &[with_code(1, "Phone", "Bank", "482913")], 0, &Rules { codes: false, ..ON });
        assert!(matches!(off[..], [PopupKind::Notification { .. }]), "a message like any other");
        assert!(panel.offer.is_none() && panel.store.items[0].code.is_none());
        let muted = ["phone".to_string()];
        assert!(list(&mut panel_for_test(), &[with_code(1, "Phone", "Bank", "482913")], 0, &Rules { muted: &muted, ..ON }).is_empty());
        // What was there at the start is old.
        let mut panel = NotifPanel::bare();
        assert!(list(&mut panel, &[with_code(1, "Phone", "Bank", "482913")], 0, &ON).is_empty() && panel.offer.is_none());
    }

    #[test]
    fn a_code_is_offered_no_longer_than_its_message_is_there() {
        let bank = with_code(1, "Phone", "Bank", "482913");
        let mut panel = panel_for_test();
        let now = tick_ms();
        list(&mut panel, &[bank.clone()], now, &ON);
        let line = panel.closed_line().expect("on the closed island");
        assert_eq!((line.title.as_str(), line.detail.as_str()), ("482 913", "Bank"));
        assert!(panel.closed_line_ms().is_some_and(|ms| ms > 0 && u64::from(ms) <= CODE_MS));
        panel.dismiss(bank.key());
        assert_eq!((panel.closed_line(), panel.closed_line_ms()), (None, None));

        // Read on the phone, so Windows takes it away.
        let mut panel = panel_for_test();
        list(&mut panel, &[bank.clone()], now, &ON);
        list(&mut panel, &[], now + 10, &ON);
        assert!(panel.offer.is_none());

        // Its time is over, though the message stays.
        let mut panel = panel_for_test();
        list(&mut panel, &[bank], now.saturating_sub(CODE_MS), &ON);
        assert_eq!((panel.closed_line(), panel.closed_line_ms()), (None, None));
    }

    #[test]
    fn the_same_words_twice_in_a_moment_pop_up_once() {
        let say = |id, app: &str| NotifItem { title: "Anna".into(), body: "Lunch?".into(), ..n(id, app) };
        let mut panel = panel_for_test();
        // The app, and the phone that shows the same.
        assert_eq!(list(&mut panel, &[say(1, "Chat")], 1_000, &ON).len(), 1);
        assert!(list(&mut panel, &[say(1, "Chat"), say(2, "Phone")], 2_000, &ON).is_empty());
        assert_eq!(ids(&panel), [1, 2], "the list has both");
        // Said again later it is meant.
        assert_eq!(list(&mut panel, &[say(1, "Chat"), say(2, "Phone"), say(3, "Chat")], 2_000 + SAID_MS, &ON).len(), 1);
    }

    #[test]
    fn of_several_new_ones_the_newest_is_said_last() {
        let mut panel = panel_for_test();
        let said = list(&mut panel, &[n(9, "New"), n(2, "Old"), n(5, "Mid")], 0, &ON);
        let apps: Vec<&str> = said.iter().map(|k| if let PopupKind::Notification { app, .. } = k { app.as_str() } else { "" }).collect();
        assert_eq!(apps, ["Old", "Mid", "New"]);
    }

    #[test]
    fn t3_codes_agents_are_not_said_twice() {
        let agent = || n(1, "T3 Code (Alpha)");
        assert!(list(&mut panel_for_test(), &[agent()], 0, &Rules { agents: true, ..ON }).is_empty());
        assert_eq!(list(&mut panel_for_test(), &[agent()], 0, &ON).len(), 1);
    }

    #[test]
    fn setting_up_is_only_offered_where_the_switch_in_windows_isnt_enough() {
        assert_eq!(Access::refused(false, false), Access::NoIdentity);
        assert_eq!(Access::refused(false, true), Access::Denied { set_up: true });
        assert_eq!(Access::refused(true, true), Access::Denied { set_up: false });
        assert_eq!(Access::refused(true, false), Access::Denied { set_up: false });
    }

    #[test]
    fn a_message_that_is_gone_cant_be_opened() {
        let mut panel = panel_for_test();
        let five = n(5, "");
        assert_eq!(panel.open(five.key()), Opened::Gone, "the popup then goes to the app itself");
        list(&mut panel, &[five.clone()], 0, &ON);
        assert_eq!((panel.open(five.key()), panel.store.items.len()), (Opened::Yes, 0), "opened, so read");
    }

    #[test]
    fn a_changed_toast_with_the_same_id_refreshes_once() {
        let of = |words: &str, at_ms| NotifItem { title: words.into(), at_ms, ..n(7, "A") };
        let mut panel = panel_for_test();
        let first = list(&mut panel, &[of("v1", 1)], 0, &ON);
        let [shown] = &first[..] else { panic!("one popup") };
        // The words change while the popup is there: it says so, and no other comes.
        for turn in 0..2 {
            assert!(list(&mut panel, &[of("v2", 2)], 10_000 + turn, &ON).is_empty());
            assert_eq!((panel.unread.len(), panel.store.items.len(), panel.store.items[0].title.as_str()), (1, 1, "v2"));
        }
        let Fate::Now(now) = panel.fate(shown) else { panic!("it says something else now") };
        assert_eq!((now.message(), panel.fate(&now)), (Some(of("v2", 2).key()), Fate::Same));
        // The time alone changes nothing on it, and what was read stays read.
        panel.unread.clear();
        assert!(list(&mut panel, &[of("v2", 9)], 20_000, &ON).is_empty());
        assert_eq!((panel.fate(&now), panel.unread.len()), (Fate::Same, 0));
        // Whoever clicks what stood there before gets nothing he didn't click.
        assert_eq!((panel.open(of("v1", 1).key()), panel.store.items.len()), (Opened::Stale, 1));
    }

    #[test]
    fn a_stale_popup_cannot_open_or_dismiss_another_sender() {
        let (a, b) = (n(7, "A"), n(7, "B"));
        let mut panel = panel_for_test();
        let of_a = list(&mut panel, &[a.clone()], 0, &ON);
        let of_b = list(&mut panel, &[b.clone()], 10_000, &ON);
        assert_eq!((of_a.len(), of_b.len()), (1, 1), "another sender's is new");
        assert_eq!((panel.fate(&of_a[0]), panel.fate(&of_b[0])), (Fate::Gone, Fate::Same));
        assert_eq!(panel.open(a.key()), Opened::Stale);
        panel.dismiss(a.key());
        assert_eq!((panel.store.items.clone(), panel.unread.clone()), (vec![b.clone()], HashSet::from([7])), "still there to be read");
        // Seen before, it is no reason to say that the other one was.
        panel.unread.clear();
        list(&mut panel, &[a], 20_000, &ON);
        assert_eq!(panel.unread, HashSet::from([7]));
        // Nor does what was dismissed keep the other one out.
        panel.dismiss(key(&panel, 7));
        assert_eq!(list(&mut panel, &[b], 30_000, &ON).len(), 1);
    }

    fn from_chat(id: u32, tag: &str) -> NotifItem {
        NotifItem { aumid: "com.example.chat".into(), tag: Some(tag.into()), ..n(id, "Chat") }
    }

    /// A panel whose apps only write down which click they were told of.
    fn panel_with_ear() -> (NotifPanel, std::rc::Rc<std::cell::RefCell<Vec<Click>>>) {
        let heard = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let ear = heard.clone();
        (NotifPanel { tell: Box::new(move |c| ear.borrow_mut().push(c)), ..panel_for_test() }, heard)
    }

    #[test]
    fn a_protocol_link_wins_over_an_electron_tag() {
        let i = NotifItem { link: Some("https://example.com/".into()), ..from_chat(1, "8412") };
        assert_eq!(way(&i), Way::Link("https://example.com/"));
        assert_eq!(way(&NotifItem { link: None, ..i.clone() }), Way::Named("8412"));
        assert_eq!(way(&NotifItem { link: None, tag: None, ..i.clone() }), Way::App);
        assert_eq!(way(&NotifItem { link: None, aumid: String::new(), ..i }), Way::Nowhere, "nobody to be told");
    }

    #[test]
    fn a_click_on_a_named_message_is_passed_on_once_and_then_it_is_read() {
        let (mut panel, heard) = panel_with_ear();
        let (one, two) = (from_chat(1, "8411"), from_chat(2, "8412"));
        list(&mut panel, &[one.clone(), two.clone()], 0, &ON);
        // Twice in a row, on the popup or the row.
        assert_eq!((panel.open(two.key()), panel.open(two.key())), (Opened::Yes, Opened::Yes));
        assert_eq!(heard.take(), [Click { key: two.key(), aumid: two.aumid.clone(), app: "Chat".into(), tag: "8412".into() }]);
        assert_eq!(ids(&panel), [1, 2], "there until the app has it");
        assert_eq!(panel.told(two.key(), Handed::Yes), None);
        assert_eq!((ids(&panel), panel.told(two.key(), Handed::No)), (vec![1], None), "and one answer is all");
        // One that isn't told is gone to as before.
        panel.open(one.key());
        assert_eq!(panel.told(one.key(), Handed::No), Some(("com.example.chat".into(), "Chat".into())));
        assert!(ids(&panel).is_empty());
        // Where nobody knows, nothing more happens; who clicks once more means it.
        list(&mut panel, &[one.clone()], 10_000, &ON);
        heard.take();
        panel.dismissed = DismissTracker::default();
        list(&mut panel, &[one.clone()], 10_001, &ON);
        panel.open(one.key());
        assert_eq!((panel.told(one.key(), Handed::Unknown), ids(&panel)), (None, vec![1]));
        panel.open(one.key());
        assert_eq!(heard.borrow().len(), 2);
    }

    #[test]
    fn a_late_activation_cannot_dismiss_a_replacement() {
        let first = from_chat(7, "8411");
        for next in [from_chat(7, "8412"), NotifItem { aumid: "com.example.mail".into(), ..from_chat(7, "1") }, NotifItem { body: "One more line".into(), ..first.clone() }] {
            for handed in [Handed::Yes, Handed::No, Handed::Unknown] {
                let (mut panel, _) = panel_with_ear();
                list(&mut panel, &[first.clone()], 0, &ON);
                panel.open(first.key());
                list(&mut panel, &[next.clone()], 10, &ON);
                let instead = panel.told(first.key(), handed);
                assert_eq!(instead.is_some(), handed == Handed::No, "the app is still gone to, if it wasn't told");
                assert_eq!(panel.store.items, [next.clone()], "nobody has read this one");
            }
        }
    }

    #[test]
    fn an_app_that_hangs_can_be_clicked_again_after_a_while() {
        let (mut panel, heard) = panel_with_ear();
        let click = || Click { key: Key::nth(1), aumid: "com.example.chat".into(), app: "Chat".into(), tag: "8411".into() };
        for at in [0, 500, PASSED_MS - 1] {
            panel.pass_on(click(), at);
        }
        assert_eq!(heard.borrow().len(), 1);
        panel.pass_on(click(), PASSED_MS);
        assert_eq!((heard.borrow().len(), panel.passed.len()), (2, 1));
    }

    #[test]
    fn a_code_that_changes_is_the_one_that_is_offered() {
        let of = |code: &str| with_code(1, "Phone", "Bank", code);
        let mut panel = panel_for_test();
        let now = tick_ms();
        let popups = list(&mut panel, &[of("482913")], now, &ON);
        assert!(list(&mut panel, &[of("550011")], now + 10, &ON).is_empty());
        assert_eq!(panel.closed_line().map(|l| l.title).as_deref(), Some("550 011"));
        assert!(matches!(panel.fate(&popups[0]), Fate::Now(PopupKind::Code { code, copied: false, .. }) if code == "550011"));
        // No code any more: nothing to copy.
        list(&mut panel, &[NotifItem { title: "Bank".into(), body: "Thank you".into(), ..n(1, "Phone") }], now + 20, &ON);
        assert_eq!((panel.closed_line(), panel.fate(&popups[0])), (None, Fate::Gone));
    }

    #[test]
    fn dnd_optimistic_toggle_holds_until_os_catches_up_or_times_out() {
        let mut pending = Some((true, 1_000));
        assert!(resolve_dnd_state(&mut pending, false, 1_200));
        assert!(pending.is_some());
        // OS catches up.
        assert!(resolve_dnd_state(&mut pending, true, 1_300));
        assert!(pending.is_none());

        // Timeout reverts to real OS state if COM failed.
        let mut pending = Some((true, 1_000));
        assert!(!resolve_dnd_state(&mut pending, false, 1_000 + DND_PENDING_MS));
        assert!(pending.is_none());
    }

    #[test]
    fn dnd_header_button_collapses_gracefully_when_space_is_tight() {
        assert!(matches!(layout_dnd_button(110.0, 380.0, 0.0, HEAD_H, 80.0), DndButton::Full(_)));
        assert!(matches!(layout_dnd_button(110.0, 170.0, 0.0, HEAD_H, 80.0), DndButton::Compact(_)));
        assert_eq!(layout_dnd_button(110.0, 125.0, 0.0, HEAD_H, 80.0), DndButton::Hidden);
    }

    /// The list with one row pointed at, and what stands there without one;
    /// `NP_THEME`, `NP_GLASS`, `NP_LANG`.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_notifications() {
        use crate::home::shots;
        use crate::ui::painter::shot::{app_icon, landscape};
        shots::words();
        let mut panel = NotifPanel::for_picture(crate::i18n::current() == crate::i18n::Lang::Vi);
        let more = NotifItem { title: "Your tickets for Saturday".into(), body: "Platform 4".into(), ..panel.store.items[2].clone() };
        panel.store.items.push(NotifItem { id: 9, ..more });
        shots::tab("notifications", PanelId::Notifications, (560.0, 360.0), |p, area, hits| {
            app_icons::pretend("anna", true, landscape(p, 64, 64, 3));
            app_icons::pretend("Chat", false, app_icon(p, 64, '\u{E8BD}', Rgba(0x2E, 0xAD, 0x5B, 0xFF)));
            app_icons::pretend("Mail", false, app_icon(p, 64, '\u{E715}', Rgba(0x3B, 0x82, 0xF6, 0xFF)));
            panel.pointed(Some((area.x + 60.0, area.y + 60.0)));
            panel.draw(p, area, hits);
        });
        let mut none = panel_for_test();
        shots::tab("notifications-none", PanelId::Notifications, (560.0, 260.0), |p, area, hits| none.draw(p, area, hits));
        none.access = Access::Denied { set_up: true };
        shots::tab("notifications-refused", PanelId::Notifications, (560.0, 260.0), |p, area, hits| none.draw(p, area, hits));
    }
}
