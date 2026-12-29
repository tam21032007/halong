//! Whose banner it is that Windows shows, and so whether the island has said the
//! same. Nothing about the banner's window tells that, so it is worked out from
//! what is known: a message comes before its banner, Windows shows one banner after
//! the other, and which messages came when is in its list. Only where that
//! leaves exactly one message, and the island has shown that one, does the banner
//! stay away. In any other case Windows gets it back: said twice is better than
//! never.
//!
//! Times are those of Windows' list, Unix milliseconds. Pure, so that all of it
//! can be tried with made-up messages; `banner` has the window.

use super::store::{Key, NotifItem};

/// A banner comes this soon after its message, unless another one was there.
const SOON_MS: i64 = 1800;
/// The clocks of a message and of its banner needn't agree to the last tick.
const TICK_MS: i64 = 50;
/// Two signs of a banner this close together are for the same one: nobody could
/// have seen the first.
const SAME_MS: i64 = 100;

/// Whether the island has told of a message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Told {
    /// Not that anybody has seen it: its popup may come, or wait for another one.
    NotYet,
    Yes,
    /// It says what was said a moment ago, as a phone does that shows the same
    /// message: not one more, but the same one again.
    Again,
}

#[derive(Clone, Copy)]
struct Noted {
    key: Key,
    at: i64,
    told: Told,
    /// Its buttons are needed.
    answer: bool,
}

#[derive(Clone, Copy)]
struct Came {
    turn: u64,
    /// It says something that came after this ...
    after: i64,
    /// ... and before it did itself.
    at: i64,
    /// The list was read since, to its end, and what is new in it was noted.
    read: bool,
}

#[derive(Default)]
pub struct Whose {
    noted: Vec<Noted>,
    banner: Option<Came>,
    /// How many banners there were: an answer for an earlier one is none for
    /// this one, though the window may be the same.
    turn: u64,
    /// When the last banner came, and when it went.
    last: i64,
    went: i64,
    /// What it could be about had come after this.
    before: i64,
}

impl Whose {
    /// There is a new message, or an old one says something new, and Windows has
    /// a banner for it.
    pub fn note(&mut self, i: &NotifItem, now: i64) {
        let key = i.key();
        let from = self.banner.map_or_else(|| self.after(now), |b| b.after);
        self.noted.retain(|n| n.at > from && !n.key.same_message(key));
        self.noted.push(Noted { key, at: i.at_ms, told: Told::NotYet, answer: i.answer });
    }

    /// The island tells of this one, or has just told the same.
    pub fn tell(&mut self, key: Key, told: Told) {
        for n in self.noted.iter_mut().filter(|n| n.key == key && n.told == Told::NotYet) {
            n.told = told;
        }
    }

    /// What came up to then isn't said by a banner that comes at `now`.
    fn after(&self, now: i64) -> i64 {
        if now - self.last < SAME_MS {
            return self.before;
        }
        // A message waits while another one's banner is there.
        let waited = self.banner.is_some() || now - self.went <= SOON_MS;
        if waited { self.last } else { self.last.max(now - SOON_MS) }
    }

    /// A banner came: which turn that is.
    pub fn came(&mut self, now: i64) -> u64 {
        let after = self.after(now);
        self.noted.retain(|n| n.at > after);
        self.turn += 1;
        self.banner = Some(Came { turn: self.turn, after, at: now, read: false });
        self.last = now;
        self.before = after;
        self.turn
    }

    /// The list was read for the banner of this turn, and all that is new in it
    /// was noted.
    pub fn read(&mut self, turn: u64) {
        if let Some(b) = self.banner.as_mut().filter(|b| b.turn == turn) {
            b.read = true;
        }
    }

    /// The banner went.
    pub fn went(&mut self, now: i64) {
        if self.banner.take().is_some() {
            self.went = now;
        }
    }

    /// Those it may be that the banner says.
    fn perhaps(&self) -> impl Iterator<Item = &Noted> + Clone {
        let (after, at) = self.banner.map_or((0, i64::MIN), |b| (b.after, b.at.saturating_add(TICK_MS)));
        self.noted.iter().filter(move |n| n.at > after && n.at <= at)
    }

    /// Whether there is one message only that the banner can be about.
    fn certain(&self) -> bool {
        self.perhaps().next().is_some() && self.perhaps().filter(|n| n.told != Told::Again).count() <= 1
    }

    /// Whether the island has said what the banner says, for certain.
    pub fn told(&self) -> bool {
        self.banner.is_some_and(|b| b.read) && self.certain() && self.perhaps().all(|n| n.told != Told::NotYet && !n.answer)
    }

    /// Whether the banner is about this message, for certain.
    pub fn is_of(&self, key: Key) -> bool {
        self.certain() && self.perhaps().any(|n| n.key.same_message(key))
    }

    /// Whether it may be one with buttons that are needed.
    pub fn wants_answer(&self) -> bool {
        self.perhaps().any(|n| n.answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A message of `app` that came at `at`.
    fn of(id: u32, app: &str, at_ms: i64) -> NotifItem {
        NotifItem { id, aumid: app.into(), title: "Hi".into(), at_ms, ..NotifItem::default() }
    }

    /// Noted and shown on the island at once.
    fn say(w: &mut Whose, i: &NotifItem, now: i64) {
        w.note(i, now);
        w.tell(i.key(), Told::Yes);
    }

    /// Said a moment ago already, in the words of another one.
    fn repeat(w: &mut Whose, i: &NotifItem, now: i64) {
        w.note(i, now);
        w.tell(i.key(), Told::Again);
    }

    #[test]
    fn a_banner_stays_away_for_the_one_message_the_island_shows() {
        // The banner is the first sign of it, and the list is read then.
        let mut w = Whose::default();
        let turn = w.came(10_200);
        say(&mut w, &of(1, "A", 10_000), 10_260);
        assert!(!w.told(), "there may be more in the list");
        w.read(turn);
        assert!(w.told());
        // Or Windows told of the message before.
        let mut w = Whose::default();
        say(&mut w, &of(1, "A", 10_000), 10_050);
        let turn = w.came(10_300);
        assert!(!w.told());
        w.read(turn);
        assert!(w.told());
    }

    #[test]
    fn a_recent_popup_does_not_claim_the_next_banner() {
        let mut w = Whose::default();
        let first = w.came(10_200);
        say(&mut w, &of(1, "A", 10_000), 10_260);
        w.read(first);
        assert!(w.told());
        // B's comes 500 ms later, and nothing new is in the list, in whichever
        // way the first one went.
        for gone in [true, false] {
            let mut w = Whose { noted: w.noted.clone(), ..w };
            if gone {
                w.went(10_650);
            }
            let next = w.came(10_700);
            w.read(next);
            assert!(!w.told(), "the island hasn't said it");
        }
    }

    #[test]
    fn an_old_ack_cannot_cancel_a_new_banner() {
        let mut w = Whose::default();
        let first = w.came(10_200);
        // The same window again for another message, before the answer is there.
        let next = w.came(10_700);
        say(&mut w, &of(2, "B", 10_600), 10_750);
        w.read(first);
        assert!(!w.told(), "that was for the banner before");
        w.read(next);
        assert!(w.told());
    }

    #[test]
    fn two_signs_at_once_are_for_one_banner() {
        for gone in [true, false] {
            let mut w = Whose::default();
            say(&mut w, &of(1, "A", 10_000), 10_050);
            w.came(10_200);
            if gone {
                w.went(10_210);
            }
            let turn = w.came(10_220);
            w.read(turn);
            assert!(w.told());
        }
    }

    #[test]
    fn a_reply_banner_stays_with_windows() {
        let call = NotifItem { answer: true, ..of(1, "Phone", 10_000) };
        // Known before its banner comes, or after.
        for before in [true, false] {
            let mut w = Whose::default();
            if before {
                say(&mut w, &call, 10_050);
            }
            let turn = w.came(10_200);
            if !before {
                say(&mut w, &call, 10_250);
            }
            assert!(w.wants_answer() && w.is_of(call.key()));
            w.read(turn);
            assert!(!w.told());
        }
        let mut w = Whose::default();
        w.came(10_200);
        say(&mut w, &of(2, "A", 10_100), 10_250);
        assert!(!w.wants_answer());
    }

    #[test]
    fn of_two_messages_nobody_knows_which_one_it_is() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        let (a, b) = (of(1, "A", 10_000), of(2, "B", 10_100));
        say(&mut w, &a, 10_250);
        w.read(turn);
        assert!(w.told() && w.is_of(a.key()));
        // One that turns up late makes it uncertain again.
        say(&mut w, &b, 10_400);
        assert!(!w.told() && !w.is_of(a.key()) && !w.is_of(b.key()));
        // The next one can be either too, or none.
        let next = w.came(15_500);
        w.read(next);
        assert!(!w.told());
    }

    #[test]
    fn what_came_after_the_banner_isnt_what_it_says() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        say(&mut w, &of(1, "A", 10_000), 10_250);
        w.read(turn);
        say(&mut w, &of(2, "A", 11_000), 11_050);
        assert!(w.told(), "somebody writes one line after the other");
        // The second one's waited until the first one's was gone.
        w.went(15_200);
        let next = w.came(15_400);
        w.read(next);
        assert!(w.told());
    }

    #[test]
    fn a_banner_is_given_back_for_what_the_island_doesnt_show() {
        // Its app is muted here, or its popup waits for another one to end.
        let mut w = Whose::default();
        let turn = w.came(10_200);
        let a = of(1, "A", 10_000);
        w.note(&a, 10_250);
        w.read(turn);
        assert!(!w.told() && w.is_of(a.key()));
        // The popup that shows says something else than the message does by now.
        w.tell(NotifItem { title: "Hello".into(), ..a.clone() }.key(), Told::Yes);
        assert!(!w.told());
        w.tell(a.key(), Told::Yes);
        assert!(w.told());
    }

    #[test]
    fn what_was_said_long_ago_isnt_what_a_banner_says_now() {
        // Its own banner never came.
        let mut w = Whose::default();
        say(&mut w, &of(1, "A", 10_000), 10_050);
        let turn = w.came(60_000);
        w.read(turn);
        assert!(!w.told());
        // Nothing is kept of it.
        w.went(65_000);
        for id in 2..9 {
            w.note(&of(id, "A", i64::from(id) * 100_000), i64::from(id) * 100_000);
            assert_eq!(w.noted.len(), 1);
        }
    }

    #[test]
    fn the_same_words_from_the_phone_are_no_second_message() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        say(&mut w, &of(1, "Chat", 10_000), 10_250);
        repeat(&mut w, &of(2, "Phone", 10_100), 10_260);
        w.read(turn);
        assert!(w.told());
        // The phone's own comes after that, and says nothing new.
        let mut w = Whose::default();
        w.came(10_200);
        repeat(&mut w, &of(2, "Phone", 11_000), 11_050);
        let next = w.came(11_200);
        w.read(next);
        assert!(w.told());
    }

    #[test]
    fn without_a_banner_there_is_nothing_to_say_about_one() {
        let mut w = Whose::default();
        let a = of(1, "A", 10_000);
        say(&mut w, &a, 10_050);
        assert!(!w.told() && !w.is_of(a.key()) && !w.wants_answer());
        w.read(1);
        w.went(11_000);
        assert!(!w.told());
    }
}
