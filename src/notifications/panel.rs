//! The Notifications tab: what Windows' notification centre holds, those of an
//! app together. Click opens what it is about, × dismisses (in Windows too). A
//! login code in a message is offered to copy; it is never written down
//! anywhere. Home shows the same list.

use std::collections::{HashMap, HashSet};

use super::windows_settings::{self, Allowed};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::System::SystemInformation::GetTickCount64;

use smooth_core::config::Agents;

use super::banner;
use super::listener::{self, Listener, has_package_identity};
use super::store::{DismissTracker, NotifItem, NotifStore, is_muted, muted_with};
use super::swipe::{Lift, Swipe};
use crate::clipboard::panel::relative_time;
use crate::config::Rgba;
use crate::events::AppEvent;
use crate::i18n::tr;
use crate::layout::RectF;
use crate::panels::{ClosedLine, Ctx, HomePart, Panel, PanelId, StripIndicator};
use crate::popups::{COPIED_MS, GLYPH_CODE, GLYPH_COPIED, GLYPH_COPY, PopupKind, spaced};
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotifAction {
    Open(u32),
    Dismiss(u32),
    DismissAll,
    /// Toggle Windows Do Not Disturb (Quiet Hours) on/off.
    ToggleDnd,
    /// Never pop up this item's app again.
    Mute(u32),
    /// Copy the login code in this message.
    CopyCode(u32),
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
    id: u32,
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
/// `banner`: whether Windows lets the item's app show banners.
pub fn new_popups<'a>(known: &HashSet<u32>, items: &'a [NotifItem], muted: &[String], primed: bool, banner: &dyn Fn(&NotifItem) -> bool) -> Vec<&'a NotifItem> {
    if !primed {
        return Vec::new();
    }
    items.iter().filter(|i| !known.contains(&i.id) && !is_muted(&i.app, muted) && banner(i)).collect()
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
    id: u32,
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
    copied: Option<(u32, u64)>,
    /// The row the pointer is on has buttons.
    pointed: Pointed,
}

impl NotifPanel {
    pub fn new(ctx_tx: &crate::events::EventSender) -> Self {
        app_icons::start(ctx_tx.clone());
        NotifPanel { listener: Some(Listener::start(ctx_tx.clone())), dnd: windows_settings::do_not_disturb(), ..Self::bare() }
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
            cards: Vec::new(),
            dismissed: DismissTracker::default(),
            dnd: false,
            dnd_pending: None,
            said: None,
            offer: None,
            copied: None,
            pointed: Pointed::default(),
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
        let mut banners = HashSet::new();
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
            kept.push(item);
        }
        let mut known: HashSet<u32> = self.store.items.iter().map(|i| i.id).collect();
        for i in &kept {
            if self.dismissed.was_dismissed(i.id) {
                known.insert(i.id);
            }
        }
        let mut fresh = new_popups(&known, &kept, rules.muted, self.primed, &|i| banners.contains(&i.id));
        // The newest last: it takes the place of those before it.
        fresh.sort_by_key(|i| (i.at_ms, i.id));
        for i in &fresh {
            self.pop_up(i, now_ms, rules);
        }
        if !self.is_open {
            self.unread.extend(fresh.iter().map(|i| i.id));
        }
        let ids: HashSet<u32> = kept.iter().map(|i| i.id).collect();
        self.store.sync(&ids);
        for i in kept {
            self.store.upsert(i);
        }
        self.unread.retain(|id| ids.contains(id));
        self.forget_offer(|o| ids.contains(&o.id));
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
        if again || (rules.agents && i.app.starts_with(AGENTS_APP)) {
            banner::ours();
            return;
        }
        if i.answer && banner::leave() {
            return;
        }
        if let Some(code) = &i.code {
            let from = if i.title.is_empty() { i.app.clone() } else { i.title.clone() };
            self.offer = Some(Offer { id: i.id, code: code.clone(), from: from.clone(), until: now_ms + CODE_MS });
            self.popups.push(PopupKind::Code { code: code.clone(), from, copied: false });
        } else if allow_popups(rules.popups, rules.suppressed) {
            self.popups.push(PopupKind::Notification {
                id: i.id,
                face: i.face.clone(),
                app: i.app.clone(),
                title: i.title.clone(),
                body: i.body.clone(),
                aumid: i.aumid.clone(),
            });
        }
    }

    /// The closed island offers its code only while `keep` says so.
    fn forget_offer(&mut self, keep: impl FnOnce(&Offer) -> bool) {
        self.offer = self.offer.take().filter(keep);
    }

    /// Copies the code in message `id`, marked as private, so that neither our
    /// history nor Windows' keeps it.
    fn copy_code(&mut self, id: u32, hwnd: windows::Win32::Foundation::HWND) {
        use crate::clipboard::watch::{Payload, write};
        let Some(code) = self.store.items.iter().find(|i| i.id == id).and_then(|i| i.code.as_deref()) else { return };
        match write(hwnd, Payload::Text(code), true) {
            Ok(()) => {
                self.copied = Some((id, tick_ms()));
                self.forget_offer(|o| o.id != id);
            }
            // Never the code itself.
            Err(e) => crate::log::debug(&format!("copying a login code failed: {e}")),
        }
    }

    /// Whether the code in `id` was copied a moment ago.
    fn was_copied(&self, id: u32) -> bool {
        self.copied.is_some_and(|(c, at)| c == id && tick_ms().saturating_sub(at) < COPIED_MS)
    }

    /// Opens what `id` is about: where it says itself, or its app. It is then
    /// read and leaves the list, as in Windows' notification centre (#73).
    /// False when it isn't there any more.
    fn open(&mut self, id: u32) -> bool {
        let Some(i) = self.store.items.iter().find(|i| i.id == id) else { return false };
        // The link is one anybody can open (`toast::link`), and the app is
        // checked and opened as a shell item, never as a command line.
        match &i.link {
            Some(link) => crate::controls::system::open(link),
            None if !i.aumid.is_empty() => crate::search::running::go_to(&i.aumid, &i.app),
            None => {}
        }
        self.dismiss(id);
        true
    }

    fn dismiss(&mut self, id: u32) {
        self.forget_offer(|o| o.id != id);
        self.unread.remove(&id);
        self.store.remove(id);
        self.dismissed.mark(id, tick_ms());
        if let Some(l) = &self.listener {
            l.dismiss(id);
        }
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
    fn draw_code(&self, p: &mut Painter, r: RectF, id: u32, code: &str, hits: &mut Vec<HitRegion>) -> RectF {
        let copied = self.was_copied(id);
        let st = TextStyle { size: CODE_TEXT, weight: 600, color: p.theme.text, ..TextStyle::default() };
        let words = spaced(code);
        let w = p.text_width(&words, &st).ceil();
        let b = RectF { x: r.x + r.w - 4.0 - (w + 38.0), y: r.y + r.h - 4.0 - CODE_H, w: w + 38.0, h: CODE_H };
        p.round_rect(b, CODE_H / 2.0, p.theme.track());
        p.text(&words, RectF { x: b.x + 11.0, w: w + 2.0, ..b }, &st);
        let ink = if copied { p.theme.good() } else { p.theme.accent };
        p.icon(if copied { GLYPH_COPIED } else { GLYPH_COPY }, RectF { x: b.x + b.w - 24.0, w: 16.0, ..b }, 11.0, ink);
        hits.push(HitRegion { rect: b, action: Action::Notif(NotifAction::CopyCode(id)), drag: false });
        b
    }

    /// Draws one, and says where its code is copied. `on`: with its buttons.
    fn draw_item(&self, p: &mut Painter, r: RectF, it: &NotifItem, on: bool, now: i64, hits: &mut Vec<HitRegion>) -> Option<RectF> {
        // A card being swiped follows the pointer.
        let r = match self.swipe.filter(|s| s.id() == it.id) {
            Some(s) => RectF { x: r.x + s.offset(), ..r },
            None => r,
        };
        p.light_as(RectF { y: r.y + 1.0, h: r.h - 2.0, ..r }, parts::ROW);
        hits.push(HitRegion { rect: r, action: Action::Notif(NotifAction::Open(it.id)), drag: false });
        // The picture of who wrote it, or the app's own, says who sent it (#24).
        let pic = RectF { x: r.x + 8.0, y: r.y + (r.h - APP_ICON) / 2.0, w: APP_ICON, h: APP_ICON };
        if !app_icons::sender(p, &it.aumid, it.face.as_ref(), pic, pic) {
            parts::letter(p, pic, &it.app);
        }
        let code = it.code.as_ref().map(|c| self.draw_code(p, r, it.id, c, hits));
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
        hits.push(HitRegion { rect: mute, action: Action::Notif(NotifAction::Mute(it.id)), drag: false });
        hits.push(HitRegion { rect: close, action: Action::Notif(NotifAction::Dismiss(it.id)), drag: false });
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
                    cards.push(Card { id: it.id, whole: r, seen, code });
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
            NotifAction::Open(id) => return self.open(id),
            NotifAction::Dismiss(id) => self.dismiss(id),
            NotifAction::Mute(id) => {
                let Some(app) = self.store.items.iter().find(|i| i.id == id).map(|i| i.app.clone()) else { return false };
                let list = muted_with(&ctx.cfg.notifications.muted_apps, &app);
                if let Err(e) = crate::settings::edit::save_key("notifications", "muted_apps", &crate::settings::edit::toml_array(&list)) {
                    crate::log::debug(&format!("mute failed: {e}"));
                }
            }
            NotifAction::CopyCode(id) => self.copy_code(id, ctx.hwnd),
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
                let ids = self.store.clear();
                self.dismissed.mark_all(ids.iter().copied(), tick_ms());
                self.unread.clear();
                if let Some(l) = &self.listener {
                    l.dismiss_all(ids);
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
            AppEvent::BannerCame => {
                if let Some(l) = &self.listener {
                    l.look();
                }
                false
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
        self.swipe = card_at(&self.cards, x, y).map(|c| Swipe::start(c.id, x, y, c.whole.w, self.scroll));
        self.swipe.is_some()
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        if let Some(s) = &mut self.swipe {
            s.move_to(x, y);
            if let Some(to) = s.scroll() {
                self.scroll = to;
            }
        }
    }

    fn on_press_end(&mut self, let_go: bool, _ctx: &mut Ctx) -> bool {
        let Some(s) = self.swipe.take() else { return false };
        if let_go {
            match s.end() {
                Lift::Tap(id) => {
                    self.open(id);
                }
                Lift::Dismiss(id) => self.dismiss(id),
                Lift::Back => {}
            }
        }
        true
    }

    fn strip_indicator(&self) -> Option<StripIndicator> {
        unread_badge(self.unread.len()).map(|n| StripIndicator { glyph: GLYPH_DOT, color: Rgba(0xFF, 0x45, 0x3A, 0xFF), badge: Some(n) })
    }
}

fn now_unix_ms() -> i64 {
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
        let cards = [Card { id: 7, whole, seen, code: Some(code) }];
        let [mute, close] = card_buttons(whole);
        assert!(close.y + close.h > seen.y, "the close button still shows");
        assert_eq!(card_at(&cards, close.x + 5.0, seen.y + 2.0), None);
        assert_eq!(card_at(&cards, mute.x + 5.0, seen.y + 2.0), None);
        assert_eq!(card_at(&cards, 50.0, 120.0).map(|c| c.id), Some(7));
        assert_eq!(card_at(&cards, 50.0, 85.0), None, "hidden under the header");
        assert_eq!(card_at(&cards, 310.0, 120.0), None, "a click on the code copies it");
    }

    #[test]
    fn scrolled_cards_are_clipped_to_the_list_so_clear_all_keeps_clicks() {
        use crate::ui::hit::hit_test;
        let clear = RectF { x: 300.0, y: 10.0, w: 80.0, h: 24.0 };
        let list = RectF { x: 0.0, y: 40.0, w: 400.0, h: 120.0 };
        let mut hits = vec![
            HitRegion { rect: clear, action: Action::Notif(NotifAction::DismissAll), drag: false },
            // Partially scrolled under the header (overlaps `clear`).
            HitRegion { rect: RectF { x: 0.0, y: 10.0, w: 400.0, h: 60.0 }, action: Action::Notif(NotifAction::Open(1)), drag: false },
            HitRegion { rect: RectF { x: 320.0, y: 14.0, w: 24.0, h: 24.0 }, action: Action::Notif(NotifAction::Mute(1)), drag: false },
            HitRegion { rect: RectF { x: 350.0, y: 14.0, w: 24.0, h: 24.0 }, action: Action::Notif(NotifAction::Dismiss(1)), drag: false },
            // Completely above / below the list.
            HitRegion { rect: RectF { x: 0.0, y: 0.0, w: 400.0, h: 30.0 }, action: Action::Notif(NotifAction::Open(2)), drag: false },
            HitRegion { rect: RectF { x: 0.0, y: 170.0, w: 400.0, h: 40.0 }, action: Action::Notif(NotifAction::Open(3)), drag: false },
            // Partially extending past the bottom of the list.
            HitRegion { rect: RectF { x: 0.0, y: 140.0, w: 400.0, h: 50.0 }, action: Action::Notif(NotifAction::Open(4)), drag: false },
        ];
        clip_list_hits(&mut hits, 1, list);
        assert_eq!(hit_test(&hits, 340.0, 20.0).map(|h| &h.action), Some(&Action::Notif(NotifAction::DismissAll)));
        assert_eq!(hit_test(&hits, 50.0, 50.0).map(|h| &h.action), Some(&Action::Notif(NotifAction::Open(1))));
        assert!(!hits.iter().any(|h| matches!(h.action, Action::Notif(NotifAction::Mute(1) | NotifAction::Dismiss(1)))));
        assert!(!hits.iter().any(|h| matches!(h.action, Action::Notif(NotifAction::Open(2 | 3)))));
        let bottom = hits.iter().find(|h| h.action == Action::Notif(NotifAction::Open(4))).unwrap();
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
        assert!(panel.open(3));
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
        let got = new_popups(&HashSet::from([1]), &items, &["spam".to_string()], true, &|_| true);
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn apps_without_banners_in_windows_do_not_pop_up() {
        let items = [n(1, "Mail"), n(2, "Chat")];
        let got = new_popups(&HashSet::new(), &items, &[], true, &|i: &NotifItem| i.app != "Chat");
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [1]);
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
        let code = |from: &str| PopupKind::Code { code: "482913".into(), from: from.into(), copied: false };
        for rules in [ON, Rules { suppressed: true, ..ON }, Rules { popups: false, ..ON }] {
            let mut panel = panel_for_test();
            assert_eq!(list(&mut panel, &[with_code(1, "Phone", "Bank", "482913")], 1_000, &rules), [code("Bank")]);
            assert_eq!(panel.offer.as_ref().map(|o| (o.id, o.until)), Some((1, 1_000 + CODE_MS)));
        }
        // Without a title, the app says where it is from.
        assert_eq!(list(&mut panel_for_test(), &[with_code(1, "Phone", "", "482913")], 0, &ON), [code("Phone")]);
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
        panel.dismiss(1);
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
        assert!(!panel.open(5), "the popup then goes to the app itself");
        list(&mut panel, &[n(5, "")], 0, &ON);
        assert!(panel.open(5) && panel.store.items.is_empty(), "opened, so read");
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
