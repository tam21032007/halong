//! How one is greeted, on the closed island and on Home: by the time of day and
//! by name, with the day written out.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::RefCell;

use windows::Win32::Globalization::{DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::core::{HSTRING, PCWSTR, w};

use crate::calendar::dates::Month;
use crate::events::{AppEvent, EventSender};
use crate::i18n::{self, Lang, tr};
use crate::taskbar::clock::strip_year;
use crate::taskbar::launcher::account;

thread_local! {
    /// The account's name, once it was read.
    static ACCOUNT: RefCell<String> = const { RefCell::new(String::new()) };
    /// `[general] name`.
    static CHOSEN: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The settings say what somebody wants to be called; "" = by the account's name.
pub fn follow(name: &str) {
    CHOSEN.with_borrow_mut(|n| {
        if n != name {
            *n = name.to_string();
        }
    });
}

/// Asks Windows whose PC this is. It can take a moment, and the answer comes as
/// `AppEvent::Named`.
pub fn ask(tx: EventSender) {
    crate::net::spawn("whose", move || tx.send(AppEvent::Named(account::name())));
}

/// The answer; whether it is another.
pub fn named(name: String) -> bool {
    ACCOUNT.with_borrow_mut(|n| std::mem::replace(n, name.clone()) != name)
}

/// Morning from 5 on, afternoon from 12, evening from 18, night from 23.
fn hello(hour: u16) -> &'static str {
    match hour {
        5..=11 => k!("Good morning"),
        12..=17 => k!("Good afternoon"),
        18..=22 => k!("Good evening"),
        _ => k!("Good night"),
    }
}

/// What somebody is called by: the first word of their name, where the last one
/// is their own (Vietnamese) that one, and all of it where names aren't taken
/// apart. `chosen` (`[general] name`) is taken as it is.
fn called(chosen: &str, account: &str, lang: Lang) -> String {
    let chosen = chosen.trim();
    if !chosen.is_empty() {
        return chosen.into();
    }
    let mut words = account.split_whitespace();
    let word = match lang {
        Lang::ZhCn | Lang::ZhTw | Lang::Ja | Lang::Ko => return account.trim().into(),
        Lang::Vi => words.next_back(),
        _ => words.next(),
    };
    word.unwrap_or_default().into()
}

fn said(hour: u16, name: &str) -> String {
    let hello = tr(hello(hour));
    if name.is_empty() { hello.into() } else { format!("{hello}, {name}") }
}

/// "Good afternoon, Ada".
pub fn greeting() -> String {
    let hour = unsafe { GetLocalTime() }.wHour;
    let name = CHOSEN.with_borrow(|chosen| ACCOUNT.with_borrow(|account| called(chosen, account, i18n::current())));
    said(hour, &name)
}

/// Today, written out in the language of everything else, without the year.
pub fn today() -> String {
    let mut buf = [0u16; 128];
    let locale = HSTRING::from(i18n::current().locale());
    // Windows leaves the weekday out in Vietnamese, and writes the month as a word.
    let own = (i18n::current() == Lang::Vi).then_some(w!("dddd, d 'tháng' M"));
    let (kind, picture) = own.map_or((DATE_LONGDATE, PCWSTR::null()), |p| (ENUM_DATE_FORMATS_FLAGS(0), p));
    let n = unsafe { GetDateFormatEx(&locale, kind, None, picture, Some(&mut buf), PCWSTR::null()) };
    let date = String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())]);
    capital(&strip_year(&date, unsafe { GetLocalTime() }.wYear))
}

/// "May 2026", as a heading.
pub fn month_name(m: Month) -> String {
    heading(&m.first().text("MMMM yyyy"), m)
}

/// Vietnamese months are numbers, which Windows writes as words ("Tháng Mười Hai"),
/// and the marks of those as letters of their own.
fn heading(written: &str, m: Month) -> String {
    let small = written.to_lowercase();
    if ["th\u{e1}ng ", "tha\u{301}ng "].iter().any(|t| small.starts_with(t)) { format!("Tháng {}, {}", m.month, m.year) } else { capital(written) }
}

/// Some languages write the names of days small, and a line begins with one.
pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_is_greeted_by_the_time_of_day() {
        assert_eq!([4, 5, 11, 12, 17, 18, 22, 23].map(hello), ["Good night", "Good morning", "Good morning", "Good afternoon", "Good afternoon", "Good evening", "Good evening", "Good night"]);
        assert_eq!((said(14, "Ada"), said(14, "")), ("Good afternoon, Ada".into(), "Good afternoon".into()));
    }

    #[test]
    fn somebody_is_called_by_their_own_name() {
        assert_eq!(called("", "Ada King Lovelace", Lang::En), "Ada");
        assert_eq!(called("", "Tr\u{1ea7}n Th\u{1ecb} Lan", Lang::Vi), "Lan");
        assert_eq!(called("", "\u{5c71}\u{7530} \u{592a}\u{90ce}", Lang::Ja), "\u{5c71}\u{7530} \u{592a}\u{90ce}");
        assert_eq!(called(" Countess Ada ", "Ada King", Lang::En), "Countess Ada", "as it was chosen");
        assert_eq!(called("", "", Lang::En), "");
        let m = Month { year: 2026, month: 12 };
        assert_eq!((heading("décembre 2026", m), heading("Tha\u{301}ng Mười Hai 2026", m)), ("Décembre 2026".into(), "Tháng 12, 2026".into()));
        assert_eq!(heading("Tháng Mười Hai 2026", m), "Tháng 12, 2026");
        assert_eq!((capital("mardi 29"), capital("")), ("Mardi 29".into(), String::new()));
    }
}
