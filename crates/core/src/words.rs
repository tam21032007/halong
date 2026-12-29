//! The words of 18 languages for a day, a time and a timer, which `quickadd` understands.
//!
//! A language is one file in `lang/` with `@meta = value` lines plus its code in `LOCALES`. `@tags` is what Windows calls it. The
//! `@add_` lines are what somebody writes in that language when they add an appointment or a timer: words or phrases with commas
//! between them. Where a line has more to say about them, groups stand between `|`, with what they mean behind a colon. They are
//! understood next to the English ones. The words on the screen are not here but in `src/i18n`.
//!
//! From Smooth (GPL-3.0-only), changed since.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

/// English: always understood.
const SOURCE: usize = 0;

pub type Phrases = Vec<&'static str>;

/// A part of the day: which hour is meant by a number in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Morning,
    Noon,
    Afternoon,
    /// Twelve of it is midnight.
    Evening,
    /// The hours after midnight belong to it too.
    Night,
}

/// Words for a part of the day.
#[derive(Clone, Debug, PartialEq)]
pub struct Stretch {
    pub words: Phrases,
    pub part: Part,
    /// What is meant when no hour is said: minutes after midnight.
    pub alone: i64,
    /// Says today too: "ce soir".
    pub today: bool,
}

/// A day that is told by its week or month. The number: how many of them from now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// The same day of that week, or the named one.
    Week(i64),
    Monday(i64),
    Wednesday(i64),
    Saturday(i64),
    /// The same day of that month.
    Month(i64),
    First(i64),
    /// The fifteenth.
    Middle(i64),
    Last(i64),
}

/// What somebody writes to add something, see `quickadd`. A field is a line `@add_<field>` of the language's file.
#[derive(Default)]
pub struct Words {
    pub today: Phrases,
    pub tomorrow: Phrases,
    pub after_tomorrow: Phrases,
    /// Those of the three that also mean other things: a day only at the beginning, or beside a time or a part of the day.
    pub near: Phrases,
    /// Those that are also somebody's name: with a capital letter no day.
    pub names: Phrases,
    /// From Monday on.
    pub days: Vec<Phrases>,
    /// Those of the days that are also ordinary words.
    pub short: Phrases,
    /// Behind a day of the week: the one of this week, today too.
    pub this: Phrases,
    /// The same: the next one there is.
    pub coming: Phrases,
    /// The same, where nothing but a time follows, or nothing.
    pub coming_last: Phrases,
    /// With one of these behind it, a `coming` word is a verb: "tới nhà".
    pub places: Phrases,
    pub spans: Vec<(Phrases, Span)>,
    /// Stand before a day or a time and go with it, such as "on".
    pub joiners: Phrases,
    /// Those of them that only stand before a time.
    pub at: Phrases,
    pub am: Phrases,
    pub pm: Phrases,
    pub parts: Vec<Stretch>,
    /// May stand before a part of the day, which then needs nothing else: "buổi" of "buổi chiều".
    pub whole: Phrases,
    /// Meals: they stay in the title, and say which hour is meant.
    pub meals: Vec<Stretch>,
    /// Times with a name, such as midnight: minutes after midnight.
    pub clocks: Vec<(Phrases, i64)>,
    /// Between the hour and the minutes, or after the hour, such as `h` in `15h30`.
    pub clock: Phrases,
    /// Those of them that are something else too, such as the `g` of 3g: by itself no time.
    pub weak: Phrases,
    /// Behind the hour: half an hour later.
    pub half: Phrases,
    /// Before the hour: half an hour earlier ("halb vier").
    pub half_to: Phrases,
    /// Behind the hour, with minutes to take away from it.
    pub less: Phrases,
    /// Between the beginning and the end of something.
    pub until: Phrases,
    /// Before and behind a length of time from now: "in 20 minutes", "20 phút nữa".
    pub before: Phrases,
    pub later: Phrases,
    /// The same as `later`, but only at the end, or behind the first words.
    pub later_last: Phrases,
    /// Lengths with a name: "half an hour", in minutes.
    pub lengths: Vec<(Phrases, i64)>,
    /// Units longer than an hour, in days.
    pub units: Vec<(Phrases, i64)>,
    /// From one on.
    pub numbers: Vec<Phrases>,
    /// Behind a number: so many tens ("hai mươi").
    pub tens: Phrases,
    /// Those of the numbers that only stand behind tens ("mười lăm").
    pub behind_tens: Phrases,
    /// Half of a unit, before it.
    pub halves: Phrases,
    /// Before the number of a day in a date.
    pub date: Phrases,
    /// A number behind a part of the day may be the day by itself: "sáng 28".
    pub bare_day: bool,
    /// From January on.
    pub months: Vec<Phrases>,
    /// Before the number of a month, where months have numbers.
    pub month: Phrases,
    pub year: Phrases,
    /// Between the parts of a date: "15 de enero".
    pub of: Phrases,
    /// Behind a number: it counts something, so it is no time and no date.
    pub counted: Phrases,
    /// The same where a day would be nothing special: "ngày 15 người nhà lên chơi", but "7h 10 người".
    pub crowd: Phrases,
    /// Behind a date: it is one of the moon's calendar, which is not known here.
    pub moon: Phrases,
    /// Before a number or a day: it is the number of something, such as "phòng" or "lần thứ".
    pub not_behind: Phrases,
    /// The same only for a number that would be an hour: "lớp 3 chiều mai".
    pub numbered: Phrases,
    /// Phrases with one of the words above in them that mean something else.
    pub never: Phrases,
    /// Before a day or a time: it is every such one. Nothing repeats here, so the words stay in the title.
    pub every: Phrases,
    /// The same behind it.
    pub each: Phrases,
    /// At the beginning, for whoever talks to the program: "remind me to".
    pub leads: Phrases,
    /// What may be left over before the title, and behind it.
    pub heads: Phrases,
    pub tails: Phrases,
    /// Written together with a day or a time in front of them, such as the `に` of `明日に`.
    pub particles: Phrases,
    /// Written together with a number behind them, such as the `ב-` of `ב-15:30`.
    pub glued: Phrases,
    /// Words are not kept apart.
    pub no_spaces: bool,
    /// The hour is said as on a clock's face: 3 may be in the afternoon.
    pub face: bool,
    pub hours: Phrases,
    pub minutes: Phrases,
    pub seconds: Phrases,
    pub timer: Phrases,
    /// Many write it without the marks on its letters.
    pub unmarked: bool,
    /// Words that are others without their marks, so only a text without any marks may mean them.
    pub own: Phrases,
    /// Phrases that count only with their marks.
    pub marked: Phrases,
    source: &'static str,
    bare: OnceLock<Box<Words>>,
    vocabulary: OnceLock<HashMap<String, Option<&'static str>>>,
}

fn list(v: &'static str) -> Phrases {
    v.split(',').map(str::trim).filter(|w| !w.is_empty()).collect()
}
fn groups(v: &'static str) -> Vec<Phrases> {
    v.split('|').map(list).collect()
}
/// Groups with what they mean behind a colon.
fn meant<T>(v: &'static str, read: impl Fn(&'static str) -> Option<T>) -> Vec<(Phrases, T)> {
    v.split('|').filter_map(|g| g.trim().rsplit_once(": ")).filter_map(|(words, what)| Some((list(words), read(what.trim())?))).collect()
}
fn number(v: &'static str) -> Option<i64> {
    v.parse().ok()
}
fn span(v: &'static str) -> Option<Span> {
    let (what, n) = v.split_once(' ')?;
    let n = n.parse().ok()?;
    Some(match what {
        "week" => Span::Week(n),
        "monday" => Span::Monday(n),
        "wednesday" => Span::Wednesday(n),
        "saturday" => Span::Saturday(n),
        "month" => Span::Month(n),
        "first" => Span::First(n),
        "middle" => Span::Middle(n),
        "last" => Span::Last(n),
        _ => return None,
    })
}
/// `morning 9`, with `today` behind it where it says that too.
fn stretches(v: &'static str) -> Vec<Stretch> {
    let read = |v: &'static str| {
        let mut words = v.split(' ');
        let part = match words.next()? {
            "morning" => Part::Morning,
            "noon" => Part::Noon,
            "afternoon" => Part::Afternoon,
            "evening" => Part::Evening,
            "night" => Part::Night,
            _ => return None,
        };
        Some((part, words.next()?.parse::<i64>().ok()? * 60, words.next() == Some("today")))
    };
    meant(v, read).into_iter().map(|(words, (part, alone, today))| Stretch { words, part, alone, today }).collect()
}

impl Words {
    fn of(source: &'static str) -> Words {
        let mut w = Words { source, ..Words::default() };
        for (key, value) in lines(source) {
            if let Some(name) = key.strip_prefix("add_") {
                w.set(name, value);
            }
        }
        w
    }
    /// False: there is no such line.
    fn set(&mut self, name: &str, value: &'static str) -> bool {
        let to = match name {
            "today" => &mut self.today,
            "tomorrow" => &mut self.tomorrow,
            "after_tomorrow" => &mut self.after_tomorrow,
            "near" => &mut self.near,
            "names" => &mut self.names,
            "short" => &mut self.short,
            "this" => &mut self.this,
            "coming" => &mut self.coming,
            "coming_last" => &mut self.coming_last,
            "places" => &mut self.places,
            "joiners" => &mut self.joiners,
            "at" => &mut self.at,
            "am" => &mut self.am,
            "pm" => &mut self.pm,
            "whole" => &mut self.whole,
            "clock" => &mut self.clock,
            "weak" => &mut self.weak,
            "half" => &mut self.half,
            "half_to" => &mut self.half_to,
            "less" => &mut self.less,
            "until" => &mut self.until,
            "before" => &mut self.before,
            "later" => &mut self.later,
            "later_last" => &mut self.later_last,
            "tens" => &mut self.tens,
            "behind_tens" => &mut self.behind_tens,
            "halves" => &mut self.halves,
            "date" => &mut self.date,
            "month" => &mut self.month,
            "year" => &mut self.year,
            "of" => &mut self.of,
            "counted" => &mut self.counted,
            "crowd" => &mut self.crowd,
            "moon" => &mut self.moon,
            "not_behind" => &mut self.not_behind,
            "numbered" => &mut self.numbered,
            "never" => &mut self.never,
            "every" => &mut self.every,
            "each" => &mut self.each,
            "leads" => &mut self.leads,
            "heads" => &mut self.heads,
            "tails" => &mut self.tails,
            "particles" => &mut self.particles,
            "glued" => &mut self.glued,
            "hours" => &mut self.hours,
            "minutes" => &mut self.minutes,
            "seconds" => &mut self.seconds,
            "timer" => &mut self.timer,
            "own" => &mut self.own,
            "marked" => &mut self.marked,
            _ => return self.set_more(name, value),
        };
        to.extend(list(value));
        true
    }
    fn set_more(&mut self, name: &str, value: &'static str) -> bool {
        match name {
            "days" => self.days = groups(value),
            "numbers" => self.numbers = groups(value),
            "months" => self.months = groups(value),
            "spans" => self.spans = meant(value, span),
            "parts" => self.parts = stretches(value),
            "meals" => self.meals = stretches(value),
            "clocks" => self.clocks = meant(value, number),
            "lengths" => self.lengths = meant(value, number),
            "units" => self.units = meant(value, number),
            "spaces" => self.no_spaces = value == "no",
            "face" => self.face = value == "yes",
            "bare_day" => self.bare_day = value == "yes",
            "unmarked" => self.unmarked = value == "yes",
            _ => return false,
        }
        true
    }

    /// The words that only stand around a day and a time.
    fn around(&self) -> impl Iterator<Item = &'static str> + '_ {
        [&self.coming, &self.coming_last, &self.joiners, &self.until, &self.leads, &self.timer].into_iter().flatten().copied()
    }
    /// Every phrase that is a part of one, but not what is said about them.
    fn all(&self) -> impl Iterator<Item = &'static str> + '_ {
        let lists = [
            &self.today, &self.tomorrow, &self.after_tomorrow, &self.this, &self.am, &self.pm, &self.whole, &self.clock, &self.half, &self.half_to, &self.less, &self.before, &self.later, &self.later_last, &self.tens,
            &self.halves, &self.date, &self.month, &self.year, &self.every, &self.each, &self.hours, &self.minutes, &self.seconds,
        ];
        let groups = self.days.iter().chain(&self.numbers).chain(&self.months);
        let meant = self.clocks.iter().chain(&self.lengths).chain(&self.units).map(|g| &g.0).chain(self.spans.iter().map(|g| &g.0));
        let parts = self.parts.iter().chain(&self.meals).map(|s| &s.words);
        lists.into_iter().chain(groups).chain(meant).chain(parts).flatten().copied()
    }

    /// The same words without the marks on their letters, for a text that has none.
    pub fn bare(&'static self) -> &'static Words {
        self.bare.get_or_init(|| {
            // The words are borrowed from the text of the file, so this one stays too: a few KB, once, and only where it is needed.
            let source: &'static str = Box::leak(without_marks(self.source).into_boxed_str());
            let gone: Phrases = self.marked.iter().map(|m| &*Box::leak(without_marks(m).into_boxed_str())).collect();
            // Only what stood there by itself: "mốt" goes, "ngày mốt" stays.
            let mut w = Words::of(source);
            for list in [&mut w.after_tomorrow, &mut w.near, &mut w.counted, &mut w.heads, &mut w.behind_tens] {
                list.retain(|p| !gone.contains(p));
            }
            Box::new(w)
        })
    }

    /// The word that was meant by `typed`, which has no marks, in a text that has some: "chieu" is "chiều".
    /// None where it could be several, or is a word itself.
    pub fn restored(&self, typed: &str) -> Option<&'static str> {
        let known = self.vocabulary.get_or_init(|| {
            let read = |phrases: &mut dyn Iterator<Item = &'static str>| {
                let mut all: HashMap<String, Option<&'static str>> = HashMap::new();
                for word in phrases.flat_map(|p| p.split(' ')) {
                    let bare = without_marks(word);
                    // A word without marks stands for itself.
                    let meant = if bare == word { None } else { Some(word) };
                    all.entry(bare).and_modify(|m| *m = (*m).filter(|w| Some(*w) == meant)).or_insert(meant);
                }
                all
            };
            // "nhat" is the one of "chủ nhật" before it is that of "muộn nhất".
            let mut all = read(&mut self.around());
            all.extend(read(&mut self.all()));
            all
        });
        known.get(typed).copied().flatten().filter(|_| !self.own.contains(&typed))
    }
}

// ------------------------------------------------------------ marks on letters

/// The vowels of Vietnamese: the letter, then with each of the five tones, in the order of `TONES`.
const VOWELS: [&str; 12] = ["aàáãảạ", "ăằắẵẳặ", "âầấẫẩậ", "eèéẽẻẹ", "êềếễểệ", "iìíĩỉị", "oòóõỏọ", "ôồốỗổộ", "ơờớỡởợ", "uùúũủụ", "ưừứữửự", "yỳýỹỷỵ"];
const PLAIN: [char; 12] = ['a', 'a', 'a', 'e', 'e', 'i', 'o', 'o', 'o', 'u', 'u', 'y'];
const TONES: [char; 5] = ['\u{300}', '\u{301}', '\u{303}', '\u{309}', '\u{323}'];
/// What makes another letter of one: the short mark, the roof and the horn.
const SHAPES: [(char, &[(char, char)]); 3] = [('\u{306}', &[('a', 'ă')]), ('\u{302}', &[('a', 'â'), ('e', 'ê'), ('o', 'ô')]), ('\u{31b}', &[('o', 'ơ'), ('u', 'ư')])];

/// Its row and its tone (0: none), in small letters.
fn vowel(c: char) -> Option<(usize, usize)> {
    VOWELS.iter().enumerate().find_map(|(row, all)| Some((row, all.chars().position(|v| v == c)?)))
}
fn unmarked(c: char) -> char {
    match c {
        'đ' => 'd',
        c if c.is_ascii() => c,
        c => vowel(c).map_or(c, |(row, _)| PLAIN[row]),
    }
}
/// In small letters.
pub fn without_marks(text: &str) -> String {
    text.to_lowercase().chars().map(unmarked).collect()
}
pub fn has_marks(text: &str) -> bool {
    text.to_lowercase().chars().any(|c| unmarked(c) != c)
}
/// Whether there are letters in it that only Vietnamese has.
pub fn is_vietnamese(text: &str) -> bool {
    const OTHERS: &str = "àáãâèéêìíòóõôùúý";
    text.to_lowercase().chars().any(|c| unmarked(c) != c && !OTHERS.contains(c))
}

/// Letters and the marks behind them put together: some keyboards type them one after another, and here they are one.
pub fn composed(text: &str) -> String {
    let tone = |c: char| TONES.iter().position(|t| *t == c).map(|t| t + 1);
    let shape = |c: char| SHAPES.iter().find(|s| s.0 == c).map(|s| s.1);
    if !text.chars().any(|c| tone(c).is_some() || shape(c).is_some()) {
        return text.to_string();
    }
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for c in text.chars() {
        let joined = out.last().and_then(|last| {
            let small = last.to_lowercase().next()?;
            let (row, had) = vowel(small)?;
            let new = if let Some(t) = tone(c).filter(|_| had == 0) {
                VOWELS[row].chars().nth(t)
            } else {
                let bare = VOWELS[row].chars().next()?;
                let to = shape(c)?.iter().find(|(from, _)| *from == bare)?.1;
                VOWELS[vowel(to)?.0].chars().nth(had)
            }?;
            Some(if *last == small { new } else { new.to_uppercase().next()? })
        });
        match joined {
            Some(new) => {
                out.pop();
                out.push(new);
            }
            None => out.push(c),
        }
    }
    out.into_iter().collect()
}

// ------------------------------------------------------------------ languages

/// The `key = value` lines, which all begin with `@`.
fn lines(source: &'static str) -> impl Iterator<Item = (&'static str, &'static str)> {
    source.lines().filter_map(|l| l.strip_prefix('@')?.split_once(" = ")).map(|(k, v)| (k, v.trim()))
}

struct Head {
    /// What Windows calls it, such as `pl`, or `zh-TW` and `zh-HK`. The code, when the file does not say.
    tags: Vec<&'static str>,
    words: Words,
}
impl Head {
    fn parse(source: &'static str) -> Head {
        let tags = lines(source).find(|l| l.0 == "tags").map(|l| l.1.split('|').map(str::trim).collect()).unwrap_or_default();
        Head { tags, words: Words::of(source) }
    }
}

pub struct Locale {
    /// Such as `pl`.
    pub code: &'static str,
    source: &'static str,
    /// Read when it is needed.
    head: OnceLock<Head>,
}
impl Locale {
    const fn new(code: &'static str, source: &'static str) -> Locale {
        Locale { code, source, head: OnceLock::new() }
    }
    fn head(&self) -> &Head {
        self.head.get_or_init(|| Head::parse(self.source))
    }
    pub fn words(&self) -> &Words {
        &self.head().words
    }
}

macro_rules! languages {
    ($($code:literal)*) => {
        static LOCALES: [Locale; [$($code),*].len()] = [$(Locale::new($code, include_str!(concat!("lang/", $code, ".txt")))),*];
    };
}
// English first. A new language is added here and gets its file in `lang/`.
languages!("en" "cs" "de" "es" "fr" "he" "hi" "it" "hu" "pl" "pt" "vi" "tr" "ru" "ja" "zh-cn" "zh-tw" "ko");

pub fn locales() -> &'static [Locale] {
    &LOCALES
}
pub fn find(code: &str) -> Option<&'static Locale> {
    LOCALES.iter().find(|l| l.code == code)
}

static LANGUAGE: AtomicUsize = AtomicUsize::new(SOURCE);

/// The language on the screen, by its code here. An unknown one leaves only English and what is typed.
pub fn set_language(code: &str) {
    LANGUAGE.store(LOCALES.iter().position(|l| l.code == code).unwrap_or(SOURCE), Ordering::Relaxed);
}
/// Which of the languages Windows means by a name such as `pl-PL`.
fn place(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase().replace('_', "-");
    let fits = |tag: &str| name.strip_prefix(tag.to_ascii_lowercase().as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('-')).then_some(tag.len());
    // The most precise one: `zh-TW` rather than `zh`.
    let best = |l: &Locale| if l.head().tags.is_empty() { fits(l.code) } else { l.head().tags.iter().filter_map(|t| fits(t)).max() };
    LOCALES.iter().enumerate().filter_map(|(i, l)| Some((best(l)?, i))).max_by_key(|x| x.0).map(|x| x.1)
}
/// The code of the language that Windows means by a name such as `pl-PL`.
pub fn detect(name: &str) -> Option<&'static str> {
    place(name).map(|i| LOCALES[i].code)
}
/// The languages somebody has a keyboard for, one bit for each.
static TYPED: AtomicU64 = AtomicU64::new(0);

/// Sets the languages the user writes in, by their names in Windows. They need not be the one on the screen.
pub fn set_typed(names: &[String]) {
    TYPED.store(names.iter().filter_map(|n| place(n)).fold(0, |all, i| all | 1 << i), Ordering::Relaxed);
}
/// The codes of the languages to understand: English, the language in use, and those the user has a keyboard for.
pub fn typed() -> Vec<&'static str> {
    let (now, typed) = (LANGUAGE.load(Ordering::Relaxed), TYPED.load(Ordering::Relaxed));
    LOCALES.iter().enumerate().filter(|(i, _)| *i == SOURCE || *i == now || typed >> i & 1 == 1).map(|(_, l)| l.code).collect()
}
/// The same as their words.
pub fn words() -> Vec<&'static Words> {
    typed().into_iter().filter_map(find).map(Locale::words).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_name_of_a_language_in_windows() {
        let some = [
            ("zh-CN", "zh-cn"),
            ("zh-Hans-SG", "zh-cn"),
            ("zh-TW", "zh-tw"),
            ("zh-HK", "zh-tw"),
            ("zh-Hant-MO", "zh-tw"),
            ("pt-BR", "pt"),
            ("pt-PT", "pt"),
            ("es-MX", "es"),
            ("de-AT", "de"),
            ("ja-JP", "ja"),
            ("ru-RU", "ru"),
            ("vi-VN", "vi"),
            ("PL_pl", "pl"),
        ];
        for (name, code) in some {
            assert_eq!(detect(name), Some(code), "{name}");
        }
        assert_eq!(["sv-SE", "plt-MG", ""].map(detect), [None; 3]);
    }
    #[test]
    fn every_language_has_its_words() {
        assert_eq!(LOCALES[SOURCE].code, "en");
        let codes: HashSet<_> = LOCALES.iter().map(|l| l.code).collect();
        assert_eq!(codes.len(), LOCALES.len(), "a code is used twice");
        let mut tags = HashSet::new();
        for l in &LOCALES {
            assert!(l.head().tags.iter().all(|t| tags.insert(t)), "{}: a tag is used twice", l.code);
            assert_eq!(lines(l.source).count(), l.source.lines().count(), "{}: a line that is not read", l.code);
            let w = l.words();
            assert!(w.days.len() == 7 && w.days.iter().chain([&w.today, &w.tomorrow, &w.hours, &w.minutes, &w.seconds, &w.timer]).all(|p| !p.is_empty()), "{}: @add_", l.code);
            assert!(w.short.iter().all(|s| w.days.iter().any(|d| d.contains(s))) && w.at.iter().all(|a| w.joiners.contains(a)), "{}: @add_short or @add_at", l.code);
            assert!(w.months.is_empty() || w.months.len() == 12, "{}: @add_months", l.code);
        }
    }
    #[test]
    fn every_line_and_every_group_means_something() {
        for l in &LOCALES {
            for (key, value) in lines(l.source).filter(|l| l.0 != "tags") {
                let name = key.strip_prefix("add_").unwrap_or_else(|| panic!("{}: @{key}", l.code));
                let mut w = Words::default();
                assert!(w.set(name, value), "{}: no such line: @{key}", l.code);
                let said = value.split('|').count();
                let read = [w.spans.len(), w.parts.len(), w.meals.len(), w.clocks.len(), w.lengths.len(), w.units.len()].into_iter().max().unwrap_or(0);
                assert!(read == 0 && !value.contains(": ") || read == said, "{}: a group of @{key} that is not read", l.code);
                assert_eq!(value.to_lowercase(), value, "{}: @{key} is compared in small letters", l.code);
            }
        }
    }
    #[test]
    fn english_the_language_on_the_screen_and_the_keyboards_count() {
        // The only test that changes them: they are one for the whole program.
        set_language("vi");
        set_typed(&["de-DE".into(), "sv-SE".into()]);
        assert_eq!((words().len(), typed()), (3, vec!["en", "de", "vi"]));
        set_language("klingon");
        set_typed(&[]);
        assert_eq!((words().len(), typed()), (1, vec!["en"]));
    }
    #[test]
    fn vietnamese_letters_lose_and_get_their_marks() {
        assert_eq!(without_marks("Họp nhóm lúc 3 giờ chiều mai, ở Đà Nẵng"), "hop nhom luc 3 gio chieu mai, o da nang");
        assert!(has_marks("chiều") && !has_marks("chieu 3h"));
        assert!(is_vietnamese("họp") && is_vietnamese("ĐI") && !is_vietnamese("déjeuner à Lyon") && !is_vietnamese("hop"));
        // As some keyboards type it: a letter, then its marks, in either order.
        assert_eq!(composed("chie\u{302}\u{300}u"), "chiều");
        assert_eq!(composed("ho\u{323}p thu\u{31b}\u{301} Ba\u{309}y"), "họp thứ Bảy");
        assert_eq!(composed("A\u{323}\u{302}n"), "Ận");
        assert_eq!(composed("x\u{301} đã xong"), "x\u{301} đã xong", "nothing to put it on");
        assert_eq!(composed("déjeuner"), "déjeuner");
    }
    #[test]
    fn a_word_that_lost_its_marks_is_found_again_where_only_one_can_be_meant() {
        let vi = find("vi").unwrap().words();
        for (typed, meant) in [("chieu", "chiều"), ("phut", "phút"), ("vao", "vào"), ("tuan", "tuần"), ("gio", "giờ")] {
            assert_eq!(vi.restored(typed), Some(meant), "{typed}");
        }
        // Words of their own, or several could be meant.
        for typed in ["mai", "sang", "ngay", "thu", "nam", "sau", "xyz"] {
            assert_eq!(vi.restored(typed), None, "{typed}");
        }
        assert!(vi.bare().tomorrow.contains(&"ngay mai") && vi.bare().after_tomorrow.contains(&"ngay mot"));
        assert!(!vi.bare().after_tomorrow.contains(&"mot"), "that is one");
    }
}
