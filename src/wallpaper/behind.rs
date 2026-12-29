//! The desktop's picture as it shows through glass that is made of it
//! (`[general] glass = "wallpaper"`): small, blurred and in lively colours, for
//! all screens at once. It is made on a thread, again only when the picture, the
//! screens or the colours are others, and let go of when nobody wants it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use super::desk::{self, Fit, Spread};
use crate::config::{Config, Rgba};
use crate::events::{AppEvent, EventSender};
use crate::layout::RectI;
use crate::log;
use crate::net;
use crate::render::image::decode_pixels;

/// How wide the widest screen is in it, and how large the files are read.
const WIDE: i32 = 240;
const READ_PX: u32 = 480;
/// The blur of the glass (px of it): three passes of this reach.
const BLUR: usize = 4;
/// As the live glass has it (`render::glass`).
const LIVELY: [f32; 2] = [1.35, 1.55];
/// Windows goes on telling of the old picture for a moment.
const AFTER_CHANGE: Duration = Duration::from_millis(1500);

/// Opaque BGRA pixels. Pixel (0, 0) is at `at` on the screens, and each of them
/// is `step` pixels large there.
#[derive(Clone, Debug, PartialEq)]
pub struct Small {
    pub w: usize,
    pub h: usize,
    pub px: Vec<u8>,
    pub at: (i32, i32),
    pub step: i32,
}

/// What it was made from: another one is made only when this has changed.
type From = (Vec<(Spread, Option<SystemTime>)>, Fit, Rgba, bool);

#[derive(Default)]
struct Kept {
    from: Option<From>,
    small: Option<Small>,
    /// Another for each time it is wanted or not: what was begun before is late.
    turn: u32,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept { from: None, small: None, turn: 0 });

fn kept() -> std::sync::MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|e| e.into_inner())
}

/// As last made.
pub fn small() -> Option<Small> {
    kept().small.clone()
}

/// Whether anything shows it, and if so looks whether it is still the desktop's.
/// `changed`: Windows has just said there is a new picture. The answer is
/// `AppEvent::WallpaperBehind`.
pub fn look(cfg: &Config, changed: bool, tx: &EventSender) {
    let theme = cfg.active_theme();
    let (on, dark) = (theme.wall, theme.is_dark());
    let turn = {
        let mut k = kept();
        if !on {
            if k.from.is_some() {
                *k = Kept { turn: k.turn.wrapping_add(1), ..Kept::default() };
            }
            return;
        }
        k.turn
    };
    // A test never looks at this PC's desktop.
    if cfg!(test) {
        return;
    }
    let tx = tx.clone();
    net::spawn("glass", move || {
        if changed {
            std::thread::sleep(AFTER_CHANGE);
        }
        let (all, fit, bare) = match desk::spread() {
            Ok(s) if !s.0.is_empty() => s,
            Ok(_) => return,
            Err(e) => return log::debug(&format!("the desktop's picture can't be asked for: {e}")),
        };
        let when = |p: &str| std::fs::metadata(Path::new(p)).and_then(|m| m.modified()).ok();
        let from: From = (all.iter().map(|s| (s.clone(), when(&s.path))).collect(), fit, bare, dark);
        if kept().from.as_ref() == Some(&from) {
            return;
        }
        let small = make(&all, fit, bare, LIVELY[usize::from(dark)], |path| decode_pixels(&std::fs::read(path).ok()?, READ_PX).ok());
        let mut k = kept();
        if k.turn != turn {
            return;
        }
        (k.from, k.small) = (Some(from), Some(small));
        drop(k);
        tx.send(AppEvent::WallpaperBehind);
    });
}

type Pixels = (u32, u32, Vec<u8>);

fn make(all: &[Spread], fit: Fit, bare: Rgba, lively: f32, read: impl Fn(&str) -> Option<Pixels>) -> Small {
    let edge = |f: fn(&RectI) -> i32| all.iter().map(move |s| f(&s.screen));
    let (left, top) = (edge(|r| r.left).min().unwrap_or(0), edge(|r| r.top).min().unwrap_or(0));
    let (right, bottom) = (edge(|r| r.right).max().unwrap_or(1), edge(|r| r.bottom).max().unwrap_or(1));
    let step = (edge(|r| r.width()).max().unwrap_or(1) / WIDE).max(1);
    let small = |v: i32| (v as f32 / step as f32).ceil() as usize;
    let (w, h) = (small(right - left).max(1), small(bottom - top).max(1));
    let mut px = [bare.2, bare.1, bare.0, 0xFF].repeat(w * h);
    let mut last: Option<(&str, Option<Pixels>)> = None;
    for s in all {
        // One picture on several screens is read once.
        if last.as_ref().is_none_or(|(p, _)| *p != s.path) {
            last = Some((&s.path, if s.path.is_empty() { None } else { read(&s.path) }));
        }
        let Some((_, Some((pw, ph, picture)))) = &last else { continue };
        let r = if fit == Fit::Span { RectI { left, top, right, bottom } } else { s.screen };
        let to = ((r.left - left) / step, (r.top - top) / step, small(r.width()), small(r.height()));
        let mut own = scaled((*pw as usize, *ph as usize, picture), (to.2, to.3), fit == Fit::Stretch);
        blur(&mut own, to.2, to.3);
        for y in 0..to.3 {
            let row = (to.1 as usize + y) * w + to.0 as usize;
            let n = to.2.min(w - to.0 as usize);
            if (to.1 as usize + y) < h {
                px[row * 4..(row + n) * 4].copy_from_slice(&own[y * to.2 * 4..(y * to.2 + n) * 4]);
            }
        }
        if fit == Fit::Span {
            break;
        }
    }
    saturate(&mut px, lively);
    Small { w, h, px, at: (left, top), step }
}

/// A picture as large as `to`: all of it (`stretch`), or its middle.
fn scaled((w, h, from): (usize, usize, &[u8]), to: (usize, usize), stretch: bool) -> Vec<u8> {
    let (sx, sy) = (w as f32 / to.0 as f32, h as f32 / to.1 as f32);
    let (sx, sy) = if stretch { (sx, sy) } else { (sx.min(sy), sx.min(sy)) };
    let (ox, oy) = ((w as f32 - to.0 as f32 * sx) / 2.0, (h as f32 - to.1 as f32 * sy) / 2.0);
    let at = |v: f32, most: usize| (v.max(0.0) as usize).min(most.saturating_sub(1));
    let mut out = Vec::with_capacity(to.0 * to.1 * 4);
    for y in 0..to.1 {
        for x in 0..to.0 {
            let i = (at(oy + (y as f32 + 0.5) * sy, h) * w + at(ox + (x as f32 + 0.5) * sx, w)) * 4;
            let p = from.get(i..i + 3).unwrap_or(&[0; 3]);
            out.extend([p[0], p[1], p[2], 0xFF]);
        }
    }
    out
}

/// Blurs it without looking beyond its edges: the next screen shows something
/// else.
fn blur(px: &mut [u8], w: usize, h: usize) {
    for _ in 0..3 {
        for y in 0..h {
            line(px, y * w, 1, w);
        }
        for x in 0..w {
            line(px, x, w, h);
        }
    }
}

/// Each of the `n` pixels from `first` on, `apart` from each other, becomes the
/// mean of its neighbours.
fn line(px: &mut [u8], first: usize, apart: usize, n: usize) {
    let was: Vec<[u32; 3]> = (0..n).map(|i| { let at = (first + i * apart) * 4; [px[at], px[at + 1], px[at + 2]].map(u32::from) }).collect();
    let at = |i: isize| was[i.clamp(0, n as isize - 1) as usize];
    let reach = BLUR as isize;
    let mut sum = [0u32; 3];
    (-reach..=reach).for_each(|i| (0..3).for_each(|c| sum[c] += at(i)[c]));
    let all = 2 * BLUR as u32 + 1;
    for i in 0..n {
        let to = (first + i * apart) * 4;
        for c in 0..3 {
            px[to + c] = ((sum[c] + all / 2) / all) as u8;
            sum[c] = sum[c] + at(i as isize + reach + 1)[c] - at(i as isize - reach)[c];
        }
    }
}

/// The blur washes colours out; this puts some life back.
fn saturate(px: &mut [u8], k: f32) {
    for p in px.chunks_exact_mut(4) {
        let grey = 0.114 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.299 * f32::from(p[2]);
        for c in &mut p[..3] {
            *c = (grey + (f32::from(*c) - grey) * k).clamp(0.0, 255.0).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(left: i32, top: i32, w: i32, h: i32, path: &str) -> Spread {
        Spread { screen: RectI { left, top, right: left + w, bottom: top + h }, path: path.into() }
    }

    fn plain(b: u8, g: u8, r: u8) -> Option<Pixels> {
        Some((8, 4, [b, g, r, 0xFF].repeat(32)))
    }

    fn at(s: &Small, x: usize, y: usize) -> [u8; 3] {
        let i = (y * s.w + x) * 4;
        [s.px[i], s.px[i + 1], s.px[i + 2]]
    }

    #[test]
    fn each_screen_has_its_own_picture_where_it_stands() {
        let grey = Rgba(9, 9, 9, 0xFF);
        // The second one at the left, and lower down.
        let all = [screen(0, 0, 1920, 1080, "a"), screen(-1280, 200, 1280, 720, "b")];
        let s = make(&all, Fit::Cover, grey, 1.0, |p| if p == "a" { plain(200, 100, 50) } else { plain(10, 20, 30) });
        assert_eq!((s.step, s.at, s.w, s.h), (8, (-1280, 0), 400, 135));
        assert_eq!((at(&s, 300, 60), at(&s, 100, 60)), ([200, 100, 50], [10, 20, 30]));
        assert_eq!((at(&s, 160, 60), at(&s, 159, 60)), ([200, 100, 50], [10, 20, 30]), "nothing runs over into the other");
        assert_eq!(at(&s, 20, 5), [9, 9, 9], "no screen is there");
        assert_eq!(s.px.len(), s.w * s.h * 4);
        assert!(s.px.chunks(4).all(|p| p[3] == 0xFF));
    }

    #[test]
    fn a_picture_over_all_screens_is_read_once_and_a_missing_one_leaves_the_colour() {
        let reads = std::cell::Cell::new(0);
        let all = [screen(0, 0, 1920, 1080, "a"), screen(1920, 0, 1920, 1080, "a")];
        let read = |_: &str| {
            reads.set(reads.get() + 1);
            // Dark at the left, light at the right.
            Some((16u32, 2u32, (0..32).flat_map(|i| [if i % 16 < 8 { 20u8 } else { 220 }; 4]).collect()))
        };
        let s = make(&all, Fit::Span, Rgba(0, 0, 0, 0xFF), 1.0, read);
        assert_eq!((reads.get(), at(&s, 20, 60)[0], at(&s, 460, 60)[0]), (1, 20, 220));
        let gone = make(&all, Fit::Cover, Rgba(1, 2, 3, 0xFF), 1.0, |_| None);
        assert!(gone.px.chunks(4).all(|p| p == [3, 2, 1, 0xFF]));
        assert_eq!(make(&[], Fit::Cover, Rgba(0, 0, 0, 0xFF), 1.0, |_| None).px.len(), 4, "no screens: nothing falls over");
    }

    #[test]
    fn the_blur_evens_out_and_the_colours_come_back() {
        let mut px: Vec<u8> = (0..40 * 4).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 0xFF] } else { [200, 200, 200, 0xFF] }).collect();
        blur(&mut px, 40, 4);
        // Its edges go on as they are: there it stays nearer to them.
        let row: Vec<u8> = px.chunks(4).take(40).map(|p| p[0]).collect();
        assert!(row[14..26].iter().all(|v| v.abs_diff(100) < 12) && row[0] < 90 && row[39] > 110, "{row:?}");
        let mut one = vec![100, 100, 140, 0xFF];
        saturate(&mut one, 1.5);
        assert!(one[2] > 150 && one[0] < 100);
        let mut grey = vec![90, 90, 90, 0xFF];
        saturate(&mut grey, 1.55);
        assert_eq!(grey, [90, 90, 90, 0xFF]);
    }

    #[test]
    fn a_picture_covers_its_screen_from_the_middle() {
        // Wide, with a mark in its middle column.
        let from: Vec<u8> = (0..9 * 3).flat_map(|i| [if i % 9 == 4 { 255u8 } else { 0 }; 4]).collect();
        let s = scaled((9, 3, &from), (3, 3), false);
        assert_eq!((0..3).map(|x| s[x * 4]).collect::<Vec<_>>(), [0, 255, 0]);
        assert_eq!(scaled((9, 3, &from), (3, 3), true).len(), 36);
    }
}
