//! The setup's window: a sheet of glass with one small page for installing, one
//! for removing. It is moved by its empty places and closed by Esc.

use crate::i18n::{tr, trf};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint, ScreenToClient};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, HTCAPTION, HTCLIENT, IDC_ARROW, LoadCursorW, LoadIconW, MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_NOZORDER, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_TIMER, WNDCLASSEXW, WS_EX_APPWINDOW, WS_EX_NOREDIRECTIONBITMAP, WS_POPUP,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use super::identity::Outcome;
use super::install;
use crate::config::{self, Theme};
use crate::layout::RectF;
use crate::monitors;
use crate::render::device::RenderDevice;
use crate::settings::view::draw_mark;
use crate::settings::widgets;
use crate::ui::painter::Painter;
use crate::ui::parts::{self, Kind};
use crate::window::frame::raise;
use crate::window::sheet::{Sheet, middle_of};
use crate::winver;

const CLASS: PCWSTR = w!("PixelPerchSetup");
const W: f32 = 520.0;
const H: f32 = 372.0;
const PAD: f32 = 28.0;
/// The work in the background is done.
const WM_DONE: u32 = WM_APP + 101;
/// Close the window (once nothing of it is running any more).
const WM_LEAVE: u32 = WM_APP + 102;
/// Windows' message when the pointer leaves the window.
const WM_MOUSELEAVE: u32 = 0x02A3;
/// It has faded out.
const TIMER_GONE: usize = 1;

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Install { dir: PathBuf, notifications: bool },
    Remove { dir: PathBuf, data: bool },
    /// What is being done.
    Busy(&'static str),
    /// Title and what to know; the app runs, or is gone.
    Done(String, String),
    Trouble(String),
}

impl Page {
    pub fn install() -> Page {
        Self::install_on(winver::build())
    }

    /// The install page for a Windows of `build`, or why there is none.
    pub fn install_on(build: u32) -> Page {
        if build < winver::OLDEST {
            return Page::Trouble(tr("Halong needs Windows 11, or Windows 10 version 2004 or later.").into());
        }
        Page::Install { dir: install::default_dir(), notifications: true }
    }

    pub fn remove(dir: PathBuf) -> Page {
        Page::Remove { dir, data: false }
    }

    /// The main button, if there is one.
    fn button(&self) -> Option<&'static str> {
        match self {
            Page::Install { .. } => Some(tr("Install")),
            Page::Remove { .. } => Some(tr("Remove")),
            Page::Busy(_) => None,
            Page::Done(..) | Page::Trouble(_) => Some(tr("Close")),
        }
    }
}

fn installed_page(done: std::result::Result<Option<Outcome>, String>) -> Page {
    let how = tr("Rest the pointer on the island at the top of the screen to open it. It starts with Windows; that and everything else is in its Settings.");
    let later = |why: &str| format!("{how}\n\n{}", trf("Notifications aren't set up: {}. You can do it later in the Notifications tab.", &[&why]));
    let running = || tr("Halong is running").to_string();
    match done {
        Ok(None | Some(Outcome::Done)) => Page::Done(running(), how.into()),
        Ok(Some(Outcome::Declined)) => Page::Done(running(), later(tr("permission wasn't given"))),
        Ok(Some(Outcome::Failed(e))) => Page::Done(running(), later(e.trim().trim_end_matches('.'))),
        Err(e) => Page::Trouble(e),
    }
}

fn removed_page(done: std::result::Result<(), String>, data: bool) -> Page {
    match done {
        Ok(()) if data => Page::Done(tr("Halong is removed").into(), tr("Its settings and history are gone too.").into()),
        Ok(()) => Page::Done(tr("Halong is removed").into(), tr("Its settings are kept for the next time.").into()),
        Err(e) => Page::Trouble(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Main,
    Folder,
    Switch,
}

struct Win {
    hwnd: HWND,
    sheet: Sheet,
    page: Page,
    hits: Vec<(RectF, Hit)>,
    done: (Sender<Page>, Receiver<Page>),
}

/// Shows the window until it is closed.
pub fn show(page: Page) -> std::result::Result<(), String> {
    run(page).map_err(|e| {
        let text = HSTRING::from(format!("{}\n{}", tr("The window couldn't be opened."), e.message()));
        unsafe { MessageBoxW(None, &text, &HSTRING::from(crate::NAME), MB_OK | MB_ICONERROR) };
        e.to_string()
    })
}

fn run(page: Page) -> Result<()> {
    let _queue = crate::ui_thread()?;
    let hwnd = create(page)?;
    raise(hwnd);
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn create(page: Page) -> Result<HWND> {
    unsafe {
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
        let title = HSTRING::from(if matches!(page, Page::Remove { .. }) { tr("Remove Halong") } else { tr("Halong Setup") });
        let Some(m) = monitors::info_for(MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY)) else { return Err(windows::core::Error::empty()) };
        let at = middle_of(m.rect, m.scale, (W, H));
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_APPWINDOW;
        let hwnd = CreateWindowExW(ex, CLASS, &title, WS_POPUP, at.left, at.top, at.width(), at.height(), None, None, Some(instance.into()), None)?;
        let sheet = Sheet::new(hwnd, &RenderDevice::new()?, theme(), m.scale, (W, H))?;
        let win = Win { hwnd, sheet, page, hits: Vec::new(), done: channel() };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(win)) as isize);
        if let Some(w) = state(hwnd) {
            w.redraw();
        }
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        if let Some(w) = state(hwnd) {
            w.sheet.come();
        }
        Ok(hwnd)
    }
}

fn state(hwnd: HWND) -> Option<&'static mut Win> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut Win;
    // SAFETY: set from Box::into_raw in `create`, cleared in WM_NCDESTROY; only
    // this window's procedure (one UI thread) touches it.
    unsafe { p.as_mut() }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let usual = || unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
    match msg {
        WM_NCDESTROY => {
            let p = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) } as *mut Win;
            if !p.is_null() {
                drop(unsafe { Box::from_raw(p) });
            }
            usual()
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        WM_LEAVE => {
            if let Some(w) = state(hwnd) {
                let ms = w.sheet.go();
                unsafe {
                    SetTimer(Some(hwnd), TIMER_GONE, ms, None);
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_GONE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        // Twice on it isn't "as large as the screen".
        WM_NCLBUTTONDBLCLK => LRESULT(0),
        // Shows a dialog: nothing of the window may be held meanwhile.
        WM_LBUTTONDOWN if state(hwnd).and_then(|w| w.hit_at(lparam)) == Some(Hit::Folder) => {
            let picked = pick_folder(hwnd);
            if let (Some(w), Ok(dir)) = (state(hwnd), picked) {
                w.set_folder(install::folder_in(&dir));
            }
            LRESULT(0)
        }
        _ => state(hwnd).and_then(|w| w.handle(msg, wparam, lparam)).unwrap_or_else(usual),
    }
}

fn pick_folder(owner: HWND) -> Result<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(dialog.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        dialog.SetTitle(&HSTRING::from(tr("Where Halong goes")))?;
        // Fails too when it is closed without a choice.
        dialog.Show(Some(owner))?;
        let p = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(p.to_string().unwrap_or_default());
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(path)
    }
}

impl Win {
    fn handle(&mut self, msg: u32, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_DPICHANGED => {
                let r = unsafe { &*(lparam.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.sheet.rescale((wparam.0 & 0xFFFF) as f32 / 96.0);
                self.redraw();
            }
            // It is moved by any place where nothing can be pressed.
            WM_NCHITTEST => {
                let mut p = POINT { x: (lparam.0 & 0xFFFF) as i16 as i32, y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32 };
                unsafe {
                    let _ = ScreenToClient(self.hwnd, &mut p);
                }
                let at = LPARAM(((p.y as isize) << 16) | (p.x as isize & 0xFFFF));
                return Some(LRESULT(if self.hit_at(at).is_some() { HTCLIENT } else { HTCAPTION } as isize));
            }
            WM_MOUSEMOVE => {
                let r = self.under(lparam).map(|(r, _)| r);
                self.sheet.light(r);
            }
            WM_MOUSELEAVE => self.sheet.left(),
            WM_LBUTTONUP => self.sheet.press(None),
            WM_LBUTTONDOWN => {
                let at = self.sheet.point(lparam);
                self.sheet.press(Some(at));
                match self.hit_at(lparam) {
                    Some(Hit::Main) => self.go(),
                    Some(Hit::Switch) => self.flip(),
                    _ => {}
                }
            }
            WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
                VK_RETURN => self.go(),
                VK_ESCAPE => self.close(),
                _ => return None,
            },
            WM_DONE => {
                if let Ok(page) = self.done.1.try_recv() {
                    self.show(page);
                    raise(self.hwnd);
                }
            }
            WM_CLOSE => self.close(),
            _ => return None,
        }
        Some(LRESULT(0))
    }

    /// Another page takes this one's place.
    fn show(&mut self, page: Page) {
        self.page = page;
        self.sheet.turn();
        self.redraw();
    }

    /// Not in the middle of the work.
    fn close(&self) {
        if !matches!(self.page, Page::Busy(_)) {
            // Posted: destroying the window frees what is running here.
            unsafe {
                let _ = PostMessageW(Some(self.hwnd), WM_LEAVE, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn under(&self, lparam: LPARAM) -> Option<(RectF, Hit)> {
        let (x, y) = self.sheet.point(lparam);
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).copied()
    }

    fn hit_at(&self, lparam: LPARAM) -> Option<Hit> {
        self.under(lparam).map(|(_, h)| h)
    }

    fn set_folder(&mut self, to: PathBuf) {
        if let Page::Install { dir, .. } = &mut self.page {
            *dir = to;
            self.redraw();
        }
    }

    fn flip(&mut self) {
        match &mut self.page {
            Page::Install { notifications: on, .. } | Page::Remove { data: on, .. } => *on = !*on,
            _ => return,
        }
        self.redraw();
    }

    /// The main button.
    fn go(&mut self) {
        match self.page.clone() {
            Page::Install { dir, notifications } => {
                let busy = if notifications { tr("Installing. Windows asks for your permission for notifications…") } else { tr("Installing…") };
                self.work(busy, move || installed_page(install::install(&dir, notifications)));
            }
            Page::Remove { dir, data } => self.work(tr("Removing. Windows may ask for your permission…"), move || removed_page(install::uninstall(&dir, data), data)),
            Page::Busy(_) => {}
            Page::Done(..) | Page::Trouble(_) => self.close(),
        }
    }

    fn work(&mut self, busy: &'static str, job: impl FnOnce() -> Page + Send + 'static) {
        self.show(Page::Busy(busy));
        let (done, to) = (self.done.0.clone(), self.hwnd.0 as isize);
        crate::net::spawn("setup", move || {
            let _ = done.send(job());
            unsafe {
                let _ = PostMessageW(Some(HWND(to as *mut _)), WM_DONE, WPARAM(0), LPARAM(0));
            }
        });
    }

    fn redraw(&mut self) {
        let mut hits = Vec::new();
        let page = &self.page;
        self.sheet.draw(|p| draw(p, page, &mut hits));
        self.hits = hits;
    }
}

/// Light or dark, as Windows is.
fn theme() -> Theme {
    config::daylight::set(Some(config::daylight::read()));
    config::Config::default().active_theme().clone()
}

fn draw(p: &mut Painter, page: &Page, hits: &mut Vec<(RectF, Hit)>) {
    draw_head(p);
    let body = RectF { x: PAD, y: 100.0, w: W - 2.0 * PAD, h: H - 100.0 - 76.0 };
    match page {
        Page::Install { dir, notifications } => {
            draw_folder(p, RectF { h: 58.0, ..body }, &dir.to_string_lossy(), hits);
            let r = RectF { y: body.y + 66.0, h: 58.0, ..body };
            draw_switch(p, r, tr("Notifications in the island"), tr("Windows asks for your permission once"), *notifications, hits);
            let st = widgets::hint(p);
            p.text(tr("It starts with Windows, for this account only."), RectF { x: PAD, y: H - 54.0, w: W - 2.0 * PAD - 150.0, h: 20.0 }, &st);
        }
        Page::Remove { dir, data } => {
            draw_text(p, body, tr("Remove Halong from this PC?"), &trf("It is in {}", &[&dir.display()]));
            let r = RectF { y: body.y + 84.0, h: 58.0, ..body };
            draw_switch(p, r, tr("Delete settings and history too"), tr("Clipboard history, screenshots and wallpapers"), *data, hits);
        }
        Page::Busy(what) => draw_text(p, body, tr("One moment"), what),
        Page::Done(title, text) => draw_text(p, body, title, text),
        Page::Trouble(text) => draw_text(p, body, tr("That didn't work"), text),
    }
    if let Some(label) = page.button() {
        let w = parts::button_width(p, None, label).max(120.0);
        let b = RectF { x: W - PAD - w, y: H - 64.0, w, h: 38.0 };
        parts::button(p, b, Kind::Primary, None, label);
        hits.push((b, Hit::Main));
    }
}

fn draw_head(p: &mut Painter) {
    draw_mark(p, RectF { x: PAD, y: 30.0, w: 38.0, h: 38.0 });
    p.text(crate::NAME, RectF { x: PAD + 54.0, y: 26.0, w: 300.0, h: 28.0 }, &widgets::style(22.0, 600, p.theme.text));
    let st = widgets::said(p);
    p.text(&trf("Version {}", &[&env!("CARGO_PKG_VERSION")]), RectF { x: PAD + 54.0, y: 53.0, w: 300.0, h: 18.0 }, &st);
}

fn draw_text(p: &mut Painter, r: RectF, title: &str, text: &str) {
    p.text(title, RectF { h: 24.0, ..r }, &widgets::style(16.0, 600, p.theme.text));
    let st = widgets::style(13.0, 400, p.theme.dim());
    let mut y = r.y + 30.0;
    for part in text.lines() {
        widgets::lines(p, part, r.x, y, r.w, &st);
        y += widgets::lines_h(p, part, r.w, &st).max(8.0);
    }
}

/// A card with a label and what stands under it, as in Settings.
fn card(p: &mut Painter, r: RectF, label: &str, text: &str, room: f32) {
    widgets::card(p, r);
    let line = RectF { x: r.x + widgets::INSET, w: r.w - 2.0 * widgets::INSET - room, ..r };
    p.text(label, RectF { y: r.y + 9.0, h: 20.0, ..line }, &widgets::name(p));
    p.text(text, RectF { y: r.y + 29.0, h: 18.0, ..line }, &widgets::hint(p));
}

fn draw_folder(p: &mut Painter, r: RectF, dir: &str, hits: &mut Vec<(RectF, Hit)>) {
    let w = widgets::button_w(p, tr("Change"));
    card(p, r, tr("Folder"), dir, w + 12.0);
    let b = widgets::button(p, r.x + r.w - widgets::INSET - w, r.y + (r.h - widgets::BUTTON_H) / 2.0, tr("Change"));
    hits.push((b, Hit::Folder));
}

fn draw_switch(p: &mut Painter, r: RectF, label: &str, text: &str, on: bool, hits: &mut Vec<(RectF, Hit)>) {
    card(p, r, label, text, parts::SWITCH.0 + 12.0);
    parts::switch(p, r.x + r.w - widgets::INSET, r.y + r.h / 2.0, if on { 1.0 } else { 0.0 });
    hits.push((r, Hit::Switch));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(name: &str, page: &Page) -> Vec<Hit> {
        let mut hits = Vec::new();
        crate::ui::painter::shot::take(name, W as u32, H as u32, |p| draw(p, page, &mut hits));
        assert!(hits.iter().all(|(r, _)| r.x >= 0.0 && r.x + r.w <= W && r.y + r.h <= H));
        hits.into_iter().map(|(_, h)| h).collect()
    }

    /// On every glass there is, NP_LANG in another language. Run alone.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_setup() {
        use crate::settings::pictures as looks;
        let code = looks::speak();
        let dir = PathBuf::from(r"C:\Users\You\AppData\Local\Programs\Halong");
        let pages = [("install", Page::Install { dir: dir.clone(), notifications: true }), ("remove", Page::remove(dir)), ("done", installed_page(Ok(Some(Outcome::Declined))))];
        for (look, theme) in looks::themes() {
            for (name, page) in &pages {
                looks::on_desktop(&format!("setup-{code}-{look}-{name}"), (W + 80.0, H + 80.0), &theme, |p| {
                    looks::glass(p, RectF { x: 40.0, y: 40.0, w: W, h: H }, crate::window::sheet::RADIUS);
                    looks::at(p, 40.0, 40.0, |p| draw(p, page, &mut Vec::new()));
                });
            }
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }

    #[test]
    fn each_page_offers_what_can_be_done() {
        let dir = PathBuf::from(r"C:\Users\You\AppData\Local\Programs\Halong");
        assert_eq!(hits("setup-install", &Page::Install { dir: dir.clone(), notifications: true }), [Hit::Folder, Hit::Switch, Hit::Main]);
        assert_eq!(hits("setup-remove", &Page::remove(dir)), [Hit::Switch, Hit::Main]);
        assert_eq!(hits("setup-busy", &Page::Busy("Installing…")), []);
        assert_eq!(hits("setup-done", &installed_page(Ok(Some(Outcome::Declined)))), [Hit::Main]);
    }

    #[test]
    fn the_app_runs_even_without_notifications() {
        assert!(matches!(installed_page(Ok(Some(Outcome::Failed("no".into())))), Page::Done(_, t) if t.contains("no. You can do it later")));
        assert!(matches!(installed_page(Err("full".into())), Page::Trouble(t) if t == "full"));
    }

    #[test]
    fn an_older_windows_is_told_what_it_needs() {
        let told = tr("Halong needs Windows 11, or Windows 10 version 2004 or later.");
        for build in [0, 10240, 17763, 18362, 19040] {
            assert!(matches!(Page::install_on(build), Page::Trouble(t) if t == told), "{build}");
        }
    }

    #[test]
    fn windows_10_version_2004_and_every_later_windows_can_install() {
        for build in [19041, 19044, 22000, 22631, 26100] {
            assert!(matches!(Page::install_on(build), Page::Install { notifications: true, .. }), "{build}");
        }
    }
}
