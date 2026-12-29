//! What is drawn on a picture: one mark after the other, and taking them back
//! (pure; `board` shows it). Everything is counted in the picture's own pixels,
//! so it looks the same on the screen and in the file.

use crate::config::Rgba;
use crate::layout::RectF;

pub type Point = (f32, f32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Pen,
    Arrow,
    Frame,
    /// What is under it can't be read any more.
    Blur,
    Words,
}

impl Tool {
    pub const ALL: [Tool; 5] = [Tool::Pen, Tool::Arrow, Tool::Frame, Tool::Blur, Tool::Words];
}

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Line { points: Vec<Point>, width: f32, colour: Rgba },
    Arrow { from: Point, to: Point, width: f32, colour: Rgba },
    Frame { rect: RectF, width: f32, colour: Rgba },
    Blur { rect: RectF },
    /// `at`: the upper left corner of the first letter.
    Words { at: Point, text: String, size: f32, colour: Rgba },
}

/// How thick lines are, and how large letters, on a picture of usual size.
pub const WIDTHS: [f32; 3] = [3.0, 6.0, 11.0];
const LETTERS: [f32; 3] = [18.0, 28.0, 44.0];
/// That picture's longer side (px); on others all grows and shrinks with it.
const USUAL: f32 = 1400.0;
/// A step of the pen shorter than this says nothing.
const STEP: f32 = 2.0;
/// Something dragged out smaller than this was a click.
const LEAST: f32 = 4.0;
/// The longest text, in characters.
const MOST_WORDS: usize = 200;

pub struct Sketch {
    size: (f32, f32),
    marks: Vec<Mark>,
    /// Those taken back, the last one last.
    back: Vec<Mark>,
    /// Being drawn, and where it began.
    going: Option<(Mark, Point)>,
    /// Something was drawn since it was last saved or copied.
    unsaved: bool,
}

impl Sketch {
    pub fn new(w: u32, h: u32) -> Sketch {
        Sketch { size: (w as f32, h as f32), marks: Vec::new(), back: Vec::new(), going: None, unsaved: false }
    }

    /// How much larger than usual the picture is.
    pub fn unit(&self) -> f32 {
        (self.size.0.max(self.size.1) / USUAL).clamp(0.4, 6.0)
    }

    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    pub fn going(&self) -> Option<&Mark> {
        self.going.as_ref().map(|(m, _)| m)
    }

    pub fn is_writing(&self) -> bool {
        matches!(self.going, Some((Mark::Words { .. }, _)))
    }

    pub fn can_undo(&self) -> bool {
        self.going.is_some() || !self.marks.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn unsaved(&self) -> bool {
        self.unsaved || self.going.is_some()
    }

    pub fn saved(&mut self) {
        self.unsaved = false;
    }

    /// It wasn't, after all.
    pub fn not_saved(&mut self) {
        self.unsaved = !self.marks.is_empty();
    }

    fn inside(&self, (x, y): Point) -> Point {
        (x.clamp(0.0, self.size.0), y.clamp(0.0, self.size.1))
    }

    /// The button went down at `at`; `size`: which of the three.
    pub fn begin(&mut self, tool: Tool, at: Point, size: usize, colour: Rgba) {
        self.finish();
        let (at, i) = (self.inside(at), size.min(WIDTHS.len() - 1));
        let width = WIDTHS[i] * self.unit();
        let none = RectF { x: at.0, y: at.1, w: 0.0, h: 0.0 };
        let mark = match tool {
            Tool::Pen => Mark::Line { points: vec![at], width, colour },
            Tool::Arrow => Mark::Arrow { from: at, to: at, width, colour },
            Tool::Frame => Mark::Frame { rect: none, width, colour },
            Tool::Blur => Mark::Blur { rect: none },
            Tool::Words => {
                let size = LETTERS[i] * self.unit();
                // The pointer is where the middle of the line will be.
                Mark::Words { at: (at.0, (at.1 - size * 0.7).max(0.0)), text: String::new(), size, colour }
            }
        };
        self.going = Some((mark, at));
    }

    /// It is still down, at `at` now. `even`: Shift is, too: as wide as high, or
    /// straight on.
    pub fn go_on(&mut self, at: Point, even: bool) {
        let at = self.inside(at);
        let Some((mark, from)) = &mut self.going else { return };
        match mark {
            Mark::Line { points, .. } => {
                if points.last().is_none_or(|l| apart(*l, at) >= STEP) {
                    points.push(at);
                }
            }
            Mark::Arrow { to, .. } => *to = if even { straight(*from, at) } else { at },
            Mark::Frame { rect, .. } | Mark::Blur { rect } => *rect = between(*from, at, even),
            Mark::Words { .. } => {}
        }
    }

    /// The button is up. A text goes on until it is finished.
    pub fn end(&mut self) {
        if !self.is_writing() {
            self.finish();
        }
    }

    /// What is being drawn is done; false when that is nothing.
    pub fn finish(&mut self) -> bool {
        let Some((mark, _)) = self.going.take() else { return false };
        let mark = match mark {
            Mark::Line { points, width, colour } => Mark::Line { points: smooth(points), width, colour },
            other => other,
        };
        let real = match &mark {
            // A click of the pen is a dot.
            Mark::Line { .. } => true,
            Mark::Arrow { from, to, .. } => apart(*from, *to) >= LEAST,
            Mark::Frame { rect, .. } | Mark::Blur { rect } => rect.w >= LEAST && rect.h >= LEAST,
            Mark::Words { text, .. } => !text.trim().is_empty(),
        };
        if real {
            self.marks.push(mark);
            self.back.clear();
            self.unsaved = true;
        }
        real
    }

    /// Never mind what is being drawn; false when nothing is.
    pub fn drop_going(&mut self) -> bool {
        self.going.take().is_some()
    }

    /// A letter for the text being written; false when there is none.
    pub fn write(&mut self, c: char) -> bool {
        let Some((Mark::Words { text, .. }, _)) = &mut self.going else { return false };
        match c {
            '\u{8}' => {
                text.pop();
            }
            // Ctrl+Backspace.
            '\u{7f}' => {
                let words = text.trim_end();
                let last = words.char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
                text.truncate(last);
            }
            c if c.is_control() => return false,
            c if text.chars().count() < MOST_WORDS => text.push(c),
            _ => {}
        }
        true
    }

    /// Takes the last mark back; false when there is none.
    pub fn undo(&mut self) -> bool {
        if self.drop_going() {
            return true;
        }
        let Some(m) = self.marks.pop() else { return false };
        self.back.push(m);
        self.unsaved = !self.marks.is_empty();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(m) = self.back.pop() else { return false };
        self.finish();
        self.marks.push(m);
        self.unsaved = true;
        true
    }
}

fn apart(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn between(a: Point, b: Point, even: bool) -> RectF {
    let (mut w, mut h) = ((b.0 - a.0).abs(), (b.1 - a.1).abs());
    if even {
        let side = w.min(h);
        (w, h) = (side, side);
    }
    RectF { x: if b.0 < a.0 { a.0 - w } else { a.0 }, y: if b.1 < a.1 { a.1 - h } else { a.1 }, w, h }
}

/// `to`, turned to the nearest eighth of a circle around `from`.
fn straight(from: Point, to: Point) -> Point {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let part = std::f32::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / part).round() * part;
    let far = dx.hypot(dy);
    (from.0 + far * angle.cos(), from.1 + far * angle.sin())
}

/// The corners of a line drawn by hand, cut twice: a mouse goes in whole pixels.
fn smooth(points: Vec<Point>) -> Vec<Point> {
    if points.len() < 3 {
        return points;
    }
    let mut now = points;
    for _ in 0..2 {
        let part = |a: Point, b: Point, t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let (first, last) = (now[0], now[now.len() - 1]);
        let cut = now.windows(2).flat_map(|w| [part(w[0], w[1], 0.25), part(w[0], w[1], 0.75)]);
        now = std::iter::once(first).chain(cut).chain(std::iter::once(last)).collect();
    }
    now
}

/// An arrow: its shaft, and the three corners of its head.
pub fn arrow(from: Point, to: Point, width: f32) -> ([Point; 2], [Point; 3]) {
    let long = apart(from, to).max(0.001);
    let (dx, dy) = ((to.0 - from.0) / long, (to.1 - from.1) / long);
    // A short one is mostly head.
    let head = (width * 4.0).min(long * 0.7);
    let half = head * 0.55;
    let foot = (to.0 - dx * head, to.1 - dy * head);
    // The shaft ends inside the head, not at its tip.
    let into = (to.0 - dx * head * 0.8, to.1 - dy * head * 0.8);
    ([from, into], [to, (foot.0 - dy * half, foot.1 + dx * half), (foot.0 + dy * half, foot.1 - dx * half)])
}

/// How many pixels become one where a picture is blurred: letters of any usual
/// size are gone.
pub fn grain(rect: RectF, unit: f32) -> f32 {
    (14.0 * unit).max(10.0).min((rect.w.min(rect.h) / 2.0).max(1.0)).max(6.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Rgba = Rgba(0xFF, 0, 0, 0xFF);

    fn drawn(s: &mut Sketch, tool: Tool, from: Point, to: Point) {
        s.begin(tool, from, 1, RED);
        s.go_on(to, false);
        s.end();
    }

    #[test]
    fn marks_come_one_after_the_other_and_can_be_taken_back() {
        let mut s = Sketch::new(1400, 800);
        assert!(!s.can_undo() && !s.unsaved());
        drawn(&mut s, Tool::Arrow, (10.0, 10.0), (100.0, 10.0));
        drawn(&mut s, Tool::Frame, (200.0, 200.0), (100.0, 50.0));
        assert!(matches!(s.marks()[1], Mark::Frame { rect: RectF { x: 100.0, y: 50.0, w: 100.0, h: 150.0 }, .. }), "from any corner");
        assert!(s.undo() && s.marks().len() == 1 && s.can_redo());
        assert!(s.redo() && s.marks().len() == 2 && !s.can_redo());
        s.undo();
        drawn(&mut s, Tool::Blur, (0.0, 0.0), (50.0, 50.0));
        assert!(!s.redo(), "something new was drawn since");
        while s.undo() {}
        assert!(!s.unsaved(), "as it was");
    }

    #[test]
    fn what_is_drawn_while_the_rest_is_saved_is_still_unsaved() {
        let mut s = Sketch::new(1400, 800);
        drawn(&mut s, Tool::Arrow, (10.0, 10.0), (100.0, 10.0));
        s.saved();
        assert!(!s.unsaved());
        drawn(&mut s, Tool::Arrow, (10.0, 50.0), (100.0, 50.0));
        assert!(s.unsaved());
        s.saved();
        s.not_saved();
        assert!(s.unsaved(), "the disk was full, say");
        while s.undo() {}
        s.not_saved();
        assert!(!s.unsaved(), "there is nothing to save");
    }

    #[test]
    fn a_click_draws_nothing_but_a_dot_of_the_pen() {
        let mut s = Sketch::new(1400, 800);
        for t in [Tool::Arrow, Tool::Frame, Tool::Blur, Tool::Words] {
            drawn(&mut s, t, (10.0, 10.0), (11.0, 11.0));
            s.finish();
            assert!(s.marks().is_empty(), "{t:?}");
        }
        drawn(&mut s, Tool::Pen, (10.0, 10.0), (10.0, 10.0));
        assert_eq!(s.marks().len(), 1);
    }

    #[test]
    fn nothing_is_drawn_beside_the_picture() {
        let mut s = Sketch::new(100, 80);
        drawn(&mut s, Tool::Blur, (50.0, 40.0), (900.0, -30.0));
        assert_eq!(s.marks()[0], Mark::Blur { rect: RectF { x: 50.0, y: 0.0, w: 50.0, h: 40.0 } });
    }

    #[test]
    fn a_text_goes_on_until_it_is_finished() {
        let mut s = Sketch::new(1400, 800);
        s.begin(Tool::Words, (10.0, 100.0), 0, RED);
        s.end();
        assert!(s.is_writing());
        for c in "Xem đây".chars() {
            assert!(s.write(c));
        }
        s.write('\u{7f}');
        s.write('n');
        s.write('\u{8}');
        assert!(!s.write('\r'), "for whoever asks: it finishes the text");
        // Another click finishes it too.
        s.begin(Tool::Pen, (0.0, 0.0), 0, RED);
        assert!(matches!(&s.marks()[0], Mark::Words { text, .. } if text == "Xem "));
        assert!(!s.write('x') && s.drop_going());
    }

    #[test]
    fn with_shift_it_is_even() {
        let mut s = Sketch::new(1400, 800);
        s.begin(Tool::Frame, (100.0, 100.0), 0, RED);
        s.go_on((40.0, 70.0), true);
        assert!(matches!(s.going(), Some(Mark::Frame { rect: RectF { x: 70.0, y: 70.0, w: 30.0, h: 30.0 }, .. })));
        s.begin(Tool::Arrow, (100.0, 100.0), 0, RED);
        s.go_on((200.0, 108.0), true);
        assert!(matches!(s.going(), Some(Mark::Arrow { to, .. }) if (to.1 - 100.0).abs() < 0.01 && to.0 > 200.0));
    }

    #[test]
    fn a_line_keeps_its_ends_and_loses_its_corners() {
        let l = smooth(vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)]);
        assert_eq!((l[0], l[l.len() - 1]), ((0.0, 0.0), (10.0, 10.0)));
        assert!(!l.contains(&(10.0, 0.0)) && l.len() > 6);
        assert_eq!(smooth(vec![(1.0, 1.0)]), [(1.0, 1.0)]);
    }

    #[test]
    fn an_arrow_points_at_its_end_and_a_short_one_is_mostly_head() {
        let (shaft, head) = arrow((0.0, 0.0), (100.0, 0.0), 5.0);
        assert_eq!((shaft[0], head[0]), ((0.0, 0.0), (100.0, 0.0)));
        assert_eq!((head[1].0, head[2].0, head[1].1), (80.0, 80.0, 11.0));
        assert!(shaft[1].0 > 80.0 && shaft[1].0 < 100.0);
        let (_, short) = arrow((0.0, 0.0), (0.0, 10.0), 5.0);
        assert!((short[1].1 - 3.0).abs() < 0.01);
    }

    #[test]
    fn marks_grow_with_the_picture() {
        assert!(Sketch::new(3840, 2160).unit() > 2.5 && Sketch::new(200, 100).unit() == 0.4);
        let r = |w, h| RectF { x: 0.0, y: 0.0, w, h };
        assert_eq!((grain(r(400.0, 200.0), 1.0), grain(r(30.0, 16.0), 1.0), grain(r(4.0, 4.0), 1.0)), (14.0, 8.0, 6.0));
    }
}
