//! Times in the languages whose words `smooth_core` keeps as lists ("họp nhóm 3h chiều mai", "Zahnarzt morgen um 15 Uhr"): the
//! language on the screen, and those there is a keyboard for on this PC. Chinese, Japanese and Korean (`glued`) and Turkish have
//! readers of their own, and English is read by `words`; where both understand something, the one that understood more counts.

use smooth_core::date::Date;
use smooth_core::quickadd;
use smooth_core::words::{self as lists, Locale, Words};
use windows::Win32::Globalization::{GetUserDefaultLocaleName, LCIDToLocaleName};
use windows::Win32::System::SystemServices::LOCALE_NAME_MAX_LENGTH;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayoutList, HKL};

use super::dates::Day;
use super::words::{Clock, DAY_MIN, Why, when};

/// Those with readers of their own.
const OTHERS: [&str; 5] = ["zh-cn", "zh-tw", "ja", "ko", "tr"];

/// What is left as the title, and when it is.
type Read = (String, Result<i64, Why>);

/// Looks which languages are typed on this PC. Called as a tab with a box opens: they hardly ever change, but they can.
pub fn look() {
    lists::set_language(lists::detect(crate::i18n::current().code()).unwrap_or("en"));
    lists::set_typed(&names());
}

/// The words of those languages, English first; none when there is only English.
pub(super) fn languages(text: &str) -> Vec<&'static Words> {
    let mut all: Vec<&str> = lists::typed().into_iter().filter(|c| !OTHERS.contains(c)).collect();
    // Many type it on an American PC, with a program that puts the marks on. Its letters say what it is.
    if lists::is_vietnamese(text) && !all.contains(&"vi") {
        all.push("vi");
    }
    if all.len() < 2 { Vec::new() } else { all.into_iter().filter_map(lists::find).map(Locale::words).collect() }
}

/// The languages of the keyboards, and the one Windows writes dates in: many type Vietnamese on an American keyboard.
fn names() -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH as usize];
    let mut add = |buf: &[u16], n: i32| {
        if n > 1 {
            out.push(String::from_utf16_lossy(&buf[..n as usize - 1]));
        }
    };
    unsafe {
        let n = GetUserDefaultLocaleName(&mut buf);
        add(&buf, n);
        let mut keyboards = vec![HKL::default(); GetKeyboardLayoutList(None).max(0) as usize];
        let n = GetKeyboardLayoutList(Some(&mut keyboards)).max(0) as usize;
        for k in keyboards.iter().take(n) {
            // Its low word is the language.
            let n = LCIDToLocaleName((k.0 as usize & 0xFFFF) as u32, Some(&mut buf), 0);
            add(&buf, n);
        }
    }
    out
}

/// What these languages say about `text`; `None` when nothing in it is a time to them.
fn read(text: &str, picked: Day, today: Day, now: i64, say: &[&'static Words]) -> Option<Read> {
    let f = quickadd::find(say, text, Date::new(today.year, today.month, today.day));
    if f.day.is_none() && f.minutes.is_none() && f.ahead.is_none() {
        return None;
    }
    let at = match f.ahead {
        Some(m) => Ok(now + m),
        None if f.day.is_some_and(|d| d.days() < today.number()) => Err(Why::Past),
        None => {
            let day = f.day.map(|d| (Day::from_number(d.days()), false));
            let start = today.number() * DAY_MIN;
            // "2h đêm" said after midnight is this night's, before it the next one's.
            let this_night = |m: i64| day.is_none() && m >= DAY_MIN && start + m - DAY_MIN > now;
            let time = f.minutes.map(|m| Clock { minute: if this_night(m) { m - DAY_MIN } else { m }, either: f.either });
            when(time, day, picked.max(today), today, now)
        }
    };
    Some((f.title, at))
}

/// What `text` says: read by the words of `say`, and by `english`, which is asked only when it may know better.
pub(super) fn either(text: &str, picked: Day, today: Day, now: i64, say: &[&'static Words], english: impl FnOnce() -> Result<(String, i64), Why>) -> Result<(String, i64), Why> {
    if say.is_empty() {
        return english();
    }
    let ours = read(text, picked, today, now, say);
    // In a Vietnamese text "may" sews and "sun" shrinks: no months and days of English. Letters that other languages have too
    // are Vietnamese where none of those is typed.
    let theirs = lists::is_vietnamese(text) || say.len() == 2 && lists::has_marks(text);
    if theirs && say.iter().any(|w| w.unmarked) {
        let (what, at) = ours.unwrap_or_else(|| (String::new(), Err(Why::NoTime)));
        return at.map(|at| (what, at));
    }
    let long = |what: &str| what.split_whitespace().count();
    match (ours, english()) {
        (None, english) => english,
        (Some((ours, Ok(at))), Ok(english)) => Ok(if long(&english.0) <= long(&ours) { english } else { (ours, at) }),
        (Some((ours, Ok(at))), Err(_)) => Ok((ours, at)),
        (Some((_, Err(_))), Ok(english)) => Ok(english),
        // It was understood, but is over.
        (Some((_, Err(ours))), Err(english)) => Err(if ours == Why::Past { ours } else { english }),
    }
}

#[cfg(test)]
mod tests {
    use super::super::words::read_in;
    use super::*;
    use crate::i18n::Lang;

    /// A Monday, 14:05.
    const TODAY: Day = Day { year: 2026, month: 12, day: 7 };
    const NOW: i64 = 14 * 60 + 5;

    fn say(code: &str) -> Vec<&'static Words> {
        ["en", code].into_iter().filter_map(lists::find).map(Locale::words).collect()
    }

    /// What, days from today, and the time; or why not. `at`: minutes of today.
    fn got_at(code: &str, text: &str, at: i64) -> String {
        let now = TODAY.number() * DAY_MIN + at;
        match read_in(text, TODAY, now, Lang::Vi, &say(code)) {
            Ok((what, at)) => {
                let m = at.rem_euclid(DAY_MIN);
                format!("{what} | {} {}:{:02}", at.div_euclid(DAY_MIN) - TODAY.number(), m / 60, m % 60)
            }
            Err(e) => format!("{e:?}"),
        }
    }

    fn check(code: &str, all: &[(&str, &str)]) {
        let wrong: Vec<String> = all.iter().map(|(text, want)| (text, want, got_at(code, text, NOW))).filter(|(_, want, got)| got != *want).map(|(text, want, got)| format!("{text}\n   got {got}\n  want {want}")).collect();
        assert!(wrong.is_empty(), "{} of {} wrong:\n{}", wrong.len(), all.len(), wrong.join("\n"));
    }

    #[test]
    fn what_was_asked_for_is_understood_in_vietnamese() {
        check(
            "vi",
            &[
                ("Họp nhóm 3 giờ chiều mai", "Họp nhóm | 1 15:00"),
                ("Nộp báo cáo thứ sáu 17h", "Nộp báo cáo | 4 17:00"),
                ("thi cuối kỳ 15/1 lúc 7h30", "Thi cuối kỳ | 39 7:30"),
                ("uống thuốc sau 20 phút", "Uống thuốc | 0 14:25"),
                ("hop nhom 3h chieu mai", "Hop nhom | 1 15:00"),
                ("nop bao cao thu sau 17h", "Nop bao cao | 4 17:00"),
                ("thi cuoi ky 15/1 luc 7h30", "Thi cuoi ky | 39 7:30"),
                ("uong thuoc sau 20 phut", "Uong thuoc | 0 14:25"),
            ],
        );
    }

    #[test]
    fn an_hour_that_leaves_the_half_open_is_the_next_one() {
        check(
            "vi",
            &[
                ("họp 3h", "Họp | 0 15:00"),
                ("họp 2h", "Họp | 1 14:00"),
                ("họp 8h", "Họp | 0 20:00"),
                ("họp mai 3h", "Họp | 1 15:00"),
                ("họp mai 9h", "Họp | 1 9:00"),
                ("họp lúc 5", "Họp | 0 17:00"),
                ("họp 9h sáng", "Họp | 1 9:00"),
                ("họp 07:30", "Họp | 1 7:30"),
                ("ăn tối với mẹ 7h", "Ăn tối với mẹ | 0 19:00"),
                ("đón con 4h kém 15", "Đón con | 0 15:45"),
            ],
        );
    }

    #[test]
    fn a_day_without_an_hour_is_its_morning_and_a_part_of_it_its_hour() {
        check(
            "vi",
            &[
                ("nộp bài thứ sáu", "Nộp bài | 4 9:00"),
                ("mai nộp bài", "Nộp bài | 1 9:00"),
                ("tối nay đi xem phim", "Đi xem phim | 0 20:00"),
                ("chiều mai đón con", "Đón con | 1 15:00"),
                ("3 ngày nữa nộp bài", "Nộp bài | 3 9:00"),
                ("cuối tuần về quê", "Về quê | 5 9:00"),
                ("mai", "Reminder | 1 9:00"),
                ("3h chiều mai", "Reminder | 1 15:00"),
            ],
        );
    }

    #[test]
    fn the_night_after_midnight_belongs_to_the_day_before() {
        check("vi", &[("xem đá bóng 2h đêm nay", "Xem đá bóng | 1 2:00"), ("xem đá bóng 12h đêm", "Xem đá bóng | 1 0:00"), ("săn vé 12h đêm mai", "Săn vé | 2 0:00"), ("xem đá bóng 2h đêm", "Xem đá bóng | 1 2:00")]);
        // Half past midnight: this night's.
        assert_eq!(got_at("vi", "xem đá bóng 2h đêm", 30), "Xem đá bóng | 0 2:00");
    }

    #[test]
    fn what_is_over_or_no_time_is_said() {
        check(
            "vi",
            &[
                ("họp 9h sáng nay", "Past"),
                ("họp ngày 1/12/2026", "Past"),
                ("mua sữa", "NoTime"),
                ("nộp bài hôm nay", "NoTime"),
                ("tối ưu code", "NoTime"),
                // English would find 2 May, and a Sunday.
                ("may 2 áo dài", "NoTime"),
                ("mua sun chống nắng", "NoTime"),
                ("gọi Mai", "NoTime"),
                ("", "NoTime"),
            ],
        );
    }

    #[test]
    fn english_goes_on_beside_it() {
        check(
            "vi",
            &[
                ("call mum tomorrow 6pm", "Call mum | 1 18:00"),
                ("call mum in 10 minutes", "Call mum | 0 14:15"),
                ("birthday 12 dec 8pm", "Birthday | 5 20:00"),
                ("remind me to call mum at 6", "Call mum | 0 18:00"),
                ("meeting 3pm mai", "Meeting | 1 15:00"),
                ("họp online tomorrow 3pm", "Họp online | 1 15:00"),
            ],
        );
        // And without another language it is as it was.
        let now = TODAY.number() * DAY_MIN + NOW;
        assert_eq!(read_in("họp mai 15:30", TODAY, now, Lang::En, &[]).map(|r| r.0), Ok("Họp mai".into()));
    }

    #[test]
    fn vietnamese_is_known_by_its_letters_where_nothing_else_tells_of_it() {
        // Tests set no language: there is only English.
        assert!(languages("meeting 3pm").is_empty() && languages("déjeuner demain").is_empty());
        assert_eq!(languages("Họp nhóm 3h chiều mai").len(), 2);
        let now = TODAY.number() * DAY_MIN + NOW;
        assert_eq!(super::super::words::read("Họp nhóm 3h chiều mai", TODAY, now), Ok(("Họp nhóm".into(), (TODAY.number() + 1) * DAY_MIN + 15 * 60)));
    }

    #[test]
    fn what_is_left_open_is_filled_in() {
        check(
            "vi",
            &[
                ("nộp bài trước 24h hôm nay", "Nộp bài | 1 0:00"),
                ("báo tôi sau 5 phút", "Reminder | 0 14:10"),
                ("mai nhắc tôi nộp bài", "Nộp bài | 1 9:00"),
                ("họp sáng 28", "Họp | 21 9:00"),
                ("đi Đà Lạt 28-30/12", "Đi Đà Lạt | 21 9:00"),
                ("sau gio lam di gym", "NoTime"),
            ],
        );
    }

    #[test]
    fn other_languages_too() {
        check("de", &[("Zahnarzt morgen um 15 Uhr", "Zahnarzt | 1 15:00"), ("Miete zahlen Freitag", "Miete zahlen | 4 9:00"), ("Zahnarzt morgen 9 Uhr", "Zahnarzt | 1 9:00"), ("Anruf in 20 Minuten", "Anruf | 0 14:25"), ("call mum friday", "Call mum | 4 9:00")]);
        check("fr", &[("Dentiste demain à 15h30", "Dentiste | 1 15:30"), ("Payer le loyer vendredi", "Payer le loyer | 4 9:00"), ("Dîner ce soir", "Dîner | 0 20:00")]);
        check("es", &[("Reunión mañana a las 15:30", "Reunión | 1 15:30"), ("Cena a las 9", "Cena | 0 21:00"), ("Pagar el alquiler viernes", "Pagar el alquiler | 4 9:00")]);
        check("pt", &[("Reunião amanhã às 15h30", "Reunião | 1 15:30"), ("Pagar o aluguel sexta-feira", "Pagar o aluguel | 4 9:00")]);
        check("ru", &[("Встреча завтра в 15:30", "Встреча | 1 15:30"), ("Оплатить аренду в пятницу", "Оплатить аренду | 4 9:00"), ("Встреча в 5", "Встреча | 0 17:00")]);
        check("hi", &[("मीटिंग कल शाम 5 बजे", "मीटिंग | 1 17:00"), ("शुक्रवार को किराया भरना", "किराया भरना | 4 9:00")]);
        check("he", &[("פגישה מחר בשעה 15:30", "פגישה | 1 15:30"), ("לשלם שכירות ביום שישי", "לשלם שכירות | 4 9:00")]);
    }

    /// The hints in the boxes show a sentence that is really understood, in the language they are in.
    #[test]
    fn the_examples_we_show_are_understood() {
        let line = |lang: Lang, folder: &str, key: &str| {
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/i18n/lang/{folder}{}.txt", lang.code()));
            crate::i18n::parse(&std::fs::read_to_string(file).unwrap()).get(key).map(|t| t.to_string()).unwrap_or_default()
        };
        let mut wrong = Vec::new();
        for (lang, code, meeting, rent, time) in [
            (Lang::Vi, "vi", "Họp nhóm 3h chiều mai", "Trả tiền nhà thứ sáu", "3h chiều mai"),
            (Lang::De, "de", "Besprechung morgen 15:30", "Miete zahlen Freitag", "morgen 15 Uhr"),
            (Lang::Fr, "fr", "Réunion demain 15h30", "Payer le loyer vendredi", "demain 15h"),
            (Lang::Es, "es", "Reunión mañana 15:30", "Pagar el alquiler viernes", "mañana a las 15"),
            (Lang::PtBr, "pt", "Reunião amanhã 15h30", "Pagar o aluguel sexta", "amanhã às 15h"),
            (Lang::Ru, "ru", "Встреча завтра в 15:30", "Оплатить аренду в пятницу", "завтра в 15:00"),
            (Lang::Hi, "hi", "मीटिंग कल 15:30", "शुक्रवार को किराया भरना", "कल शाम 5 बजे"),
            (Lang::He, "he", "פגישה מחר 15:30", "לשלם שכירות ביום שישי", "מחר בשעה 15:00"),
        ] {
            let task = line(lang, "", "Add a task, e.g. Pay rent friday");
            assert!(task.contains(rent), "{code}: {task:?} doesn't show {rent:?}");
            // On a day's page it stands behind the colon, and is of that day.
            let lunch = line(lang, "more/island3/", "Add to today: lunch 13:00");
            let example = lunch.split_once([':', '\u{ff1a}']).map(|(_, e)| e.trim()).unwrap_or_default();
            let read = read_in(example, TODAY, TODAY.number() * DAY_MIN + 9 * 60, lang, &say(code));
            let good = |what: &str, at: i64| at == TODAY.number() * DAY_MIN + 13 * 60 && !what.is_empty() && what != "Reminder" && !what.contains("13");
            if !read.as_ref().is_ok_and(|(what, at)| good(what, *at)) {
                wrong.push(format!("{code}: {example}: {read:?}"));
            }
            for example in [meeting, rent, time] {
                let now = TODAY.number() * DAY_MIN + NOW;
                let (what, at) = read_in(example, TODAY, now, lang, &say(code)).unwrap_or_else(|e| panic!("{code}: {example}: {e:?}"));
                let day = at.div_euclid(DAY_MIN) - TODAY.number();
                assert_eq!(day, if example == rent { 4 } else { 1 }, "{code}: {example}");
                let left = what.split_whitespace().count();
                assert!(left < example.split_whitespace().count(), "{code}: {example}: {what}");
                assert_eq!(what == "Reminder", example == time, "{code}: {example}: {what}");
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }
}
