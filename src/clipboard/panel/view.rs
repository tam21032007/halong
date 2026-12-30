//! How the clipboard tab looks: a list with what is kept for good on top, and
//! beside it a card with a closer look at the chosen one and all that can be done
//! with it. Pictures by themselves stand side by side instead.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::*;
use crate::ui::parts::{self, Kind};

/// The line with the box on top, and in an island that is as low as it was once.
const TOP: f32 = 44.0;
const TOP_LOW: f32 = 34.0;
/// Below this height the line with the keys is left out.
const LOW: f32 = 330.0;
const GAP: f32 = 12.0;
const KEYS_H: f32 = parts::KEY_H;
pub(super) const ROW: f32 = 56.0;
const HEAD: f32 = 28.0;
/// Pictures side by side.
const COLS: usize = 4;
const CELL: f32 = 138.0;
const CELL_APART: f32 = 10.0;
/// How much of the width the card has, and how far it is from the list.
const CARD_PART: f32 = 0.42;
const CARD_APART: f32 = 14.0;
/// Room at the end of the chosen row for what can be done with it.
const ACTIONS: f32 = 3.0 * 32.0 + 6.0;
/// So few letters get the whole card.
const FEW: usize = 90;

const ROW_R: f32 = 14.0;
const CELL_R: f32 = 15.0;

/// Where everything in the list is (DIP from its beginning).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Shape {
    pub w: f32,
    pub n: usize,
    /// How many of them are kept for good: they come first.
    pub pins: usize,
    /// Side by side; 1 is a list.
    pub cols: usize,
}

impl Shape {
    /// The headings, and whether each is that of what is kept.
    fn heads(&self) -> Vec<(bool, f32)> {
        if self.cols > 1 || self.pins == 0 {
            return Vec::new();
        }
        let mut all = vec![(true, 0.0)];
        if self.pins < self.n {
            all.push((false, HEAD + self.pins as f32 * ROW));
        }
        all
    }

    pub fn cell(&self, i: usize) -> RectF {
        if self.cols > 1 {
            let w = (self.w - CELL_APART * (self.cols - 1) as f32) / self.cols as f32;
            return RectF { x: (i % self.cols) as f32 * (w + CELL_APART), y: (i / self.cols) as f32 * CELL, w, h: CELL };
        }
        let above = self.heads().iter().filter(|(kept, _)| *kept || i >= self.pins).count();
        RectF { x: 0.0, y: above as f32 * HEAD + i as f32 * ROW, w: self.w, h: ROW }
    }

    pub fn total(&self) -> f32 {
        self.n.checked_sub(1).map_or(0.0, |last| self.cell(last).y + self.cell(last).h)
    }

    /// How many fit into a view as high as this.
    fn page(&self, h: f32) -> usize {
        ((h / if self.cols > 1 { CELL } else { ROW }) as usize).max(1) * self.cols
    }
}

/// What shows of `r` through `view`.
fn cut(r: RectF, view: RectF) -> Option<RectF> {
    let y = r.y.max(view.y);
    let h = (r.y + r.h).min(view.y + view.h) - y;
    (h > 2.0).then_some(RectF { y, h, ..r })
}

/// `w` x `h` in the middle of `r`.
fn centred(r: RectF, w: f32, h: f32) -> RectF {
    RectF { x: r.x + (r.w - w) / 2.0, y: r.y + (r.h - h) / 2.0, w, h }
}

fn folder_of(path: &str) -> &str {
    path.trim_end_matches(['\\', '/']).rsplit_once(['\\', '/']).map_or("", |(dir, _)| file_name(dir))
}

/// The first line with words on it.
fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(200).collect()
}

/// What an item is called.
pub(super) fn title(i: &ClipItem) -> String {
    let text = i.text.as_deref().unwrap_or("");
    match i.kind {
        _ if i.private => "\u{2022}".repeat(8),
        _ if i.code_from.is_some() => spaced(text),
        ClipKind::Link => text.trim().split_once("://").map_or(text.trim(), |(_, r)| r).trim_start_matches("www.").trim_end_matches('/').to_string(),
        ClipKind::Text => first_line(text),
        ClipKind::Image => if i.shot { tr("Screenshot") } else { tr("Picture") }.to_string(),
        ClipKind::Files => {
            let first = i.files.first().map_or("", |f| file_name(f));
            if i.files.len() > 1 { format!("{first} +{}", i.files.len() - 1) } else { first.to_string() }
        }
    }
}

/// A few words more.
fn about(i: &ClipItem) -> String {
    match i.kind {
        _ if i.private => tr("Hidden (password). Click to copy it again.").into(),
        _ if i.code_from.is_some() => trf("Code from {}", &[&i.code_from.as_deref().unwrap_or_default()]),
        ClipKind::Image => i.size.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(),
        ClipKind::Files => i.files.first().map(|f| folder_of(f).to_string()).unwrap_or_default(),
        ClipKind::Text => match i.text.as_deref().unwrap_or("").chars().filter(|c| !c.is_whitespace()).count() {
            n if n > 60 => trf("{} characters", &[&n]),
            _ => String::new(),
        },
        ClipKind::Link => String::new(),
    }
}

/// The sign for one that has no picture.
pub(super) fn sign(i: &ClipItem) -> char {
    match i.kind {
        _ if i.private => GLYPH_LOCK,
        _ if i.code_from.is_some() => GLYPH_CODE,
        ClipKind::Text => GLYPH_TEXT,
        ClipKind::Link => GLYPH_LINK,
        ClipKind::Image => GLYPH_IMAGE,
        ClipKind::Files => GLYPH_FILES,
    }
}

/// How long ago, in whole words: "3 giờ" alone is three o'clock.
fn ago(now: i64, at: i64) -> String {
    let s = (now - at).max(0) / 1000;
    match s {
        0..60 => tr("now").into(),
        60..3600 => trf("{} ago", &[&trf("{} min", &[&(s / 60)])]),
        3600..86_400 => trf("{} ago", &[&trf("{} h", &[&(s / 3600)])]),
        86_400..172_800 => tr("Yesterday").into(),
        _ => trf("{} days ago", &[&(s / 86_400)]),
    }
}

/// When it was copied, and what else is known.
fn facts(i: &ClipItem, now: i64) -> String {
    [ago(now, i.at_ms), about(i)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Whether there is a picture of what is in it.
pub(super) fn shows_itself(i: &ClipItem) -> bool {
    !i.private && (i.kind == ClipKind::Image || i.picture_among_files().is_some())
}

fn words(size: f32, weight: u16, color: Rgba, align: Align) -> TextStyle {
    TextStyle { size, weight, color, align, ..TextStyle::default() }
}

impl ClipPanel {
    pub(super) fn draw_all(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let low = area.h < LOW;
        let top = if low { TOP_LOW } else { TOP };
        self.draw_top(p, RectF { h: top, ..area }, hits);
        let mut a = RectF { y: area.y + top + GAP, h: area.h - top - GAP, ..area };
        if !low {
            a.h -= KEYS_H + GAP;
            self.draw_below(p, RectF { y: a.y + a.h + GAP, h: KEYS_H, ..area });
        }
        if self.shown.is_empty() {
            let (title, sub) = if self.search.text.is_empty() {
                (tr("Nothing copied yet"), tr("Copy text, links, pictures or files and they show up here"))
            } else {
                (tr("No matches"), tr("Try another word, or another tab"))
            };
            parts::empty(p, a, if self.search.text.is_empty() { GLYPH_EMPTY } else { GLYPH_SEARCH }, title, sub);
        } else if self.sort == Sort::Pictures {
            self.draw_list(p, a, hits);
        } else {
            let side = RectF { x: a.x + a.w * (1.0 - CARD_PART), w: a.w * CARD_PART, ..a };
            self.draw_list(p, RectF { w: a.w - side.w - CARD_APART, ..a }, hits);
            if let Some(i) = self.close.and_then(|id| self.get(id)).cloned() {
                self.draw_closer(p, side, &i, hits);
            }
        }
        if let Some((what, _)) = self.said.filter(|(_, at)| tick_ms().saturating_sub(*at) < SAID_MS) {
            self.draw_said(p, a, what);
        } else {
            self.said = None;
        }
    }

    /// Clear, pause, the box and which kind is listed.
    fn draw_top(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        let mut hit = |rect: RectF, a: ClipAction| hits.push(HitRegion { rect, action: Action::Clip(a), drag: false });
        let q = parts::round(r.h);
        let mut x = r.x;
        // What is kept for good stays, so there has to be something else to clear.
        if self.store.items.iter().any(|i| !i.pinned) {
            let armed = clear_confirmed(self.clear_armed, tick_ms());
            let st = words(12.5, 600, theme.bad(), Align::Center);
            let sure = tr("Clear unpinned?");
            let b = RectF { x, w: if armed { p.text_width(sure, &st).ceil() + 26.0 } else { r.h }, ..r };
            if armed {
                p.round_rect(b, q, theme.bad().alpha(0.16));
                p.text(sure, b, &st);
            } else {
                p.round_rect(b, q, theme.well());
                p.icon(GLYPH_DELETE, b, 15.0, theme.dim());
                p.call(b, tr("Clear"), None);
            }
            hit(b, ClipAction::ClearUnpinned);
            x += b.w + 8.0;
        }
        let pause = RectF { x, w: r.h, ..r };
        let (glyph, ink) = if self.paused { (GLYPH_RECORD, theme.on_accent()) } else { (GLYPH_PAUSE, theme.dim()) };
        p.round_rect(pause, q, if self.paused { theme.accent } else { theme.well() });
        p.icon(glyph, pause, 15.0, ink);
        p.call(pause, tr("Paused"), Some(self.paused));
        hit(pause, ClipAction::TogglePause);
        x += r.h + 8.0;

        let kinds: Vec<(&str, bool)> = Sort::ALL.iter().map(|s| (sort_name(*s), *s == self.sort)).collect();
        let widest = kinds.iter().map(|k| p.text_width(k.0, &words(12.5, 600, theme.text, Align::Left))).fold(0.0, f32::max).ceil();
        let w = ((widest + 26.0) * kinds.len() as f32).min(r.w * 0.55);
        let pick = RectF { x: r.x + r.w - w, w, ..r };
        for ((cell, (name, on)), sort) in parts::segments(p, pick, &kinds).into_iter().zip(&kinds).zip(Sort::ALL) {
            p.call(cell, name, Some(*on));
            hit(cell, ClipAction::Tab(sort));
        }

        let field = RectF { x, w: pick.x - 10.0 - x, ..r };
        let inside = parts::field_box(p, field, self.search.active(), Some(GLYPH_SEARCH));
        let size = if r.h < TOP { 13.0 } else { 15.0 };
        self.search.draw(p, inside, tr("Search what you copied"), size);
        hit(field, ClipAction::FocusSearch);
    }

    /// What the keys do, as far as there is room for it, and how many there are.
    fn draw_below(&self, p: &mut Painter, r: RectF) {
        let theme = p.theme.clone();
        let faint = words(11.5, 400, theme.faint(), Align::Left);
        let n = self.shown.len();
        let count = if n == 1 { tr("1 item").to_string() } else { trf("{} items", &[&n]) };
        let w = p.text_width(&count, &faint).ceil() + 2.0;
        let mut end = r.x + r.w - w;
        if n > 0 {
            p.text(&count, RectF { x: end, w, ..r }, &TextStyle { align: Align::Right, ..faint });
        }
        if self.paused {
            let st = words(11.5, 600, theme.accent, Align::Right);
            let w = p.text_width(tr("Paused"), &st).ceil() + 2.0;
            end -= w + 12.0;
            p.text(tr("Paused"), RectF { x: end, w, ..r }, &st);
        }
        if !self.search.active() {
            // Without the keyboard the keys go elsewhere.
            let how = format!("{}  ·  {}", tr("Drag it anywhere"), tr("Right click for more"));
            return p.text(&how, RectF { x: r.x + 2.0, w: (end - r.x - 14.0).max(0.0), ..r }, &faint);
        }
        let mut x = r.x;
        for (key, what) in KEYS {
            let what = tr(what);
            let w = p.text_width(what, &faint).ceil() + 1.0;
            let cap = p.text_width(key, &words(11.0, 600, theme.dim(), Align::Left)).ceil() + 12.0;
            if x + cap.max(parts::KEY_H) + 7.0 + w > end - 10.0 {
                return;
            }
            x += parts::keycap(p, x, r.y + (r.h - parts::KEY_H) / 2.0, key) + 7.0;
            p.text(what, RectF { x, w, ..r }, &faint);
            x += w + 16.0;
        }
    }

    /// How the list is laid out, `w` wide.
    pub(super) fn shape(&self, w: f32) -> Shape {
        let pins = self.shown.iter().take_while(|id| self.get(**id).is_some_and(|i| i.pinned)).count();
        Shape { w, n: self.shown.len(), pins, cols: if self.sort == Sort::Pictures { COLS } else { 1 } }
    }

    fn draw_list(&mut self, p: &mut Painter, view: RectF, hits: &mut Vec<HitRegion>) {
        let shape = self.shape(view.w);
        let (total, chosen) = (shape.total(), self.close.and_then(|c| self.shown.iter().position(|i| *i == c)));
        self.page = shape.page(view.h);
        let softly = std::mem::take(&mut self.softly);
        if std::mem::take(&mut self.reveal)
            && let Some(c) = chosen
        {
            let r = shape.cell(c);
            let to = clamp_scroll(revealed(self.scroll, (r.y, r.h), view.h), total, view.h);
            // Either way a turn of the wheel that still glides has no say any more.
            if softly {
                self.request = Some(Request::To(to));
            } else {
                self.scroll = to;
                self.request = Some(Request::Stop);
            }
        }
        self.scroll = clamp_scroll(self.scroll, total, view.h);
        crate::ui::scroll::report(view, self.scroll, total, false, WHEEL_STEP);
        let (now, theme) = (now_unix_ms(), p.theme.clone());
        let mut wanted = Vec::new();
        let mut seen: Option<(usize, usize)> = None;
        p.push_clip(view);
        for (kept, y) in shape.heads() {
            let r = RectF { x: view.x + 6.0, y: view.y + y - self.scroll, w: view.w - 12.0, h: HEAD };
            if cut(r, view).is_some() {
                p.text(if kept { tr("Pinned") } else { tr("Recent") }, r, &words(12.0, 600, theme.dim(), Align::Left));
            }
        }
        for (n, id) in self.shown.iter().enumerate() {
            let r = shape.cell(n);
            let r = RectF { x: view.x + r.x, y: view.y + r.y - self.scroll, ..r };
            let Some(it) = cut(r, view).and_then(|_| self.get(*id)) else { continue };
            seen = Some((seen.map_or(n, |s| s.0), n + 1));
            if matches!(it.kind, ClipKind::Image | ClipKind::Files) && !it.private {
                if !self.thumbs.contains_key(id) {
                    wanted.push((*id, false));
                }
                if shape.cols == 1 && chosen == Some(n) && self.large.is_none() && shows_itself(it) {
                    wanted.push((*id, true));
                }
            }
            let grid = shape.cols > 1;
            let (q, radius) = if grid { (RectF { x: r.x + 2.0, y: r.y + 2.0, w: r.w - 4.0, h: r.h - 6.0 }, CELL_R) } else { (RectF { x: r.x + 2.0, y: r.y + 1.5, w: r.w - 4.0, h: r.h - 3.0 }, ROW_R) };
            // What is scrolled out must not take clicks outside of the list.
            let Some(open) = cut(q, view) else { continue };
            p.light_as(open, radius);
            hits.push(HitRegion { rect: open, action: Action::Clip(ClipAction::Copy(*id)), drag: false });
            let on = chosen == Some(n);
            if open != q {
                p.call(open, &title(it), None);
            }
            if grid { self.draw_cell(p, q, it, now) } else { self.draw_row(p, q, it, on, now) }
            if on {
                if !grid && open == q {
                    row_actions(p, q, it, hits);
                }
                // On top of the drawing nothing would cut one that is half out of view.
                if open == q { p.ring(q, radius) } else { p.round_rect_stroke(q, radius, crate::render::marks::RING, theme.accent) }
            }
        }
        p.pop_clip();
        let (from, to) = seen.unwrap_or_default();
        self.seen = from..to;
        for (id, close) in wanted {
            self.ask_picture(id, close);
        }
    }

    fn draw_row(&self, p: &mut Painter, q: RectF, it: &ClipItem, on: bool, now: i64) {
        let theme = p.theme.clone();
        self.draw_tile(p, RectF { x: q.x + 5.0, y: q.y + (q.h - 43.0) / 2.0, w: 43.0, h: 43.0 }, it, 10.0);
        let x = q.x + 61.0;
        let mut w = q.x + q.w - 10.0 - x;
        if on {
            w -= ACTIONS;
        } else if it.pinned {
            w -= 18.0;
            p.icon(GLYPH_PINNED, RectF { x: x + w, w: 18.0, ..q }, 12.0, theme.accent);
        }
        let bold = it.kind != ClipKind::Text || it.private || it.code_from.is_some();
        p.text(&title(it), RectF { x, y: q.y + 7.0, w, h: 20.0 }, &words(13.0, if bold { 600 } else { 400 }, theme.text, Align::Left));
        p.text(&facts(it, now), RectF { x, y: q.y + 27.0, w, h: 17.0 }, &words(11.5, 400, theme.dim(), Align::Left));
    }

    fn draw_cell(&self, p: &mut Painter, q: RectF, it: &ClipItem, now: i64) {
        let theme = p.theme.clone();
        let a = q.inset(5.0);
        let picture = RectF { h: a.h - 20.0, ..a };
        self.draw_tile(p, picture, it, 11.0);
        if it.pinned {
            let b = RectF { x: picture.x + picture.w - 25.0, y: picture.y + 5.0, w: 20.0, h: 20.0 };
            p.round_rect(b, 10.0, theme.accent);
            p.icon(GLYPH_PINNED, b, 10.0, theme.on_accent());
        }
        let when = words(11.0, 400, theme.faint(), Align::Right);
        let since = ago(now, it.at_ms);
        let line = RectF { x: a.x + 4.0, y: a.y + a.h - 19.0, w: a.w - 8.0, h: 19.0 };
        let w = p.text_width(&since, &when).ceil() + 1.0;
        // All of them are pictures: how large each is says more.
        let name = if it.kind == ClipKind::Image && it.size.is_some() { about(it) } else { title(it) };
        p.text(&name, RectF { w: line.w - w - 6.0, ..line }, &words(11.5, 400, theme.dim(), Align::Left));
        p.text(&since, RectF { x: line.x + line.w - w, w, ..line }, &when);
    }

    /// The small picture of it: itself, its icon, its colour, or a sign.
    fn draw_tile(&self, p: &mut Painter, r: RectF, it: &ClipItem, radius: f32) {
        let theme = p.theme.clone();
        let thumb = self.thumbs.get(&it.id).filter(|_| !it.private);
        let colour = it.text.as_deref().filter(|_| !it.private && it.kind == ClipKind::Text).and_then(colour_of);
        match (thumb, colour) {
            (Some(b), _) if shows_itself(it) => {
                p.image(b, r, radius);
                p.round_rect_stroke(r, radius, 1.0, theme.line());
            }
            (Some(b), _) => {
                let s = if r.h > 60.0 { 64.0 } else { 34.0 };
                p.scaled_image(b, centred(r, s, s));
            }
            (None, Some(c)) => {
                p.round_rect(r, radius, c);
                p.round_rect_stroke(r, radius, 1.0, theme.line());
            }
            _ => {
                p.round_rect(r, radius, theme.track());
                p.icon(sign(it), r, (r.h * 0.4).min(22.0), theme.dim());
            }
        }
    }

    /// A closer look at what is chosen, and all that can be done with it.
    fn draw_closer(&self, p: &mut Painter, r: RectF, it: &ClipItem, hits: &mut Vec<HitRegion>) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let mut a = r.inset(12.0);
        let mut row = RectF { y: a.y + a.h - 36.0, h: 36.0, ..a };
        let mut more = vec![(GLYPH_COPY, ClipAction::CopyOnly(it.id))];
        match it.kind {
            _ if it.private => {}
            ClipKind::Image => more.extend([(GLYPH_EDIT, ClipAction::Edit(it.id)), (GLYPH_FOLDER, ClipAction::Reveal(it.id))]),
            ClipKind::Files if it.picture_among_files().is_some() => more.extend([(GLYPH_EDIT, ClipAction::Edit(it.id)), (GLYPH_FOLDER, ClipAction::Reveal(it.id))]),
            ClipKind::Files => more.push((GLYPH_FOLDER, ClipAction::Reveal(it.id))),
            ClipKind::Link => more.push((GLYPH_OPEN, ClipAction::OpenLink(it.id))),
            ClipKind::Text => {}
        }
        more.extend([(if it.pinned { GLYPH_PINNED } else { GLYPH_PIN }, ClipAction::Pin(it.id, !it.pinned)), (GLYPH_DELETE, ClipAction::Delete(it.id))]);
        for (glyph, act) in more.into_iter().rev() {
            row.w -= 36.0;
            let b = RectF { x: row.x + row.w + 2.0, y: row.y + 1.0, w: 34.0, h: 34.0 };
            parts::icon_button(p, b, glyph);
            // It isn't about the row of the list that happens to be beside it.
            p.call(b, called(&act), None);
            hits.push(HitRegion { rect: b, action: Action::Clip(act), drag: false });
        }
        row.w -= 6.0;
        parts::button(p, row, Kind::Primary, None, tr("Paste"));
        hits.push(HitRegion { rect: row, action: Action::Clip(ClipAction::Copy(it.id)), drag: false });
        a.h -= 46.0;

        let line = RectF { y: a.y + a.h - 18.0, h: 18.0, ..a };
        p.text(&facts(it, now_unix_ms()), line, &words(11.5, 400, theme.dim(), Align::Center));
        a.h -= 18.0;
        let named = it.private || it.code_from.is_some() || !matches!(it.kind, ClipKind::Text | ClipKind::Link);
        if named && a.h > 80.0 {
            p.text(&title(it), RectF { y: a.y + a.h - 22.0, h: 22.0, ..a }, &words(14.0, 600, theme.text, Align::Center));
            a.h -= 22.0;
        }
        a.h -= 8.0;
        self.draw_inside(p, a, it);
    }

    /// The thing itself.
    fn draw_inside(&self, p: &mut Painter, a: RectF, it: &ClipItem) {
        let theme = p.theme.clone();
        let text = it.text.as_deref().unwrap_or("").trim();
        let tile = |p: &mut Painter, r: RectF| {
            let s = r.h.min(96.0);
            self.draw_tile(p, centred(r, s, s), it, s * 0.23);
        };
        match it.kind {
            _ if it.private || it.code_from.is_some() => tile(p, a),
            _ if shows_itself(it) => self.draw_picture(p, a, it),
            ClipKind::Text => match colour_of(text) {
                Some(c) => {
                    p.round_rect(a, parts::ROW, c);
                    p.round_rect_stroke(a, parts::ROW, 1.0, theme.line());
                    p.text(text, a, &words(22.0, 600, theme.ink_on(c), Align::Center));
                }
                // A few words get the whole place.
                None if text.chars().count() <= FEW && text.lines().count() <= 3 => {
                    p.text(text, RectF { x: a.x + 12.0, w: a.w - 24.0, ..a }, &TextStyle { ellipsis: false, ..words(19.0, 400, theme.text, Align::Center) });
                }
                None => {
                    let t: String = text.replace('\t', "    ").chars().take(1600).collect();
                    let a = RectF { x: a.x + 3.0, y: a.y + 2.0, w: a.w - 6.0, h: a.h - 4.0 };
                    let st = TextStyle { ellipsis: false, ..words(13.0, 400, theme.text, Align::Left) };
                    // From the top down: what doesn't fit is cut off below, not at both ends.
                    if let Some(lines) = p.lines(&t, a.w, &st) {
                        p.push_clip(a);
                        p.draw_lines(&lines, a.x, a.y, theme.text);
                        p.pop_clip();
                        p.say(a, &t);
                    }
                }
            },
            ClipKind::Link => {
                let big = a.h > 170.0;
                let h = if big { 72.0 + 16.0 } else { 0.0 } + 24.0 + 4.0 + 50.0;
                let mut y = a.y + ((a.h - h) / 2.0).max(0.0);
                if big {
                    self.draw_tile(p, RectF { x: a.x + (a.w - 72.0) / 2.0, y, w: 72.0, h: 72.0 }, it, 20.0);
                    y += 88.0;
                }
                p.text(link_host(text), RectF { y, h: 24.0, ..a }, &words(17.0, 600, theme.text, Align::Center));
                let url: String = text.chars().take(140).collect();
                p.push_clip(a);
                p.text(&url, RectF { x: a.x + 12.0, y: y + 28.0, w: a.w - 24.0, h: 50.0 }, &TextStyle { ellipsis: false, ..words(12.5, 400, theme.accent, Align::Center) });
                p.pop_clip();
            }
            ClipKind::Files if it.files.len() > 1 => {
                let rows = (a.h / 30.0) as usize;
                for (i, f) in it.files.iter().take(rows).enumerate() {
                    let r = RectF { y: a.y + i as f32 * 30.0, h: 30.0, ..a };
                    let last = i + 1 == rows && it.files.len() > rows;
                    if !last {
                        p.icon(GLYPH_TEXT, RectF { w: 24.0, ..r }, 15.0, theme.dim());
                    }
                    let name = if last { trf("+{} more", &[&(it.files.len() - i)]) } else { file_name(f).to_string() };
                    p.text(&name, RectF { x: r.x + 33.0, w: r.w - 33.0, ..r }, &words(12.5, 400, if last { theme.dim() } else { theme.text }, Align::Left));
                }
            }
            ClipKind::Files | ClipKind::Image => tile(p, a),
        }
    }

    /// A picture as large as fits, but a small one is not blown up much.
    fn draw_picture(&self, p: &mut Painter, a: RectF, it: &ClipItem) {
        let theme = p.theme.clone();
        let large = self.large.as_ref().filter(|(id, _)| *id == it.id).map(|(_, b)| b);
        // The small one stands in until the large one is there.
        let Some(b) = large.or_else(|| self.thumbs.get(&it.id)) else {
            return p.icon(GLYPH_IMAGE, a, 34.0, theme.faint());
        };
        let px = unsafe { b.GetPixelSize() };
        let own = it.size.unwrap_or((px.width, px.height));
        let mut at = fitted(own, a);
        if at.w > own.0 as f32 * 2.0 {
            at = centred(a, own.0 as f32 * 2.0, own.1 as f32 * 2.0);
        }
        let q = parts::ROW.min(at.w.min(at.h) / 4.0);
        p.image(b, at, q);
        p.round_rect_stroke(at, q, 1.0, theme.line());
    }

    /// What just couldn't be done, over the list.
    fn draw_said(&self, p: &mut Painter, r: RectF, what: &str) {
        let theme = p.theme.clone();
        let st = words(12.0, 600, theme.ink_on(theme.text), Align::Center);
        let w = (p.text_width(what, &st).ceil() + 32.0).min(r.w);
        let b = centred(r, w, 30.0);
        p.round_rect(b, 15.0, theme.text.alpha(0.95));
        p.text(what, b, &st);
    }
}

/// What a button on the card is called.
fn called(a: &ClipAction) -> &'static str {
    match a {
        ClipAction::CopyOnly(_) => tr("Only copy"),
        ClipAction::OpenLink(_) => tr("Open link"),
        ClipAction::Reveal(_) => tr("Show in folder"),
        ClipAction::Edit(_) => tr("Draw on it"),
        ClipAction::Pin(_, on) => if *on { tr("Pin") } else { tr("Unpin") },
        _ => tr("Delete"),
    }
}

fn sort_name(s: Sort) -> &'static str {
    match s {
        Sort::All => tr("All"),
        Sort::Pictures => tr("Images"),
        Sort::Texts => tr("Text"),
        Sort::Files => tr("Files"),
    }
}

/// What can be done with the chosen row without going to the other side for it.
fn row_actions(p: &mut Painter, q: RectF, it: &ClipItem, hits: &mut Vec<HitRegion>) {
    let mut x = q.x + q.w - 10.0;
    // From the right, in the order they have beside the big button.
    for (glyph, act) in [(GLYPH_DELETE, ClipAction::Delete(it.id)), (if it.pinned { GLYPH_PINNED } else { GLYPH_PIN }, ClipAction::Pin(it.id, !it.pinned)), (GLYPH_COPY, ClipAction::CopyOnly(it.id))] {
        x -= 32.0;
        let b = RectF { x: x + 1.0, y: q.y + (q.h - 30.0) / 2.0, w: 30.0, h: 30.0 };
        parts::icon_button(p, b, glyph);
        hits.push(HitRegion { rect: b, action: Action::Clip(act), drag: false });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_kept_has_a_heading_and_so_has_the_rest() {
        let s = Shape { w: 400.0, n: 5, pins: 2, cols: 1 };
        assert_eq!(s.heads(), [(true, 0.0), (false, HEAD + 2.0 * ROW)]);
        assert_eq!((s.cell(0).y, s.cell(1).y, s.cell(2).y), (HEAD, HEAD + ROW, 2.0 * HEAD + 2.0 * ROW));
        assert_eq!(s.total(), 2.0 * HEAD + 5.0 * ROW);
        // With nothing to part, one heading or none.
        assert_eq!((Shape { pins: 5, ..s }.total(), Shape { pins: 0, ..s }.total()), (HEAD + 5.0 * ROW, 5.0 * ROW));
        assert_eq!(Shape { n: 0, pins: 0, ..s }.total(), 0.0);
    }

    #[test]
    fn pictures_stand_four_in_a_row_without_headings() {
        let s = Shape { w: 430.0, n: 9, pins: 2, cols: COLS };
        assert!(s.heads().is_empty());
        assert_eq!((s.cell(3).x + s.cell(3).w, s.cell(3).y, s.cell(4).x, s.cell(4).y), (430.0, 0.0, 0.0, CELL));
        assert_eq!((s.total(), s.page(300.0)), (3.0 * CELL, 8));
    }

    #[test]
    fn ages_are_said_in_words() {
        const MIN: i64 = 60_000;
        let of = |ms: i64| ago(1_000_000_000, 1_000_000_000 - ms);
        assert_eq!([of(5_000), of(3 * MIN), of(5 * 60 * MIN), of(30 * 60 * MIN), of(3 * 24 * 60 * MIN), of(-5)], ["now", "3 min ago", "5 h ago", "Yesterday", "3 days ago", "now"]);
    }

    #[test]
    fn titles_are_one_line_and_give_nothing_away() {
        let say = |t: &str| ClipItem { kind: classify_text(t), text: Some(t.into()), ..ClipItem::default() };
        assert_eq!(title(&say("\r\n   first words\nand more")), "first words");
        assert_eq!(title(&say("https://www.example.com/a/")), "example.com/a");
        let files = |n: usize| ClipItem { kind: ClipKind::Files, files: (0..n).map(|i| format!("D:\\Trip\\{i}.pdf")).collect(), ..ClipItem::default() };
        assert_eq!((title(&files(1)), title(&files(3)), about(&files(3))), ("0.pdf".into(), "0.pdf +2".into(), "Trip".into()));
        let secret = ClipItem { private: true, ..say("hunter2 is what it says") };
        assert!(!title(&secret).contains("hunter") && !facts(&secret, 0).contains("hunter"));
        assert_eq!((folder_of("C:\\a.txt"), folder_of("a.txt")), ("C:", ""));
    }
}
