//! Painter: a small drawing toolkit over Direct2D + DirectWrite.
//!
//! All coordinates are DIPs relative to the island content's top-left corner;
//! they are scaled to the monitor's DPI so text stays crisp.
//!
//! In a right-to-left language the whole drawing is mirrored (`mirror`): what
//! draws keeps its usual coordinates, and the window mirrors the pointer the
//! same way. Text, icons and pictures stay the right way round.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use windows::Foundation::Numerics::{Matrix3x2, Vector2};
use windows::UI::Composition::CompositionDrawingSurface;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D_SIZE_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR,
    D2D1_CAP_STYLE_ROUND, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1DeviceContext5, ID2D1SvgDocument, ID2D1BitmapBrush1, ID2D1PathGeometry, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_METRICS, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout, IDWriteTypography,
};
use windows::Win32::System::WinRT::Composition::ICompositionDrawingSurfaceInterop;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

use crate::config::{Rgba, Theme};
use crate::i18n::Lang;
use crate::layout::RectF;
use crate::render::sheet::Picture;
use crate::ui::blends::Blends;
use crate::ui::glide::on_pixel;
use crate::ui::hover::Shape;

/// Drawings are this many units wide and high.
const SVG_SIDE: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub align: Align,
    /// Single line with "…" when too long; otherwise wraps.
    pub ellipsis: bool,
    /// Every letter as wide as the others: code and paths. Digits are that in
    /// the usual typeface too, so times and percentages don't need it.
    pub mono: bool,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self { size: 13.0, weight: 400, color: Rgba(0xFF, 0xFF, 0xFF, 0xFF), align: Align::Left, ellipsis: true, mono: false }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Family {
    Text,
    /// For large sizes.
    Display,
    Icon,
    Mono,
    /// Emoji in one colour: their lines alone.
    Lines,
}

/// From this size on the letters are cut for large sizes.
const DISPLAY_FROM: f32 = 18.0;

impl Family {
    /// Words of this size.
    fn of(size: f32) -> Family {
        if size >= DISPLAY_FROM { Family::Display } else { Family::Text }
    }

    fn of_style(st: &TextStyle) -> Family {
        if st.mono { Family::Mono } else { Family::of(st.size) }
    }

    fn has_words(self) -> bool {
        matches!(self, Family::Text | Family::Display)
    }

    /// The typeface for words of this size, and how large to write them in it.
    fn face(self, dwrite: &IDWriteFactory, size: f32) -> (HSTRING, f32) {
        let own = OWN_FONT.read().unwrap_or_else(|e| e.into_inner());
        match own.face.as_ref().filter(|_| self.has_words()) {
            Some((name, k)) => (name.clone(), size * k),
            // SAFETY: a static string.
            None => (unsafe { self.name(dwrite).to_hstring() }, size),
        }
    }

    fn name(self, dwrite: &IDWriteFactory) -> PCWSTR {
        match self {
            Family::Text if TEXT_FONT.is_here(dwrite) => TEXT_FONT.name,
            Family::Display if DISPLAY_FONT.is_here(dwrite) => DISPLAY_FONT.name,
            Family::Text | Family::Display => w!("Segoe UI"),
            Family::Icon if ICON_FONT.is_here(dwrite) => ICON_FONT.name,
            Family::Icon => w!("Segoe MDL2 Assets"),
            Family::Mono => w!("Consolas"),
            Family::Lines => w!("Segoe UI Emoji"),
        }
    }
}

/// The typeface chosen for all words (`[general] font`), and how much larger its
/// letters are to be written to be as high as Windows' own.
struct OwnFont {
    face: Option<(HSTRING, f32)>,
    /// Another one for each choice: what was made for the one before is no good.
    turn: u32,
}

static OWN_FONT: RwLock<OwnFont> = RwLock::new(OwnFont { face: None, turn: 0 });

/// Letters may get this much smaller or larger for it: rows have fixed heights.
const FONT_FITS: (f32, f32) = (0.9, 1.05);

/// Words are written in the font called `name` from now on; in Windows' own when
/// that is empty, or there is none by that name. Whether it is another one.
pub fn set_font(dwrite: &IDWriteFactory, name: &str) -> bool {
    let name = name.trim();
    let small = |n: &HSTRING| font_height(dwrite, PCWSTR(n.as_ptr()));
    let face = (!name.is_empty()).then(|| HSTRING::from(name)).and_then(|n| {
        // SAFETY: a static string.
        let usual = small(&unsafe { Family::Text.name(dwrite).to_hstring() })?;
        let k = (usual / small(&n)?).clamp(FONT_FITS.0, FONT_FITS.1);
        Some((n, k))
    });
    let mut own = OWN_FONT.write().unwrap_or_else(|e| e.into_inner());
    if own.face == face {
        return false;
    }
    *own = OwnFont { face, turn: own.turn.wrapping_add(1) };
    true
}

/// How high its small letters are, as a part of its size.
fn font_height(dwrite: &IDWriteFactory, name: PCWSTR) -> Option<f32> {
    let (mut all, mut index, mut there) = (None, 0, windows::core::BOOL(0));
    let mut m = DWRITE_FONT_METRICS::default();
    unsafe {
        dwrite.GetSystemFontCollection(&mut all, false).ok()?;
        let all = all?;
        all.FindFamilyName(name, &mut index, &mut there).ok()?;
        if !there.as_bool() {
            return None;
        }
        let font = all.GetFontFamily(index).ok()?.GetFirstMatchingFont(DWRITE_FONT_WEIGHT(400), DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL).ok()?;
        font.GetMetrics(&mut m);
    }
    (m.xHeight > 0 && m.designUnitsPerEm > 0).then(|| f32::from(m.xHeight) / f32::from(m.designUnitsPerEm))
}

fn font_turn() -> u32 {
    OWN_FONT.read().unwrap_or_else(|e| e.into_inner()).turn
}

/// Text formats are cached by (size, weight, family, align, single line,
/// language, right to left, font): the language's locale picks the glyphs
/// DirectWrite falls back to.
type FormatKey = (u32, u16, Family, Align, bool, Lang, bool, u32);

#[derive(Default)]
pub struct TextCache {
    formats: RefCell<HashMap<FormatKey, IDWriteTextFormat>>,
    blends: RefCell<Blends>,
    /// Digits that are all as wide as each other, so that a time doesn't move
    /// its neighbours while it runs.
    figures: OnceCell<Option<IDWriteTypography>>,
}

impl TextCache {
    /// How wide `s` is on one line (DIP), before there is anything to draw on:
    /// the dock is as long as its words.
    pub fn width(&self, dwrite: &IDWriteFactory, s: &str, size: f32, weight: u16) -> f32 {
        let lang = crate::i18n::current();
        let fam = Family::of(size);
        let key = ((size * 10.0) as u32, weight, fam, Align::Left, true, lang, false, font_turn());
        let known = self.formats.borrow().get(&key).cloned();
        unsafe {
            let (name, em) = fam.face(dwrite, size);
            let make = || dwrite.CreateTextFormat(&name, None, DWRITE_FONT_WEIGHT(weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, em, &HSTRING::from(lang.locale()));
            let Some(f) = known.or_else(|| make().ok()) else { return 0.0 };
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            self.layout(dwrite, &f, fam, s, (f32::MAX, size * 2.0)).map_or(0.0, |l| width_of(&l))
        }
    }

    /// `s` laid out in `room`. All words go through here, drawn or only
    /// measured, or what was measured wouldn't fit.
    fn layout(&self, dwrite: &IDWriteFactory, f: &IDWriteTextFormat, fam: Family, s: &str, room: (f32, f32)) -> Option<IDWriteTextLayout> {
        let wide: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            let layout = dwrite.CreateTextLayout(&wide, f, room.0.max(0.0), room.1.max(0.0)).ok()?;
            if fam.has_words()
                && let Some(even) = self.figures.get_or_init(|| even_digits(dwrite))
            {
                let _ = layout.SetTypography(even, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 });
            }
            Some(layout)
        }
    }
}

fn even_digits(dwrite: &IDWriteFactory) -> Option<IDWriteTypography> {
    unsafe {
        let t = dwrite.CreateTypography().ok()?;
        t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 }).ok()?;
        Some(t)
    }
}

/// How wide it is on its one line.
fn width_of(l: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe { l.GetMetrics(&mut m) }.map_or(0.0, |_| m.widthIncludingTrailingWhitespace)
}

fn d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: c.3 as f32 / 255.0 }
}

fn d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

/// What isn't drawn but shown on top of the drawing by the compositor: it blinks
/// and glides, and nothing is drawn again for it. As it shows, mirrored or not.
#[derive(Default)]
struct Marks {
    /// Where typing goes, if a box that has the keyboard was drawn.
    caret: Option<RectF>,
    /// What is chosen, and its corners.
    ring: Option<(RectF, f32)>,
    /// Switches, and whether each is on; `None` where nobody asks for them.
    switches: Option<Vec<(RectF, bool)>>,
}

/// What a drawing says, for screen readers (`access`): only noted while one
/// runs. The places are those of the drawing, never mirrored.
#[derive(Default)]
pub struct Said {
    pub words: Vec<(RectF, String)>,
    /// Sliders, 0..=1.
    pub levels: Vec<(RectF, f32)>,
    /// Switches and tick boxes, and whether each is on. What they switch stands
    /// beside them, on the same row.
    pub switches: Vec<(RectF, bool)>,
    /// What a place is called whose words aren't drawn in it, and whether it is
    /// on, if it can be.
    pub names: Vec<(RectF, String, Option<bool>)>,
}

pub struct Painter<'a> {
    pub ctx: ID2D1DeviceContext,
    pub theme: &'a Theme,
    dwrite: &'a IDWriteFactory,
    cache: &'a TextCache,
    brush: ID2D1SolidColorBrush,
    /// The filled shapes drawn so far, for the light under the pointer; `None`
    /// where nobody asks for them.
    shapes: Option<Vec<Shape>>,
    /// The width the drawing is mirrored in, when it is.
    mirror: Option<f32>,
    marks: Marks,
    /// How much of each colour is drawn (see `moved`).
    shows: f32,
    /// What is drawn just now is out of its place (see `moved`).
    away: bool,
    /// What drawing is cut to (see `push_clip`).
    clips: Vec<RectF>,
    said: Option<Box<Said>>,
}

/// Sets `ctx` up for DIPs at `scale`. The surface may be an atlas: `offset`
/// (pixels) is where ours starts, another place each time. The scale is in the
/// transform, not the DPI: there Direct2D rounds text to whole DIPs of the
/// atlas, and it would shake from one frame to the next.
fn place(ctx: &ID2D1DeviceContext, scale: f32, offset: POINT) {
    unsafe {
        ctx.SetDpi(96.0, 96.0);
        ctx.SetTransform(&Matrix3x2 { m11: scale, m12: 0.0, m21: 0.0, m22: scale, m31: offset.x as f32, m32: offset.y as f32 });
    }
}

/// Begins drawing on a composition surface, runs `f`, ends drawing.
/// The surface is cleared to transparent first.
pub fn draw_on<F: FnOnce(&mut Painter)>(
    surface: &CompositionDrawingSurface,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    scale: f32,
    f: F,
) -> Result<()> {
    draw_once(surface, dwrite, cache, theme, scale, f).inspect_err(|e| crate::render::lost::on_error(e.code()))
}

fn draw_once<F: FnOnce(&mut Painter)>(
    surface: &CompositionDrawingSurface,
    dwrite: &IDWriteFactory,
    cache: &TextCache,
    theme: &Theme,
    scale: f32,
    f: F,
) -> Result<()> {
    unsafe {
        let interop: ICompositionDrawingSurfaceInterop = surface.cast()?;
        let mut offset = POINT::default();
        let ctx: ID2D1DeviceContext = interop.BeginDraw(None, &mut offset)?;
        place(&ctx, scale, offset);
        ctx.Clear(Some(&D2D1_COLOR_F::default()));
        let brush = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None)?;
        let mut p = Painter::new(ctx.clone(), theme, dwrite, cache, brush);
        f(&mut p);
        drop(p);
        let done = interop.EndDraw();
        crate::render::pace::drew(&ctx);
        done
    }
}

/// Draws with `f` on a context somebody has begun to draw on, for a picture
/// that goes into a file: one unit is one pixel, and `up` rows are above it.
pub fn draw_in<F: FnOnce(&mut Painter)>(ctx: &ID2D1DeviceContext, dwrite: &IDWriteFactory, cache: &TextCache, theme: &Theme, up: u32, f: F) -> Result<()> {
    place(ctx, 1.0, POINT { x: 0, y: -(up as i32) });
    let brush = unsafe { ctx.CreateSolidColorBrush(&d2d_color(theme.text), None)? };
    f(&mut Painter::new(ctx.clone(), theme, dwrite, cache, brush));
    Ok(())
}

/// A font that came with Windows 11, and whether this PC has it.
struct NewFont {
    name: PCWSTR,
    here: OnceLock<bool>,
}

// SAFETY: the name is a static string.
unsafe impl Sync for NewFont {}

impl NewFont {
    fn is_here(&self, dwrite: &IDWriteFactory) -> bool {
        *self.here.get_or_init(|| !crate::winver::as_10() && has_font(dwrite, self.name))
    }
}

static TEXT_FONT: NewFont = NewFont { name: w!("Segoe UI Variable Text"), here: OnceLock::new() };
static DISPLAY_FONT: NewFont = NewFont { name: w!("Segoe UI Variable Display"), here: OnceLock::new() };
static ICON_FONT: NewFont = NewFont { name: w!("Segoe Fluent Icons"), here: OnceLock::new() };

fn has_font(dwrite: &IDWriteFactory, name: PCWSTR) -> bool {
    let (mut all, mut index, mut there) = (None, 0, windows::core::BOOL(0));
    unsafe {
        let asked = dwrite.GetSystemFontCollection(&mut all, false);
        asked.is_ok() && all.is_some_and(|f| f.FindFamilyName(name, &mut index, &mut there).is_ok()) && there.as_bool()
    }
}

/// Windows 10's icon font lacks these two of ours; the rest are the same.
/// Both stand-ins were seen on a real Windows 10 22H2 (#295).
fn old_glyph(glyph: char) -> char {
    match glyph {
        // "Blocked", and the shelf's "Move" as "Move to folder".
        '\u{E733}' => '\u{ECE4}',
        '\u{E7C2}' => '\u{E8DE}',
        // Focus: the moon of its quiet hours.
        '\u{F272}' => '\u{E708}',
        // Night light.
        '\u{F08C}' => '\u{E706}',
        other => other,
    }
}

impl<'a> Painter<'a> {
    fn new(ctx: ID2D1DeviceContext, theme: &'a Theme, dwrite: &'a IDWriteFactory, cache: &'a TextCache, brush: ID2D1SolidColorBrush) -> Self {
        Painter { ctx, theme, dwrite, cache, brush, shapes: None, mirror: None, marks: Marks::default(), shows: 1.0, away: false, clips: Vec::new(), said: None }
    }
}

impl Painter<'_> {
    /// From here on, mirrors what is drawn within `width` DIPs, left for right.
    pub fn mirror(&mut self, width: f32) {
        self.flip(width);
        self.mirror = Some(width);
    }

    /// The width it is mirrored in, if it is.
    pub fn mirrored(&self) -> Option<f32> {
        self.mirror
    }

    fn flip(&self, width: f32) {
        unsafe {
            let mut now = Matrix3x2::default();
            self.ctx.GetTransform(&mut now);
            self.ctx.SetTransform(&(Matrix3x2 { m11: -1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: width, m32: 0.0 } * now));
        }
    }

    /// Draws with `f` where `r` is, the right way round even when mirrored:
    /// `f` gets the rect to draw in.
    pub fn upright(&mut self, r: RectF, f: impl FnOnce(&mut Self, RectF)) {
        let Some(width) = self.mirror else { return f(self, r) };
        // Mirroring again undoes the mirroring.
        self.flip(width);
        self.mirror = None;
        f(self, mirror_x(r, width));
        self.mirror = Some(width);
        self.flip(width);
    }

    /// From here on, keeps the shapes that are drawn (see `take_shapes`).
    pub fn keep_shapes(&mut self) {
        self.shapes = Some(Vec::new());
    }

    /// The shapes drawn since `keep_shapes`.
    pub fn take_shapes(&mut self) -> Vec<Shape> {
        self.shapes.take().unwrap_or_default()
    }

    /// From here on, notes the words for screen readers (see `take_said`).
    pub fn keep_said(&mut self) {
        self.said = Some(Box::default());
    }

    /// What was drawn since `keep_said`.
    pub fn take_said(&mut self) -> Option<Said> {
        self.said.take().map(|s| *s)
    }

    /// For screen readers: these words were drawn at `r`, not by `text`.
    pub fn say(&mut self, r: RectF, words: &str) {
        if let Some(s) = &mut self.said {
            s.words.push((r, words.into()));
        }
    }

    /// Draws what no screen reader is told: a password.
    pub fn untold(&mut self, f: impl FnOnce(&mut Self)) {
        let said = self.said.take();
        f(self);
        self.said = said;
    }

    /// For screen readers: what can be clicked at `r` is called `name`, and is
    /// on or off. For signs without words, and words that stand elsewhere.
    pub fn call(&mut self, r: RectF, name: &str, on: Option<bool>) {
        if let Some(s) = &mut self.said {
            s.names.push((r, name.into(), on));
        }
    }

    /// For screen readers: the slider at `r` stands at `value` (0..=1).
    pub fn tell_level(&mut self, r: RectF, value: f32) {
        if let Some(s) = &mut self.said {
            s.levels.push((r, value.clamp(0.0, 1.0)));
        }
    }

    /// For screen readers: the switch or tick box at `r` is on, or off.
    pub(super) fn tell_switch(&mut self, r: RectF, on: bool) {
        if let Some(s) = &mut self.said {
            s.switches.push((r, on));
        }
    }

    /// Says where the light under the pointer goes for something that is not
    /// drawn as a filled shape of its own. Draws nothing.
    pub fn light_as(&mut self, rect: RectF, radius: f32) {
        self.note(Shape { rect, radius, meant: true });
    }

    fn note(&mut self, s: Shape) {
        if let Some(list) = &mut self.shapes {
            list.push(s);
        }
    }

    fn set(&self, c: Rgba) {
        let mut c = d2d_color(c);
        c.a *= self.shows;
        unsafe { self.brush.SetColor(&c) }
    }

    /// `rtl` lays the text out right to left (Hebrew); `align` still means
    /// the same side of `r`, so layouts made for English stay as they are.
    fn format(&self, size: f32, weight: u16, fam: Family, align: Align, single: bool, rtl: bool) -> Option<IDWriteTextFormat> {
        let lang = crate::i18n::current();
        let key = ((size * 10.0) as u32, weight, fam, align, single, lang, rtl, font_turn());
        if let Some(f) = self.cache.formats.borrow().get(&key) {
            return Some(f.clone());
        }
        let (name, em) = fam.face(self.dwrite, size);
        unsafe {
            let f = self
                .dwrite
                .CreateTextFormat(
                    &name,
                    None,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    em,
                    &HSTRING::from(lang.locale()),
                )
                .ok()?;
            // Leading is the right side when the text runs right to left.
            if rtl {
                let _ = f.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
            }
            let _ = f.SetTextAlignment(match (align, rtl) {
                (Align::Left, false) | (Align::Right, true) => DWRITE_TEXT_ALIGNMENT_LEADING,
                (Align::Center, _) => DWRITE_TEXT_ALIGNMENT_CENTER,
                (Align::Right, false) | (Align::Left, true) => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            if single {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let trim = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
                    let _ = f.SetTrimming(&trim, &sign);
                }
            } else {
                let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP);
            }
            let mut kept = self.cache.formats.borrow_mut();
            // Those of a typeface that was given up go with it.
            kept.retain(|k, _| k.7 == key.7);
            kept.insert(key, f.clone());
            Some(f)
        }
    }

    pub fn round_rect(&mut self, r: RectF, radius: f32, c: Rgba) {
        self.note(Shape { rect: r, radius, meant: false });
        self.set(c);
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillRoundedRectangle(&rr, &self.brush) }
    }

    /// Says where the text cursor of a box is that is typed in. It isn't drawn:
    /// whoever owns the drawing puts a caret there that blinks by itself
    /// (`render::marks`), and tells Windows its place (`ui::ime`).
    pub fn text_cursor(&mut self, r: RectF) {
        self.marks.caret = self.uncut(r).map(|r| self.shown(r));
    }

    /// What the clips leave of `r`: what lies on top of the drawing isn't cut by
    /// them. `None`: it has been scrolled out of the view.
    fn uncut(&self, r: RectF) -> Option<RectF> {
        self.clips.iter().try_fold(r, |r, c| {
            let (x, y) = (r.x.max(c.x), r.y.max(c.y));
            let (w, h) = ((r.x + r.w).min(c.x + c.w) - x, (r.y + r.h).min(c.y + c.h) - y);
            (w > 0.0 && h > 0.0).then_some(RectF { x, y, w, h })
        })
    }

    /// Where it shows, mirrored or not.
    pub fn take_caret(&mut self) -> Option<RectF> {
        self.marks.caret.take()
    }

    /// Says what is chosen of all that is drawn: a frame in the accent colour
    /// glides there (`IslandVisual::set_ring`). It isn't drawn either.
    pub fn ring(&mut self, r: RectF, radius: f32) {
        if self.uncut(r).is_some() {
            self.marks.ring = Some((self.shown(r), radius));
        }
    }

    /// Where it shows, mirrored or not, and its corners.
    pub fn take_ring(&mut self) -> Option<(RectF, f32)> {
        self.marks.ring.take()
    }

    /// From here on, switches aren't drawn either but kept (see `take_switches`):
    /// for a drawing whose owner has the compositor show them.
    pub fn keep_switches(&mut self) {
        self.marks.switches = Some(Vec::new());
    }

    /// Those since `keep_switches`, where they show, and whether each is on.
    pub fn take_switches(&mut self) -> Vec<(RectF, bool)> {
        self.marks.switches.take().unwrap_or_default()
    }

    /// Whether the switch at `r` is kept. One that is cut off by a clip, or out of
    /// its place, has to be drawn: on top of the drawing nothing would cut it.
    pub(super) fn keeps_switch(&mut self, r: RectF, on: bool) -> bool {
        let whole = |c: &RectF| r.x >= c.x && r.y >= c.y && r.x + r.w <= c.x + c.w && r.y + r.h <= c.y + c.h;
        if self.away || !self.clips.iter().all(whole) {
            return false;
        }
        let at = self.shown(r);
        let Some(all) = &mut self.marks.switches else { return false };
        all.push((at, on));
        // The light under the pointer goes where it would if it were drawn.
        self.note(Shape { rect: r, radius: r.h / 2.0, meant: false });
        true
    }

    fn shown(&self, r: RectF) -> RectF {
        self.mirror.map_or(r, |w| mirror_x(r, w))
    }

    /// The outline of a rounded rectangle, `width` thick, just inside `r`.
    pub fn round_rect_stroke(&mut self, r: RectF, radius: f32, width: f32, c: Rgba) {
        self.set(c);
        let half = width / 2.0;
        let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r.inset(half)), radiusX: (radius - half).max(0.0), radiusY: (radius - half).max(0.0) };
        unsafe { self.ctx.DrawRoundedRectangle(&rr, &self.brush, width, None) }
    }

    /// A rounded rectangle whose colour goes from `a` at its top left to `b`
    /// at its bottom right.
    #[cfg(test)]
    pub fn blend_rect(&mut self, r: RectF, radius: f32, a: Rgba, b: Rgba) {
        self.wash(r, radius, a, b, (r.x, r.y), (r.x + r.w, r.y + r.h));
    }

    /// The same from any point to any other.
    pub fn wash(&mut self, r: RectF, radius: f32, a: Rgba, b: Rgba, from: (f32, f32), to: (f32, f32)) {
        self.note(Shape { rect: r, radius, meant: false });
        let Some(brush) = self.blend(a, b, Vector2 { x: from.0, y: from.1 }, Vector2 { x: to.0, y: to.1 }) else { return };
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
            self.ctx.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// From `a` at `from` to `b` at `to`.
    fn blend(&self, a: Rgba, b: Rgba, from: Vector2, to: Vector2) -> Option<ID2D1BitmapBrush1> {
        let brush = self.cache.blends.borrow_mut().brush(&self.ctx, a, b, from, to)?;
        unsafe { brush.SetOpacity(self.shows) };
        Some(brush)
    }

    /// From here on, what is drawn at (`x`, `y`) comes out in the corner: for
    /// a surface that is a part of something larger.
    pub fn look_at(&mut self, x: f32, y: f32) {
        unsafe {
            let mut now = Matrix3x2::default();
            self.ctx.GetTransform(&mut now);
            self.ctx.SetTransform(&(Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: -x, m32: -y } * now));
        }
    }

    /// Clips drawing to `r` until `pop_clip`.
    pub fn push_clip(&mut self, r: RectF) {
        self.clips.push(r);
        unsafe { self.ctx.PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) }
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
        unsafe { self.ctx.PopAxisAlignedClip() }
    }

    /// Draws what `f` draws `by` out of its place, and only `alpha` of it: for
    /// things that come in or leave. Each colour is that much fainter, so
    /// Windows needs no picture of its own for each thing on its way: for all
    /// of Start those took 50 MB.
    pub fn moved(&mut self, alpha: f32, by: (f32, f32), f: impl FnOnce(&mut Self)) {
        if alpha <= 0.0 {
            return;
        }
        if alpha >= 1.0 && by == (0.0, 0.0) {
            return f(self);
        }
        let (shows, away) = (self.shows, std::mem::replace(&mut self.away, true));
        self.shows = shows * alpha.min(1.0);
        unsafe {
            let mut was = Matrix3x2::default();
            self.ctx.GetTransform(&mut was);
            // Letters on their way would be drawn anew for each part of a pixel.
            let whole = |v: f32| on_pixel(v, was.m22);
            let own = Matrix3x2 { m11: 1.0, m12: 0.0, m21: 0.0, m22: 1.0, m31: whole(by.0), m32: whole(by.1) };
            self.ctx.SetTransform(&(own * was));
            f(self);
            self.ctx.SetTransform(&was);
        }
        (self.shows, self.away) = (shows, away);
    }

    pub fn circle(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        self.note(Shape { rect: RectF { x: cx - radius, y: cy - radius, w: 2.0 * radius, h: 2.0 * radius }, radius, meant: false });
        self.set(c);
        let e = D2D1_ELLIPSE { point: Vector2 { x: cx, y: cy }, radiusX: radius, radiusY: radius };
        unsafe { self.ctx.FillEllipse(&e, &self.brush) }
    }

    pub fn text(&mut self, s: &str, r: RectF, st: &TextStyle) {
        self.draw_string(s, r, st.size, st.weight, Family::of_style(st), st.align, st.ellipsis, st.color);
    }

    /// The lines of an emoji in the colour of `st`, without its own ones.
    pub fn emoji_lines(&mut self, s: &str, r: RectF, st: &TextStyle) {
        self.untold(|p| p.draw_string(s, r, st.size, st.weight, Family::Lines, st.align, st.ellipsis, st.color));
    }

    /// The width `s` takes in style `st` (DIPs), on one line.
    pub fn text_width(&self, s: &str, st: &TextStyle) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let fam = Family::of_style(st);
        let Some(f) = self.format(st.size, st.weight, fam, Align::Left, true, false) else { return 0.0 };
        self.cache.layout(self.dwrite, &f, fam, s, (f32::MAX, st.size * 2.0)).map_or(0.0, |l| width_of(&l))
    }

    /// Text of several lines, `w` wide, from the top down.
    pub fn lines(&self, s: &str, w: f32, st: &TextStyle) -> Option<IDWriteTextLayout> {
        // These are placed by their start, which mirrored is on the right.
        let align = if self.mirror.is_some() { Align::Right } else { Align::Left };
        let fam = Family::of(st.size);
        let f = self.format(st.size, st.weight, fam, align, false, right_to_left(s))?;
        let layout = self.cache.layout(self.dwrite, &f, fam, s, (w, 0.0))?;
        unsafe { layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR) }.ok()?;
        Some(layout)
    }

    pub fn draw_lines(&mut self, lines: &IDWriteTextLayout, x: f32, y: f32, c: Rgba) {
        self.set(c);
        let w = unsafe { lines.GetMaxWidth() };
        self.upright(RectF { x, y, w, h: 0.0 }, |p, r| unsafe { p.ctx.DrawTextLayout(Vector2 { x: r.x, y: r.y }, lines, &p.brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT) });
    }

    /// A Segoe Fluent Icons glyph centred in `r`.
    pub fn icon(&mut self, glyph: char, r: RectF, size: f32, c: Rgba) {
        let mut buf = [0u8; 4];
        // Mirrored, "back" points right and "on" points left.
        let glyph = if self.mirror.is_some() { turned_glyph(glyph) } else { glyph };
        let glyph = if ICON_FONT.is_here(self.dwrite) { glyph } else { old_glyph(glyph) };
        self.draw_string(glyph.encode_utf8(&mut buf), r, size, 400, Family::Icon, Align::Center, true, c);
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_string(&mut self, s: &str, r: RectF, size: f32, weight: u16, fam: Family, align: Align, single: bool, c: Rgba) {
        if let Some(said) = self.said.as_mut().filter(|_| fam != Family::Icon && !s.trim().is_empty()) {
            said.words.push((r, s.into()));
        }
        let rtl = fam.has_words() && right_to_left(s);
        // Mirrored, what was at the left side of its rect is at the right.
        let align = match align {
            Align::Left if self.mirror.is_some() => Align::Right,
            Align::Right if self.mirror.is_some() => Align::Left,
            other => other,
        };
        let Some(f) = self.format(size, weight, fam, align, single, rtl) else { return };
        self.set(c);
        // Names and messages have emoji in them; a glyph of ours is one colour.
        let how = if matches!(fam, Family::Icon | Family::Lines) { D2D1_DRAW_TEXT_OPTIONS_CLIP } else { D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT };
        self.upright(r, |p, r| {
            let Some(words) = p.cache.layout(p.dwrite, &f, fam, s, (r.w, r.h)) else { return };
            unsafe { p.ctx.DrawTextLayout(Vector2 { x: r.x, y: r.y }, &words, &p.brush, how) }
        });
    }

    /// Draws an icon bitmap at its own pixel size, centred in `r` and on
    /// whole device pixels, so its pixels land 1:1 (fetch it at the size
    /// it will show; see `icons::native_icon_px`).
    pub fn crisp_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        self.upright(r, |p, r| unsafe {
            let mut t = Matrix3x2::default();
            p.ctx.GetTransform(&mut t);
            let px = bmp.GetPixelSize();
            let r = r.centred_pixels(px.width, px.height, t.m11);
            let _ = p.ctx.DrawBitmap(bmp, Some(&d2d_rect(r)), p.shows, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        });
    }

    /// Draws a bitmap scaled to exactly `r`.
    pub fn scaled_image(&mut self, bmp: &ID2D1Bitmap1, r: RectF) {
        self.upright(r, |p, r| unsafe {
            let _ = p.ctx.DrawBitmap(bmp, Some(&d2d_rect(r)), p.shows, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
        });
    }

    /// A small picture that may be on a sheet with others, scaled to `r`:
    /// `quick` as in `quick_image`, or as fine as `scaled_image`.
    pub fn picture(&mut self, pic: &Picture, r: RectF, quick: bool) {
        let how = if quick { D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR } else { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC };
        let from = pic.at.map(d2d_rect);
        self.upright(r, |p, r| unsafe {
            let _ = p.ctx.DrawBitmap(&pic.on, Some(&d2d_rect(r)), p.shows, how, from.as_ref().map(std::ptr::from_ref), None);
        });
    }

    /// Draws a bitmap scaled to fill `r`, with rounded corners.
    pub fn image(&mut self, bmp: &ID2D1Bitmap1, r: RectF, radius: f32) {
        self.upright(r, |p, r| unsafe {
            let size = bmp.GetSize();
            if size.width <= 0.0 || size.height <= 0.0 {
                return;
            }
            let Ok(brush) = p.ctx.CreateBitmapBrush(bmp, None, None) else { return };
            brush.SetOpacity(p.shows);
            // Cover: scale evenly to fill `r`, centred, cropping the overflow.
            let s = (r.w / size.width).max(r.h / size.height);
            let (dx, dy) = ((r.w - size.width * s) / 2.0, (r.h - size.height * s) / 2.0);
            brush.SetTransform(&(Matrix3x2 { m11: s, m12: 0.0, m21: 0.0, m22: s, m31: r.x + dx, m32: r.y + dy }));
            let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
            p.ctx.FillRoundedRectangle(&rr, &brush);
        });
    }

    /// A path through `pts`: filled and closed, or stroked open with round
    /// caps and joins.
    fn geometry(&self, pts: &[Vector2], fill: bool) -> Option<ID2D1PathGeometry> {
        if pts.len() < 2 {
            return None;
        }
        unsafe {
            let geo = self.ctx.GetFactory().ok()?.CreatePathGeometry().ok()?;
            let sink = geo.Open().ok()?;
            let begin = if fill { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
            sink.BeginFigure(pts[0], begin);
            sink.AddLines(&pts[1..]);
            sink.EndFigure(if fill { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            sink.Close().ok()?;
            Some(geo)
        }
    }

    fn path(&mut self, pts: &[Vector2], fill: bool, width: f32, c: Rgba) {
        let Some(geo) = self.geometry(pts, fill) else { return };
        self.set(c);
        unsafe {
            let Ok(factory) = self.ctx.GetFactory() else { return };
            if fill {
                self.ctx.FillGeometry(&geo, &self.brush, None);
                return;
            }
            let props = D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                ..Default::default()
            };
            let style = factory.CreateStrokeStyle(&props, None).ok();
            self.ctx.DrawGeometry(&geo, &self.brush, width, style.as_ref());
        }
    }

    pub fn fill_polygon(&mut self, pts: &[Vector2], c: Rgba) {
        self.path(pts, true, 0.0, c);
    }

    /// A round-capped line (or polyline).
    pub fn stroke(&mut self, pts: &[Vector2], width: f32, c: Rgba) {
        self.path(pts, false, width, c);
    }

    /// A smooth area chart of values in 0..=1, oldest first. The newest value
    /// sits at the right edge; `capacity` readings span the full width, so a
    /// short history fills only the right-hand part.
    pub fn area_chart(&mut self, values: &[f32], capacity: usize, r: RectF, c: Rgba) {
        const PER_SEG: usize = 4;
        if values.len() < 2 || capacity < 2 {
            return;
        }
        let curve = crate::ui::curves::smooth(values, PER_SEG);
        let step = r.w / ((capacity - 1) * PER_SEG) as f32;
        let right = r.x + r.w;
        let last = curve.len() - 1;
        let pts: Vec<Vector2> = curve
            .iter()
            .enumerate()
            .map(|(i, v)| Vector2 { x: right - (last - i) as f32 * step, y: r.y + r.h - v * r.h })
            .collect();
        let bottom = r.y + r.h;
        let mut area = pts.clone();
        area.push(Vector2 { x: right, y: bottom });
        area.push(Vector2 { x: pts[0].x, y: bottom });
        if let Some(fill) = self.fade_brush(r, c) {
            if let Some(geo) = self.geometry(&area, true) {
                unsafe { self.ctx.FillGeometry(&geo, &fill, None) }
            }
        }
        self.stroke(&pts, 1.6, c);
        let end = pts[last];
        self.circle(end.x, end.y, 2.4, c);
    }

    /// A line whose colour fades from `c` at `from` to clear at `to`.
    pub fn fading_stroke(&mut self, pts: &[Vector2], width: f32, c: Rgba, from: Vector2, to: Vector2) {
        if let (Some(geo), Some(brush)) = (self.geometry(pts, false), self.gradient(c, c.3, from, to)) {
            unsafe { self.ctx.DrawGeometry(&geo, &brush, width, None) }
        }
    }

    /// A vertical gradient from `c` (faint) at the top of `r` to clear.
    fn fade_brush(&self, r: RectF, c: Rgba) -> Option<ID2D1BitmapBrush1> {
        self.gradient(c, 0x55, Vector2 { x: r.x, y: r.y }, Vector2 { x: r.x, y: r.y + r.h })
    }

    /// `c` at `alpha` by `from`, clear by `to`.
    fn gradient(&self, c: Rgba, alpha: u8, from: Vector2, to: Vector2) -> Option<ID2D1BitmapBrush1> {
        self.blend(Rgba(c.0, c.1, c.2, alpha), Rgba(c.0, c.1, c.2, 0), from, to)
    }

    /// A drawing in SVG, 24 by 24 as icons are.
    pub fn load_svg(&self, xml: &str) -> Result<ID2D1SvgDocument> {
        unsafe {
            let data = SHCreateMemStream(Some(xml.as_bytes())).ok_or(windows::Win32::Foundation::E_OUTOFMEMORY)?;
            self.ctx.cast::<ID2D1DeviceContext5>()?.CreateSvgDocument(&data, D2D_SIZE_F { width: SVG_SIDE, height: SVG_SIDE })
        }
    }

    pub fn svg(&mut self, doc: &ID2D1SvgDocument, r: RectF) {
        let Ok(ctx) = self.ctx.cast::<ID2D1DeviceContext5>() else { return };
        self.upright(r, |_, r| unsafe {
            let mut was = Matrix3x2::default();
            ctx.GetTransform(&mut was);
            let k = r.w.min(r.h) / SVG_SIDE;
            ctx.SetTransform(&(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: r.x, m32: r.y } * was));
            ctx.DrawSvgDocument(doc);
            ctx.SetTransform(&was);
        });
    }

    /// A horizontal bar filled to `value` (0..=1).
    pub fn progress(&mut self, r: RectF, value: f32, c: Rgba) {
        self.round_rect(r, r.h / 2.0, self.theme.track());
        let w = (r.w * value.clamp(0.0, 1.0)).max(r.h.min(r.w));
        if value > 0.0 {
            self.round_rect(RectF { w, ..r }, r.h / 2.0, c);
        }
    }

    /// A slider: progress bar plus a round thumb.
    pub fn slider(&mut self, r: RectF, value: f32, c: Rgba) {
        self.tell_level(r, value);
        let bar = RectF { y: r.y + r.h / 2.0 - 2.0, h: 4.0, ..r };
        self.progress(bar, value, c);
        let x = r.x + r.w * value.clamp(0.0, 1.0);
        self.circle(x, r.y + r.h / 2.0, (r.h / 2.0).min(8.0), self.theme.text);
    }
}

/// `r` on the other side of a drawing `width` wide.
pub fn mirror_x(r: RectF, width: f32) -> RectF {
    RectF { x: width - r.x - r.w, ..r }
}

/// The arrows that point along the reading direction, turned around.
fn turned_glyph(glyph: char) -> char {
    match glyph {
        '\u{E76B}' => '\u{E76C}',
        '\u{E76C}' => '\u{E76B}',
        '\u{E72A}' => '\u{E72B}',
        '\u{E72B}' => '\u{E72A}',
        other => other,
    }
}

/// Whether `s` reads right to left: its first letter is Hebrew or Arabic, as
/// HTML's `dir="auto"` decides, so a song title in English stays left to
/// right. In Hebrew any Hebrew word does it, as in "182 GB פנויים".
pub(crate) fn right_to_left(s: &str) -> bool {
    reads_rtl(s, crate::i18n::current() == Lang::He)
}

fn reads_rtl(s: &str, hebrew: bool) -> bool {
    let rtl = |c: &char| matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}');
    s.chars().find(|c| c.is_alphabetic()).is_some_and(|c| rtl(&c)) || (hebrew && s.chars().any(|c| rtl(&c)))
}

/// Draws without a window, for tests; a picture of it is kept in the folder
/// NP_SHOTS names (as BGRA, "name-WxH.raw").
#[cfg(test)]
pub mod shot {
    use super::*;
    use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U};
    use windows::Win32::Graphics::Direct2D::{
        D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
        D2D1_MAP_OPTIONS_READ, D2D1CreateFactory, ID2D1Device, ID2D1Factory1,
    };
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice};
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::core::Interface;
    use crate::panels::PanelId;
    use crate::ui::hit::HitRegion;

    pub fn device() -> ID2D1Device {
        unsafe {
            let mut d3d = None;
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut d3d), None, None).unwrap();
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            factory.CreateDevice(&d3d.unwrap().cast::<IDXGIDevice>().unwrap()).unwrap()
        }
    }

    /// Whether pictures are to be drawn on light glass (`NP_THEME=light`).
    pub fn is_light() -> bool {
        std::env::var_os("NP_THEME").is_some_and(|v| v == "light")
    }

    /// The colours pictures are drawn in: the usual ones, or with `NP_THEME`
    /// those of light or dark glass as it is without a picture on the desktop.
    pub fn theme() -> Theme {
        use crate::config::palette;
        match std::env::var("NP_THEME").as_deref() {
            Ok("light") => palette::glass(false, palette::FALLBACK),
            Ok("dark") => palette::glass(true, palette::FALLBACK),
            _ => Theme::default(),
        }
    }

    /// The `w` by `h` pixels `f` draws, when Windows puts the surface at `offset`.
    pub fn drawn(dev: &ID2D1Device, (w, h): (u32, u32), scale: f32, offset: (i32, i32), back: Rgba, f: impl FnOnce(&mut Painter)) -> Vec<u8> {
        unsafe {
            let ctx = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).unwrap();
            let size = D2D_SIZE_U { width: w + 64, height: h + 64 };
            let mut how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let target = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            how.bitmapOptions = D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
            let read = ctx.CreateBitmap(size, None, 0, &how).unwrap();
            ctx.SetTarget(&target);
            ctx.BeginDraw();
            place(&ctx, scale, POINT { x: offset.0, y: offset.1 });
            ctx.Clear(Some(&d2d_color(back)));
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let (theme, cache) = (theme(), TextCache::default());
            let brush = ctx.CreateSolidColorBrush(&d2d_color(theme.text), None).unwrap();
            f(&mut Painter::new(ctx.clone(), &theme, &dwrite, &cache, brush));
            ctx.EndDraw(None, None).unwrap();
            read.CopyFromBitmap(None, &target, None).unwrap();
            let map = read.Map(D2D1_MAP_OPTIONS_READ).unwrap();
            let row = |y: u32| std::slice::from_raw_parts(map.bits.add(((y as i32 + offset.1) as u32 * map.pitch) as usize + offset.0 as usize * 4), w as usize * 4);
            let out = (0..h).flat_map(|y| row(y).iter().copied()).collect();
            read.Unmap().unwrap();
            out
        }
    }

    const SCALE: u32 = 2;

    /// The same painter with another theme.
    pub fn as_if<'a>(p: &'a Painter, theme: &'a Theme) -> Painter<'a> {
        Painter { mirror: p.mirror, shows: p.shows, ..Painter::new(p.ctx.clone(), theme, p.dwrite, p.cache, p.brush.clone()) }
    }

    /// Draws `w` by `h` DIP.
    pub fn take(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        // About what glass looks like over a quiet picture.
        let back = if is_light() { Rgba(0xE8, 0xE2, 0xF0, 0xFF) } else { Rgba(0x26, 0x2A, 0x2E, 0xFF) };
        keep(name, w, h, back, f);
    }

    /// The same without a background: for the README's pictures, which
    /// scripts\\pictures.py puts on glass.
    pub fn clear(name: &str, w: u32, h: u32, f: impl FnOnce(&mut Painter)) {
        keep(name, w, h, Rgba(0, 0, 0, 0), f);
    }

    /// A tab as it is in the open island (NP_WIDTH: another width than usual).
    pub fn tab(id: PanelId, f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) {
        tab_as(&format!("tab-{}", id.config_name()), id, f);
    }

    /// Pictures are in the language `NP_LANG` names. It is one for the whole test
    /// program: to be sure of it, a picture is drawn alone.
    pub fn language() {
        if let Ok(code) = std::env::var("NP_LANG") {
            crate::i18n::apply(&code);
        }
    }

    /// The colours for something on glass, and how that is tinted: `NP_GLASS` is
    /// `liquid` for the clear kind.
    fn on_glass() -> (Theme, (Rgba, Rgba)) {
        use crate::config::{Liquid, palette};
        // Smooth's pictures have a violet one.
        let t = palette::glass(!is_light(), Rgba(0x8B, 0x78, 0xFF, 0xFF));
        let clear = std::env::var_os("NP_GLASS").is_some_and(|v| v == "liquid");
        let shades = if clear { crate::render::liquid::shades(&t, Liquid { strength: 0.5, edge: true }) } else { crate::render::glass::shades(t.tint, t.is_dark()) };
        (t, shades)
    }

    /// A panel of the dock, on its glass and with a little room around it.
    pub fn tall(name: &str, w: f32, h: f32, f: impl FnOnce(&mut Painter, RectF)) {
        const AROUND: f32 = 12.0;
        let (theme, (top, bottom)) = on_glass();
        clear(name, (w + 2.0 * AROUND) as u32, (h + 2.0 * AROUND) as u32, |p| {
            let r = RectF { x: AROUND, y: AROUND, w, h };
            p.wash(r, 28.0, top, bottom, (r.x, r.y), (r.x, r.y + r.h));
            p.round_rect_stroke(r, 28.0, 1.0, crate::render::glass::rim(theme.is_dark()));
            let mut on = as_if(p, &theme);
            on.look_at(-AROUND, -AROUND);
            f(&mut on, RectF { x: 0.0, y: 0.0, w, h });
        });
    }

    /// One of several of the same tab, for scripts/film.py.
    pub fn tab_as(name: &str, id: PanelId, f: impl FnOnce(&mut Painter, RectF, &mut Vec<HitRegion>)) {
        let order = crate::panels::panel_order(&crate::config::Config::default().panels);
        let island = crate::config::IslandCfg::default();
        let shoulders = 2.0 * crate::layout::shoulder_dip(&island, crate::layout::SizeClass::Expanded);
        let w = std::env::var("NP_WIDTH").ok().and_then(|w| w.parse().ok()).unwrap_or(island.expanded_w) - shoulders;
        // Only when asked for: scripts\\pictures.py has a glass of its own.
        let glass = std::env::var_os("NP_GLASS").map(|_| on_glass());
        let theme = glass.as_ref().map_or_else(theme, |(t, _)| t.clone());
        clear(name, w as u32, 260, |p| {
            let mut hits = Vec::new();
            let full = RectF { x: 0.0, y: 0.0, w, h: 260.0 };
            if let Some((_, (top, bottom))) = &glass {
                p.wash(full, 24.0, *top, *bottom, (0.0, 0.0), (0.0, full.h));
            }
            let p = &mut as_if(p, &theme);
            let area = crate::ui::tabs::draw_tabs(p, full, &order, id, &mut hits);
            // In the island this one is the compositor's.
            let open = order.iter().position(|&o| o == id).unwrap_or(0);
            let ink = p.theme.text;
            p.round_rect(crate::ui::tabs::tab_dot_rect(full, order.len(), open, None), 1.0, ink);
            f(p, area, &mut hits);
        });
    }

    /// A made-up app's icon, `px` large: `glyph` on a colour.
    pub fn app_icon(p: &mut Painter, px: u32, glyph: char, c: Rgba) -> ID2D1Bitmap1 {
        unsafe {
            let how = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let icon = p.ctx.CreateBitmap(D2D_SIZE_U { width: px, height: px }, None, 0, &how).unwrap();
            let (before, mut at) = (p.ctx.GetTarget().unwrap(), Matrix3x2::default());
            p.ctx.GetTransform(&mut at);
            p.ctx.SetTarget(&icon);
            p.ctx.SetTransform(&Matrix3x2 { m11: 1.0, m22: 1.0, ..Default::default() });
            p.ctx.Clear(None);
            let all = RectF { x: 0.0, y: 0.0, w: px as f32, h: px as f32 };
            p.round_rect(all, all.w * 0.24, c);
            p.icon(glyph, all, all.w * 0.56, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            p.ctx.SetTarget(&before);
            p.ctx.SetTransform(&at);
            icon
        }
    }

    /// A made-up landscape in the evening; every `kind` looks different.
    pub fn landscape(p: &mut Painter, w: u32, h: u32, kind: usize) -> ID2D1Bitmap1 {
        // Sky above, sky below, sun, hills.
        const LOOKS: [[[f32; 3]; 4]; 6] = [
            [[38.0, 30.0, 92.0], [250.0, 140.0, 120.0], [255.0, 226.0, 170.0], [30.0, 22.0, 60.0]],
            [[20.0, 70.0, 120.0], [160.0, 220.0, 220.0], [255.0, 255.0, 235.0], [16.0, 60.0, 70.0]],
            [[10.0, 12.0, 40.0], [70.0, 50.0, 130.0], [230.0, 230.0, 255.0], [8.0, 8.0, 26.0]],
            [[230.0, 120.0, 90.0], [255.0, 214.0, 150.0], [255.0, 250.0, 220.0], [110.0, 40.0, 50.0]],
            [[90.0, 160.0, 150.0], [226.0, 240.0, 210.0], [255.0, 255.0, 255.0], [30.0, 80.0, 60.0]],
            [[150.0, 90.0, 160.0], [250.0, 190.0, 210.0], [255.0, 240.0, 240.0], [60.0, 30.0, 80.0]],
        ];
        let [top, low, sun, hill] = LOOKS[kind % LOOKS.len()];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
        let turn = kind as f32 * 1.7;
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (u, v) = (x as f32 / h as f32, y as f32 / h as f32);
                let mut c = mix(top, low, v * 1.4);
                let d = ((u - 0.35 - 0.12 * turn.sin().abs()).powi(2) + (v - 0.42).powi(2)).sqrt();
                c = mix(c, sun, (0.13 - d) * h as f32 * 0.7);
                c = mix(c, sun, (0.5 - d).max(0.0) * 0.5);
                for row in 0..3 {
                    let r = row as f32;
                    let edge = 0.58 + 0.13 * r + 0.07 * (u * (3.0 + 1.3 * r) + turn + r * 2.0).sin() + 0.02 * (u * 11.0 + r).sin();
                    let tone = mix(low, hill, 0.45 + 0.27 * r);
                    c = mix(c, tone, (v - edge) * h as f32);
                }
                px.extend([c[2] as u8, c[1] as u8, c[0] as u8, 0xFF]);
            }
        }
        let how = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
        unsafe { p.ctx.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(px.as_ptr().cast()), w * 4, &how).unwrap() }
    }

    fn keep(name: &str, w: u32, h: u32, back: Rgba, f: impl FnOnce(&mut Painter)) {
        let px = drawn(&device(), (w * SCALE, h * SCALE), SCALE as f32, (0, 0), back, f);
        if let Some(dir) = std::env::var_os("NP_SHOTS") {
            let light = if is_light() { "-light" } else { "" };
            std::fs::write(std::path::Path::new(&dir).join(format!("{name}{light}-{}x{}.raw", w * SCALE, h * SCALE)), px).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct2D::ID2D1Device;

    const W: u32 = 700;
    const H: u32 = 40;

    fn drawn(dev: &ID2D1Device, scale: f32, offset: (i32, i32), f: &dyn Fn(&mut Painter)) -> Vec<u8> {
        shot::drawn(dev, (W, H), scale, offset, Rgba(0, 0, 0, 0), f)
    }

    #[test]
    fn a_font_family_counts_as_installed_only_when_the_pc_has_it() {
        use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.unwrap();
        assert!(has_font(&dwrite, w!("Segoe UI")), "every Windows has Segoe UI");
        assert!(!has_font(&dwrite, w!("Halong's own font")));
    }

    #[test]
    fn text_looks_the_same_wherever_windows_puts_the_surface() {
        let dev = shot::device();
        let mut moved = Vec::new();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for tenth in 0..10 {
                let line = RectF { x: 16.0, y: 4.0 + tenth as f32 / 10.0, w: 300.0, h: 18.0 };
                let f = |p: &mut Painter| {
                    let st = TextStyle { size: 12.5, weight: 600, mono: true, ..TextStyle::default() };
                    p.text("0:13", line, &st);
                    p.text("-1:15:48", line, &TextStyle { align: Align::Right, ..st });
                };
                let first = drawn(&dev, scale, (0, 0), &f);
                assert!(first.iter().any(|b| *b != 0));
                for o in [(1, 1), (2, 3), (3, 2), (7, 5), (13, 11), (31, 29), (58, 61)] {
                    if drawn(&dev, scale, o, &f) != first {
                        moved.push((scale, tenth, o));
                    }
                }
            }
        }
        for scale in [1.0, 1.25, 1.5] {
            let at = |tenth: i32| drawn(&dev, scale, (0, 0), &|p: &mut Painter| p.text("0:13", RectF { x: 16.0, y: 4.0 + tenth as f32 / 10.0, w: 300.0, h: 18.0 }, &TextStyle { size: 12.5, ..TextStyle::default() }));
            let mut all: Vec<Vec<u8>> = (0..10).map(at).collect();
            all.dedup();
            // Sharp: on whole pixels, not anywhere between them.
            assert!(all.len() <= 3, "{scale}");
        }
        assert!(moved.is_empty(), "{} of 350 differ: {:?}", moved.len(), &moved[..moved.len().min(12)]);
    }

    #[test]
    fn something_on_its_way_in_is_fainter_and_out_of_its_place() {
        let red = Rgba(0xFF, 0, 0, 0xFF);
        let dev = shot::device();
        let px = shot::drawn(&dev, (40, 20), 1.0, (0, 0), Rgba(0, 0, 0, 0xFF), |p| {
            p.moved(0.5, (10.0, 0.0), |p| {
                p.round_rect(RectF { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 0.0, red);
                p.moved(0.5, (0.0, 10.0), |p| p.blend_rect(RectF { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 0.0, red, red));
            });
            p.moved(0.0, (0.0, 0.0), |_| panic!("nothing of it shows"));
            p.round_rect(RectF { x: 30.0, y: 0.0, w: 10.0, h: 10.0 }, 0.0, red);
        });
        let red_at = |x: usize, y: usize| px[(y * 40 + x) * 4 + 2];
        assert_eq!(red_at(5, 5), 0, "not in its place yet");
        assert!((126..=129).contains(&red_at(15, 5)), "half of it: {}", red_at(15, 5));
        assert!((62..=66).contains(&red_at(15, 15)), "half of the half: {}", red_at(15, 15));
        assert_eq!(red_at(35, 5), 255, "what comes after it is all there");
    }

    #[test]
    fn words_are_noted_only_for_a_reader_and_a_password_never() {
        let dev = shot::device();
        let line = RectF { x: 16.0, y: 4.0, w: 300.0, h: 18.0 };
        drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            p.text("before", line, &TextStyle::default());
            assert!(p.take_said().is_none());
            p.keep_said();
            p.text("Volume", line, &TextStyle::default());
            p.icon('\u{E767}', line, 12.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            p.slider(line, 0.4, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            p.untold(|p| p.text("hunter22", line, &TextStyle::default()));
            p.call(line, "Mute", Some(false));
            let said = p.take_said().unwrap();
            assert_eq!((said.words, said.levels, said.names), (vec![(line, "Volume".to_string())], vec![(line, 0.4)], vec![(line, "Mute".to_string(), Some(false))]));
        });
    }

    #[test]
    fn mirrored_drawing_puts_shapes_on_the_other_side_and_text_stays_readable() {
        let dev = shot::device();
        let line = RectF { x: 16.0, y: 4.0, w: 300.0, h: 18.0 };
        let words = TextStyle { align: Align::Right, ..TextStyle::default() };
        let mirrored = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            p.mirror(W as f32);
            p.text("abc 123", line, &TextStyle::default());
        });
        // The same words at the same place as plain ones from the other side.
        let plain = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| p.text("abc 123", mirror_x(line, W as f32), &words));
        assert_eq!(mirrored, plain);
        let dot = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            p.mirror(W as f32);
            p.round_rect(RectF { x: 0.0, y: 0.0, w: 10.0, h: 10.0 }, 0.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
        });
        let at = |x: usize| dot[(5 * W as usize + x) * 4 + 3];
        assert_eq!((at(5), at(W as usize - 5)), (0, 0xFF));
    }

    #[test]
    fn the_caret_and_the_ring_are_kept_where_they_show_and_not_drawn() {
        let dev = shot::device();
        let r = RectF { x: 20.0, y: 4.0, w: 2.0, h: 14.0 };
        let px = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            assert_eq!((p.take_caret(), p.take_ring()), (None, None));
            p.text_cursor(r);
            p.ring(r, 9.0);
            assert_eq!((p.take_caret(), p.take_caret()), (Some(r), None));
            assert_eq!((p.take_ring(), p.take_ring()), (Some((r, 9.0)), None));
            p.mirror(W as f32);
            p.text_cursor(r);
            p.ring(r, 9.0);
            let there = RectF { x: W as f32 - 22.0, ..r };
            assert_eq!((p.take_caret(), p.take_ring()), (Some(there), Some((there, 9.0))));
        });
        // In a box that scrolls, as much of them as there is to see.
        drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            p.push_clip(RectF { x: 0.0, y: 10.0, w: 100.0, h: 30.0 });
            p.text_cursor(r);
            assert_eq!(p.take_caret(), Some(RectF { y: 10.0, h: 8.0, ..r }));
            let gone = RectF { y: 60.0, ..r };
            p.text_cursor(gone);
            p.ring(gone, 9.0);
            assert_eq!((p.take_caret(), p.take_ring()), (None, None));
            p.pop_clip();
            p.text_cursor(gone);
            assert_eq!(p.take_caret(), Some(gone));
        });
        assert!(px.iter().all(|b| *b == 0));
    }

    #[test]
    fn a_switch_is_kept_only_where_nothing_cuts_it_off() {
        use crate::ui::parts;
        let dev = shot::device();
        let r = RectF { x: 18.0, y: 0.0, w: 42.0, h: 24.0 };
        let there = RectF { x: W as f32 - 60.0, ..r };
        let kept = |p: &mut Painter, at: f32| {
            p.keep_switches();
            assert_eq!(parts::switch(p, 60.0, 12.0, at), r);
            p.take_switches()
        };
        let px = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            assert_eq!((kept(p, 1.0), kept(p, 0.0)), (vec![(r, true)], vec![(r, false)]));
            p.mirror(W as f32);
            assert_eq!(kept(p, 1.0), [(there, true)], "as it shows");
        });
        assert!(px.iter().all(|b| *b == 0), "none of them was drawn");
        let px = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            assert!(kept(p, 0.5).is_empty(), "on its way over");
            p.push_clip(RectF { y: 6.0, ..r });
            assert!(kept(p, 1.0).is_empty(), "half of it is out of the view");
            p.pop_clip();
            p.moved(0.9, (0.0, 3.0), |p| assert!(kept(p, 1.0).is_empty()));
            assert_eq!(kept(p, 1.0).len(), 1);
        });
        assert!(px.iter().any(|b| *b != 0), "those are drawn");
    }

    #[test]
    fn digits_are_as_wide_as_each_other_drawn_or_only_measured() {
        let dev = shot::device();
        let (dwrite, cache) = (unsafe { windows::Win32::Graphics::DirectWrite::DWriteCreateFactory(windows::Win32::Graphics::DirectWrite::DWRITE_FACTORY_TYPE_SHARED) }.unwrap(), TextCache::default());
        drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| {
            // In the cut for small letters and in the one for large.
            for (size, weight) in [(12.5, 400), (13.5, 600), (17.9, 400), (18.0, 600), (30.0, 600)] {
                let st = TextStyle { size, weight, ..TextStyle::default() };
                let one = p.text_width("11:11", &st);
                for s in ["00:00", "14:14", "20:58"] {
                    assert!((p.text_width(s, &st) - one).abs() < 0.01, "{s} at {size}");
                }
                // The dock is as long as its words before there is a painter.
                for s in ["11:11", "88%", "Thứ Hai, 29 tháng 12"] {
                    assert!((cache.width(&dwrite, s, size, weight) - p.text_width(s, &st)).abs() < 0.01, "{s} at {size}");
                }
            }
        });
    }

    #[test]
    fn emoji_have_their_colours_and_signs_have_the_one_they_are_given() {
        let dev = shot::device();
        let line = RectF { x: 16.0, y: 4.0, w: 300.0, h: 30.0 };
        let white = TextStyle { size: 20.0, ..TextStyle::default() };
        let coloured = |px: &[u8]| px.chunks_exact(4).filter(|p| p[0].abs_diff(p[2]) > 60).count();
        let sun = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| p.text("Sun \u{1F31E}", line, &white));
        assert!(coloured(&sun) > 40, "{}", coloured(&sun));
        let words = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| p.text("Sun", line, &white));
        assert_eq!(coloured(&words), 0);
        let sign = drawn(&dev, 1.0, (0, 0), &|p: &mut Painter| p.icon('\u{E706}', line, 20.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF)));
        assert!(coloured(&sign) == 0 && sign.iter().any(|b| *b != 0));
    }

    #[test]
    fn the_empty_part_of_a_bar_is_the_themes_whatever_fills_it() {
        let dev = shot::device();
        let px = shot::drawn(&dev, (100, 10), 1.0, (0, 0), Rgba(0, 0, 0, 0xFF), |p| p.progress(RectF { x: 0.0, y: 0.0, w: 100.0, h: 10.0 }, 0.5, Rgba(0xFF, 0, 0, 0xFF)));
        let at = |x: usize| &px[(5 * 100 + x) * 4..][..3];
        assert_eq!(at(20), [0, 0, 0xFF]);
        let track = Theme::default().track().3;
        assert!(at(80).iter().all(|v| v.abs_diff(track) <= 1), "{:?}", at(80));
    }

    #[test]
    fn hebrew_runs_right_to_left_and_the_rest_left_to_right() {
        assert!(right_to_left("מוזיקה"));
        assert!(right_to_left("+3 נוספים"));
        assert!(right_to_left("12:30 · היום"));
        assert!(!right_to_left("Spotify — שיר"));
        assert!(!right_to_left("Wi-Fi"));
        assert!(!right_to_left("42%"));
        assert!(!right_to_left(""));
        assert!(!reads_rtl("182 GB פנויים", false));
        assert!(reads_rtl("182 GB פנויים", true));
        assert!(!reads_rtl("Wi-Fi", true));
    }
}
