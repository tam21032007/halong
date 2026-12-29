//! Words with a meaning in Search: a page to look on ("yt lofi"), an address
//! ("example.com"), a timer ("timer 10") and what this program and the PC can do
//! ("lock"). Pure: what is typed goes in, what it means comes out.
//!
//! From Smooth (GPL-3.0-only), changed since.

use smooth_core::quickadd;
use smooth_core::words::{Locale, locales};

use super::Offers;
use crate::events::AppEvent;
use crate::i18n::{Lang, bare, tr, trf};
use crate::net::url_encode;
use crate::panels::PanelId;
use crate::taskbar::launcher::power::{self, Power};
use crate::widgets::timer::left_text;
use crate::window::tray::TrayCommand;

/// A page that is asked for by its short word.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub name: &'static str,
    /// What to look for there.
    pub words: String,
    pub address: String,
    /// The short word means nothing else.
    pub sure: bool,
}

/// `yt lofi` and friends. Without words it is no question to anybody.
pub fn site(query: &str, lang: Lang) -> Option<Site> {
    let (key, words) = query.trim().split_once(char::is_whitespace)?;
    let words = words.trim();
    if words.is_empty() {
        return None;
    }
    let of = |page: &str| format!("{page}{}", url_encode(words));
    let key = key.to_lowercase();
    let (name, address) = match key.as_str() {
        "yt" => ("YouTube", of("https://www.youtube.com/results?search_query=")),
        "gh" => ("GitHub", of("https://github.com/search?q=")),
        "wiki" => ("Wikipedia", of(&format!("https://{}.wikipedia.org/w/index.php?search=", wikipedia(lang)))),
        "maps" => ("Google Maps", of("https://www.google.com/maps/search/")),
        "so" | "sof" => ("Stack Overflow", of("https://stackoverflow.com/search?q=")),
        "crates" => ("crates.io", of("https://crates.io/search?q=")),
        _ => return None,
    };
    // "so sánh giá" compares prices, and "so dien thoai" is a phone number.
    let sure = !(key == "so" && lang == Lang::Vi);
    Some(Site { name, words: words.into(), address, sure })
}

/// Which Wikipedia is read in `lang`.
fn wikipedia(lang: Lang) -> &'static str {
    match lang {
        Lang::PtBr => "pt",
        Lang::ZhCn | Lang::ZhTw => "zh",
        other => other.code(),
    }
}

/// Endings of addresses. Those of files are left out (zip, md, py, sh).
const ENDINGS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "mil", "int", "info", "biz", "io", "dev", "app", "ai", "gg", "tv", "me", "co", "xyz", "eu", "tech", "cloud", "store", "shop", "online", "site", "page", "link",
    "blog", "news", "wiki", "live", "games", "studio", "design", "academy", "agency", "one", "top", "club", "world", "space", "fun", "to", "ly", "im", "fm", "be", "vn", "jp", "kr", "cn", "tw", "hk", "sg", "th",
    "my", "id", "ph", "au", "nz", "us", "ca", "mx", "br", "ar", "cl", "uk", "ie", "de", "fr", "es", "pt", "it", "nl", "ch", "at", "se", "no", "fi", "dk", "cz", "sk", "hu", "ro", "bg", "gr", "ua", "ru", "tr",
    "il", "ae", "za", "rs", "pl", "cc", "so", "in",
];
/// Those of them that files have too: "main.rs" is rather one of these.
const FILES_TOO: [&str; 5] = ["rs", "pl", "cc", "so", "in"];

/// `example.com/x` is an address, `file.txt` is none: the address whole, and
/// whether it can't well be anything else.
pub fn address(query: &str) -> Option<(String, bool)> {
    let q = query.trim();
    if q.is_empty() || q.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return None;
    }
    if ["https://", "http://"].iter().any(|s| q.get(..s.len()).is_some_and(|b| b.eq_ignore_ascii_case(s))) {
        return (q.len() > 10).then(|| (q.to_string(), true));
    }
    let host_port = q.split(['/', '?', '#']).next()?;
    let (host, port) = host_port.split_once(':').map_or((host_port, None), |(h, p)| (h, Some(p)));
    if host.contains('@') || port.is_some_and(|p| p.parse::<u16>().is_err()) {
        return None;
    }
    // A router's page, or one's own program: neither has a certificate.
    if host.parse::<std::net::Ipv4Addr>().is_ok() || (host.eq_ignore_ascii_case("localhost") && port.is_some()) {
        return Some((format!("http://{q}"), true));
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 2 || parts.iter().any(|p| p.is_empty() || !p.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')) {
        return None;
    }
    let ending = parts[parts.len() - 1].to_ascii_lowercase();
    if !ENDINGS.contains(&ending.as_str()) {
        return None;
    }
    let said = port.is_some() || host_port.len() < q.len() || parts[0].eq_ignore_ascii_case("www");
    Some((format!("https://{q}"), said || !FILES_TOO.contains(&ending.as_str())))
}

/// Hindi and Hebrew have no file in the shared words, and some more ways to say
/// it in Vietnamese: words for a timer, for hours, minutes and seconds.
const MORE_TIMERS: [&str; 5] = ["đặt hẹn giờ", "bấm giờ", "hẹn", "टाइमर", "טיימר"];
const MORE_UNITS: [(&str, &str); 14] = [
    ("घंटा", "h"), ("घंटे", "h"), ("मिनट", "m"), ("सेकंड", "s"), ("सेकेंड", "s"),
    ("שעה", "h"), ("שעות", "h"), ("דקה", "m"), ("דקות", "m"), ("שנייה", "s"), ("שניה", "s"), ("שניות", "s"), ("tieng dong ho", "h"), ("phut dong ho", "m"),
];

/// `timer 25`, `hẹn giờ 1 tiếng 30 phút`, `timer 90s`: how long (ms). The word
/// may be of any language, with its accents or without.
pub fn timer(query: &str) -> Option<u64> {
    let seconds = quickadd::timer(query).or_else(|| timer_by_bare_words(query))?;
    u64::try_from(seconds).ok().filter(|s| *s > 0).map(|s| s * 1000)
}

fn timer_by_bare_words(query: &str) -> Option<i64> {
    let text = bare(query.trim());
    let known = locales().iter().flat_map(|l| l.words().timer.iter().copied()).chain(MORE_TIMERS);
    // The longest word counts: "hen gio 10", not "hen" and then "gio 10".
    let rest = known.filter_map(|w| text.strip_prefix(&bare(w)).filter(|r| r.starts_with(char::is_whitespace))).min_by_key(|r| r.len())?;
    quickadd::duration(&in_english(rest)?)
}

/// `10 phut` as `10m`: only numbers and units are left of it.
fn in_english(length: &str) -> Option<String> {
    let mut out = String::new();
    let mut last = "";
    let mut rest = length.trim();
    while let Some(first) = rest.chars().next() {
        let same: fn(char) -> bool = if first.is_alphabetic() { |c| c.is_alphabetic() } else { |c| !c.is_alphabetic() };
        let (word, after) = rest.split_at(rest.find(|c| !same(c)).unwrap_or(rest.len()));
        rest = after;
        if !first.is_alphabetic() {
            out.push_str(word);
            continue;
        }
        match word {
            // "nửa tiếng" is half an hour, "1 tiếng rưỡi" one and a half.
            "nua" => out.push_str("0.5"),
            "ruoi" if last == "h" => out.push_str("30m"),
            "ruoi" if last == "m" => out.push_str("30s"),
            _ => {
                last = unit(word)?;
                out.push_str(last);
            }
        }
    }
    Some(out)
}

/// Which unit a word without accents is, in whatever language.
fn unit(word: &str) -> Option<&'static str> {
    let is = |list: fn(&Locale) -> &Vec<&'static str>| locales().iter().any(|l| list(l).iter().any(|w| bare(w) == word));
    match () {
        _ if is(|l| &l.words().minutes) => Some("m"),
        _ if is(|l| &l.words().hours) => Some("h"),
        _ if is(|l| &l.words().seconds) => Some("s"),
        _ => MORE_UNITS.iter().find(|(w, _)| bare(w) == word).map(|(_, u)| *u),
    }
}

/// How long, in words: "10 min", "1 h 30 min", "1:30".
fn length_text(ms: u64) -> String {
    let s = ms / 1000;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => trf("{} s", &[&s]),
        (0, m, 0) => trf("{} min", &[&m]),
        (h, 0, 0) => trf("{} h", &[&h]),
        (h, m, 0) => trf("{} h {} min", &[&h, &m]),
        _ => left_text(ms),
    }
}

/// Something to do instead of something to open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Start the timer, for so many ms.
    Timer(u64),
    /// A time of focus, so many ms long.
    Focus(u64),
    StopTimer,
    Power(Power),
    /// This program's Settings.
    Settings,
    Screenshot,
    /// Pick a colour from the screen.
    Colour,
    /// Open the island on a tab.
    Tab(PanelId),
}

/// The commands that can be found by their names here.
pub fn commands(offers: &Offers) -> Vec<Command> {
    if !offers.commands {
        return Vec::new();
    }
    let power = power::offered(offers.can).into_iter().map(Command::Power);
    let timer = (offers.focus_ms > 0).then_some(Command::Focus(offers.focus_ms)).into_iter().chain(offers.timer.then_some(Command::StopTimer));
    power.chain([Command::Settings, Command::Screenshot, Command::Colour]).chain(timer).chain(offers.tabs.iter().copied().map(Command::Tab)).collect()
}

impl Command {
    /// In English: translate it with `tr` where it is shown.
    pub fn name(self) -> &'static str {
        match self {
            Command::Timer(_) => k!("Timer"),
            Command::Focus(_) => k!("Focus"),
            Command::StopTimer => k!("Stop the timer"),
            Command::Power(p) => p.name(),
            Command::Settings => k!("Halong Settings"),
            Command::Screenshot => k!("Screenshot"),
            Command::Colour => k!("Colour picker"),
            Command::Tab(id) => id.title(),
        }
    }

    /// What its row says: the timer with how long.
    pub fn shown(self) -> String {
        match self {
            Command::Timer(ms) => trf("Timer: {}", &[&length_text(ms)]),
            Command::Focus(ms) => format!("{}, {}", tr("Focus"), length_text(ms)),
            c => crate::i18n::tr(c.name()).to_string(),
        }
    }

    /// What it is, in English.
    pub fn detail(self) -> &'static str {
        match self {
            Command::Tab(_) => k!("Tab on the island"),
            _ => k!("Command"),
        }
    }

    pub fn glyph(self) -> char {
        match self {
            Command::Timer(_) => '\u{E916}',
            Command::Focus(_) => crate::widgets::panel::GLYPH_FOCUS,
            Command::StopTimer => '\u{E71A}',
            Command::Power(p) => p.glyph(),
            Command::Settings => '\u{E713}',
            Command::Screenshot => '\u{E722}',
            Command::Colour => '\u{EF3C}',
            Command::Tab(id) => id.glyph(),
        }
    }

    /// Other words for it, with commas between.
    pub fn also(self) -> &'static str {
        match self {
            Command::Power(Power::Lock) => "lock the pc",
            Command::Power(Power::Sleep) => "standby,suspend",
            Command::Power(Power::ShutDown) => "shutdown,turn off,power off",
            Command::Power(Power::Restart) => "reboot",
            Command::Power(Power::SignOut) => "log off,log out,logout",
            Command::Focus(_) => "focus mode,pomodoro,concentrate",
            Command::StopTimer => "stop timer,cancel the timer,end focus",
            Command::Settings => "options,preferences",
            Command::Screenshot => "capture the screen,snip,print screen",
            Command::Colour => "color picker,pick a color,pick a colour,eyedropper",
            Command::Tab(PanelId::Widgets) => "weather,timer",
            Command::Tab(PanelId::Controls) => "quick settings,volume,brightness",
            Command::Tab(PanelId::Todo) => "tasks,reminders",
            Command::Tab(PanelId::Clipboard) => "clipboard history",
            Command::Tab(PanelId::Music) => "lyrics",
            _ => "",
        }
    }

    /// The same in the language shown, where people say it in another way than
    /// its name does.
    pub fn also_in(self, lang: Lang) -> &'static str {
        match (lang, self) {
            (Lang::Vi, Command::Power(Power::Lock)) => "khóa máy,khóa màn hình",
            (Lang::Vi, Command::Power(Power::Sleep)) => "cho máy ngủ,chế độ ngủ",
            (Lang::Vi, Command::Power(Power::ShutDown)) => "tắt nguồn",
            (Lang::Vi, Command::Power(Power::Restart)) => "khởi động máy lại,bật lại máy",
            (Lang::Vi, Command::Power(Power::SignOut)) => "thoát tài khoản",
            (Lang::Vi, Command::Focus(_)) => "chế độ tập trung,bắt đầu tập trung",
            (Lang::Vi, Command::StopTimer) => "tắt hẹn giờ,hủy hẹn giờ,ngừng tập trung,tắt chế độ tập trung",
            (Lang::Vi, Command::Screenshot) => "chụp màn hình,chụp ảnh màn hình",
            (Lang::Vi, Command::Colour) => "lấy màu,bộ chọn màu,bảng màu",
            (Lang::Vi, Command::Tab(PanelId::Widgets)) => "thời tiết,hẹn giờ",
            (Lang::Vi, Command::Tab(PanelId::Controls)) => "cài đặt nhanh,âm lượng,độ sáng",
            (Lang::Vi, Command::Tab(PanelId::Todo)) => "nhắc nhở,công việc",
            (Lang::Vi, Command::Tab(PanelId::Clipboard)) => "bộ nhớ tạm,bảng tạm",
            (Lang::Vi, Command::Tab(PanelId::Music)) => "lời bài hát",
            _ => "",
        }
    }

    /// Work can be lost: it wants to be asked for twice.
    pub fn asks_twice(self) -> bool {
        matches!(self, Command::Power(Power::ShutDown | Power::Restart | Power::SignOut))
    }

    /// What does it. `closes` closes the Search it was found in, and goes first:
    /// neither is that to be in the screenshot, nor to take the keyboard back.
    pub fn events(self, closes: AppEvent) -> Vec<AppEvent> {
        // On the open island one tab only takes the other's place.
        if let (Command::Tab(id), AppEvent::CloseIsland) = (self, &closes) {
            return vec![AppEvent::OpenTab(id)];
        }
        let does = match self {
            Command::Timer(ms) => AppEvent::StartTimer { ms, focus: false },
            Command::Focus(ms) => AppEvent::StartTimer { ms, focus: true },
            Command::StopTimer => AppEvent::StopTimer,
            Command::Power(p) => AppEvent::Power(p),
            Command::Settings => AppEvent::Run(TrayCommand::OpenSettings),
            Command::Screenshot => AppEvent::Screenshot { whole: false },
            Command::Colour => AppEvent::PickColour,
            Command::Tab(id) => AppEvent::OpenTab(id),
        };
        vec![closes, does]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_word_asks_the_page_it_stands_for() {
        let yt = site("yt lo fi", Lang::En).unwrap();
        assert_eq!((yt.name, yt.words.as_str(), yt.address.as_str(), yt.sure), ("YouTube", "lo fi", "https://www.youtube.com/results?search_query=lo%20fi", true));
        assert!(site("gh zażółć", Lang::En).unwrap().address.ends_with("q=za%C5%BC%C3%B3%C5%82%C4%87"));
        assert_eq!(site("crates serde", Lang::En).unwrap().name, "crates.io");
        assert_eq!(site("maps chợ Bến Thành", Lang::Vi).unwrap().name, "Google Maps");
        for no in ["yt", "yt ", "ytx lofi", "how to yt", ""] {
            assert_eq!(site(no, Lang::En), None, "{no:?}");
        }
        for (lang, host) in [(Lang::Vi, "vi"), (Lang::ZhTw, "zh"), (Lang::PtBr, "pt"), (Lang::En, "en"), (Lang::He, "he")] {
            assert!(site("wiki x", lang).unwrap().address.starts_with(&format!("https://{host}.wikipedia.org/")), "{lang:?}");
        }
    }

    #[test]
    fn so_is_a_word_of_its_own_in_vietnamese() {
        assert!(site("so borrow checker", Lang::En).unwrap().sure);
        assert!(!site("so sánh giá", Lang::Vi).unwrap().sure && !site("so dien thoai", Lang::Vi).unwrap().sure);
        assert!(site("sof borrow checker", Lang::Vi).unwrap().sure);
    }

    #[test]
    fn an_address_is_told_from_a_file() {
        for q in ["github.com/x", "GITHUB.COM", "example.com:8443/x", "example.com?q=a.b", "example.com#top", "vnexpress.net", "dantri.com.vn", "www.example.pl", "docs.rs/windows", "claude.ai"] {
            assert_eq!(address(q), Some((format!("https://{q}"), true)), "{q}");
        }
        assert_eq!(address("HTTPS://Example.com"), Some(("HTTPS://Example.com".into(), true)));
        assert_eq!(address("192.168.1.1"), Some(("http://192.168.1.1".into(), true)));
        assert_eq!(address("localhost:3000/x"), Some(("http://localhost:3000/x".into(), true)));
        for q in ["ola@example.com", "example.com:x", "example.com:", "example.com:99999", "notes.txt?a.com", ".com:80", "https://", "notes.txt", "hello world.com", "a..com", "readme.md", "1.5", "localhost", "", "x*y.com"] {
            assert_eq!(address(q), None, "{q}");
        }
        // Both: it is offered, but isn't what Enter opens.
        assert_eq!(address("main.rs"), Some(("https://main.rs".into(), false)));
    }

    #[test]
    fn a_timer_is_asked_for_in_any_language_with_or_without_accents() {
        for (typed, seconds) in [
            ("timer 10", 600), ("timer 90s", 90), ("Timer 1:30", 90), ("timer 1.5h", 5400), ("таймер 1ч 30м", 5400), ("10分タイマー", 600),
            ("hẹn giờ 10 phút", 600), ("hen gio 10 phut", 600), ("hen gio 10", 600), ("Hẹn Giờ 1 tiếng 30 phút", 5400), ("hen gio 1 tieng ruoi", 5400), ("hen gio nua tieng", 1800),
            ("dem nguoc 45 giay", 45), ("bam gio 5p", 300), ("hẹn 10 phút", 600), ("temporizador 5 minutos", 300), ("cronometro 2 horas", 7200), ("zamanlayici 3 dk", 180),
            ("टाइमर 5 मिनट", 300), ("טיימר 10 דקות", 600),
        ] {
            assert_eq!(timer(typed), Some(seconds * 1000), "{typed}");
        }
        for no in ["timer", "timer 0", "timer 9999", "timer abc", "hen gio", "hen gio voi Lan", "10", "10 phut", "timers 10", "hẹn gặp 10"] {
            assert_eq!(timer(no), None, "{no}");
        }
    }

    #[test]
    fn a_length_reads_as_people_say_it() {
        let said = [(45, "45 s"), (90, "1:30"), (600, "10 min"), (3600, "1 h"), (5400, "1 h 30 min"), (3661, "1:01:01")];
        for (s, text) in said {
            assert_eq!(length_text(s * 1000), text);
        }
        assert_eq!((Command::Timer(600_000).shown(), Command::Focus(1_500_000).shown()), ("Timer: 10 min".into(), "Focus, 25 min".into()));
    }

    #[test]
    fn only_what_is_there_is_offered() {
        let none = Offers::default();
        assert!(commands(&none).is_empty(), "until Search has looked what there is");
        let some = Offers { commands: true, tabs: vec![PanelId::Notes], ..Offers::default() };
        let all = commands(&some);
        assert!(all.contains(&Command::Power(Power::Lock)) && all.contains(&Command::Tab(PanelId::Notes)));
        assert!(!all.contains(&Command::Power(Power::Hibernate)) && !all.contains(&Command::Tab(PanelId::Music)));
        for c in all {
            assert!(!c.name().is_empty() && c.also().split(',').all(|w| w.trim() == w), "{c:?}");
        }
    }

    #[test]
    fn what_ends_everything_asks_twice() {
        for p in [Power::ShutDown, Power::Restart, Power::SignOut] {
            assert!(Command::Power(p).asks_twice(), "{p:?}");
        }
        for c in [Command::Power(Power::Lock), Command::Power(Power::Sleep), Command::Settings, Command::Screenshot, Command::Timer(1), Command::Focus(1), Command::StopTimer] {
            assert!(!c.asks_twice(), "{c:?}");
        }
    }

    #[test]
    fn search_is_out_of_the_way_before_something_is_done() {
        let of = |c: Command, closes: AppEvent| c.events(closes);
        assert!(matches!(of(Command::Timer(600_000), AppEvent::CloseDockSearch)[..], [AppEvent::CloseDockSearch, AppEvent::StartTimer { ms: 600_000, focus: false }]));
        assert!(matches!(of(Command::Focus(1), AppEvent::CloseIsland)[..], [AppEvent::CloseIsland, AppEvent::StartTimer { ms: 1, focus: true }]));
        assert!(matches!(of(Command::Screenshot, AppEvent::CloseIsland)[..], [AppEvent::CloseIsland, AppEvent::Screenshot { whole: false }]));
        assert!(matches!(of(Command::Power(Power::Lock), AppEvent::CloseIsland)[..], [AppEvent::CloseIsland, AppEvent::Power(Power::Lock)]));
        assert!(matches!(of(Command::Settings, AppEvent::CloseDockSearch)[..], [AppEvent::CloseDockSearch, AppEvent::Run(TrayCommand::OpenSettings)]));
        // The island only turns to the other tab.
        assert!(matches!(of(Command::Tab(PanelId::Notes), AppEvent::CloseIsland)[..], [AppEvent::OpenTab(PanelId::Notes)]));
        assert!(matches!(of(Command::Tab(PanelId::Notes), AppEvent::CloseDockSearch)[..], [AppEvent::CloseDockSearch, AppEvent::OpenTab(PanelId::Notes)]));
    }
}
