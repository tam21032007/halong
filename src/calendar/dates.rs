//! Date sums for the calendar (Gregorian, pure), and how dates are written: the
//! names of days and months, and the day a week begins with. All that shows a day
//! or a week goes through here, all that shows a time through `taskbar::clock`.
//!
//! They are as Windows writes them for this user. Somebody who has chosen a
//! language in Settings gets the names in that one, and in the order it has them.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::config::WeekStart;
use crate::i18n::{self, Lang, tr, trf};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx, GetLocaleInfoEx, GetUserDefaultLocaleName, LOCALE_IFIRSTDAYOFWEEK, NormalizationC, NormalizeString};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows::core::{HSTRING, PCWSTR};

/// Cells in the month grid: six weeks always hold a month.
pub const CELLS: usize = 42;
/// Windows' date functions know the years 1601..=30827; far fewer will do.
const YEARS: std::ops::RangeInclusive<i32> = 1700..=2500;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    /// 1..=12
    pub month: u8,
    pub day: u8,
}

impl Day {
    pub fn today() -> Day {
        let t = unsafe { GetLocalTime() };
        Day { year: t.wYear.into(), month: t.wMonth as u8, day: t.wDay as u8 }
    }

    /// The local day of a file's time (100 ns since 1601, UTC).
    pub fn of_file_time(t: u64) -> Option<Day> {
        let ft = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        unsafe {
            FileTimeToSystemTime(&ft, &mut utc).ok()?;
            SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).ok()?;
        }
        Some(Day { year: local.wYear.into(), month: local.wMonth as u8, day: local.wDay as u8 })
    }

    /// Days since 1 January 1970.
    pub fn number(self) -> i64 {
        // Years counted from March put the leap day last.
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = (i64::from(self.month) + 9) % 12;
        let doy = (153 * m + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    pub fn from_number(n: i64) -> Day {
        let z = n + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Day { year: (yoe + era * 400 + i64::from(month <= 2)) as i32, month: month as u8, day: (doy - (153 * mp + 2) / 5 + 1) as u8 }
    }

    /// 0 = Monday .. 6 = Sunday.
    pub fn weekday(self) -> u8 {
        (self.number() + 3).rem_euclid(7) as u8
    }

    /// The ISO week number (1..=53): the week of this week's Thursday.
    pub fn week(self) -> u8 {
        let thursday = self.number() - i64::from(self.weekday()) + 3;
        let first = Day { year: Day::from_number(thursday).year, month: 1, day: 1 };
        ((thursday - first.number()) / 7 + 1) as u8
    }

    /// By a Windows date picture (`dddd`, `MMMM yyyy`), in the language and the
    /// order of the user.
    pub fn text(self, picture: &str) -> String {
        let t = SYSTEMTIME { wYear: self.year as u16, wMonth: self.month.into(), wDay: self.day.into(), ..Default::default() };
        written(Some(&t), picture)
    }
}

/// A month on show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Month {
    pub year: i32,
    pub month: u8,
}

impl Month {
    pub fn of(d: Day) -> Month {
        Month { year: d.year, month: d.month }
    }

    /// `by` months later (earlier when negative), within sensible years.
    pub fn moved(self, by: i32) -> Month {
        let n = self.year * 12 + i32::from(self.month) - 1 + by;
        let to = Month { year: n.div_euclid(12), month: n.rem_euclid(12) as u8 + 1 };
        if YEARS.contains(&to.year) { to } else { self }
    }

    pub fn first(self) -> Day {
        Day { year: self.year, month: self.month, day: 1 }
    }

    /// Six weeks around the month, from its first week's first day;
    /// `week_starts` is 0 for Monday .. 6 for Sunday.
    pub fn grid(self, week_starts: u8) -> [Day; CELLS] {
        let first = self.first();
        let lead = (first.weekday() + 7 - week_starts % 7) % 7;
        let start = first.number() - i64::from(lead);
        std::array::from_fn(|i| Day::from_number(start + i as i64))
    }
}

/// How far `d` is from `today`, in words.
pub fn distance(d: Day, today: Day) -> String {
    match d.number() - today.number() {
        0 => tr("Today").into(),
        1 => tr("Tomorrow").into(),
        -1 => tr("Yesterday").into(),
        n if n > 0 => trf("In {} days", &[&n]),
        n => trf("{} days ago", &[&-n]),
    }
}

/// `[general] week`.
static WEEK: AtomicU8 = AtomicU8::new(0);

pub fn set_week(w: WeekStart) {
    WEEK.store(w as u8, Ordering::Relaxed);
}

/// The first day of the week: 0 = Monday .. 6 = Sunday.
pub fn week_start() -> u8 {
    starts(WEEK.load(Ordering::Relaxed), of_windows)
}

fn starts(chosen: u8, windows: impl FnOnce() -> u8) -> u8 {
    match chosen {
        c if c == WeekStart::Monday as u8 => 0,
        c if c == WeekStart::Sunday as u8 => 6,
        _ => windows(),
    }
}

/// Where Windows says one lives.
fn of_windows() -> u8 {
    let mut buf = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IFIRSTDAYOFWEEK, Some(&mut buf)) };
    let digit = if n > 1 { char::from_u32(buf[0].into()).and_then(|c| c.to_digit(10)) } else { None };
    digit.filter(|d| *d < 7).unwrap_or(0) as u8
}

/// The user's regional format ("vi-VN").
fn user_locale() -> String {
    let mut buf = [0u16; 85];
    let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
    String::from_utf16_lossy(&buf[..usize::try_from(n).unwrap_or(0).saturating_sub(1).min(buf.len())])
}

/// Whose names days and months have; `None`: as the user's regional format has
/// them, with all that was changed there.
pub fn names_of() -> Option<&'static str> {
    names_in(i18n::current(), i18n::is_chosen(), &user_locale())
}

fn names_in(lang: Lang, chosen: bool, user: &str) -> Option<&'static str> {
    // English in Britain stays that of Britain.
    (chosen && i18n::from_locale(user) != Some(lang)).then(|| lang.locale())
}

/// The language days and months are written in ("vi").
pub fn names_language() -> String {
    let locale = names_of().map_or_else(user_locale, str::to_string);
    locale.split('-').next().unwrap_or_default().to_ascii_lowercase()
}

/// `day`, or today, after `picture`.
pub fn written(day: Option<&SYSTEMTIME>, picture: &str) -> String {
    written_in(names_of(), day, &order(picture, &names_language()))
}

/// The same for these names, with nothing put in another order.
fn written_in(names: Option<&str>, day: Option<&SYSTEMTIME>, picture: &str) -> String {
    let mut buf = [0u16; 128];
    let locale = names.map(HSTRING::from);
    let of = locale.as_ref().map_or(PCWSTR::null(), |l| PCWSTR(l.as_ptr()));
    let n = unsafe { GetDateFormatEx(of, ENUM_DATE_FORMATS_FLAGS(0), day.map(std::ptr::from_ref), &HSTRING::from(picture), Some(&mut buf), PCWSTR::null()) };
    composed(&buf[..usize::try_from(n).unwrap_or(0).saturating_sub(1).min(buf.len())])
}

/// Windows writes "Thứ" with its accent as a letter of its own behind it: here it
/// is one letter, as everywhere else.
pub fn composed(text: &[u16]) -> String {
    let mut out = [0u16; 160];
    let n = if text.iter().any(|c| (0x300..0x370).contains(c)) { unsafe { NormalizeString(NormalizationC, text, Some(&mut out)) } } else { 0 };
    match usize::try_from(n) {
        Ok(n @ 1..) => String::from_utf16_lossy(&out[..n.min(out.len())]),
        _ => String::from_utf16_lossy(text),
    }
}

/// The parts of a picture in the order a language writes them. Pictures are made
/// for English here ("dddd d MMMM yyyy"); in Vietnamese months are numbers, and
/// Chinese, Japanese and Korean begin with the year and end with the weekday.
fn order(picture: &str, language: &str) -> String {
    let signs = match language {
        "vi" => {
            let months = picture.replace("MMMM", "'tháng' M").replace("MMM", "'thg' M");
            // At the beginning it is a heading, and comes with a capital letter.
            let headed = months.strip_prefix("'t").map(|rest| format!("'T{rest}")).unwrap_or(months);
            return headed.replace("M yyyy", "M, yyyy");
        }
        "zh" | "ja" => ["'年'", "'月'", "'日'"],
        "ko" => ["'년' ", "'월' ", "'일'"],
        _ => return picture.into(),
    };
    let parts: Vec<&str> = picture.split(' ').collect();
    let known = |p: &&str| matches!(*p, "d" | "dd" | "ddd" | "dddd" | "MMM" | "MMMM" | "yyyy");
    if parts.len() < 2 || !parts.iter().all(known) {
        return picture.into();
    }
    let has = |all: &[&str]| parts.iter().any(|p| all.contains(p));
    let mut out = String::new();
    for (all, short, sign) in [(["yyyy", "yyyy"], "yyyy", signs[0]), (["MMM", "MMMM"], "M", signs[1]), (["d", "dd"], "d", signs[2])] {
        if has(&all) {
            out += short;
            out += sign;
        }
    }
    let out = out.trim_end().to_string();
    match parts.iter().find(|p| matches!(**p, "ddd" | "dddd")) {
        Some(day) => format!("{out} {day}"),
        None => out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(year: i32, month: u8, day: u8) -> Day {
        Day { year, month, day }
    }

    #[test]
    fn days_count_there_and_back_over_centuries() {
        assert_eq!(d(1970, 1, 1).number(), 0);
        assert_eq!(d(2026, 12, 7).number(), 20_794);
        let (from, to) = (d(1799, 12, 25).number(), d(2101, 1, 5).number());
        let mut before = Day::from_number(from - 1);
        for n in from..to {
            let day = Day::from_number(n);
            assert_eq!(day.number(), n);
            assert!(day > before, "{before:?} then {day:?}");
            before = day;
        }
    }

    #[test]
    fn weekdays_and_weeks_match_known_dates() {
        assert_eq!(d(2026, 12, 7).weekday(), 0); // a Monday
        assert_eq!(d(2000, 2, 29).weekday(), 1); // a Tuesday
        assert_eq!(d(2026, 12, 7).week(), 50);
        // The first days of a year can belong to the old year's last week.
        assert_eq!(d(2027, 1, 1).week(), 53);
        assert_eq!(d(2024, 12, 30).week(), 1);
    }

    #[test]
    fn the_grid_holds_the_whole_month_from_the_right_weekday() {
        let dec = Month { year: 2026, month: 12 };
        let monday = dec.grid(0);
        assert_eq!((monday[0], monday[1]), (d(2026, 11, 30), d(2026, 12, 1)));
        assert_eq!(dec.grid(6)[0], d(2026, 11, 29));
        for start in 0..7 {
            for m in 0..240 {
                let month = Month { year: 2020, month: 1 }.moved(m);
                let g = month.grid(start);
                assert_eq!(g[0].weekday(), start);
                assert!(g[..7].contains(&month.first()) && g.contains(&Day::from_number(month.moved(1).first().number() - 1)));
            }
        }
    }

    #[test]
    fn months_roll_over_the_year_and_stop_at_the_ends() {
        assert_eq!(Month { year: 2026, month: 12 }.moved(1), Month { year: 2027, month: 1 });
        assert_eq!(Month { year: 2026, month: 1 }.moved(-1), Month { year: 2025, month: 12 });
        let last = Month { year: 2500, month: 12 };
        assert_eq!(last.moved(1), last);
    }

    /// All days and months of a year, as somebody reads them who has chosen `lang`
    /// on a PC whose regional format is that of the United States.
    fn a_year_in(lang: Lang, picture: &str) -> Vec<String> {
        let names = names_in(lang, true, "en-US");
        let language = names.unwrap_or("en-US").split('-').next().unwrap().to_ascii_lowercase();
        (0..365)
            .map(|n| {
                let d = Day::from_number(d(2026, 1, 1).number() + n);
                let t = SYSTEMTIME { wYear: 2026, wMonth: d.month.into(), wDay: d.day.into(), ..Default::default() };
                written_in(names, Some(&t), &order(picture, &language))
            })
            .collect()
    }

    #[test]
    fn no_english_day_or_month_stands_in_vietnamese() {
        const ENGLISH: [&str; 19] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun", "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        for picture in ["ddd", "dddd", "MMM", "MMMM yyyy", "dddd d MMMM", "ddd d MMM yyyy", "ddd, d/M"] {
            for day in a_year_in(Lang::Vi, picture) {
                assert!(!day.is_empty() && !ENGLISH.iter().any(|e| day.contains(e)), "{picture}: {day}");
                assert!(!day.chars().any(|c| ('\u{300}'..='\u{36F}').contains(&c)), "{picture}: {day:?} in pieces");
            }
        }
        let on = |picture: &str| a_year_in(Lang::Vi, picture)[d(2026, 12, 29).number() as usize - d(2026, 1, 1).number() as usize].clone();
        assert_eq!((on("MMMM yyyy"), on("dddd d MMMM")), ("Tháng 12, 2026".to_string(), "Thứ Ba 29 tháng 12".to_string()));
        assert_eq!(on("d MMM yyyy"), "29 thg 12, 2026");
    }

    #[test]
    fn a_chosen_language_has_its_own_names_and_the_same_one_stays_as_it_was_set_up() {
        assert_eq!(names_in(Lang::Vi, true, "en-US"), Some("vi-VN"));
        assert_eq!((names_in(Lang::Vi, true, "vi-VN"), names_in(Lang::En, true, "en-GB")), (None, None));
        assert_eq!(names_in(Lang::En, false, "nl-NL"), None, "nobody has chosen English");
    }

    #[test]
    fn the_year_comes_first_and_the_weekday_last_where_it_is_written_so() {
        assert_eq!((order("dddd d MMMM", "zh"), order("MMMM yyyy", "ja")), ("M'月'd'日' dddd".into(), "yyyy'年'M'月'".into()));
        assert_eq!(order("ddd d MMM yyyy", "ko"), "yyyy'년' M'월' d'일' ddd");
        for language in ["de", "en", "ru"] {
            assert_eq!(order("dddd d MMMM", language), "dddd d MMMM");
        }
        assert_eq!((order("dddd", "zh"), order("ddd, d/M", "vi")), ("dddd".into(), "ddd, d/M".into()));
    }

    #[test]
    fn a_week_begins_as_chosen_or_as_windows_says() {
        let windows = || 5;
        assert_eq!([WeekStart::Monday, WeekStart::Sunday, WeekStart::Auto].map(|w| starts(w as u8, windows)), [0, 6, 5]);
    }

    #[test]
    fn distances_read_naturally() {
        let t = d(2026, 12, 7);
        assert_eq!(distance(t, t), "Today");
        assert_eq!(distance(d(2026, 12, 8), t), "Tomorrow");
        assert_eq!(distance(d(2026, 12, 6), t), "Yesterday");
        assert_eq!(distance(d(2026, 12, 25), t), "In 18 days");
        assert_eq!(distance(d(2026, 11, 7), t), "30 days ago");
    }
}
