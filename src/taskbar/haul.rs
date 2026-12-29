//! Dragging a window by its preview out of the dock, to another place or
//! screen. Its picture hangs on the pointer in a small window of its own, which
//! crosses screens by itself, and an outline shows where it will land. Over the
//! dock, or where its previews were, letting go changes nothing; nor does it
//! after Esc or another button.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::cell::Cell;
use std::sync::Once;

use windows::Foundation::Numerics::Vector2;
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, HWND_TOPMOST, KillTimer, LWA_ALPHA, RegisterClassExW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetPropW, SetTimer, SetWindowPos, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};

use super::geometry::Side;
use super::hide::Place;
use super::landing::{self, Landing};
use super::tip::Named;
use super::peek::{self, Shown, Thumb};
use super::{Host, WM_MOUSEHOVER, WM_MOUSELEAVE, winwatch};
use crate::config::{Rgba, Theme};
use crate::i18n::tr;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::render::device::RenderDevice;
use crate::render::island::IslandVisual;
use crate::render::outline::Outline;
use crate::ui::painter::{TextCache, draw_on};

/// Looks for Esc, and for a window that closes meanwhile. Later it takes away
/// what has faded, and looks where the window is now.
pub(super) const TIMER_HAUL: usize = 21;
const LOOK_MS: u32 = 60;
const OVER_MS: u32 = 200;
/// How long it says why a window stays.
const SAYS_MS: u32 = 4000;

/// The pointer has to come this far with the button down (DIP).
const FAR: f32 = 14.0;

const CARD_CLASS: PCWSTR = w!("PixelPerchCarry");
const MARK_CLASS: PCWSTR = w!("PixelPerchMark");
/// The corners of the carried picture, and of the outline (DIP).
const CARD_RADIUS: f32 = 15.0;
const MARK_RADIUS: f32 = 11.0;
/// The outline's line, and how far it stays inside the place it marks (DIP).
const LINE: f32 = 2.0;
const INSIDE: f32 = 3.0;

/// How far along a drag is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    Carried,
    /// Broken off, but a button is still down: letting go of it is nobody's click.
    GivenUp,
    /// Only its picture still fades.
    Over,
}

/// A window on the pointer.
pub(super) struct Haul {
    win: isize,
    /// The dock it came from. Its window hears of the pointer meanwhile.
    pub bar: usize,
    dock: HWND,
    /// Where the pointer holds the picture (px from its corner).
    grip: (i32, i32),
    /// Letting go here puts it back (screen px).
    home: RectI,
    /// Where it goes when it is let go of now, if anywhere.
    to: Option<Landing>,
    stage: Stage,
    card: Card,
    /// One for each screen it has been over.
    marks: Vec<Mark>,
}

thread_local! {
    /// Whether one is on (readable while the host is busy).
    static ON: Cell<bool> = const { Cell::new(false) };
}

impl Drop for Haul {
    fn drop(&mut self) {
        ON.set(false);
    }
}

/// Whether `msg` ends a drag, so that it must not be lost while the host is busy.
pub(super) fn waits(msg: u32) -> bool {
    ON.get() && matches!(msg, WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_CAPTURECHANGED)
}

/// Whether the pointer has come far enough from where the button went down for it
/// to be no click any more (px, on a screen with this scale).
pub(super) fn is_drag(from: (i32, i32), to: (i32, i32), scale: f32) -> bool {
    ((to.0 - from.0) as f32).hypot((to.1 - from.1) as f32) > FAR * scale
}

/// The previews at `peek`, and what is between them and the dock's edge of the
/// screen.
fn home_of(peek: RectI, screen: RectI, side: Side) -> RectI {
    match side {
        Side::Bottom => RectI { bottom: screen.bottom, ..peek },
        Side::Top => RectI { top: screen.top, ..peek },
        Side::Left => RectI { left: screen.left, ..peek },
        Side::Right => RectI { right: screen.right, ..peek },
    }
}

/// `text` in lines of at most `most` letters where that can be, broken between
/// words, and between letters that are written without spaces and count double.
fn lines_of(text: &str, most: usize) -> String {
    let wide = |c: char| c > '\u{2E80}';
    // Korean has wide letters, and spaces too.
    let loose = |c: char| wide(c) && !('\u{AC00}'..='\u{D7A3}').contains(&c);
    let ends = |c: char| matches!(c, '\u{3001}' | '\u{3002}' | '\u{FF0C}');
    let (mut out, mut used) = (String::new(), 0);
    for (n, word) in text.split(' ').enumerate() {
        let letters: Vec<char> = word.chars().collect();
        // A word is one piece; of wide letters each is, with the sign after it.
        let parts = letters.chunk_by(|a, b| ends(*b) || !loose(*a) && !loose(*b));
        for (k, part) in parts.enumerate() {
            let len: usize = part.iter().map(|c| if wide(*c) { 2 } else { 1 }).sum();
            let space = usize::from(n > 0 && k == 0);
            if used > 0 && used + space + len > most {
                out.push('\n');
                used = 0;
            } else if used > 0 && space > 0 {
                out.push(' ');
                used += 1;
            }
            out.extend(part);
            used += len;
        }
    }
    out
}

fn pointer() -> Option<(i32, i32)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok().map(|()| (p.x, p.y))
}

/// Whether Esc was pressed since this was last asked. The keyboard belongs to
/// another program, so nobody tells us.
pub(super) fn esc_pressed() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) != 0 }
}

fn a_button_is_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().any(|k| unsafe { GetAsyncKeyState(i32::from(k.0)) } < 0)
}

impl Host {
    /// The button is down on preview `k` since `at` (client px of the previews),
    /// and the pointer has left there: the window comes along.
    pub(super) fn take_window(&mut self, k: usize, at: (i32, i32)) {
        let Some(p) = &self.peek else { return };
        let (Some(&win), Some(card), Some(bar)) = (p.windows.get(k), p.card_on_screen(k), self.bar_index(p.dock)) else { return };
        let (b, dock, scale) = (&self.bars[bar], p.dock, p.scale());
        let grip = (p.rect.left + at.0 - card.left, p.rect.top + at.1 - card.top);
        let home = home_of(p.rect, b.monitor.rect, self.side);
        let title = self.tasks.window(win).map(|w| w.title.clone()).unwrap_or_default();
        let front = self.tasks.active() == Some(win);
        // The one before may still be fading.
        self.haul = None;
        let card = match Card::open(&self.dev, &self.text, &self.theme, win, card, scale, (&title, front)) {
            Ok(c) => c,
            Err(e) => return log::debug(&format!("taskbar: a preview can't be dragged: {e}")),
        };
        unsafe {
            // Before the previews go: with them would go the button that is down.
            SetCapture(dock);
            SetTimer(Some(dock), TIMER_HAUL, LOOK_MS, None);
        }
        // An earlier press doesn't count.
        esc_pressed();
        self.close_peek();
        self.haul = Some(Haul { win, bar, dock, grip, home, to: None, stage: Stage::Carried, card, marks: Vec::new() });
        // Not sooner: the previews lose the pointer, which ends nothing.
        ON.set(true);
        self.carry();
    }

    pub(super) fn is_hauling(&self, bar: usize) -> bool {
        self.haul.as_ref().is_some_and(|h| h.bar == bar && h.stage == Stage::Carried)
    }

    /// The picture follows the pointer, and where the window would go is marked.
    fn carry(&mut self) {
        let Some(at) = pointer() else { return };
        let on_dock = self.bars.iter().any(|b| b.hiding.place() == Place::Out && b.body().contains(at.0, at.1));
        let Some(h) = &mut self.haul else { return };
        h.card.move_to(at.0 - h.grip.0, at.1 - h.grip.1);
        let to = if on_dock || h.home.contains(at.0, at.1) { None } else { landing::landing(h.win, at) };
        if to != h.to {
            h.to = to;
            if let Err(e) = h.mark(&self.dev, self.theme.accent) {
                log::debug(&format!("taskbar: no outline: {e}"));
            }
        }
    }

    /// A message to the dock while a window is carried; `None`: not for it.
    pub(super) fn on_haul(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let h = self.haul.as_ref()?;
        let (dock, stage) = (h.dock, h.stage);
        let up = matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP);
        let left_down = wp.0 & MK_LBUTTON.0 as usize != 0;
        match (stage, msg) {
            (Stage::Over, _) => return None,
            // Taken away by something else, not by ourselves.
            (_, WM_CAPTURECHANGED) if lp.0 != dock.0 as isize => self.haul_over(OVER_MS),
            (Stage::Carried, WM_MOUSEMOVE) if left_down => self.carry(),
            (Stage::Carried, WM_LBUTTONUP) => self.drop_window(),
            // The button came up without a word.
            (Stage::Carried, WM_MOUSEMOVE) => self.haul_over(OVER_MS),
            (Stage::Carried, WM_RBUTTONDOWN | WM_MBUTTONDOWN) => self.give_up(),
            (Stage::GivenUp, _) if up && wp.0 & (MK_LBUTTON.0 | MK_RBUTTON.0 | MK_MBUTTON.0) as usize == 0 => self.haul_over(OVER_MS),
            (_, WM_MOUSEMOVE | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_CAPTURECHANGED | WM_MOUSELEAVE | WM_MOUSEHOVER) => {}
            _ => return None,
        }
        Some(LRESULT(0))
    }

    pub(super) fn on_haul_timer(&mut self) {
        let Some(h) = &self.haul else { return };
        match h.stage {
            Stage::Carried if esc_pressed() || !winwatch::is_open(h.win) => self.give_up(),
            Stage::Carried => self.carry(),
            Stage::GivenUp if a_button_is_down() => {}
            Stage::GivenUp => self.haul_over(OVER_MS),
            Stage::Over => {
                unsafe {
                    let _ = KillTimer(Some(h.dock), TIMER_HAUL);
                }
                self.haul = None;
                self.tip.hide();
                // It may be on another screen now.
                self.refresh_hiding();
            }
        }
    }

    /// The docks are about to be others: nothing is carried any more, and nothing looks
    /// after it.
    pub(super) fn drop_haul(&mut self) {
        let Some(h) = self.haul.take() else { return };
        ON.set(false);
        unsafe {
            let _ = KillTimer(Some(h.dock), TIMER_HAUL);
            if GetCapture() == h.dock {
                let _ = ReleaseCapture();
            }
        }
    }

    /// Nothing is moved; its picture goes.
    fn give_up(&mut self) {
        if let Some(h) = &mut self.haul {
            h.stage = Stage::GivenUp;
            h.vanish();
        }
    }

    /// The pointer is anybody's again; what still fades goes `ms` from now.
    fn haul_over(&mut self, ms: u32) {
        let Some(h) = &mut self.haul else { return };
        h.stage = Stage::Over;
        h.vanish();
        // First, as letting go of the pointer is told at once.
        ON.set(false);
        unsafe {
            let _ = ReleaseCapture();
            SetTimer(Some(h.dock), TIMER_HAUL, ms, None);
        }
    }

    /// Let go of: the window goes where the outline is.
    fn drop_window(&mut self) {
        self.carry();
        let Some(h) = &mut self.haul else { return };
        let (win, bar, to) = (h.win, h.bar, h.to.take());
        self.haul_over(OVER_MS);
        let Some(to) = to.filter(|_| winwatch::is_open(win)) else { return };
        if landing::move_to(win, &to) {
            // One that was minimised comes out of its button.
            self.note_button(win, bar);
            winwatch::come_to_front(HWND(win as *mut _));
        } else {
            self.say_it_stays(bar);
        }
    }

    fn say_it_stays(&mut self, bar: usize) {
        let (Some(at), Some(h)) = (pointer(), &self.haul) else { return };
        let mon = crate::monitors::cursor_monitor().or_else(|| self.bars.get(bar).map(|b| b.monitor.clone()));
        let Some(mon) = mon else { return };
        let words = format!("{}\n{}", tr("This window stays where it is"), lines_of(tr("It runs as administrator, so Windows does not let others move it."), 48));
        unsafe {
            SetTimer(Some(h.dock), TIMER_HAUL, SAYS_MS, None);
        }
        let anchor = RectI { left: at.0, top: at.1, right: at.0 + 1, bottom: at.1 + 1 };
        self.tip.show(&self.dev, &self.text, &self.theme, &Named { text: &words, anchor, mon: &mon, side: self.side, grown: false, dock: h.dock.0 as isize });
    }
}

impl Haul {
    /// Shows the outline where it is to land, and none on other screens.
    fn mark(&mut self, dev: &RenderDevice, accent: Rgba) -> Result<()> {
        for m in &mut self.marks {
            if self.to.is_none_or(|t| t.screen != m.screen) {
                m.outline.hide()?;
            }
        }
        let Some(to) = self.to else { return Ok(()) };
        if !self.marks.iter().any(|m| m.screen == to.screen) {
            self.marks.push(Mark::open(dev, to.screen, to.scale, accent, self.card.hwnd)?);
        }
        let Some(m) = self.marks.iter_mut().find(|m| m.screen == to.screen) else { return Ok(()) };
        let here = |r: RectI| RectF { x: (r.left - to.screen.left) as f32, y: (r.top - to.screen.top) as f32, w: r.width() as f32, h: r.height() as f32 };
        if !m.outline.is_shown() {
            // It opens out of the picture.
            m.outline.go(here(self.card.at), CARD_RADIUS * to.scale)?;
        }
        m.outline.go(here(to.seen).inset((INSIDE * to.scale).round()), MARK_RADIUS * to.scale)
    }

    fn vanish(&mut self) {
        self.card.vanish();
        for m in &mut self.marks {
            let _ = m.outline.hide();
        }
    }
}

/// The picture on the pointer: the window's title and what it looks like now.
struct Card {
    hwnd: HWND,
    /// Where it is (screen px).
    at: RectI,
    visual: IslandVisual,
    /// Dropped before the window it is on.
    thumb: Option<Thumb>,
}

impl Card {
    /// In the place of the preview it was, at `at`.
    fn open(dev: &RenderDevice, text: &TextCache, theme: &Theme, win: isize, at: RectI, scale: f32, title: (&str, bool)) -> Result<Card> {
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_NOREDIRECTIONBITMAP;
        let hwnd = window(CARD_CLASS, ex, at)?;
        let (w, h) = (at.width() as f32, at.height() as f32);
        let built = (|| {
            let on = BOOL(1);
            unsafe {
                let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32);
            }
            let mut visual = IslandVisual::beneath(dev, hwnd)?;
            visual.set_pace(super::pace());
            visual.set_theme(theme)?;
            visual.resize_content(dev, w, h)?;
            visual.set_shape(Vector2 { x: w, y: h }, Vector2 { x: 0.0, y: 0.0 }, CARD_RADIUS * scale, None, 0.0, false)?;
            let c = peek::Card::alone();
            let thumb = Thumb::fitted_in(hwnd, win, c.picture, scale);
            draw_on(visual.content_surface(), &dev.dwrite, text, theme, scale, |p| peek::paint_card(p, &c, &Shown { title: title.0.into(), front: false, icon: None }, thumb.is_some()))?;
            unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), at.left, at.top, at.width(), at.height(), SWP_SHOWWINDOW | SWP_NOACTIVATE)? };
            Ok((visual, thumb))
        })();
        match built {
            Ok((visual, thumb)) => Ok(Card { hwnd, at, visual, thumb }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }

    fn move_to(&mut self, left: i32, top: i32) {
        self.at = RectI { left, top, right: left + self.at.width(), bottom: top + self.at.height() };
        unsafe {
            let _ = SetWindowPos(self.hwnd, None, left, top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// The glass shrinks and fades; the window's picture, which is Windows' own,
    /// can't, so it goes first.
    fn vanish(&mut self) {
        if let Some(t) = self.thumb.take() {
            let _ = t.hide();
        }
        let middle = Vector2 { x: self.at.width() as f32 / 2.0, y: self.at.height() as f32 / 2.0 };
        if let Err(e) = self.visual.pop(middle, false) {
            log::debug(&format!("taskbar: a carried picture doesn't fade: {e}"));
        }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        self.thumb = None;
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The outline over one screen. Every click goes through it.
struct Mark {
    hwnd: HWND,
    screen: RectI,
    outline: Outline,
}

impl Mark {
    /// Over all of `screen`, right beneath the window `above`.
    fn open(dev: &RenderDevice, screen: RectI, scale: f32, accent: Rgba, above: HWND) -> Result<Mark> {
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let hwnd = window(MARK_CLASS, ex, screen)?;
        let built = (|| unsafe {
            // As large as the screen, but no fullscreen app that other programs
            // or Windows' taskbar should make way for.
            let _ = SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as *mut _)));
            // Without this a layered window shows nothing.
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)?;
            let outline = Outline::new(dev, hwnd, (LINE * scale).round().max(1.0), accent)?;
            SetWindowPos(hwnd, Some(above), screen.left, screen.top, screen.width(), screen.height(), SWP_SHOWWINDOW | SWP_NOACTIVATE)?;
            Ok(outline)
        })();
        match built {
            Ok(outline) => Ok(Mark { hwnd, screen, outline }),
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                Err(e)
            }
        }
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn window(class: PCWSTR, ex: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE, r: RectI) -> Result<HWND> {
    static ONCE: Once = Once::new();
    unsafe {
        let instance = GetModuleHandleW(None)?.into();
        ONCE.call_once(|| {
            for name in [CARD_CLASS, MARK_CLASS] {
                RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: name, ..Default::default() });
            }
        });
        CreateWindowExW(ex, class, w!(""), WS_POPUP, r.left, r.top, r.width(), r.height(), None, None, Some(instance), None)
    }
}

/// Nothing is meant for them: the dock's window hears of the pointer.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_press_becomes_a_drag_only_after_a_way() {
        assert!(!is_drag((100, 100), (100, 100), 1.0));
        assert!(!is_drag((100, 100), (110, 109), 1.0), "a hand is never quite still");
        assert!(is_drag((100, 100), (100, 85), 1.0) && is_drag((100, 100), (111, 111), 1.0));
        assert!(!is_drag((100, 100), (100, 80), 1.5), "as far to the eye on every screen");
    }

    #[test]
    fn home_is_the_previews_and_the_way_to_the_docks_edge() {
        let (screen, peek) = (RectI { left: 0, top: 0, right: 1920, bottom: 1080 }, RectI { left: 700, top: 800, right: 1100, bottom: 960 });
        for (side, inside, outside) in [(Side::Bottom, (900, 1079), (900, 700)), (Side::Top, (900, 0), (900, 1000)), (Side::Left, (0, 900), (1200, 900)), (Side::Right, (1919, 900), (600, 900))] {
            let home = home_of(peek, screen, side);
            assert!(home.contains(inside.0, inside.1) && home.contains(900, 900), "{side:?}");
            assert!(!home.contains(outside.0, outside.1), "{side:?}");
        }
    }

    #[test]
    fn while_nothing_is_carried_no_message_waits() {
        assert!(!waits(WM_LBUTTONUP) && !waits(WM_CAPTURECHANGED));
        ON.set(true);
        assert!([WM_LBUTTONUP, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_CAPTURECHANGED].into_iter().all(waits));
        assert!(!waits(WM_MOUSEMOVE), "the next one comes anyway");
        ON.set(false);
    }

    #[test]
    fn why_a_window_stays_is_said_in_short_lines() {
        assert_eq!(lines_of("It runs as administrator", 12), "It runs as\nadministrator");
        assert_eq!(lines_of("short", 12), "short");
        assert_eq!(lines_of("此窗口以管理员身份运行，Windows 禁止其他程序移动它。", 24), "此窗口以管理员身份运行，\nWindows 禁止其他程序移动\n它。");
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src/i18n/lang/more/dock")).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let whole = crate::i18n::parse(&text)["It runs as administrator, so Windows does not let others move it."];
            let lines = lines_of(whole, 48);
            // The tip shows four, and the first says that it stays.
            assert!(lines.lines().count() <= 3, "{lines}");
            assert_eq!(lines.replace(['\n', ' '], ""), whole.replace(' ', ""));
        }
    }

    /// A window on its way over the screen, as the parts of it look: the outline
    /// is the compositor's own. Run: NP_SHOTS=<folder> cargo test picture_haul -- --ignored
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_haul() {
        use crate::ui::painter::shot;
        for (name, theme) in peek::pictures::themes() {
            shot::take(&format!("haul-{name}"), 900, 520, |p| {
                let p = &mut shot::as_if(p, &theme);
                let all = RectF { x: 0.0, y: 0.0, w: 900.0, h: 520.0 };
                let back = shot::landscape(p, 1800, 1040, 1);
                p.image(&back, all, 0.0);
                let a = theme.accent;
                let mark = RectF { x: 180.0, y: 60.0, w: 520.0, h: 340.0 }.inset(LINE / 2.0);
                p.round_rect(mark, MARK_RADIUS, Rgba(a.0, a.1, a.2, 0x1F));
                p.round_rect_stroke(mark, MARK_RADIUS, LINE, Rgba(a.0, a.1, a.2, 0xFF));
                p.moved(1.0, (330.0, 170.0), |p| {
                    let c = peek::Card::alone();
                    peek::pictures::glass(p, c.rect, CARD_RADIUS);
                    let pic = shot::landscape(p, 400, 224, 3);
                    p.image(&pic, c.picture, 0.0);
                    peek::paint_card(p, &c, &Shown { title: "Report.docx".into(), ..Shown::default() }, true);
                });
            });
        }
    }
}
