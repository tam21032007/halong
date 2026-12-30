//! Whose banner it is that Windows shows, and so whether the island has said the
//! same. Nothing about the banner's window tells that, so it is worked out from
//! what is known: a message comes before its banner, which messages came when is
//! in Windows' list, and Windows shows them one after the other. Those that come
//! while a banner is there wait, and are then said in the same window, which
//! isn't gone in between (measured: 6.5 to 7.3 seconds for each). So the banner
//! stays away while the island has said every message that may be in it. Before one
//! it hasn't said can have its turn, or when the banner came for something that
//! isn't in the list, Windows gets it back: said twice is better than never.
//!
//! Times are those of Windows' list, Unix milliseconds. Pure, so that all of it
//! can be tried with made-up messages; `banner` has the window.

use super::store::{Key, NotifItem};

/// A banner comes this soon after its message, also on a PC that has much to do,
/// unless another one was there.
const SOON_MS: i64 = 5000;
/// Windows shows each message for at least this long.
const EACH_MS: i64 = 5000;
/// So long before the turn of a message the island hasn't said the banner has to be
/// back. More than the time between two looks (`banner::WAIT_MS`).
const AHEAD_MS: i64 = 1800;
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

/// What is to become of a banner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// The island says it all.
    Away,
    /// Nobody else says what it says.
    Back,
    /// The island has said what the banner says now, and has time for the rest.
    Later,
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
    /// What it says first came before this.
    at: i64,
    /// The list was read since, to its end, and what is new in it was noted.
    read: bool,
}

#[derive(Default)]
pub struct Whose {
    /// Those Windows hasn't shown to the end yet, as far as that is known, the
    /// oldest first.
    noted: Vec<Noted>,
    banner: Option<Came>,
    /// How many banners there were: an answer for an earlier one is none for
    /// this one, though the window may be the same.
    turn: u64,
    /// When the last banner went.
    went: i64,
    /// The banner that came then was over before its message was in the list.
    unknown: Option<i64>,
}

impl Whose {
    /// There is a new message, or an old one says something new, and Windows has
    /// a banner for it.
    pub fn note(&mut self, i: &NotifItem, now: i64) {
        let key = i.key();
        self.forget_old(now);
        // Sent at the same time as before it only says something new in its place.
        let told = self.noted.iter().find(|n| n.key.same_message(key) && n.at == i.at_ms).map_or(Told::NotYet, |n| n.told);
        self.noted.retain(|n| !n.key.same_message(key));
        // An old one that only tells how far it has come has no banner.
        if i.at_ms <= self.banner.map_or(now, |b| b.at) - SOON_MS {
            return;
        }
        if self.unknown.is_some_and(|at| i.at_ms <= at + TICK_MS) {
            self.unknown = None;
            return;
        }
        let place = self.noted.partition_point(|n| n.at <= i.at_ms);
        self.noted.insert(place, Noted { key, at: i.at_ms, told, answer: i.answer });
    }

    /// The island tells of this one, or has just told the same.
    pub fn tell(&mut self, key: Key, told: Told) {
        for n in self.noted.iter_mut().filter(|n| n.key == key && n.told == Told::NotYet) {
            n.told = told;
        }
    }

    /// Without a banner a message waits for its own only so long. One that came
    /// while another one's was there is said after that.
    fn forget_old(&mut self, now: i64) {
        if self.banner.is_none() && now - self.went > SOON_MS {
            self.noted.retain(|n| n.at > now - SOON_MS);
        }
    }

    /// A banner came: which turn that is.
    pub fn came(&mut self, now: i64) -> u64 {
        // The one before may still be there.
        if self.banner.is_some_and(|b| now - b.at >= SAME_MS) {
            self.went(now);
        }
        self.forget_old(now);
        self.turn += 1;
        self.banner = Some(Came { turn: self.turn, at: now, read: false });
        self.turn
    }

    /// The list was read for the banner of this turn, and all that is new in it
    /// was noted.
    pub fn read(&mut self, turn: u64) {
        if let Some(b) = self.banner.as_mut().filter(|b| b.turn == turn) {
            b.read = true;
        }
    }

    /// The banner went, and with it what it has said: the message it came for, and
    /// as many of those after it as there was time for.
    pub fn went(&mut self, now: i64) {
        let Some(b) = self.banner.take() else { return };
        self.went = now;
        let there = now - b.at;
        if there < SAME_MS {
            return;
        }
        if self.noted.first().is_some_and(|n| n.at <= b.at + TICK_MS) {
            self.noted.remove(0);
        } else {
            self.unknown = Some(b.at);
        }
        let more = (there / EACH_MS - 1).max(0) as usize;
        self.noted.drain(..more.min(self.noted.len()));
    }

    /// Those that the banner says, now or in their turn. None when what it came for
    /// isn't known.
    fn said_there(&self) -> &[Noted] {
        let known = self.banner.is_some_and(|b| self.noted.first().is_some_and(|n| n.at <= b.at + TICK_MS));
        if known { &self.noted } else { &[] }
    }

    /// Where the banner belongs at `now`, by what the island has said.
    pub fn verdict(&self, now: i64) -> Verdict {
        let all = self.said_there();
        let Some(b) = self.banner.filter(|b| b.read && !all.is_empty()) else { return Verdict::Back };
        if all.iter().any(|n| n.answer) {
            return Verdict::Back;
        }
        // Each one before it takes its time.
        match all.iter().position(|n| n.told == Told::NotYet) {
            None => Verdict::Away,
            Some(before) if now + AHEAD_MS < b.at + before as i64 * EACH_MS => Verdict::Later,
            Some(_) => Verdict::Back,
        }
    }

    /// Whether the banner came for this message, for certain.
    pub fn is_of(&self, key: Key) -> bool {
        let at = self.banner.map_or(i64::MIN, |b| b.at.saturating_add(TICK_MS));
        let first = self.said_there().iter().filter(|n| n.at <= at);
        first.clone().filter(|n| n.told != Told::Again).count() <= 1 && first.clone().any(|n| n.key.same_message(key))
    }

    /// Whether one with buttons that are needed is among them.
    pub fn wants_answer(&self) -> bool {
        self.banner.is_some() && self.noted.iter().any(|n| n.answer)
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

    impl Whose {
        /// Whether the island has said all that the banner says.
        fn told(&self) -> bool {
            self.verdict(self.banner.map_or(0, |b| b.at) + 1300) == Verdict::Away
        }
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
    fn of_two_messages_at_once_it_doesnt_matter_which_one_it_is() {
        // Windows shows both, one after the other, and the island has said both.
        let mut w = Whose::default();
        let turn = w.came(10_200);
        let (a, b) = (of(1, "A", 10_000), of(2, "B", 10_100));
        say(&mut w, &a, 10_250);
        w.read(turn);
        assert!(w.told() && w.is_of(a.key()));
        // One that turns up late: until the island has said it too, Windows has to.
        w.note(&b, 10_400);
        assert!(!w.told() && !w.is_of(a.key()) && !w.is_of(b.key()));
        w.tell(b.key(), Told::Yes);
        assert!(w.told());
        // Should the second one get a banner of its own, that one is known as well.
        let next = w.came(15_500);
        assert!(!w.told());
        w.read(next);
        assert!(w.told() && w.is_of(b.key()));
        // After that nothing is left that another banner could be about.
        let next = w.came(20_800);
        w.read(next);
        assert!(!w.told());
    }

    #[test]
    fn those_that_come_while_a_banner_is_there_are_said_in_the_same_one() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        for id in 1..4 {
            say(&mut w, &of(id, "Chat", 9_100 + i64::from(id) * 900), 10_250);
        }
        w.read(turn);
        assert!(w.told());
        // An app that is muted here writes meanwhile: nobody else says it.
        let muted = of(4, "Muted", 14_000);
        w.note(&muted, 14_050);
        assert!(!w.told());
        // The window goes once all four were shown, and nothing of them is left.
        w.went(37_000);
        let next = w.came(37_500);
        w.read(next);
        assert!(!w.told() && w.noted.is_empty());
    }

    #[test]
    fn the_island_has_time_for_a_message_until_its_turn_in_the_banner() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        say(&mut w, &of(1, "A", 10_000), 10_250);
        // The popup of the second one waits until the first one's was read.
        let second = of(2, "B", 10_050);
        w.note(&second, 10_250);
        w.read(turn);
        assert_eq!((w.verdict(11_500), w.verdict(12_800)), (Verdict::Later, Verdict::Later));
        assert_eq!(w.verdict(14_100), Verdict::Back, "it never came: Windows shows it from 15 200 on at the earliest");
        w.tell(second.key(), Told::Yes);
        assert_eq!(w.verdict(12_800), Verdict::Away);
        // The first one is what the banner says at once.
        let mut w = Whose::default();
        let turn = w.came(10_200);
        w.note(&of(1, "A", 10_000), 10_250);
        w.read(turn);
        assert_eq!(w.verdict(11_500), Verdict::Back);
    }

    #[test]
    fn a_message_that_was_said_and_says_more_now_is_still_said() {
        let mut w = Whose::default();
        let turn = w.came(10_200);
        say(&mut w, &of(1, "Download", 10_000), 10_250);
        w.read(turn);
        let on = |at_ms| NotifItem { title: "Half of it".into(), ..of(1, "Download", at_ms) };
        w.note(&on(10_000), 15_800);
        assert!(w.told());
        // Sent anew, it has a banner anew.
        w.note(&on(16_000), 16_050);
        assert!(!w.told());
    }

    #[test]
    fn what_the_banner_came_for_has_to_be_known() {
        // It isn't in the list. The next one is, and waits for that banner to end.
        let mut w = Whose::default();
        let turn = w.came(10_200);
        w.read(turn);
        say(&mut w, &of(2, "A", 12_000), 12_050);
        assert!(!w.told(), "the one that shows was never said");
        // In the list only when its banner was over: the next banner isn't about it.
        w.went(15_300);
        w.note(&of(1, "Late", 10_000), 15_350);
        let next = w.came(15_500);
        w.read(next);
        assert!(w.told() && w.noted.len() == 1);
    }

    #[test]
    fn an_old_message_that_only_changes_does_not_bring_the_banner_back() {
        // How far a download has come, in a message from a minute ago.
        let mut w = Whose::default();
        let turn = w.came(70_200);
        say(&mut w, &of(1, "A", 70_000), 70_250);
        w.read(turn);
        w.note(&of(2, "Download", 10_000), 70_600);
        assert!(w.told());
    }

    #[test]
    fn a_banner_that_takes_its_time_is_known_all_the_same() {
        let mut w = Whose::default();
        say(&mut w, &of(1, "A", 10_000), 10_050);
        let turn = w.came(13_500);
        w.read(turn);
        assert!(w.told());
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
