//! What somebody does on GitHub: the public calendar of contributions on their
//! page. No account and no key; asked only while its page of the Widgets tab
//! is looked at, once a name was typed there. The name is all that is sent.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::HashMap;

use smooth_core::date::Date;

use crate::events::{AppEvent, EventSender};
use crate::log;
use crate::net::Net;

/// One day of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contributions {
    pub date: Date,
    /// How dark GitHub paints it, 0 to 4.
    pub level: u8,
    pub count: u32,
}

/// The last year, the oldest day first.
pub type Activity = Vec<Contributions>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    NoSuchUser,
    Offline,
}

/// The page is about 500 KB for somebody who does much.
const MOST_BYTES: u32 = 4 * 1024 * 1024;
/// The longest name GitHub gives.
const MOST_NAME: usize = 39;

/// The name in what was typed, a pasted address of the page included. `None`
/// when no name looks like this.
pub fn name_in(typed: &str) -> Option<String> {
    let name = typed.trim().trim_end_matches('/').rsplit(['/', '@']).next()?.trim();
    let fits = !name.is_empty() && name.len() <= MOST_NAME && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && !name.starts_with('-');
    fits.then(|| name.to_string())
}

pub fn profile(user: &str) -> String {
    format!("https://github.com/{user}")
}

/// The days in the public calendar of a page, the oldest first.
fn contributions(html: &str) -> Activity {
    let attr = |tag: &str, key: &str| -> Option<String> {
        let from = tag.find(&format!("{key}=\""))? + key.len() + 2;
        Some(tag.get(from..)?.split('"').next()?.to_string())
    };
    // How many there were stands in the little texts beside it.
    let mut counts = HashMap::new();
    for t in html.split("<tool-tip").skip(1) {
        let mut parts = t.split('>');
        let (Some(id), Some(text)) = (parts.next().and_then(|tag| attr(tag, "for")), parts.next()) else { continue };
        let n = text.trim_start().split(' ').next().unwrap_or_default().replace(',', "").parse::<u32>().unwrap_or(0);
        counts.insert(id, n);
    }
    let day = |t: &str| {
        let tag = t.split('>').next()?;
        let date = Date::parse(&attr(tag, "data-date")?)?;
        let count = attr(tag, "id").and_then(|id| counts.get(&id).copied()).unwrap_or(0);
        Some(Contributions { date, level: attr(tag, "data-level")?.parse::<u8>().ok()?.min(4), count })
    };
    let mut out: Activity = html.split("<td").skip(1).filter_map(day).collect();
    out.sort_by_key(|c| c.date);
    out.dedup_by_key(|c| c.date);
    out
}

/// How many there were in the last `days`, today included.
pub fn sum(all: &[Contributions], today: Date, days: i64) -> u64 {
    all.iter().filter(|c| c.date > today.add(-days) && c.date <= today).map(|c| u64::from(c.count)).sum()
}

/// How many days in a row up to now. Today doesn't break it until it is over.
pub fn streak(all: &[Contributions], today: Date) -> u64 {
    let on = |d: Date| all.iter().any(|c| c.date == d && c.count > 0);
    let from = i64::from(!on(today));
    (from..=all.len() as i64).take_while(|back| on(today.add(-back))).count() as u64
}

/// Where a day stands on the map: its week from the left and its row, when the
/// last of `weeks` columns is this week. `monday`: weeks begin then.
pub fn place(date: Date, today: Date, weeks: i64, monday: bool) -> Option<(i64, i64)> {
    let first = today.week_start(monday).add(-(weeks - 1) * 7);
    let n = date.days() - first.days();
    (n >= 0 && date <= today).then_some((n / 7, n % 7))
}

fn look_up(user: &str) -> windows::core::Result<Result<Activity, Trouble>> {
    let url = format!("https://github.com/users/{user}/contributions");
    let (number, page) = Net::new()?.answer(&url, MOST_BYTES)?;
    Ok(read(number, page.as_deref()))
}

/// What the answer's number and page say.
fn read(number: i32, page: Option<&[u8]>) -> Result<Activity, Trouble> {
    match page {
        Some(page) => Ok(contributions(&String::from_utf8_lossy(page))),
        None if number == 404 => Err(Trouble::NoSuchUser),
        // Asked too often, or it is GitHub that has trouble.
        None => Err(Trouble::Offline),
    }
}

/// Asks in the background; `AppEvent::GitHub` brings the answer.
pub fn fetch(user: String, tx: EventSender) {
    // Only what `name_in` lets through is ever put into the address. A test
    // never goes online.
    if cfg!(test) || name_in(&user).as_ref() != Some(&user) {
        return;
    }
    crate::net::spawn("github", move || {
        let answer = look_up(&user).unwrap_or_else(|e| {
            log::debug(&format!("GitHub failed: {:#010x}", e.code().0));
            Err(Trouble::Offline)
        });
        tx.send(AppEvent::GitHub { user, answer });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<td data-date="2026-12-24" id="d-0-1" data-level="3" role="x"></td><td data-date="2026-12-23" id="d-0-0" data-level="0"></td>
        <tool-tip id="t1" for="d-0-1" x>1,013 contributions on December 24th.</tool-tip><tool-tip for="d-0-0">No contributions on December 23rd.</tool-tip>"#;

    fn day(d: u8, count: u32) -> Contributions {
        Contributions { date: Date::new(2026, 12, d), level: count.min(4) as u8, count }
    }

    #[test]
    fn reads_the_calendar_of_a_page() {
        assert_eq!(contributions(PAGE), [Contributions { date: Date::new(2026, 12, 23), level: 0, count: 0 }, Contributions { date: Date::new(2026, 12, 24), level: 3, count: 1013 }]);
        // Another page, or a damaged one: nothing, and no fall.
        for page in ["", "<html>Sign in</html>", "<td data-date=\"2026-13-99\" data-level=\"1\">", "<td data-date=\"", "<td data-date=\"2026-12-24\" data-level=\"ż\">", "<tool-tip for=\"", "<td", "<tool-tip"] {
            assert_eq!(contributions(page), [], "{page}");
        }
        for cut in 0..PAGE.len() {
            if let Some(part) = PAGE.get(..cut) {
                contributions(part);
            }
        }
    }

    #[test]
    fn only_a_page_that_is_not_there_means_nobody() {
        assert_eq!(read(200, Some(PAGE.as_bytes())).map(|a| a.len()), Ok(2));
        assert_eq!([404, 429, 500, 200].map(|n| read(n, None).err()), [Some(Trouble::NoSuchUser), Some(Trouble::Offline), Some(Trouble::Offline), Some(Trouble::Offline)]);
    }

    #[test]
    fn a_name_or_the_address_of_its_page_can_be_typed() {
        for typed in ["octocat", " octocat ", "@octocat", "https://github.com/octocat", "github.com/octocat/"] {
            assert_eq!(name_in(typed).as_deref(), Some("octocat"), "{typed}");
        }
        for typed in ["", "  ", "two words", "a?b=c", "-x", "../..", "tên", &"x".repeat(40)] {
            assert_eq!(name_in(typed), None, "{typed}");
        }
        assert_eq!(profile("octocat"), "https://github.com/octocat");
    }

    #[test]
    fn a_streak_goes_on_until_today_is_over() {
        let today = Date::new(2026, 12, 24);
        let all = [day(18, 1), day(20, 2), day(21, 5), day(22, 1), day(23, 3), day(24, 0)];
        assert_eq!(streak(&all, today), 4);
        assert_eq!(streak(&all, today.add(1)), 0, "nothing on the 24th");
        let busy = [day(23, 3), day(24, 2)];
        assert_eq!((streak(&busy, today), streak(&[], today)), (2, 0));
        assert_eq!((sum(&all, today, 1), sum(&all, today, 7), sum(&busy, today, 1)), (0, 12, 2));
    }

    #[test]
    fn the_map_ends_with_this_week() {
        // A Thursday.
        let today = Date::new(2026, 12, 24);
        assert_eq!(place(today, today, 53, true), Some((52, 3)));
        assert_eq!(place(today, today, 53, false), Some((52, 4)));
        assert_eq!(place(today.add(1), today, 53, true), None, "not yet");
        assert_eq!(place(today.add(-3), today, 53, true), Some((52, 0)));
        assert_eq!(place(today.add(-4), today, 53, true), Some((51, 6)));
        assert_eq!(place(today.add(-400), today, 53, true), None);
    }
}
