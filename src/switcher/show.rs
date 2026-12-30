//! The window Alt+Tab is seen in: puts there what `scene` says. The cards, the
//! light and the dark are the compositor's (`render::cards`), the live pictures
//! are Windows' (DWM thumbnails), which draws them over all that.
//!
//! A picture is put on whole pixels, as Windows wants it. Its card moves by the
//! same bit, so the two are one piece also where they go slowly.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use smooth_motion::Motion;
use windows::Win32::Foundation::{COLORREF, HWND, RECT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_TOPMOST, LWA_ALPHA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetLayeredWindowAttributes, SetWindowPos, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{Result, w};

use super::carousel::Way;
use super::face::{self, Stock, Face, Look, Nothing, Tools, Words};
use super::scene::{Scene, Seen, Window};
use super::{CLASS, Listed, places};
use crate::config::{Rgba, Theme};
use crate::events::WM_APP_FRAME;
use crate::layout::{RectF, RectI};
use crate::log;
use crate::monitors::MonitorInfo;
use crate::render::cards::{Cards, Lamp};
use crate::render::device::RenderDevice;
use crate::render::spring::Move;
use crate::taskbar::peek::Thumb;
use crate::taskbar::winwatch;
use crate::ui::glide::Frames;
use crate::ui::painter::TextCache;

/// A picture smaller than this (px) is of a minimised window's title only.
const LEAST_PICTURE: f32 = 170.0;
/// A card once drawn stays until this many are: who goes back and forth, or
/// round and round, has them drawn once.
const MOST_FACES: usize = 16;
/// A frame that took longer than this counts as this long: after a stall it
/// goes on from where it was.
const LONGEST_FRAME: Duration = Duration::from_millis(50);

/// The time everything moves by: Windows' own, without the stalls.
#[derive(Debug, Default)]
struct Clock {
    lost: Duration,
    last: Option<Instant>,
}

impl Clock {
    fn read(&self, real: Instant) -> Instant {
        real.checked_sub(self.lost).unwrap_or(real)
    }

    /// Another frame, at `real`.
    fn beat(&mut self, real: Instant) {
        if let Some(last) = self.last.replace(real) {
            self.lost += real.saturating_duration_since(last).saturating_sub(LONGEST_FRAME);
        }
    }
}

/// A window's live picture, and what Windows was told of it last.
struct Picture {
    thumb: Thumb,
    last: Option<(RECT, u8)>,
}

impl Picture {
    fn of(thumb: Thumb) -> Picture {
        Picture { thumb, last: None }
    }

    /// At `r` (px of the window), and so much of it.
    fn put(&mut self, r: RECT, shows: f32) -> Result<()> {
        let now = Some((r, (shows.clamp(0.0, 1.0) * 255.0).round() as u8)).filter(|(_, a)| *a > 0);
        if now != self.last {
            match now {
                Some((r, a)) => self.thumb.place(r, a)?,
                None => self.thumb.hide()?,
            }
            self.last = now;
        }
        Ok(())
    }
}

/// One window.
pub struct Item {
    pub hwnd: isize,
    title: String,
    pub icon: String,
    /// It, and the same once more over all others, for the flight home.
    thumb: Option<Picture>,
    over: Option<Picture>,
    /// Its picture's own size (px).
    pub size: (f32, f32),
    /// Its card, once it was in sight, and whether that shows now.
    face: Option<Face>,
    shown: bool,
    /// Its app's colour.
    own: Rgba,
    /// What both were before its icon was read, and how far that is over.
    before: Option<(Face, Rgba, Way)>,
}

impl Item {
    fn colour(&self, now: Instant) -> Rgba {
        match &self.before {
            Some((_, was, over)) => {
                let over = over.value(now).clamp(0.0, 1.0);
                face::mixed(&[(*was, 1.0 - over), (self.own, over)])
            }
            None => self.own,
        }
    }

    /// Its pictures, where `c` says; `corner`: of the screen, in the window.
    fn put_pictures(&mut self, c: Option<&Seen>, r: RECT) -> Result<()> {
        let (shows, over) = c.map_or((0.0, 0.0), |c| (c.shows, c.over));
        if let Some(second) = &mut self.over {
            second.put(r, over)?;
            return self.thumb.as_mut().map_or(Ok(()), |t| t.put(r, shows));
        }
        self.thumb.as_mut().map_or(Ok(()), |t| t.put(r, 1.0 - (1.0 - shows) * (1.0 - over)))
    }
}

/// The windows as they show.
pub struct Show {
    pub hwnd: HWND,
    /// Dropped before the window they are on.
    pub items: Vec<Item>,
    words: Option<Words>,
    nothing: Option<Nothing>,
    /// The light behind the chosen card, and behind the next as it goes over.
    lamps: Vec<Lamp>,
    /// What all cards share.
    stock: Stock,
    cards: Cards,
    /// With surfaces of its own: they go with it.
    dev: RenderDevice,
    pub monitor: MonitorInfo,
    /// The screen's corner in the window (px): that can be over others too.
    corner: (i32, i32),
    frames: Option<Frames>,
    clock: Clock,
    /// The window whose card is in front of the others.
    nearest: Option<usize>,
}

impl Drop for Show {
    fn drop(&mut self) {
        self.frames = None;
        (self.words, self.nothing) = (None, None);
        self.lamps.clear();
        self.items.clear();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn scaled(r: RectF, k: f32) -> RectF {
    RectF { x: r.x * k, y: r.y * k, w: r.w * k, h: r.h * k }
}

/// `r` (DIP) on whole pixels.
fn whole(r: RectF, k: f32) -> RECT {
    RECT { left: (r.x * k).round() as i32, top: (r.y * k).round() as i32, right: ((r.x + r.w) * k).round() as i32, bottom: ((r.y + r.h) * k).round() as i32 }
}

/// Where the corner of the card of `c` goes (px), so that it stays one piece
/// with its picture, which is on whole pixels; at rest it is on such itself.
fn corner(c: &Seen, k: f32, pictured: bool, still: bool) -> (f32, f32) {
    let at = (c.card.rect.x * k, c.card.rect.y * k);
    if still {
        return (at.0.round(), at.1.round());
    }
    if !pictured {
        return at;
    }
    let r = whole(c.picture, k);
    (at.0 + r.left as f32 - c.picture.x * k, at.1 + r.top as f32 - c.picture.y * k)
}

impl Show {
    pub fn new(dev: &RenderDevice, theme: &Theme, monitor: MonitorInfo, list: &[Listed]) -> Result<Show> {
        let own = monitor.rect;
        let r = places::stage(own, &list.iter().map(|l| l.hwnd).collect::<Vec<_>>());
        // Layered, so that clicks can go through it at the end.
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED;
        let hwnd = unsafe { CreateWindowExW(ex, CLASS, w!("Halong Alt+Tab"), WS_POPUP, r.left, r.top, r.width(), r.height(), None, None, Some(GetModuleHandleW(None)?.into()), None)? };
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        let dev = dev.apart();
        let corner = (own.left - r.left, own.top - r.top);
        let on = RectF { x: corner.0 as f32, y: corner.1 as f32, w: own.width() as f32, h: own.height() as f32 };
        let cards = match Cards::new(&dev, hwnd, theme, on) {
            Ok(c) => c,
            Err(e) => {
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                return Err(e);
            }
        };
        let mut items: Vec<Item> = list
            .iter()
            .map(|l| Item { hwnd: l.hwnd, title: l.title.clone(), icon: l.icon.clone(), thumb: None, over: None, size: (0.0, 0.0), face: None, shown: false, own: theme.accent, before: None })
            .collect();
        // The later one was asked for, the further in front it is: they lie as
        // their windows do.
        let mut back_first: Vec<usize> = (0..items.len()).collect();
        back_first.sort_by_key(|i| std::cmp::Reverse(list[*i].depth));
        for i in back_first {
            let thumb = Thumb::new(hwnd, HWND(items[i].hwnd as *mut _));
            let size = thumb.as_ref().and_then(Thumb::source_size).unwrap_or_default();
            if size.0 >= LEAST_PICTURE && size.1 >= LEAST_PICTURE / 2.0 {
                (items[i].thumb, items[i].size) = (thumb.map(Picture::of), size);
            }
        }
        Ok(Show { hwnd, items, words: None, nothing: None, lamps: Vec::new(), stock: Stock::default(), cards, dev, monitor, corner, frames: None, clock: Clock::default(), nearest: None })
    }

    /// Where the windows are, for the scene. `list` is what this was made of.
    pub fn windows(&self, list: &[Listed]) -> Vec<Window> {
        let k = self.monitor.scale;
        let at = |i: &Item| winwatch::seen_rect(HWND(i.hwnd as *mut _), i.size).map(|r| self.dip(r));
        self.items.iter().zip(list).map(|(i, l)| Window { at: at(i), size: (i.size.0 / k, i.size.1 / k), depth: l.depth }).collect()
    }

    /// A place on the screens (px), from the corner of this one.
    pub fn dip(&self, r: RectI) -> RectF {
        let (own, k) = (self.monitor.rect, self.monitor.scale);
        RectF { x: (r.left - own.left) as f32 / k, y: (r.top - own.top) as f32 / k, w: r.width() as f32 / k, h: r.height() as f32 / k }
    }

    pub fn screen(&self) -> (f32, f32) {
        let r = self.monitor.rect;
        (r.width() as f32 / self.monitor.scale, r.height() as f32 / self.monitor.scale)
    }

    /// A place in the window (px), from the corner of the screen (DIP).
    pub fn on_screen(&self, at: (f32, f32)) -> (f32, f32) {
        ((at.0 - self.corner.0 as f32) / self.monitor.scale, (at.1 - self.corner.1 as f32) / self.monitor.scale)
    }

    /// It comes on the screen, in front of everything.
    pub fn come(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn now(&self) -> Instant {
        self.clock.read(Instant::now())
    }

    /// From now on it is told of every frame of the screen (`WM_APP_FRAME`).
    pub fn beat(&mut self) {
        if self.frames.is_none() {
            self.clock.last = Some(Instant::now());
            self.frames = Some(Frames::start(self.hwnd.0 as isize, WM_APP_FRAME));
        }
    }

    /// One of them has come: what time it is.
    pub fn frame(&mut self) -> Instant {
        self.clock.beat(Instant::now());
        self.now()
    }

    /// That frame is dealt with; without `more` it was the last.
    pub fn framed(&mut self, more: bool) {
        match &self.frames {
            Some(f) if more => f.done(),
            _ => self.frames = None,
        }
    }

    pub fn moves(&self, scene: &Scene, now: Instant) -> bool {
        scene.moves(now) || self.items.iter().any(|i| i.before.is_some())
    }

    /// The icon of an app was read, and its colour: its cards are drawn anew,
    /// and come out of the old ones.
    pub fn new_look(&mut self, icon: &str, own: Option<Rgba>, motion: &Motion) {
        let now = self.now();
        for item in self.items.iter_mut().filter(|i| i.icon == icon) {
            let was = (item.face.take(), item.colour(now));
            if let Some(c) = own {
                item.own = c;
            }
            if let (Some(face), colour) = was {
                item.before = Some((face, colour, Way::new((0.0, 0.0), 1.0, Move::Follow, motion, now)));
            }
        }
    }

    /// What is typed, drawn anew. With nothing typed the box with the last
    /// letter goes out.
    pub fn write(&mut self, typed: &str, none: bool, card: (f32, f32), text: &TextCache, theme: &Theme) {
        let dev = self.dev.clone();
        let tools = Tools { dev: &dev, text, theme, scale: self.monitor.scale };
        let failed = |e: windows::core::Error| log::debug(&format!("alt+tab words: {e}"));
        if !typed.is_empty() {
            match Words::new(&self.cards, &tools, card.0, typed) {
                Ok(w) => self.words = Some(w),
                Err(e) => failed(e),
            }
        }
        if none && self.nothing.is_none() {
            self.nothing = Nothing::new(&self.cards, &tools).map_err(failed).ok();
        }
    }

    /// The picture of window `chosen` comes over all others: a second one, as
    /// they can't be put into another order.
    pub fn lift(&mut self, chosen: usize) {
        if let Some(item) = self.items.get_mut(chosen).filter(|i| i.thumb.is_some()) {
            item.over = Thumb::new(self.hwnd, HWND(item.hwnd as *mut _)).map(Picture::of);
        }
    }

    /// Puts everything where it is at `now`.
    pub fn put(&mut self, scene: &Scene, text: &TextCache, theme: &Theme, looks: &HashMap<String, Option<Look>>, now: Instant) -> Result<()> {
        for item in &mut self.items {
            item.before.take_if(|(_, _, over)| !over.moves(now));
        }
        let (m, still, k) = (scene.moment(now), !self.moves(scene, now), self.monitor.scale);
        let dev = self.dev.clone();
        let tools = Tools { dev: &dev, text, theme, scale: k };
        for (i, item) in self.items.iter_mut().enumerate() {
            let c = m.cards.iter().find(|c| c.window == i);
            let r = c.map_or(RECT::default(), |c| whole(c.picture, k));
            let r = RECT { left: r.left + self.corner.0, top: r.top + self.corner.1, right: r.right + self.corner.0, bottom: r.bottom + self.corner.1 };
            if let Err(e) = item.put_pictures(c, r) {
                // The window has just closed.
                log::debug(&format!("alt+tab picture: {e}"));
                (item.thumb, item.over) = (None, None);
            }
            if c.is_none() && std::mem::take(&mut item.shown) {
                item.before = None;
                item.face.as_ref().map_or(Ok(()), Face::hide)?;
            }
        }
        self.cards.dim(m.dim)?;
        let nearest = m.cards.last().map(|c| c.window);
        let mut restack = std::mem::replace(&mut self.nearest, nearest) != nearest;
        for c in &m.cards {
            let item = &mut self.items[c.window];
            // On its way out nothing is drawn any more: it goes as it was.
            if item.face.is_none() && scene.leaves() {
                item.face = item.before.take().map(|(face, ..)| face);
            }
            if item.face.is_none() {
                if scene.leaves() {
                    continue;
                }
                let look = looks.get(&item.icon).cloned().flatten().unwrap_or_default();
                item.own = look.1.unwrap_or(theme.accent);
                let pictured = item.thumb.is_some().then_some((item.size.0 / k, item.size.1 / k));
                let size = scene.card_of(c.window);
                item.face = Some(if scene.is_grid() {
                    Face::tile(&self.cards, &tools, size, &item.title, pictured, &look)?
                } else {
                    Face::new(&self.cards, &tools, &mut self.stock, size, &item.title, c.number.is_some(), pictured, &look)?
                });
                restack = true;
            }
            let at = corner(c, k, item.thumb.is_some(), still);
            let mut fresh = 1.0;
            if let Some((face, _, over)) = &mut item.before {
                fresh = over.value(now).clamp(0.0, 1.0);
                face.place(&self.cards, &tools, &mut self.stock, c, at, c.frame, still)?;
            }
            if let Some(face) = &mut item.face {
                face.place(&self.cards, &tools, &mut self.stock, c, at, c.frame * fresh, still)?;
            }
            item.shown = true;
        }
        if !scene.is_grid() {
            self.drop_far_faces(scene, now);
            self.put_light(&m, scene.card(), &tools, now)?;
        }
        // The nearest is in front of all others.
        for c in m.cards.iter().filter(|_| restack) {
            let item = &self.items[c.window];
            for face in item.before.iter().map(|(face, ..)| face).chain(&item.face) {
                face.raise(&self.cards)?;
            }
        }
        let middle = scene.middle();
        if let Some(w) = &self.words {
            // Over the card in the middle; over all of them in the grid.
            let below = if scene.is_grid() { scene.screen().1 } else { scene.card().1 };
            w.place(middle, below, k, m.words)?;
            if restack {
                w.raise(&self.cards)?;
            }
        }
        if let Some(n) = &self.nothing {
            n.place(middle, k, m.none)?;
        }
        Ok(())
    }

    fn put_light(&mut self, m: &super::scene::Moment, size: (f32, f32), tools: &Tools, now: Instant) -> Result<()> {
        let behind = m.light.as_ref().map_or(&[][..], |l| &l.behind);
        // The usual two are there before anything moves.
        while self.lamps.len() < behind.len().max(2) {
            self.lamps.push(face::lamp(&self.cards, tools, &mut self.stock, size)?);
        }
        let of: Vec<(Rgba, f32)> = m.light.iter().flat_map(|l| &l.of).map(|(w, much)| (self.items[*w].colour(now), *much)).collect();
        let colour = face::mixed(&of);
        for (i, lamp) in self.lamps.iter().enumerate() {
            match behind.get(i) {
                Some((card, much)) => lamp.place(scaled(face::lit_around(*card), tools.scale), colour, *much)?,
                None => lamp.out()?,
            }
        }
        Ok(())
    }

    /// Lets go of the cards furthest away, once there are many.
    fn drop_far_faces(&mut self, scene: &Scene, now: Instant) {
        let far = |w: usize| scene.line.place(w, now).map_or(f32::MAX, |p| p.d.abs());
        while self.items.iter().filter(|i| i.face.is_some()).count() > MOST_FACES {
            let hidden = (0..self.items.len()).filter(|i| self.items[*i].face.is_some() && !self.items[*i].shown);
            let Some(i) = hidden.max_by(|a, b| far(*a).total_cmp(&far(*b))) else { return };
            self.items[i].face = None;
        }
    }

    #[cfg(test)]
    pub fn pictures(&self) -> usize {
        self.items.iter().filter(|i| i.thumb.is_some()).count()
    }
}

#[cfg(test)]
mod tests {
    use super::super::carousel::Spot;
    use super::*;

    #[test]
    fn a_stall_doesnt_throw_it_forward() {
        let t = Instant::now();
        let ms = |n: u64| Duration::from_millis(n);
        let mut c = Clock { last: Some(t), ..Clock::default() };
        c.beat(t + ms(16));
        assert_eq!(c.read(t + ms(16)), t + ms(16));
        // Something took 250 ms: that counts as one long frame.
        c.beat(t + ms(266));
        assert_eq!(c.read(t + ms(266)), t + ms(66));
        c.beat(t + ms(282));
        assert_eq!(c.read(t + ms(282)), t + ms(82));
        // At rest nothing beats, and no time is lost by that.
        c.last = Some(t + ms(9000));
        c.beat(t + ms(9008));
        assert_eq!(c.read(t + ms(9008)), t + ms(8808));
    }

    #[test]
    fn a_card_moves_by_whole_pixels_with_its_picture() {
        let c = |x: f32| Seen {
            window: 0,
            d: 0.3,
            near: 0.7,
            card: Spot { rect: RectF { x, y: 50.0, w: 500.0, h: 350.0 }, scale: 0.8 },
            frame: 1.0,
            dark: 0.1,
            number: None,
            picture: RectF { x: x + 9.6, y: 85.2, w: 480.0, h: 300.0 },
            shows: 1.0,
            over: 0.0,
        };
        for i in 0..50 {
            let c = c(100.0 + i as f32 * 0.13);
            let (at, r) = (corner(&c, 1.25, true, false), whole(c.picture, 1.25));
            assert!((r.left as f32 - at.0 - 12.0).abs() < 0.01 && (r.top as f32 - at.1 - 44.0).abs() < 0.01, "as far from each other as ever: {at:?} {r:?}");
            let rest = corner(&c, 1.25, true, true);
            assert!(rest.0 == rest.0.round() && (rest.0 - at.0).abs() <= 1.0);
            assert_eq!(corner(&c, 1.25, false, false), (c.card.rect.x * 1.25, 62.5));
        }
    }
}
