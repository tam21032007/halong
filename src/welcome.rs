//! The first start: three short pages and nothing else. What this is; how it
//! looks, which is seen at once behind the window; and how deep it goes. Shown
//! once (`[general] welcomed`), never to somebody who has used the program
//! before, nor in a copy for trying things. Where Smooth is on this PC, the last
//! page offers to go on with its settings and to end it.
//!
//! What it tells of is there from the first page on: on a new start it switches
//! the dock on as it opens. The last page has the switch for that.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HTCAPTION, HTCLIENT, IDC_ARROW, KillTimer, LoadCursorW, LoadIconW, RegisterClassExW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowPos, ShowWindow, WM_CLOSE,
    WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::config::{AUTO_THEME, BarEdge, Config, Opens};
use crate::events::{AppEvent, EventSender};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::log;
use crate::monitors;
use crate::render::device::RenderDevice;
use crate::settings::edit;
use crate::settings::more::safety;
use crate::settings::view::draw_mark;
use crate::settings::widgets;
use crate::setup::smooth;
use crate::ui::painter::Painter;
use crate::ui::parts::{self, Kind};
use crate::window::frame::raise;
use crate::window::sheet::{Sheet, middle_of};

const CLASS: PCWSTR = w!("PixelPerchWelcome");
const W: f32 = 520.0;
const H: f32 = 400.0;
/// With one row more, for Smooth.
const H_SMOOTH: f32 = 462.0;
const PAD: (f32, f32) = (34.0, 30.0);
const FOOT: f32 = 40.0;
const STEPS: usize = 3;

/// Windows' message when the pointer leaves the window.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// It has faded out.
const TIMER_GONE: usize = 1;

const GLYPH_KEYS: char = '\u{E765}';
const GLYPH_SHIELD: char = '\u{EA18}';
const GLYPH_AGAIN: char = '\u{E72C}';

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Step(usize),
    Theme(&'static str),
    Edge(&'static str),
    Dock,
    Keys,
    /// Alt+Tab alone, without a dock.
    Tab,
    WithWindows,
    /// Take Smooth's settings over, and end it.
    Smooth,
    /// Everything is as one wants it.
    Done,
}

/// What the pages show.
struct Shown {
    step: usize,
    cfg: Config,
    /// Smooth runs, or has settings here; and whether that is dealt with.
    smooth: Option<bool>,
}

struct Welcome {
    hwnd: HWND,
    sheet: Sheet,
    shown: Shown,
    hits: Vec<(RectF, Hit)>,
    leaving: bool,
}

thread_local! {
    static OPEN: RefCell<Option<Welcome>> = const { RefCell::new(None) };
}

/// Called once as the program starts: opens it if it was never seen.
pub fn offer(cfg: &Config, dev: &RenderDevice, tx: &EventSender) {
    // A test's app asks nobody anything.
    if cfg!(test) {
        return;
    }
    crate::setup::takeover::mend(&crate::config::data_dir());
    if cfg.general.welcomed || crate::trial::on() {
        return;
    }
    let smooth = (smooth::runs() || smooth::has_settings()).then_some(false);
    let cfg = with_the_dock(tx).unwrap_or_else(|| cfg.clone());
    if let Err(e) = create(Shown { step: 0, cfg, smooth }, dev) {
        log::debug(&format!("the first window failed: {e}"));
    }
}

/// Whether these settings (the text of config.toml) are a new start's: there are
/// none yet. Somebody who comes with some has the taskbar they are used to.
fn nothing_set(text: &str) -> bool {
    let only_welcomed = |(table, keys): (&String, &toml::Value)| table == "general" && keys.as_table().is_some_and(|k| k.keys().all(|k| k == "welcomed"));
    text.parse::<toml::Table>().is_ok_and(|all| all.iter().all(only_welcomed))
}

/// Switches the dock on for a new start: whoever only goes on from page to page has
/// it then, and Start with it. The settings since, if that was to do.
fn with_the_dock(tx: &EventSender) -> Option<Config> {
    let text = match std::fs::read_to_string(crate::config::config_path()) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return None,
    };
    if !nothing_set(&text) {
        return None;
    }
    // Settings that don't say so count as those of somebody who has seen this window.
    match edit::save_key("general", "welcomed", "false").and_then(|_| edit::save_key("taskbar", "enabled", "true")) {
        Ok(cfg) => {
            tx.send(AppEvent::ConfigChanged);
            Some(cfg)
        }
        Err(e) => {
            log::debug(&format!("the first window: no dock: {e}"));
            None
        }
    }
}

fn height(s: &Shown) -> f32 {
    if s.smooth.is_some() { H_SMOOTH } else { H }
}

fn create(shown: Shown, dev: &RenderDevice) -> Result<()> {
    let Some(m) = monitors::cursor_monitor() else { return Ok(()) };
    let size = (W, height(&shown));
    let at = middle_of(m.rect, m.scale, size);
    let hwnd = unsafe {
        let instance = GetModuleHandleW(None)?;
        let icon = LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            hIconSm: icon,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW, CLASS, &HSTRING::from(tr("Welcome")), WS_POPUP, at.left, at.top, at.width(), at.height(), None, None, Some(instance.into()), None)?
    };
    let sheet = Sheet::new(hwnd, &dev.apart(), shown.cfg.active_theme().clone(), m.scale, size).inspect_err(|_| unsafe {
        let _ = DestroyWindow(hwnd);
    })?;
    let mut new = Welcome { hwnd, sheet, shown, hits: Vec::new(), leaving: false };
    new.redraw();
    OPEN.set(Some(new));
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
    }
    raise(hwnd);
    lent(|w| w.sheet.come());
    Ok(())
}

/// Lends the window's state, unless it is lent already: then nothing is done.
fn lent<R>(f: impl FnOnce(&mut Welcome) -> R) -> Option<R> {
    OPEN.with(|o| o.try_borrow_mut().ok()?.as_mut().map(f))
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wparam.0 == TIMER_GONE => {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_GONE);
            }
            // Its glass goes first, and nothing is lent as the window ends.
            drop(OPEN.take());
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        WM_NCDESTROY => {
            // Somebody else has ended it.
            if let Ok(mut o) = OPEN.with(|o| o.try_borrow_mut().map(|mut o| o.take())) {
                drop(o.take());
            }
        }
        WM_NCLBUTTONDBLCLK => return LRESULT(0),
        _ => {}
    }
    lent(|w| w.handle(msg, wparam, lparam)).flatten().unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

impl Welcome {
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_CLOSE => self.go(),
            WM_DPICHANGED => {
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.sheet.rescale((wparam.0 & 0xFFFF) as f32 / 96.0 * monitors::size());
                self.redraw();
            }
            // It is moved by any place where nothing can be pressed.
            WM_NCHITTEST => {
                let mut p = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                unsafe {
                    let _ = ScreenToClient(self.hwnd, &mut p);
                }
                let at = LPARAM(((p.y as isize) << 16) | (p.x as isize & 0xFFFF));
                return Some(LRESULT(if self.under(at).is_some() { HTCLIENT } else { HTCAPTION } as isize));
            }
            WM_MOUSEMOVE => {
                let r = self.under(lparam).map(|(r, _)| r);
                self.sheet.light(r);
            }
            WM_MOUSELEAVE => self.sheet.left(),
            WM_LBUTTONUP => self.sheet.press(None),
            WM_LBUTTONDOWN if !self.leaving => {
                let at = self.sheet.point(lparam);
                self.sheet.press(Some(at));
                if let Some((_, h)) = self.under(lparam) {
                    self.press(h);
                }
            }
            WM_KEYDOWN if !self.leaving => match VIRTUAL_KEY(wparam.0 as u16) {
                VK_RETURN if self.shown.step + 1 < STEPS => self.press(Hit::Step(self.shown.step + 1)),
                VK_RETURN => self.press(Hit::Done),
                VK_RIGHT if self.shown.step + 1 < STEPS => self.press(Hit::Step(self.shown.step + 1)),
                VK_LEFT if self.shown.step > 0 => self.press(Hit::Step(self.shown.step - 1)),
                VK_ESCAPE => self.go(),
                _ => return None,
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn under(&self, lparam: LPARAM) -> Option<(RectF, Hit)> {
        let (x, y) = self.sheet.point(lparam);
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).copied()
    }

    fn press(&mut self, h: Hit) {
        let cfg = &self.shown.cfg;
        match h {
            Hit::Step(i) => {
                self.shown.step = i;
                self.sheet.turn();
            }
            Hit::Theme(name) => self.write("", &[("theme", &edit::toml_string(name))]),
            Hit::Edge(edge) => self.write("taskbar", &[("edge", &edit::toml_string(edge))]),
            Hit::Dock => {
                let on = !cfg.taskbar.enabled;
                self.write("taskbar", &[("enabled", if on { "true" } else { "false" })]);
            }
            Hit::Keys => {
                let on = !takes_keys(cfg);
                self.write("taskbar", if on { &[("start_opens", "\"halong\""), ("win_keys", "true")] } else { &[("win_keys", "false")] });
                self.write("general", &[("alt_tab", if on { "\"halong\"" } else { "\"windows\"" })]);
            }
            Hit::Tab => {
                let on = !takes_tab(cfg);
                self.write("general", &[("alt_tab", if on { "\"halong\"" } else { "\"windows\"" })]);
            }
            Hit::WithWindows => {
                let on = !cfg.general.start_with_windows;
                self.write("general", &[("start_with_windows", if on { "true" } else { "false" })]);
            }
            Hit::Smooth => {
                log::debug(&format!("the first window: {}", safety::take_over()));
                if smooth::runs() && !smooth::ask_to_quit() {
                    log::debug("Smooth couldn't be asked to end");
                }
                self.shown.smooth = Some(true);
                self.write("general", &[("welcomed", "true")]);
            }
            Hit::Done => return self.go(),
        }
        self.redraw();
    }

    /// Written at once: what it does is seen behind this window.
    fn write(&mut self, table: &str, keys: &[(&str, &str)]) {
        match edit::save_keys(table, keys) {
            Ok(cfg) => {
                self.sheet.wear(cfg.active_theme());
                self.shown.cfg = cfg;
            }
            Err(e) => log::debug(&format!("the first window: {e}")),
        }
    }

    /// It is over, however it was closed, and isn't shown again.
    fn go(&mut self) {
        if std::mem::replace(&mut self.leaving, true) {
            return;
        }
        self.write("general", &[("welcomed", "true")]);
        let ms = self.sheet.go();
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_GONE, ms, None);
        }
    }

    fn redraw(&mut self) {
        let mut hits = Vec::new();
        let shown = &self.shown;
        self.sheet.draw(|p| draw(p, shown, &mut hits));
        self.hits = hits;
    }
}

/// The Windows key opens our Start, and Alt+Tab shows our windows.
fn takes_keys(c: &Config) -> bool {
    c.taskbar.win_keys && c.taskbar.start_opens == Opens::Own && c.general.alt_tab == Opens::Own
}

fn takes_tab(c: &Config) -> bool {
    c.general.alt_tab != Opens::Windows
}

/// Whether the Windows key opens our Start, which is the dock's: without one it is
/// Windows' own.
fn opens_start(c: &Config) -> bool {
    c.taskbar.enabled && c.taskbar.win_keys && c.taskbar.start_opens != Opens::Windows
}

// ------------------------------------------------------------- the pages

fn draw(p: &mut Painter, s: &Shown, hits: &mut Vec<(RectF, Hit)>) {
    let h = height(s);
    let a = RectF { x: PAD.0, y: PAD.1, w: W - 2.0 * PAD.0, h: h - 2.0 * PAD.1 - FOOT };
    let foot = RectF { y: h - PAD.1 - FOOT, h: FOOT, ..a };
    let mut x = foot.x;
    for i in 0..STEPS {
        let w = if i == s.step { 21.0 } else { 7.0 };
        p.round_rect(RectF { x, y: foot.y + foot.h / 2.0 - 3.5, w, h: 7.0 }, 3.5, if i == s.step { p.theme.accent } else { p.theme.track() });
        x += w + 7.0;
    }
    match s.step {
        0 => hello(p, a, &s.cfg),
        1 => looks(p, a, &s.cfg, hits),
        _ => depth(p, a, s, hits),
    }
    let last = s.step + 1 == STEPS;
    let label = if last { tr("Let's go") } else { tr("Continue") };
    let w = parts::button_width(p, None, label).max(140.0);
    let next = RectF { x: foot.x + foot.w - w, w, ..foot };
    parts::button(p, next, Kind::Primary, None, label);
    hits.push((next, if last { Hit::Done } else { Hit::Step(s.step + 1) }));
    if s.step > 0 {
        let w = parts::button_width(p, None, tr("Back"));
        let back = RectF { x: next.x - w - 8.0, w, ..foot };
        parts::button(p, back, Kind::Quiet, None, tr("Back"));
        hits.push((back, Hit::Step(s.step - 1)));
    }
}

/// Without a dock it tells of none, nor of what comes with it.
fn hello(p: &mut Painter, a: RectF, c: &Config) {
    draw_mark(p, RectF { x: a.x, y: a.y, w: 44.0, h: 44.0 });
    p.text(tr("Welcome"), RectF { y: a.y + 58.0, h: 36.0, ..a }, &widgets::style(26.0, 600, p.theme.text));
    let dock = c.taskbar.enabled;
    let words = if dock {
        tr("A dock of glass in the taskbar's place, and an island at the top of the screen that turns into what you need: music, notes, a timer, what you copied.")
    } else {
        tr("An island at the top of the screen that turns into what you need: music, notes, a timer, what you copied.")
    };
    let st = widgets::style(14.0, 400, p.theme.dim());
    let mut y = a.y + 100.0;
    widgets::lines(p, words, a.x, y, a.w, &st);
    y += widgets::lines_h(p, words, a.w, &st) + 18.0;
    let all = [
        (GLYPH_KEYS, tr("The Windows key opens Start and search"), opens_start(c)),
        (GLYPH_SHIELD, tr("No account, no tracking, everything stays on this PC"), true),
        (GLYPH_AGAIN, tr("Quit at any time and your taskbar comes back"), dock),
    ];
    for (glyph, words, _) in all.into_iter().filter(|(.., so)| *so) {
        let r = RectF { y, h: 30.0, ..a };
        p.icon(glyph, RectF { w: 20.0, ..r }, 15.0, p.theme.accent);
        p.text(words, RectF { x: r.x + 32.0, w: r.w - 32.0, ..r }, &widgets::name(p));
        y += 30.0;
    }
}

/// A page's title and the line under it; where its rows begin.
fn head(p: &mut Painter, a: RectF, title: &str, sub: &str) -> f32 {
    p.text(title, RectF { h: 36.0, ..a }, &widgets::style(24.0, 600, p.theme.text));
    p.text(sub, RectF { y: a.y + 36.0, h: 24.0, ..a }, &widgets::style(13.5, 400, p.theme.dim()));
    a.y + 76.0
}

/// One of several as wide as the page, with its heading above.
fn pick(p: &mut Painter, a: RectF, y: f32, title: &str, items: &[(&str, bool, Hit)], hits: &mut Vec<(RectF, Hit)>) -> f32 {
    p.text(title, RectF { y, h: 26.0, ..a }, &widgets::style(12.5, 600, p.theme.dim()));
    let words: Vec<(&str, bool)> = items.iter().map(|(l, on, _)| (*l, *on)).collect();
    let cells = parts::segments(p, RectF { y: y + 26.0, h: 42.0, ..a }, &words);
    for ((label, on, hit), cell) in items.iter().zip(cells) {
        p.call(cell, &format!("{title}: {label}"), Some(*on));
        hits.push((cell, *hit));
    }
    y + 26.0 + 42.0 + 14.0
}

fn looks(p: &mut Painter, a: RectF, cfg: &Config, hits: &mut Vec<(RectF, Hit)>) {
    let y = head(p, a, tr("How should it look?"), tr("You can change all of this later in settings."));
    let theme = |l: &'static str, name: &'static str| (tr(l), cfg.theme == name, Hit::Theme(name));
    let y = pick(p, a, y, tr("Theme"), &[theme(k!("Dark"), "glass"), theme(k!("Light"), "light"), theme(k!("Same as Windows"), AUTO_THEME)], hits);
    if !cfg.taskbar.enabled {
        return;
    }
    let top = cfg.taskbar.edge == BarEdge::Top;
    pick(p, a, y, tr("Place on the screen"), &[(tr("Bottom"), !top, Hit::Edge("bottom")), (tr("Top"), top, Hit::Edge("top"))], hits);
}

fn depth(p: &mut Painter, a: RectF, s: &Shown, hits: &mut Vec<(RectF, Hit)>) {
    let mut y = head(p, a, tr("How deep should it go?"), tr("Everything here can be undone with one click.")) - 2.0;
    let c = &s.cfg;
    // Our Start is the dock's. Without one it can't be promised, but Alt+Tab can.
    let keys = if c.taskbar.enabled {
        (tr("Windows key and Alt+Tab"), tr("Open Start and the window switcher from here"), takes_keys(c), Hit::Keys)
    } else {
        ("Alt+Tab", tr("Live window switcher; type to filter, Del closes"), takes_tab(c), Hit::Tab)
    };
    let rows = [
        (tr("Replace the taskbar"), tr("The Windows taskbar hides while this runs"), c.taskbar.enabled, Hit::Dock),
        keys,
        (tr("Start with Windows"), tr("Be there right after signing in"), c.general.start_with_windows, Hit::WithWindows),
    ];
    let words = |p: &mut Painter, r: RectF, name: &str, hint: &str, room: f32| {
        widgets::card(p, r);
        let line = RectF { x: r.x + widgets::INSET, w: r.w - 2.0 * widgets::INSET - room, ..r };
        p.text(name, RectF { y: r.y + 7.0, h: 20.0, ..line }, &widgets::name(p));
        p.text(hint, RectF { y: r.y + 26.0, h: 18.0, ..line }, &widgets::hint(p));
    };
    for (name, hint, on, hit) in rows {
        let r = RectF { y, h: 52.0, ..a };
        words(p, r, name, hint, parts::SWITCH.0 + 14.0);
        parts::switch(p, r.x + r.w - widgets::INSET, r.y + r.h / 2.0, if on { 1.0 } else { 0.0 });
        p.call(r, &format!("{name}, {hint}"), Some(on));
        hits.push((r, hit));
        y += 60.0;
    }
    if let Some(done) = s.smooth {
        let r = RectF { y, h: 52.0, ..a };
        let label = tr("Take over");
        let w = if done { 0.0 } else { widgets::button_w(p, label) };
        words(p, r, tr("Smooth is on this PC"), if done { tr("Its settings are here now, and it ends") } else { tr("Go on with its settings, and end it") }, w + 14.0);
        if !done {
            let b = widgets::button(p, r.x + r.w - widgets::INSET - w, r.y + (r.h - widgets::BUTTON_H) / 2.0, label);
            hits.push((b, Hit::Smooth));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::pictures as looks_of;
    use crate::ui::painter::shot;

    /// As it opens on a new start.
    fn new_start() -> Config {
        crate::config::parse(&edit::set_value("[general]\nwelcomed = false\n", "taskbar", "enabled", "true")).unwrap()
    }

    fn shown(step: usize, smooth: Option<bool>) -> Shown {
        Shown { step, cfg: new_start(), smooth }
    }

    fn hits(s: &Shown) -> Vec<Hit> {
        let mut hits = Vec::new();
        let h = height(s);
        shot::take("welcome", W as u32, h as u32, |p| draw(p, s, &mut hits));
        for (r, hit) in &hits {
            assert!(r.x >= 0.0 && r.x + r.w <= W && r.y >= 0.0 && r.y + r.h <= h, "{hit:?} at {r:?}");
        }
        for (i, (r, hit)) in hits.iter().enumerate() {
            assert!(hits[i + 1..].iter().all(|(q, _)| q.x >= r.x + r.w || r.x >= q.x + q.w || q.y >= r.y + r.h || r.y >= q.y + q.h), "{hit:?} lies on another");
        }
        hits.into_iter().map(|(_, h)| h).collect()
    }

    #[test]
    fn three_steps_lead_there_and_back() {
        assert_eq!(hits(&shown(0, None)), [Hit::Step(1)]);
        let second = hits(&shown(1, None));
        assert!(second.contains(&Hit::Step(2)) && second.contains(&Hit::Step(0)) && second.contains(&Hit::Theme("light")) && second.contains(&Hit::Edge("top")));
        let last = hits(&shown(2, None));
        assert_eq!(last, [Hit::Dock, Hit::Keys, Hit::WithWindows, Hit::Done, Hit::Step(1)]);
    }

    #[test]
    fn whoever_only_goes_on_has_the_dock_and_start() {
        let c = new_start();
        assert!(c.taskbar.enabled && !c.general.welcomed && opens_start(&c) && takes_keys(&c));
        assert!(nothing_set("") && nothing_set("# nothing yet\n") && nothing_set("[general]\nwelcomed = false\n"));
        // Whoever has settings has chosen, also where these say nothing of a dock.
        for text in ["theme = \"black\"\n[general]\nwelcomed = false\n", "[general]\nwelcomed = false\n[taskbar]\nenabled = false\n", "[general]\nwelcomed = false\nlanguage = \"vi\"\n", "[taskbar"] {
            assert!(!nothing_set(text), "{text}");
        }
    }

    #[test]
    fn without_a_dock_nothing_of_it_is_promised() {
        let off = |step| {
            let mut s = shown(step, None);
            s.cfg.taskbar.enabled = false;
            s
        };
        assert!(!opens_start(&off(0).cfg));
        assert_eq!(hits(&off(0)), [Hit::Step(1)]);
        let second = hits(&off(1));
        assert!(second.contains(&Hit::Theme("light")) && !second.iter().any(|h| matches!(h, Hit::Edge(_))));
        assert_eq!(hits(&off(2)), [Hit::Dock, Hit::Tab, Hit::WithWindows, Hit::Done, Hit::Step(1)]);
    }

    #[test]
    fn smooth_is_offered_only_where_it_is_and_only_once() {
        assert!(hits(&shown(2, Some(false))).contains(&Hit::Smooth));
        assert!(!hits(&shown(2, Some(true))).contains(&Hit::Smooth) && !hits(&shown(0, Some(false))).contains(&Hit::Smooth));
    }

    #[test]
    fn what_it_writes_is_a_setting() {
        for (table, key, value) in [("", "theme", "\"auto\""), ("taskbar", "edge", "\"top\""), ("taskbar", "enabled", "true"), ("taskbar", "win_keys", "false"), ("general", "alt_tab", "\"windows\""), ("general", "welcomed", "true")] {
            assert!(crate::config::parse(&edit::set_value("", table, key, value)).is_ok(), "{table}.{key}");
        }
        assert!(takes_keys(&Config::default()));
    }

    /// The three steps on every glass, NP_LANG in another language. Run alone.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_welcome() {
        let code = looks_of::speak();
        for (look, theme) in looks_of::themes() {
            for (step, smooth, dock) in [(0, None, true), (1, None, true), (2, None, true), (2, Some(false), true), (0, None, false), (2, None, false)] {
                let mut s = shown(step, smooth);
                s.cfg.taskbar.enabled = dock;
                let h = height(&s);
                let name = format!("welcome-{code}-{look}-{step}{}{}", if smooth.is_some() { "-smooth" } else { "" }, if dock { "" } else { "-no-dock" });
                looks_of::on_desktop(&name, (W + 80.0, h + 80.0), &theme, |p| {
                    looks_of::glass(p, RectF { x: 40.0, y: 40.0, w: W, h }, crate::window::sheet::RADIUS);
                    looks_of::at(p, 40.0, 40.0, |p| draw(p, &s, &mut Vec::new()));
                });
            }
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
