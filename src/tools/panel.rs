//! The Tools tab: screenshots at the left, the file converter at the right.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::System::Ole::DROPEFFECT_COPY;

use super::capture::{self, SHOWN};
use super::convert::{self, Kind, Outcome, To};
use super::documents::{self, Engine};
use super::{News, board, choose, libre};
use crate::clipboard::dragout::{self, DragPayload};
use crate::config::{Rgba, Theme};
use crate::controls::system;
use crate::events::AppEvent;
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::log;
use crate::panels::{Ctx, Panel, PanelId};
use crate::popups::PopupKind;
use crate::render::image::upload_pbgra;
use crate::search::shell::show_in_folder;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts;

const GAP: f32 = 8.0;
const PAD: f32 = 14.0;
const SHOT_W: f32 = 244.0;
const HEAD: f32 = 20.0;
const BUTTON_H: f32 = 32.0;
const CHIP_H: f32 = 30.0;
const CHIP_PAD: f32 = 13.0;

const GLYPH_AREA: char = '\u{EF20}';
const GLYPH_SCREEN: char = '\u{E7F4}';
const GLYPH_FOLDER: char = '\u{E838}';
const GLYPH_FILES: char = '\u{E896}';
const GLYPH_CLOSE: char = '\u{E711}';
const GLYPH_COLOUR: char = '\u{EF3C}';
const GLYPH_EDIT: char = '\u{E70F}';
const GLYPH_DONE: char = '\u{E73E}';
pub const GLYPH_SHOT: char = '\u{E722}';
pub const GLYPH_TROUBLE: char = '\u{E783}';

#[derive(Clone, Debug, PartialEq)]
pub enum ToolAction {
    /// A screenshot of an area or window, or of the whole screen.
    Area,
    Screen,
    OpenShot(usize),
    /// Take it out into another program.
    DragShot(usize),
    /// Draw on it.
    EditShot(usize),
    /// A colour from anywhere on the screen.
    Colour,
    /// The folder the screenshots are in.
    Folder,
    /// Pick files to convert.
    Choose,
    Convert(To),
    Cancel,
    /// Show what was made in its folder.
    Show,
    /// Put the files away.
    Clear,
    /// Where to get LibreOffice.
    GetLibre,
}

/// Where the converter is.
#[derive(Default)]
enum Work {
    #[default]
    Empty,
    Ready { kind: Kind, files: Vec<String> },
    Running { job: u64, to: To, part: f32, kind: Kind, files: Vec<String>, stop: Arc<AtomicBool> },
    /// At least one file was made.
    Done(Outcome),
}

/// One of the last screenshots.
struct Kept {
    file: PathBuf,
    picture: ID2D1Bitmap1,
}

#[derive(Default)]
pub struct ToolsPanel {
    /// The tab is seen: only then are there pictures for it.
    open: bool,
    shots: Vec<Kept>,
    /// The screenshot key, as people write it.
    key: String,
    work: Work,
    /// What can convert the files there are, if they need one.
    engine: Option<Engine>,
    /// Why the last try didn't work.
    trouble: Option<String>,
    jobs: u64,
    popups: Vec<PopupKind>,
}

fn file_name(path: &str) -> String {
    Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// "holiday.png", or "4 pictures".
fn called(kind: Kind, files: &[String]) -> String {
    match (files, kind) {
        ([one], _) => file_name(one),
        (many, Kind::Picture) => trf("{} pictures", &[&many.len()]),
        (many, Kind::Sound) => trf("{} sound files", &[&many.len()]),
        (many, Kind::Video) => trf("{} videos", &[&many.len()]),
        (many, Kind::Document) => trf("{} documents", &[&many.len()]),
        (many, Kind::Pdf) => trf("{} PDFs", &[&many.len()]),
        (many, Kind::Sheet) => trf("{} spreadsheets", &[&many.len()]),
        (many, Kind::Slides) => trf("{} presentations", &[&many.len()]),
    }
}

/// "Saved as holiday.jpg", or "4 files saved".
fn made_text(made: &[String]) -> String {
    match made {
        [one] => trf("Saved as {}", &[&file_name(one)]),
        many => trf("{} files saved", &[&many.len()]),
    }
}

/// What to say below it: which weren't converted, if any.
fn rest_text(o: &Outcome) -> String {
    match o.failed.as_slice() {
        [] if o.stopped => tr("Stopped; the rest wasn't converted").into(),
        [] => tr("Next to the original, which is unchanged").into(),
        [one] => trf("Not converted: {}", &[&file_name(one)]),
        many => trf("Not converted: {} and {} more", &[&file_name(&many[0]), &(many.len() - 1)]),
    }
}

impl ToolsPanel {
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes new files in, unless it is busy.
    fn take_files(&mut self, files: &[String]) {
        if matches!(self.work, Work::Running { .. }) {
            self.trouble = Some(tr("Wait for this one first").into());
            return;
        }
        match convert::together(files) {
            Some((kind, files)) => {
                self.engine = documents::engine(kind);
                self.work = Work::Ready { kind, files };
                self.trouble = None;
            }
            None => self.trouble = Some(tr("That kind of file can't be converted").into()),
        }
    }

    fn start(&mut self, to: To, ctx: &Ctx) {
        let (kind, files) = match std::mem::take(&mut self.work) {
            Work::Ready { kind, files } => (kind, files),
            other => {
                self.work = other;
                return;
            }
        };
        self.jobs += 1;
        self.trouble = None;
        let stop = convert::start(self.jobs, files.clone(), kind, to, ctx.tx.clone());
        self.work = Work::Running { job: self.jobs, to, part: 0.0, kind, files, stop };
    }

    fn on_progress(&mut self, of: u64, now: f32) -> bool {
        match &mut self.work {
            Work::Running { job, part, .. } if *job == of => {
                *part = now;
                true
            }
            _ => false,
        }
    }

    fn on_converted(&mut self, of: u64, o: &Outcome) -> bool {
        if !matches!(&self.work, Work::Running { job, .. } if *job == of) {
            return false;
        }
        let Work::Running { kind, files, .. } = std::mem::take(&mut self.work) else { return false };
        let note = |glyph, title: &str, detail| PopupKind::Note { glyph, title: title.into(), detail };
        self.trouble = None;
        if !o.made.is_empty() {
            let title = if o.failed.is_empty() { tr("Converted") } else { tr("Not all converted") };
            self.popups.push(note(GLYPH_DONE, title, made_text(&o.made)));
            self.work = Work::Done(o.clone());
            return true;
        }
        // Another format may still work. Stopped by hand: no words.
        self.work = Work::Ready { kind, files };
        if !o.stopped {
            self.popups.push(note(GLYPH_TROUBLE, tr("Not converted"), o.why.clone()));
            self.trouble = Some(o.why.clone());
        }
        true
    }

    fn draw_shots(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        head(p, r, tr("Screenshot"));
        let inner = r.inset(PAD);
        let st = TextStyle { size: 11.0, color: theme.dim(), align: Align::Right, ..TextStyle::default() };
        // The key stands beside the title, or below where that is a long word.
        let room = RectF { h: HEAD, w: inner.w - 56.0, ..inner };
        let beside = p.text_width(tr("Screenshot"), &head_style(&theme)) + p.text_width(&self.key, &st) + 10.0 <= room.w;
        let foot = if beside || self.key.is_empty() { 0.0 } else { 18.0 };
        if beside {
            p.text(&self.key, room, &st);
        } else {
            let line = RectF { y: inner.y + inner.h - 14.0, h: 16.0, ..inner };
            p.text(&self.key, line, &TextStyle { align: Align::Center, ..st });
        }
        corner(p, r, GLYPH_FOLDER, 13.0, ToolAction::Folder, hits);
        corner(p, RectF { w: r.w - 27.0, ..r }, GLYPH_COLOUR, 13.0, ToolAction::Colour, hits);
        let y = inner.y + HEAD + 8.0;
        let w = (inner.w - GAP) / 2.0;
        button(p, RectF { x: inner.x, y, w, h: BUTTON_H }, Some(GLYPH_AREA), tr("Area"), ToolAction::Area, hits);
        button(p, RectF { x: inner.x + w + GAP, y, w, h: BUTTON_H }, Some(GLYPH_SCREEN), tr("Screen"), ToolAction::Screen, hits);
        let row = RectF { y: y + BUTTON_H + 10.0, h: inner.y + inner.h - y - BUTTON_H - 10.0 - foot, ..inner };
        if self.shots.is_empty() {
            let st = TextStyle { size: 12.0, align: Align::Center, ..st };
            p.text(tr("The last ones show here"), row, &st);
            return;
        }
        let tw = (row.w - GAP * (SHOWN as f32 - 1.0)) / SHOWN as f32;
        for (i, s) in self.shots.iter().enumerate() {
            let cell = RectF { x: row.x + i as f32 * (tw + GAP), w: tw, ..row };
            p.round_rect(cell, parts::ROW, theme.well());
            let px = unsafe { s.picture.GetPixelSize() };
            p.image(&s.picture, fitted((px.width, px.height), cell.inset(4.0)), parts::TICK);
            hits.push(HitRegion { rect: cell, action: Action::Tool(ToolAction::OpenShot(i)), drag: false });
            // Draw on it: seen on any picture.
            let b = RectF { x: cell.x + cell.w - 27.0, y: cell.y + cell.h - 27.0, w: 22.0, h: 22.0 };
            p.round_rect(b, 11.0, Rgba(0x14, 0x14, 0x18, 0xC0));
            p.icon(GLYPH_EDIT, b, 11.0, Rgba(0xFF, 0xFF, 0xFF, 0xFF));
            hits.push(HitRegion { rect: b, action: Action::Tool(ToolAction::EditShot(i)), drag: false });
        }
    }

    fn draw_convert(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        head(p, r, tr("Convert files"));
        let all = r.inset(PAD);
        let inner = RectF { y: all.y + HEAD + 8.0, h: all.h - HEAD - 8.0, ..all };
        let name = TextStyle { size: 13.0, weight: 600, color: theme.text, ..TextStyle::default() };
        let soft = TextStyle { size: 12.0, color: theme.dim(), ..TextStyle::default() };
        let line = |n: f32| RectF { y: inner.y + n, h: 18.0, ..inner };
        let foot = RectF { y: inner.y + inner.h - BUTTON_H, h: BUTTON_H, ..inner };
        let trouble = self.trouble.as_deref();
        match &self.work {
            Work::Empty => {
                p.icon(GLYPH_FILES, RectF { h: 30.0, ..inner }, 22.0, theme.faint());
                let mid = TextStyle { align: Align::Center, ..soft };
                p.text(trouble.unwrap_or(tr("Drop pictures, videos or documents here")), line(34.0), &mid);
                let label = tr("Choose files");
                let w = fit(p, label, 124.0).min(foot.w);
                button(p, RectF { x: foot.x + (foot.w - w) / 2.0, w, ..foot }, None, label, ToolAction::Choose, hits);
            }
            Work::Ready { kind, files } => {
                corner(p, r, GLYPH_CLOSE, 11.0, ToolAction::Clear, hits);
                p.text(&called(*kind, files), line(0.0), &name);
                let missing = kind.is_document() && self.engine.is_none();
                let hint = match kind {
                    Kind::Pdf if missing => tr("Into Word it needs Office or LibreOffice"),
                    _ if missing => tr("Needs Office or LibreOffice (free)"),
                    Kind::Picture if files.len() > 1 => tr("Make them… (one PDF for all)"),
                    _ => tr("Make it…"),
                };
                p.text(trouble.unwrap_or(hint), line(20.0), &soft);
                let (mut x, mut y) = (inner.x, inner.y + 46.0);
                let offers = convert::offers(*kind, files, self.engine).into_iter().map(|to| (to.label(), ToolAction::Convert(to)));
                for (label, action) in offers.chain(missing.then_some((tr("Get LibreOffice"), ToolAction::GetLibre))) {
                    let w = p.text_width(label, &name).ceil() + 2.0 * CHIP_PAD;
                    if x + w > inner.x + inner.w {
                        (x, y) = (inner.x, y + CHIP_H + 6.0);
                    }
                    button(p, RectF { x, y, w, h: CHIP_H }, None, label, action, hits);
                    x += w + 6.0;
                }
            }
            Work::Running { to, part, kind, files, .. } => {
                p.text(&called(*kind, files), line(0.0), &name);
                let how_far = trf("To {}  ·  {}%", &[&to.label(), &((part * 100.0) as u32)]);
                p.text(trouble.unwrap_or(&how_far), line(20.0), &soft);
                parts::bar(p, RectF { y: inner.y + 50.0, h: 6.0, ..inner }, *part, theme.accent);
                let label = tr("Cancel");
                button(p, RectF { w: fit(p, label, 86.0).min(foot.w), ..foot }, None, label, ToolAction::Cancel, hits);
            }
            Work::Done(o) => {
                corner(p, r, GLYPH_CLOSE, 11.0, ToolAction::Clear, hits);
                p.text(&made_text(&o.made), line(0.0), &name);
                p.text(trouble.unwrap_or(&rest_text(o)), line(20.0), &soft);
                let w = (foot.w - GAP) / 2.0;
                button(p, RectF { w, ..foot }, Some(GLYPH_FOLDER), tr("Show it"), ToolAction::Show, hits);
                button(p, RectF { x: foot.x + w + GAP, w, ..foot }, None, tr("More files"), ToolAction::Choose, hits);
            }
        }
    }
}

/// A picture in the middle of `r`, whole.
pub fn fitted(px: (u32, u32), r: RectF) -> RectF {
    let (w, h) = (px.0.max(1) as f32, px.1.max(1) as f32);
    let k = (r.w / w).min(r.h / h);
    RectF { x: r.x + (r.w - w * k) / 2.0, y: r.y + (r.h - h * k) / 2.0, w: w * k, h: h * k }
}

/// A button's width for `label`: at least `least`, wider for longer words.
fn fit(p: &Painter, label: &str, least: f32) -> f32 {
    let st = TextStyle { size: 13.0, weight: 600, ..TextStyle::default() };
    (p.text_width(label, &st).ceil() + 2.0 * CHIP_PAD + 8.0).max(least)
}

fn head(p: &mut Painter, r: RectF, title: &str) {
    let theme = p.theme.clone();
    parts::card(p, r);
    let inner = r.inset(PAD);
    p.text(title, RectF { w: inner.w - 26.0, h: HEAD, ..inner }, &head_style(&theme));
}

fn head_style(theme: &Theme) -> TextStyle {
    TextStyle { size: 12.5, weight: 600, color: theme.text, ..TextStyle::default() }
}

/// A small button in a tile's top right corner.
fn corner(p: &mut Painter, r: RectF, glyph: char, size: f32, a: ToolAction, hits: &mut Vec<HitRegion>) {
    let b = RectF { x: r.x + r.w - PAD - 22.0, y: r.y + PAD - 3.0, w: 26.0, h: 26.0 };
    let color = p.theme.dim();
    p.light_as(b, b.h / 2.0);
    p.icon(glyph, b, size, color);
    hits.push(HitRegion { rect: b, action: Action::Tool(a), drag: false });
}

fn button(p: &mut Painter, r: RectF, glyph: Option<char>, label: &str, a: ToolAction, hits: &mut Vec<HitRegion>) {
    parts::button(p, r, parts::Kind::Normal, glyph, label);
    hits.push(HitRegion { rect: r, action: Action::Tool(a), drag: false });
}

impl Panel for ToolsPanel {
    fn id(&self) -> PanelId {
        PanelId::Tools
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        let key = ctx.cfg.screenshots.key;
        self.key = if key == Default::default() { String::new() } else { key.to_string() };
        self.open = true;
        capture::look(ctx.tx.clone());
        // An Office may have come since.
        if let Work::Ready { kind, .. } = &self.work {
            self.engine = documents::engine(*kind);
        }
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.trouble = None;
        self.open = false;
        self.shots.clear();
    }

    fn draw(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        self.draw_shots(p, RectF { w: SHOT_W, ..area }, hits);
        self.draw_convert(p, RectF { x: area.x + SHOT_W + GAP, w: area.w - SHOT_W - GAP, ..area }, hits);
    }

    fn on_action(&mut self, a: &Action, ctx: &mut Ctx) -> bool {
        let Action::Tool(a) = a else { return false };
        match a {
            ToolAction::Area => ctx.tx.send(AppEvent::Screenshot { whole: false }),
            ToolAction::Screen => ctx.tx.send(AppEvent::Screenshot { whole: true }),
            ToolAction::OpenShot(i) => {
                if let Some(s) = self.shots.get(*i) {
                    system::open(&s.file.to_string_lossy());
                }
            }
            ToolAction::DragShot(i) => {
                if let Some(s) = self.shots.get(*i) {
                    let path = [s.file.to_string_lossy().into_owned()];
                    let scale = crate::monitors::cursor_monitor().map_or(1.0, |m| m.scale);
                    let held = crate::render::flight::carry_picture(ctx.dev, ctx.cfg.active_theme(), &s.picture, scale);
                    if let Err(e) = dragout::drag(DragPayload::Files(&path), DROPEFFECT_COPY, held) {
                        log::debug(&format!("dragging a screenshot failed: {e}"));
                    }
                }
            }
            ToolAction::EditShot(i) => {
                if let Some(s) = self.shots.get(*i) {
                    board::open(s.file.clone(), ctx.tx.clone());
                    ctx.tx.send(AppEvent::CloseIsland);
                }
            }
            ToolAction::Colour => ctx.tx.send(AppEvent::PickColour),
            ToolAction::Folder => {
                // Where the newest one is: our own folder when Windows'
                // couldn't take it.
                let dir = self.shots.first().and_then(|s| s.file.parent().map(Path::to_path_buf)).unwrap_or_else(capture::folder);
                // Before the first screenshot there is none yet.
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    log::debug(&format!("screenshots folder: {e}"));
                }
                system::open(&dir.to_string_lossy());
            }
            ToolAction::Choose => choose::choose(ctx.tx.clone()),
            ToolAction::Convert(to) => self.start(*to, ctx),
            ToolAction::Cancel => {
                if let Work::Running { stop, .. } = &self.work {
                    stop.store(true, Ordering::Relaxed);
                }
            }
            ToolAction::Show => {
                if let Work::Done(o) = &self.work {
                    if let Some(f) = o.made.first() {
                        show_in_folder(f);
                    }
                }
            }
            ToolAction::GetLibre => system::open(libre::SITE),
            ToolAction::Clear => {
                self.work = Work::Empty;
                self.trouble = None;
            }
        }
        true
    }

    fn on_event(&mut self, e: &AppEvent, ctx: &mut Ctx) -> bool {
        let AppEvent::Tool(news) = e else { return false };
        match news {
            News::DragIn => false,
            News::Files(files) => {
                self.take_files(files);
                true
            }
            // Those that were drawn on are screenshots too. Closed, the tab looks
            // for them when it opens.
            News::Shot(Ok(_)) | News::Seen(_) | News::Drawn { saved: Ok(_), copied: false, .. } => {
                if self.open {
                    capture::look(ctx.tx.clone());
                }
                false
            }
            News::Shot(Err(_)) | News::Board(_) | News::BoardGone | News::Drawn { .. } => false,
            News::Shots(_) if !self.open => false,
            News::Shots(list) => {
                let load = |t: &capture::Thumb| upload_pbgra(ctx.dev, t.size.0, t.size.1, &t.px).ok().map(|picture| Kept { file: t.file.clone(), picture });
                self.shots = list.iter().filter_map(load).collect();
                true
            }
            News::Progress { job, part } => self.on_progress(*job, *part),
            News::Converted { job, outcome } => self.on_converted(*job, outcome),
        }
    }

    fn take_popups(&mut self) -> Vec<PopupKind> {
        std::mem::take(&mut self.popups)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    fn running() -> ToolsPanel {
        let work = Work::Running { job: 4, to: To::Mp3, part: 0.0, kind: Kind::Sound, files: s(&["D:\\a.wav"]), stop: Arc::default() };
        ToolsPanel { work, ..ToolsPanel::new() }
    }

    #[test]
    fn files_are_taken_in_only_when_they_can_be_converted() {
        let mut t = ToolsPanel::new();
        t.take_files(&s(&["D:\\a.zip"]));
        assert!(matches!(t.work, Work::Empty) && t.trouble.is_some());
        t.take_files(&s(&["D:\\a.png", "D:\\b.png"]));
        assert!(matches!(&t.work, Work::Ready { kind: Kind::Picture, files } if files.len() == 2) && t.trouble.is_none());
        // A running job isn't lost to a new drop.
        let mut t = running();
        t.take_files(&s(&["D:\\b.png"]));
        assert!(matches!(t.work, Work::Running { .. }));
    }

    #[test]
    fn a_finished_job_shows_its_file_and_an_old_one_changes_nothing() {
        let mut t = running();
        assert!(!t.on_progress(3, 0.9) && t.on_progress(4, 0.5));
        assert!(!t.on_converted(3, &Outcome { made: s(&["D:\\x.mp3"]), ..Default::default() }));
        assert!(t.on_converted(4, &Outcome { made: s(&["D:\\a.mp3"]), ..Default::default() }));
        assert!(matches!(&t.work, Work::Done(o) if made_text(&o.made) == "Saved as a.mp3"));
        assert_eq!(t.popups.len(), 1);
    }

    #[test]
    fn after_a_failure_the_files_are_still_there() {
        let mut t = running();
        t.on_converted(4, &Outcome { failed: s(&["D:\\a.wav"]), why: "no support".into(), ..Default::default() });
        assert!(matches!(t.work, Work::Ready { .. }) && t.trouble.as_deref() == Some("no support"));
        // Stopped by hand: nothing to say.
        let mut t = running();
        t.on_converted(4, &Outcome { stopped: true, ..Default::default() });
        assert!(matches!(t.work, Work::Ready { .. }) && t.trouble.is_none() && t.popups.is_empty());
    }

    #[test]
    fn several_files_are_counted() {
        assert_eq!(called(Kind::Picture, &s(&["D:\\a.png"])), "a.png");
        assert_eq!(called(Kind::Video, &s(&["a.mp4", "b.mp4"])), "2 videos");
        assert_eq!(made_text(&s(&["a", "b", "c"])), "3 files saved");
        let o = |failed: &[&str], stopped| rest_text(&Outcome { made: s(&["a"]), failed: s(failed), stopped, ..Default::default() });
        assert_eq!(o(&["D:\\x.png", "D:\\y.png"], false), "Not converted: x.png and 1 more");
        assert!(o(&[], true).starts_with("Stopped"));
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything() {
        use crate::access::{Role, names::check::{has, read}};
        use crate::ui::painter::shot;
        let mut t = ToolsPanel { key: "Ctrl+Print Screen".into(), engine: Some(Engine::Office), ..ToolsPanel::new() };
        let all = read("tools", (528, 202), |p, area, hits| {
            t.shots = vec![Kept { file: PathBuf::from("1.png"), picture: shot::landscape(p, 320, 180, 1) }];
            t.draw(p, area, hits);
        });
        for name in ["Area", "Screen", "Folder", "Colour picker", "Screenshot", "Draw on it"] {
            assert!(has(&all, name, Role::Button), "{name}: {all:?}");
        }
    }

    /// NP_LANG: in another language.
    #[test]
    #[ignore = "a picture for the README"]
    fn picture_tools() {
        if let Some(l) = std::env::var("NP_LANG").ok().and_then(|c| crate::i18n::Lang::from_code(&c)) {
            crate::i18n::set(l);
        }
        let mut t = ToolsPanel { key: "Ctrl+Print Screen".into(), engine: Some(Engine::Office), ..ToolsPanel::new() };
        t.work = Work::Ready { kind: Kind::Document, files: s(&["D:\\Trip\\Holiday plan.docx"]) };
        use crate::ui::painter::shot;
        shot::tab(PanelId::Tools, |p, area, hits| {
            t.shots = (1..3).map(|i| Kept { file: PathBuf::from(format!("{i}.png")), picture: shot::landscape(p, 320, 180, i) }).collect();
            t.draw(p, area, hits);
        });
        crate::i18n::set(crate::i18n::Lang::En);
    }
}
