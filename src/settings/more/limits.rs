//! Rows about the AI plans, the agents and Claude Code (`[limits]`).
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use smooth_core::config::Seat;
use smooth_core::usage;
use windows::Win32::Foundation::HWND;

use super::{Answer, Block, Press};
use crate::ai::claude_line::{self, Standing, Trouble};
use crate::ai::{limits, own};
use crate::clipboard::watch::{self, Payload};
use crate::config::Config;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::settings::edit::toml_array;
use crate::settings::widgets::{self, How, INSET};
use crate::ui::painter::{Align, Painter, TextStyle};

/// Below a row's label and description.
const FIRST: f32 = 60.0;
const BOTTOM: f32 = 14.0;
const LINE_H: f32 = 32.0;
const ACCOUNT_H: f32 = 44.0;

/// What is said beside or below a button, and how that is.
type Words = (&'static str, How);

fn said(p: &Painter, (words, how): Words) -> (&'static str, TextStyle) {
    (tr(words), TextStyle { ellipsis: false, ..how.style(p) })
}

/// Claude Code's status line: connected, given back, or left alone.
pub struct Line;

struct Seen {
    at: Option<Instant>,
    standing: Standing,
    trouble: Option<Trouble>,
}

/// The settings of Claude Code are looked at while the page shows, but not for
/// every drawing of it.
static SEEN: Mutex<Seen> = Mutex::new(Seen { at: None, standing: Standing::NotHere, trouble: None });
const SEEN_FOR: Duration = Duration::from_secs(3);

fn seen() -> (Standing, Option<Trouble>) {
    let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    // A test never looks at what is really there.
    if !cfg!(test) && s.at.is_none_or(|t| t.elapsed() >= SEEN_FOR) {
        (s.at, s.standing) = (Some(Instant::now()), claude_line::standing());
    }
    (s.standing, s.trouble)
}

/// What is said, and what the button does.
fn line_words(standing: Standing, trouble: Option<Trouble>) -> (Words, Option<&'static str>) {
    let words = match (trouble, standing) {
        (Some(Trouble::Unsaved), _) => (k!("Nothing was changed: its settings couldn't be saved."), How::Trouble),
        (Some(Trouble::Forgotten), Standing::Connected) => (k!("Nothing was changed: what your status line was before can't be found any more."), How::Trouble),
        (_, Standing::NotHere) => (k!("This copy is only for trying, so it can't be connected."), How::Plain),
        (_, Standing::NoClaude) => (k!("Claude Code was not found on this PC."), How::Plain),
        (_, Standing::Unreadable) => (k!("Its settings file can't be read, so it is left alone."), How::Trouble),
        (_, Standing::Free) => (k!("Not connected. Your own status line would go on, and can be put back at any time."), How::Plain),
        (_, Standing::Connected) => (k!("Connected: limits update while you use it."), How::Good),
        (_, Standing::Smooth) => (k!("Smooth is connected, and what it is told is read here too."), How::Plain),
        (_, Standing::Another) => (k!("Another copy of this program is connected."), How::Plain),
        (_, Standing::Lost) => (k!("It is connected to a program that isn't there any more."), How::Trouble),
        (_, Standing::Wrapped) => (k!("Connected through a command of your own."), How::Good),
    };
    let button = match standing {
        Standing::Free | Standing::Smooth | Standing::Another | Standing::Lost => Some(k!("Connect")),
        Standing::Connected => Some(k!("Disconnect")),
        _ => None,
    };
    (words, button)
}

impl Block for Line {
    fn height(&self, _: &Config, _: f32) -> f32 {
        FIRST + LINE_H + BOTTOM
    }

    fn draw(&self, p: &mut Painter, r: RectF, _: &Config, hits: &mut Vec<(RectF, Press)>) {
        let (standing, trouble) = seen();
        let (words, button) = line_words(standing, trouble);
        let mut room = r.w - 2.0 * INSET;
        if let Some(label) = button {
            let w = widgets::button_w(p, tr(label));
            let b = widgets::button(p, r.x + r.w - INSET - w, r.y + FIRST, tr(label));
            hits.push((b, Press::new("line", label)));
            room -= b.w + 16.0;
        }
        let (words, st) = said(p, words);
        p.text(words, RectF { x: r.x + INSET, y: r.y + FIRST - 1.0, w: room, h: LINE_H }, &st);
    }

    fn press(&self, _: &Press, _: &Config, _: HWND) -> Answer {
        // Looked at anew: it may be another than when it was drawn.
        let done = match claude_line::standing() {
            Standing::Connected => claude_line::disconnect(),
            _ => claude_line::connect(),
        };
        let mut s = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        (s.at, s.trouble) = (None, done.err());
        drop(s);
        limits::look_now();
        Answer::Nothing
    }
}

/// Files and addresses with numbers of the user's own.
pub struct Own;

/// A source as it stands in the list: what a press on its cross means, its
/// name, and how many accounts were in it.
fn sources(cfg: &Config) -> Vec<(Press, String, Option<usize>)> {
    let found = limits::found().own;
    let name = |path: &str| std::path::Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
    let files = cfg.limits.sources.iter().map(|s| (Press::new("file", s.clone()), if own::is_address(s) { s.split('/').nth(2).unwrap_or("").to_string() } else { name(s) }, found.get(s).copied()));
    let pages = own::addresses().into_iter().map(|a| (Press::new("page", a.id.to_string()), a.host, a.count));
    files.chain(pages).collect()
}

fn accounts_in(count: Option<usize>) -> String {
    match count {
        None => tr("Not read yet").into(),
        Some(0) => tr("No limits in there").into(),
        Some(1) => tr("1 account").into(),
        Some(n) => trf("{} accounts", &[&n]),
    }
}

fn check_words(c: own::Check) -> Words {
    use own::Check::*;
    match c {
        Idle => (k!("Copy a path or an address first, then press the button. An address is kept encrypted."), How::Plain),
        Checking => (k!("Checking the address\u{2026}"), How::Plain),
        Found(_) => (k!("Found: its limits are in the list now."), How::Good),
        Nothing => (k!("The clipboard has no path of a file and no address."), How::Trouble),
        NotHttps => (k!("Only addresses that start with https:// work."), How::Trouble),
        NoFile => (k!("There is no such file."), How::Trouble),
        NoLimits => (k!("There are no limits behind that address."), How::Trouble),
        NoAnswer => (k!("That address didn't answer."), How::Trouble),
        Already => (k!("That one is here already."), How::Plain),
        TooMany => (k!("Up to 8 addresses can be read."), How::Trouble),
    }
}

impl Block for Own {
    fn height(&self, cfg: &Config, _: f32) -> f32 {
        FIRST + widgets::BUTTON_H + 8.0 + LINE_H + sources(cfg).len() as f32 * LINE_H + BOTTOM - 4.0
    }

    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>) {
        let x = r.x + INSET;
        let w = r.w - 2.0 * INSET;
        let paste = widgets::button(p, x, r.y + FIRST, tr("Paste path or address"));
        hits.push((paste, Press::new("paste", "")));
        let example = widgets::button(p, paste.x + paste.w + 10.0, r.y + FIRST, tr("Copy an example"));
        hits.push((example, Press::new("example", "")));
        let mut y = r.y + FIRST + widgets::BUTTON_H + 8.0;
        let (words, st) = said(p, check_words(own::check()));
        p.text(words, RectF { x, y, w, h: LINE_H }, &st);
        y += LINE_H;
        for (press, name, count) in sources(cfg) {
            let line = RectF { x, y, w, h: LINE_H };
            let st = widgets::style(12.5, 600, p.theme.text);
            p.text(&name, RectF { w: w * 0.55, ..line }, &st);
            let soft = TextStyle { align: Align::Right, ..widgets::hint(p) };
            p.text(&accounts_in(count), RectF { x: x + w * 0.55, w: w * 0.45 - 36.0, ..line }, &soft);
            let cross = RectF { x: x + w - 28.0, w: 28.0, ..line };
            widgets::cross(p, cross, 10.0);
            hits.push((cross, press));
            y += LINE_H;
        }
    }

    fn press(&self, what: &Press, cfg: &Config, hwnd: HWND) -> Answer {
        let write = |list: &[String]| Answer::Write { table: "limits", keys: vec![("sources", toml_array(list))] };
        let list = &cfg.limits.sources;
        match what.what {
            // Only on a press: the clipboard is read once and not kept.
            "paste" => match own::add(&watch::read_text(hwnd).unwrap_or_default(), list) {
                Some(new) => write(&new),
                None => Answer::Watch,
            },
            "example" => {
                if let Err(e) = watch::write(hwnd, Payload::Text(own::EXAMPLE), false) {
                    crate::log::debug(&format!("copying the example failed: {e}"));
                }
                Answer::Nothing
            }
            "file" => write(&list.iter().filter(|s| **s != what.which).cloned().collect::<Vec<_>>()),
            "page" => {
                if let Ok(id) = what.which.parse() {
                    own::remove(id);
                }
                Answer::Nothing
            }
            _ => Answer::Nothing,
        }
    }

    fn busy(&self) -> bool {
        own::check() == own::Check::Checking
    }
}

/// The accounts that were found, each on the dock, only in the tab, or hidden.
pub struct Accounts;

const SEATS: [(Seat, &str); 3] = [(Seat::Bar, k!("On the dock")), (Seat::Panel, k!("In the tab")), (Seat::Hidden, k!("Hidden"))];

impl Block for Accounts {
    fn height(&self, _: &Config, _: f32) -> f32 {
        FIRST + (limits::plans().len() as f32 * ACCOUNT_H).max(20.0) + BOTTOM - 4.0
    }

    fn draw(&self, p: &mut Painter, r: RectF, cfg: &Config, hits: &mut Vec<(RectF, Press)>) {
        let plans = limits::plans();
        let x = r.x + INSET;
        if plans.is_empty() {
            let (words, st) = said(p, (k!("None found yet."), How::Plain));
            return p.text(words, RectF { x, y: r.y + FIRST - 2.0, w: r.w - 2.0 * INSET, h: 20.0 }, &st);
        }
        let labels = SEATS.map(|(_, l)| tr(l));
        let seg_w = widgets::segments_width(p, &labels);
        let now = limits::now();
        for (i, (plan, seat)) in plans.iter().zip(usage::seats(&cfg.limits, &plans)).enumerate() {
            let line = RectF { x, y: r.y + FIRST - 4.0 + i as f32 * ACCOUNT_H, w: r.w - 2.0 * INSET - seg_w - 14.0, h: ACCOUNT_H };
            p.text(&plan.name, RectF { y: line.y + 4.0, h: 19.0, ..line }, &widgets::style(13.0, 400, p.theme.text));
            let left = plan.main(cfg.limits.number, now).map(|w| limits::percent(&cfg.limits, w.used)).unwrap_or_default();
            let sub = if plan.maker == plan.name { left } else { format!("{} \u{b7} {left}", plan.maker) };
            p.text(&sub, RectF { y: line.y + 22.0, h: 17.0, ..line }, &widgets::hint(p));
            let chosen = SEATS.iter().position(|(s, _)| *s == seat);
            let segs = widgets::segments(p, r.x + r.w - INSET - seg_w, line.y + ACCOUNT_H / 2.0, &labels, chosen);
            hits.extend(segs.into_iter().zip(["bar", "panel", "hidden"]).map(|(s, what)| (s, Press::new(what, plan.id.clone()))));
        }
    }

    fn press(&self, what: &Press, cfg: &Config, _: HWND) -> Answer {
        let seat = match what.what {
            "bar" => Seat::Bar,
            "panel" => Seat::Panel,
            _ => Seat::Hidden,
        };
        let mut all = cfg.limits.accounts.clone();
        all.insert(what.which.clone(), seat);
        Answer::Write { table: "limits", keys: vec![("accounts", own::accounts_toml(&all))] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::limits::samples::{claude, codex, cursor};
    use crate::ui::painter::shot;

    /// The narrowest and the usual width of a card.
    const WIDTHS: [f32; 2] = [500.0, 640.0];

    fn cfg() -> Config {
        let mut c = Config::default();
        c.limits.sources = vec![r"C:\scripts\budget.json".into()];
        c
    }

    /// Draws a block with its label above it, and says what can be pressed.
    fn drawn(name: &str, b: &'static dyn Block, cfg: &Config, w: f32) -> Vec<(RectF, Press)> {
        let h = b.height(cfg, w);
        let mut hits = Vec::new();
        shot::take(name, w as u32, h as u32, |p| {
            let r = RectF { x: 0.0, y: 0.0, w, h };
            widgets::card(p, r);
            b.draw(p, r, cfg, &mut hits);
        });
        for (r, press) in &hits {
            assert!(r.x >= 0.0 && r.x + r.w <= w && r.y >= 40.0 && r.y + r.h <= h, "{press:?} at {r:?} in {w} x {h}");
        }
        hits
    }

    #[test]
    fn the_blocks_fit_their_cards() {
        limits::pretend(vec![claude(), codex(), cursor()]);
        own::pretend(&[("example.com", 2), ("api.example.org", 0)], own::Check::Idle);
        for w in WIDTHS {
            let hits = drawn("settings-limits-own", &Own, &cfg(), w);
            assert_eq!(hits.iter().map(|(_, p)| p.what).collect::<Vec<_>>(), ["paste", "example", "file", "page", "page"]);
            assert_eq!(drawn("settings-limits-accounts", &Accounts, &cfg(), w).len(), 9);
            drawn("settings-limits-line", &Line, &cfg(), w);
        }
        // An address is never shown whole.
        assert!(sources(&cfg()).iter().all(|(_, name, _)| !name.contains('/')));
    }

    #[test]
    fn a_press_moves_an_account_and_leaves_the_others() {
        let mut c = cfg();
        c.limits.accounts.insert("codex".into(), Seat::Hidden);
        let Answer::Write { table: "limits", keys } = Accounts.press(&Press::new("panel", "claude"), &c, HWND::default()) else { panic!("nothing written") };
        assert_eq!(keys, [("accounts", r#"{ "claude" = "panel", "codex" = "hidden" }"#.to_string())]);
        let Answer::Write { keys, .. } = Own.press(&Press::new("file", r"C:\scripts\budget.json"), &c, HWND::default()) else { panic!("nothing written") };
        assert_eq!(keys, [("sources", "[]".to_string())]);
    }

    #[test]
    fn the_button_offers_only_what_can_be_done() {
        let button = |s| line_words(s, None).1;
        assert_eq!([Standing::Free, Standing::Smooth, Standing::Another, Standing::Lost].map(button), [Some("Connect"); 4]);
        assert_eq!(button(Standing::Connected), Some("Disconnect"));
        assert_eq!([Standing::NotHere, Standing::NoClaude, Standing::Unreadable, Standing::Wrapped].map(button), [None; 4]);
        assert_eq!(line_words(Standing::Free, Some(Trouble::Unsaved)).0.1, How::Trouble);
        assert_ne!(line_words(Standing::Connected, Some(Trouble::Forgotten)).0, line_words(Standing::Connected, None).0, "pressed, and nothing happened: it is said");
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_settings_limits() {
        limits::pretend(vec![claude(), codex(), cursor()]);
        own::pretend(&[("example.com", 2), ("api.example.org", 0)], own::Check::NotHttps);
        for (standing, name) in [(Standing::Free, "free"), (Standing::Connected, "connected"), (Standing::Smooth, "smooth"), (Standing::Unreadable, "unreadable")] {
            SEEN.lock().unwrap().standing = standing;
            drawn(&format!("settings-limits-line-{name}"), &Line, &cfg(), 560.0);
        }
        drawn("settings-limits-own", &Own, &cfg(), 560.0);
        drawn("settings-limits-accounts", &Accounts, &cfg(), 560.0);
    }
}
