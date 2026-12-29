//! "Dentist tomorrow 3pm" / "Họp nhóm 3 giờ chiều mai" → a title, a day and maybe a time. The words come from the files of the
//! languages, see `Words`; what stands here is only how they go together. One pass from left to right: what is a day, a time, a part
//! of the day or a length of time from now is taken, and the rest is the title.
//!
//! From Smooth (GPL-3.0-only), changed since.
use crate::date::Date;
use crate::words::{composed, has_marks, locales, without_marks, words, Locale, Part, Phrases, Span, Stretch, Words};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub title: String,
    pub day: Date,
    /// Minutes after midnight. `None` means a thing to do, not an appointment.
    pub minutes: Option<i64>,
}

type Say<'a> = &'a [&'static Words];
type Of = fn(&Words) -> &Phrases;

fn has(say: Say, of: Of, word: &str) -> bool {
    say.iter().any(|w| of(w).contains(&word))
}
/// The word itself, or with something short that the language puts behind it.
fn means(say: Say, written: &str, word: &str) -> bool {
    written.strip_prefix(word).is_some_and(|end| end.is_empty() || has(say, |w| &w.particles, end))
}
/// How many of the words from `at` on are this phrase.
fn fits(say: Say, low: &[String], at: usize, phrase: &str) -> Option<usize> {
    let mut n = 0;
    for p in phrase.split(' ') {
        if !means(say, low.get(at + n)?, p) {
            return None;
        }
        n += 1;
    }
    Some(n)
}

/// A number written in words that begins with the first of these, and how many of them it takes.
fn in_words(say: Say, words: &[&str]) -> Option<(i64, usize)> {
    say.iter().find_map(|w| {
        let one = |i: usize| w.numbers.iter().position(|n| words.get(i).is_some_and(|word| n.contains(word))).map(|n| n as i64 + 1);
        // "lăm" is five only behind ten: "giờ làm" without its marks has none.
        let first = one(0).filter(|_| !w.behind_tens.contains(&words[0]))?;
        let tens = |i: usize| words.get(i).is_some_and(|word| w.tens.contains(word));
        // "hai mươi lăm" is 25, "mười lăm" is 15. Where there is no word for tens, only what is in the list is a number.
        Some(match first {
            2..=9 if tens(1) => one(2).filter(|n| *n < 10).map_or((first * 10, 2), |n| (first * 10 + n, 3)),
            10 if !w.tens.is_empty() => one(1).filter(|n| *n < 10).map_or((10, 1), |n| (10 + n, 2)),
            _ => (first, 1),
        })
    })
}

// ------------------------------------------------------------------- times

/// `15:30`, `3pm`, `15h30`, `下午3点半`.
#[derive(Clone, Copy, Debug, Default)]
struct Time {
    h: i64,
    m: Option<i64>,
    /// Minutes to take away: "3 giờ kém 15", "halb vier".
    less: i64,
    part: Option<Part>,
    /// The part says today too.
    today: bool,
    /// Said to be a time by more than its digits.
    sure: bool,
    /// Could be something else, such as a price or 3g.
    maybe: bool,
    /// What follows the hour is a word for it, so minutes may still come.
    open: bool,
    /// Said as on a clock's face: 3 may be in the afternoon.
    face: bool,
}
impl Time {
    fn read(say: Say, tok: &str) -> Option<Time> {
        // Some languages put an ending behind it: 15:30'da.
        let tok = tok.split_once(['\'', '’']).filter(|t| !t.1.is_empty() && t.1.chars().all(char::is_alphabetic)).map_or(tok, |t| t.0);
        let tok = say.iter().flat_map(|w| &w.particles).filter_map(|p| tok.strip_suffix(p)).min_by_key(|t| t.len()).unwrap_or(tok);
        let cut = |of: Of| say.iter().flat_map(|w| of(w)).find_map(|p| tok.strip_suffix(p).or_else(|| tok.strip_prefix(p)));
        let (body, part) = match (cut(|w| &w.pm), cut(|w| &w.am)) {
            (Some(t), _) => (t.trim(), Some(Part::Afternoon)),
            (_, Some(t)) => (t.trim(), Some(Part::Morning)),
            _ => (tok, None),
        };
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let (h, rest) = body.split_at(digits);
        // "07:30" is in the morning.
        let face = say.iter().any(|w| w.face) && !h.starts_with('0');
        let mut t = Time { h: h.parse().ok().filter(|_| digits <= 2)?, part, sure: part.is_some(), face, ..Time::default() };
        if rest.is_empty() {
            return Some(t);
        }
        t.sure = true;
        if let Some(m) = rest.strip_prefix([':', '.']) {
            t.m = Some(m.parse().ok().filter(|_| m.len() == 2)?);
            t.maybe = rest.starts_with('.') && part.is_none();
            return Some(t);
        }
        let (clock, m) = say.iter().flat_map(|w| &w.clock).filter_map(|c| Some((*c, rest.strip_prefix(c)?))).min_by_key(|c| c.1.len())?;
        t.open = m.is_empty();
        t.m = if m.is_empty() { None } else { Some(minutes(say, m)?) };
        t.maybe = m.is_empty() && has(say, |w| &w.weak, clock);
        t.face &= on_a_face(say, clock);
        Some(t)
    }
    /// Minutes after midnight in this part of the day; more than a day has in the night after it.
    fn minutes(&self, part: Option<Part>) -> Option<i64> {
        // One with a name has only that.
        if self.less < 0 {
            return Some(-self.less);
        }
        let h = match (part, self.h) {
            // By itself it is the end of the day.
            (None | Some(Part::Evening | Part::Night), 24) if self.m.unwrap_or(0) == 0 => 24,
            (_, h) if h > 23 => return None,
            (Some(Part::Morning), h) if h > 12 => return None,
            (Some(Part::Morning), h) => h % 12,
            (Some(Part::Noon), h @ 1..=4) => h + 12,
            (Some(Part::Afternoon), h) if h < 12 => h + 12,
            (Some(Part::Evening | Part::Night), 0 | 12) => 24,
            (Some(Part::Evening), h) if h < 12 => h + 12,
            (Some(Part::Night), h @ 1..=5) => h + 24,
            (Some(Part::Night), h) if h < 12 => h + 12,
            (_, h) => h,
        };
        let m = self.m.unwrap_or(0);
        Some(h * 60 + m - self.less).filter(|all| m < 60 && *all >= 0)
    }
}
/// Whether the languages that write their hours with this word say them as on a clock's face.
fn on_a_face(say: Say, clock: &str) -> bool {
    say.iter().any(|w| w.face && w.clock.contains(&clock))
}
/// The part after the hour: `30`, `30分`, or half of it.
fn minutes(say: Say, m: &str) -> Option<i64> {
    if ["半", "반"].contains(&m) {
        return Some(30);
    }
    let n = m.bytes().take_while(u8::is_ascii_digit).count();
    ((1..=2).contains(&n) && (n == 2 && m.len() == 2 || has(say, |w| &w.minutes, &m[n..]))).then(|| m[..n].parse().ok())?
}

/// A part of the day in the text.
struct PartHit {
    part: Part,
    alone: Option<i64>,
    today: bool,
    /// Needs nothing beside it.
    whole: bool,
    n: usize,
}
#[derive(Clone, Copy)]
enum Ahead {
    Minutes(i64),
    Days(i64),
}

/// The words of a text, and what may begin at each of them.
struct Text<'a> {
    say: Say<'a>,
    typed: Vec<String>,
    /// As they are compared.
    low: Vec<String>,
    today: Date,
    /// Typed without any marks, though its language has them.
    bare: bool,
}
impl Text<'_> {
    /// How many of the words from `at` on are one of these phrases, the longest one counts.
    fn phrase(&self, of: Of, at: usize) -> Option<usize> {
        self.say.iter().flat_map(|w| of(w)).filter_map(|p| fits(self.say, &self.low, at, p)).max()
    }
    /// The same with what the phrase means.
    fn meant<T: Copy>(&self, of: fn(&Words) -> &Vec<(Phrases, T)>, at: usize) -> Option<(T, usize)> {
        let all = self.say.iter().flat_map(|w| of(w));
        all.flat_map(|(words, what)| words.iter().map(move |p| (p, *what))).filter_map(|(p, what)| Some((what, fits(self.say, &self.low, at, p)?))).max_by_key(|f| f.1)
    }
    /// How many of the words right before `at` are one of these phrases.
    fn behind(&self, of: Of, at: usize) -> usize {
        let fits = |p: &str| {
            let mut n = 0;
            for p in p.rsplit(' ') {
                n += 1;
                if at < n || self.low[at - n] != p {
                    return None;
                }
            }
            Some(n)
        };
        self.say.iter().flat_map(|w| of(w)).filter_map(|p| fits(p)).max().unwrap_or(0)
    }
    fn is(&self, of: Of, at: usize) -> bool {
        self.low.get(at).is_some_and(|w| has(self.say, of, w))
    }
    fn len(&self) -> usize {
        self.low.len()
    }
    /// The words from `at` on, for `in_words`.
    fn from(&self, at: usize) -> Vec<&str> {
        self.low.iter().skip(at).take(3).map(String::as_str).collect()
    }
    /// Nothing that the number before `at` could count.
    fn closed(&self, at: usize) -> bool {
        let day: [Of; 5] = [|w| &w.today, |w| &w.tomorrow, |w| &w.after_tomorrow, |w| &w.joiners, |w| &w.until];
        let named = || self.say.iter().flat_map(|w| w.days.iter().flatten()).any(|p| fits(self.say, &self.low, at, p).is_some());
        at >= self.len() || self.part(at).is_some() || day.into_iter().any(|of| self.phrase(of, at).is_some()) || named() || self.meant(|w| &w.spans, at).is_some()
    }

    /// "chiều", "buổi sáng", "de la tarde", "pm".
    fn part(&self, at: usize) -> Option<PartHit> {
        if self.phrase(|w| &w.never, at).is_some() {
            return None;
        }
        let skip = self.phrase(|w| &w.whole, at).unwrap_or(0);
        let from = at + skip;
        let plain = |of: Of, part| self.phrase(of, from).map(|n| PartHit { part, alone: None, today: false, whole: false, n: n + skip });
        let told = |s: &Stretch| {
            let n = s.words.iter().filter_map(|p| fits(self.say, &self.low, from, p)).max()?;
            Some(PartHit { part: s.part, alone: Some(s.alone), today: s.today, whole: s.today || skip > 0, n: n + skip })
        };
        let all = self.say.iter().flat_map(|w| &w.parts).filter_map(told);
        all.chain(plain(|w| &w.pm, Part::Afternoon)).chain(plain(|w| &w.am, Part::Morning)).max_by_key(|p| p.n)
    }

    /// The minutes behind the hour: "30", "30 phút", "mười lăm".
    fn minutes_at(&self, at: usize) -> Option<(i64, usize)> {
        let tok = self.low.get(at)?;
        let unit = |i: usize| self.is(|w| &w.minutes, i);
        // "7h 10 người" are ten of them.
        let free = |i: usize| !self.is(|w| &w.counted, i) && self.phrase(|w| &w.crowd, i).is_none();
        let digits = tok.bytes().all(|b| b.is_ascii_digit());
        if digits && tok.len() <= 2 && unit(at + 1) {
            return Some((tok.parse().ok()?, 2));
        }
        if let Some(m) = minutes(self.say, tok) {
            return free(at + 1).then_some((m, 1));
        }
        let (m, n) = in_words(self.say, &self.from(at)).filter(|(m, _)| *m >= 5 && *m < 60)?;
        if unit(at + n) { Some((m, n + 1)) } else { free(at + n).then_some((m, n)) }
    }
    /// An hour with its minutes that begins at this word, and where it goes on. It need not be a time: `sure` tells.
    fn hour(&self, at: usize) -> Option<(Time, usize)> {
        let half_to = self.is(|w| &w.half_to, at);
        let mut i = at + half_to as usize;
        let tok = self.low.get(i)?;
        // "15:00-16:00", "3-5h": it begins then.
        let range = tok.split_once(['-', '–']).filter(|(a, b)| [a, b].iter().all(|t| t.starts_with(|c: char| c.is_ascii_digit())));
        let from = range.and_then(|(a, b)| {
            let end = Time::read(self.say, b).filter(|t| t.sure)?;
            let begin = Time::read(self.say, a)?;
            Some(Time { part: begin.part.or(end.part), sure: true, maybe: false, open: false, ..begin })
        });
        let mut t = if let Some(t) = from.or_else(|| Time::read(self.say, tok)) {
            i += 1;
            t
        } else {
            let (h, n) = in_words(self.say, &self.from(i))?;
            // A word is an hour only where something says so.
            let units: [Of; 2] = [|w| &w.clock, |w| &w.half];
            let told = units.into_iter().any(|of| self.phrase(of, i + n).is_some());
            if !told && self.behind(|w| &w.at, at) == 0 {
                return None;
            }
            i += n;
            Time { h, face: true, ..Time::default() }
        };
        if let Some(clock) = self.low.get(i).filter(|w| !t.open && self.say.iter().flat_map(|s| &s.clock).any(|c| means(self.say, w, c))) {
            // "15 Uhr", or "15.30 Uhr"
            (t.sure, t.open, t.maybe) = (true, t.m.is_none(), t.m.is_none() && has(self.say, |w| &w.weak, clock));
            t.face &= on_a_face(self.say, clock) || self.low.get(i - 1).is_some_and(|w| !w.starts_with(|c: char| c.is_ascii_digit()));
            i += 1;
        }
        if t.open {
            if let Some((m, n)) = self.minutes_at(i) {
                (t.m, t.maybe) = (Some(m), false);
                i += n;
            }
        } else if t.m.is_some() && self.is(|w| &w.minutes, i) && self.low.get(i - 1).is_some_and(|w| w.ends_with(|c: char| c.is_ascii_digit()) && !w.contains([':', '.'])) {
            // "3h15 phút"
            i += 1;
        }
        if t.m.is_none() {
            if let Some(n) = self.phrase(|w| &w.half, i) {
                (t.m, t.sure, t.maybe) = (Some(30), true, false);
                i += n;
            } else if let Some(n) = self.phrase(|w| &w.less, i) {
                let words = self.from(i + n);
                let digits = words.first().and_then(|w| w.parse().ok()).map(|m| (m, 1));
                if let Some((m, k)) = digits.or_else(|| in_words(self.say, &words)).filter(|(m, _)| (1..60).contains(m)) {
                    (t.less, t.sure, t.maybe) = (m, true, false);
                    i += n + k + self.is(|w| &w.minutes, i + n + k) as usize;
                }
            }
        }
        if half_to {
            (t.less, t.sure, t.maybe, t.face) = (30, true, false, true);
        }
        // "mở cửa 24h" is all day long.
        t.maybe |= t.h == 24 && t.m.is_none();
        Some((t, i))
    }
    /// A time that begins at this word, and how many words it takes.
    fn time(&self, at: usize) -> Option<(Time, usize)> {
        if let Some((m, n)) = self.meant(|w| &w.clocks, at) {
            return Some((Time { h: 0, m: Some(0), less: -m, sure: true, ..Time::default() }, n));
        }
        let before = self.part(at);
        let mut i = at + before.as_ref().map_or(0, |p| p.n);
        // "chiều lúc 3h"
        if before.as_ref().is_some_and(|p| p.alone.is_some()) {
            i += self.phrase(|w| &w.at, i).filter(|n| self.hour(i + n).is_some()).unwrap_or(0);
        }
        let led = i > at && self.behind(|w| &w.at, i) > 0 || self.behind(|w| &w.at, at) > 0;
        let (mut t, mut i) = self.hour(i)?;
        // "tối 20" is that day's evening.
        if !t.sure && !led && t.h > 12 && before.is_some() && self.say.iter().any(|w| w.bare_day) {
            return None;
        }
        // Its end is not needed, but says what it is: "từ 3h đến 5h chiều", "15 bis 16 Uhr".
        let end = |i: usize| {
            let (end, next) = self.hour(i + self.phrase(|w| &w.until, i)?)?;
            let part = self.part(next).filter(|_| end.part.is_none());
            (end.sure || part.is_some()).then_some((end.part, part, next))
        };
        t.sure |= end(i).is_some();
        let after = self.part(i).filter(|_| before.is_none() && t.part.is_none());
        // A number and nothing but a word beside it: "9 de la noche" is a time, "phòng 3 sáng mai" and "2 дня" are not.
        if !t.sure && !led {
            // "phòng 3 chiều mai", "chương 1 2 3 tối nay"
            let numbered = || at > 0 && (self.is(|w| &w.not_behind, at - 1) || self.is(|w| &w.numbered, at - 1) || self.low[at - 1].bytes().all(|b| b.is_ascii_digit()));
            let alone = after.as_ref().is_some_and(|p| !self.is(|w| &w.counted, i) && !(p.alone.is_some() && numbered()));
            if !(alone || before.is_some() && self.closed(i) || t.part.is_some()) {
                return None;
            }
        }
        let hit = |t: &mut Time, p: Option<PartHit>| {
            if let Some(p) = p {
                t.part = t.part.or(Some(p.part));
                t.today |= p.today;
                p.n
            } else {
                0
            }
        };
        hit(&mut t, before);
        i += hit(&mut t, after);
        if !t.sure && t.part.is_none() {
            // "lúc 3", "a las 9"
            if !led || !self.closed(i) {
                return None;
            }
            t.face = true;
        }
        if let Some((own, part, next)) = end(i) {
            t.part = t.part.or(own);
            i = next + hit(&mut t, part);
        }
        t.maybe &= t.part.is_none();
        t.minutes(t.part)?;
        Some((t, i - at))
    }

    /// A short form is a day after a joiner ("on sat", "w pt"), or when it is not the first word and nothing but a time follows
    /// it ("Dentist sat 3pm"). Never right after "the".
    fn means_day(&self, at: usize, n: usize) -> bool {
        if self.behind(|w| &w.joiners, at) > 0 {
            return true;
        }
        let rest = at + n;
        // Where the whole name is two words, a short one says what it is ("CN họp lớp").
        let first = at == 0 && self.say.iter().any(|w| w.unmarked && w.short.contains(&self.low[at].as_str()));
        first || at > 0 && self.low[at - 1] != "the" && (rest == self.len() || self.time(rest).is_some_and(|t| rest + t.1 == self.len()))
    }
    /// Today, tomorrow or the day after. `beside`: next to a time, a day or a part of the day.
    fn near(&self, at: usize, beside: bool) -> Option<(Date, usize)> {
        let near: [(Of, i64); 3] = [(|w| &w.today, 0), (|w| &w.tomorrow, 1), (|w| &w.after_tomorrow, 2)];
        let (days, n) = near.into_iter().filter_map(|(of, days)| Some((days, self.phrase(of, at)?))).max_by_key(|d| d.1)?;
        let next = at + n;
        if n == 1 && !beside {
            let goes_on = || next == self.len() || self.phrase(|w| &w.joiners, next).is_some() || self.time(next).is_some();
            if self.is(|w| &w.near, at) && at > 0 && !goes_on() {
                return None;
            }
            // "Gọi Mai 15:00" is about somebody.
            let capital = |t: &String| t.starts_with(char::is_uppercase);
            let shouted = !self.typed.iter().any(|t| t.contains(char::is_lowercase));
            if self.is(|w| &w.names, at) && at > 0 && capital(&self.typed[at]) && !shouted && self.behind(|w| &w.at, at) == 0 {
                return None;
            }
        }
        Some((self.today.add(days), n))
    }
    /// A day by its name, with what is said about it: "thứ hai tuần sau", "Friday", "thứ sáu ngày 15/1".
    fn weekday(&self, at: usize, beside: bool) -> Option<(Date, usize)> {
        let of = |w: usize| self.say.iter().filter_map(|s| s.days.get(w)).flatten().filter_map(|p| fits(self.say, &self.low, at, p)).max();
        let (wd, n) = (0..7).filter_map(|w| Some((w, of(w)?))).max_by_key(|d| d.1)?;
        if n == 1 && has(self.say, |w| &w.short, &self.low[at]) && !beside && !self.means_day(at, n) {
            return None;
        }
        let next = at + n;
        let digit = self.low[next - 1].ends_with(|c: char| c.is_ascii_digit());
        // "lần thứ hai", "thu 2 triệu", and "gặp Thu ba giờ chiều".
        if !beside && at > 0 && self.is(|w| &w.not_behind, at - 1) || digit && self.is(|w| &w.counted, next) || n > 1 && self.is(|w| &w.clock, next) {
            return None;
        }
        // The date says which one it is.
        let joined = || self.phrase(|w| &w.joiners, next).and_then(|k| self.date(next + k).map(|(date, m)| (date, k + m)));
        if let Some((date, m)) = self.date(next).or_else(joined) {
            return Some((date, n + m));
        }
        let ahead = (wd as i64 - self.today.weekday() as i64).rem_euclid(7);
        let coming = self.today.add(if ahead == 0 { 7 } else { ahead });
        match self.meant(|w| &w.spans, next) {
            Some((Span::Week(k), m)) => return Some((self.today.week_start(true).add(7 * k + wd as i64), n + m)),
            // "thứ hai đầu tuần"
            Some((Span::Monday(k), m)) if wd == 0 => return Some((self.today.week_start(true).add(7 * k), n + m)),
            _ => {}
        }
        if let Some(m) = self.phrase(|w| &w.this, next) {
            return Some((self.today.add(ahead), n + m));
        }
        // "thứ hai sau giờ làm" is after work.
        let behind = self.coming(next).or_else(|| self.phrase(|w| &w.coming_last, next).filter(|m| self.hour(next + m).is_none() && self.closed(next + m)));
        Some((coming, n + behind.unwrap_or(0)))
    }
    /// The words that say it is the next one. "thứ hai tới nhà Nam" is a visit.
    fn coming(&self, at: usize) -> Option<usize> {
        self.phrase(|w| &w.coming, at).filter(|m| !self.is(|w| &w.places, at + m))
    }
    /// "tuần sau", "cuối tháng".
    fn span(&self, at: usize) -> Option<(Date, usize)> {
        let (span, n) = self.meant(|w| &w.spans, at)?;
        let t = self.today;
        let monday = t.week_start(true);
        let month = |k: i64| Date { d: 1, ..t }.add_months(k as i32);
        // "cuối tháng 5", "cuối tháng tư"
        let named = || {
            let digits = || Some((self.low.get(at + n)?.parse::<i64>().ok()?, 1));
            // "đầu tháng ba má lên chơi" is about the parents.
            let words = || in_words(self.say, &self.from(at + n)).filter(|(m, k)| ![1, 3].contains(m) || self.closed(at + n + k));
            let (m, k) = digits().or_else(words)?;
            let m = u8::try_from(m).ok().filter(|m| (1..=12).contains(m))?;
            let first = Date { m, d: 1, ..t };
            Some((if m < t.m { Date { y: t.y + 1, ..first } } else { first }, n + k))
        };
        let fifteenth = |first: Date| Date { d: 15, ..first };
        let last = |first: Date| Date { d: first.month_len(), ..first };
        Some(match span {
            Span::Week(k) => {
                // "tuần sau thứ hai"
                if let Some((wd, m)) = (0..7).filter_map(|w| Some((w, self.say.iter().filter_map(|s| s.days.get(w)).flatten().filter_map(|p| fits(self.say, &self.low, at + n, p)).max()?))).max_by_key(|d| d.1) {
                    return Some((monday.add(7 * k + wd as i64), n + m));
                }
                (k > 0).then_some((t.add(7 * k), n))?
            }
            Span::Monday(k) => (monday.add(7 * k), n),
            // At the weekend itself it is the day after, or the next one.
            Span::Saturday(0) if t.weekday() == 5 => (t.add(1), n),
            Span::Saturday(0) if t.weekday() == 6 => (t.add(6), n),
            Span::Saturday(k) => (monday.add(7 * k + 5), n),
            Span::Wednesday(k) => (monday.add(7 * k + 2), n),
            Span::Month(k) => {
                // "tháng sau ngày 5"
                let lead = self.phrase(|w| &w.date, at + n);
                let day = lead.and_then(|lead| self.day_number(at + n + lead).map(|(d, m)| (d, lead + m)));
                match day.filter(|(d, _)| *d <= month(k).month_len()) {
                    Some((d, m)) => (Date { d, ..month(k) }, n + m),
                    None => (t.add_months(k as i32), n),
                }
            }
            Span::First(0) if named().is_some() => named()?,
            Span::Middle(0) if named().is_some() => named().map(|(first, n)| (fifteenth(first), n))?,
            Span::Last(0) if named().is_some() => named().map(|(first, n)| (last(first), n))?,
            // The next one there is.
            Span::First(0) => (month(i64::from(t.d > 1)), n),
            Span::Middle(0) => (fifteenth(month(i64::from(t.d > 15))), n),
            Span::First(k) => (month(k), n),
            Span::Middle(k) => (fifteenth(month(k)), n),
            Span::Last(k) => (last(month(k)), n),
        })
    }

    /// The next time the calendar shows this.
    fn next_date(&self, m: u8, d: u8) -> Option<Date> {
        let there = |x: &Date| (1..=12).contains(&x.m) && x.d >= 1 && x.d <= x.month_len();
        (0..=8).map(|y| Date { y: self.today.y + y, m, d }).find(|x| there(x) && *x >= self.today)
    }
    /// `15/1`, `15.1.`, `15-1-2027`, `2027-01-15`. `led`: a word before it says that it is one.
    fn in_digits(&self, at: usize, led: bool) -> Option<Date> {
        let tok = self.typed.get(at)?.trim_matches([',', ';', '(', ')', '!', '?', ':']);
        let tok = self.say.iter().flat_map(|w| &w.glued).find_map(|g| tok.strip_prefix(g)).unwrap_or(tok);
        // Of "28-30/12" and "28/12-30/12" the first day counts.
        let first = tok.split_once(['-', '–']).filter(|(_, end)| end.contains('/')).map(|(first, end)| match first.contains('/') {
            true => first.to_string(),
            false => first.to_string() + &end[end.find('/').unwrap_or(0)..],
        });
        let tok = first.as_deref().unwrap_or(tok);
        let sep = ['/', '-', '.'].into_iter().find(|s| tok.contains(*s))?;
        let dot = sep == '.' && tok.ends_with('.');
        let parts: Vec<&str> = tok.trim_end_matches('.').split(sep).collect();
        let said = sep == '/' || led || dot || parts.len() == 3;
        if !said || parts.len() > 3 || !parts.iter().all(|p| (1..=4).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let n = |i: usize| parts.get(i).and_then(|p| p.parse::<i32>().ok());
        let small = |i: usize| n(i).and_then(|v| u8::try_from(v).ok()).filter(|_| parts[i].len() <= 2);
        let (y, m, d) = match parts.len() {
            3 if parts[0].len() == 4 => (n(0), small(1)?, small(2)?),
            3 if parts[2].len() == 2 => (n(2).map(|y| y + 2000), small(1)?, small(0)?),
            3 if parts[2].len() == 4 => (n(2), small(1)?, small(0)?),
            2 => (None, small(1)?, small(0)?),
            _ => return None,
        };
        match y {
            Some(y) => Some(Date { y, m, d }).filter(|x| (1970..2200).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= x.month_len()),
            None => self.next_date(m, d),
        }
    }
    /// The number of a day: `15`, `15.`, `1er`, "mười lăm".
    fn day_number(&self, at: usize) -> Option<(u8, usize)> {
        let tok = self.low.get(at)?;
        let digits = tok.bytes().take_while(u8::is_ascii_digit).count();
        let (d, n) = match digits {
            0 => in_words(self.say, &self.from(at))?,
            1 | 2 if ["", "er", "º", "ª", "°", "-го", "го", "e"].contains(&&tok[digits..]) => (tok[..digits].parse().ok()?, 1),
            _ => return None,
        };
        u8::try_from(d).ok().filter(|d| (1..=31).contains(d)).map(|d| (d, n))
    }
    /// A month behind the number of a day, as this and how many words it takes.
    fn month(&self, at: usize) -> Option<(Date, usize)> {
        let this = Date { d: 1, ..self.today };
        let from = at + self.phrase(|w| &w.of, at).unwrap_or(0);
        let named = |m: usize| self.say.iter().filter_map(|s| s.months.get(m)).flatten().filter_map(|p| fits(self.say, &self.low, from, p)).max();
        if let Some((m, n)) = (0..12).filter_map(|m| Some((m, named(m)?))).max_by_key(|m| m.1) {
            return Some((Date { m: m as u8 + 1, y: 0, d: 1 }, from + n - at));
        }
        let n = self.phrase(|w| &w.month, at)?;
        let next = at + n;
        if let Some(k) = self.phrase(|w| &w.this, next) {
            return Some((this, n + k));
        }
        let later: [Of; 2] = [|w| &w.coming, |w| &w.coming_last];
        if let Some(k) = later.into_iter().filter_map(|of| self.phrase(of, next)).max() {
            return Some((this.add_months(1), n + k));
        }
        let digits = self.low.get(next).and_then(|w| w.parse::<i64>().ok()).map(|m| (m, 1));
        let (m, k) = digits.or_else(|| in_words(self.say, &self.from(next)))?;
        u8::try_from(m).ok().filter(|m| (1..=12).contains(m)).map(|m| (Date { m, y: 0, d: 1 }, n + k))
    }
    /// A date that begins at this word: "15/1", "ngày 15 tháng 1", "mùng 5", "15. Januar 2027", "ngày 28 này".
    fn date(&self, at: usize) -> Option<(Date, usize)> {
        let (date, n) = self.date_alone(at)?;
        Some((date, n + self.phrase(|w| &w.this, at + n).or_else(|| self.coming(at + n)).unwrap_or(0)))
    }
    /// Whether the number at `at` is a day although nothing before it says so: "sáng 28", "28 này". From 13 on, as "chiều 3" is an
    /// hour, and nothing that is counted: "tối 20 người".
    fn is_bare_day(&self, at: usize) -> bool {
        let big = self.low[at].parse::<u8>().is_ok_and(|d| (13..=31).contains(&d));
        let behind_part = || (1..=3.min(at)).any(|k| self.part(at - k).is_some_and(|p| p.alone.is_some() && p.n == k));
        let counts: [Of; 5] = [|w| &w.counted, |w| &w.crowd, |w| &w.minutes, |w| &w.hours, |w| &w.until];
        let counted = || counts.into_iter().any(|of| self.phrase(of, at + 1).is_some());
        big && self.say.iter().any(|w| w.bare_day) && !counted() && (self.phrase(|w| &w.this, at + 1).is_some() || behind_part())
    }
    fn date_alone(&self, at: usize) -> Option<(Date, usize)> {
        // In a language without them (English), a number and a stroke may be anything.
        if !self.say.iter().any(|w| !w.months.is_empty() || !w.month.is_empty()) {
            return None;
        }
        let lead = self.phrase(|w| &w.date, at).unwrap_or(0);
        let from = at + lead;
        let led = lead > 0 || self.behind(|w| &w.date, at) > 0;
        if !led && (at > 0 && self.is(|w| &w.not_behind, at - 1) || self.phrase(|w| &w.never, from).is_some()) {
            return None;
        }
        let counted = |i: usize| self.is(|w| &w.counted, i);
        // "mùng 1 tết", "15/8 âm lịch"
        let moon = |i: usize| self.is(|w| &w.moon, i);
        if let Some(date) = self.in_digits(from, led).filter(|_| led || !counted(from + 1)) {
            return (!moon(from + 1)).then_some((date, lead + 1));
        }
        let (d, n) = self.day_number(from)?;
        let next = from + n;
        if let Some((month, k)) = self.month(next) {
            let mut end = next + k;
            // "năm 2027", "de 2027", "2027", "năm sau"
            let skip = self.phrase(|w| &w.year, end).or_else(|| self.phrase(|w| &w.of, end)).unwrap_or(0);
            let year = self.low.get(end + skip).filter(|w| w.len() == 4).and_then(|w| w.parse::<i32>().ok()).filter(|y| (2000..2200).contains(y));
            let after = self.phrase(|w| &w.year, end).and_then(|s| Some(s + self.phrase(|w| &w.coming_last, end + s).or_else(|| self.phrase(|w| &w.coming, end + s))?));
            let date = if let Some(y) = year {
                end += skip + 1;
                Date { y, ..month }
            } else if let Some(k) = after {
                end += k;
                Date { y: self.today.y + 1, ..month }
            } else if month.y == 0 {
                // "3 tháng 1 lần" is how often.
                return self.next_date(month.m, d).filter(|_| (led || !counted(end)) && !moon(end)).map(|date| (date, end - at));
            } else {
                month
            };
            return (d <= date.month_len()).then_some((Date { d, ..date }, end - at));
        }
        // Only the day: the next one with that number. "ngày 2 lần" and "ngày 3 giờ" are none.
        if lead == 0 && !self.is_bare_day(from) || counted(next) || moon(next) || self.is(|w| &w.clock, next) || self.is(|w| &w.month, next) {
            return None;
        }
        let months = (0..13).map(|k| Date { d: 1, ..self.today }.add_months(k)).filter(|m| d <= m.month_len()).map(|m| Date { d, ..m });
        months.into_iter().find(|x| *x >= self.today).map(|date| (date, next - at))
    }
    /// A day that begins at this word, and how many words it takes.
    fn day(&self, at: usize, beside: bool) -> Option<(Date, usize)> {
        if at >= self.len() || self.phrase(|w| &w.never, at).is_some() {
            return None;
        }
        // The last of equally long ones counts: "ngày mốt" isn't the first of a month.
        [self.date(at), self.span(at), self.weekday(at, beside), self.near(at, beside)].into_iter().flatten().max_by_key(|d| d.1)
    }

    /// How long these words are, when they are nothing but a length of time.
    fn stretch(&self, from: usize, end: usize) -> Option<Ahead> {
        if let Some((m, n)) = self.meant(|w| &w.lengths, from) {
            if from + n == end {
                return Some(if m % 1440 == 0 { Ahead::Days(m / 1440) } else { Ahead::Minutes(m) });
            }
        }
        let words = self.from(from);
        let first = *words.first()?;
        let digits = first.replace(',', ".").parse::<f64>().ok().filter(|_| first.len() <= 5 && first.starts_with(|c: char| c.is_ascii_digit())).map(|x| (x, 1));
        let half = || has(self.say, |w| &w.halves, first).then_some((0.5, 1));
        if let Some((x, n)) = digits.or_else(half).or_else(|| in_words(self.say, &words).map(|(x, n)| (x as f64, n))) {
            if let Some((days, k)) = self.meant(|w| &w.units, from + n) {
                let next = from + n + k;
                // "1 tháng rưỡi"
                let half = self.phrase(|w| &w.half, next).filter(|_| next < end).unwrap_or(0);
                let all = ((x + if half > 0 { 0.5 } else { 0.0 }) * days as f64).round() as i64;
                return (next + half == end && all > 0 && all <= 3_660).then_some(Ahead::Days(all));
            }
        }
        let (secs, told) = measure(self.say, &self.low[from..end].join(" "))?;
        told.then_some(Ahead::Minutes((secs + 59) / 60))
    }
    /// So long from now: "sau 20 phút", "2 tiếng nữa", "in 3 days".
    fn ahead(&self, at: usize) -> Option<(Ahead, usize)> {
        let lead = self.phrase(|w| &w.before, at).unwrap_or(0);
        let from = at + lead;
        for end in (from + 1..=(from + 7).min(self.len())).rev() {
            let last = || self.phrase(|w| &w.later_last, end).filter(|n| at == 0 || end + n == self.len());
            let tail = self.phrase(|w| &w.later, end).or_else(last).unwrap_or(0);
            if lead + tail == 0 {
                continue;
            }
            let Some(long) = self.stretch(from, end) else { continue };
            // "sau 5h" is after five o'clock, "sau 2h" is two hours from now.
            let hour = || self.behind(|w| &w.joiners, from) > 0 && self.hour(from).is_some_and(|(t, i)| i == end && t.sure && (t.h > 4 || self.part(end).is_some()));
            return (tail > 0 || !hour()).then_some((long, end + tail - at));
        }
        None
    }
}

// --------------------------------------------------------------- the whole

/// Puts spaces behind a day and a time that some languages write together with the rest: `明日の15時に歯医者`, `明天下午3点看牙医`.
/// Only at the beginning, or it would find some inside of words.
fn apart(w: &'static Words, part: &str) -> String {
    let mut out = String::new();
    let mut rest = part;
    let half = |t: &str| w.am.iter().chain(&w.pm).filter(|h| t.starts_with(**h)).map(|h| h.len()).max();
    loop {
        let days = [&w.today, &w.tomorrow, &w.after_tomorrow].into_iter().chain(&w.days).flatten();
        let day = days.filter(|d| rest.starts_with(**d)).map(|d| d.len()).max();
        let time = || {
            let from = half(rest).unwrap_or(0);
            let ends = rest.char_indices().map(|(i, c)| i + c.len_utf8()).filter(|end| *end > from).take(9);
            let ends = ends.filter(|end| !w.particles.iter().any(|p| rest[..*end].ends_with(p)));
            ends.filter(|end| Time::read(&[w], &rest[..*end]).is_some_and(|t| t.sure && t.h < 24)).last()
        };
        let Some(end) = day.or_else(time) else { break };
        let goes_on = |t: &str| t.starts_with(|c: char| c.is_ascii_digit()) || half(t).is_some();
        let mut tail = &rest[end..];
        // `明日の15時` is one time, but `明日の会議の資料` is about the meeting.
        if let Some(t) = w.particles.iter().filter_map(|p| tail.strip_prefix(p).filter(|t| *p != "の" || goes_on(t))).min_by_key(|t| t.len()) {
            tail = t;
        }
        // Where there are such particles, a day without one is the beginning of something else: `今日中に`, or a name.
        if !w.particles.is_empty() && tail.len() + end == rest.len() && !tail.is_empty() && !goes_on(tail) {
            break;
        }
        out += &rest[..end];
        out.push(' ');
        rest = tail;
    }
    out + rest
}

/// `page` is the day that is meant when the text names none.
pub fn parse(text: &str, today: Date, page: Date) -> Option<Entry> {
    read(&words(), text, today, page)
}
fn read(say: Say, text: &str, today: Date, page: Date) -> Option<Entry> {
    let f = find(say, text, today);
    (!f.title.is_empty()).then_some(Entry { title: f.title, day: f.day.unwrap_or(page), minutes: f.minutes })
}

/// What a text says, and what it leaves open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// What is left without the day and the time. May be empty.
    pub title: String,
    pub day: Option<Date>,
    /// Minutes after midnight. More than a day has are in the night after it: "2h đêm".
    pub minutes: Option<i64>,
    /// Nobody said whether it is in the morning or in the evening.
    pub either: bool,
    /// So many minutes from now, in place of a day and a time.
    pub ahead: Option<i64>,
}

/// What stands around a word and is no part of it.
const AROUND: [char; 13] = [',', ';', ':', '!', '?', '(', ')', '[', ']', '"', '“', '”', '…'];

/// What makes the title: the places of its words.
#[derive(Default)]
struct Title {
    words: Vec<usize>,
    /// Those before here stay, also when they look like joiners.
    floor: usize,
}
impl Title {
    fn keep(&mut self, at: usize, n: usize) {
        self.words.extend(at..at + n);
        self.floor = self.words.len();
    }
    /// The joiners right before what was found at `at` go with it.
    fn drop_joiners(&mut self, t: &Text, at: usize) {
        let n = t.behind(|w| &w.joiners, at);
        let near = self.words.iter().rev().zip((0..at).rev()).take(n).filter(|(a, b)| **a == *b).count();
        self.words.truncate((self.words.len() - near).max(self.floor));
    }
}

/// The same for whoever wants to know whether a day was named at all, in the languages of `say` only.
pub fn find(say: &[&'static Words], text: &str, today: Date) -> Found {
    let mut text = composed(text);
    if let Some(w) = say.iter().find(|w| w.no_spaces) {
        text = narrow(&text).split_whitespace().map(|p| apart(w, p) + " ").collect();
    }
    let marked = has_marks(&text);
    // Typed without its marks, the words are looked for without them too.
    let say: Vec<&'static Words> = say.iter().map(|w| if w.unmarked && !marked { w.bare() } else { *w }).collect();
    let bare = !marked && say.iter().any(|w| w.unmarked);
    let low = |t: &str| {
        let t = t.trim_matches(AROUND).trim_end_matches('.').to_lowercase();
        let number = say.iter().flat_map(|w| &w.glued).find_map(|g| t.strip_prefix(g).filter(|r| r.starts_with(|c: char| c.is_ascii_digit())));
        let whole = || say.iter().filter(|w| w.unmarked && marked).find_map(|w| w.restored(&t));
        number.or_else(whole).map_or_else(|| t.clone(), String::from)
    };
    let typed: Vec<String> = text.split_whitespace().map(String::from).collect();
    let mut t = Text { say: &say, low: typed.iter().map(|w| low(w)).collect(), typed, today, bare };
    if marked {
        t.restore_days();
    }
    if let Some(n) = t.phrase(|w| &w.leads, 0).filter(|n| *n < t.len()) {
        t.cut(n);
        // "nhắc tôi là mai họp"
        if let Some(n) = t.phrase(|w| &w.heads, 0).filter(|n| *n < t.len() && t.is_when(*n)) {
            t.cut(n);
        }
    }
    scan(&t)
}

fn scan(t: &Text) -> Found {
    let mut title = Title::default();
    let (mut day, mut time, mut part, mut ahead) = (None::<Date>, None::<Time>, None::<PartHit>, None::<i64>);
    // A meal says which hour is meant.
    let mut meal: Option<(Part, i64)> = None;
    // "12.50" may be a price. It is a time next to a day or after "at", so until then it stays in the title: where, from which
    // word up to which, and the time.
    let mut maybe: Option<(usize, usize, usize, Time)> = None;
    // Whether a day, a time or a part of the day ended right before.
    let mut beside = false;
    let mut i = 0;
    while i < t.len() {
        let next_to = std::mem::take(&mut beside);
        let led = t.behind(|w| &w.at, i) > 0;
        // A film in "3 chiều" is no time, but "phòng 3 chiều mai" says one.
        let part_of_day = |last: usize| t.part(last).is_some_and(|p| p.n == 1 && t.day(last + 1, true).is_some());
        // Neither are the blossoms of "hoa mai", but "chị Hoa mai" is a name and a day.
        let name = |n: usize| n == 2 && i > 0 && [(i, true), (i + 1, false)].iter().all(|(at, big)| t.typed[*at].starts_with(char::is_uppercase) == *big);
        if let Some(n) = t.phrase(|w| &w.never, i).filter(|n| !led && !name(*n) && (*n < 2 || !part_of_day(i + n - 1))) {
            title.keep(i, n);
            i += n;
            continue;
        }
        let eats = |s: &Stretch| s.words.iter().filter_map(|p| fits(t.say, &t.low, i, p)).max().map(|n| (s.part, s.alone, n));
        if let Some((p, alone, n)) = t.say.iter().flat_map(|w| &w.meals).filter_map(eats).max_by_key(|m| m.2) {
            title.keep(i, n);
            meal = meal.or(Some((p, alone)));
            i += n;
            beside = true;
            continue;
        }
        // Nothing repeats here: "mỗi thứ hai" is the next one, and the title goes on saying it.
        let (at, every) = (i, t.behind(|w| &w.every, i) > 0);
        let mut take = |title: &mut Title, n: usize| {
            let each = t.phrase(|w| &w.each, at + n).unwrap_or(0);
            if every || each > 0 {
                title.keep(at, n + each);
            } else {
                title.drop_joiners(t, at);
            }
            beside = true;
            n + each
        };
        if ahead.is_none() && (day.is_none() || time.is_none()) {
            match t.ahead(i) {
                Some((Ahead::Minutes(m), n)) if day.is_none() && time.is_none() => {
                    ahead = Some(m);
                    i += take(&mut title, n);
                    continue;
                }
                Some((Ahead::Days(d), n)) if day.is_none() => {
                    day = Some(t.today.add(d));
                    i += take(&mut title, n);
                    continue;
                }
                _ => {}
            }
        }
        let dated = day.is_none() && t.date(i).is_some_and(|d| d.1 > 1 || t.typed[i].ends_with('.') || t.typed[i].matches('.').count() > 1);
        if time.is_none() && ahead.is_none() && !dated {
            if let Some((found, n)) = t.time(i) {
                if found.maybe && !(next_to && day.is_some()) && !led {
                    maybe = Some((title.words.len(), i, i + n, found));
                    title.words.extend(i..i + n);
                    i += n;
                    continue;
                }
                if found.today && day.is_none() {
                    day = Some(t.today);
                }
                time = Some(found);
                i += take(&mut title, n);
                continue;
            }
        }
        if part.is_none() && ahead.is_none() {
            if let Some(p) = t.part(i).filter(|p| p.alone.is_some()) {
                // "chiều mai", "утром в понедельник"
                let next = i + p.n;
                let behind = || {
                    let skip = t.phrase(|w| &w.joiners, next).filter(|n| t.day(next + n, true).is_some());
                    t.day(next, true).or_else(|| t.day(next + skip?, true).map(|(d, n)| (d, n + skip.unwrap_or(0))))
                };
                if let Some((d, n)) = behind().filter(|_| day.is_none()) {
                    let n = p.n + n;
                    (day, part) = (Some(d), Some(p));
                    i += take(&mut title, n);
                    continue;
                }
                // By itself only where nothing else can be meant: "sáng" is bright too, "tối" is dark.
                let first = i == 0 && !t.bare && t.len() > p.n;
                let open = time.is_none_or(|x| x.part.is_none());
                if open && (p.whole || every || first || next_to && (day.is_some() || time.is_some())) {
                    if p.today && day.is_none() {
                        day = Some(t.today);
                    }
                    let n = p.n;
                    part = Some(p);
                    i += take(&mut title, n);
                    continue;
                }
            }
        }
        if day.is_none() && ahead.is_none() {
            if let Some((d, n)) = t.day(i, next_to && (time.is_some() || part.is_some() || meal.is_some())) {
                day = Some(d);
                if let Some((at, from, _, x)) = maybe.filter(|m| time.is_none() && m.2 == i) {
                    time = Some(x);
                    title.words.truncate(at);
                    title.drop_joiners(t, from);
                }
                i += take(&mut title, n);
                continue;
            }
        }
        title.words.push(i);
        i += 1;
    }
    let found = day.is_some() || time.is_some() || part.is_some() || ahead.is_some();
    let said = part.as_ref().map(|p| p.part);
    let (minutes, either) = match time {
        Some(x) => {
            // "ăn tối 7h" is in the evening.
            let half = x.part.or(said).or(meal.map(|m| m.0));
            (x.minutes(half).or_else(|| x.minutes(None)), half.is_none() && x.face && (1..=11).contains(&x.h))
        }
        None => (part.as_ref().and_then(|p| p.alone).or(meal.map(|m| m.1).filter(|_| day.is_some())), false),
    };
    Found { title: t.title(title.words, found), day, minutes, either, ahead }
}

impl Text<'_> {
    /// "họp thu 6": only the number behind it says that "thứ" was meant.
    fn restore_days(&mut self) {
        let days = self.say.iter().filter(|w| w.unmarked).flat_map(|w| w.days.iter().flatten()).filter_map(|d| d.split_once(' '));
        for (word, number) in days.filter(|d| d.1.bytes().all(|b| b.is_ascii_digit())) {
            let bare = without_marks(word);
            for i in 1..self.low.len() {
                if self.low[i] == number && self.low[i - 1] == bare {
                    self.low[i - 1] = word.into();
                }
            }
        }
    }
    /// Without its first words.
    fn cut(&mut self, n: usize) {
        self.low.drain(..n);
        self.typed.drain(..n);
    }
    /// Whether a day or a time begins at this word.
    fn is_when(&self, at: usize) -> bool {
        self.day(at, false).is_some() || self.time(at).is_some() || self.ahead(at).is_some() || self.part(at).is_some_and(|p| p.today || p.whole)
    }
    /// The words of the title, without what only led to it or away from it.
    fn title(&self, mut words: Vec<usize>, found: bool) -> String {
        if found {
            // "3h chiều mai thì họp nhé", "10 phút nữa nhắc tôi tắt bếp"
            let leading: [(Of, usize); 2] = [(|w| &w.heads, 1), (|w| &w.leads, 0)];
            for (of, left) in leading {
                let first = words.first().copied().filter(|i| *i > 0 && self.phrase(|w| &w.never, *i).is_none());
                let n = first.and_then(|i| self.phrase(of, i).filter(|n| words.get(n - 1) == Some(&(i + n - 1))));
                if let Some(n) = n.filter(|n| n + left <= words.len()) {
                    words.drain(..n);
                }
            }
            if words.len() > 1 && words.last().is_some_and(|i| self.is(|w| &w.tails, *i)) {
                words.pop();
            }
        }
        let all = words.iter().map(|i| self.typed[*i].as_str()).collect::<Vec<_>>().join(" ");
        let ends = [',', ' '];
        let all = all.trim_matches(ends);
        // What stood between it and the time: "Họp nhóm - 3h", "15:00: họp".
        if found { all.trim_end_matches(['-', '–', '|', ':', ';', ',', ' ']).trim_start_matches(['-', '–', '|', ':', ';', ',', ' ']).to_string() } else { all.to_string() }
    }
}

/// The wide letters and signs of a Chinese or Japanese keyboard as ordinary ones.
fn narrow(text: &str) -> String {
    let one = |c: char| match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        '\u{3000}' => ' ',
        c => c,
    };
    text.chars().map(one).collect()
}

// ----------------------------------------------------------------- lengths

/// The words of every language, with and without their marks: what is typed as a length of time is nothing else in any of them.
fn every() -> Vec<&'static Words> {
    let all = locales().iter().map(Locale::words);
    all.clone().chain(all.filter(|w| w.unmarked).map(Words::bare)).collect()
}
/// `timer 25`, `minutnik 1h 30m`, `10分タイマー` → seconds. The word may be of any language, nothing else is written like this.
pub fn timer(text: &str) -> Option<i64> {
    let text = narrow(composed(text).trim()).to_lowercase();
    let all = every();
    all.iter().find_map(|w| {
        let long = w.timer.iter().find_map(|t| {
            let behind = text.strip_prefix(t).filter(|r| w.no_spaces || r.starts_with(char::is_whitespace));
            behind.or_else(|| text.strip_suffix(t).filter(|_| w.no_spaces))
        })?;
        length(&all, long)
    })
}
/// `25`, `10m`, `1h30`, `20 phút`, `1 tiếng rưỡi`, `90s`, `1:30` → seconds, in any language.
pub fn duration(text: &str) -> Option<i64> {
    length(&every(), &narrow(&composed(text)))
}
fn length(say: Say, text: &str) -> Option<i64> {
    measure(say, text).map(|m| m.0)
}

enum Piece {
    Number(f64),
    Word(String),
}
/// The numbers and words of a length of time, or `None` where something else is between them.
fn pieces(text: &str) -> Option<Vec<Piece>> {
    let c: Vec<char> = text.chars().collect();
    let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        let from = i;
        if digit(i) {
            // "1.5h", or "2,5 min" the way it is written in Polish.
            while digit(i) || matches!(c.get(i), Some('.' | ',')) && digit(i + 1) {
                i += 1;
            }
            out.push(Piece::Number(c[from..i].iter().collect::<String>().replace(',', ".").parse().ok()?));
        } else if c[i].is_alphabetic() || matches!(c[i], '\'' | '’') {
            // Marks behind a letter belong to it, as in Hindi.
            let goes_on = |x: &char| x.is_alphabetic() || matches!(x, '\'' | '’' | '-' | '\u{300}'..='\u{36f}' | '\u{900}'..='\u{97f}');
            while c.get(i).is_some_and(goes_on) {
                i += 1;
            }
            out.push(Piece::Word(c[from..i].iter().collect::<String>().replace('’', "'")));
        } else {
            // "5-10 min" is not 510 of them.
            if !c[i].is_whitespace() && matches!(out.last(), Some(Piece::Number(_))) {
                return None;
            }
            i += 1;
        }
    }
    Some(out)
}

/// Between the hours and the minutes.
const AND: [&str; 8] = ["and", "und", "et", "y", "e", "и", "và", "va"];

/// How long that is in seconds, and whether a unit was said.
fn measure(say: Say, text: &str) -> Option<(i64, bool)> {
    let t = text.trim().to_lowercase();
    if let Ok(m) = t.parse::<i64>() {
        return (1..=1440).contains(&m).then(|| (m * 60, false));
    }
    if let Some((m, s)) = t.split_once(':') {
        let v = m.trim().parse::<i64>().ok()?.checked_mul(60)?.checked_add(s.trim().parse().ok()?)?;
        return (v > 0 && v <= DAY_MAX).then_some((v, false));
    }
    if let Some(m) = say.iter().flat_map(|w| &w.lengths).find(|l| l.0.contains(&t.as_str())).map(|l| l.1) {
        return (m <= DAY_MAX / 60).then_some((m * 60, true));
    }
    let pieces = pieces(&t)?;
    let word = |i: usize| match pieces.get(i) {
        Some(Piece::Word(w)) => Some(w.as_str()),
        _ => None,
    };
    // One of these phrases from there on.
    let phrase = |of: Of, at: usize| {
        let fits = |p: &str| {
            let mut n = 0;
            for p in p.split(' ') {
                if word(at + n) != Some(p) {
                    return None;
                }
                n += 1;
            }
            Some(n)
        };
        say.iter().flat_map(|w| of(w)).filter_map(|p| fits(p)).max()
    };
    let units: [(Of, f64); 3] = [(|w| &w.hours, 3600.0), (|w| &w.minutes, 60.0), (|w| &w.seconds, 1.0)];
    let (mut total, mut last, mut i) = (0.0, 0.0, 0);
    while i < pieces.len() {
        let x = match &pieces[i] {
            Piece::Number(x) => {
                i += 1;
                *x
            }
            Piece::Word(w) if last > 0.0 && AND.contains(&w.as_str()) => {
                i += 1;
                continue;
            }
            Piece::Word(w) if has(say, |w| &w.halves, w) => {
                i += 1;
                0.5
            }
            Piece::Word(_) => {
                let words: Vec<&str> = (i..i + 3).map_while(word).collect();
                let (x, n) = in_words(say, &words)?;
                i += n;
                x as f64
            }
        };
        let unit = units.into_iter().filter_map(|(of, k)| Some((k, phrase(of, i)?))).max_by_key(|u| u.1);
        if let Some((k, n)) = unit {
            total += x * k;
            i += n;
            // "1 tiếng rưỡi"
            if let Some(n) = phrase(|w| &w.half, i) {
                total += k / 2.0;
                i += n;
            }
            last = k;
        } else if i == pieces.len() && last > 1.0 && x < 60.0 {
            // "1h30"
            total += x * last / 60.0;
        } else {
            return None;
        }
    }
    let total = total.round();
    (total > 0.0 && total <= DAY_MAX as f64).then_some((total as i64, true))
}
const DAY_MAX: i64 = 86_400;

#[cfg(test)]
mod tests {
    use super::*;
    fn say(codes: &[&str]) -> Vec<&'static Words> {
        codes.iter().map(|c| crate::words::find(c).unwrap().words()).collect()
    }
    fn some() -> Vec<&'static Words> {
        say(&["en", "pl", "ru"])
    }
    #[test]
    fn understands() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t, t).map(|e| (e.title, e.day, e.minutes));
        assert_eq!(p("Dentist 3pm"), Some(("Dentist".into(), t, Some(900))));
        assert_eq!(p("Dentist at 3 pm tomorrow"), Some(("Dentist".into(), t.add(1), Some(900))));
        assert_eq!(p("Dentist at 3 pm, room 5"), Some(("Dentist room 5".into(), t, Some(900))), "as with \"3pm,\"");
        assert_eq!(p("Dentysta jutro o 15:30"), Some(("Dentysta".into(), t.add(1), Some(930))));
        assert_eq!(p("Call Sam on Friday"), Some(("Call Sam".into(), t.add(1), None)));
        assert_eq!(p("Obiad w czwartek 12.00"), Some(("Obiad".into(), t.add(7), Some(720))));
        assert_eq!(p("Стоматолог завтра в 15:30"), Some(("Стоматолог".into(), t.add(1), Some(930))));
        assert_eq!(p("Обед сегодня в 13:00"), Some(("Обед".into(), t, Some(780))));
        assert_eq!(p("Звонок послезавтра"), Some(("Звонок".into(), t.add(2), None)));
        assert_eq!(p("Обед в четверг 12:00"), Some(("Обед".into(), t.add(7), Some(720))));
        for (name, ahead) in [("понедельник", 4), ("вторник", 5), ("среду", 6), ("пятницу", 1), ("субботу", 2), ("воскресенье", 3)] {
            assert_eq!(p(&format!("Звонок в {name}")), Some(("Звонок".into(), t.add(ahead), None)));
        }
        assert_eq!(p("Buy 2 tickets"), Some(("Buy 2 tickets".into(), t, None)));
        assert_eq!(p("15:00"), None);
        assert_eq!(p("  "), None);
    }
    #[test]
    fn a_price_is_not_a_time() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t, t).map(|e| (e.title, e.day, e.minutes)).unwrap();
        assert_eq!(p("Pay 12.50"), ("Pay 12.50".into(), t, None));
        assert_eq!(p("Pay 12.50 on Friday"), ("Pay 12.50".into(), t.add(1), None));
        assert_eq!(p("Pay 12.50 at 15:00"), ("Pay 12.50".into(), t, Some(900)));
        assert_eq!(p("Spend it on 12.50"), ("Spend it on 12.50".into(), t, None));
        assert_eq!(p("Obiad o 12.30"), ("Obiad".into(), t, Some(750)));
        assert_eq!(p("Lunch at 12.30"), ("Lunch".into(), t, Some(750)));
        assert_eq!(p("Lunch tomorrow at 12.30"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch tomorrow 12.30"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch 12.30 tomorrow"), ("Lunch".into(), t.add(1), Some(750)));
        assert_eq!(p("Lunch 3.30pm"), ("Lunch".into(), t, Some(930)));
        assert_eq!(p("Lunch 3.30 pm"), ("Lunch".into(), t, Some(930)));
    }
    #[test]
    fn short_day_names_only_where_a_day_is_meant() {
        let t = Date::new(2026, 12, 24); // Thursday
        let p = |s: &str| read(&some(), s, t, t).map(|e| (e.title, e.day, e.minutes));
        // After a joiner.
        assert_eq!(p("Call Sam on fri"), Some(("Call Sam".into(), t.add(1), None)));
        assert_eq!(p("Kino w pt"), Some(("Kino".into(), t.add(1), None)));
        // Not the first word, and nothing but a time after it.
        assert_eq!(p("Dentist sat 3pm"), Some(("Dentist".into(), t.add(2), Some(900))));
        assert_eq!(p("Dentist sat 3 pm"), Some(("Dentist".into(), t.add(2), Some(900))));
        assert_eq!(p("Dentysta sob 15:30"), Some(("Dentysta".into(), t.add(2), Some(930))));
        assert_eq!(p("Dentist sat"), Some(("Dentist".into(), t.add(2), None)));
        // Ordinary words.
        assert_eq!(p("Watch the sun rise"), Some(("Watch the sun rise".into(), t, None)));
        assert_eq!(p("Watch the sun"), Some(("Watch the sun".into(), t, None)));
        assert_eq!(p("Get wed in Vegas"), Some(("Get wed in Vegas".into(), t, None)));
        assert_eq!(p("Sat exam"), Some(("Sat exam".into(), t, None)));
        // Full names keep working anywhere.
        assert_eq!(p("Saturday brunch"), Some(("brunch".into(), t.add(2), None)));
        assert_eq!(p("Brunch the saturday"), Some(("Brunch the".into(), t.add(2), None)));
    }
    #[test]
    fn other_languages() {
        let t = Date::new(2026, 12, 24); // Thursday
        let all = [
            ("de", "Zahnarzt morgen um 15 Uhr", "Zahnarzt", 1, Some(900)),
            ("de", "Zahnarzt übermorgen 15 Uhr 30", "Zahnarzt", 2, Some(930)),
            ("de", "Essen am Samstag 12.30 Uhr", "Essen", 2, Some(750)),
            ("de", "Kino Sa 20 Uhr", "Kino", 2, Some(1200)),
            ("de", "Was tun", "Was tun", 0, None),
            ("fr", "Dentiste demain à 15h30", "Dentiste", 1, Some(930)),
            ("fr", "déjeuner 13h", "déjeuner", 0, Some(780)),
            ("fr", "Appeler Luc après-demain", "Appeler Luc", 2, None),
            ("fr", "Dîner samedi 20 h", "Dîner", 2, Some(1200)),
            ("es", "Dentista mañana a las 15:30", "Dentista", 1, Some(930)),
            ("es", "Dentista pasado mañana a las 9", "Dentista", 2, Some(540)),
            ("es", "Comer el sábado 14:00", "Comer", 2, Some(840)),
            ("es", "Cena a las 9 de la noche", "Cena", 0, Some(1260)),
            ("it", "Dentista domani alle ore 15:30", "Dentista", 1, Some(930)),
            ("it", "Cena sabato alle 20:00", "Cena", 2, Some(1200)),
            ("pt", "Dentista amanhã às 15h30", "Dentista", 1, Some(930)),
            ("pt", "Ligar depois de amanhã às 9h", "Ligar", 2, Some(540)),
            ("pt", "Jantar no sábado 20:00", "Jantar", 2, Some(1200)),
            ("pt", "A segunda parte", "A segunda parte", 0, None),
            ("pt", "Depois de amanhã, 9h dentista", "dentista", 2, Some(540)),
            ("pt", "Ligar depois de comer", "Ligar depois de comer", 0, None),
            ("pt", "Dentista 9h amanhã", "Dentista", 1, Some(540)),
            ("cs", "Zubař zítra v 15:30", "Zubař", 1, Some(930)),
            ("cs", "Oběd v sobotu 12:00", "Oběd", 2, Some(720)),
            ("hu", "Fogorvos holnap 15 óra", "Fogorvos", 1, Some(900)),
            ("hu", "Ebéd szombaton 12:30", "Ebéd", 2, Some(750)),
            ("hu", "Holnapután hívd Annát", "hívd Annát", 2, None),
            ("tr", "Dişçi yarın 15:30'da", "Dişçi", 1, Some(930)),
            ("tr", "Yemek cumartesi saat 13:00", "Yemek", 2, Some(780)),
            ("tr", "Yemek akşam 8", "Yemek", 0, Some(1200)),
            ("tr", "Annemi ara öbür gün", "Annemi ara", 2, None),
            ("vi", "Nha sĩ ngày mai lúc 15h30", "Nha sĩ", 1, Some(930)),
            ("vi", "Ăn trưa thứ bảy 12 giờ", "Ăn trưa", 2, Some(720)),
            ("vi", "Họp 3 giờ chiều", "Họp", 0, Some(900)),
            ("ko", "내일 오후 3시 치과", "치과", 1, Some(900)),
            ("ko", "토요일 12시 30분 점심", "점심", 2, Some(750)),
            ("ko", "내일 15:30에 치과", "치과", 1, Some(930)),
            ("zh-cn", "明天下午3点看牙医", "看牙医", 1, Some(900)),
            ("zh-cn", "周六12点半午餐", "午餐", 2, Some(750)),
            ("zh-cn", "后天 15：30 开会", "开会", 2, Some(930)),
            ("zh-cn", "买2张票", "买2张票", 0, None),
            ("zh-tw", "明天下午3點30分看牙醫", "看牙醫", 1, Some(930)),
            ("zh-tw", "看牙醫 星期六 15:30", "看牙醫", 2, Some(930)),
            ("ja", "明日の15時に歯医者", "歯医者", 1, Some(900)),
            ("ja", "明後日 15時30分 会議", "会議", 2, Some(930)),
            ("ja", "土曜日に買い物", "買い物", 2, None),
            ("ja", "午後３時に電話", "電話", 0, Some(900)),
            ("ja", "明日の会議の資料", "明日の会議の資料", 0, None),
            ("ja", "今日中に返事", "今日中に返事", 0, None),
        ];
        let wrong = all.iter().filter_map(|(code, text, title, ahead, time)| {
            let e = read(&say(&["en", code]), text, t, t)?;
            let got = (e.title.as_str(), e.day.days() - t.days(), e.minutes);
            (got != (*title, *ahead, *time)).then(|| format!("{code}: {text} -> {got:?}"))
        });
        assert_eq!(wrong.collect::<Vec<_>>(), Vec::<String>::new());
    }
    #[test]
    fn a_day_nobody_named_stays_open() {
        let t = Date::new(2026, 12, 24);
        let f = |s: &str| find(&say(&["vi"]), s, t);
        assert_eq!(f("Họp 3 giờ chiều"), Found { title: "Họp".into(), minutes: Some(900), ..Found::default() });
        assert_eq!(f("Họp hôm nay"), Found { title: "Họp".into(), day: Some(t), ..Found::default() });
        assert_eq!(f("Dentist tomorrow"), Found { title: "Dentist tomorrow".into(), ..Found::default() }, "only the languages asked for");
        assert_eq!(f("Họp 3h"), Found { title: "Họp".into(), minutes: Some(180), either: true, ..Found::default() });
        assert_eq!(f("Uống thuốc sau 20 phút"), Found { title: "Uống thuốc".into(), ahead: Some(20), ..Found::default() });
    }
    /// Days from today (a Thursday), hours and minutes. "-" for nothing said, "?" behind an hour that could be in either half.
    fn vietnamese(text: &str) -> String {
        let t = Date::new(2026, 12, 24);
        let f = find(&say(&["en", "vi"]), text, t);
        let day = f.day.map_or("-".into(), |d| (d.days() - t.days()).to_string());
        let time = f.minutes.map_or("-".into(), |m| format!("{}:{:02}{}", m / 60, m % 60, if f.either { "?" } else { "" }));
        let when = f.ahead.map_or(format!("{day} {time}"), |m| format!("+{m}"));
        format!("{} | {when}", f.title)
    }
    fn all_right(all: &[(&str, &str)]) {
        let wrong = all.iter().filter_map(|(text, want)| Some(vietnamese(text)).filter(|got| got != want).map(|got| format!("{text}\n   got {got}\n  want {want}")));
        let wrong: Vec<String> = wrong.collect();
        assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), all.len(), wrong.join("\n"));
    }
    #[test]
    fn vietnamese_as_it_is_spoken() {
        all_right(&[
            ("Họp nhóm 3 giờ chiều mai", "Họp nhóm | 1 15:00"),
            ("Nộp báo cáo thứ sáu 17h", "Nộp báo cáo | 1 17:00"),
            ("thi cuối kỳ 15/1 lúc 7h30", "thi cuối kỳ | 22 7:30?"),
            ("uống thuốc sau 20 phút", "uống thuốc | +20"),
            ("nhắc tôi uống thuốc sau 20 phút nhé", "uống thuốc | +20"),
            // The part of the day before, behind and beside.
            ("chiều mai 3h họp", "họp | 1 15:00"),
            ("3h chiều mai họp", "họp | 1 15:00"),
            ("họp chiều mai lúc 3h", "họp | 1 15:00"),
            ("họp lúc 3h30 chiều mai", "họp | 1 15:30"),
            ("mai họp lúc 3h chiều", "họp | 1 15:00"),
            ("tối nay 8h ăn tối", "ăn tối | 0 20:00"),
            ("tối nay ăn tối với mẹ", "ăn tối với mẹ | 0 20:00"),
            ("sáng thứ hai 9h đi khám", "đi khám | 4 9:00"),
            ("đi khám sáng thứ hai", "đi khám | 4 9:00"),
            ("trưa mai ăn cơm với sếp", "ăn cơm với sếp | 1 12:00"),
            ("sáng sớm mai ra sân bay", "ra sân bay | 1 6:00"),
            ("họp buổi chiều", "họp | - 15:00"),
            ("chiều đón con", "đón con | - 15:00"),
            ("thứ sáu buổi sáng họp lớp", "họp lớp | 1 9:00"),
            ("mai chiều 3h đi bơi", "đi bơi | 1 15:00"),
            ("3h mai họp", "họp | 1 3:00?"),
            ("tối thứ bảy xem phim", "xem phim | 2 20:00"),
            ("tối chủ nhật 7h30 đi nhà thờ", "đi nhà thờ | 3 19:30"),
            ("chiều ngày 15/1 bảo vệ đồ án", "bảo vệ đồ án | 22 15:00"),
            ("8h tối thứ 7 này sinh nhật Lan", "sinh nhật Lan | 2 20:00"),
            // Noon, night and midnight.
            ("ăn với Nam 12h trưa", "ăn với Nam | - 12:00"),
            ("gặp khách 1h trưa mai", "gặp khách | 1 13:00"),
            ("xem bóng đá 11h đêm nay", "xem bóng đá | 0 23:00"),
            ("săn vé 12h đêm nay", "săn vé | 0 24:00"),
            ("dậy xem bóng đá 2h đêm nay", "dậy xem bóng đá | 0 26:00"),
            ("nửa đêm mai đặt vé", "đặt vé | 1 24:00"),
            ("uống sữa 10 giờ đêm", "uống sữa | - 22:00"),
            ("5h sáng mai chạy bộ", "chạy bộ | 1 5:00"),
            // Halves, quarters and numbers in words.
            ("họp 3 giờ rưỡi chiều nay", "họp | 0 15:30"),
            ("họp 3 rưỡi chiều nay", "họp | 0 15:30"),
            ("đón con 4h kém 15 chiều nay", "đón con | 0 15:45"),
            ("đón con 4 giờ kém 15 phút chiều", "đón con | - 15:45"),
            ("họp ba giờ chiều mai", "họp | 1 15:00"),
            ("họp mười giờ rưỡi sáng mai", "họp | 1 10:30"),
            ("gọi mẹ lúc bảy giờ mười lăm tối nay", "gọi mẹ | 0 19:15"),
            ("học 7 giờ 15 phút tối nay", "học | 0 19:15"),
            ("học 19h15p", "học | - 19:15"),
            ("học 8 giờ 5 phút tối", "học | - 20:05"),
            ("lúc 9 giờ sáng ngày kia gửi mail", "gửi mail | 2 9:00"),
            ("họp 3g chiều mai", "họp | 1 15:00"),
            ("họp lúc 15:30 ngày mai", "họp | 1 15:30"),
            ("họp khoảng 3h chiều mai", "họp | 1 15:00"),
            ("họp vào khoảng 3h chiều mai", "họp | 1 15:00"),
            ("họp tầm 9h sáng mai", "họp | 1 9:00"),
            ("họp lúc 3 chiều mai", "họp | 1 15:00"),
            ("họp lúc 3", "họp | - 3:00?"),
            // From and to: the beginning counts.
            ("họp từ 3h đến 5h chiều mai", "họp | 1 15:00"),
            ("học 7h-9h tối nay", "học | 0 19:00"),
            ("học 19h - 21h thứ hai", "học | 4 19:00"),
            ("học 3-5h chiều mai", "học | 1 15:00"),
            // An hour that says nothing about the half.
            ("họp 3h", "họp | - 3:00?"),
            ("họp 15h", "họp | - 15:00"),
            ("họp 07:30 mai", "họp | 1 7:30"),
            ("ăn tối với mẹ 7h", "ăn tối với mẹ | - 19:00"),
            ("ăn tối mai với Lan", "ăn tối với Lan | 1 19:00"),
            ("ăn trưa mai 12h", "ăn trưa | 1 12:00"),
        ]);
    }
    #[test]
    fn vietnamese_days_and_dates() {
        all_right(&[
            ("nộp bài hôm nay", "nộp bài | 0 -"),
            ("nay đi khám", "đi khám | 0 -"),
            ("mai nộp bài", "nộp bài | 1 -"),
            ("Mai nộp bài", "nộp bài | 1 -"),
            ("nộp bài mai", "nộp bài | 1 -"),
            ("nhớ mai nộp bài", "nhớ nộp bài | 1 -"),
            ("ngày mốt đi Đà Lạt", "đi Đà Lạt | 2 -"),
            ("mốt đi Đà Lạt", "đi Đà Lạt | 2 -"),
            ("họp thứ 2", "họp | 4 -"),
            ("họp T2", "họp | 4 -"),
            ("T6 nộp bài", "nộp bài | 1 -"),
            ("họp T6 với khách", "họp với khách | 1 -"),
            ("CN họp lớp", "họp lớp | 3 -"),
            ("họp lớp cn 9h", "họp lớp | 3 9:00?"),
            ("Chủ nhật tổng vệ sinh", "tổng vệ sinh | 3 -"),
            ("nộp bài thứ sáu", "nộp bài | 1 -"),
            ("ngày 15 ký hợp đồng", "ký hợp đồng | 22 -"),
            ("ngày 15 người nhà lên chơi", "người nhà lên chơi | 22 -"),
            ("thứ 2 em đi khám", "em đi khám | 4 -"),
            ("thu 2 triệu của Nam", "thu 2 triệu của Nam | - -"),
            ("trả tiền nhà thứ năm", "trả tiền nhà | 7 -"),
            ("trả tiền nhà thứ năm này", "trả tiền nhà | 0 -"),
            ("họp thứ hai tuần sau", "họp | 4 -"),
            ("họp thứ sáu tuần sau", "họp | 8 -"),
            ("họp thứ sáu tuần sau lúc 9h sáng", "họp | 8 9:00"),
            ("tuần sau thứ sáu họp", "họp | 8 -"),
            ("họp thứ bảy tuần này", "họp | 2 -"),
            ("họp thứ hai tới", "họp | 4 -"),
            ("thứ hai tới nộp học phí", "nộp học phí | 4 -"),
            ("thứ hai tới nhà Nam", "tới nhà Nam | 4 -"),
            ("thứ hai sau giờ làm đi gym", "sau giờ làm đi gym | 4 -"),
            ("tuần sau khám răng", "khám răng | 7 -"),
            ("đầu tuần sau gửi hợp đồng", "gửi hợp đồng | 4 -"),
            ("cuối tuần về quê", "về quê | 2 -"),
            ("cuối tuần sau về quê", "về quê | 9 -"),
            ("cuối tháng đóng tiền điện", "đóng tiền điện | 7 -"),
            ("đầu tháng sau đổi mật khẩu", "đổi mật khẩu | 8 -"),
            ("cuối tháng 2 nộp luận văn", "nộp luận văn | 66 -"),
            ("tháng sau thay dầu xe", "thay dầu xe | 31 -"),
            // By their numbers.
            ("sinh nhật mẹ 15/1", "sinh nhật mẹ | 22 -"),
            ("15/1 sinh nhật mẹ", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ ngày 15/1/2027", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ 15-01-2027", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ ngày 15-1", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ ngày 15 tháng 1", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ 15 tháng 1 năm 2027", "sinh nhật mẹ | 22 -"),
            ("sinh nhật mẹ ngày mười lăm tháng một", "sinh nhật mẹ | 22 -"),
            ("họp 7h30 ngày 15 tháng 1", "họp | 22 7:30?"),
            ("nộp học phí ngày 5", "nộp học phí | 12 -"),
            ("ngày 5 nộp học phí", "nộp học phí | 12 -"),
            ("nộp học phí ngày 5 tháng sau", "nộp học phí | 12 -"),
            ("mùng 5 đi chùa", "đi chùa | 12 -"),
            ("mùng 3 tháng 2 về quê", "về quê | 41 -"),
            ("ngày 24 nộp bài", "nộp bài | 0 -"),
            ("họp thứ sáu ngày 15/1 lúc 9h sáng", "họp | 22 9:00"),
            ("thứ sáu, 15/1, họp", "họp | 22 -"),
            ("nộp báo cáo trước thứ sáu", "nộp báo cáo | 1 -"),
            ("nộp báo cáo trước 17h thứ sáu", "nộp báo cáo | 1 17:00"),
            ("đặt bàn cho tối thứ bảy", "đặt bàn | 2 20:00"),
        ]);
    }
    #[test]
    fn vietnamese_lengths_from_now() {
        all_right(&[
            ("gọi lại sau 10 phút", "gọi lại | +10"),
            ("gọi lại sau 10p", "gọi lại | +10"),
            ("gọi lại sau 10'", "gọi lại | +10"),
            ("10 phút nữa gọi lại", "gọi lại | +10"),
            ("gọi lại 10p nữa", "gọi lại | +10"),
            ("gọi lại trong 10 phút nữa", "gọi lại | +10"),
            ("mười lăm phút nữa tắt bếp", "tắt bếp | +15"),
            ("nửa tiếng nữa tắt bếp", "tắt bếp | +30"),
            ("sau nửa tiếng tắt bếp", "tắt bếp | +30"),
            ("1 tiếng nữa gọi mẹ", "gọi mẹ | +60"),
            ("một tiếng rưỡi nữa gọi mẹ", "gọi mẹ | +90"),
            ("sau 1h30 gọi mẹ", "gọi mẹ | +90"),
            ("2 tiếng 15 phút nữa đi", "đi | +135"),
            ("sau 2 giờ nữa đi", "đi | +120"),
            ("3 giờ nữa đi", "đi | +180"),
            ("gọi lại sau 5h chiều", "gọi lại | - 17:00"),
            ("gọi lại sau 17h", "gọi lại | - 17:00"),
            ("3 ngày nữa nộp bài", "nộp bài | 3 -"),
            ("nộp bài sau 3 ngày", "nộp bài | 3 -"),
            ("3 ngày nữa lúc 17h nộp bài", "nộp bài | 3 17:00"),
            ("2 tuần nữa tái khám", "tái khám | 14 -"),
            ("tái khám sau 1 tháng", "tái khám | 30 -"),
            ("còn 2 ngày nữa là thi", "thi | 2 -"),
            ("gọi lại 30 phút sau", "gọi lại | +30"),
        ]);
    }
    #[test]
    fn vietnamese_without_its_marks() {
        all_right(&[
            ("hop nhom 3h chieu mai", "hop nhom | 1 15:00"),
            ("hop nhom 3 gio chieu mai", "hop nhom | 1 15:00"),
            ("nop bao cao thu sau 17h", "nop bao cao | 1 17:00"),
            ("thi cuoi ky 15/1 luc 7h30", "thi cuoi ky | 22 7:30?"),
            ("uong thuoc sau 20 phut", "uong thuoc | +20"),
            ("10 phut nua goi me", "goi me | +10"),
            ("nua tieng nua tat bep", "tat bep | +30"),
            ("sang mai 8h di kham", "di kham | 1 8:00"),
            ("toi nay an com voi me", "an com voi me | 0 20:00"),
            ("toi thu bay xem phim", "xem phim | 2 20:00"),
            ("hop thu hai tuan sau", "hop | 4 -"),
            ("ngay mai nop bai", "nop bai | 1 -"),
            ("ngay mot di Da Lat", "di Da Lat | 2 -"),
            ("ngay 15 thang 1 sinh nhat me", "sinh nhat me | 22 -"),
            ("mung 5 di chua", "di chua | 12 -"),
            ("chu nhat hop lop", "hop lop | 3 -"),
            ("cuoi tuan ve que", "ve que | 2 -"),
            ("hop ba gio ruoi chieu nay", "hop | 0 15:30"),
            ("HOP NHOM 3H CHIEU MAI", "HOP NHOM | 1 15:00"),
            // Without them these are other words.
            ("toi di sieu thi", "toi di sieu thi | - -"),
            ("sang nha ba ngoai", "sang nha ba ngoai | - -"),
            ("goi me bay gio", "goi me bay gio | - -"),
            ("mot so viec", "mot so viec | - -"),
            ("thu 2 trieu cua Nam", "thu 2 trieu cua Nam | - -"),
            // Some with, some without.
            ("họp nhóm 3h chieu mai", "họp nhóm | 1 15:00"),
            ("gọi lại sau 10 phut", "gọi lại | +10"),
            ("họp thứ 6 tuan sau", "họp | 8 -"),
            ("họp nhóm chu nhat 8h", "họp nhóm | 3 8:00?"),
            ("đi ngủ 11h dem", "đi ngủ | - 23:00"),
            ("họp với khách thu 6 9h", "họp với khách | 1 9:00?"),
            ("đi thu 2 triệu của Nam", "đi thu 2 triệu của Nam | - -"),
            ("sang nhà bà 3h", "sang nhà bà | - 3:00?"),
            ("gọi ngay cho sếp", "gọi ngay cho sếp | - -"),
        ]);
        // Letters and marks typed one after another.
        assert_eq!(vietnamese("ho\u{323}p 3h chie\u{302}\u{300}u mai"), "họp | 1 15:00");
    }
    #[test]
    fn vietnamese_words_that_are_no_time_stay() {
        all_right(&[
            ("mua sữa", "mua sữa | - -"),
            ("gọi Mai", "gọi Mai | - -"),
            ("Gọi Mai 15:00", "Gọi Mai | - 15:00"),
            ("Gọi Mai 3h chiều mai", "Gọi Mai | 1 15:00"),
            ("mua hoa mai cho mẹ 5h chiều", "mua hoa mai cho mẹ | - 17:00"),
            ("mai mốt tính", "mai mốt tính | - -"),
            ("mua sim 5G", "mua sim 5G | - -"),
            ("mua 3g vàng", "mua 3g vàng | - -"),
            ("ăn sáng", "ăn sáng | - -"),
            ("ăn trưa với Lan", "ăn trưa với Lan | - -"),
            ("tối ưu code", "tối ưu code | - -"),
            ("đo chiều cao cho con", "đo chiều cao cho con | - -"),
            ("ôn bài lần thứ hai", "ôn bài lần thứ hai | - -"),
            ("đọc tập thứ ba", "đọc tập thứ ba | - -"),
            ("uống thuốc ngày 2 lần", "uống thuốc ngày 2 lần | - -"),
            ("tái khám 3 tháng 1 lần", "tái khám 3 tháng 1 lần | - -"),
            ("mua 1/2 kg thịt", "mua 1/2 kg thịt | - -"),
            ("trực 24/7", "trực 24/7 | - -"),
            ("chạy bộ 30 phút", "chạy bộ 30 phút | - -"),
            ("học 2 tiếng", "học 2 tiếng | - -"),
            ("đón mẹ ở ga T2 lúc 5h chiều", "đón mẹ ở ga T2 | - 17:00"),
            ("giao hàng số 15/1 Lê Lợi 3h chiều", "giao hàng số 15/1 Lê Lợi | - 15:00"),
            ("đặt trước 2 vé", "đặt trước 2 vé | - -"),
            ("mua 2 vé xem phim tối mai", "mua 2 vé xem phim | 1 20:00"),
            ("dạo này bận", "dạo này bận | - -"),
            // What comes again is said by the title: nothing repeats here.
            ("họp mỗi thứ hai 8h sáng", "họp mỗi thứ hai | 4 8:00"),
            ("họp thứ hai hàng tuần lúc 8h sáng", "họp thứ hai hàng tuần | 4 8:00"),
            ("uống thuốc mỗi ngày 8h tối", "uống thuốc mỗi ngày | - 20:00"),
            ("mỗi tối uống sữa", "mỗi tối uống sữa | - 20:00"),
        ]);
    }
    /// What a student or somebody at work writes down.
    #[test]
    fn vietnamese_from_every_day() {
        all_right(&[
            ("Họp nhóm 3 giờ chiều mai ở thư viện", "Họp nhóm ở thư viện | 1 15:00"),
            ("3h chiều mai họp nhóm ở phòng 302", "họp nhóm ở phòng 302 | 1 15:00"),
            ("mua bánh sinh nhật cho Linh trước 5h chiều thứ 7", "mua bánh sinh nhật cho Linh | 2 17:00"),
            ("đóng học phí trước ngày 10/1", "đóng học phí | 17 -"),
            ("đóng học phí trước 10/1", "đóng học phí | 17 -"),
            ("nộp đồ án môn CSDL 23h59 chủ nhật", "nộp đồ án môn CSDL | 3 23:59"),
            ("nộp đồ án 23:59 CN", "nộp đồ án | 3 23:59"),
            ("gọi cho mẹ lúc 8 giờ tối", "gọi cho mẹ | - 20:00"),
            ("kiểm tra 15 phút thứ ba", "kiểm tra 15 phút | 5 -"),
            ("làm bài tập toán tối nay", "làm bài tập toán | 0 20:00"),
            ("cắt tóc 10h sáng thứ 7", "cắt tóc | 2 10:00"),
            ("đi cafe với Hùng lúc 2h chiều chủ nhật", "đi cafe với Hùng | 3 14:00"),
            ("thi IELTS 20/3/2027 8h sáng", "thi IELTS | 86 8:00"),
            ("họp phụ huynh 8h sáng chủ nhật tuần này", "họp phụ huynh | 3 8:00"),
            ("họp phụ huynh sáng chủ nhật tuần sau 8h", "họp phụ huynh | 10 8:00"),
            ("tập gym 6h tối T2 T4 T6", "tập gym T4 T6 | 4 18:00"),
            ("hẹn nha sĩ 9h15 sáng thứ tư tuần tới", "hẹn nha sĩ | 6 9:15"),
            ("xem lại hợp đồng vào lúc 4 rưỡi chiều thứ 5", "xem lại hợp đồng | 7 16:30"),
            ("báo thức 6h sáng mai", "báo thức | 1 6:00"),
            ("nhắc tớ mua sữa lúc 6h chiều", "mua sữa | - 18:00"),
            ("nhắc mình 5 phút nữa tắt bếp", "tắt bếp | +5"),
            ("Nhắc tôi: họp lúc 3h chiều", "họp | - 15:00"),
            ("nhắc mẹ uống thuốc 8h tối", "nhắc mẹ uống thuốc | - 20:00"),
            ("chuyến bay VN123 14h35 ngày 2/1", "chuyến bay VN123 | 9 14:35"),
            ("đón ba ở bến xe 4h sáng mai", "đón ba ở bến xe | 1 4:00"),
            ("họp 2h chiều nay với chị Mai", "họp với chị Mai | 0 14:00"),
            ("ngày mai 3 giờ chiều họp", "họp | 1 15:00"),
            ("họp online 20h tối thứ tư ngày 30/12", "họp online | 6 20:00"),
            ("thứ 4 này 8h30 sáng thuyết trình", "thuyết trình | 6 8:30"),
            ("sinh nhật em gái mùng 8 tháng 3", "sinh nhật em gái | 74 -"),
            ("8/3 mua hoa", "mua hoa | 74 -"),
            ("họp 2h30' chiều mai", "họp | 1 14:30"),
            ("họp lúc 14h00", "họp | - 14:00"),
            ("đi học lúc 6h45p sáng mai", "đi học | 1 6:45"),
            ("15p nữa họp", "họp | +15"),
            ("1h nữa họp", "họp | +60"),
            ("1h30p nữa họp", "họp | +90"),
            ("trong vòng 30 phút nữa nộp bài", "nộp bài | +30"),
            ("gọi lại sau khoảng 10 phút", "gọi lại | +10"),
            ("chừng 10 phút nữa gọi lại", "gọi lại | +10"),
            ("đầu giờ chiều mai họp", "họp | 1 14:00"),
            ("cuối giờ chiều nay nộp báo cáo", "nộp báo cáo | 0 17:00"),
            ("sáng t2 họp giao ban", "họp giao ban | 4 9:00"),
            ("chiều t5 3h đi khám", "đi khám | 7 15:00"),
            ("chiều cn đi chơi", "đi chơi | 3 15:00"),
            ("từ mai tập thể dục", "tập thể dục | 1 -"),
            ("đi làm lại từ ngày 4/1", "đi làm lại | 11 -"),
            ("9h sáng mai phải có mặt ở trường", "phải có mặt ở trường | 1 9:00"),
            ("mai là hạn nộp bài", "hạn nộp bài | 1 -"),
            ("tối 30/12 liên hoan", "liên hoan | 6 20:00"),
            ("đêm 31/12 countdown", "countdown | 7 22:00"),
            ("trưa thứ 4 ăn với team", "ăn với team | 6 12:00"),
            ("họp 3h chiều thứ 2 tuần tới ở Quận 1", "họp ở Quận 1 | 4 15:00"),
            ("họp Quận 1 3h chiều", "họp Quận 1 | - 15:00"),
            ("lớp 10A 7h sáng mai", "lớp 10A | 1 7:00"),
            // Nothing in these is a day.
            ("tháng 5 đi du lịch", "tháng 5 đi du lịch | - -"),
            ("năm sau đi Nhật", "năm sau đi Nhật | - -"),
            ("mùng 1 tết đi chúc tết", "mùng 1 tết đi chúc tết | - -"),
            ("cúng 15/7 âm lịch", "cúng 15/7 âm lịch | - -"),
            ("thẻ hết hạn 1/2027", "thẻ hết hạn 1/2027 | - -"),
            ("đọc trang 15/200", "đọc trang 15/200 | - -"),
            ("tỉ lệ 1/3", "tỉ lệ 1/3 | - -"),
            // The same without marks.
            ("mai 3h chieu hop", "hop | 1 15:00"),
            ("chieu nay 5h don con", "don con | 0 17:00"),
            ("15p nua hop", "hop | +15"),
            ("thu 2 tuan toi nop do an", "nop do an | 4 -"),
            ("xem phim 8h toi t7", "xem phim | 2 20:00"),
            ("mung 8 thang 3 mua hoa", "mua hoa | 74 -"),
            ("cuoi thang dong tien dien", "dong tien dien | 7 -"),
            ("sau 1 tieng ruoi goi lai", "goi lai | +90"),
            ("nhac toi uong thuoc luc 8h toi", "uong thuoc | - 20:00"),
            ("hop tu 3h den 5h chieu mai", "hop | 1 15:00"),
            ("nop bai truoc 17h thu sau", "nop bai | 1 17:00"),
        ]);
    }
    /// Found by writing down what somebody might type, and reading what came out.
    #[test]
    fn vietnamese_in_many_more_ways() {
        all_right(&[
            ("họp lúc 3 giờ chiều ngày mai", "họp | 1 15:00"),
            ("Đám cưới Hà ngày 3 tháng 1 lúc 11 giờ trưa", "Đám cưới Hà | 10 11:00"),
            ("nộp bài trước 24h hôm nay", "nộp bài | 0 24:00"),
            ("nộp bài lúc 24h", "nộp bài | - 24:00"),
            ("họp lúc 24:00", "họp | - 24:00"),
            ("siêu thị mở cửa 24h", "siêu thị mở cửa 24h | - -"),
            ("0h ngày 1/1 đếm ngược", "đếm ngược | 8 0:00"),
            ("nhắc tôi lúc 8h tối nay gọi điện cho mẹ", "gọi điện cho mẹ | 0 20:00"),
            ("2 tiếng nữa nhắc tôi tắt máy giặt", "tắt máy giặt | +120"),
            ("mai nhắc tôi nộp bài", "nộp bài | 1 -"),
            ("9h sáng mai nhắc mình họp", "họp | 1 9:00"),
            ("nhắc tôi là mai họp", "họp | 1 -"),
            ("nhắc tôi rằng 3h chiều mai họp", "họp | 1 15:00"),
            ("nhắc tôi việc nộp bài lúc 5h chiều", "nộp bài | - 17:00"),
            ("báo tôi sau 5 phút", " | +5"),
            ("Thứ 2 tuần sau nữa thi", "thi | 11 -"),
            ("giữa tháng sau đi Huế", "đi Huế | 22 -"),
            ("giữa tháng nộp báo cáo", "nộp báo cáo | 22 -"),
            ("giữa tuần sau đi Huế", "đi Huế | 6 -"),
            ("đầu tuần nộp báo cáo", "nộp báo cáo | 4 -"),
            ("Thứ hai đầu tuần họp", "họp | 4 -"),
            ("8h kém 10 sáng mai ra bến xe", "ra bến xe | 1 7:50"),
            ("nửa tháng nữa nộp bài", "nộp bài | 15 -"),
            ("1 tháng rưỡi nữa tái khám", "tái khám | 45 -"),
            ("hai hôm nữa họp", "họp | 2 -"),
            ("học bài 2 tiếng tối nay", "học bài 2 tiếng | 0 20:00"),
            ("đón con lớp 3 chiều mai", "đón con lớp 3 | 1 15:00"),
            ("họp phòng 3 chiều mai", "họp phòng 3 | 1 15:00"),
            ("trực thư viện ca 2 chiều mai", "trực thư viện ca 2 | 1 15:00"),
            ("ôn chương 1 2 3 tối nay", "ôn chương 1 2 3 | 0 20:00"),
            ("gặp anh Ba chiều mai", "gặp anh Ba | 1 15:00"),
            ("hẹn chị Hoa mai 2h", "hẹn chị Hoa | 1 2:00?"),
            ("đi chơi với Mai mai", "đi chơi với Mai | 1 -"),
            ("đi chơi với mai", "đi chơi với mai | - -"),
            ("họp ngày 28 này", "họp | 4 -"),
            ("nộp bài 28 này", "nộp bài | 4 -"),
            ("sáng 28 họp phụ huynh", "họp phụ huynh | 4 9:00"),
            ("họp sáng 28", "họp | 4 9:00"),
            ("8h sáng 28 họp phụ huynh", "họp phụ huynh | 4 8:00"),
            ("tối 20 người ăn lẩu", "20 người ăn lẩu | - 20:00"),
            ("đặt bàn 7h 10 người", "đặt bàn 10 người | - 7:00?"),
            ("học 7h 30 tối mai", "học | 1 19:30"),
            ("họp thứ 6 tới đây", "họp | 1 -"),
            ("nộp báo cáo trong ngày mai", "nộp báo cáo | 1 -"),
            ("giao hàng trong ngày", "giao hàng trong ngày | - -"),
            ("từ nay đến thứ 6 nộp bài", "nộp bài | 1 -"),
            ("đi công tác từ thứ 2 đến thứ 6", "đi công tác đến thứ 6 | 4 -"),
            ("đi Đà Lạt 28-30/12", "đi Đà Lạt | 4 -"),
            ("đi Đà Lạt 28/12-30/12", "đi Đà Lạt | 4 -"),
            ("tháng sau ngày 5 nộp tiền nhà", "nộp tiền nhà | 12 -"),
            ("cuối tháng tư nộp thuế", "nộp thuế | 127 -"),
            ("xế chiều đi dạo", "đi dạo | - 16:00"),
            ("cuối ngày mai nộp bài", "nộp bài | 1 17:00"),
            ("ngủ trưa lúc 1h", "ngủ trưa | - 13:00"),
            ("ăn cơm chiều 5h", "ăn cơm chiều | - 17:00"),
            ("làm ca đêm mai", "làm ca đêm | 1 22:00"),
            ("trực đêm thứ 7", "trực đêm | 2 22:00"),
            ("từ 8h sáng đến 5h chiều mai đi thi", "đi thi | 1 8:00"),
            ("mẹ đến 3h chiều mai", "mẹ đến | 1 15:00"),
            ("mười chín giờ ba mươi họp", "họp | - 19:30"),
            ("hai giờ mười lăm chiều mai họp", "họp | 1 14:15"),
            ("ba giờ kém năm chiều mai họp", "họp | 1 14:55"),
            ("ngày hai mươi tám họp", "họp | 4 -"),
            ("sau 3h chiều gọi lại", "gọi lại | - 15:00"),
            ("nộp báo cáo muộn nhất 17h thứ sáu", "nộp báo cáo | 1 17:00"),
            ("nộp báo cáo chậm nhất là 17h thứ sáu", "nộp báo cáo | 1 17:00"),
            ("hạn nộp là lúc 23h59 ngày 5/1", "hạn nộp | 12 23:59"),
            ("hạn nộp bài: mai", "hạn nộp bài | 1 -"),
            ("Lịch thi: Giải tích 13h30 08/01/2027", "Lịch thi: Giải tích | 15 13:30"),
            ("kiểm tra giữa kỳ ngày 20/3, 7h15, phòng A203", "kiểm tra giữa kỳ phòng A203 | 86 7:15?"),
            ("Thi Toán - 7h30 - 15/1", "Thi Toán | 22 7:30?"),
            ("thứ hai tuần sau, 2h chiều, họp ở phòng 5", "họp ở phòng 5 | 4 14:00"),
            ("T5 8h45 Triết P302", "Triết P302 | 7 8:45?"),
            ("tiết 1-3 sáng thứ 2 học Lý", "tiết 1-3 học Lý | 4 9:00"),
            ("sáng nào cũng chạy bộ", "sáng nào cũng chạy bộ | - -"),
            ("hôm qua quên nộp bài", "hôm qua quên nộp bài | - -"),
            ("sáng qua họp", "sáng qua họp | - -"),
            ("mai kia đi Huế", "mai kia đi Huế | - -"),
            ("vài ngày nữa gọi lại", "vài ngày nữa gọi lại | - -"),
            ("là quần áo tối nay", "là quần áo | 0 20:00"),
            ("tối nay là quần áo", "là quần áo | 0 20:00"),
            ("xem phim 3 chiều tối mai", "xem phim 3 chiều | 1 20:00"),
            ("uống thuốc sau ăn 30 phút", "uống thuốc sau ăn 30 phút | - -"),
            ("31/11 họp", "31/11 họp | - -"),
            ("9/10 điểm toán", "9/10 điểm toán | - -"),
            ("uống nước sau mỗi 2 tiếng", "uống nước sau mỗi 2 tiếng | - -"),
            ("nộp hồ sơ trong 3 ngày", "nộp hồ sơ trong 3 ngày | - -"),
            // The same without marks, where more words look alike.
            ("2 ngay nua thi toan", "thi toan | 2 -"),
            ("sau gio lam di gym", "sau gio lam di gym | - -"),
            ("sau gio hoc di da bong", "sau gio hoc di da bong | - -"),
            ("di cho 6h sang chu nhat", "di cho | 3 6:00"),
            ("28/12 hop lop", "hop lop | 4 -"),
            ("28/12 dua me di kham", "dua me di kham | 4 -"),
            ("sang 28 hop phu huynh", "hop phu huynh | 4 9:00"),
            ("hop 28 nay", "hop | 4 -"),
            ("han nop bai la mai", "han nop bai | 1 -"),
            ("mai nhac toi nop bai", "nop bai | 1 -"),
            ("dat ban 7h toi mai cho 10 nguoi", "dat ban cho 10 nguoi | 1 19:00"),
            ("giua thang sau di choi", "di choi | 22 -"),
            ("mot tieng nua goi me", "goi me | +60"),
            ("hop luc 9 gio 15 sang mai", "hop | 1 9:15"),
            ("toi co hen luc 7h chieu", "toi co hen | - 19:00"),
            ("toi nay 7h hoc nhom", "hoc nhom | 0 19:00"),
            ("nam gio chieu don em", "don em | - 17:00"),
            ("hen Thu 7h toi mai", "hen Thu | 1 19:00"),
            ("nam nay di Da Lat", "nam nay di Da Lat | - -"),
        ]);
    }
    #[test]
    fn vietnamese_and_english_in_one_line() {
        all_right(&[
            ("meeting 3pm mai", "meeting | 1 15:00"),
            ("họp team tomorrow 3pm", "họp team | 1 15:00"),
            ("deadline đồ án 15/1", "deadline đồ án | 22 -"),
            ("call khách sáng mai 9am", "call khách | 1 9:00"),
            ("check mail 8h sáng mai", "check mail | 1 8:00"),
            ("họp nhóm - 3h chiều mai", "họp nhóm | 1 15:00"),
            ("15:00: họp nhóm", "họp nhóm | - 15:00"),
            ("3h chiều mai thì họp nhé", "họp | 1 15:00"),
        ]);
    }
    #[test]
    fn dates_and_parts_of_the_day_in_other_languages() {
        let t = Date::new(2026, 12, 24); // Thursday
        let all = [
            ("de", "Zahnarzt morgen früh um 8 Uhr", "Zahnarzt 1 480"),
            ("de", "Kino heute Abend", "Kino 0 1200"),
            ("de", "Essen morgen Abend 7 Uhr", "Essen 1 1140"),
            ("de", "Miete zahlen Freitag", "Miete zahlen 1 -"),
            ("de", "Anruf in 20 Minuten", "Anruf +20"),
            ("de", "Anruf in einer halben Stunde", "Anruf +30"),
            ("de", "Arzt am 15. Januar um 9 Uhr", "Arzt 22 540"),
            ("de", "Arzt 15.1. 9 Uhr", "Arzt 22 540"),
            ("de", "Arzt am 15.01.2027", "Arzt 22 -"),
            ("de", "Treffen um halb 4", "Treffen - 210?"),
            ("de", "Kurs von 15 bis 16 Uhr", "Kurs von - 900"),
            ("fr", "Dîner demain soir à 20h", "Dîner 1 1200"),
            ("fr", "Cinéma ce soir", "Cinéma 0 1200"),
            ("fr", "Payer le loyer vendredi", "Payer le loyer 1 -"),
            ("fr", "Rappeler dans 20 minutes", "Rappeler +20"),
            ("fr", "Rappeler dans une demi-heure", "Rappeler +30"),
            ("fr", "Médecin le 15 janvier à 9h30", "Médecin 22 570"),
            ("fr", "Médecin 15/1", "Médecin 22 -"),
            ("es", "Cena mañana por la noche", "Cena 1 1260"),
            ("es", "Pagar el alquiler viernes", "Pagar el alquiler 1 -"),
            ("es", "Llamar en 20 minutos", "Llamar +20"),
            ("es", "Médico el 15 de enero a las 9:30", "Médico 22 570"),
            ("es", "Reunión a las 5 de la tarde", "Reunión - 1020"),
            ("es", "Reunión a las 5", "Reunión - 300?"),
            ("pt", "Jantar amanhã à noite", "Jantar 1 1200"),
            ("pt", "Pagar o aluguel sexta-feira", "Pagar o aluguel 1 -"),
            ("pt", "Ligar daqui a 20 minutos", "Ligar +20"),
            ("pt", "Médico dia 15 de janeiro às 9h", "Médico 22 540"),
            ("ru", "Кино завтра вечером", "Кино 1 1200"),
            ("ru", "Встреча завтра в 3 часа дня", "Встреча 1 900"),
            ("ru", "Встреча в 5", "Встреча - 300?"),
            ("ru", "Позвонить через 20 минут", "Позвонить +20"),
            ("ru", "Позвонить через час", "Позвонить +60"),
            ("ru", "Врач 15 января в 9:30", "Врач 22 570"),
            ("ru", "Оплатить аренду в пятницу", "Оплатить аренду 1 -"),
            ("ru", "Отпуск 2 дня", "Отпуск 2 дня - -"),
            ("hi", "मीटिंग कल शाम 5 बजे", "मीटिंग 1 1020"),
            ("hi", "शुक्रवार को किराया भरना", "किराया भरना 1 -"),
            ("hi", "20 मिनट बाद फोन करना", "फोन करना +20"),
            ("he", "פגישה מחר בשעה 15:30", "פגישה 1 930"),
            ("he", "פגישה מחר ב-15:30", "פגישה 1 930"),
            ("he", "לשלם שכירות ביום שישי", "לשלם שכירות 1 -"),
            ("he", "להתקשר בעוד 20 דקות", "להתקשר +20"),
        ];
        let wrong = all.iter().filter_map(|(code, text, want)| {
            let f = find(&say(&["en", code]), text, t);
            let day = f.day.map_or("-".into(), |d| (d.days() - t.days()).to_string());
            let time = f.minutes.map_or("-".into(), |m| format!("{m}{}", if f.either { "?" } else { "" }));
            let got = f.ahead.map_or(format!("{} {day} {time}", f.title), |m| format!("{} +{m}", f.title));
            (got != *want).then(|| format!("{code}: {text}\n   got {got}\n  want {want}"))
        });
        let wrong: Vec<String> = wrong.collect();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }
    #[test]
    fn how_long_in_words() {
        for (s, v) in [
            ("45", 2700),
            ("1h30", 5400),
            ("20 phút", 1200),
            ("20 phut", 1200),
            ("20p", 1200),
            ("20'", 1200),
            ("1 tiếng", 3600),
            ("1 tiếng rưỡi", 5400),
            ("một tiếng rưỡi", 5400),
            ("nửa tiếng", 1800),
            ("nua tieng", 1800),
            ("hai mươi lăm phút", 1500),
            ("mười phút", 600),
            ("1 giờ 15 phút", 4500),
            ("1 tiếng 15", 4500),
            ("1 phút 30", 90),
            ("90 giây", 90),
            ("half an hour", 1800),
            ("1 hour and 5 minutes", 3900),
            ("eine Stunde", 3600),
            ("полчаса", 1800),
            ("1 giờ 90", 0),
            ("hai mươi", 0),
            ("phút", 0),
            ("25 tiếng", 0),
        ] {
            assert_eq!(duration(s).unwrap_or(0), v, "{s}");
        }
    }
    #[test]
    fn a_page_of_another_day() {
        let (t, page) = (Date::new(2026, 12, 24), Date::new(2026, 12, 30));
        let p = |s: &str| read(&some(), s, t, page).map(|e| (e.title, e.day));
        assert_eq!(p("Lunch 13:00"), Some(("Lunch".into(), page)), "no day is named");
        assert_eq!(p("Lunch today 13:00"), Some(("Lunch".into(), t)));
        assert_eq!(p("Obiad dzisiaj"), Some(("Obiad".into(), t)));
        assert_eq!(p("Lunch tomorrow"), Some(("Lunch".into(), t.add(1))));
        // Only the first day counts, also when it is today.
        assert_eq!(p("Today read the Monday report"), Some(("read the Monday report".into(), t)));
    }
    #[test]
    fn durations() {
        for (s, v) in [
            ("25", 1500),
            ("10m", 600),
            ("1h 30m", 5400),
            ("1ч 30м", 5400),
            ("2 часа 5 минут", 7500),
            ("1,5 ч", 5400),
            ("90 сек", 90),
            ("1 минута 30 секунд", 90),
            ("1h30", 5400),
            ("1h 30", 5400),
            ("1h90", 0),
            ("90s", 90),
            ("1:30", 90),
            ("5 min", 300),
            ("0", 0),
            ("abc", 0),
            ("99999999999999999999h", 0),
            ("1.5h", 5400),
            ("2,5 min", 150),
            ("0.5 h 10m", 2400),
            ("1..5h", 0),
            ("1.5", 0),
            ("5-10 min", 0),
            ("1 minute", 60),
            ("30 seconds", 30),
            ("2 hrs 1 second", 7201),
            ("1 godzinę 2 minuty", 3720),
            ("45 sekund", 45),
            ("5/10m", 0),
            ("1 30m", 0),
            ("1h, 30m", 5400),
            ("5 m", 300),
            ("5m!", 300),
        ] {
            assert_eq!(length(&some(), s).unwrap_or(0), v, "{s}");
        }
        for (s, v) in [
            ("Timer 10 Minuten", 600),
            ("minuteur 1h 30min", 5400),
            ("计时10分钟", 600),
            ("10分タイマー", 600),
            ("タイマー １時間３０分", 5400),
            ("타이머 25", 1500),
            ("zamanlayıcı 90 sn", 90),
            ("hẹn giờ 5 phút", 300),
            ("Hẹn giờ 1 tiếng rưỡi", 5400),
            ("hen gio 20 phut", 1200),
            ("đếm ngược 45", 2700),
            ("टाइमर 10 मिनट", 600),
            ("טיימר 10 דקות", 600),
            ("timer", 0),
            ("timers 10", 0),
        ] {
            assert_eq!(timer(s).unwrap_or(0), v, "{s}");
        }
    }
}
