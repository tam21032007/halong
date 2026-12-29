//! Our own Alt+Tab: the open windows come from where they are into a row of
//! cards with live pictures and glide past, the chosen one large in the middle
//! and lit in its app's colour; when Alt is let go its picture flies to where
//! the window is. Typing leaves the windows that fit (`filter`), a digit jumps
//! to one, Enter chooses. Off until chosen in Settings.
//!
//! `keys` takes the keys on a thread of its own and tells a hidden window of
//! ours. The windows are shown on a second one over the screen (`show`), made
//! anew each time. Where everything is at any moment says `scene`, once for
//! each frame of the screen while something moves; the cards are pieces the
//! compositor puts there (`face`), and Windows itself draws the live pictures
//! (DWM thumbnails) over them. It never takes the focus.

mod carousel;
mod face;
#[cfg(test)]
mod film;
mod filter;
mod keys;
mod places;
mod scene;
mod show;

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_MENU};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, IDC_ARROW, IsWindowVisible, KillTimer, LoadCursorW, MA_NOACTIVATE, PostMessageW, RegisterClassExW, SetTimer, WINDOW_EX_STYLE, WM_LBUTTONUP,
    WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEWHEEL, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW, WS_POPUP,
};
use windows::core::{PCWSTR, w};

use self::face::Look;
use self::keys::{Keys, Says};
use self::scene::Scene;
use self::show::Show;
use crate::config::{Config, Opens, Theme};
use crate::events::{WM_APP_FRAME, WM_APP_SWITCH};
use crate::i18n::tr;
use crate::log;
use crate::monitors;
use crate::render::device::{NEXT_REST_MS, RESTS, RenderDevice};
use crate::render::image::upload_pbgra;
use crate::render::spring;
use crate::taskbar::icon_helper::icon_pixels_aside;
use crate::taskbar::launcher::scenery::shade_of;
use crate::taskbar::{icons, pins, winwatch};
use crate::ui::painter::TextCache;
use crate::window::overlay::set_click_through;

const CLASS: PCWSTR = w!("PixelPerchSwitcher");
/// A quick Alt+Tab only changes windows: nothing shows before this (ms).
const SHOW_AFTER_MS: u32 = 90;
const TIMER_SHOW: usize = 1;
/// Looks whether Alt is still down (its letting go can get lost), and whether
/// a window has closed by itself.
const TIMER_WATCH: usize = 2;
const WATCH_MS: u32 = 120;
/// It has been closed for a while: its memory goes back to Windows.
const TIMER_REST: usize = 3;
const REST_AFTER_MS: u32 = 8_000;
/// Windows moves a window that comes back from being minimised by itself for
/// about so long: its picture stays before that.
const RESTORE: Duration = Duration::from_millis(250);
const ICON_PX: i32 = 64;

/// What was read of an app, by its icon's source.
enum Read {
    /// What it is called.
    Name(String, String),
    /// Its icon: how large, and its pixels.
    Icon(String, Option<(u32, u32, Vec<u8>)>),
}
/// `WM_APP_SWITCH`'s wParam for icons that were read.
const ICONS_READ: usize = 100;

/// A window Alt+Tab goes through.
struct Listed {
    hwnd: isize,
    title: String,
    /// Its icon's source.
    icon: String,
    /// How many windows are in front of it.
    depth: usize,
    /// It has closed, or was asked to.
    gone: bool,
}

/// The chosen window: which of them, itself, and whether it is in front.
type Chosen = (usize, isize, Arc<AtomicBool>);

/// What showed, on its way out.
struct Leaving {
    show: Show,
    scene: Scene,
    chosen: Option<Chosen>,
}

struct Switcher {
    /// Dropped first: no key comes after it.
    keys: Option<Keys>,
    inbox: HWND,
    dev: RenderDevice,
    theme: Theme,
    text: TextCache,
    /// By their source; `None` while one is being read in the background.
    icons: HashMap<String, Option<Look>>,
    /// What the apps are called, by the same.
    names: HashMap<String, String>,
    news: (Sender<Read>, Receiver<Read>),
    /// The windows Alt+Tab goes through now, the front one first; empty while
    /// it isn't asked for.
    list: Vec<Listed>,
    /// What is typed.
    typed: String,
    /// How they stand and move. In its row are only those that fit.
    scene: Scene,
    show: Option<Show>,
    leaving: Option<Leaving>,
    /// Turned at the wheel, but not a whole notch yet.
    wheel: i32,
    /// How often its memory is still to be given back.
    rests_left: u32,
    /// The administrator's window that ours came in front of, by the way of
    /// Windows' own Alt+Tab: it has the keyboard again if nothing is chosen.
    before: Option<isize>,
    /// Whether a window keeps its keys from us.
    keeps_keys: fn(isize) -> bool,
}

impl Drop for Switcher {
    fn drop(&mut self) {
        self.keys = None;
        (self.show, self.leaving) = (None, None);
        unsafe {
            let _ = DestroyWindow(self.inbox);
        }
    }
}

thread_local! {
    static SWITCHER: RefCell<Option<Switcher>> = const { RefCell::new(None) };
}

/// Starts, changes or stops it to match the settings.
pub fn sync(cfg: &Config, dev: &RenderDevice) {
    let on = cfg.general.alt_tab == Opens::Own && !crate::trial::on();
    let done = SWITCHER.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return false };
        match (s.as_mut(), on) {
            (Some(now), true) => {
                now.dev = dev.clone();
                now.theme = cfg.active_theme().clone();
                // Its pictures belong to the device they were made with.
                now.icons.clear();
            }
            (None, true) => {
                *s = Switcher::start(cfg, dev).inspect_err(|e| log::debug(&format!("alt+tab: {e}"))).ok();
            }
            (_, false) => *s = None,
        }
        true
    });
    if !done {
        log::debug("alt+tab: busy as the settings changed");
    }
}

/// Ends it, before the app does: what it holds can't be given back once
/// Windows takes the app down.
pub fn stop() {
    SWITCHER.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = None;
        }
    });
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // It can have the keyboard (`take_over`), but Alt opens no menu here.
    if matches!(msg, WM_SYSKEYDOWN | WM_SYSKEYUP | WM_SYSCHAR) {
        return LRESULT(0);
    }
    let ours = matches!(msg, WM_APP_SWITCH | WM_APP_FRAME | WM_TIMER | WM_LBUTTONUP | WM_MBUTTONUP | WM_MOUSEWHEEL);
    if ours {
        let done = SWITCHER.with(|s| match s.try_borrow_mut() {
            Ok(mut s) => {
                if let Some(s) = s.as_mut() {
                    s.on_message(hwnd, msg, wp, lp);
                }
                true
            }
            Err(_) => false,
        });
        if !done && matches!(msg, WM_APP_SWITCH | WM_APP_FRAME) {
            // Busy with the last one: again, after it.
            unsafe {
                let _ = PostMessageW(Some(hwnd), msg, wp, lp);
            }
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// What an app is called, from its icon's source; `None` where that is only a
/// window's.
fn name_of(source: &str) -> Option<String> {
    if source.starts_with(icons::window_source(0).trim_end_matches('0')) {
        return None;
    }
    let shown = matches!(pins::pin_target(source), pins::PinTarget::App(_)) || source.to_lowercase().ends_with(".lnk");
    let stem = || std::path::Path::new(source).file_stem().map(|s| s.to_string_lossy().into_owned());
    shown.then(|| icons::shell_name(source)).flatten().or_else(|| crate::taskmgr::sys::file_description(source)).or_else(stem)
}

/// Puts the window in front first: one that is always on top comes before it
/// in Windows' order. False when it isn't in the list (the desktop).
fn front_first(list: &mut [Listed], front: Option<isize>) -> bool {
    let Some(i) = front.and_then(|f| list.iter().position(|l| l.hwnd == f)) else { return false };
    list[..=i].rotate_right(1);
    true
}

/// Of what is known by an icon's source, only what the windows in `list` have
/// stays: many a window is a source of its own, and never comes again.
fn only_theirs<T>(known: &mut HashMap<String, T>, list: &[Listed]) {
    known.retain(|source, _| list.iter().any(|l| l.icon == *source));
}

/// How many windows further a turn of the wheel goes: one for each notch, and
/// back when it is turned away. A touchpad sends a notch in small pieces:
/// `rest` keeps what isn't a whole one yet.
fn notches(rest: &mut i32, turned: i16) -> i32 {
    const NOTCH: i32 = 120;
    let turned = i32::from(turned);
    // The other way it begins anew.
    if turned.signum() != rest.signum() {
        *rest = 0;
    }
    *rest += turned;
    let by = *rest / NOTCH;
    *rest -= by * NOTCH;
    -by
}

/// Which of `n` places is chosen once the window at place `at` has gone: the
/// same, where the next one comes. After the last that is the first.
fn next_at(at: usize, n: usize) -> usize {
    if at < n { at } else { 0 }
}

/// The scene while there is none.
fn nobody() -> Scene {
    Scene::new(0, spring::motion(), Instant::now())
}

impl Switcher {
    fn start(cfg: &Config, dev: &RenderDevice) -> std::result::Result<Switcher, String> {
        register_class();
        let inbox = unsafe {
            GetModuleHandleW(None).and_then(|m| CreateWindowExW(WINDOW_EX_STYLE(0), CLASS, w!("Halong Alt+Tab"), WS_POPUP, 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(m.into()), None))
        }
        .map_err(|e| e.to_string())?;
        let mut s = Switcher {
            keys: None,
            inbox,
            dev: dev.clone(),
            theme: cfg.active_theme().clone(),
            text: TextCache::default(),
            icons: HashMap::new(),
            names: HashMap::new(),
            news: channel(),
            list: Vec::new(),
            typed: String::new(),
            scene: nobody(),
            show: None,
            leaving: None,
            wheel: 0,
            rests_left: 0,
            before: None,
            keeps_keys: winwatch::is_administrators,
        };
        s.keys = Some(Keys::start(inbox)?);
        Ok(s)
    }

    fn on_message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        match msg {
            WM_APP_SWITCH if wp.0 == ICONS_READ => self.take_icons(),
            WM_APP_SWITCH if wp.0 == keys::TYPED => self.on_typed(lp.0 as u32),
            WM_APP_SWITCH => {
                if let Some(says) = Says::from_id(wp.0) {
                    self.on_key(says);
                }
            }
            WM_APP_FRAME => self.on_frame(hwnd),
            WM_TIMER if wp.0 == TIMER_SHOW => {
                self.stop_timer(TIMER_SHOW);
                if !self.list.is_empty() && self.show.is_none() {
                    self.open();
                }
            }
            WM_TIMER if wp.0 == TIMER_REST => {
                self.stop_timer(TIMER_REST);
                if self.show.is_some() || self.leaving.is_some() {
                    // Still there: later.
                    self.rest_in(REST_AFTER_MS);
                } else if self.rests_left > 0 {
                    self.dev.rest();
                    self.rests_left -= 1;
                    self.rest_in(NEXT_REST_MS);
                }
            }
            WM_TIMER if wp.0 == TIMER_WATCH => {
                if !keys::is_down(VK_MENU) {
                    return self.finish();
                }
                if let Some(s) = self.show.as_ref().filter(|_| self.before.is_some() && keys::windows_own_in_front()) {
                    // On its way out it came to the front once more.
                    winwatch::come_to_front(s.hwnd);
                }
                // Some only hide themselves when they are closed.
                let there = |h: isize| winwatch::is_open(h) && unsafe { IsWindowVisible(HWND(h as *mut _)) }.as_bool();
                let closed: Vec<usize> = (0..self.list.len()).filter(|i| !self.list[*i].gone && !there(self.list[*i].hwnd)).collect();
                self.take_out(&closed);
            }
            // Already chosen: the wheel may still be turning.
            _ if self.list.is_empty() => {}
            WM_LBUTTONUP | WM_MBUTTONUP => {
                let at = (f32::from(lp.0 as u16 as i16), f32::from((lp.0 >> 16) as u16 as i16));
                self.on_click(at, msg == WM_MBUTTONUP);
            }
            WM_MOUSEWHEEL => {
                let by = notches(&mut self.wheel, ((wp.0 >> 16) & 0xFFFF) as i16);
                if by != 0 {
                    self.go(by);
                }
            }
            _ => {}
        }
    }

    fn rest_in(&self, ms: u32) {
        unsafe {
            SetTimer(Some(self.inbox), TIMER_REST, ms, None);
        }
    }

    fn stop_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(Some(self.inbox), id);
        }
    }

    fn on_key(&mut self, says: Says) {
        match says {
            Says::Next | Says::Back => {
                let by = if says == Says::Next { 1 } else { -1 };
                if self.list.is_empty() { self.begin(by, winwatch::foreground()) } else { self.go(by) }
            }
            Says::CloseIt => self.close(self.scene.line.chosen()),
            Says::Cancel => self.leave(),
            Says::Done => self.finish(),
            Says::Instead => self.take_over(1),
            Says::InsteadBack => self.take_over(-1),
        }
    }

    /// What time it is for all that moves.
    fn now(&self) -> Instant {
        self.show.as_ref().map_or_else(Instant::now, Show::now)
    }

    /// `by` windows further, or back.
    fn go(&mut self, by: i32) {
        let now = self.now();
        self.scene.line.go(by, now);
        self.beat();
        self.say_chosen();
    }

    /// Windows' own Alt+Tab has opened over an administrator's window, which
    /// keeps its keys from us. Once ours is in front that one goes, without
    /// changing windows, and the keys come here.
    fn take_over(&mut self, by: i32) {
        if !self.list.is_empty() || self.show.is_some() {
            return;
        }
        // Opened over any other window it was asked for in a way we leave to
        // Windows: by another program's keys, say.
        let keeps = self.keeps_keys;
        let Some(front) = winwatch::topmost_task(&winwatch::enum_tasks(), keeps).filter(|h| keeps(*h)) else { return };
        self.begin(by, Some(front));
        self.stop_timer(TIMER_SHOW);
        if !self.list.is_empty() {
            self.open();
        }
        let Some(hwnd) = self.show.as_ref().map(|s| s.hwnd) else {
            self.end();
            return;
        };
        // Let go already: Windows has changed windows by itself.
        if !keys::is_down(VK_MENU) {
            self.end();
            self.show = None;
            return;
        }
        self.before = Some(front);
        keys::taken();
        winwatch::come_to_front(hwnd);
    }

    /// Alt+Tab was pressed in window `front`: which windows there are, and the
    /// one before this.
    fn begin(&mut self, by: i32, front: Option<isize>) {
        self.list = winwatch::enum_tasks()
            .into_iter()
            .enumerate()
            .map(|(depth, t)| {
                let icon = Some(pins::entry_for_window(&t)).filter(|e| !e.is_empty()).unwrap_or_else(|| icons::window_source(t.hwnd));
                Listed { hwnd: t.hwnd, title: t.title, icon, depth, gone: false }
            })
            .collect();
        if self.list.is_empty() {
            return;
        }
        // A picture that is still on its way home makes room.
        if let Some(l) = &mut self.leaving {
            l.scene.hurry(l.show.now());
        }
        self.read_icons();
        let in_list = front_first(&mut self.list, front);
        self.typed.clear();
        self.wheel = 0;
        let now = Instant::now();
        self.scene = Scene::new(self.list.len(), spring::motion(), now);
        // From the desktop the first window is the one before.
        self.scene.line.go(if in_list || by < 0 { by } else { 0 }, now);
        unsafe {
            SetTimer(Some(self.inbox), TIMER_SHOW, SHOW_AFTER_MS, None);
            SetTimer(Some(self.inbox), TIMER_WATCH, WATCH_MS, None);
        }
    }

    /// The windows come on screen.
    fn open(&mut self) {
        let front = winwatch::foreground().map(|h| unsafe { MonitorFromWindow(HWND(h as *mut _), MONITOR_DEFAULTTONEAREST) });
        let Some(monitor) = front.and_then(monitors::info_for).or_else(monitors::cursor_monitor) else { return };
        match Show::new(&self.dev, &self.theme, monitor, &self.list) {
            Ok(s) => {
                self.scene.open(s.screen(), crate::i18n::rtl(), s.windows(&self.list), s.now());
                self.show = Some(s);
                self.rests_left = RESTS;
                self.rest_in(REST_AFTER_MS);
            }
            Err(e) => return log::debug(&format!("alt+tab: {e}")),
        }
        self.write_words();
        self.draw();
        if let Some(s) = &mut self.show {
            s.come();
            s.beat();
            // Drawing the cards took a while: only now they set out.
            self.scene.begin(s.now());
        }
        // Ours lies over it.
        self.leaving = None;
        self.say_chosen();
    }

    /// A screen reader says which window is chosen, as with Windows' own.
    fn say_chosen(&self) {
        let Some(s) = &self.show else { return };
        crate::access::announce(s.hwnd, || {
            let chosen = self.scene.line.chosen().and_then(|i| self.list.get(i));
            chosen.map_or_else(|| tr("No matches").to_string(), |l| l.title.clone())
        });
    }

    fn beat(&mut self) {
        if let Some(s) = &mut self.show {
            s.beat();
        }
    }

    /// The screen has shown another frame, and window `hwnd` is told.
    fn on_frame(&mut self, hwnd: HWND) {
        if let Some(l) = self.leaving.as_mut().filter(|l| l.show.hwnd == hwnd) {
            let now = l.show.frame();
            // Where the window really is, once it has come: that can be elsewhere.
            let came = l.chosen.as_ref().filter(|(.., came)| came.load(Ordering::Acquire));
            let real = came.and_then(|(i, h, _)| winwatch::seen_rect(HWND(*h as *mut _), l.show.items[*i].size)).map(|r| l.show.dip(r));
            l.scene.step(came.is_some(), real, now);
            if l.scene.is_over(now) {
                self.leaving = None;
                return;
            }
            self.draw_leaving();
            return self.leaving.iter_mut().for_each(|l| l.show.framed(true));
        }
        let Some(s) = self.show.as_mut().filter(|s| s.hwnd == hwnd) else { return };
        let now = s.frame();
        self.scene.line.tidy(now);
        self.draw();
        let more = self.show.as_ref().is_some_and(|s| s.moves(&self.scene, now));
        self.show.iter_mut().for_each(|s| s.framed(more));
    }

    /// Reads the icons not seen yet, on a thread of its own: some take long,
    /// and the row would stand still meanwhile.
    fn read_icons(&mut self) {
        // What is on its way out still shows its own.
        if self.leaving.is_none() {
            only_theirs(&mut self.icons, &self.list);
            only_theirs(&mut self.names, &self.list);
        }
        let mut missing: Vec<String> = Vec::new();
        for source in self.list.iter().map(|l| &l.icon) {
            if !self.icons.contains_key(source) {
                self.icons.insert(source.clone(), None);
                missing.push(source.clone());
            }
        }
        if missing.is_empty() {
            return;
        }
        let (tx, inbox) = (self.news.0.clone(), self.inbox.0 as isize);
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let tell = |read: Read| {
                let sent = tx.send(read).is_ok();
                unsafe {
                    let _ = PostMessageW(Some(HWND(inbox as *mut _)), WM_APP_SWITCH, WPARAM(ICONS_READ), LPARAM(0));
                }
                sent
            };
            // The names first: they are quick, and somebody may type already.
            for source in &missing {
                if let Some(name) = name_of(source)
                    && !tell(Read::Name(source.clone(), name))
                {
                    return;
                }
            }
            for source in missing {
                let read = icon_pixels_aside(&source, ICON_PX);
                if !tell(Read::Icon(source, read)) {
                    return;
                }
            }
        });
    }

    fn take_icons(&mut self) {
        let read: Vec<Read> = self.news.1.try_iter().collect();
        let mut named = false;
        for r in read {
            let (source, icon) = match r {
                Read::Name(source, name) => {
                    named = true;
                    self.names.insert(source, name);
                    continue;
                }
                Read::Icon(source, icon) => (source, icon),
            };
            let look: Look = icon.map(|(w, h, px)| (upload_pbgra(&self.dev, w, h, &px).ok(), shade_of(&px))).unwrap_or_default();
            // Its cards are drawn anew, with it.
            if let Some(s) = &mut self.show {
                s.new_look(&source, look.1, &spring::motion());
            }
            self.icons.insert(source, Some(look));
        }
        // Something was typed before it was known what the apps are called.
        if named && !self.typed.is_empty() && self.fitting() != self.scene.line.order() {
            return self.refit();
        }
        self.beat();
    }

    /// Which windows fit what is typed.
    fn fitting(&self) -> Vec<usize> {
        let open: Vec<usize> = (0..self.list.len()).filter(|i| !self.list[*i].gone).collect();
        let name = |source: &String| self.names.get(source).map_or("", String::as_str);
        let all: Vec<(&str, &str)> = open.iter().map(|i| &self.list[*i]).map(|l| (name(&l.icon), l.title.as_str())).collect();
        filter::fitting(&all, &self.typed).into_iter().map(|i| open[i]).collect()
    }

    /// A key that types: with nothing typed yet a digit jumps to that window,
    /// else the windows that don't fit go.
    fn on_typed(&mut self, vk: u32) {
        // Chosen already, and Alt is still held.
        if self.list.is_empty() {
            return;
        }
        if self.typed.is_empty()
            && let Some(n) = filter::digit_of(vk)
        {
            if n < self.scene.line.len() {
                let now = self.now();
                self.scene.line.go_to(n, now);
                self.finish();
            }
            return;
        }
        if !typed(&mut self.typed, vk == u32::from(VK_BACK.0), || filter::letter_of(vk)) {
            return;
        }
        self.refit();
        if self.show.is_none() {
            // Whoever types wants to see what is left.
            self.stop_timer(TIMER_SHOW);
            self.open();
        }
    }

    /// Something else is typed: the first window that fits is chosen, and the
    /// cards find their new places.
    fn refit(&mut self) {
        let fits = self.fitting();
        self.line_up(fits, 0, &[]);
    }

    /// These windows are in the row now, the one at place `at` in the middle.
    fn line_up(&mut self, order: Vec<usize>, at: usize, closed: &[usize]) {
        let (now, typed, none) = (self.now(), !self.typed.is_empty(), order.is_empty());
        // The digits that jump are on the cards only while they do.
        self.scene.line.reorder(order, at, !typed, closed, now);
        self.scene.typing(typed, none, now);
        self.write_words();
        self.beat();
        self.say_chosen();
    }

    /// The box with what is typed, made anew.
    fn write_words(&mut self) {
        if let Some(s) = &mut self.show {
            s.write(&self.typed, self.scene.line.len() == 0, self.scene.card(), &self.text, &self.theme);
        }
    }

    /// Puts everything where it is now.
    fn draw(&mut self) {
        let Some(s) = &mut self.show else { return };
        let now = s.now();
        if let Err(e) = s.put(&self.scene, &self.text, &self.theme, &self.icons, now) {
            log::debug(&format!("alt+tab draw failed: {e}"));
        }
    }

    fn draw_leaving(&mut self) {
        let Some(l) = &mut self.leaving else { return };
        let now = l.show.now();
        if let Err(e) = l.show.put(&l.scene, &self.text, &self.theme, &self.icons, now) {
            log::debug(&format!("alt+tab draw failed: {e}"));
        }
    }

    /// Alt was let go: the chosen window comes, and its picture flies there.
    fn finish(&mut self) {
        // Nothing fits what is typed: nothing changes.
        let Some((chosen, hwnd)) = self.scene.line.chosen().and_then(|i| Some((i, self.list.get(i)?.hwnd))) else { return self.leave() };
        let mut scene = self.end();
        self.before = None;
        let window = HWND(hwnd as *mut _);
        // A game that takes the whole screen must find nothing of ours on it, or
        // it minimises itself again: no flight there.
        if winwatch::is_fullscreen_window(window) || winwatch::comes_back_fullscreen(window) {
            (self.show, self.leaving) = (None, None);
            return winwatch::activate(hwnd);
        }
        let Some(mut show) = self.show.take() else {
            winwatch::activate_aside(hwnd);
            return;
        };
        let size = show.items.get(chosen).map(|i| i.size).unwrap_or_default();
        let (to, hold) = match winwatch::seen_rect(window, size) {
            Some(r) => (Some(r), Duration::ZERO),
            // Minimised: Windows says where it will be, and moves it there.
            None => (places::back_at(window), if crate::ui::hover::animations_on() { RESTORE } else { Duration::ZERO }),
        };
        // The window comes meanwhile: some take long, and nothing here waits.
        let came = winwatch::activate_aside(hwnd);
        scene.go_home(chosen, to.map(|r| show.dip(r)), hold, show.now());
        show.lift(chosen);
        self.see_off(show, scene, Some((chosen, hwnd, came)));
    }

    /// What shows is on its way out from now on.
    fn see_off(&mut self, show: Show, scene: Scene, chosen: Option<Chosen>) {
        // What is clicked from now on is meant for the windows.
        set_click_through(show.hwnd, true);
        self.leaving = Some(Leaving { show, scene, chosen });
        self.draw_leaving();
        self.leaving.iter_mut().for_each(|l| l.show.beat());
    }

    /// Nothing is chosen any more. What shows may still be on its way out, by
    /// the scene that is given back.
    fn end(&mut self) -> Scene {
        self.stop_timer(TIMER_SHOW);
        self.stop_timer(TIMER_WATCH);
        self.list.clear();
        self.typed.clear();
        std::mem::replace(&mut self.scene, nobody())
    }

    /// Everything stays as it was: the cards go back to their windows.
    fn leave(&mut self) {
        // A click has chosen already, and Alt is only now let go.
        if self.list.is_empty() {
            return;
        }
        let mut scene = self.end();
        if let Some(h) = self.before.take() {
            winwatch::activate_aside(h);
        }
        if let Some(show) = self.show.take() {
            scene.go_back(show.now());
            self.see_off(show, scene, None);
        }
    }

    fn on_click(&mut self, at: (f32, f32), middle: bool) {
        let Some(s) = &self.show else { return };
        let (at, now) = (s.on_screen(at), s.now());
        let hit = self.scene.moment(now).cards.into_iter().rev().find(|c| c.card.rect.contains(at.0, at.1)).map(|c| c.window);
        match hit {
            Some(w) if middle => self.close(Some(w)),
            Some(w) => {
                // One that is just closing is nowhere any more.
                if let Some(at) = self.scene.line.order().iter().position(|o| *o == w) {
                    self.scene.line.go_to(at, now);
                    self.finish();
                }
            }
            // Beside the windows: nothing changes.
            None if !middle => self.leave(),
            None => {}
        }
    }

    /// Asks a window to close, and takes it out.
    fn close(&mut self, window: Option<usize>) {
        if let Some(i) = window.filter(|i| self.list.get(*i).is_some_and(|l| !l.gone)) {
            winwatch::close(self.list[i].hwnd);
            self.take_out(&[i]);
        }
    }

    /// These windows have closed: their cards go, and the others close up. The
    /// chosen one stays that; if it is gone, the next one is.
    fn take_out(&mut self, closed: &[usize]) {
        if closed.is_empty() {
            return;
        }
        closed.iter().for_each(|i| self.list[*i].gone = true);
        if self.list.iter().all(|l| l.gone) {
            return self.leave();
        }
        let line = &self.scene.line;
        let stays = |i: &&usize| !self.list[**i].gone;
        let order: Vec<usize> = line.order().iter().filter(stays).copied().collect();
        let at = next_at(line.order().iter().take(line.at()).filter(stays).count(), order.len());
        self.line_up(order, at, closed);
    }
}

/// A key was typed: `back` takes the last letter away, another adds its own.
/// Whether anything is different now.
fn typed(words: &mut String, back: bool, letter: impl FnOnce() -> Option<char>) -> bool {
    if back {
        return words.pop().is_some();
    }
    let full = words.chars().count() >= filter::MOST;
    // A space before anything else would only be a box with nothing in it.
    match letter().filter(|c| !full && (*c != ' ' || !words.is_empty())) {
        Some(c) => {
            words.push(c);
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_are_kept_and_taken_away_again() {
        let mut w = String::new();
        assert!(!typed(&mut w, true, || None), "nothing to take away");
        assert!(!typed(&mut w, false, || Some(' ')), "a space first says nothing");
        assert!(typed(&mut w, false, || Some('a')) && typed(&mut w, false, || Some(' ')) && typed(&mut w, false, || Some('b')));
        assert_eq!(w, "a b");
        assert!(!typed(&mut w, false, || None), "a key without a letter");
        assert!(typed(&mut w, true, || None));
        assert_eq!(w, "a ");
        while typed(&mut w, false, || Some('x')) {}
        assert_eq!(w.chars().count(), filter::MOST);
    }

    /// Goes through the real windows and back to the one in front (Esc), so
    /// nothing changes. Keeps one very small picture of the screen (NP_SHOTS),
    /// too small to read. Run: cargo test live_the_windows -- --ignored --nocapture
    #[test]
    #[ignore = "shows Alt+Tab on screen for a while"]
    fn live_the_windows_glide_past() {
        use crate::render::device::tests::{graphics_mb, memory};
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage};
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let cfg = Config::default();
        SWITCHER.with(|s| *s.borrow_mut() = Some(Switcher::start(&cfg, &dev).unwrap()));
        let pump = |ms: u64| {
            let until = Instant::now() + std::time::Duration::from_millis(ms);
            let mut m = MSG::default();
            let (mut frames, mut longest, mut sum) = (0, 0.0f32, 0.0f32);
            let mut opened = None;
            while Instant::now() < until {
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    // Alt isn't really held: the watch would end it.
                    if m.message == WM_TIMER && m.wParam.0 == TIMER_WATCH {
                        continue;
                    }
                    let t = Instant::now();
                    unsafe {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                    if m.message == WM_TIMER && m.wParam.0 == TIMER_SHOW {
                        opened = Some(t.elapsed().as_secs_f32() * 1000.0);
                    }
                    if m.message == WM_APP_FRAME {
                        frames += 1;
                        let ms = t.elapsed().as_secs_f32() * 1000.0;
                        (longest, sum) = (longest.max(ms), sum + ms);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            println!("{ms} ms: {frames} frames, {:.1} ms each, the longest {longest:.1} ms; opening took {opened:?} ms", sum / frames.max(1) as f32);
        };
        println!("before: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        let front = winwatch::foreground();
        let say = |s: Says| SWITCHER.with(|w| w.borrow_mut().as_mut().unwrap().on_key(s));
        let t = Instant::now();
        say(Says::Next);
        println!("the windows were read in {} ms", t.elapsed().as_millis());
        pump(700);
        let n = SWITCHER.with(|w| w.borrow().as_ref().unwrap().list.len());
        let pictures = SWITCHER.with(|w| w.borrow().as_ref().unwrap().show.as_ref().map(Show::pictures));
        println!("{n} windows, {pictures:?} with a live picture");
        if let (Some(dir), Some(m)) = (std::env::var_os("NP_SHOTS"), monitors::cursor_monitor()) {
            const EACH: usize = 6;
            let shot = crate::tools::capture::grab(m.rect).unwrap();
            let (w, h) = (m.rect.width() as usize, m.rect.height() as usize);
            let small: Vec<u8> = (0..h / EACH).flat_map(|y| (0..w / EACH).flat_map(move |x| [(y * EACH * w + x * EACH) * 4; 4].into_iter().enumerate().map(|(k, i)| i + k))).map(|i| shot.px[i]).collect();
            std::fs::write(std::path::Path::new(&dir).join(format!("live-switch-{}x{}.raw", w / EACH, h / EACH)), small).unwrap();
        }
        for _ in 0..3 {
            say(Says::Next);
            pump(160);
        }
        pump(500);
        println!("open: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        let shows = || SWITCHER.with(|w| w.borrow().as_ref().is_some_and(|s| s.show.is_some() || s.leaving.is_some()));
        say(Says::Cancel);
        pump(700);
        assert!(!shows());
        assert_eq!(winwatch::foreground(), front, "Esc leaves everything as it was");
        println!("closed: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        // There and back, to the window that is in front already.
        say(Says::Next);
        pump(400);
        say(Says::Back);
        pump(300);
        let t = Instant::now();
        say(Says::Done);
        println!("Alt let go: this thread was busy for {:.1} ms", t.elapsed().as_secs_f32() * 1000.0);
        let t = Instant::now();
        while shows() {
            pump(5);
            assert!(t.elapsed().as_secs() < 2);
        }
        println!("the window was free after {} ms", t.elapsed().as_millis());
        assert_eq!(winwatch::foreground(), front);
        dev.rest();
        pump(300);
        dev.rest();
        println!("rested: graphics {:.1} MB, {}", graphics_mb(&dev), memory());
        SWITCHER.with(|s| *s.borrow_mut() = None);
    }

    /// Alt+Tab as from Task Manager: our hook gets no key that a program
    /// sends, as it gets none of an administrator's window, so Windows' own
    /// opens. Ours must take its place, and the window in front must be the
    /// same at the end. Run: cargo test live_ours_takes -- --ignored --nocapture
    #[test]
    #[ignore = "shows Alt+Tab on screen for a while, and presses keys"]
    fn live_ours_takes_the_place_of_windows_own() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_TAB};
        use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, MSG, PM_REMOVE, PeekMessageW};
        let _queue = crate::ui_thread().unwrap();
        let dev = RenderDevice::new().unwrap();
        let mut s = Switcher::start(&Config::default(), &dev).unwrap();
        // The window in front now counts as an administrator's.
        static FRONT: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
        let front = winwatch::foreground();
        FRONT.store(front.unwrap_or_default(), Ordering::Relaxed);
        if front.is_none_or(winwatch::is_administrators) {
            return println!("not now: no key of ours reaches the window in front");
        }
        s.keeps_keys = |h| h == FRONT.load(Ordering::Relaxed);
        SWITCHER.with(|w| *w.borrow_mut() = Some(s));
        let press = |k: VIRTUAL_KEY, up: bool| unsafe {
            let ki = KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() };
            SendInput(&[INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }], size_of::<INPUT>() as i32);
        };
        let pump = |ms: u64, done: &dyn Fn() -> bool| {
            let since = Instant::now();
            let mut m = MSG::default();
            while since.elapsed().as_millis() < u128::from(ms) && !done() {
                while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                    unsafe { DispatchMessageW(&m) };
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            since.elapsed().as_millis()
        };
        let never = || false;
        let ours = || SWITCHER.with(|w| w.borrow().as_ref().and_then(|s| Some(s.show.as_ref().or(s.leaving.as_ref().map(|l| &l.show))?.hwnd.0 as isize)));
        press(VK_MENU, false);
        pump(30, &never);
        press(VK_TAB, false);
        press(VK_TAB, true);
        let took = pump(900, &|| ours().is_some() && winwatch::foreground() == ours());
        let (shows, in_front) = (ours().is_some(), winwatch::foreground() == ours());
        let (list, chosen) = SWITCHER.with(|w| w.borrow().as_ref().map(|s| (s.list.len(), s.scene.line.at())).unwrap());
        pump(500, &never);
        let still = ours().is_some() && winwatch::foreground() == ours();
        // Back to the window it began in (the mouse may have turned it
        // meanwhile), and Alt is let go.
        SWITCHER.with(|w| {
            let mut w = w.borrow_mut();
            let s = w.as_mut().unwrap();
            let now = s.now();
            s.scene.line.go_to(0, now);
            s.beat();
        });
        press(VK_MENU, true);
        let gone = pump(1200, &|| ours().is_none());
        pump(150, &never);
        let after = winwatch::foreground();
        SWITCHER.with(|w| *w.borrow_mut() = None);
        println!("ours shows: {shows}, in front after {took} ms: {in_front}, half a second later: {still}; {list} windows, number {chosen} chosen; gone {gone} ms after Alt");
        println!("the same window is in front again: {}", after == front);
        if after != front {
            winwatch::activate(front.unwrap());
        }
        assert!(shows && in_front && still && after == front);
        assert!(list < 2 || chosen == 1, "the window before is chosen");
    }

    #[test]
    fn the_window_in_front_comes_first_also_under_one_always_on_top() {
        let w = |hwnd: isize| Listed { hwnd, title: String::new(), icon: String::new(), depth: 0, gone: false };
        let mut list = vec![w(9), w(1), w(2)];
        assert!(front_first(&mut list, Some(1)));
        assert_eq!(list.iter().map(|x| x.hwnd).collect::<Vec<_>>(), [1, 9, 2]);
        assert!(!front_first(&mut list, Some(77)), "the desktop");
        assert!(!front_first(&mut list, None));
        assert_eq!(list[0].hwnd, 1);
    }

    #[test]
    fn a_notch_of_the_wheel_is_a_window_and_a_touchpad_sends_it_in_pieces() {
        let mut rest = 0;
        assert_eq!((notches(&mut rest, 120), notches(&mut rest, -120), notches(&mut rest, -360)), (-1, 1, 3));
        let by: Vec<i32> = (0..9).map(|_| notches(&mut rest, -30)).collect();
        assert_eq!(by, [0, 0, 0, 1, 0, 0, 0, 1, 0]);
        assert_eq!((notches(&mut rest, 30), rest), (0, 30), "turned back it begins anew");
    }

    #[test]
    fn what_is_known_of_windows_that_are_gone_is_forgotten() {
        let window = |icon: &str| Listed { hwnd: 1, title: String::new(), icon: icon.into(), depth: 0, gone: false };
        let mut known: HashMap<String, u32> = [("window:5", 5), ("app", 1), ("window:9", 9)].map(|(k, v)| (k.to_string(), v)).into();
        only_theirs(&mut known, &[window("app"), window("window:9"), window("new")]);
        let mut left: Vec<u32> = known.into_values().collect();
        left.sort_unstable();
        assert_eq!(left, [1, 9]);
    }

    #[test]
    fn after_a_window_that_closed_the_next_one_is_chosen() {
        assert_eq!((next_at(0, 3), next_at(2, 3), next_at(3, 3), next_at(0, 0)), (0, 2, 0, 0));
    }
}
