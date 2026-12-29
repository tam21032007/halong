//! What was copied last, as a list on Home, with the files that lie on the shelf
//! above it. A click does what it does in the tabs these come from, and held and
//! moved a row is dragged out.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::*;
use crate::shelf::panel::ShelfAction;
use crate::ui::parts;

pub(super) const ROW: f32 = 46.0;
const PICTURE: f32 = 34.0;
const CROSS: f32 = 28.0;
/// The line under the last row.
const FOOT: f32 = 34.0;
const AGE_W: f32 = 58.0;
const GLYPH_SHELF: char = '\u{E7B8}';
const GLYPH_REMOVE: char = '\u{E711}';

/// The list as Home shows it.
#[derive(Default)]
pub(super) struct AtHomeList {
    pub open: bool,
    pub scroll: f32,
    pub pointed: crate::ui::pointed::Pointed,
}

/// One row: what it is, what kind of thing, and how it is drawn.
struct Line<'a> {
    title: String,
    sub: String,
    glyph: char,
    picture: Option<&'a ID2D1Bitmap1>,
    colour: Option<Rgba>,
    pinned: bool,
    age: String,
    click: Action,
    away: Action,
}

/// The first words of a text, on one line.
fn one_line(text: &str) -> String {
    let words = text.split_whitespace();
    let mut out = String::new();
    for w in words {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
        if out.len() > 160 {
            break;
        }
    }
    out
}

impl ClipPanel {
    /// With something made up in it.
    #[cfg(test)]
    pub fn for_picture(vi: bool) -> Self {
        let now = now_unix_ms();
        let ago = |id: u64, minutes: i64, i: ClipItem| ClipItem { id, at_ms: now - minutes * 60_000, ..i };
        let text = |t: &str| ClipItem { kind: ClipKind::Text, text: Some(t.into()), ..ClipItem::default() };
        let mut c = ClipPanel::kept_in(crate::kept::test_file("clips-for-home"));
        c.store.items = vec![
            ago(5, 0, text(if vi { "Hẹn gặp ở quán cà phê gần ga lúc ba giờ nhé" } else { "See you at the café by the station at three" })),
            ago(4, 4, ClipItem { kind: ClipKind::Link, text: Some("https://en.wikipedia.org/wiki/Lighthouse".into()), pinned: true, ..ClipItem::default() }),
            ago(3, 12, ClipItem { kind: ClipKind::Image, shot: true, size: Some((1920, 1080)), image_file: Some("a.png".into()), ..ClipItem::default() }),
            ago(2, 70, text("#E27D5F")),
            ago(1, 300, ClipItem { kind: ClipKind::Files, files: vec!["C:\\Trip\\tickets.pdf".into(), "C:\\Trip\\map.pdf".into()], ..ClipItem::default() }),
        ];
        c.home.open = true;
        c
    }

    fn line(&self, i: &ClipItem, now: i64) -> Line<'_> {
        let words = one_line(i.text.as_deref().unwrap_or(""));
        let files = i.files.first().map(|f| file_name(f).to_string()).unwrap_or_default();
        let (title, sub, glyph) = match i.kind {
            _ if i.private => ("\u{2022}".repeat(8), String::new(), GLYPH_LOCK),
            _ if i.code_from.is_some() => (crate::popups::spaced(&words), i.code_from.clone().unwrap_or_default(), GLYPH_CODE),
            ClipKind::Image => (if i.shot { tr("Screenshot") } else { tr("Picture") }.to_string(), i.size.map(|(w, h)| format!("{w} × {h}")).unwrap_or_default(), GLYPH_IMAGE),
            ClipKind::Files if i.files.len() > 1 => (files, trf("+{} more", &[&(i.files.len() - 1)]), GLYPH_FILES),
            ClipKind::Files => (files, String::new(), GLYPH_FILES),
            ClipKind::Link => (words.clone(), if i.private { String::new() } else { link_host(&words).to_string() }, GLYPH_LINK),
            ClipKind::Text => (words.clone(), String::new(), GLYPH_TEXT),
        };
        Line {
            colour: (!i.private && i.kind == ClipKind::Text).then(|| colour_of(&words)).flatten(),
            picture: self.thumbs.get(&i.id).filter(|_| !i.private),
            title,
            sub,
            glyph,
            pinned: i.pinned,
            age: relative_time(now, i.at_ms),
            click: Action::Clip(ClipAction::Copy(i.id)),
            away: Action::Clip(ClipAction::Delete(i.id)),
        }
    }

    pub(super) fn draw_home_list(&mut self, p: &mut Painter, list: RectF, hits: &mut Vec<HitRegion>) {
        self.list();
        let files = crate::shelf::lying();
        self.home.pointed.begin();
        let rows = files.len() + self.shown.len();
        if rows == 0 {
            return crate::home::empty(p, list, GLYPH_EMPTY, tr("Nothing here yet"), tr("What you copy waits here for you"));
        }
        let all = rows as f32 * ROW + FOOT;
        self.home.scroll = clamp_scroll(self.home.scroll, all, list.h);
        crate::ui::scroll::report(list, self.home.scroll, all, false, ROW);
        let now = now_unix_ms();
        // Only what is in sight is drawn, and asked for its picture.
        let from = (self.home.scroll / ROW) as usize;
        let to = (from + (list.h / ROW) as usize + 2).min(rows);
        for i in from.max(files.len())..to {
            self.ask_picture(self.shown[i - files.len()], false);
        }
        let mut home = std::mem::take(&mut self.home);
        p.push_clip(list);
        for i in from..to {
            let r = RectF { y: list.y + i as f32 * ROW - home.scroll, h: ROW, ..list };
            let top = r.y.max(list.y);
            let seen = RectF { y: top, h: ((r.y + r.h).min(list.y + list.h) - top).max(0.0), ..r };
            let on = home.pointed.row(seen);
            let line = match files.get(i) {
                Some(path) => Line {
                    title: file_name(path).to_string(),
                    sub: tr("File shelf").to_string(),
                    glyph: GLYPH_SHELF,
                    picture: None,
                    colour: None,
                    pinned: false,
                    age: String::new(),
                    click: Action::Shelf(ShelfAction::Show(path.clone())),
                    away: Action::Shelf(ShelfAction::Remove(path.clone())),
                },
                None => {
                    let Some(item) = self.get(self.shown[i - files.len()]) else { continue };
                    self.line(item, now)
                }
            };
            draw_line(p, r, seen, on, line, hits);
        }
        let y = list.y + rows as f32 * ROW - home.scroll + 3.0;
        if y < list.y + list.h - 4.0 {
            let label = tr("Show everything");
            let w = parts::button_width(p, None, label);
            let b = RectF { x: list.x + (list.w - w) / 2.0, y, w, h: 28.0 };
            parts::button(p, b, parts::Kind::Quiet, None, label);
            hits.push(HitRegion { rect: RectF { h: b.h.min(list.y + list.h - y), ..b }, action: Action::SelectTab(PanelId::Clipboard), drag: false });
        }
        p.pop_clip();
        self.home = home;
    }
}

fn draw_line(p: &mut Painter, r: RectF, seen: RectF, on: bool, l: Line, hits: &mut Vec<HitRegion>) {
    let (text, dim, faint, accent) = (p.theme.text, p.theme.dim(), p.theme.faint(), p.theme.accent);
    p.light_as(RectF { y: r.y + 1.0, h: r.h - 2.0, ..r }, parts::ROW);
    let tile = RectF { x: r.x + 6.0, y: r.y + (r.h - PICTURE) / 2.0, w: PICTURE, h: PICTURE };
    match (l.picture, l.colour) {
        (Some(b), _) => p.image(b, tile, 9.0),
        (None, Some(c)) => {
            p.round_rect(tile, 9.0, c);
            p.round_rect_stroke(tile, 9.0, 1.0, p.theme.line());
        }
        (None, None) => {
            p.round_rect(tile, 9.0, p.theme.track());
            p.icon(l.glyph, tile, 15.0, dim);
        }
    }
    let cross = RectF { x: r.x + r.w - CROSS - 4.0, y: r.y + (r.h - CROSS) / 2.0, w: CROSS, h: CROSS };
    let mut end = cross.x - 4.0;
    if on {
        parts::icon_button(p, cross, GLYPH_REMOVE);
    }
    if l.pinned {
        end -= 16.0;
        p.icon(GLYPH_PINNED, RectF { x: end, w: 16.0, ..r }, 12.0, accent);
    }
    if !l.age.is_empty() {
        let st = TextStyle { size: 11.5, color: faint, align: Align::Right, ..TextStyle::default() };
        let w = (p.text_width(&l.age, &st).ceil() + 2.0).min(AGE_W);
        end -= w + 2.0;
        p.text(&l.age, RectF { x: end, w, ..r }, &st);
    }
    let x = tile.x + tile.w + 10.0;
    let words = RectF { x, w: (end - 8.0 - x).max(0.0), ..r };
    if l.sub.is_empty() {
        p.text(&l.title, words, &TextStyle { size: 13.0, color: text, ..TextStyle::default() });
    } else {
        p.text(&l.title, RectF { y: r.y + 5.0, h: 20.0, ..words }, &TextStyle { size: 13.0, weight: 600, color: text, ..TextStyle::default() });
        p.text(&l.sub, RectF { y: r.y + 24.0, h: 16.0, ..words }, &TextStyle { size: 11.5, color: dim, ..TextStyle::default() });
    }
    hits.push(HitRegion { rect: RectF { w: cross.x - r.x, ..seen }, action: l.click, drag: false });
    hits.push(HitRegion { rect: RectF { x: cross.x, w: r.x + r.w - cross.x, ..seen }, action: l.away, drag: false });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_one_line_on_home_and_never_a_whole_book() {
        assert_eq!(one_line("  Dear\n  Ada,\t\nhello "), "Dear Ada, hello");
        assert!(one_line(&"word ".repeat(9000)).len() < 200);
    }
}
