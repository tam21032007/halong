//! The time as it is written everywhere, and when it is written next. With 24
//! or 12 hours, as chosen in Settings or in Windows; the names of days come from
//! `calendar::dates`.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{DATE_LONGDATE, DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx, TIME_FORMAT_FLAGS, TIME_NOSECONDS, TIME_NOTIMEMARKER};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{HSTRING, PCWSTR};

use crate::calendar::dates;
use crate::config::{ClockDate, General, Hours};

const MINUTE_MS: u32 = 60_000;

/// Milliseconds from `sec:ms` past the minute to the next minute (1..=60000).
pub fn ms_to_next_minute(sec: u16, ms: u16) -> u32 {
    let into = u32::from(sec.min(59)) * 1_000 + u32::from(ms.min(999));
    MINUTE_MS - into
}

/// Milliseconds until the clock next changes.
pub fn delay_now() -> u32 {
    let t = unsafe { GetLocalTime() };
    ms_to_next_minute(t.wSecond, t.wMilliseconds)
}

/// `[general] clock`.
static HOURS: AtomicU8 = AtomicU8::new(0);

/// The clock and the week are as the settings say from now on.
pub fn follow(g: &General) {
    HOURS.store(g.clock as u8, Ordering::Relaxed);
    dates::set_week(g.week);
}

/// (time, date) in the user's own formats, e.g. ("8:45 PM", "12/6/2026").
pub fn clock_text() -> (String, String) {
    (time_text(TIME_NOSECONDS), date_text())
}

/// The narrow bar's clock, as Windows shows it there: ("8:45", "12/6").
pub fn clock_text_short() -> (String, String) {
    let year = unsafe { GetLocalTime() }.wYear;
    (time_text(TIME_NOSECONDS | TIME_NOTIMEMARKER), strip_year(&date_text(), year))
}

/// The clock of islands, which has the two side by side: ("8:45 PM", "Sun 6").
pub fn clock_text_words() -> (String, String) {
    let order = match dates::names_language().as_str() {
        "zh" | "ja" => "d'日' ddd",
        "ko" => "d'일' ddd",
        _ => "ddd d",
    };
    (time_text(TIME_NOSECONDS), dates::written(None, order))
}

/// A time of day (minutes from midnight) in the user's format.
pub fn time_of(minute: u16) -> String {
    let t = SYSTEMTIME { wHour: minute / 60 % 24, wMinute: minute % 60, ..Default::default() };
    time_in(HOURS.load(Ordering::Relaxed), Some(&t), TIME_NOSECONDS)
}

fn time_text(flags: TIME_FORMAT_FLAGS) -> String {
    time_in(HOURS.load(Ordering::Relaxed), None, flags)
}

/// The time `t`, or now, written with so many hours.
fn time_in(hours: u8, t: Option<&SYSTEMTIME>, flags: TIME_FORMAT_FLAGS) -> String {
    let marked = flags.0 & TIME_NOTIMEMARKER.0 == 0;
    let picture = match hours {
        h if h == Hours::H24 as u8 => Some("HH:mm"),
        h if h == Hours::H12 as u8 => Some(if marked { "h:mm tt" } else { "h:mm" }),
        _ => None,
    }
    .map(HSTRING::from);
    // A null locale name is LOCALE_NAME_USER_DEFAULT, and a null picture its own.
    let locale = picture.as_ref().and(dates::names_of()).map(HSTRING::from);
    let null = |s: &Option<HSTRING>| s.as_ref().map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr()));
    let flags = if picture.is_some() { TIME_FORMAT_FLAGS(0) } else { flags };
    let mut buf = [0u16; 64];
    let n = unsafe { GetTimeFormatEx(null(&locale), flags, t.map(std::ptr::from_ref), null(&picture), Some(&mut buf)) };
    wide_to_string(&buf, n)
}

/// Today in figures, as the user's regional format has it.
fn date_text() -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, None, PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    wide_to_string(&buf, n)
}

/// Today as the closed island's clock shows it ("Mon 7 Dec"); empty when
/// only the time is wanted.
pub fn day_text(style: ClockDate) -> String {
    match style {
        ClockDate::None => String::new(),
        ClockDate::Weekday => dates::written(None, "ddd"),
        ClockDate::Day => dates::written(None, day_order(&dates::names_language())),
        ClockDate::Short => date_text(),
        ClockDate::Iso => dates::written(None, "yyyy-MM-dd"),
    }
}

/// The weekday, day and month in the order a language writes them.
fn day_order(language: &str) -> &'static str {
    match language {
        "zh" | "ja" => "M'月'd'日' ddd",
        "ko" => "M'월' d'일' ddd",
        // "T3, 29/12"
        "vi" => "ddd, d/M",
        _ => "ddd d MMM",
    }
}

/// Today with all of it ("Monday, December 7, 2026"), for the clock's tip.
pub fn long_date() -> String {
    let mut buf = [0u16; 128];
    let locale = dates::names_of().map(HSTRING::from);
    let of = locale.as_ref().map_or(PCWSTR::null(), |l| PCWSTR(l.as_ptr()));
    let n = unsafe { GetDateFormatEx(of, DATE_LONGDATE, None, PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
    wide_to_string(&buf, n)
}

/// A short date without its year (four digits, or two), wherever the
/// user's format puts it, and without the separator next to it.
pub fn strip_year(date: &str, year: u16) -> String {
    let not_part = |c: char| !c.is_alphanumeric();
    for y in [year.to_string(), format!("{:02}", year % 100)] {
        if let Some(rest) = date.strip_suffix(y.as_str()) {
            return rest.trim_end_matches(not_part).to_string();
        }
        if let Some(rest) = date.strip_prefix(y.as_str()) {
            return rest.trim_start_matches(not_part).to_string();
        }
    }
    date.to_string()
}

/// The text GetTimeFormatEx/GetDateFormatEx wrote (`n` counts the trailing nul).
fn wide_to_string(buf: &[u16], n: i32) -> String {
    let len = usize::try_from(n).unwrap_or(0).saturating_sub(1).min(buf.len());
    dates::composed(&buf[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_minute_delay_counts_to_the_top_of_the_minute() {
        assert_eq!(ms_to_next_minute(15, 250), 44_750);
        assert_eq!(ms_to_next_minute(59, 999), 1);
        assert_eq!(ms_to_next_minute(0, 0), 60_000);
    }

    #[test]
    fn the_islands_day_follows_the_chosen_format() {
        assert_eq!(day_text(ClockDate::None), "", "only the time");
        assert_eq!(day_text(ClockDate::Short), date_text());
        let iso = day_text(ClockDate::Iso);
        assert!(iso.len() == 10 && iso.chars().filter(|c| *c == '-').count() == 2, "{iso}");
        let (weekday, day) = (day_text(ClockDate::Weekday), day_text(ClockDate::Day));
        // Chinese, Japanese and Korean write the weekday last.
        assert!(!weekday.is_empty() && day.contains(&weekday) && day.len() > weekday.len(), "{weekday} / {day}");
    }

    #[test]
    fn the_islands_clock_has_the_weekday_and_the_day_but_no_month() {
        let (time, day) = clock_text_words();
        assert_eq!(time, clock_text().0);
        let weekday = day_text(ClockDate::Weekday);
        assert!(day.contains(&weekday) && day.len() > weekday.len() && day.chars().count() <= weekday.chars().count() + 4, "{day}");
    }

    #[test]
    fn the_month_comes_first_where_it_is_written_so() {
        assert!(day_order("zh").starts_with("M'月'") && day_order("ja") == day_order("zh") && day_order("ko").starts_with("M'월'"));
        assert_eq!((day_order("en"), day_order("de"), day_order("vi")), ("ddd d MMM", "ddd d MMM", "ddd, d/M"));
    }

    #[test]
    fn a_day_has_24_hours_or_twice_12_as_chosen() {
        let at = |h, m| SYSTEMTIME { wHour: h, wMinute: m, ..Default::default() };
        let in_24 = |h, m| time_in(Hours::H24 as u8, Some(&at(h, m)), TIME_NOSECONDS);
        assert_eq!((in_24(8, 5), in_24(20, 45), in_24(0, 0)), ("08:05".into(), "20:45".into(), "00:00".into()));
        let in_12 = |h, m| time_in(Hours::H12 as u8, Some(&at(h, m)), TIME_NOSECONDS);
        let (evening, night) = (in_12(20, 45), in_12(0, 5));
        assert!(evening.starts_with("8:45 ") && evening.len() > 5 && night.starts_with("12:05 "), "{evening} {night}");
        // The narrow dock has no room for the half of the day.
        assert_eq!(time_in(Hours::H12 as u8, Some(&at(20, 45)), TIME_NOSECONDS | TIME_NOTIMEMARKER), "8:45");
        assert!(!time_in(Hours::Auto as u8, Some(&at(20, 45)), TIME_NOSECONDS).is_empty());
    }

    #[test]
    fn short_date_drops_the_year_in_any_order() {
        assert_eq!(strip_year("12/6/2026", 2026), "12/6");
        assert_eq!(strip_year("06-12-2026", 2026), "06-12");
        assert_eq!(strip_year("2026-12-06", 2026), "12-06");
        assert_eq!(strip_year("6.12.26", 2026), "6.12");
    }
}
