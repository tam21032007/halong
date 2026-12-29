//! Limits from anywhere: a JSON file or an address of the user's own, in the
//! format of `usage::own`. Files are named in the settings
//! (`[limits] sources`). An address can hold a secret, and config.toml goes
//! into backups as it is, so addresses are kept sealed for this Windows user
//! in `data\limits.json`, as the calendars' links are.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use smooth_core::config::{Ai, Seat};
use smooth_core::usage::{self, Plan};

use crate::clipboard::secret;
use crate::net::{self, Net};
use crate::settings::edit::toml_string;
use crate::{kept, log};

/// What Settings gives to copy.
pub const EXAMPLE: &str = r#"{
  "name": "Budget",
  "windows": [{ "label": "Tokens", "used": 40, "of": 200, "resets_at": "2027-02-01", "minutes": 43200 }]
}"#;

/// How often a page is asked for again: a little under five minutes, so that
/// a reading each minute finds it due.
const EVERY: Duration = Duration::from_secs(290);
const MOST: usize = 8;
const LONGEST: usize = 2048;
/// A longer answer is refused.
const MOST_BYTES: u32 = 1 << 20;

/// One address as kept on disk.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    id: u32,
    /// The address, sealed.
    link: String,
}

struct Address {
    /// Its accounts are named by it in the settings, never by the address.
    id: u32,
    link: String,
    plans: Vec<Plan>,
    /// Accounts found the last time; `None` before.
    count: Option<usize>,
    asked: Option<Instant>,
}

/// An address as Settings shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub id: u32,
    pub host: String,
    pub count: Option<usize>,
}

/// Where adding a source stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Check {
    #[default]
    Idle,
    Checking,
    /// This many accounts are in there.
    Found(usize),
    /// Neither a file's path nor an address.
    Nothing,
    NotHttps,
    NoFile,
    NoLimits,
    NoAnswer,
    Already,
    TooMany,
}

#[derive(Default)]
struct State {
    /// The addresses were read from disk.
    loaded: bool,
    list: Vec<Address>,
    check: Check,
}

static STATE: Mutex<State> = Mutex::new(State { loaded: false, list: Vec::new(), check: Check::Idle });

fn state() -> std::sync::MutexGuard<'static, State> {
    let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if !s.loaded {
        s.loaded = true;
        // A test never looks at what is really there.
        if !cfg!(test) {
            s.list = load(&file());
        }
    }
    s
}

fn file() -> PathBuf {
    crate::config::data_dir().join("limits.json")
}

fn address(id: u32, link: String) -> Address {
    Address { id, link, plans: Vec::new(), count: None, asked: None }
}

fn load(file: &Path) -> Vec<Address> {
    let kept: Vec<Kept> = kept::load(file);
    kept.into_iter().filter_map(|k| Some(address(k.id, secret::unseal(&k.link).filter(|l| is_address(l))?))).collect()
}

/// False: one couldn't be sealed or the file not written, and nothing changed.
fn save(file: &Path, list: &[Address]) -> bool {
    let kept: Option<Vec<Kept>> = list.iter().map(|a| Some(Kept { id: a.id, link: secret::seal(&a.link)? })).collect();
    let Some(kept) = kept else {
        // Never the address itself.
        log::debug("sealing an address of limits failed: it isn't kept");
        return false;
    };
    kept::save(file, &kept).inspect_err(|e| log::debug(&format!("keeping the addresses of limits failed: {e}"))).is_ok()
}

/// Meant as an address, whether it works or not.
pub fn is_address(source: &str) -> bool {
    source.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"))
}

/// What somebody copied, as a source.
#[derive(Debug, PartialEq)]
enum Source {
    Address(String),
    File(String),
}

fn source(text: &str) -> Result<Source, Check> {
    // Explorer copies paths in quotes.
    let t = text.trim().trim_matches('"').trim();
    if t.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
        return Err(Check::NotHttps);
    }
    if is_address(t) {
        let rest = &t[8..];
        let fine = t.len() <= LONGEST && !t.chars().any(char::is_whitespace) && host(t).contains('.') && !rest.starts_with(['/', '.', '?', '#']);
        return if fine { Ok(Source::Address(format!("https://{rest}"))) } else { Err(Check::Nothing) };
    }
    let path = Path::new(t);
    if t.contains(['\r', '\n']) || !path.is_absolute() {
        return Err(Check::Nothing);
    }
    // Whether one on the network is there can take many seconds to find out, and
    // the island and the dock would stand still: the thread that reads it sees.
    let there = !crate::taskbar::jumplist::on_this_pc(t) || path.is_file();
    if there { Ok(Source::File(t.into())) } else { Err(Check::NoFile) }
}

/// Whose page it is: all of an address that is ever shown.
fn host(link: &str) -> &str {
    let rest = link.get(8..).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
    let host = rest.rsplit('@').next().unwrap_or("");
    host.split(':').next().unwrap_or("")
}

fn room_for(list: &[Address], link: &str) -> Result<(), Check> {
    match () {
        _ if list.iter().any(|a| a.link == link) => Err(Check::Already),
        _ if list.len() >= MOST => Err(Check::TooMany),
        _ => Ok(()),
    }
}

fn free_id(list: &[Address]) -> u32 {
    list.iter().map(|a| a.id).max().unwrap_or(0) + 1
}

/// What the accounts of address `id` are called, before their name.
fn from(id: u32) -> String {
    format!("address {id}")
}

fn fetch(link: &str, id: u32) -> Result<Vec<Plan>, Check> {
    let net = Net::new().map_err(|_| Check::NoAnswer)?;
    let bytes = net.bytes_up_to(link, MOST_BYTES).map_err(|_| Check::NoAnswer)?.ok_or(Check::NoAnswer)?;
    let plans = usage::own(String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}'), &from(id), super::limits::now());
    if plans.is_empty() { Err(Check::NoLimits) } else { Ok(plans) }
}

/// Whether there is an address to ask.
pub fn any() -> bool {
    !state().list.is_empty()
}

/// Asks the pages that are due; whether any was.
pub fn ask() -> bool {
    let due: Vec<(u32, String)> = state().list.iter().filter(|a| a.asked.is_none_or(|t| t.elapsed() >= EVERY)).map(|a| (a.id, a.link.clone())).collect();
    for (id, link) in &due {
        let got = fetch(link, *id);
        if got.is_err() {
            log::debug(&format!("limits from address {id} couldn't be read"));
        }
        // It may have been removed meanwhile.
        if let Some(a) = state().list.iter_mut().find(|a| a.id == *id) {
            a.asked = Some(Instant::now());
            match got {
                Ok(plans) => (a.count, a.plans) = (Some(plans.len()), plans),
                Err(Check::NoLimits) => (a.count, a.plans) = (Some(0), Vec::new()),
                // Without an answer the last numbers stay, with their age.
                Err(_) => {}
            }
        }
    }
    !due.is_empty()
}

/// What the pages said last.
pub fn plans() -> Vec<Plan> {
    state().list.iter().flat_map(|a| a.plans.clone()).collect()
}

pub fn addresses() -> Vec<Shown> {
    #[cfg(test)]
    if let Some((made_up, _)) = PRETEND.with_borrow(Clone::clone) {
        return made_up;
    }
    state().list.iter().map(|a| Shown { id: a.id, host: host(&a.link).into(), count: a.count }).collect()
}

pub fn check() -> Check {
    #[cfg(test)]
    if let Some((_, made_up)) = PRETEND.with_borrow(Clone::clone) {
        return made_up;
    }
    state().check
}

/// Adds what was copied. A file comes back, for the list in the settings; an
/// address is asked first and kept here if there are limits behind it.
pub fn add(text: &str, sources: &[String]) -> Option<Vec<String>> {
    let found = source(text);
    let mut s = state();
    if s.check == Check::Checking {
        // One at a time.
        return None;
    }
    let link = match found {
        Err(why) => {
            s.check = why;
            return None;
        }
        Ok(Source::File(path)) => {
            if sources.iter().any(|x| x.eq_ignore_ascii_case(&path)) {
                s.check = Check::Already;
                return None;
            }
            // Its accounts are counted once it was read.
            s.check = Check::Idle;
            return Some(sources.iter().cloned().chain([path]).collect());
        }
        Ok(Source::Address(link)) => link,
    };
    if let Err(why) = room_for(&s.list, &link) {
        s.check = why;
        return None;
    }
    s.check = Check::Checking;
    let id = free_id(&s.list);
    drop(s);
    net::spawn("limits check", move || {
        let got = fetch(&link, id);
        let mut s = state();
        s.check = match got.and_then(|plans| room_for(&s.list, &link).map(|()| plans)) {
            Ok(plans) => {
                let n = plans.len();
                s.list.push(Address { plans, count: Some(n), asked: Some(Instant::now()), ..address(id, link) });
                if save(&file(), &s.list) {
                    Check::Found(n)
                } else {
                    s.list.pop();
                    Check::NoAnswer
                }
            }
            Err(why) => why,
        };
        drop(s);
        super::limits::look_now();
    });
    None
}

/// Forgets an address.
pub fn remove(id: u32) {
    let mut s = state();
    let before = s.list.len();
    s.list.retain(|a| a.id != id);
    if s.list.len() != before {
        save(&file(), &s.list);
    }
    s.check = Check::Idle;
    drop(s);
    super::limits::look_now();
}

/// Addresses that somebody wrote into config.toml, or that came with the
/// settings of Smooth, are taken out of there and kept sealed. What the
/// settings should say then; `None` when nothing is to change.
pub fn take_over(cfg: &Ai) -> Option<(Vec<String>, BTreeMap<String, Seat>)> {
    if !cfg.sources.iter().any(|s| is_address(s)) {
        return None;
    }
    take_into(&mut state().list, cfg, |list| save(&file(), list))
}

fn take_into(list: &mut Vec<Address>, cfg: &Ai, save: impl FnOnce(&[Address]) -> bool) -> Option<(Vec<String>, BTreeMap<String, Seat>)> {
    let (mut sources, mut accounts) = (Vec::new(), cfg.accounts.clone());
    let had = list.len();
    for s in &cfg.sources {
        let link = match source(s) {
            Ok(Source::Address(link)) if room_for(list, &link) != Err(Check::TooMany) => link,
            _ => {
                sources.push(s.clone());
                continue;
            }
        };
        let id = list.iter().find(|a| a.link == link).map_or_else(|| free_id(list), |a| a.id);
        if !list.iter().any(|a| a.id == id) {
            list.push(address(id, link));
        }
        // Where its accounts are shown was written down with the address.
        let theirs: Vec<String> = accounts.keys().filter(|k| k.strip_prefix(s.as_str()).is_some_and(|r| r.starts_with('#'))).cloned().collect();
        for old in theirs {
            if let Some(seat) = accounts.remove(&old) {
                accounts.insert(format!("{}{}", from(id), &old[s.len()..]), seat);
            }
        }
    }
    if sources.len() == cfg.sources.len() {
        return None;
    }
    if list.len() != had && !save(list) {
        list.truncate(had);
        return None;
    }
    Some((sources, accounts))
}

/// `[limits] accounts` as an inline table, the only kind `settings::edit` can
/// put in the place of another.
pub fn accounts_toml(accounts: &BTreeMap<String, Seat>) -> String {
    let word = |s: Seat| match s {
        Seat::Bar => "bar",
        Seat::Panel => "panel",
        Seat::Hidden => "hidden",
    };
    let all: Vec<String> = accounts.iter().map(|(id, s)| format!("{} = \"{}\"", toml_string(id), word(*s))).collect();
    if all.is_empty() { "{}".into() } else { format!("{{ {} }}", all.join(", ")) }
}

#[cfg(test)]
thread_local! {
    static PRETEND: std::cell::RefCell<Option<(Vec<Shown>, Check)>> = const { std::cell::RefCell::new(None) };
}

/// Addresses as if they had been asked, for this test only.
#[cfg(test)]
pub fn pretend(hosts: &[(&str, usize)], check: Check) {
    let shown = hosts.iter().enumerate().map(|(i, (h, n))| Shown { id: i as u32 + 1, host: (*h).into(), count: Some(*n) });
    PRETEND.set(Some((shown.collect(), check)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_and_files_that_are_there_are_taken() {
        let link = |s: &str| Ok(Source::Address(s.into()));
        assert_eq!(source(" HTTPS://example.com/a?key=1 \n"), link("https://example.com/a?key=1"));
        assert_eq!(source("\"https://example.com\""), link("https://example.com"));
        assert_eq!(source("http://example.com/a"), Err(Check::NotHttps));
        for bad in ["", "https://", "https:///x", "https://a b.com/x", "https://localhost", "file:///C:/x.json", "limits.json", r"\limits.json", "C:\\a.json\nC:\\b.json", "just words"] {
            assert_eq!(source(bad), Err(Check::Nothing), "{bad}");
        }
        assert_eq!(source(&format!("https://e.com/{}", "a".repeat(LONGEST))), Err(Check::Nothing));
        assert_eq!(source(r"C:\nowhere\limits.json"), Err(Check::NoFile));
        let far = r"\\nowhere.invalid\share\limits.json";
        assert_eq!(source(far), Ok(Source::File(far.into())), "nobody waits for a server here");
        let exe = std::env::current_exe().unwrap().display().to_string();
        assert_eq!(source(&format!("\"{exe}\"")), Ok(Source::File(exe)));
    }

    #[test]
    fn of_an_address_only_the_host_is_ever_shown() {
        for (link, shown) in [("https://example.com/secret?token=x", "example.com"), ("https://me:pass@api.example.com:8443#frag", "api.example.com"), ("https://example.com?token=x", "example.com")] {
            assert_eq!(host(link), shown);
        }
    }

    #[test]
    fn addresses_are_kept_sealed_and_come_back() {
        let file = kept::test_file("limits-own");
        let list = [address(3, "https://example.com/secret".into())];
        assert!(save(&file, &list));
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(!text.contains("example") && !text.contains("secret"), "sealed");
        let back = load(&file);
        assert_eq!((back.len(), back[0].id, back[0].link.as_str()), (1, 3, "https://example.com/secret"));
        std::fs::remove_file(&file).unwrap();
    }

    fn with_address() -> Ai {
        let seats = [("https://example.com/t#Budget", Seat::Hidden), ("claude", Seat::Panel), ("https://example.com/tother#x", Seat::Bar)];
        Ai {
            sources: vec![r"C:\mine.json".into(), "https://example.com/t".into(), "https://broken".into()],
            accounts: seats.map(|(k, v)| (k.to_string(), v)).into(),
            ..Ai::default()
        }
    }

    #[test]
    fn an_address_in_the_settings_moves_out_with_its_accounts() {
        let mut list = vec![address(1, "https://example.com/other".into())];
        let (sources, accounts) = take_into(&mut list, &with_address(), |l| l.len() == 2).expect("something to change");
        assert_eq!(sources, [r"C:\mine.json", "https://broken"], "what can't be used stays for its writer to see");
        assert_eq!((list[1].id, list[1].link.as_str()), (2, "https://example.com/t"));
        assert_eq!(accounts["address 2#Budget"], Seat::Hidden);
        assert_eq!((accounts["claude"], accounts.len()), (Seat::Panel, 3), "the others' stay");
        let after = Ai { sources, accounts, ..Ai::default() };
        assert_eq!(take_into(&mut list, &after, |_| panic!("nothing to keep")), None, "only once");
        // Written there again: known already.
        assert!(take_into(&mut list, &with_address(), |_| panic!("nothing new")).is_some());
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn an_address_that_cant_be_sealed_stays_where_it_is() {
        let mut list = Vec::new();
        assert_eq!(take_into(&mut list, &with_address(), |_| false), None);
        assert!(list.is_empty());
    }

    #[test]
    fn there_is_room_for_a_few_and_each_only_once() {
        let mut list: Vec<Address> = (1..=MOST as u32).map(|i| address(i, format!("https://{i}.example.com"))).collect();
        assert_eq!(room_for(&list, "https://3.example.com"), Err(Check::Already));
        assert_eq!(room_for(&list, "https://new.example.com"), Err(Check::TooMany));
        list.remove(0);
        assert_eq!((room_for(&list, "https://new.example.com"), free_id(&list)), (Ok(()), MOST as u32 + 1));
    }

    #[test]
    fn what_is_written_about_accounts_and_files_reads_back() {
        let ai = with_address();
        let mut text = crate::settings::edit::set_value("", "limits", "accounts", &accounts_toml(&ai.accounts));
        text = crate::settings::edit::set_value(&text, "limits", "sources", &crate::settings::edit::toml_array(&ai.sources));
        let back = crate::config::parse(&text).expect("parses").limits;
        assert_eq!((&back.accounts, &back.sources), (&ai.accounts, &ai.sources));
        let none = crate::settings::edit::set_value(&text, "limits", "accounts", &accounts_toml(&BTreeMap::new()));
        assert!(crate::config::parse(&none).expect("parses").limits.accounts.is_empty());
    }

    #[test]
    fn the_example_can_be_read() {
        let plans = usage::own(EXAMPLE, "x", 0);
        assert_eq!((plans.len(), plans[0].windows[0].used), (1, 20.0));
    }
}
