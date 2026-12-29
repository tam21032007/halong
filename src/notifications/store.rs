//! The notifications Windows currently holds, grouped by app.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use smooth_core::toast::Face;

/// How long after a notification was dismissed Windows is looked at again,
/// whether it is really gone.
pub const DISMISS_TOMBSTONE_MS: u64 = 5_000;

/// Which message is meant, and as it was: Windows gives a number that is free
/// again to whoever comes next, and an app may change what its message says.
/// So whatever is done with one names it by this, never by its number alone.
/// Only ever kept in memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: u32,
    /// Its sender, as a number.
    pub from: u64,
    /// What it says and where it leads, as a number.
    pub says: u64,
}

impl Key {
    /// Whether both are the same message, whatever it says by now.
    pub fn same_message(self, other: Key) -> bool {
        self.whose() == other.whose()
    }

    /// The part of it that stays while its sender changes the words.
    pub fn whose(self) -> (u32, u64) {
        (self.id, self.from)
    }

    /// One with this number, from nobody.
    #[cfg(test)]
    pub fn nth(id: u32) -> Key {
        Key { id, ..Key::default() }
    }
}

fn number_of(what: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotifItem {
    pub id: u32,
    pub aumid: String,
    pub app: String,
    pub title: String,
    pub body: String,
    pub at_ms: i64,
    /// A picture of who wrote it.
    pub face: Option<Face>,
    /// Where a click leads, when the message says so itself.
    pub link: Option<String>,
    /// The login code in it. Only ever kept in memory.
    pub code: Option<String>,
    /// A call, an alarm or a reminder: its buttons are needed.
    pub answer: bool,
    /// What its program calls it, where the message says nothing about a click
    /// itself (`activator`). Only ever kept in memory, and never shown or told.
    pub tag: Option<String>,
}

impl NotifItem {
    pub fn key(&self) -> Key {
        // Read the official way it may come without the id of its app.
        let from = if self.aumid.is_empty() { &self.app } else { &self.aumid };
        Key { id: self.id, from: number_of(from.to_lowercase()), says: number_of((&self.title, &self.body, &self.link, self.answer, &self.tag)) }
    }

    /// All of it in a number: another one, and the UI is told.
    pub fn digest(&self) -> u64 {
        number_of((self.key(), self.at_ms, self.face.as_ref().map(|f| (&f.path, f.round))))
    }
}

#[derive(Default)]
pub struct NotifStore {
    pub items: Vec<NotifItem>,
}

impl NotifStore {
    /// Adds or refreshes an item; true when Windows had not shown it before.
    pub fn upsert(&mut self, n: NotifItem) -> bool {
        match self.items.iter_mut().find(|i| i.id == n.id) {
            Some(i) => {
                *i = n;
                false
            }
            None => {
                self.items.push(n);
                true
            }
        }
    }

    /// This message, whatever it says by now.
    pub fn find(&self, key: Key) -> Option<&NotifItem> {
        self.items.iter().find(|i| i.id == key.id).filter(|i| i.key().same_message(key))
    }

    pub fn remove(&mut self, id: u32) {
        self.items.retain(|i| i.id != id);
    }

    /// Empties the list, returning those that were in it.
    pub fn clear(&mut self) -> Vec<Key> {
        self.items.drain(..).map(|i| i.key()).collect()
    }

    /// Items per app, newest first; apps ordered by their newest item.
    pub fn grouped(&self) -> Vec<(String, Vec<&NotifItem>)> {
        let mut sorted: Vec<&NotifItem> = self.items.iter().collect();
        sorted.sort_by(|a, b| b.at_ms.cmp(&a.at_ms).then(b.id.cmp(&a.id)));
        let mut out: Vec<(String, Vec<&NotifItem>)> = Vec::new();
        for i in sorted {
            match out.iter_mut().find(|(app, _)| *app == i.app) {
                Some((_, v)) => v.push(i),
                None => out.push((i.app.clone(), vec![i])),
            }
        }
        out
    }

    /// Drops items Windows no longer has (dismissed elsewhere).
    pub fn sync(&mut self, current_ids: &HashSet<u32>) {
        self.items.retain(|i| current_ids.contains(&i.id));
    }
}

/// The notifications the user got rid of. Removing one doesn't always take:
/// Windows can go on listing it, and it would be back. So each stays out until
/// Windows itself stops listing it, or lists another sender's under its number.
#[derive(Default, Debug)]
pub struct DismissTracker {
    /// `id -> dismissed_at_ms` while Windows is still looked at for them.
    pending: HashMap<u32, u64>,
    /// All that were dismissed and may still be listed, and whose they were;
    /// `None`: nobody had asked.
    gone: HashMap<u32, Option<u64>>,
}

impl DismissTracker {
    /// `from`: its sender (`Key::from`), if that is known.
    pub fn mark(&mut self, id: u32, from: Option<u64>, now_ms: u64) {
        self.pending.insert(id, now_ms);
        self.gone.insert(id, from);
    }

    pub fn mark_all(&mut self, keys: impl IntoIterator<Item = Key>, now_ms: u64) {
        for k in keys {
            self.mark(k.id, Some(k.from), now_ms);
        }
    }

    /// Drops expired tombstones; returns true when at least one expired.
    pub fn prune(&mut self, now_ms: u64) -> bool {
        let before = self.pending.len();
        self.pending.retain(|_, at| now_ms.saturating_sub(*at) < DISMISS_TOMBSTONE_MS);
        self.pending.len() != before
    }

    pub fn has_pending(&self, now_ms: u64) -> bool {
        self.pending.values().any(|at| now_ms.saturating_sub(*at) < DISMISS_TOMBSTONE_MS)
    }

    /// Forgets those Windows has dropped (`listed`: all it still has), though
    /// not at once: a list may be older than the click.
    pub fn forget(&mut self, listed: &HashSet<u32>, now_ms: u64) {
        self.prune(now_ms);
        self.gone.retain(|id, _| self.pending.contains_key(id) || listed.contains(id));
    }

    /// `items`, all there are, without those that were dismissed.
    pub fn filter(&mut self, mut items: Vec<NotifItem>, now_ms: u64) -> Vec<NotifItem> {
        self.forget(&items.iter().map(|i| i.id).collect(), now_ms);
        items.retain(|i| !self.was_dismissed(i));
        items
    }

    /// Whether the person got rid of this one, so that it must not come back.
    pub fn was_dismissed(&self, i: &NotifItem) -> bool {
        self.gone.get(&i.id).is_some_and(|from| from.is_none_or(|f| f == i.key().from))
    }
}

/// The muted list with `app` added (unless it is already there).
pub fn muted_with(muted: &[String], app: &str) -> Vec<String> {
    let mut out = muted.to_vec();
    if !is_muted(app, muted) {
        out.push(app.to_string());
    }
    out
}

/// Whether notifications from `app` are muted (exact name, any case).
pub fn is_muted(app: &str, muted: &[String]) -> bool {
    muted.iter().any(|m| m.eq_ignore_ascii_case(app))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(id: u32, app: &str, at: i64) -> NotifItem {
        NotifItem { id, aumid: format!("{app}.id"), app: app.into(), title: format!("t{id}"), at_ms: at, ..NotifItem::default() }
    }

    #[test]
    fn upsert_reports_new_only_once() {
        let mut s = NotifStore::default();
        assert!(s.upsert(n(1, "Mail", 10)));
        assert!(!s.upsert(n(1, "Mail", 10)));
        assert_eq!(s.items.len(), 1);
    }

    #[test]
    fn grouped_orders_apps_by_newest() {
        let mut s = NotifStore::default();
        for x in [n(1, "Mail", 10), n(2, "Chat", 30), n(3, "Mail", 20)] {
            s.upsert(x);
        }
        let g = s.grouped();
        assert_eq!(g.iter().map(|(a, _)| a.as_str()).collect::<Vec<_>>(), ["Chat", "Mail"]);
        assert_eq!(g[1].1.iter().map(|i| i.id).collect::<Vec<_>>(), [3, 1]);
    }

    #[test]
    fn sync_drops_missing() {
        let mut s = NotifStore::default();
        s.upsert(n(1, "Mail", 10));
        s.upsert(n(2, "Mail", 20));
        s.sync(&HashSet::from([2]));
        assert_eq!(s.items.iter().map(|i| i.id).collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn clear_returns_every_id() {
        let mut s = NotifStore::default();
        s.upsert(n(1, "Mail", 10));
        s.upsert(n(2, "Chat", 20));
        let mut ids: Vec<u32> = s.clear().iter().map(|k| k.id).collect();
        ids.sort();
        assert_eq!(ids, [1, 2]);
        assert!(s.items.is_empty());
    }

    #[test]
    fn muting_adds_an_app_once() {
        let m = muted_with(&["Mail".to_string()], "mail");
        assert_eq!(m, ["Mail"]);
        assert_eq!(muted_with(&m, "Teams"), ["Mail", "Teams"]);
    }

    #[test]
    fn muted_match_is_case_insensitive() {
        let muted = ["WhatsApp".to_string()];
        assert!(is_muted("whatsapp", &muted));
        assert!(!is_muted("WhatsApp Beta", &muted));
    }

    #[test]
    fn dismiss_tracker_suppresses_stale_ids_but_allows_brand_new_ones() {
        let mut t = DismissTracker::default();
        let stale = [n(1, "Mail", 10), n(2, "Chat", 20), n(3, "Mail", 30)];
        t.mark_all(stale[..2].iter().map(NotifItem::key), 1_000);
        let kept = t.filter(stale.to_vec(), 1_500);
        assert_eq!(kept.iter().map(|i| i.id).collect::<Vec<_>>(), [3]);
        assert_eq!(stale.each_ref().map(|i| t.was_dismissed(i)), [true, true, false]);
    }

    #[test]
    fn a_dismissed_ones_number_doesnt_keep_another_sender_out() {
        let mut t = DismissTracker::default();
        t.mark_all([n(7, "Mail", 10).key()], 0);
        // The same sender's with other words is still the one that was dismissed.
        let changed = NotifItem { title: "Updated".into(), aumid: "MAIL.id".into(), ..n(7, "Mail", 20) };
        assert!(t.filter(vec![changed], 100).is_empty());
        assert_eq!(t.filter(vec![n(7, "Chat", 30)], 200).len(), 1);
        // Taken away without anybody having asked whose it was.
        t.mark(7, None, 300);
        assert!(t.filter(vec![n(7, "Chat", 30)], 400).is_empty());
    }

    #[test]
    fn a_message_keeps_its_name_while_its_words_change() {
        let one = n(7, "Mail", 10);
        let later = NotifItem { at_ms: 99, aumid: "mail.ID".into(), ..one.clone() };
        assert_eq!(later.key(), one.key(), "the time alone is nothing to click differently for");
        assert!(later.digest() != one.digest(), "but the list says when it came");
        for other in [
            NotifItem { title: "x".into(), ..one.clone() },
            NotifItem { body: "x".into(), ..one.clone() },
            NotifItem { link: Some("a-b:c".into()), ..one.clone() },
            NotifItem { answer: true, ..one.clone() },
            NotifItem { tag: Some("8412".into()), ..one.clone() },
        ] {
            assert!(other.key() != one.key() && other.key().same_message(one.key()));
        }
        let another = NotifItem { aumid: "Chat.id".into(), ..one.clone() };
        assert!(!another.key().same_message(one.key()));
        let mut s = NotifStore::default();
        s.upsert(another.clone());
        assert_eq!((s.find(one.key()), s.find(another.key())), (None, Some(&another)));
    }

    #[test]
    fn a_dismissed_one_stays_out_as_long_as_windows_lists_it() {
        let late = 1_000 + DISMISS_TOMBSTONE_MS;
        let ids = |v: Vec<NotifItem>| v.iter().map(|i| i.id).collect::<Vec<_>>();
        let mut t = DismissTracker::default();
        let (mail, chat) = (n(1, "Mail", 10), n(2, "Chat", 20));
        t.mark_all([mail.key(), chat.key()], 1_000);
        // Much later 1 is gone from Windows, while 2 stubbornly remains.
        assert!(ids(t.filter(vec![chat.clone()], late)).is_empty());
        assert!(!t.was_dismissed(&mail), "gone from Windows, so forgotten");
        assert!(t.was_dismissed(&chat), "still listed: neither in the list nor popping up");
        assert!(ids(t.filter(vec![chat.clone()], late + 3_600_000)).is_empty(), "an hour later too");
        // Once Windows drops it, its number may come back with a new message.
        assert!(t.filter(vec![], late + 3_600_100).is_empty());
        assert!(!t.was_dismissed(&chat));
        assert_eq!(ids(t.filter(vec![chat], late + 3_600_200)), [2]);
    }

    #[test]
    fn clearing_a_list_keeps_out_what_was_in_it_and_nothing_else() {
        let mut t = DismissTracker::default();
        t.mark_all([1, 2, 3].map(|id| n(id, "A", 1).key()), 0);
        let late = DISMISS_TOMBSTONE_MS + 1;
        // Windows keeps handing the same ones back, in any order.
        assert!(t.filter(vec![n(3, "A", 1), n(2, "A", 1), n(1, "A", 1)], late).is_empty());
        // It drops 2; a new one comes and isn't held back.
        let got = t.filter(vec![n(1, "A", 1), n(3, "A", 1), n(4, "A", 2)], late + 1);
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [4]);
        assert_eq!([1, 2, 3].map(|id| t.was_dismissed(&n(id, "A", 1))), [true, false, true]);
    }
}
