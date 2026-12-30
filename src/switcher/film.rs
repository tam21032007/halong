//! Pictures and films of Alt+Tab, with made-up windows: drawn from the same
//! `Scene` as on the screen, at the moments a film needs. They are raw pictures
//! in the folder NP_SHOTS names. Nothing here touches the real windows.

use std::time::{Duration, Instant};

use smooth_motion::Motion;
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1Device};

use super::carousel::tests::{CALM, SPRINGY};
use super::carousel::{HEAD, PAD, Spot, bright, card_size, near, picture, spot};
use super::face::{self, Look};
use super::filter;
use super::scene::{Moment, Scene, Seen, Window};
use crate::config::{Config, Rgba, Theme};
use crate::layout::RectF;
use crate::render::cards::DARK_ON_BLUR;
use crate::taskbar::peek::fitted;
use crate::ui::painter::{Painter, TextStyle, shot};

/// A made-up window.
struct Made {
    title: &'static str,
    glyph: char,
    own: Rgba,
    /// Where it is; `None` when minimised.
    at: Option<RectF>,
    size: (f32, f32),
}

const fn made(title: &'static str, glyph: char, own: Rgba, (x, y, w, h): (f32, f32, f32, f32)) -> Made {
    Made { title, glyph, own, at: Some(RectF { x, y, w, h }), size: (w, h) }
}

/// The screen of the person this was made for: 1920 by 1080 at 125 %.
const SCREEN: (f32, f32) = (1536.0, 864.0);
/// Above the dock, where a maximised window is.
const FREE: (f32, f32, f32, f32) = (0.0, 0.0, 1536.0, 808.0);

fn all_windows() -> Vec<Made> {
    vec![
        made("Ảnh đám cưới", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF), FREE),
        made("Đường đi Đà Lạt – Bản đồ", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF), (300.0, 80.0, 960.0, 620.0)),
        made("Danh sách nhạc buổi tối", '\u{E8D6}', Rgba(0xE5, 0x6B, 0x2B, 0xFF), (70.0, 190.0, 760.0, 560.0)),
        Made { at: None, size: (0.0, 0.0), ..made("Kế hoạch tháng 1", '\u{E787}', Rgba(0x3B, 0x7D, 0xE8, 0xFF), FREE) },
        made("Công thức nấu phở", '\u{E82D}', Rgba(0xC9, 0x9A, 0x1E, 0xFF), (860.0, 210.0, 620.0, 560.0)),
        made("Trò chuyện", '\u{E8BD}', Rgba(0x7B, 0x5E, 0xE8, 0xFF), (30.0, 40.0, 460.0, 640.0)),
    ]
}

/// What `f` draws, as a bitmap that can be drawn itself: `w` by `h`, with
/// `scale` pixels for each.
fn bitmap(p: &mut Painter, (w, h): (f32, f32), scale: f32, f: impl FnOnce(&mut Painter)) -> ID2D1Bitmap1 {
    use windows::Foundation::Numerics::Matrix3x2;
    use windows::Win32::Graphics::Direct2D::Common::{D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT};
    use windows::Win32::Graphics::Direct2D::{D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    unsafe {
        let how = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
            ..Default::default()
        };
        let made = p.ctx.CreateBitmap(D2D_SIZE_U { width: (w * scale - 0.01).ceil() as u32, height: (h * scale - 0.01).ceil() as u32 }, None, 0, &how).unwrap();
        let (before, mut at) = (p.ctx.GetTarget().unwrap(), Matrix3x2::default());
        p.ctx.GetTransform(&mut at);
        p.ctx.SetTarget(&made);
        p.ctx.SetTransform(&Matrix3x2 { m11: scale, m22: scale, ..Default::default() });
        p.ctx.Clear(None);
        f(p);
        p.ctx.SetTarget(&before);
        p.ctx.SetTransform(&at);
        made
    }
}

const WHOLE: RectF = RectF { x: 0.0, y: 0.0, w: SCREEN.0, h: SCREEN.1 };

/// What a film is made of, all of it drawn once.
struct Set {
    windows: Vec<Made>,
    looks: Vec<Look>,
    views: Vec<ID2D1Bitmap1>,
    desktop: ID2D1Bitmap1,
}

impl Set {
    fn new(p: &mut Painter, windows: Vec<Made>) -> Set {
        let looks: Vec<Look> = windows.iter().map(|w| (Some(shot::app_icon(p, 64, w.glyph, w.own)), Some(w.own))).collect();
        let views = windows
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let (wide, high) = (w.size.0.max(400.0), w.size.1.max(300.0));
                let view = shot::landscape(p, (wide * 0.8) as u32, (high * 0.8) as u32, i + 1);
                let icon = looks[i].0.clone().unwrap();
                bitmap(p, (wide, high), 1.0, |p| {
                    p.image(&view, RectF { x: 0.0, y: 0.0, w: wide, h: high }, 0.0);
                    p.round_rect(RectF { x: 0.0, y: 0.0, w: wide, h: 36.0 }, 0.0, Rgba(0xF6, 0xF6, 0xF8, 0xFF));
                    p.scaled_image(&icon, RectF { x: 12.0, y: 9.0, w: 18.0, h: 18.0 });
                    p.text(w.title, RectF { x: 40.0, y: 0.0, w: wide - 140.0, h: 36.0 }, &TextStyle { size: 14.0, color: Rgba(0x20, 0x20, 0x24, 0xFF), ..TextStyle::default() });
                    for (k, sign) in ['\u{E921}', '\u{E922}', '\u{E8BB}'].into_iter().enumerate() {
                        p.icon(sign, RectF { x: wide - 126.0 + 42.0 * k as f32, y: 0.0, w: 42.0, h: 36.0 }, 10.0, Rgba(0x20, 0x20, 0x24, 0xFF));
                    }
                })
            })
            .collect();
        Set { looks, views, desktop: shot::landscape(p, 768, 432, 0), windows }
    }

    /// The screen as it is without us: `order` are the windows, the front one first.
    fn screen(&self, p: &mut Painter, order: &[usize]) -> ID2D1Bitmap1 {
        bitmap(p, SCREEN, 0.7, |p| {
            p.image(&self.desktop, WHOLE, 0.0);
            for i in order.iter().rev() {
                if let Some(at) = self.windows[*i].at {
                    p.image(&self.views[*i], at, 0.0);
                }
            }
            let dock = RectF { x: SCREEN.0 / 2.0 - 180.0, y: SCREEN.1 - 52.0, w: 360.0, h: 46.0 };
            p.round_rect(dock, 16.0, Rgba(0xF4, 0xF5, 0xF8, 0xE4));
            for (k, (icon, _)) in self.looks.iter().enumerate() {
                p.scaled_image(icon.as_ref().unwrap(), RectF { x: dock.x + 26.0 + 52.0 * k as f32, y: dock.y + 9.0, w: 28.0, h: 28.0 });
            }
        })
    }

    fn windows(&self) -> Vec<Window> {
        self.windows.iter().enumerate().map(|(i, w)| Window { at: w.at, size: w.size, depth: i }).collect()
    }

    /// Everything of `m`, over the screen: sharp, and blurred.
    fn draw(&self, p: &mut Painter, scene: &Scene, m: &Moment, (sharp, blurred): (&ID2D1Bitmap1, &ID2D1Bitmap1), typed: &str) {
        p.image(sharp, WHOLE, 0.0);
        p.moved(m.dim, (0.0, 0.0), |p| {
            p.image(blurred, WHOLE, 0.0);
            p.round_rect(WHOLE, 0.0, DARK_ON_BLUR);
        });
        self.cards(p, scene, m);
        if !typed.is_empty() {
            let (w, middle) = (300.0, scene.middle());
            p.moved(m.words, (0.0, 0.0), |p| face::paint_words(p, RectF { x: middle.0 - w / 2.0, y: face::words_top(middle.1, scene.card().1), w, h: 44.0 }, typed));
        }
    }

    fn cards(&self, p: &mut Painter, scene: &Scene, m: &Moment) {
        let size = scene.card();
        if let Some(l) = &m.light {
            let of: Vec<(Rgba, f32)> = l.of.iter().map(|(w, much)| (self.windows[*w].own, *much)).collect();
            l.behind.iter().for_each(|(card, much)| face::paint_light(p, size, *card, face::mixed(&of), *much));
        }
        for c in &m.cards {
            let w = &self.windows[c.window];
            face::paint_card(p, size, w.title, (w.size.0 > 0.0).then_some(w.size), c, &self.looks[c.window]);
        }
        // Windows puts all pictures over that: as the windows lie, and the
        // chosen one's second over all.
        let mut back_first: Vec<&Seen> = m.cards.iter().collect();
        back_first.sort_by_key(|c| std::cmp::Reverse(c.window));
        for c in &back_first {
            p.moved(c.shows, (0.0, 0.0), |p| p.image(&self.views[c.window], c.picture, 0.0));
        }
        for c in &back_first {
            p.moved(c.over, (0.0, 0.0), |p| p.image(&self.views[c.window], c.picture, 0.0));
        }
    }
}

/// What is done in a film, and when (ms).
enum Do {
    /// It opens, with the window before this one chosen.
    Open,
    Tab(i32),
    Jump(usize),
    /// Another word is typed.
    Type(&'static str),
    Close(usize),
    LetGo,
    Esc,
}

const LIGHT: &str = "light";

fn theme(name: &str) -> &'static Theme {
    let cfg = Config { theme: name.into(), ..Config::default() };
    Box::leak(Box::new(cfg.active_theme().clone()))
}

fn keep(name: &str, w: u32, h: u32, px: Vec<u8>) {
    if let Some(dir) = std::env::var_os("NP_SHOTS") {
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{w}x{h}.raw")), px).unwrap();
    }
}

/// Draws a film of `ms`, 30 pictures a second, each `scale` as large as the
/// screen, with what is done meanwhile.
fn film(dev: &ID2D1Device, name: &str, motion: Motion, scale: f32, ms: u64, mut script: Vec<(u64, Do)>) {
    let (w, h) = ((SCREEN.0 * scale).round() as u32, (SCREEN.1 * scale).round() as u32);
    let nothing = Rgba(0, 0, 0, 0xFF);
    let light = theme(LIGHT);
    let mut set = None;
    let mut order: Vec<usize> = (0..all_windows().len()).collect();
    let mut screens = None;
    shot::drawn(dev, (8, 8), 1.0, (0, 0), nothing, |p| {
        let new = Set::new(p, all_windows());
        screens = Some(seen_screens(p, &new, &order));
        set = Some(new);
    });
    let mut set = set.unwrap();
    let begun = Instant::now();
    let mut scene: Option<Scene> = None;
    let mut typed = "";
    script.reverse();
    for i in 0.. {
        let at = i * 1000 / 30;
        if at > ms {
            break;
        }
        let now = begun + Duration::from_millis(at);
        while script.last().is_some_and(|(when, _)| *when <= at) {
            let (when, what) = script.pop().unwrap();
            let when = begun + Duration::from_millis(when);
            if let Do::Open = what {
                let mut s = Scene::new(set.windows.len(), motion, when);
                s.line.go(1, when);
                s.open(SCREEN, false, set.windows(), when);
                scene = Some(s);
                continue;
            }
            let Some(s) = &mut scene else { continue };
            let line = |s: &Scene, w: usize| s.line.order().iter().position(|o| *o == w).unwrap();
            match what {
                Do::Open => {}
                Do::Tab(by) => s.line.go(by, when),
                Do::Jump(to) => s.line.go_to(line(s, to), when),
                Do::Type(word) => {
                    let all: Vec<(&str, &str)> = set.windows.iter().map(|w| ("", w.title)).collect();
                    s.line.reorder(filter::fitting(&all, word), 0, word.is_empty(), &[], when);
                    s.typing(!word.is_empty(), false, when);
                    typed = if word.is_empty() { typed } else { word };
                }
                Do::Close(w) => {
                    let (at, left) = (s.line.at(), s.line.order().iter().copied().filter(|o| *o != w).collect::<Vec<_>>());
                    s.line.reorder(left.clone(), super::next_at(at, left.len()), true, &[w], when);
                }
                Do::Esc => s.go_back(when),
                Do::LetGo => {
                    let chosen = s.line.chosen().unwrap();
                    // One that was minimised comes back as large as the screen.
                    let (to, hold) = set.windows[chosen].at.map_or((RectF { x: FREE.0, y: FREE.1, w: FREE.2, h: FREE.3 }, 250), |at| (at, 0));
                    s.go_home(chosen, Some(to), Duration::from_millis(hold), when);
                    // Its window comes to the front behind all that.
                    order.retain(|o| *o != chosen);
                    order.insert(0, chosen);
                    if set.windows[chosen].at.is_none() {
                        (set.windows[chosen].at, set.windows[chosen].size) = (Some(to), (0.0, 0.0));
                    }
                    screens = None;
                }
            }
        }
        if let Some(s) = &mut scene {
            s.step(true, None, now);
            if s.is_over(now) {
                scene = None;
            }
        }
        let px = shot::drawn(dev, (w, h), scale, (0, 0), nothing, |p| {
            p.theme = light;
            let (sharp, blurred) = screens.get_or_insert_with(|| seen_screens(p, &set, &order));
            match &scene {
                Some(s) => set.draw(p, s, &s.moment(now), (sharp, blurred), typed),
                None => p.image(sharp, WHOLE, 0.0),
            }
        });
        keep(&format!("film-alt-tab-{name}-{i:03}"), w, h, px);
    }
}

/// The screen, and the same blurred: made small and drawn large again.
fn seen_screens(p: &mut Painter, set: &Set, order: &[usize]) -> (ID2D1Bitmap1, ID2D1Bitmap1) {
    let sharp = set.screen(p, order);
    let mut small = sharp.clone();
    // Each a whole number of pixels, or an edge would stay sharp.
    for k in [3.0, 6.0, 12.0, 24.0, 48.0, 24.0, 12.0] {
        small = bitmap(p, SCREEN, 1.0 / k, |p| p.image(&small, WHOLE, 0.0));
    }
    (sharp, small)
}

/// Films of all that moves, 30 pictures a second: scripts outside put them
/// together. Run with NP_SHOTS set.
#[test]
#[ignore = "pictures to look at"]
fn picture_alt_tab_film() {
    let dev = shot::device();
    // Three quarters of a window's size, for the web and for looking at.
    const SCALE: f32 = 0.5;
    let films: [(&str, u64, fn() -> Vec<(u64, Do)>); 7] = [
        ("open", 1700, || vec![(300, Do::Open)]),
        ("glide", 4600, || {
            let mut all = vec![(0, Do::Open)];
            // On, on twice quickly, over the end of the ring, and back again.
            all.extend([900, 1500, 1640, 2300].map(|at| (at, Do::Tab(1))));
            all.extend([2900, 3500, 3600].map(|at| (at, Do::Tab(-1))));
            all
        }),
        ("held", 2800, || {
            let mut all = vec![(0, Do::Open)];
            all.extend((0..24).map(|i| (800 + 33 * i, Do::Tab(1))));
            all
        }),
        ("let-go", 1900, || vec![(0, Do::Open), (900, Do::LetGo)]),
        ("let-go-soon", 1200, || vec![(300, Do::Open), (370, Do::LetGo)]),
        ("back", 2900, || vec![(0, Do::Open), (900, Do::Jump(3)), (1500, Do::LetGo)]),
        ("rest", 5200, || {
            vec![(0, Do::Open), (900, Do::Type("d")), (1300, Do::Type("da")), (2100, Do::Type("d")), (2160, Do::Type("")), (3000, Do::Tab(1)), (3500, Do::Close(1)), (4400, Do::Esc)]
        }),
    ];
    for (style, motion) in [("calm", CALM), ("springy", SPRINGY)] {
        for (name, ms, script) in &films {
            film(&dev, &format!("{style}-{name}"), motion, SCALE, *ms, script());
        }
    }
}

/// Cards at rest or on their way, `pos` places along: on a screen of `size`,
/// around `middle`.
fn row(n: usize, pos: f32, card: (f32, f32), middle: (f32, f32), numbered: bool) -> Vec<(Seen, Spot)> {
    let mut all: Vec<(Seen, Spot)> = (0..n)
        .map(|i| (i, i as f32 - pos))
        .filter(|(_, d)| d.abs() < 2.5)
        .map(|(i, d)| {
            let c = spot(d, card, middle);
            (Seen { window: i, d, near: near(d), card: c, frame: 1.0, dark: 1.0 - bright(d), number: numbered.then_some((i, 1.0)), picture: fitted((1600.0, 1000.0), picture(c)), shows: bright(d), over: 0.0 }, c)
        })
        .collect();
    all.sort_by(|a, b| b.0.d.abs().total_cmp(&a.0.d.abs()));
    all
}

/// The light behind one of them.
fn light(p: &mut Painter, card: (f32, f32), all: &[(Seen, Spot)], own: impl Fn(usize) -> Rgba) {
    for (c, at) in all.iter().filter(|(c, _)| near(c.d) > 0.0) {
        face::paint_light(p, card, *at, own(c.window), near(c.d));
    }
}

/// Run with NP_SHOTS set to look at it.
#[test]
fn the_cards_glide_past_with_the_chosen_one_lit() {
    let titles = ["Holiday plan - Notepad", "Pictures", "Song of the evening", "Budget 2026", "Settings", "Terminal", "Mail"];
    let shades = [Rgba(0x4A, 0xB7, 0xC9, 0xFF), Rgba(0xF2, 0xB9, 0x3B, 0xFF), Rgba(0x3D, 0xD6, 0x72, 0xFF), Rgba(0x2F, 0xA8, 0x5B, 0xFF), Rgba(0x5B, 0x8D, 0xEF, 0xFF), Rgba(0x9A, 0x6B, 0xE8, 0xFF), Rgba(0xE8, 0x5B, 0x6B, 0xFF)];
    let card = card_size((1600.0, 1000.0));
    for (name, pos) in [("switch-rest", 1.0), ("switch-moving", 1.45)] {
        shot::take(name, 1600, 1000, |p| {
            let desktop = shot::landscape(p, 1600, 1000, 0);
            let views: Vec<_> = (0..3).map(|i| shot::landscape(p, 480, 300, i)).collect();
            p.image(&desktop, RectF { x: 0.0, y: 0.0, w: 1600.0, h: 1000.0 }, 0.0);
            p.round_rect(RectF { x: 0.0, y: 0.0, w: 1600.0, h: 1000.0 }, 0.0, Rgba(0, 0, 0, 0x78));
            let all = row(titles.len(), pos, card, (800.0, 500.0), true);
            light(p, card, &all, |i| shades[i]);
            for (c, _) in all {
                face::paint_card(p, card, titles[c.window], Some((1600.0, 1000.0)), &c, &(None, Some(shades[c.window])));
                p.moved(c.shows, (0.0, 0.0), |p| p.image(&views[c.window % 3], c.picture, 0.0));
            }
        });
    }
}

#[test]
#[ignore = "a picture for the README"]
fn picture_alt_tab() {
    let looks = [
        ("Holiday photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
        ("Weekend trip - Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
        ("Evening Lights - Music", '\u{E8D6}', Rgba(0xE5, 0x4B, 0x4B, 0xFF)),
    ];
    let size = (1100.0, 460.0);
    let card = (430.0, HEAD + 430.0 * 0.6 + PAD);
    shot::clear("alt-tab", size.0 as u32, size.1 as u32, |p| {
        let icons: Vec<_> = looks.iter().map(|(_, glyph, own)| shot::app_icon(p, 96, *glyph, *own)).collect();
        let views: Vec<_> = [1, 0, 2].map(|k| shot::landscape(p, 960, 600, k)).into();
        let all = row(3, 1.0, card, (size.0 / 2.0, size.1 / 2.0), true);
        light(p, card, &all, |i| looks[i].2);
        for (c, _) in all {
            let (title, _, own) = looks[c.window];
            face::paint_card(p, card, title, Some((1600.0, 1000.0)), &c, &(Some(icons[c.window].clone()), Some(own)));
            p.moved(c.shows, (0.0, 0.0), |p| p.image(&views[c.window], c.picture, 4.0));
        }
    });
}

/// All windows at once, few and many of them, as they open and at rest. Run with
/// NP_SHOTS set.
#[test]
#[ignore = "pictures to look at"]
fn picture_all_windows() {
    for name in ["glass", LIGHT] {
        for (n, chosen) in [(3usize, 1usize), (6, 3), (17, 9)] {
            for (when, ms) in [("opens", 110u64), ("rest", 1500)] {
                shot::take(&format!("all-windows-{name}-{n}-{when}"), 1920, 1080, |p| {
                    p.theme = theme(name);
                    let made: Vec<Made> = (0..n).map(|i| all_windows().swap_remove(i % 6)).collect();
                    let set = Set::new(p, made);
                    let order: Vec<usize> = (0..n.min(6)).collect();
                    let screen = set.screen(p, &order);
                    let t = Instant::now();
                    let mut s = Scene::new(n, CALM, t);
                    s.open_all(SCREEN, false, set.windows(), t);
                    s.go_to(chosen, t);
                    let m = s.moment(t + Duration::from_millis(ms));
                    face::larger(p, (0.0, 0.0), (1.25, 1.25), |p| {
                        p.image(&screen, WHOLE, 0.0);
                        p.moved(m.dim, (0.0, 0.0), |p| p.round_rect(WHOLE, 0.0, Rgba(0x20, 0x20, 0x28, 0xC0)));
                        p.moved(m.dim, (0.0, 0.0), |p| p.round_rect(WHOLE, 0.0, DARK_ON_BLUR));
                        for c in &m.cards {
                            let w = &set.windows[c.window];
                            face::paint_tile(p, s.card_of(c.window), w.title, (w.size.0 > 0.0).then_some(w.size), c, &set.looks[c.window]);
                        }
                        for c in m.cards.iter().rev() {
                            p.moved(c.shows, (0.0, 0.0), |p| p.image(&set.views[c.window], c.picture, 0.0));
                        }
                    });
                });
            }
        }
    }
}

/// Alt+Tab for scripts/film.py: the windows glide past, 50 pictures a
/// second, as the row really moves; the last flies home.
#[test]
#[ignore = "pictures for the README's film"]
fn film_alt_tab() {
    const FPS: f32 = 50.0;
    let looks = [
        ("Holiday photos", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)),
        ("Weekend trip - Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)),
        ("Evening Lights - Music", '\u{E8D6}', Rgba(0xF9, 0x73, 0x55, 0xFF)),
        ("Chat", '\u{E8BD}', Rgba(0x5B, 0x6E, 0xE8, 0xFF)),
        ("Paint", '\u{E790}', Rgba(0xD8, 0x55, 0xB5, 0xFF)),
        ("Calendar", '\u{E787}', Rgba(0xE8, 0x74, 0x3B, 0xFF)),
    ];
    let size = (900.0, 506.0);
    // As the film's desktop has them: one window lies over all of it.
    let whole = RectF { x: 0.0, y: -28.0, w: size.0, h: size.0 * 0.625 };
    let begun = Instant::now();
    let at = |t: f32| begun + Duration::from_secs_f32(t);
    let mut scene = Scene::new(looks.len(), SPRINGY, begun);
    scene.line.go(1, begun);
    let windows = (0..looks.len()).map(|i| Window { at: Some(whole), size: (1600.0, 1000.0), depth: i }).collect();
    scene.open(size, false, windows, begun);
    // When Tab is pressed again (s), and Alt let go.
    let (tabs, done) = ([0.62f32, 1.18, 1.74], 2.36f32);
    let (mut next, mut home) = (0, false);
    for f in 0..(2.75 * FPS) as usize {
        let t = f as f32 / FPS;
        if tabs.get(next).is_some_and(|at| t >= *at) {
            scene.line.go(1, at(t));
            next += 1;
        }
        let chosen = scene.line.chosen().unwrap();
        if t >= done && !home {
            scene.go_home(chosen, Some(whole), Duration::ZERO, at(t));
            home = true;
        }
        let m = scene.moment(at(t));
        shot::clear(&format!("film-switch-{f:03}"), size.0 as u32, size.1 as u32, |p| {
            // Before anything is drawn: they are drawings themselves.
            let icons: Vec<_> = looks.iter().map(|(_, glyph, own)| shot::app_icon(p, 96, *glyph, *own)).collect();
            let views: Vec<_> = (0..looks.len()).map(|i| if i == chosen && t > done - 0.4 { 3 } else { 1 }).enumerate().map(|(i, fine)| shot::landscape(p, 400 * fine, 250 * fine, i)).collect();
            if let Some(l) = &m.light {
                let of: Vec<(Rgba, f32)> = l.of.iter().map(|(w, much)| (looks[*w].2, *much)).collect();
                l.behind.iter().for_each(|(card, much)| face::paint_light(p, scene.card(), *card, face::mixed(&of), *much));
            }
            for c in &m.cards {
                let (title, _, own) = looks[c.window];
                face::paint_card(p, scene.card(), title, Some((1600.0, 1000.0)), c, &(Some(icons[c.window].clone()), Some(own)));
            }
            let mut back_first = m.cards.clone();
            back_first.sort_by_key(|c| (c.window == chosen && home, std::cmp::Reverse(c.window)));
            for c in back_first {
                p.moved(1.0 - (1.0 - c.shows) * (1.0 - c.over), (0.0, 0.0), |p| p.image(&views[c.window], c.picture, 4.0 * c.frame));
            }
        });
    }
}

/// What typing looks like, in both themes and in Vietnamese: the windows that
/// fit, and when none does. Run alone with NP_SHOTS set: it changes the
/// language while it draws.
#[test]
#[ignore = "pictures to look at"]
fn picture_alt_tab_typing() {
    use crate::i18n::{Lang, set};
    let looks = [("Ảnh đám cưới", '\u{EB9F}', Rgba(0xE0, 0x5A, 0x8A, 0xFF)), ("Đường đi Đà Lạt - Maps", '\u{E707}', Rgba(0x3A, 0xA6, 0x55, 0xFF)), ("Danh sách nhạc", '\u{E8D6}', Rgba(0xE5, 0x4B, 0x4B, 0xFF))];
    let size = (1500.0, 760.0);
    let middle = (size.0 / 2.0, size.1 / 2.0);
    let card = card_size((size.0, size.1));
    set(Lang::Vi);
    for name_of in ["glass", LIGHT] {
        // Nothing typed (with numbers), some fit, none does.
        for (name, typed) in [("all", ""), ("some", "an"), ("none", "excel báo cáo")] {
            let fits = filter::fitting(&looks.map(|(title, ..)| ("", title)), typed);
            shot::take(&format!("alt-tab-{name_of}-{name}"), size.0 as u32, size.1 as u32, |p| {
                p.theme = theme(name_of);
                // Before anything is drawn: they are drawings themselves.
                let icons = looks.map(|(_, glyph, own)| shot::app_icon(p, 96, glyph, own));
                let views = [1, 2, 3].map(|k| shot::landscape(p, 480, 300, k));
                let desktop = shot::landscape(p, 1500, 760, 0);
                p.image(&desktop, RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, 0.0);
                p.round_rect(RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, 0.0, Rgba(0, 0, 0, 0x78));
                let all = row(fits.len(), if typed.is_empty() { 1.0 } else { 0.0 }, card, middle, typed.is_empty());
                light(p, card, &all, |k| looks[fits[k]].2);
                for (c, _) in all {
                    let i = fits[c.window];
                    face::paint_card(p, card, looks[i].0, Some((1600.0, 1000.0)), &c, &(Some(icons[i].clone()), Some(looks[i].2)));
                    p.moved(c.shows, (0.0, 0.0), |p| p.image(&views[i], c.picture, 0.0));
                }
                if !typed.is_empty() {
                    let w = 340.0;
                    face::paint_words(p, RectF { x: middle.0 - w / 2.0, y: face::words_top(middle.1, card.1), w, h: 44.0 }, typed);
                }
                if fits.is_empty() {
                    face::paint_none(p, RectF { x: middle.0 - 150.0, y: middle.1 - 64.0, w: 300.0, h: 128.0 });
                }
            });
        }
    }
    set(Lang::En);
}
