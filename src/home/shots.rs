//! For the pictures of tests: glass as the island has it, over something that
//! shows through, and the settings of a run (`NP_THEME`: dark, light; `NP_GLASS`:
//! liquid; `NP_LANG`).

use crate::config::{self, Rgba, Theme};
use crate::layout::RectF;
use crate::render::{glass as look, liquid};
use crate::ui::painter::{Painter, shot};

/// The words of `NP_LANG`. The language is one for all tests of a run.
pub fn words() {
    if let Some(l) = std::env::var("NP_LANG").ok().and_then(|c| crate::i18n::Lang::from_code(&c)) {
        crate::i18n::set(l);
    }
}

fn is_liquid() -> bool {
    std::env::var_os("NP_GLASS").is_some_and(|v| v == "liquid")
}

pub fn theme() -> &'static Theme {
    let dark = !shot::is_light();
    let glass = config::palette::glass(dark, config::palette::FALLBACK);
    let text = "[general]\nglass = \"liquid\"";
    let liquid = if is_liquid() { config::parse(text).unwrap().active_theme().liquid } else { None };
    Box::leak(Box::new(Theme { liquid, ..glass }))
}

/// Draws `size` DIP, on a desktop with some colour in it.
pub fn take(name: &str, size: (f32, f32), f: impl FnOnce(&mut Painter)) {
    let theme = theme();
    let kind = format!("{}{}-{}", if theme.is_dark() { "dark" } else { "light" }, if theme.liquid.is_some() { "-liquid" } else { "" }, crate::i18n::current().code());
    shot::clear(&format!("{name}-{kind}"), size.0 as u32, size.1 as u32, |p| {
        p.theme = theme;
        let (a, b) = if theme.is_dark() { (Rgba(0x3E, 0x32, 0x9C, 0xFF), Rgba(0xB4, 0x4C, 0x78, 0xFF)) } else { (Rgba(0xFF, 0xCE, 0xB4, 0xFF), Rgba(0xB4, 0xCC, 0xFF, 0xFF)) };
        p.blend_rect(RectF { x: 0.0, y: 0.0, w: size.0, h: size.1 }, 0.0, a, b);
        f(p);
    });
}

/// A piece of the theme's glass.
pub fn glass(p: &mut Painter, r: RectF, radius: f32) {
    let t = p.theme;
    let dark = t.is_dark();
    let (top, bottom) = match liquid::of(t) {
        Some(l) => liquid::shades(t, l),
        None => look::shades(t.tint, dark),
    };
    p.wash(r, radius, top, bottom, (r.x, r.y), (r.x, r.y + r.h));
    p.round_rect_stroke(r, radius, 1.0, look::rim(dark));
}

/// A tab as it is on the open island, `size` large.
pub fn tab(name: &str, id: crate::panels::PanelId, size: (f32, f32), f: impl FnOnce(&mut Painter, RectF, &mut Vec<crate::ui::hit::HitRegion>)) {
    use crate::ui::tabs;
    let order: Vec<_> = crate::panels::panel_order(&config::Config::default().panels);
    take(&format!("tab-{name}"), (size.0 + 40.0, size.1 + 40.0), |p| {
        let full = RectF { x: 20.0, y: 20.0, w: size.0, h: size.1 };
        glass(p, full, 28.0);
        let mut hits = Vec::new();
        let area = tabs::draw_tabs(p, full, &order, id, &mut hits);
        // On the island this one is the compositor's.
        let open = order.iter().position(|&o| o == id).unwrap_or(0);
        let ink = p.theme.text;
        p.round_rect(tabs::tab_dot_rect(full, order.len(), open, None), 1.0, ink);
        f(p, area, &mut hits);
    });
}
