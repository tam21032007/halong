//! Quick search: apps, Windows' settings pages and files by name, as you
//! type. Everything is looked up on this PC; only "Search the web", an address
//! and a page asked for by its short word ("yt lofi") go out, and only when
//! they are picked.

pub mod calc;
pub mod index;
pub mod pages;
pub mod panel;
pub mod recent;
pub mod registry;
pub mod running;
pub mod shell;
pub mod steam;
pub mod words;

use std::collections::{HashMap, HashSet};

use crate::config::Engine;
use crate::events::AppEvent;
use crate::i18n::{Lang, bare, fold, tr, trf};
use crate::panels::PanelId;
use crate::taskbar::launcher::power;
use pages::{PAGES, TOOLS};
use words::Command;

/// An app from Windows' Applications folder.
#[derive(Clone, Debug, PartialEq)]
pub struct AppItem {
    pub name: String,
    pub id: String,
}

/// What a result opens.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App(String),
    /// The address of a settings page or of one of Windows' tools.
    Page(&'static str),
    /// A file's or folder's path.
    File(String),
    /// The words to look for on the web.
    Web(String),
    /// The answer to a typed sum, to copy.
    Answer(String),
    /// An open window: of the app above it, or found by its title.
    Window(isize),
    /// A page on the web, by its address. Not `sure`: it may well be something
    /// else that was meant, so it has to be gone to.
    Site { address: String, sure: bool },
    Do(Command),
}

/// What can be found besides apps and files. Without anything, nothing is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offers {
    pub commands: bool,
    pub can: power::Can,
    /// The island's tabs, without Search itself.
    pub tabs: Vec<PanelId>,
    /// How long a time of focus is (ms); 0: there is none.
    pub focus_ms: u64,
    /// The timer runs, or rests: it can be stopped.
    pub timer: bool,
    pub engine: Engine,
    /// The open windows, by handle and title.
    pub titles: Vec<(isize, String)>,
    /// Apps that are open or on the dock, by their ids and the names of their
    /// programs (small letters): among equals they are rather meant.
    pub near: HashSet<String>,
}

impl Offers {
    fn is_near(&self, t: &Target) -> bool {
        let Target::App(id) = t else { return false };
        let id = id.to_lowercase();
        self.near.contains(&id) || id.rsplit_once('\\').is_some_and(|(_, file)| self.near.contains(file))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// A settings page's in English (see `shown_name`).
    pub name: String,
    /// What it is: "App", "Settings", "Windows tool" (in English, see `shown_detail`), or
    /// the folder a file is in.
    pub detail: String,
    pub target: Target,
}

impl Found {
    /// The name as shown: a settings page's in the current language.
    pub fn shown_name(&self) -> &str {
        match self.target {
            Target::Page(_) => tr(&self.name),
            Target::Window(_) if self.name.is_empty() => tr("Untitled window"),
            _ => &self.name,
        }
    }

    /// What it is, as shown: a file's folder as it is, "App" and
    /// "Settings" in the current language.
    pub fn shown_detail(&self) -> &str {
        match self.target {
            Target::File(_) => &self.detail,
            _ => tr(&self.detail),
        }
    }
}

/// Whom the news is for: the island's Search or the dock's.
pub type Tell = fn(News) -> AppEvent;

/// News from the background.
#[derive(Clone, Debug)]
pub enum News {
    Apps(Vec<AppItem>),
    /// Paths for question number `asked`, newest first; `None` when Windows'
    /// search can't be asked. `folders`: those of them that are folders.
    Files { asked: u64, paths: Option<Vec<String>>, folders: Vec<String> },
    /// Enter has waited long enough for the files of question number so and so.
    Waited(u64),
    /// The open windows of apps, by app id.
    Windows(Vec<(String, running::Open)>),
    /// What entries of the dock's list of pins are called, as Start shows them.
    Names(Vec<(String, String)>),
    /// Every open window but our own: handle and title.
    Titles(Vec<(isize, String)>),
    /// The picture for the card beside the results: of what is in a file
    /// (`inside`), or the icon of `of`, large.
    Look { of: String, inside: bool, size: (u32, u32), pixels: Vec<u8> },
    /// For the dock's Start: documents opened lately anywhere.
    Documents(Vec<crate::taskbar::launcher::Document>),
    /// For the dock's Start: how an app is taken off this PC.
    Removal { entry: String, name: String, how: smooth_core::removal::Remove },
    /// It wasn't, after all.
    #[cfg_attr(test, allow(dead_code, reason = "a test never takes an app off the PC it runs on"))]
    Stays(String),
    /// For the dock's Start: whose PC this is.
    Account { account: crate::taskbar::launcher::account::Account, picture: Option<crate::taskbar::launcher::account::Picture> },
    /// Icons that were read soon after one another.
    Icons(Vec<IconRead>),
}

/// An icon's pixels (premultiplied BGRA), by what it belongs to.
#[derive(Clone, Debug)]
pub struct IconRead {
    pub of: String,
    pub size: (u32, u32),
    pub pixels: Vec<u8>,
}

/// Most results kept.
const MOST: usize = 14;
/// Where the others stand against an app that matches as well.
const PAGE_AFTER: u32 = 2;
const COMMAND_AFTER: u32 = 3;
const FILE_AFTER: u32 = 4;
/// Files of one name shown at most.
const SAME_NAME: usize = 2;
/// Windows found by their titles, and how long a word must be for that.
const MOST_TITLES: usize = 4;
const TITLE_FROM: usize = 3;
/// A name with letters left out comes after every other match.
const LEFT_OUT: u32 = 60;

/// How well `name` answers `query`, lower being better; `None`: not at all.
/// Accents need not be typed; a name that has them as typed comes first.
pub fn score(name: &str, query: &str) -> Option<u32> {
    Asked::new(query).score(name)
}

/// What is typed, made ready once for the hundreds of names it is held against.
struct Asked {
    folded: String,
    bare: String,
}

impl Asked {
    fn new(query: &str) -> Asked {
        let query = query.trim();
        Asked { folded: fold(query), bare: bare(query) }
    }

    fn score(&self, name: &str) -> Option<u32> {
        let as_typed = score_words(&fold(name), &self.folded);
        if name.is_ascii() && self.folded == self.bare {
            return as_typed;
        }
        let without = score_words(&bare(name), &self.bare).map(|s| s + 1);
        as_typed.into_iter().chain(without).min()
    }

    /// The same with letters left out ("dscrd" is Discord). Only for apps: among
    /// files and settings pages every short word would find something.
    fn hurried(&self, name: &str) -> Option<u32> {
        let name = bare(name);
        self.bare.split_whitespace().map(|w| left_out(&name, w)).sum::<Option<u32>>().filter(|_| !self.bare.is_empty()).map(|n| LEFT_OUT + n)
    }
}

/// How many letters lie between those of `word`, which stand in `name` in the
/// same order from the start of a word on: no more than were typed.
fn left_out(name: &str, word: &str) -> Option<u32> {
    let (name, word): (Vec<char>, Vec<char>) = (name.chars().collect(), word.chars().collect());
    let starts = (0..name.len()).filter(|&i| name[i] == word[0] && (i == 0 || !name[i - 1].is_alphanumeric()));
    let holes = |start: usize| {
        let (mut at, mut holes) = (start, 0);
        for c in &word[1..] {
            let next = name[at + 1..].iter().position(|n| n == c)?;
            holes += next;
            at += next + 1;
        }
        // One or two letters say too little to leave some out.
        (holes == 0 || (word.len() > 2 && holes <= word.len())).then_some(holes as u32)
    };
    starts.filter_map(holes).min()
}

/// `name` and `query` are both `fold`ed, or both `bare`.
fn score_words(name: &str, query: &str) -> Option<u32> {
    if query.is_empty() {
        return None;
    }
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(10);
    }
    let words: Vec<&str> = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let asked: Vec<&str> = query.split_whitespace().collect();
    if asked.iter().all(|q| words.iter().any(|w| w.starts_with(q))) {
        return Some(20);
    }
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
    if query.chars().count() > 1 && initials.starts_with(query) {
        return Some(30);
    }
    // One or two letters inside a word match nearly everything.
    (query.chars().count() > 2 && asked.iter().all(|q| name.contains(q))).then_some(50)
}

/// The same for an app: its name, or its program's name typed from the start
/// ("regedit", "services.msc"), which counts a little less.
fn app_score(app: &AppItem, asked: &Asked) -> Option<u32> {
    let program = app.id.rsplit_once('\\').map(|(_, file)| file);
    let typed = program.and_then(|file| asked.score(file)).filter(|s| *s <= 10).map(|s| s + 5);
    asked.score(&app.name).into_iter().chain(typed).min().or_else(|| asked.hurried(&app.name))
}

/// What an app is, in English.
pub fn kind_of_app(id: &str) -> &'static str {
    if steam::game_of(id).is_some() { k!("Game") } else { k!("App") }
}

/// A path's last part, and the folder it is in.
pub fn split_path(path: &str) -> (&str, &str) {
    path.rsplit_once('\\').map_or((path, ""), |(dir, name)| (name, dir))
}

/// The path that was typed or pasted, as "C:\folder\name", or `None` when it is
/// no path. "Copy as path" in Explorer puts quotes around it.
///
/// Only paths on a drive: just looking whether "\\server\file" is there would
/// sign in to that server.
pub fn typed_path(text: &str) -> Option<String> {
    let path = text.trim().trim_matches('"').trim().replace('/', "\\");
    let b = path.as_bytes();
    if !(b.len() > 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\') {
        return None;
    }
    let rest = path[3..].trim_end_matches('\\');
    // What no file's name can have.
    if rest.contains(|c: char| c.is_control() || "<>:\"|?*".contains(c)) {
        return None;
    }
    Some(format!("{}{rest}", &path[..3]))
}

/// What a typed path opens.
fn found_at(path: &str) -> Found {
    let (name, dir) = match split_path(path) {
        // A whole drive.
        ("", _) => (path, ""),
        both => both,
    };
    Found { name: name.into(), detail: short_folder(dir), target: Target::File(path.into()) }
}

/// A folder with its middle left out: the drive and the last two names.
pub fn short_folder(dir: &str) -> String {
    let parts: Vec<&str> = dir.split('\\').collect();
    match parts.as_slice() {
        [drive, _, .., a, b] => format!("{drive}\\…\\{a}\\{b}"),
        _ => dir.to_string(),
    }
}

/// Common requests in the UI language: the whole phrase, so a short fragment
/// does not crowd apps or files out of the list.
const LOCAL_PAGES: &[(Lang, &str, &str)] = &[
    (Lang::ZhCn, "卸载软件", "Installed apps"),
    (Lang::ZhCn, "分辨率", "Display"),
    (Lang::ZhCn, "深色模式", "Colors"),
    (Lang::ZhCn, "壁纸", "Background"),
    (Lang::ZhCn, "音频输出", "Sound"),
    (Lang::ZhCn, "无线网络", "Wi-Fi"),
    (Lang::ZhCn, "节电模式", "Power and battery"),
    (Lang::ZhCn, "字号", "Text size"),
    (Lang::ZhCn, "时区", "Date and time"),
    (Lang::ZhTw, "解除安裝應用程式", "Installed apps"),
    (Lang::ZhTw, "解析度", "Display"),
    (Lang::ZhTw, "深色模式", "Colors"),
    (Lang::ZhTw, "桌布", "Background"),
    (Lang::ZhTw, "音訊輸出", "Sound"),
    (Lang::ZhTw, "聲音輸出", "Sound"),
    (Lang::ZhTw, "無線網路", "Wi-Fi"),
    (Lang::ZhTw, "省電模式", "Power and battery"),
    (Lang::ZhTw, "文字大小", "Text size"),
    (Lang::ZhTw, "時區", "Date and time"),
    (Lang::Vi, "gỡ ứng dụng", "Installed apps"),
    (Lang::Vi, "độ phân giải", "Display"),
    (Lang::Vi, "chế độ tối", "Colors"),
    (Lang::Vi, "hình nền máy tính", "Background"),
    (Lang::Vi, "đầu ra âm thanh", "Sound"),
    (Lang::Vi, "mạng không dây", "Wi-Fi"),
    (Lang::Vi, "tiết kiệm pin", "Power and battery"),
    (Lang::Vi, "cỡ chữ", "Text size"),
    (Lang::Vi, "múi giờ", "Date and time"),
    (Lang::Ru, "удалить программу", "Installed apps"),
    (Lang::Ru, "разрешение экрана", "Display"),
    (Lang::Ru, "тёмная тема", "Colors"),
    (Lang::Ru, "обои", "Background"),
    (Lang::Ru, "вывод звука", "Sound"),
    (Lang::Ru, "беспроводная сеть", "Wi-Fi"),
    (Lang::Ru, "экономия заряда", "Power and battery"),
    (Lang::Ru, "размер шрифта", "Text size"),
    (Lang::Ru, "часовой пояс", "Date and time"),
    (Lang::Ko, "프로그램 제거", "Installed apps"),
    (Lang::Ko, "해상도", "Display"),
    (Lang::Ko, "다크 모드", "Colors"),
    (Lang::Ko, "바탕 화면 배경", "Background"),
    (Lang::Ko, "오디오 출력", "Sound"),
    (Lang::Ko, "무선 네트워크", "Wi-Fi"),
    (Lang::Ko, "배터리 절약", "Power and battery"),
    (Lang::Ko, "글자 크기", "Text size"),
    (Lang::Ko, "시간대", "Date and time"),
    (Lang::Ja, "アンインストール", "Installed apps"),
    (Lang::Ja, "解像度", "Display"),
    (Lang::Ja, "ダークモード", "Colors"),
    (Lang::Ja, "壁紙", "Background"),
    (Lang::Ja, "音声出力", "Sound"),
    (Lang::Ja, "無線lan", "Wi-Fi"),
    (Lang::Ja, "バッテリー節約", "Power and battery"),
    (Lang::Ja, "文字サイズ", "Text size"),
    (Lang::Ja, "タイムゾーン", "Date and time"),
    (Lang::Hi, "ऐप हटाएँ", "Installed apps"),
    (Lang::Hi, "स्क्रीन रिज़ॉल्यूशन", "Display"),
    (Lang::Hi, "डार्क मोड", "Colors"),
    (Lang::Hi, "वॉलपेपर", "Background"),
    (Lang::Hi, "ऑडियो आउटपुट", "Sound"),
    (Lang::Hi, "वाईफाई", "Wi-Fi"),
    (Lang::Hi, "बैटरी सेवर", "Power and battery"),
    (Lang::Hi, "फ़ॉन्ट का आकार", "Text size"),
    (Lang::Hi, "समय क्षेत्र", "Date and time"),
    (Lang::PtBr, "desinstalar programa", "Installed apps"),
    (Lang::PtBr, "resolução", "Display"),
    (Lang::PtBr, "modo escuro", "Colors"),
    (Lang::PtBr, "papel de parede", "Background"),
    (Lang::PtBr, "saída de áudio", "Sound"),
    (Lang::PtBr, "rede sem fio", "Wi-Fi"),
    (Lang::PtBr, "economia de bateria", "Power and battery"),
    (Lang::PtBr, "tamanho da fonte", "Text size"),
    (Lang::PtBr, "fuso horário", "Date and time"),
    (Lang::Es, "desinstalar programa", "Installed apps"),
    (Lang::Es, "resolución", "Display"),
    (Lang::Es, "modo oscuro", "Colors"),
    (Lang::Es, "fondo de pantalla", "Background"),
    (Lang::Es, "salida de audio", "Sound"),
    (Lang::Es, "red inalámbrica", "Wi-Fi"),
    (Lang::Es, "ahorro de batería", "Power and battery"),
    (Lang::Es, "tamaño de letra", "Text size"),
    (Lang::Es, "zona horaria", "Date and time"),
    (Lang::Fr, "désinstaller une application", "Installed apps"),
    (Lang::Fr, "résolution", "Display"),
    (Lang::Fr, "mode sombre", "Colors"),
    (Lang::Fr, "fond d’écran", "Background"),
    (Lang::Fr, "fond d'écran", "Background"),
    (Lang::Fr, "sortie audio", "Sound"),
    (Lang::Fr, "réseau sans fil", "Wi-Fi"),
    (Lang::Fr, "économiseur de batterie", "Power and battery"),
    (Lang::Fr, "taille de police", "Text size"),
    (Lang::Fr, "fuseau horaire", "Date and time"),
    (Lang::De, "programm deinstallieren", "Installed apps"),
    (Lang::De, "auflösung", "Display"),
    (Lang::De, "dunkler modus", "Colors"),
    (Lang::De, "hintergrundbild", "Background"),
    (Lang::De, "audioausgabe", "Sound"),
    (Lang::De, "funknetz", "Wi-Fi"),
    (Lang::De, "energiesparmodus", "Power and battery"),
    (Lang::De, "schriftgröße", "Text size"),
    (Lang::De, "zeitzone", "Date and time"),
    (Lang::Tr, "program kaldır", "Installed apps"),
    (Lang::Tr, "ekran çözünürlüğü", "Display"),
    (Lang::Tr, "koyu mod", "Colors"),
    (Lang::Tr, "duvar kağıdı", "Background"),
    (Lang::Tr, "ses çıkışı", "Sound"),
    (Lang::Tr, "kablosuz ağ", "Wi-Fi"),
    (Lang::Tr, "pil tasarrufu", "Power and battery"),
    (Lang::Tr, "yazı boyutu", "Text size"),
    (Lang::Tr, "saat dilimi", "Date and time"),
    (Lang::He, "הסרת תוכנה", "Installed apps"),
    (Lang::He, "רזולוציה", "Display"),
    (Lang::He, "מצב כהה", "Colors"),
    (Lang::He, "טפט", "Background"),
    (Lang::He, "פלט שמע", "Sound"),
    (Lang::He, "רשת אלחוטית", "Wi-Fi"),
    (Lang::He, "חיסכון בסוללה", "Power and battery"),
    (Lang::He, "גודל גופן", "Text size"),
    (Lang::He, "אזור זמן", "Date and time"),
];

/// The page such a phrase asks for. Accents need not be typed ("do phan giai"),
/// but two phrases that differ only in them stay apart.
fn local_page(lang: Lang, query: &str) -> Option<&'static str> {
    let asked = Asked::new(query);
    let here = || LOCAL_PAGES.iter().filter(move |(l, ..)| *l == lang);
    let found = here().find(|(_, words, _)| fold(words) == asked.folded).or_else(|| here().find(|(_, words, _)| bare(words) == asked.bare));
    found.map(|(.., page)| *page)
}

#[cfg(test)]
fn rank(apps: &[AppItem], files: &[String], query: &str) -> Vec<Found> {
    rank_in(apps, files, query, Lang::En)
}

#[cfg(test)]
fn rank_in(apps: &[AppItem], files: &[String], query: &str, lang: Lang) -> Vec<Found> {
    rank_with(apps, files, query, &Offers::default(), lang)
}

/// Whether `f` is called what was typed, all of it.
fn is_whole(f: &Found, asked: &Asked) -> bool {
    matches!(f.target, Target::App(_) | Target::File(_)) && bare(&f.name) == asked.bare
}

/// The open windows whose title answers `asked`. The name of an app found
/// already doesn't count: its windows stand below it.
fn windows_by_title(titles: &[(isize, String)], asked: &Asked, apps: &[&str]) -> Vec<(u32, Found)> {
    if asked.bare.chars().count() < TITLE_FROM {
        return Vec::new();
    }
    let apps: Vec<String> = apps.iter().map(|a| bare(a)).filter(|a| !a.is_empty()).collect();
    let own = |title: &str| apps.iter().fold(bare(title), |t, a| t.replace(a.as_str(), " "));
    let found = titles.iter().filter_map(|(h, title)| {
        let s = asked.score(title).filter(|_| score_words(own(title).trim(), &asked.bare).is_some())?;
        Some((s + COMMAND_AFTER, Found { name: title.clone(), detail: k!("Open window").into(), target: Target::Window(*h) }))
    });
    found.take(MOST_TITLES).collect()
}

/// The results for `query`, the best first. `files` are paths that already
/// match, the newest first; `lang`: the language shown.
pub fn rank_with(apps: &[AppItem], files: &[String], query: &str, offers: &Offers, lang: Lang) -> Vec<Found> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    // A path is that file or nothing: no guesses, and no row that would send
    // it to the web.
    if let Some(path) = typed_path(query) {
        return files.iter().filter(|f| **f == path).map(|f| found_at(f)).collect();
    }
    let asked = Asked::new(query);
    let of_apps: Vec<(u32, Found)> = apps
        .iter()
        .filter_map(|a| Some((app_score(a, &asked)?, Found { name: a.name.clone(), detail: kind_of_app(&a.id).into(), target: Target::App(a.id.clone()) })))
        .collect();
    let of_windows = windows_by_title(&offers.titles, &asked, &of_apps.iter().map(|(_, f)| f.name.as_str()).collect::<Vec<_>>());
    // Its name in the language shown, or in English; what it is also called
    // counts a little less.
    let named = |name: &str| asked.score(tr(name)).into_iter().chain(asked.score(name)).min();
    let called = |also: &str| also.split(',').filter(|w| !w.is_empty()).filter_map(|w| asked.score(w)).min().map(|s| s + 5);
    let local = local_page(lang, query);
    let of_pages = PAGES.iter().filter_map(|p| {
        let alias = if local == Some(p.name) { Some(5) } else { None };
        let s = named(p.name).into_iter().chain(alias).min().or_else(|| called(p.also))?;
        Some((s + PAGE_AFTER, Found { name: p.name.into(), detail: k!("Settings").into(), target: Target::Page(p.address) }))
    });
    let of_tools = TOOLS.iter().filter_map(|p| {
        let s = named(p.name).or_else(|| called(p.also))?;
        // Looked for last: some are missing from some Windows.
        pages::tool_path(p.address)?;
        Some((s + PAGE_AFTER, Found { name: p.name.into(), detail: k!("Windows tool").into(), target: Target::Page(p.address) }))
    });
    let of_commands = words::commands(offers).into_iter().filter_map(|c| {
        let s = named(c.name()).or_else(|| called(c.also_in(lang)).into_iter().chain(called(c.also())).min())?;
        Some((s + COMMAND_AFTER, Found { name: c.shown(), detail: c.detail().into(), target: Target::Do(c) }))
    });
    // Windows' own folders by the names they have here, also where the index
    // doesn't know them.
    let of_folders = pages::FOLDERS.iter().filter_map(|p| {
        let s = named(p.name).or_else(|| called(p.also))?;
        Some((s + PAGE_AFTER, Found { name: tr(p.name).into(), detail: String::new(), target: Target::File(p.address.into()) }))
    });
    let of_folders: Vec<(u32, Found)> = of_folders.filter(|_| offers.commands).collect();
    let home = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
    let twice = |path: &str| {
        let (name, dir) = split_path(path);
        !of_folders.is_empty() && dir.to_lowercase() == home && pages::FOLDERS.iter().any(|p| p.name.eq_ignore_ascii_case(name))
    };
    let mut seen: HashMap<String, usize> = HashMap::new();
    let of_files = files.iter().filter(|p| !twice(p)).filter_map(|path| {
        let (name, dir) = split_path(path);
        let times = seen.entry(name.to_lowercase()).or_default();
        *times += 1;
        // A file's whole name is no better than the start of an app's.
        let s = asked.score(name).unwrap_or(40).max(10);
        (*times <= SAME_NAME).then(|| (s + FILE_AFTER, Found { name: name.into(), detail: short_folder(dir), target: Target::File(path.clone()) }))
    });
    let mut all: Vec<(u32, Found)> = of_apps.into_iter().chain(of_pages).chain(of_tools).chain(of_commands).chain(of_windows).chain(of_files).collect();
    all.extend(of_folders);
    // What is open or pinned comes before its equals; else they keep their order
    // (files: the newest first).
    all.sort_by_key(|(s, f)| (*s, !offers.is_near(&f.target)));
    all.truncate(MOST);
    let mut all: Vec<Found> = all.into_iter().map(|(_, f)| f).collect();
    let answer = calc::answer(query).map(|a| Found { name: format!("= {}", a.shown), detail: k!("Copy").into(), target: Target::Answer(a.copied) });
    let timer = words::timer(query).filter(|_| offers.commands).map(Command::Timer).map(|c| Found { name: c.shown(), detail: c.detail().into(), target: Target::Do(c) });
    let site = words::site(query, lang).map(|s| Found { name: format!("{}: {}", s.name, s.words), detail: k!("Website").into(), target: Target::Site { address: s.address, sure: s.sure } });
    let page = words::address(query).map(|(address, sure)| Found { name: query.into(), detail: k!("Open in the browser").into(), target: Target::Site { address, sure } });
    let (sure, unsure): (Vec<Found>, Vec<Found>) = site.into_iter().chain(page).partition(|f| matches!(f.target, Target::Site { sure: true, .. }));
    // What can mean nothing else goes before all others, but for a name typed whole.
    let whole = (timer.is_some() || !sure.is_empty()).then(|| all.iter().position(|f| is_whole(f, &asked))).flatten().map(|i| all.remove(i));
    let web = Found { name: trf("Search the web for “{}”", &[&query]), detail: offers.engine.name().into(), target: Target::Web(query.into()) };
    answer.into_iter().chain(whole).chain(timer).chain(sure).chain(all).chain([web]).chain(unsure).collect()
}

/// `found` with each app's open windows below it, and none of them twice.
pub fn with_windows(found: Vec<Found>, windows: &HashMap<String, running::Open>) -> Vec<Found> {
    let mut out = Vec::with_capacity(found.len());
    let below: Vec<isize> = found.iter().filter_map(|f| if let Target::App(id) = &f.target { windows.get(id) } else { None }).flat_map(|o| o.listed.iter().map(|(h, _)| *h)).collect();
    for f in found {
        if matches!(&f.target, Target::Window(h) if below.contains(h)) {
            continue;
        }
        let open = match &f.target {
            Target::App(id) => windows.get(id),
            _ => None,
        };
        out.push(f);
        let rows = open.into_iter().flat_map(|o| &o.listed);
        out.extend(rows.map(|(h, title)| Found { name: title.clone(), detail: String::new(), target: Target::Window(*h) }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> AppItem {
        AppItem { name: name.into(), id: format!("id-{name}") }
    }

    #[test]
    fn turkish_names_are_found_typed_in_either_case() {
        for (name, typed) in [("İpuçları", "ipuçları"), ("IŞIK", "ışık"), ("Işık", "IŞIK"), ("ısı", "ISI")] {
            assert_eq!(score(name, typed), Some(0), "{name} {typed}");
        }
        assert_eq!(score("İş Bankası", "iş"), Some(10));
        assert_eq!(rank(&[app("İpuçları")], &[], "ipuç")[0].name, "İpuçları");
    }

    #[test]
    fn what_is_open_or_pinned_comes_first_among_equals() {
        let apps = [app("Notepad"), app("Notion"), AppItem { name: "Notes".into(), id: "{6D809377}\\Maker\\Notes.exe".into() }];
        let first = |near: &[&str], q: &str| {
            let offers = Offers { near: near.iter().map(|s| s.to_string()).collect(), ..Offers::default() };
            rank_with(&apps, &[], q, &offers, Lang::En)[0].name.clone()
        };
        assert_eq!(first(&[], "not"), "Notepad");
        assert_eq!(first(&["id-notion"], "not"), "Notion");
        assert_eq!(first(&["notes.exe"], "not"), "Notes", "an open one is known by its program");
        assert_eq!(first(&["id-notion"], "notepad"), "Notepad", "a better match stays better");
    }

    #[test]
    fn windows_own_folders_are_found_by_their_names() {
        let offers = Offers { commands: true, ..Offers::default() };
        let has = |q: &str, lang| rank_with(&[], &[], q, &offers, lang).iter().any(|f| f.target == Target::File("shell:Downloads".into()));
        assert!(has("downl", Lang::En) && has("Downloads", Lang::Vi) && !has("music", Lang::En));
        // The index may know it too: it stands there once.
        let path = format!("{}\\Downloads", std::env::var("USERPROFILE").unwrap_or_default());
        let found = rank_with(&[], &[path], "downloads", &offers, Lang::En);
        assert_eq!(found.iter().filter(|f| matches!(f.target, Target::File(_))).count(), 1);
    }

    #[test]
    fn the_closer_the_name_the_better_the_score() {
        let s = |q| score("Visual Studio Code", q);
        assert_eq!(s("visual studio code"), Some(0));
        assert!(s("vis") < s("code") && s("code") < s("vsc") && s("vsc") < s("udio"));
        assert!(s("stu co").is_some());
        assert_eq!((s("xyz"), s(""), s("  ")), (None, None, None));
        // Two letters somewhere inside are no match.
        assert_eq!(s("di"), None);
    }

    #[test]
    fn a_sum_is_answered_first_and_words_are_not() {
        let r = rank(&[app("Calculator")], &[], "6*7");
        assert_eq!((r[0].name.as_str(), &r[0].target), ("= 42", &Target::Answer("42".into())));
        assert_eq!(rank(&[], &[], "15% of 80")[0].name, "= 12");
        assert!(rank(&[app("Calculator")], &[], "calc").iter().all(|f| !matches!(f.target, Target::Answer(_))));
    }

    #[test]
    fn letters_beyond_english_match_too() {
        assert_eq!(score("Éditeur", "éd"), Some(10));
        assert_eq!(score("ক্যালকুলেটর", "ক্যাল"), Some(10));
    }

    #[test]
    fn an_app_stands_before_a_file_of_the_same_name_and_the_web_is_last() {
        let files = ["D:\\a\\notes.txt".to_string(), "D:\\b\\Notepad guide.pdf".to_string()];
        let r = rank(&[app("Paint"), app("Notepad")], &files, "note");
        let kinds: Vec<&str> = r.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(kinds, ["Notepad", "notes.txt", "Notepad guide.pdf", "Search the web for “note”"]);
        assert_eq!(r[1].detail, "D:\\a");
    }

    #[test]
    fn files_of_one_name_dont_push_out_the_settings_page() {
        let files: Vec<String> = (0..20).map(|i| format!("D:\\{i}\\Bluetooth")).collect();
        let r = rank(&[], &files, "bluetooth");
        assert_eq!(r[0].target, Target::Page("ms-settings:bluetooth"));
        assert_eq!(r.iter().filter(|f| f.name == "Bluetooth").count(), 2);
    }

    #[test]
    fn long_folders_keep_their_ends() {
        assert_eq!(short_folder("D:\\a"), "D:\\a");
        assert_eq!(short_folder("D:\\a\\b"), "D:\\a\\b");
        assert_eq!(short_folder("D:\\a\\b\\c\\d"), "D:\\…\\c\\d");
    }

    #[test]
    fn settings_pages_are_found_by_what_people_call_them() {
        let first = |q: &str| rank(&[], &[], q)[0].target.clone();
        assert_eq!(first("bluetooth"), Target::Page("ms-settings:bluetooth"));
        assert_eq!(first("wifi"), Target::Page("ms-settings:network-wifi"));
        assert_eq!(first("uninstall"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(first("microphone"), Target::Page(crate::taskbar::tray::MIC_SETTINGS));
    }

    #[test]
    fn windows_tools_are_found_by_name_and_by_what_people_type() {
        let first = |q: &str| rank_in(&[], &[], q, Lang::En)[0].clone();
        for (typed, address) in [
            ("device manager", "devmgmt.msc"),
            ("devmgmt", "devmgmt.msc"),
            ("disk management", "diskmgmt.msc"),
            ("environment variables", "SystemPropertiesAdvanced.exe"),
            ("windows features", "OptionalFeatures.exe"),
            ("add or remove programs", "ms-settings:appsfeatures"),
            ("ncpa.cpl", "ncpa.cpl"),
        ] {
            assert_eq!(first(typed).target, Target::Page(address), "{typed}");
        }
        assert_eq!(first("device manager").detail, "Windows tool");
    }

    #[test]
    fn an_app_is_found_by_its_programs_name() {
        let regedit = AppItem { name: "Registry Editor".into(), id: r"{F38BF404}\regedit.exe".into() };
        let store = AppItem { name: "Photos".into(), id: "Microsoft.Photos_8wek!App".into() };
        let apps = [regedit, store];
        assert_eq!(rank_in(&apps, &[], "regedit", Lang::En)[0].name, "Registry Editor");
        assert_eq!(app_score(&apps[0], &Asked::new("exe")), None, "not by what every program has");
        assert_eq!(app_score(&apps[1], &Asked::new("wek")), None);
    }

    #[test]
    fn accents_need_not_be_typed_but_count_when_they_are() {
        for (typed, name) in [("tro choi", "Trò chơi"), ("cai dat", "Cài đặt"), ("ung dung", "Ứng dụng"), ("duong", "Đường"), ("zrodlo", "Źródło"), ("dorde", "Đorđe"), ("bao cao", "báo cáo.docx"), ("quan ly tac vu", "Trình quản lý tác vụ")] {
            assert!(score(name, typed).is_some(), "{typed}");
        }
        assert_eq!((score("Trò chơi", "trò chơi"), score("Trò chơi", "tro choi")), (Some(0), Some(1)));
        // Typed with other accents it is still found, behind the one meant.
        let names = |q| rank(&[app("Mà"), app("Má"), app("Ma")], &[], q).into_iter().map(|f| f.name).take(3).collect::<Vec<_>>();
        assert_eq!(names("má"), ["Má", "Mà", "Ma"]);
        assert_eq!(names("ma"), ["Ma", "Mà", "Má"], "the plain one first, the others as they came");
        assert_eq!(score("Trò chơi", "trà"), None);
    }

    #[test]
    fn letters_can_be_left_out_of_an_apps_name() {
        let apps = ["Visual Studio Code", "Discord", "Disk Cleanup", "Microsoft Edge", "Settings", "Paint 3D", "Notepad++", "Trò chơi", "PowerPoint"].map(app);
        let first = |q: &str| rank(&apps, &[], q)[0].name.clone();
        for (typed, name) in [("dscrd", "Discord"), ("disc", "Discord"), ("vsc", "Visual Studio Code"), ("edge mic", "Microsoft Edge"), ("ntpd", "Notepad++"), ("trochoi", "Trò chơi"), ("pwrpnt", "PowerPoint"), ("vsl code", "Visual Studio Code")] {
            assert_eq!(first(typed), name, "{typed}");
        }
        assert_eq!(rank(&apps, &[], "qqq").len(), 1, "only the web");
        // They come last, and files are never found like this.
        let r = rank(&[app("Discord"), app("Dscrd tool")], &["D:\\Discord.txt".into()], "dscrd");
        assert_eq!(r.iter().map(|f| f.name.as_str()).take(3).collect::<Vec<_>>(), ["Dscrd tool", "Discord.txt", "Discord"], "the file is Windows' own find");
        assert_eq!((left_out("discord", "ds"), left_out("a b c d e f g", "ag")), (None, None));
    }

    #[test]
    fn the_same_words_always_give_the_same_order() {
        let apps: Vec<AppItem> = ["Ảnh", "Anh A", "Anh B", "Ánh sáng", "Anh", "Máy ảnh"].map(app).into();
        let once = rank(&apps, &[], "anh");
        assert_eq!(once.iter().map(|f| f.name.as_str()).take(6).collect::<Vec<_>>(), ["Anh", "Ảnh", "Anh A", "Anh B", "Ánh sáng", "Máy ảnh"]);
        for _ in 0..5 {
            assert_eq!(rank(&apps, &[], "anh"), once);
        }
    }

    fn all_offers() -> Offers {
        let can = power::Can { sleep: true, standby: false, hibernate: false };
        Offers { commands: true, can, tabs: vec![PanelId::Notes, PanelId::Widgets], focus_ms: 1_500_000, timer: false, engine: Engine::Bing, ..Offers::default() }
    }

    fn with(apps: &[AppItem], files: &[&str], query: &str, lang: Lang) -> Vec<Found> {
        rank_with(apps, &files.iter().map(|f| f.to_string()).collect::<Vec<_>>(), query, &all_offers(), lang)
    }

    #[test]
    fn a_page_asked_for_by_its_word_comes_first_but_for_an_app_of_that_name() {
        let apps = [app("YT Music"), app("Notepad")];
        assert_eq!(with(&apps, &[], "yt lofi", Lang::En)[0].name, "YouTube: lofi");
        assert_eq!(with(&apps, &[], "yt music", Lang::En)[0].name, "YT Music");
        assert_eq!(with(&apps, &[], "yt music", Lang::En)[1].name, "YouTube: music");
        // What may be ordinary words stands below the web.
        let r = with(&apps, &["D:\\so sánh giá.xlsx"], "so sánh giá", Lang::Vi);
        assert_eq!(r[0].target, Target::File("D:\\so sánh giá.xlsx".into()));
        assert!(matches!(r[r.len() - 2].target, Target::Web(_)) && matches!(r[r.len() - 1].target, Target::Site { sure: false, .. }));
        assert_eq!(r[r.len() - 2].detail, "Bing");
    }

    #[test]
    fn an_address_opens_and_a_file_of_that_name_goes_before_it() {
        let r = with(&[], &[], "vnexpress.net", Lang::Vi);
        assert_eq!(r[0].target, Target::Site { address: "https://vnexpress.net".into(), sure: true });
        let r = with(&[], &["D:\\src\\main.rs"], "main.rs", Lang::En);
        assert_eq!(r[0].target, Target::File("D:\\src\\main.rs".into()));
        assert_eq!(with(&[], &["D:\\example.com"], "example.com", Lang::En)[0].target, Target::File("D:\\example.com".into()));
    }

    #[test]
    fn a_timer_and_a_time_of_focus_are_started_and_stopped_from_here() {
        let first = |q: &str, offers: &Offers, lang| rank_with(&[], &[], q, offers, lang)[0].target.clone();
        let (idle, runs) = (all_offers(), Offers { timer: true, ..all_offers() });
        assert_eq!(first("hen gio 10 phut", &idle, Lang::Vi), Target::Do(Command::Timer(600_000)));
        assert_eq!(first("tập trung", &idle, Lang::Vi), Target::Do(Command::Focus(1_500_000)));
        assert_eq!(first("focus", &idle, Lang::Vi), Target::Do(Command::Focus(1_500_000)));
        assert_eq!(first("stop the timer", &runs, Lang::En), Target::Do(Command::StopTimer));
        assert_eq!(first("tắt hẹn giờ", &runs, Lang::Vi), Target::Do(Command::StopTimer));
        let of = |offers: &Offers| rank_with(&[], &[], "stop the timer", offers, Lang::En).iter().any(|f| f.target == Target::Do(Command::StopTimer));
        assert!(!of(&idle), "there is none to stop");
        assert!(rank(&[], &[], "timer 10").iter().all(|f| !matches!(f.target, Target::Do(_))), "until Search has looked what there is");
    }

    #[test]
    fn commands_are_found_in_english_and_in_the_language_shown() {
        use power::Power;
        let first = |q: &str, lang| with(&[app("Paint")], &[], q, lang)[0].target.clone();
        for (typed, p) in [("lock", Power::Lock), ("sleep", Power::Sleep), ("restart", Power::Restart), ("reboot", Power::Restart), ("shut", Power::ShutDown), ("turn off", Power::ShutDown), ("log out", Power::SignOut)] {
            assert_eq!(first(typed, Lang::En), Target::Do(Command::Power(p)), "{typed}");
        }
        assert_eq!(first("tat nguon", Lang::Vi), Target::Do(Command::Power(Power::ShutDown)));
        assert_eq!(first("chup man hinh", Lang::Vi), Target::Do(Command::Screenshot));
        assert_eq!(first("screenshot", Lang::Vi), Target::Do(Command::Screenshot));
        assert_eq!(first("eyedropper", Lang::En), Target::Do(Command::Colour));
        assert_eq!(first("notes", Lang::En), Target::Do(Command::Tab(PanelId::Notes)));
        assert_eq!(first("weather", Lang::En), Target::Do(Command::Tab(PanelId::Widgets)));
        assert!(with(&[], &[], "hibernate", Lang::En).iter().all(|f| !matches!(f.target, Target::Do(_))), "this PC can't");
        // An app of that name goes before it.
        assert!(matches!(with(&[app("Lock")], &[], "lock", Lang::En)[0].target, Target::App(_)));
        assert!(with(&[], &[], "halong settings", Lang::En).iter().any(|f| f.target == Target::Do(Command::Settings)));
    }

    #[test]
    fn a_window_is_found_by_its_title_once_three_letters_are_typed() {
        let offers = Offers { titles: vec![(7, "Budget 2026 - Excel".into()), (8, "Kế hoạch - Notepad".into())], ..all_offers() };
        let find = |apps: &[AppItem], q: &str| rank_with(apps, &[], q, &offers, Lang::En);
        let windows = |r: &[Found]| r.iter().filter_map(|f| if let Target::Window(h) = f.target { Some(h) } else { None }).collect::<Vec<_>>();
        assert_eq!(windows(&find(&[], "budget")), [7]);
        assert_eq!(find(&[], "budget")[0].detail, "Open window");
        assert_eq!(windows(&find(&[], "ke hoach")), [8]);
        assert!(windows(&find(&[], "bu")).is_empty(), "two letters are in every title");
        // By the app's name its windows stand below the app, not beside it.
        assert!(windows(&find(&[app("Excel")], "excel")).is_empty());
        let r = with_windows(find(&[AppItem { name: "Budget".into(), id: "b".into() }], "budget"), &HashMap::from([("b".to_string(), running::Open { running: true, listed: vec![(7, "Budget 2026 - Excel".into()), (9, "x".into())] })]));
        assert_eq!(windows(&r), [7, 9], "and none twice");
    }

    #[test]
    fn nothing_typed_finds_nothing_and_long_lists_are_cut() {
        assert!(rank(&[app("Paint")], &[], " ").is_empty());
        let many: Vec<AppItem> = (0..40).map(|i| app(&format!("Paint {i}"))).collect();
        assert_eq!(rank(&many, &[], "paint").len(), MOST + 1);
    }

    #[test]
    fn a_path_is_known_however_it_was_copied() {
        let same = Some("C:\\My files\\a.pdf".to_string());
        for typed in ["C:\\My files\\a.pdf", "C:/My files/a.pdf", " \"C:\\My files\\a.pdf\" ", "C:\\My files\\a.pdf\\"] {
            assert_eq!(typed_path(typed), same, "{typed}");
        }
        assert_eq!(typed_path("d:/"), Some("d:\\".into()));
    }

    #[test]
    fn other_words_and_other_computers_are_no_path() {
        for typed in ["", "c", "C:", "C:a.txt", "report.pdf", "6/2", "\\\\server\\a.txt", "//server/a.txt", "\\\\?\\C:\\a.txt", "\\\\.\\C:", "https://a.com/b", "file:///C:/a.txt", "C:\\a.txt C:\\b.txt", "C:\\a*.txt"] {
            assert_eq!(typed_path(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_typed_path_finds_that_file_alone_and_never_the_web() {
        let path = "C:\\a\\b\\c\\report.pdf".to_string();
        let r = rank(&[app("Report")], std::slice::from_ref(&path), "\"C:/a/b/c/report.pdf\"");
        assert_eq!(r, [Found { name: "report.pdf".into(), detail: "C:\\…\\b\\c".into(), target: Target::File(path) }]);
        assert_eq!(rank(&[app("Report")], &[], "C:\\a\\report.pdf"), []);
        assert_eq!(rank(&[], &["C:\\".into()], "C:\\")[0].name, "C:\\");
    }

    #[test]
    fn a_path_splits_into_name_and_folder() {
        assert_eq!(split_path("C:\\a\\b.txt"), ("b.txt", "C:\\a"));
        assert_eq!(split_path("b.txt"), ("b.txt", ""));
    }

    #[test]
    fn tr_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Tr)[0].target.clone();
        assert_eq!(page("program kaldır"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("ekran çözünürlüğü"), Target::Page("ms-settings:display"));
        assert_eq!(page("saat dilimi"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn he_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::He)[0].target.clone();
        assert_eq!(page("הסרת תוכנה"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("רזולוציה"), Target::Page("ms-settings:display"));
        assert_eq!(page("אזור זמן"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn de_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::De)[0].target.clone();
        assert_eq!(page("programm deinstallieren"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("auflösung"), Target::Page("ms-settings:display"));
        assert_eq!(page("zeitzone"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn fr_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Fr)[0].target.clone();
        assert_eq!(page("désinstaller une application"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("résolution"), Target::Page("ms-settings:display"));
        assert_eq!(page("fuseau horaire"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn es_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Es)[0].target.clone();
        assert_eq!(page("desinstalar programa"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("resolución"), Target::Page("ms-settings:display"));
        assert_eq!(page("zona horaria"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn ptbr_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::PtBr)[0].target.clone();
        assert_eq!(page("desinstalar programa"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("resolução"), Target::Page("ms-settings:display"));
        assert_eq!(page("fuso horário"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn hi_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Hi)[0].target.clone();
        assert_eq!(page("ऐप हटाएँ"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("स्क्रीन रिज़ॉल्यूशन"), Target::Page("ms-settings:display"));
        assert_eq!(page("समय क्षेत्र"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn ja_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Ja)[0].target.clone();
        assert_eq!(page("アンインストール"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("解像度"), Target::Page("ms-settings:display"));
        assert_eq!(page("タイムゾーン"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn ko_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Ko)[0].target.clone();
        assert_eq!(page("프로그램 제거"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("해상도"), Target::Page("ms-settings:display"));
        assert_eq!(page("시간대"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn ru_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Ru)[0].target.clone();
        assert_eq!(page("удалить программу"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("разрешение экрана"), Target::Page("ms-settings:display"));
        assert_eq!(page("часовой пояс"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn vi_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::Vi)[0].target.clone();
        assert_eq!(page("gỡ ứng dụng"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("độ phân giải"), Target::Page("ms-settings:display"));
        assert_eq!(page("múi giờ"), Target::Page("ms-settings:dateandtime"));
        // As most people type it.
        for (typed, address) in [("go ung dung", "ms-settings:appsfeatures"), ("do phan giai", "ms-settings:display"), ("che do toi", "ms-settings:colors"), ("Mui Gio", "ms-settings:dateandtime"), ("co chu", "ms-settings:easeofaccess-display")] {
            assert_eq!(page(typed), Target::Page(address), "{typed}");
        }
    }

    #[test]
    fn zhcn_phrases_open_the_expected_settings_pages() {
        let page = |q| rank_in(&[], &[], q, Lang::ZhCn)[0].target.clone();
        assert_eq!(page("卸载软件"), Target::Page("ms-settings:appsfeatures"));
        assert_eq!(page("分辨率"), Target::Page("ms-settings:display"));
        assert_eq!(page("时区"), Target::Page("ms-settings:dateandtime"));
    }

    #[test]
    fn an_exact_app_match_stays_ahead_of_a_local_settings_alias() {
        let r = rank_in(&[app("Koyu Mod")], &[], "  KOYU MOD ", Lang::Tr);
        assert!(matches!(r[0].target, Target::App(_)));
        assert_eq!(r[1].target, Target::Page("ms-settings:colors"));
        assert_eq!(r.last().unwrap().target, Target::Web("KOYU MOD".into()));
        assert_eq!(local_page(Lang::En, "koyu mod"), None);
        assert_eq!(local_page(Lang::Tr, "koyu"), None);
        assert_eq!(local_page(Lang::Tr, "SAAT DİLİMİ"), Some("Date and time"));
        assert_eq!(local_page(Lang::Fr, "fond d'écran"), Some("Background"));
    }
}
