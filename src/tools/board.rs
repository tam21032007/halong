//! Drawing on a picture: a window with the picture as large as it fits, and
//! above it a pen, an arrow, a frame, a blur and words, to be copied or saved
//! beside the original. What is drawn is kept by `sketch`; here is how it looks,
//! on the screen and in the file.
//!
//! A window's state is taken out of `BOARDS` while it handles a message, so what
//! Windows sends in the middle of that finds none (and waits in `LATER`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use windows::Foundation::Numerics::{Matrix3x2, Vector2, Vector3};
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionDrawingSurface, CompositionStretch, SpriteVisual, VisualCollection};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_MAP_OPTIONS_READ, ID2D1Bitmap1, ID2D1Device,
};
use windows::Win32::Graphics::DirectWrite::IDWriteFactory;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetSystemMetrics, HICON, HTCLIENT, IDC_ARROW, IDC_CROSS, IDC_IBEAM,
    IMAGE_ICON, IsWindow, KillTimer, LR_DEFAULTCOLOR, LoadCursorW, LoadIconW, LoadImageW, MINMAXINFO, RegisterClassExW, SM_CXSMICON, SM_CYSMICON, SW_SHOWNORMAL,
    SWP_NOACTIVATE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowPos, ShowWindow, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_GETMINMAXINFO,
    WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_SETCURSOR, WM_SIZE, WM_TIMER,
    WNDCLASSEXW, WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use super::News;
use super::capture::{self, Saved, Shot};
use super::panel::fitted;
use super::sketch::{Mark, Sketch, Tool, arrow, grain};
use crate::config::{Rgba, Theme};
use crate::events::{AppEvent, EventSender};
use crate::i18n::{tr, trf};
use crate::layout::{RectF, RectI};
use crate::log;
use crate::net;
use crate::render::device::RenderDevice;
use crate::render::image::upload_pbgra;
use crate::render::picture;
use crate::settings::window::{glass, raise};
use crate::ui::ime::Cursor;
use crate::ui::painter::{Align, Painter, TextCache, TextStyle, draw_in, draw_on};

const CLASS: PCWSTR = w!("PixelPerchDrawing");
/// Sizes in DIP: the least the window takes, and what is around the picture.
const MIN_W: f32 = 850.0;
const MIN_H: f32 = 420.0;
const TOP: f32 = 64.0;
const SIDE: f32 = 20.0;
const FOOT: f32 = 44.0;
const BAR_H: f32 = 40.0;
/// The most of the screen a new window takes.
const MOST: f32 = 0.86;
/// Direct2D takes no picture that is longer (px).
const LONGEST: u32 = 16_384;
/// Rows drawn at once for the file: a whole large screen would take 30 MB more.
const ROWS: u32 = 1024;
const TIMER_LIVE: usize = 1;
/// What is being drawn is shown about as often as the screen changes.
const LIVE_MS: u32 = 10;
const TIMER_SAID: usize = 2;
const SAID_MS: u32 = 2600;
/// Windows' message when the pointer leaves the window.
const WM_MOUSELEAVE: u32 = 0x02A3;

const COLOURS: [Rgba; 6] = [
    Rgba(0xFF, 0x3B, 0x30, 0xFF), Rgba(0xFF, 0xC4, 0x00, 0xFF), Rgba(0x30, 0xC8, 0x5A, 0xFF), Rgba(0x1E, 0x8C, 0xFF, 0xFF), Rgba(0xFF, 0xFF, 0xFF, 0xFF), Rgba(0x14, 0x14, 0x16, 0xFF),
];

const GLYPH_PEN: char = '\u{E76D}';
const GLYPH_UNDO: char = '\u{E7A7}';
const GLYPH_REDO: char = '\u{E7A6}';
const GLYPH_COPY: char = '\u{E8C8}';
const GLYPH_SAVE: char = '\u{E74E}';

/// A picture that was read, to be drawn on.
pub struct Loaded {
    file: PathBuf,
    size: (u32, u32),
    px: Vec<u8>,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Loaded {:?}", self.size)
    }
}

/// Reads a picture in the background; `News::Board` brings it to `show`.
pub fn open(file: PathBuf, tx: EventSender) {
    net::spawn("board", move || {
        let loaded = read(file).map(Box::new).map_err(|e| e.to_string());
        tx.send(AppEvent::Tool(News::Board(loaded)));
    });
}

fn read(file: PathBuf) -> Result<Loaded> {
    let wic = picture::factory()?;
    let (w, h, px) = picture::pixels(&wic, &picture::open(&wic, &file)?, LONGEST)?;
    Ok(Loaded { file, size: (w, h), px })
}

/// Opens a window for it.
pub fn show(loaded: &Loaded, dev: &RenderDevice, theme: &Theme, tx: &EventSender) {
    if let Err(e) = create(loaded, dev, theme, tx) {
        log::debug(&format!("drawing window failed: {e}"));
    }
}

/// How saving or copying went, for the window `board`.
pub fn answer(board: isize, saved: &std::result::Result<Saved, String>, copied: bool) {
    let words = match saved {
        Ok(_) if copied => tr("Copied").to_string(),
        Ok(s) => trf("Saved as {}", &[&s.file.file_name().unwrap_or_default().to_string_lossy()]),
        Err(e) => {
            log::debug(&format!("a drawing wasn't kept: {e}"));
            tr("It couldn't be saved").to_string()
        }
    };
    with(HWND(board as *mut _), |b| {
        if b.busy.take() == Some(true) && saved.is_err() {
            b.sketch.not_saved();
        }
        b.say(words);
    });
}

thread_local! {
    static BOARDS: RefCell<HashMap<isize, Board>> = RefCell::new(HashMap::new());
    /// Came while the window was in the middle of another one.
    static LATER: RefCell<Vec<(isize, u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
}

/// Lends a window's state; `None` when it has none, or is busy.
fn with<R>(hwnd: HWND, f: impl FnOnce(&mut Board) -> R) -> Option<R> {
    let key = hwnd.0 as isize;
    let mut b = BOARDS.with_borrow_mut(|m| m.remove(&key))?;
    let r = f(&mut b);
    while let Some((_, m, w, l)) = LATER.with_borrow_mut(|q| q.iter().position(|m| m.0 == key).map(|i| q.remove(i))) {
        b.handle(m, w, l);
    }
    if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        BOARDS.with_borrow_mut(|m| m.insert(key, b));
    }
    Some(r)
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCDESTROY => {
            LATER.with_borrow_mut(|q| q.retain(|m| m.0 != hwnd.0 as isize));
            if let Some(b) = BOARDS.with_borrow_mut(|m| m.remove(&(hwnd.0 as isize))) {
                let tx = b.tx.clone();
                drop(b);
                // What its surfaces took can go back to Windows now.
                tx.send(AppEvent::Tool(News::BoardGone));
            }
        }
        WM_GETMINMAXINFO => {
            let scale = scale_of(hwnd, unsafe { GetDpiForWindow(hwnd) });
            // SAFETY: Windows passes a MINMAXINFO with this message.
            let info = unsafe { &mut *(lp.0 as *mut MINMAXINFO) };
            info.ptMinTrackSize.x = (MIN_W * scale) as i32;
            info.ptMinTrackSize.y = (MIN_H * scale) as i32;
            return LRESULT(0);
        }
        WM_CLOSE => {
            if with(hwnd, |b| b.may_close()).unwrap_or(true) {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
            }
            return LRESULT(0);
        }
        _ => match with(hwnd, |b| b.handle(msg, wp, lp)) {
            Some(Some(r)) => return r,
            Some(None) => {}
            None if matches!(msg, WM_SIZE | WM_CAPTURECHANGED | WM_TIMER) && LATER.with_borrow(|q| q.len() < 32) => LATER.with_borrow_mut(|q| q.push((hwnd.0 as isize, msg, wp, lp))),
            None => {}
        },
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn create(loaded: &Loaded, dev: &RenderDevice, theme: &Theme, tx: &EventSender) -> Result<()> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(instance.into()), PCWSTR(1 as _)).unwrap_or_default(),
            hIconSm: LoadImageW(Some(instance.into()), PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        // On the screen the pointer is on, in its middle.
        let screen = crate::monitors::cursor_monitor();
        let (work, scale) = screen.as_ref().map_or((RectI { left: 0, top: 0, right: 1280, bottom: 720 }, 1.0), |m| (crate::monitors::work_area(m.rect).unwrap_or(m.rect), m.scale));
        let (w, h) = first_size(loaded.size, scale, (work.width(), work.height()));
        let (x, y) = if screen.is_some() { (work.left + (work.width() - w) / 2, work.top + (work.height() - h) / 2) } else { (CW_USEDEFAULT, CW_USEDEFAULT) };
        let hwnd = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, CLASS, &HSTRING::from(tr("Draw on it")), WS_OVERLAPPEDWINDOW, x, y, w, h, None, None, Some(instance.into()), None)?;
        let board = Board::new(hwnd, loaded, dev, theme, tx).inspect_err(|_| {
            let _ = DestroyWindow(hwnd);
        })?;
        BOARDS.with_borrow_mut(|m| m.insert(hwnd.0 as isize, board));
        with(hwnd, |b| b.layout());
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        raise(hwnd);
        crate::taskbar::winwatch::come_to_front(hwnd);
    }
    Ok(())
}

/// Pixels in a DIP of the window, with the size chosen for everything.
fn scale_of(hwnd: HWND, dpi: u32) -> f32 {
    crate::monitors::window_scale(hwnd, dpi.max(96) as f32 / 96.0, crate::monitors::size())
}

/// A new window's size (px, with its title bar): the picture at its own size,
/// if the screen has the room.
fn first_size(px: (u32, u32), scale: f32, work: (i32, i32)) -> (i32, i32) {
    let title = 32.0;
    let want = |px: u32, around: f32, least: f32, room: i32| (px as f32 + around * scale).clamp(least * scale, (room as f32 * MOST).max(least * scale)) as i32;
    (want(px.0, 2.0 * SIDE + 16.0, MIN_W, work.0), want(px.1, TOP + FOOT + title, MIN_H, work.1))
}

/// Something in the bar to press.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Press {
    Tool(Tool),
    Colour(usize),
    Width(usize),
    Undo,
    Redo,
    Copy,
    Save,
}

impl Press {
    /// Its name, and the key that does the same.
    fn words(self) -> (&'static str, &'static str) {
        match self {
            Press::Tool(Tool::Pen) => (tr("Pen"), "1"),
            Press::Tool(Tool::Arrow) => (tr("Arrow"), "2"),
            Press::Tool(Tool::Frame) => (tr("Rectangle"), "3"),
            Press::Tool(Tool::Blur) => (tr("Blur"), "4"),
            Press::Tool(Tool::Words) => (tr("Text"), "5"),
            Press::Colour(_) => (tr("Colour"), ""),
            Press::Width(_) => (tr("Thickness"), ""),
            Press::Undo => (tr("Undo"), "Ctrl+Z"),
            Press::Redo => (tr("Redo"), "Ctrl+Y"),
            Press::Copy => (tr("Copy"), "Ctrl+C"),
            Press::Save => (tr("Save"), "Ctrl+S"),
        }
    }
}

/// What the bar shows.
struct Bar {
    /// The window (DIP).
    size: (f32, f32),
    tool: Tool,
    colour: usize,
    width: usize,
    can: (bool, bool),
    hover: Option<Press>,
    said: Option<String>,
    /// The picture's own size, as it will be saved.
    picture: (u32, u32),
    /// Without Mica the window paints its own background.
    solid: Option<Rgba>,
}

fn faint(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

fn draw_bar(p: &mut Painter, b: &Bar, hits: &mut Vec<(RectF, Press)>) {
    let theme = p.theme.clone();
    if let Some(c) = b.solid {
        p.round_rect(RectF { x: 0.0, y: 0.0, w: b.size.0, h: b.size.1 }, 0.0, c);
    }
    let y = (TOP - BAR_H) / 2.0;
    let mut group = |p: &mut Painter, x: f32, cell: f32, what: &[Press]| -> f32 {
        let all = RectF { x, y, w: cell * what.len() as f32 + 8.0, h: BAR_H };
        p.round_rect(all, BAR_H / 2.0, theme.well());
        for (i, press) in what.iter().enumerate() {
            let r = RectF { x: x + 4.0 + i as f32 * cell, y, w: cell, h: BAR_H };
            draw_press(p, r, *press, b);
            hits.push((r, *press));
        }
        all.x + all.w + 10.0
    };
    let x = group(p, SIDE, 38.0, &Tool::ALL.map(Press::Tool));
    let x = group(p, x, 28.0, &[0, 1, 2, 3, 4, 5].map(Press::Colour));
    let x = group(p, x, 30.0, &[0, 1, 2].map(Press::Width));
    let x = group(p, x, 36.0, &[Press::Undo, Press::Redo]);
    // From the right. In the smallest window some languages have no room for the
    // words: the line below says them then.
    let mut right = b.size.0 - SIDE;
    let bold = TextStyle { size: 13.0, weight: 600, ..TextStyle::default() };
    let wide = [Press::Save, Press::Copy].map(|press| p.text_width(press.words().0, &bold).ceil() + 52.0);
    let named = wide[0] + 8.0 + wide[1] <= right - x;
    for (i, (press, glyph)) in [(Press::Save, GLYPH_SAVE), (Press::Copy, GLYPH_COPY)].into_iter().enumerate() {
        let main = press == Press::Save;
        let st = TextStyle { color: if main { theme.on_accent() } else { theme.text }, ..bold };
        let words = press.words().0;
        let w = if named { wide[i] } else { 46.0 };
        let r = RectF { x: right - w, y: y + 2.0, w, h: BAR_H - 4.0 };
        let lit = b.hover == Some(press);
        p.round_rect(r, r.h / 2.0, if main { faint(theme.accent, if lit { 0xE4 } else { 0xFF }) } else { if lit { theme.raised() } else { theme.track() } });
        p.icon(glyph, RectF { x: r.x + 14.0, w: 18.0, ..r }, 14.0, st.color);
        if named {
            p.text(words, RectF { x: r.x + 38.0, w: w - 44.0, ..r }, &st);
        }
        hits.push((r, press));
        right = r.x - 8.0;
    }
    // Below the picture: what was done, what is under the pointer, or its size.
    let words = match (&b.said, b.hover) {
        (Some(s), _) => s.clone(),
        (None, Some(h)) => match h.words() {
            (name, "") => name.to_string(),
            (name, key) => format!("{name}  ·  {key}"),
        },
        _ => format!("{} × {}", b.picture.0, b.picture.1),
    };
    let st = TextStyle { size: 12.5, weight: if b.said.is_some() { 600 } else { 400 }, color: if b.said.is_some() { theme.text } else { theme.dim() }, align: Align::Center, ..TextStyle::default() };
    p.text(&words, RectF { x: SIDE, y: b.size.1 - FOOT + 8.0, w: b.size.0 - 2.0 * SIDE, h: 26.0 }, &st);
}

fn draw_press(p: &mut Painter, r: RectF, press: Press, b: &Bar) {
    let theme = p.theme.clone();
    let on = matches!(press, Press::Tool(t) if t == b.tool) || matches!(press, Press::Width(i) if i == b.width);
    let cell = RectF { x: r.x + 1.0, y: r.y + 4.0, w: r.w - 2.0, h: r.h - 8.0 };
    let round = cell.h.min(cell.w) / 2.0;
    if on {
        p.round_rect(cell, round, theme.accent);
    } else if b.hover == Some(press) && !matches!(press, Press::Colour(_)) {
        p.round_rect(cell, round, theme.track());
    }
    let ink = if on { theme.on_accent() } else { theme.text };
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let at = |x: f32, y: f32| Vector2 { x: cx + x, y: cy + y };
    match press {
        Press::Tool(Tool::Pen) => p.icon(GLYPH_PEN, cell, 16.0, ink),
        Press::Tool(Tool::Arrow) => {
            p.stroke(&[at(-6.0, 6.0), at(6.0, -6.0)], 1.7, ink);
            p.stroke(&[at(-1.5, -6.0), at(6.0, -6.0), at(6.0, 1.5)], 1.7, ink);
        }
        Press::Tool(Tool::Frame) => p.round_rect_stroke(RectF { x: cx - 8.0, y: cy - 6.0, w: 16.0, h: 12.0 }, 2.5, 1.7, ink),
        Press::Tool(Tool::Blur) => {
            // Squares of different strength, as what it makes of a picture.
            for (i, a) in [0xFF, 0x70, 0xB0, 0x50, 0xE0, 0x80, 0xC0, 0x60, 0xFF].into_iter().enumerate() {
                let (col, row) = ((i % 3) as f32, (i / 3) as f32);
                p.round_rect(RectF { x: cx - 7.5 + col * 5.2, y: cy - 7.5 + row * 5.2, w: 4.6, h: 4.6 }, 1.0, faint(ink, a));
            }
        }
        Press::Tool(Tool::Words) => p.text("T", cell, &TextStyle { size: 17.0, weight: 600, color: ink, align: Align::Center, ..TextStyle::default() }),
        Press::Colour(i) => {
            p.circle(cx, cy, 8.0, COLOURS[i]);
            p.round_rect_stroke(RectF { x: cx - 8.0, y: cy - 8.0, w: 16.0, h: 16.0 }, 8.0, 1.0, theme.line());
            if i == b.colour {
                p.round_rect_stroke(RectF { x: cx - 11.5, y: cy - 11.5, w: 23.0, h: 23.0 }, 11.5, 2.0, theme.text);
            }
        }
        Press::Width(i) => p.circle(cx, cy, [2.0, 3.5, 5.5][i], ink),
        Press::Undo | Press::Redo => {
            let (glyph, can) = if press == Press::Undo { (GLYPH_UNDO, b.can.0) } else { (GLYPH_REDO, b.can.1) };
            p.icon(glyph, cell, 14.0, if can { ink } else { theme.faint() });
        }
        // Drawn with their words.
        Press::Copy | Press::Save => {}
    }
}

/// A blurred part: the picture's own pixels put together into few large ones,
/// so nothing of what was there is left in the file.
struct Blurred {
    rect: RectF,
    few: ID2D1Bitmap1,
}

fn blurred(d2d: &ID2D1Device, picture: &ID2D1Bitmap1, rect: RectF, unit: f32) -> Result<Blurred> {
    let g = grain(rect, unit);
    let few = D2D_SIZE_U { width: ((rect.w / g).round() as u32).max(1), height: ((rect.h / g).round() as u32).max(1) };
    unsafe {
        let ctx = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let target = ctx.CreateBitmap(few, None, 0, &bitmap(D2D1_BITMAP_OPTIONS_TARGET))?;
        ctx.SetTarget(&target);
        ctx.BeginDraw();
        ctx.Clear(None);
        let (to, from) = (D2D_RECT_F { left: 0.0, top: 0.0, right: few.width as f32, bottom: few.height as f32 }, whole(rect));
        ctx.DrawBitmap(picture, Some(&to), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, Some(&from), None);
        ctx.EndDraw(None, None)?;
        Ok(Blurred { rect, few: target })
    }
}

fn bitmap(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

fn whole(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

/// Draws a mark in the picture's own pixels. `blur`: of a blur, what it makes
/// of the picture.
fn draw_mark(p: &mut Painter, m: &Mark, blur: Option<&Blurred>) {
    let v = |(x, y): (f32, f32)| Vector2 { x, y };
    match m {
        Mark::Line { points, width, colour } => match points.as_slice() {
            [one] => p.circle(one.0, one.1, width / 2.0, *colour),
            many => p.stroke(&many.iter().copied().map(v).collect::<Vec<_>>(), *width, *colour),
        },
        Mark::Arrow { from, to, width, colour } => {
            let (shaft, head) = arrow(*from, *to, *width);
            p.stroke(&shaft.map(v), *width, *colour);
            p.fill_polygon(&head.map(v), *colour);
        }
        Mark::Frame { rect, width, colour } => p.round_rect_stroke(*rect, width * 1.2, *width, *colour),
        Mark::Blur { .. } => {
            if let Some(b) = blur {
                unsafe { p.ctx.DrawBitmap(&b.few, Some(&whole(b.rect)), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
            }
        }
        Mark::Words { at, text, size, colour } => {
            let st = words(*size, *colour);
            let w = p.text_width(text, &st).ceil() + size;
            p.text(text, RectF { x: at.0, y: at.1, w, h: size * 1.4 }, &st);
        }
    }
}

fn words(size: f32, color: Rgba) -> TextStyle {
    TextStyle { size, weight: 700, color, ..TextStyle::default() }
}

/// The picture with everything drawn on it: premultiplied BGRA.
fn flat(d2d: &ID2D1Device, dwrite: &IDWriteFactory, text: &TextCache, picture: &ID2D1Bitmap1, (w, h): (u32, u32), sketch: &Sketch, blurs: &[Blurred]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    let theme = Theme::default();
    unsafe {
        let ctx = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
        let strip = D2D_SIZE_U { width: w, height: ROWS.min(h) };
        let target = ctx.CreateBitmap(strip, None, 0, &bitmap(D2D1_BITMAP_OPTIONS_TARGET))?;
        let read = ctx.CreateBitmap(strip, None, 0, &bitmap(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW))?;
        ctx.SetTarget(&target);
        for y in (0..h).step_by(ROWS as usize) {
            ctx.BeginDraw();
            ctx.Clear(None);
            let drawn = draw_in(&ctx, dwrite, text, &theme, y, |p| {
                let all = RectF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 };
                p.ctx.DrawBitmap(picture, Some(&whole(all)), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None);
                draw_marks(p, sketch.marks(), blurs);
            });
            ctx.EndDraw(None, None)?;
            drawn?;
            read.CopyFromBitmap(None, &target, None)?;
            let map = read.Map(D2D1_MAP_OPTIONS_READ)?;
            for row in 0..ROWS.min(h - y) {
                // SAFETY: the mapped picture has `pitch` bytes for each of its rows.
                out.extend_from_slice(std::slice::from_raw_parts(map.bits.add(row as usize * map.pitch as usize), w as usize * 4));
            }
            read.Unmap()?;
        }
    }
    Ok(out)
}

fn draw_marks(p: &mut Painter, marks: &[Mark], blurs: &[Blurred]) {
    for m in marks {
        let blur = if let Mark::Blur { rect } = m { blurs.iter().find(|b| b.rect == *rect) } else { None };
        draw_mark(p, m, blur);
    }
}

/// Draws with `f` in the picture's pixels, where the picture is at `at`.
fn on_picture(p: &mut Painter, at: (f32, f32), k: f32, f: impl FnOnce(&mut Painter)) {
    unsafe {
        let mut was = Matrix3x2::default();
        p.ctx.GetTransform(&mut was);
        p.ctx.SetTransform(&(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: at.0, m32: at.1 } * was));
        f(p);
        p.ctx.SetTransform(&was);
    }
}

/// One of the pictures the window is made of.
struct Layer {
    visual: SpriteVisual,
    surface: Option<CompositionDrawingSurface>,
}

impl Layer {
    fn new(dev: &RenderDevice, into: &VisualCollection) -> Result<Layer> {
        let visual = dev.compositor.CreateSpriteVisual()?;
        into.InsertAtTop(&visual)?;
        Ok(Layer { visual, surface: None })
    }

    /// `r`: where it is in the window (px).
    fn place(&mut self, dev: &RenderDevice, r: RectF) -> Result<()> {
        let surface = dev.create_surface(r.w, r.h)?;
        let brush = dev.compositor.CreateSurfaceBrushWithSurface(&surface)?;
        brush.SetStretch(CompositionStretch::None)?;
        brush.SetHorizontalAlignmentRatio(0.0)?;
        brush.SetVerticalAlignmentRatio(0.0)?;
        self.visual.SetBrush(&brush)?;
        self.visual.SetSize(Vector2 { x: r.w, y: r.h })?;
        self.visual.SetOffset(Vector3 { x: r.x, y: r.y, z: 0.0 })?;
        self.surface = Some(surface);
        Ok(())
    }
}

struct Board {
    hwnd: HWND,
    /// Its surfaces go with the window.
    dev: RenderDevice,
    tx: EventSender,
    _target: DesktopWindowTarget,
    /// From the back: the bar and what is around the picture, the picture with
    /// what is finished, and what is being drawn.
    bar: Layer,
    done: Layer,
    live: Layer,
    text: TextCache,
    theme: Theme,
    light: bool,
    file: PathBuf,
    size: (u32, u32),
    picture: ID2D1Bitmap1,
    sketch: Sketch,
    blurs: Vec<Blurred>,
    tool: Tool,
    colour: usize,
    width: usize,
    scale: f32,
    /// The window (px), and the picture in it (px, whole).
    client: (f32, f32),
    canvas: RectF,
    hits: Vec<(RectF, Press)>,
    hover: Option<Press>,
    said: Option<String>,
    /// It said that something isn't saved: asked again, it closes.
    asked: bool,
    /// Being saved or copied, and whether there was something unsaved in it.
    busy: Option<bool>,
    pending: bool,
    tracking: bool,
    half: Option<u16>,
    cursor: Cursor,
}

impl Board {
    fn new(hwnd: HWND, loaded: &Loaded, dev: &RenderDevice, theme: &Theme, tx: &EventSender) -> Result<Board> {
        let dev = dev.apart();
        let c = &dev.compositor;
        let interop: ICompositorDesktopInterop = c.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(hwnd, false)? };
        let root = c.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { x: 1.0, y: 1.0 })?;
        target.SetRoot(&root)?;
        let into = root.Children()?;
        let light = !crate::window::tray::wants_dark_menu(theme);
        glass(hwnd, light);
        let picture = upload_pbgra(&dev, loaded.size.0, loaded.size.1, &loaded.px)?;
        Ok(Board {
            hwnd,
            tx: tx.clone(),
            _target: target,
            bar: Layer::new(&dev, &into)?,
            done: Layer::new(&dev, &into)?,
            live: Layer::new(&dev, &into)?,
            text: TextCache::default(),
            theme: bar_theme(theme, light),
            light,
            file: loaded.file.clone(),
            size: loaded.size,
            picture,
            sketch: Sketch::new(loaded.size.0, loaded.size.1),
            blurs: Vec::new(),
            tool: Tool::Pen,
            colour: 0,
            width: 1,
            scale: scale_of(hwnd, unsafe { GetDpiForWindow(hwnd) }),
            client: (0.0, 0.0),
            canvas: RectF::default(),
            hits: Vec::new(),
            hover: None,
            said: None,
            asked: false,
            busy: None,
            pending: false,
            tracking: false,
            half: None,
            cursor: Cursor::default(),
            dev,
        })
    }

    /// How large the picture is shown.
    fn k(&self) -> f32 {
        self.canvas.w / self.size.0.max(1) as f32
    }

    fn layout(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
        }
        let client = ((r.right - r.left).max(1) as f32, (r.bottom - r.top).max(1) as f32);
        // Minimised: nothing to see, and it comes back at the size it had.
        if client.0 < 50.0 || client.1 < 50.0 {
            return;
        }
        if client != self.client {
            self.client = client;
            self.canvas = canvas(client, self.size, self.scale);
            let whole = RectF { x: 0.0, y: 0.0, w: client.0, h: client.1 };
            let placed = self.bar.place(&self.dev, whole).and_then(|_| self.done.place(&self.dev, self.canvas)).and_then(|_| self.live.place(&self.dev, self.canvas));
            if let Err(e) = placed {
                log::debug(&format!("drawing window: no surfaces: {e}"));
            }
        }
        self.redraw();
    }

    fn redraw(&mut self) {
        self.redraw_bar();
        self.redraw_done();
        self.redraw_live();
    }

    fn redraw_bar(&mut self) {
        let Some(surface) = &self.bar.surface else { return };
        let solid = (!crate::render::blur_behind()).then_some(if self.light { Rgba(0xF3, 0xF3, 0xF3, 0xFF) } else { Rgba(0x20, 0x20, 0x20, 0xFF) });
        let bar = Bar {
            size: (self.client.0 / self.scale, self.client.1 / self.scale),
            tool: self.tool,
            colour: self.colour,
            width: self.width,
            can: (self.sketch.can_undo(), self.sketch.can_redo()),
            hover: self.hover,
            said: self.said.clone(),
            picture: self.size,
            solid,
        };
        let mut hits = Vec::new();
        self.told(draw_on(surface, &self.dev.dwrite, &self.text, &self.theme, self.scale, |p| draw_bar(p, &bar, &mut hits)));
        self.hits = hits;
    }

    /// The picture and what is finished on it.
    fn redraw_done(&mut self) {
        self.blur_new();
        let Some(surface) = &self.done.surface else { return };
        let (k, all) = (self.k(), RectF { x: 0.0, y: 0.0, w: self.canvas.w, h: self.canvas.h });
        self.told(draw_on(surface, &self.dev.dwrite, &self.text, &self.theme, 1.0, |p| {
            // Seen through where the picture is.
            p.scaled_image(&self.picture, all);
            on_picture(p, (0.0, 0.0), k, |p| draw_marks(p, self.sketch.marks(), &self.blurs));
        }));
    }

    /// What is being drawn, alone: that is quick however large the picture is.
    fn redraw_live(&mut self) {
        let k = self.k();
        let Some(surface) = &self.live.surface else { return };
        let going = self.sketch.going();
        let blur = match going {
            Some(Mark::Blur { rect }) if rect.w >= 1.0 && rect.h >= 1.0 => blurred(&self.dev.d2d, &self.picture, *rect, self.sketch.unit()).ok(),
            _ => None,
        };
        let mut caret = None;
        self.told(draw_on(surface, &self.dev.dwrite, &self.text, &self.theme, 1.0, |p| {
            let Some(m) = going else { return };
            on_picture(p, (0.0, 0.0), k, |p| {
                draw_mark(p, m, blur.as_ref());
                match m {
                    Mark::Words { at, text, size, colour } => {
                        let x = at.0 + p.text_width(text, &words(*size, *colour));
                        let c = RectF { x: x + 1.0, y: at.1 + size * 0.15, w: (1.5 / k).max(1.0), h: size * 1.1 };
                        p.round_rect(c, 0.0, *colour);
                        caret = Some(c);
                    }
                    Mark::Blur { rect } => p.round_rect_stroke(*rect, 0.0, (1.0 / k).max(0.5), Rgba(0xFF, 0xFF, 0xFF, 0xB0)),
                    _ => {}
                }
            });
        }));
        // Where a keyboard that composes opens its list.
        let caret = caret.map(|c| {
            let at = |v: f32, from: f32| (from + v * k) as i32;
            RectI { left: at(c.x, self.canvas.x), top: at(c.y, self.canvas.y), right: at(c.x, self.canvas.x) + 2, bottom: at(c.y + c.h, self.canvas.y) }
        });
        self.cursor.drawn(self.hwnd, caret);
    }

    fn told(&self, r: Result<()>) {
        if let Err(e) = r {
            log::debug(&format!("drawing window: {e}"));
        }
    }

    /// Makes what the blurs show, and lets go of those taken back.
    fn blur_new(&mut self) {
        let wanted: Vec<RectF> = self.sketch.marks().iter().filter_map(|m| if let Mark::Blur { rect } = m { Some(*rect) } else { None }).collect();
        self.blurs.retain(|b| wanted.contains(&b.rect));
        for r in wanted {
            if !self.blurs.iter().any(|b| b.rect == r) {
                match blurred(&self.dev.d2d, &self.picture, r, self.sketch.unit()) {
                    Ok(b) => self.blurs.push(b),
                    Err(e) => log::debug(&format!("drawing window: no blur: {e}")),
                }
            }
        }
    }

    fn say(&mut self, words: String) {
        self.said = Some(words);
        unsafe {
            SetTimer(Some(self.hwnd), TIMER_SAID, SAID_MS, None);
        }
        self.redraw_bar();
    }

    /// Something would be lost with it.
    fn unsaved(&self) -> bool {
        self.sketch.unsaved() || self.busy == Some(true)
    }

    /// Whether it may go: once it has said what would be lost.
    fn may_close(&mut self) -> bool {
        if !self.unsaved() || std::mem::replace(&mut self.asked, true) {
            return true;
        }
        self.say(tr("Not saved yet. Close it once more to leave it.").into());
        false
    }

    /// Something was finished, taken back or chosen.
    fn changed(&mut self) {
        self.asked = false;
        self.redraw();
    }

    fn press(&mut self, what: Press) {
        // A text being written is done with whatever is pressed.
        if self.sketch.is_writing() && !matches!(what, Press::Undo) {
            self.sketch.finish();
        }
        match what {
            Press::Tool(t) => self.tool = t,
            Press::Colour(i) => self.colour = i,
            Press::Width(i) => self.width = i,
            Press::Undo => {
                self.sketch.undo();
            }
            Press::Redo => {
                self.sketch.redo();
            }
            Press::Copy | Press::Save => return self.keep(what == Press::Copy),
        }
        self.changed();
    }

    /// Puts it all together, and saves or copies it in the background.
    fn keep(&mut self, copy: bool) {
        if self.busy.is_some() {
            return;
        }
        self.sketch.finish();
        self.redraw();
        let px = match flat(&self.dev.d2d, &self.dev.dwrite, &self.text, &self.picture, self.size, &self.sketch, &self.blurs) {
            Ok(px) => px,
            Err(e) => {
                log::debug(&format!("drawing window: nothing to save: {e}"));
                return self.say(tr("It couldn't be saved").into());
            }
        };
        // What is drawn from now on isn't in it.
        self.busy = Some(self.sketch.unsaved());
        self.sketch.saved();
        let (tx, of, board, shot) = (self.tx.clone(), self.file.clone(), self.hwnd.0 as isize, self.shot(px));
        net::spawn("drawing", move || {
            let saved = if copy { capture::packed(&shot) } else { capture::save_drawn(&shot, &of) };
            tx.send(AppEvent::Tool(News::Drawn { board, saved, copied: copy }));
        });
    }

    fn shot(&self, px: Vec<u8>) -> Shot {
        Shot { at: RectI { left: 0, top: 0, right: self.size.0 as i32, bottom: self.size.1 as i32 }, px }
    }

    /// The program ends and can't ask any more: what isn't saved is kept beside
    /// the original, as Save does.
    fn rescue(&mut self) {
        self.sketch.finish();
        if !self.unsaved() {
            return;
        }
        self.blur_new();
        let px = flat(&self.dev.d2d, &self.dev.dwrite, &self.text, &self.picture, self.size, &self.sketch, &self.blurs).or_else(|_| self.flat_anew());
        let saved = px.map_err(|e| e.to_string()).and_then(|px| capture::save_drawn(&self.shot(px), &self.file));
        if let Err(e) = saved {
            log::debug(&format!("a drawing is lost: {e}"));
        }
    }

    /// The same on another graphics device: the program also starts anew because
    /// the one there was is gone.
    fn flat_anew(&self) -> Result<Vec<u8>> {
        let dev = RenderDevice::new()?;
        let loaded = read(self.file.clone())?;
        let picture = upload_pbgra(&dev, loaded.size.0, loaded.size.1, &loaded.px)?;
        let blurs = self.sketch.marks().iter().filter_map(|m| if let Mark::Blur { rect } = m { Some(blurred(&dev.d2d, &picture, *rect, self.sketch.unit())) } else { None });
        // One that is missing would show what was to be hidden.
        let blurs = blurs.collect::<Result<Vec<_>>>()?;
        flat(&dev.d2d, &dev.dwrite, &TextCache::default(), &picture, self.size, &self.sketch, &blurs)
    }

    /// A point of the window (px) as one of the bar (DIP), and one of the picture.
    fn points(&self, lp: LPARAM) -> ((f32, f32), (f32, f32)) {
        let (x, y) = ((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32);
        let k = self.k().max(0.001);
        ((x / self.scale, y / self.scale), ((x - self.canvas.x) / k, (y - self.canvas.y) / k))
    }

    fn under(&self, (x, y): (f32, f32)) -> Option<Press> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, p)| *p)
    }

    /// Shows what is being drawn with the next picture of the screen.
    fn soon(&mut self) {
        if !std::mem::replace(&mut self.pending, true) {
            unsafe {
                SetTimer(Some(self.hwnd), TIMER_LIVE, LIVE_MS, None);
            }
        }
    }

    fn on_char(&mut self, c: char) {
        let writing = self.sketch.is_writing();
        match c {
            '\u{1b}' => {
                // Step by step: the text, then the window.
                if self.sketch.drop_going() {
                    self.changed();
                } else {
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(self.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
            }
            '\r' | '\n' if writing => {
                self.sketch.finish();
                self.changed();
            }
            '\u{1a}' if shift() => self.press(Press::Redo),
            '\u{1a}' => self.press(Press::Undo),
            '\u{19}' => self.press(Press::Redo),
            '\u{3}' => self.press(Press::Copy),
            '\u{13}' => self.press(Press::Save),
            c if writing => {
                if self.sketch.write(c) {
                    self.asked = false;
                    self.redraw_live();
                }
            }
            '1'..='5' => self.press(Press::Tool(Tool::ALL[c as usize - '1' as usize])),
            _ => {}
        }
    }

    fn handle(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => self.layout(),
            WM_DPICHANGED => {
                self.scale = scale_of(self.hwnd, (wp.0 & 0xFFFF) as u32);
                // SAFETY: Windows passes the new place with this message.
                let r = unsafe { *(lp.0 as *const RECT) };
                unsafe {
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                self.client = (0.0, 0.0);
                self.layout();
            }
            WM_LBUTTONDOWN => {
                let (bar, at) = self.points(lp);
                if let Some(p) = self.under(bar) {
                    self.press(p);
                } else if inside(self.canvas, lp) {
                    self.sketch.begin(self.tool, at, self.width, COLOURS[self.colour]);
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                    // A text that this click has finished.
                    self.changed();
                } else if self.sketch.is_writing() {
                    self.sketch.finish();
                    self.changed();
                }
            }
            WM_MOUSEMOVE => {
                let (bar, at) = self.points(lp);
                if self.sketch.going().is_some() && !self.sketch.is_writing() {
                    self.sketch.go_on(at, shift());
                    self.soon();
                } else {
                    let now = self.under(bar);
                    if std::mem::replace(&mut self.hover, now) != now {
                        self.redraw_bar();
                    }
                }
                if !self.tracking {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
                    self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
                }
            }
            WM_MOUSELEAVE => {
                self.tracking = false;
                if self.hover.take().is_some() {
                    self.redraw_bar();
                }
            }
            WM_LBUTTONUP => {
                if self.sketch.going().is_some() {
                    self.sketch.end();
                    self.changed();
                }
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            // Taken away: no button-up follows.
            WM_CAPTURECHANGED => {
                if self.sketch.going().is_some() && !self.sketch.is_writing() {
                    self.sketch.end();
                    self.changed();
                }
            }
            WM_CHAR => {
                if let Some(c) = crate::app::joined(&mut self.half, wp.0 as u16) {
                    self.on_char(c);
                }
            }
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
                self.cursor.composing(self.hwnd, msg == WM_IME_STARTCOMPOSITION);
                return None;
            }
            WM_KILLFOCUS => {
                self.cursor.lost_keyboard(self.hwnd);
                return None;
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                let shape = if self.hover.is_some() || !self.over_picture() {
                    IDC_ARROW
                } else if self.tool == Tool::Words {
                    IDC_IBEAM
                } else {
                    IDC_CROSS
                };
                unsafe {
                    SetCursor(LoadCursorW(None, shape).ok());
                }
                return Some(LRESULT(1));
            }
            WM_TIMER if wp.0 == TIMER_LIVE => {
                self.stop(TIMER_LIVE);
                self.pending = false;
                self.redraw_live();
            }
            WM_TIMER if wp.0 == TIMER_SAID => {
                self.stop(TIMER_SAID);
                self.said = None;
                self.redraw_bar();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }

    fn stop(&self, timer: usize) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), timer);
        }
    }

    fn over_picture(&self) -> bool {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::ScreenToClient;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = POINT::default();
        unsafe { GetCursorPos(&mut pt).is_ok() && ScreenToClient(self.hwnd, &mut pt).as_bool() && self.canvas.contains(pt.x as f32, pt.y as f32) }
    }
}

fn shift() -> bool {
    unsafe { GetKeyState(i32::from(VK_SHIFT.0)) < 0 }
}

fn inside(r: RectF, lp: LPARAM) -> bool {
    r.contains((lp.0 & 0xFFFF) as i16 as f32, ((lp.0 >> 16) & 0xFFFF) as i16 as f32)
}

/// Where the picture is in the window (px, whole ones): never larger than it is.
fn canvas(client: (f32, f32), size: (u32, u32), scale: f32) -> RectF {
    let room = RectF { x: SIDE * scale, y: TOP * scale, w: (client.0 - 2.0 * SIDE * scale).max(1.0), h: (client.1 - (TOP + FOOT) * scale).max(1.0) };
    let mut r = fitted(size, room);
    let own = (size.0 as f32, size.1 as f32);
    if r.w > own.0 {
        r = RectF { x: room.x + (room.w - own.0) / 2.0, y: room.y + (room.h - own.1) / 2.0, w: own.0, h: own.1 };
    }
    RectF { x: r.x.round(), y: r.y.round(), w: r.w.round().max(1.0), h: r.h.round().max(1.0) }
}

/// The program's accent on a window of its own.
fn bar_theme(of: &Theme, light: bool) -> Theme {
    let ink = if light { Rgba(0x1C, 0x1C, 0x1E, 0xFF) } else { Rgba(0xFF, 0xFF, 0xFF, 0xFF) };
    Theme { text: ink, subtext: faint(ink, 0x9E), accent: faint(of.accent, 0xFF), ..Theme::default() }
}

/// Every window of these goes, before the app does.
pub fn close_all() {
    let all: Vec<isize> = BOARDS.with_borrow(|m| m.keys().copied().collect());
    for h in all {
        let hwnd = HWND(h as *mut _);
        with(hwnd, Board::rescue);
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;
    use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};

    fn uploaded(d2d: &ID2D1Device, (w, h): (u32, u32), px: &[u8]) -> ID2D1Bitmap1 {
        unsafe {
            let ctx = d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).unwrap();
            ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &bitmap(D2D1_BITMAP_OPTIONS::default())).unwrap()
        }
    }

    const RED: Rgba = COLOURS[0];

    fn marked(s: &mut Sketch, tool: Tool, from: (f32, f32), to: (f32, f32), size: usize, colour: Rgba) {
        s.begin(tool, from, size, colour);
        s.go_on(to, false);
        s.end();
    }

    #[test]
    fn what_is_saved_is_the_picture_with_the_marks_and_nothing_else_changed() {
        let d2d = shot::device();
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        // Higher than what is drawn at once, in stripes one pixel wide.
        let (w, h) = (90u32, ROWS + 60);
        let px: Vec<u8> = (0..w * h).flat_map(|i| if (i % w + i / w) % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
        let picture = uploaded(&d2d, (w, h), &px);
        let mut s = Sketch::new(w, h);
        let blur = RectF { x: 10.0, y: ROWS as f32 - 20.0, w: 60.0, h: 40.0 };
        marked(&mut s, Tool::Blur, (blur.x, blur.y), (blur.x + blur.w, blur.y + blur.h), 0, RED);
        marked(&mut s, Tool::Frame, (10.0, 10.0), (80.0, 60.0), 2, RED);
        let blurs = [blurred(&d2d, &picture, blur, s.unit()).unwrap()];
        let out = flat(&d2d, &dwrite, &TextCache::default(), &picture, (w, h), &s, &blurs).unwrap();
        assert_eq!(out.len(), px.len());
        let at = |x: u32, y: u32| &out[((y * w + x) * 4) as usize..][..4];
        let was = |x: u32, y: u32| &px[((y * w + x) * 4) as usize..][..4];
        for y in 0..h {
            for x in 0..w {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                if blur.contains(fx, fy) {
                    // Across the seam of two parts too: only an even grey is left.
                    let p = at(x, y);
                    assert!(p[..3].iter().all(|c| (90..=165).contains(c)) && p[3] == 255, "{x}, {y}: {p:?}");
                } else if !(8.0..82.0).contains(&fx) || !(8.0..62.0).contains(&fy) {
                    assert_eq!(at(x, y), was(x, y), "{x}, {y}");
                }
            }
        }
        assert_eq!(at(45, 12), [RED.2, RED.1, RED.0, 255], "the frame");
        assert_eq!(at(45, 35), was(45, 35), "and what it is around");
    }

    #[test]
    fn a_new_window_is_as_large_as_its_picture_if_there_is_room() {
        assert_eq!(first_size((1000, 600), 1.0, (1920, 1040)), (1056, 740));
        // A whole screen, and a scrap of it.
        let (w, h) = first_size((1920, 1080), 1.0, (1920, 1040));
        assert!(w < 1920 && h < 1040);
        assert_eq!(first_size((40, 20), 1.5, (1920, 1040)), (1275, 630));
        assert_eq!(first_size((40, 20), 2.0, (1000, 700)), (1700, 840), "no smaller than what its bar needs");
    }

    /// Nothing in the bar of a window `w` wide inside lies over something else.
    fn nothing_overlaps(w: f32) {
        shot::take("board-bar", w as u32, 120, |p| {
            let bar = Bar { size: (w, 120.0), tool: Tool::Pen, colour: 0, width: 0, can: (true, true), hover: None, said: None, picture: (40, 20), solid: None };
            let mut hits = Vec::new();
            draw_bar(p, &bar, &mut hits);
            assert_eq!(hits.len(), 5 + 6 + 3 + 2 + 2);
            for (i, a) in hits.iter().enumerate() {
                assert!(hits[i + 1..].iter().all(|b| a.0.x + a.0.w <= b.0.x + 0.5 || b.0.x + b.0.w <= a.0.x + 0.5), "{w}: {:?}", a.1);
            }
        });
    }

    /// The frame around a window (DIP): what is inside is that much smaller.
    const FRAME: f32 = 16.0;

    #[test]
    fn redo_isnt_under_copy_in_the_smallest_window() {
        for w in [MIN_W - FRAME, MIN_W - 90.0, 1200.0] {
            nothing_overlaps(w);
        }
    }

    #[test]
    fn the_picture_lies_on_whole_pixels_and_is_never_blown_up() {
        let c = canvas((1200.0, 800.0), (300, 200), 1.25);
        assert_eq!((c.w, c.h), (300.0, 200.0));
        let c = canvas((1201.0, 803.0), (3840, 2160), 1.25);
        assert!(c.w <= 1201.0 - 50.0 && c.h <= 803.0 - 135.0 && [c.x, c.y, c.w, c.h].iter().all(|v| v.fract() == 0.0), "{c:?}");
    }

    /// The window with one of each mark. NP_LANG: in another language.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_board() {
        for lang in crate::i18n::Lang::ALL {
            crate::i18n::set(lang);
            nothing_overlaps(MIN_W - FRAME);
        }
        crate::i18n::set(std::env::var("NP_LANG").ok().and_then(|l| crate::i18n::Lang::from_code(&l)).unwrap_or(crate::i18n::Lang::En));
        for light in [false, true] {
            let (w, h) = (860u32, 600u32);
            let name = if light { "board-light" } else { "board" };
            shot::take(name, w, h, |p| {
                let d2d = unsafe { p.ctx.GetDevice() }.unwrap();
                let theme: &'static Theme = Box::leak(Box::new(bar_theme(&Theme { accent: if light { Rgba(0, 0x67, 0xC0, 0xFF) } else { Theme::default().accent }, ..Theme::default() }, light)));
                p.theme = theme;
                let size = (1280u32, 720u32);
                let picture = shot::landscape(p, size.0, size.1, 3);
                let mut s = Sketch::new(size.0, size.1);
                marked(&mut s, Tool::Frame, (150.0, 120.0), (430.0, 400.0), 1, COLOURS[1]);
                marked(&mut s, Tool::Arrow, (760.0, 180.0), (450.0, 250.0), 1, RED);
                marked(&mut s, Tool::Blur, (820.0, 420.0), (1180.0, 640.0), 1, RED);
                s.begin(Tool::Pen, (160.0, 560.0), 2, COLOURS[2]);
                for i in 0..40 {
                    s.go_on((160.0 + i as f32 * 12.0, 560.0 + (i as f32 * 0.5).sin() * 40.0), false);
                }
                s.end();
                s.begin(Tool::Words, (770.0, 180.0), 1, COLOURS[4]);
                for c in "Xem chỗ này".chars() {
                    s.write(c);
                }
                s.finish();
                let blurs: Vec<Blurred> = s.marks().iter().filter_map(|m| if let Mark::Blur { rect } = m { blurred(&d2d, &picture, *rect, s.unit()).ok() } else { None }).collect();
                let bar = Bar {
                    size: (w as f32, h as f32),
                    tool: Tool::Arrow,
                    colour: 0,
                    width: 1,
                    can: (true, false),
                    hover: Some(Press::Tool(Tool::Blur)),
                    said: light.then(|| tr("Not saved yet. Close it once more to leave it.").into()),
                    picture: size,
                    solid: Some(if light { Rgba(0xF3, 0xF3, 0xF3, 0xFF) } else { Rgba(0x20, 0x20, 0x20, 0xFF) }),
                };
                let mut hits = Vec::new();
                draw_bar(p, &bar, &mut hits);
                assert_eq!(hits.len(), 5 + 6 + 3 + 2 + 2);
                // Nothing in the bar lies over something else, in any language.
                for (i, a) in hits.iter().enumerate() {
                    assert!(hits[i + 1..].iter().all(|b| a.0.x + a.0.w <= b.0.x + 0.5 || b.0.x + b.0.w <= a.0.x + 0.5), "{:?}", a.1);
                }
                let c = canvas((w as f32, h as f32), size, 1.0);
                p.scaled_image(&picture, c);
                on_picture(p, (c.x, c.y), c.w / size.0 as f32, |p| draw_marks(p, s.marks(), &blurs));
            });
        }
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
