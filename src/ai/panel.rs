//! A tile for every assistant the user keeps (#27), with drag-to-reorder, and
//! above them the cards of the AI plans (`cards`) and T3 Code's agents that
//! need something (`agents`), when there are any. What doesn't fit scrolls.

use std::collections::HashMap;
use std::time::Instant;

use smooth_core::agents::Agent;
use smooth_core::config::Ai;
use smooth_core::usage::Plan;
use smooth_motion::{Animated, Spring};

use super::agents;
use super::cards::{self, Cards};
use super::limits::{self, LimitsAction};
use super::{Face, Tile, reordered, tiles};
use crate::config::Rgba;
use crate::controls::system;
use crate::events::AppEvent;
use crate::layout::RectF;
use crate::panels::{Ctx, Panel, PanelId, Tall};
use crate::render::spring::{self, Move};
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::{parts, room};

const COLUMNS: usize = 7;
const GAP: f32 = 6.0;
const RADIUS: f32 = parts::CARD;
const LOGO: f32 = 30.0;
const LABEL_H: f32 = 16.0;
const LABEL_LEAST: f32 = 9.6;
/// Between a logo and its name.
const SPACE: f32 = 10.0;
/// From this height on a tile has room for all of that. Beside the cards it
/// can be lower, down to `TILE_MIN`, with a smaller logo closer to its name.
const TILE_FULL: f32 = 64.0;
const TILE_MIN: f32 = 44.0;
const LOGO_MIN: f32 = 22.0;
/// Few tiles without cards are high: from here on the logo grows with them, up to
/// this, or it would be lost in the middle.
const TILE_ROOMY: f32 = 110.0;
const LOGO_MOST: f32 = 46.0;
const SPACE_MIN: f32 = 2.0;

const WHEEL_STEP: f32 = 42.0;
/// While cards show, the times on them move on.
const CLOCK_MS: u32 = 20_000;

/// A website's tile.
const GLYPH_SITE: char = '\u{E774}';

/// Pointer travel (DIP) before a press turns into a reorder drag.
const DRAG_START_DIP: f32 = 6.0;
const SLOT_INSET: f32 = 2.0;
const OVERFLOW_DIP: f32 = 6.0;
const LIFT_GROW: f32 = 2.5;

const FRAME_MS: u32 = 16;

/// Where a tile is on its way, and how far it is lifted (0 to 1). There is no
/// compositor for one, so its springs are only followed here.
#[derive(Clone, Copy, Debug)]
struct Motion {
    x: Animated,
    y: Animated,
    lift: Animated,
}

impl Motion {
    fn at(x: f32, y: f32) -> Self {
        Self { x: Animated::new(x), y: Animated::new(y), lift: Animated::new(0.0) }
    }

    /// Sets out for there; whether it is still on its way.
    fn head(&mut self, to: (f32, f32, f32), s: Spring, now: Instant) -> bool {
        let mut moves = false;
        for (v, to) in [(&mut self.x, to.0), (&mut self.y, to.1), (&mut self.lift, to.2)] {
            if v.target() != to {
                v.go(now, to, Some(s));
            }
            moves |= !v.settled(now);
        }
        moves
    }
}

struct Drag {
    key: String,
    index: usize,
    before: Vec<String>,
    origin: (f32, f32),
    grab: (f32, f32),
    pointer: (f32, f32),
    active: bool,
}

pub struct AiPanel {
    brands: Brands,
    tiles: Vec<Tile>,
    area: Option<RectF>,
    drag: Option<Drag>,
    floating: Option<String>,
    motion: HashMap<String, Motion>,
    animating: bool,
    /// What the settings say about the limits, and the accounts shown.
    limits: Ai,
    plans: Vec<Plan>,
    /// T3 Code's, all of them; only with `[popups] agents` on.
    agents: Vec<Agent>,
    open: bool,
    /// The dock's were clicked: without any, that is said.
    asked: bool,
    scroll: f32,
    /// The whole tab; the tiles can go on below it.
    view: Option<RectF>,
}

impl Default for AiPanel {
    fn default() -> Self {
        Self {
            brands: Brands::default(),
            tiles: tiles(&Default::default()),
            area: None,
            drag: None,
            floating: None,
            motion: HashMap::new(),
            animating: false,
            limits: Ai::default(),
            plans: Vec::new(),
            agents: Vec::new(),
            open: false,
            asked: false,
            scroll: 0.0,
            view: None,
        }
    }
}

/// How large the logo of a tile `h` high is, and how far from its name.
fn tile_look(h: f32) -> (f32, f32) {
    let t = ((h - TILE_MIN) / (TILE_FULL - TILE_MIN)).clamp(0.0, 1.0);
    let more = ((h - TILE_ROOMY) * 0.2).clamp(0.0, LOGO_MOST - LOGO);
    (LOGO_MIN + (LOGO - LOGO_MIN) * t + more, SPACE_MIN + (SPACE - SPACE_MIN) * t)
}

/// Where `n` tiles go below cards `cards` high, before any scrolling, and how
/// tall all of it is. Without cards they have the whole tab.
fn below(area: RectF, cards: f32, n: usize) -> (RectF, f32) {
    if cards <= 0.0 {
        return (area, area.h);
    }
    let rows = n.div_ceil(n.clamp(1, COLUMNS)).max(1) as f32;
    let top = cards + GAP;
    let h = (area.h - top).max(rows * TILE_MIN + (rows - 1.0) * GAP);
    (RectF { y: area.y + top, h, ..area }, top + h)
}

/// Tile number `i` of `n`: up to seven a row, fewer share the width.
fn tile(i: usize, n: usize, area: RectF) -> RectF {
    let cols = n.clamp(1, COLUMNS);
    let rows = n.div_ceil(cols).max(1);
    let w = (area.w - GAP * (cols - 1) as f32) / cols as f32;
    let h = (area.h - GAP * (rows - 1) as f32) / rows as f32;
    RectF { x: area.x + (i % cols) as f32 * (w + GAP), y: area.y + (i / cols) as f32 * (h + GAP), w, h }
}

fn drag_top_left(pointer: (f32, f32), grab: (f32, f32), size: (f32, f32), area: RectF) -> (f32, f32) {
    let min_x = area.x - OVERFLOW_DIP;
    let max_x = (area.x + area.w - size.0 + OVERFLOW_DIP).max(min_x);
    let min_y = area.y - OVERFLOW_DIP;
    let max_y = (area.y + area.h - size.1 + OVERFLOW_DIP).max(min_y);
    ((pointer.0 - grab.0).clamp(min_x, max_x), (pointer.1 - grab.1).clamp(min_y, max_y))
}

fn target_slot(cx: f32, cy: f32, current: usize, count: usize, area: RectF) -> usize {
    if count <= 1 {
        return 0;
    }
    if let Some(idx) = (0..count).find(|&idx| tile(idx, count, area).inset(SLOT_INSET).contains(cx, cy)) {
        return idx;
    }
    let last = tile(count - 1, count, area);
    if cy >= last.y && cx >= last.x + last.w {
        return count - 1;
    }
    if !area.contains(cx, cy) {
        return (0..count)
            .min_by(|&a, &b| {
                let dist = |idx| {
                    let rect = tile(idx, count, area);
                    (rect.x + rect.w / 2.0 - cx).powi(2) + (rect.y + rect.h / 2.0 - cy).powi(2)
                };
                dist(a).total_cmp(&dist(b))
            })
            .unwrap_or(current);
    }
    current
}

fn same_area(a: RectF, b: RectF) -> bool {
    (a.x - b.x).abs() < 0.5 && (a.y - b.y).abs() < 0.5 && (a.w - b.w).abs() < 0.5 && (a.h - b.h).abs() < 0.5
}

impl AiPanel {
    /// The accounts as last read; whether they are others.
    fn take_plans(&mut self, cfg: &Ai) -> bool {
        let plans = limits::in_tab(cfg, limits::plans());
        let other = plans != self.plans || *cfg != self.limits;
        (self.plans, self.limits) = (plans, cfg.clone());
        other
    }

    /// How tall the part above the tiles is.
    fn cards_h(&self, p: &Painter, w: f32, now: i64) -> f32 {
        match self.plans.is_empty() {
            true if self.asked => cards::EMPTY_H,
            true => 0.0,
            false => Cards { plans: &self.plans, cfg: &self.limits, now }.height(p, w),
        }
    }

    fn open_tile(&self, index: usize, ctx: &mut Ctx) {
        if let Some(item) = self.tiles.get(index) {
            if super::is_site(&item.target) {
                system::open(&item.target);
            } else if super::opens(&item.target) && !crate::taskbar::pins::invoke_item(&item.target) {
                crate::log::debug("ai: the app did not start");
            }
            ctx.tx.send(AppEvent::CloseIsland);
        }
    }

    fn reset_motion(&mut self) {
        self.floating = None;
        self.motion.clear();
        self.animating = false;
    }

    fn restore_order(&mut self, before: &[String]) {
        self.tiles.sort_by_key(|item| before.iter().position(|key| key == &item.key).unwrap_or(usize::MAX));
    }

    fn cancel_drag(&mut self) {
        if let Some(drag) = self.drag.take()
            && drag.active
        {
            self.restore_order(&drag.before);
        }
    }

    fn update_drag_order(&mut self, area: RectF) {
        let count = self.tiles.len();
        let Some(drag) = self.drag.as_mut().filter(|drag| drag.active) else { return };
        let sample = tile(0, count, area);
        let (tx, ty) = drag_top_left(drag.pointer, drag.grab, (sample.w, sample.h), area);
        let next = target_slot(tx + sample.w / 2.0, ty + sample.h / 2.0, drag.index, count, area);
        if next != drag.index && drag.index < count && next < count {
            let moved = self.tiles.remove(drag.index);
            self.tiles.insert(next, moved);
            drag.index = next;
        }
    }

    /// Every tile sets out for where it belongs `now`, the dragged one for the
    /// pointer.
    fn step_motion(&mut self, area: RectF, now: Instant, animate: bool) {
        let count = self.tiles.len();
        let dragging_key = self.drag.as_ref().filter(|drag| drag.active).map(|drag| drag.key.as_str());
        if count == 0 || (dragging_key.is_none() && self.motion.is_empty()) {
            self.reset_motion();
            return;
        }
        let sample = tile(0, count, area);
        let drag_target = self.drag.as_ref().filter(|drag| drag.active).map(|drag| {
            drag_top_left(drag.pointer, drag.grab, (sample.w, sample.h), area)
        });
        let mut any_moving = dragging_key.is_some();
        let spring = spring::spring(Move::Follow, 1.0);

        for (idx, item) in self.tiles.iter().enumerate() {
            let slot = tile(idx, count, area);
            let is_dragged = dragging_key == Some(item.key.as_str());
            let to = match drag_target.filter(|_| is_dragged) {
                Some((x, y)) => (x, y, 1.0),
                None => (slot.x, slot.y, 0.0),
            };
            let state = self.motion.entry(item.key.clone()).or_insert_with(|| Motion::at(slot.x, slot.y));
            if animate {
                any_moving |= state.head(to, spring, now);
            } else {
                state.x.set(to.0);
                state.y.set(to.1);
                state.lift.set(to.2);
            }
        }

        self.motion.retain(|key, _| self.tiles.iter().any(|item| &item.key == key));
        self.animating = animate && any_moving;
        if !any_moving {
            self.reset_motion();
        }
    }

    fn draw_tile(&mut self, p: &mut Painter, item: &Tile, base: RectF, lift: f32) {
        let lift = lift.clamp(0.0, 1.0);
        let rect = if lift > 0.01 { base.inset(-LIFT_GROW * lift) } else { base };
        if lift > 0.01 {
            // Something solid is carried: what it passes doesn't show through it.
            let shadow = |k: f32| Rgba(0, 0, 0, (k * lift).round() as u8);
            p.round_rect(RectF { x: rect.x - 1.5 * lift, y: rect.y + 5.0 * lift, w: rect.w + 3.0 * lift, h: rect.h + 2.0 * lift }, RADIUS + 1.0, shadow(24.0));
            p.round_rect(RectF { y: rect.y + 2.5 * lift, ..rect }, RADIUS, shadow(42.0));
            p.round_rect(rect, RADIUS, p.theme.tint.alpha(0.9 * lift));
        }
        p.round_rect(rect, RADIUS, p.theme.card());
        let (logo_size, space) = tile_look(base.h);
        let logo_size = logo_size + 2.0 * lift;
        let y = rect.y + (rect.h - logo_size - space - LABEL_H) / 2.0;
        let logo = RectF { x: rect.x + (rect.w - logo_size) / 2.0, y, w: logo_size, h: logo_size };
        match &item.face {
            Face::Brand(brand) => self.brands.draw(p, *brand, logo),
            Face::App(source) => match crate::ui::app_icons::get(source) {
                Some(bmp) => p.scaled_image(&bmp, logo),
                None => parts::letter(p, logo, &item.name),
            },
            Face::Site => p.icon(GLYPH_SITE, logo, (22.0 * logo_size / LOGO).max(22.0) + lift, p.theme.text),
        }
        let mut name = TextStyle { size: 11.0, weight: 600, color: p.theme.text, align: Align::Center, ..TextStyle::default() };
        // A long name is written a little smaller before it is cut.
        let line = room::inset(RectF { y: y + logo_size + space, h: LABEL_H, ..rect }, 3.0, 0.0);
        name.size = (name.size * line.w / p.text_width(&item.name, &name).max(1.0)).clamp(LABEL_LEAST, name.size);
        p.text(&item.name, line, &name);
    }
}

impl Panel for AiPanel {
    fn id(&self) -> PanelId {
        PanelId::Ai
    }

    fn on_open(&mut self, ctx: &mut Ctx) {
        self.tiles = tiles(&ctx.cfg.ai);
        self.drag = None;
        self.reset_motion();
        if self.tiles.iter().any(|item| matches!(item.face, Face::App(_))) {
            crate::ui::app_icons::start(ctx.tx.clone());
        }
        self.scroll = 0.0;
        self.open = true;
        self.take_plans(&ctx.cfg.limits);
        limits::looking(true);
    }

    fn on_close(&mut self, _ctx: &mut Ctx) {
        self.cancel_drag();
        self.reset_motion();
        (self.open, self.asked) = (false, false);
        limits::looking(false);
    }

    fn tick_ms(&self) -> Option<u32> {
        if self.animating { Some(FRAME_MS) } else { (!self.plans.is_empty()).then_some(CLOCK_MS) }
    }

    fn smooth_wheel(&self) -> bool {
        true
    }

    fn soft_ends(&self) -> bool {
        true
    }

    fn set_scroll(&mut self, offset: f32) {
        self.scroll = offset;
    }

    fn on_wheel(&mut self, delta: i32) -> bool {
        self.scroll -= delta as f32 / 120.0 * WHEEL_STEP;
        true
    }

    fn holds_open(&self) -> bool {
        self.drag.as_ref().is_some_and(|drag| drag.active)
    }

    fn on_press(&mut self, x: f32, y: f32, _ctx: &mut Ctx) -> bool {
        if self.tiles.len() <= 1 || crate::ui::touch::from_finger() {
            return false;
        }
        let Some(area) = self.area else { return false };
        if self.view.is_some_and(|v| !v.contains(x, y)) {
            return false;
        }
        let count = self.tiles.len();
        let Some(index) = (0..count).find(|&idx| tile(idx, count, area).contains(x, y)) else { return false };
        let key = self.tiles[index].key.clone();
        let slot = tile(index, count, area);
        let now = Instant::now();
        let (rx, ry) = self.motion.get(&key).map_or((slot.x, slot.y), |state| (state.x.value(now), state.y.value(now)));
        let before = self.tiles.iter().map(|item| item.key.clone()).collect();
        self.drag = Some(Drag { key, index, before, origin: (x, y), grab: (x - rx, y - ry), pointer: (x, y), active: false });
        true
    }

    fn on_press_move(&mut self, x: f32, y: f32) {
        let Some(area) = self.area else { return };
        let Some(drag) = self.drag.as_mut() else { return };
        drag.pointer = (x, y);
        if !drag.active && (x - drag.origin.0).hypot(y - drag.origin.1) >= DRAG_START_DIP {
            drag.active = true;
            let key = drag.key.clone();
            let count = self.tiles.len();
            for (idx, item) in self.tiles.iter().enumerate() {
                let slot = tile(idx, count, area);
                self.motion.entry(item.key.clone()).or_insert_with(|| Motion::at(slot.x, slot.y));
            }
            self.floating = Some(key);
            self.animating = crate::ui::hover::animations_on();
        }
        self.update_drag_order(area);
    }

    fn on_press_end(&mut self, let_go: bool, ctx: &mut Ctx) -> bool {
        let Some(drag) = self.drag.take() else { return false };
        if !drag.active {
            if let_go
                && let Some(area) = self.area
                && tile(drag.index, self.tiles.len(), area).contains(drag.pointer.0, drag.pointer.1)
            {
                self.open_tile(drag.index, ctx);
            }
            return false;
        }
        let animate = crate::ui::hover::animations_on();
        self.floating = Some(drag.key);
        self.animating = animate;
        if !let_go {
            self.restore_order(&drag.before);
            return true;
        }
        let shown: Vec<String> = self.tiles.iter().map(|item| item.key.clone()).collect();
        if shown != drag.before {
            let order = reordered(&ctx.cfg.ai.order, &shown);
            let toml = crate::settings::edit::toml_array(&order);
            match crate::settings::edit::save_key("ai", "order", &toml) {
                Ok(_) => {
                    crate::settings::window::reread();
                    ctx.tx.send(AppEvent::ConfigChanged);
                }
                Err(err) => crate::log::debug(&err.to_string()),
            }
        }
        true
    }

    fn draw(&mut self, p: &mut Painter, view: RectF, hits: &mut Vec<HitRegion>) {
        let now = limits::now();
        let agents = agents::for_tab(&self.agents);
        let agents_h = agents::height(&agents);
        let limits_h = self.cards_h(p, view.w, now);
        let between = if agents_h > 0.0 && limits_h > 0.0 { GAP } else { 0.0 };
        let cards_h = agents_h + between + limits_h;
        let (tiles, content) = below(view, cards_h, self.tiles.len());
        // Half a point is no reason to scroll.
        let scrolls = content > view.h + 0.5;
        self.scroll = if scrolls { self.scroll.clamp(0.0, content - view.h) } else { 0.0 };
        self.view = Some(view);
        let first_hit = hits.len();
        if scrolls {
            crate::ui::scroll::report(view, self.scroll, content, false, WHEEL_STEP);
            p.push_clip(view);
        }
        let top = RectF { y: view.y - self.scroll, h: agents_h, ..view };
        agents::draw(p, top, &agents, hits);
        let top = RectF { y: top.y + agents_h + between, h: limits_h, ..view };
        if !self.plans.is_empty() {
            Cards { plans: &self.plans, cfg: &self.limits, now }.draw(p, &mut self.brands, top);
        } else if limits_h > 0.0 {
            cards::draw_empty(p, top, hits);
        }
        self.draw_tiles(p, RectF { y: tiles.y - self.scroll, ..tiles }, hits);
        if scrolls {
            p.pop_clip();
            // What is scrolled out of view must not take clicks.
            let seen = hits.split_off(first_hit).into_iter().filter_map(|h| Some(HitRegion { rect: within(h.rect, view)?, ..h }));
            for h in seen {
                // Half in sight, its name may not be.
                if let Action::Ai(i) = h.action {
                    p.call(h.rect, &self.tiles[i].name, None);
                }
                hits.push(h);
            }
        }
    }

    fn tall_size(&self, what: Tall, room: (f32, f32)) -> Option<(f32, f32)> {
        (what == Tall::Limits).then(|| super::tall::size(&self.plans, room))
    }

    fn draw_tall(&mut self, p: &mut Painter, area: RectF, what: Tall, hits: &mut Vec<HitRegion>) {
        if what == Tall::Limits {
            self.scroll = super::tall::draw(p, &mut self.brands, area, &self.plans, &self.limits, self.scroll, hits);
        }
    }

    fn on_action(&mut self, action: &Action, ctx: &mut Ctx) -> bool {
        match action {
            Action::Ai(index) => self.open_tile(*index, ctx),
            Action::Limits(LimitsAction::Open) => {
                self.asked = true;
                self.scroll = 0.0;
                return true;
            }
            Action::Limits(LimitsAction::Agent(id)) => {
                let link = agents::link(id);
                if !link.is_empty() {
                    system::open(&link);
                    ctx.tx.send(AppEvent::CloseIsland);
                }
            }
            _ => {}
        }
        false
    }

    fn on_event(&mut self, event: &AppEvent, ctx: &mut Ctx) -> bool {
        match event {
            // The closed island needn't be drawn again for them.
            AppEvent::LimitsChanged | AppEvent::ConfigChanged => self.take_plans(&ctx.cfg.limits) && self.open,
            AppEvent::Agents(now) => {
                let before = std::mem::replace(&mut self.agents, now.clone());
                // Closed, only the sign changes.
                if self.open { before != *now } else { agents::sign(&before) != agents::sign(now) }
            }
            _ => false,
        }
    }

    fn strip_indicator(&self) -> Option<crate::panels::StripIndicator> {
        agents::sign(&self.agents)
    }
}

/// The part of `r` that is inside `view`; `None` when hardly any is.
fn within(r: RectF, view: RectF) -> Option<RectF> {
    let (top, bottom) = (r.y.max(view.y), (r.y + r.h).min(view.y + view.h));
    (bottom - top >= 6.0).then_some(RectF { y: top, h: bottom - top, ..r })
}

impl AiPanel {
    /// The tiles, over all of `area`.
    fn draw_tiles(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        if self.area.is_some_and(|prev| !same_area(prev, area)) {
            self.motion.clear();
            self.floating = self.drag.as_ref().filter(|drag| drag.active).map(|drag| drag.key.clone());
        }
        self.area = Some(area);

        let animate = crate::ui::hover::animations_on();
        let now = Instant::now();
        self.step_motion(area, now, animate);

        let count = self.tiles.len();
        let is_dragging = self.drag.as_ref().is_some_and(|drag| drag.active);
        let floating_key = self.floating.clone();

        if let Some(drag) = self.drag.as_ref().filter(|drag| drag.active) {
            let lift = self.motion.get(&drag.key).map_or(1.0, |state| state.lift.value(now)).clamp(0.0, 1.0);
            if lift > 0.01 && drag.index < count {
                // Where it will land.
                let slot = tile(drag.index, count, area);
                p.round_rect(slot, RADIUS, p.theme.accent.alpha(0.18 * lift));
                p.round_rect_stroke(slot, RADIUS, 2.0, p.theme.accent.alpha(lift));
            }
        }

        let mut floating_draw: Option<(usize, RectF, f32)> = None;
        for idx in 0..count {
            let slot = tile(idx, count, area);
            let key = &self.tiles[idx].key;
            let (rect, lift) = match self.motion.get(key) {
                Some(state) => (RectF { x: state.x.value(now), y: state.y.value(now), w: slot.w, h: slot.h }, state.lift.value(now)),
                None => (slot, 0.0),
            };
            if floating_key.as_deref() == Some(key.as_str()) {
                floating_draw = Some((idx, rect, lift));
            } else {
                let item = self.tiles[idx].clone();
                self.draw_tile(p, &item, rect, lift);
            }
            if !is_dragging {
                hits.push(HitRegion { rect: slot, action: Action::Ai(idx), drag: false });
            }
        }

        if let Some((idx, rect, lift)) = floating_draw {
            let item = self.tiles[idx].clone();
            self.draw_tile(p, &item, rect, lift);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: RectF = RectF { x: 0.0, y: 0.0, w: 528.0, h: 202.0 };

    /// With every assistant there is switched on.
    fn all() -> AiPanel {
        AiPanel { tiles: tiles(&crate::config::AiCfg { hidden: Vec::new(), ..Default::default() }), ..Default::default() }
    }

    #[test]
    fn every_assistant_has_a_tile_of_its_own_with_room_for_its_name() {
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("ai", 528, 202, |p| {
            all().draw(p, AREA, &mut hits);
            let st = TextStyle { size: 11.0, weight: 600, ..TextStyle::default() };
            for link in &super::super::LINKS {
                assert!(p.text_width(link.name, &st) <= tile(0, super::super::LINKS.len(), AREA).w, "{}", link.name);
                assert!(link.url.starts_with("https://"));
            }
        });
        assert_eq!(hits.len(), super::super::LINKS.len());
        let last = hits.last().unwrap().rect;
        assert!(last.x + last.w <= AREA.w + 0.01 && last.y + last.h <= AREA.h + 0.01);
    }

    #[test]
    fn dragging_across_slots_reorders_tiles_and_keeps_gap_hysteresis() {
        let count = super::super::LINKS.len();
        let first = tile(0, count, AREA);
        let second = tile(1, count, AREA);
        let gap_x = first.x + first.w + GAP / 2.0;
        let mid_y = first.y + first.h / 2.0;
        assert_eq!(target_slot(gap_x, mid_y, 0, count, AREA), 0);
        assert_eq!(target_slot(second.x + second.w / 2.0, mid_y, 0, count, AREA), 1);

        let second_row = tile(COLUMNS + 2, count, AREA);
        assert_eq!(
            target_slot(second_row.x + second_row.w / 2.0, second_row.y + second_row.h / 2.0, 0, count, AREA),
            COLUMNS + 2
        );
        assert_eq!(target_slot(AREA.w + 40.0, AREA.h + 40.0, 0, count, AREA), count - 1);
        let last_partial = tile(14, 15, AREA);
        assert_eq!(target_slot(last_partial.x + last_partial.w + 50.0, last_partial.y + last_partial.h / 2.0, 0, 15, AREA), 14);
    }

    #[test]
    fn displaced_tiles_glide_smoothly_and_settle_to_rest() {
        let mut panel = all();
        panel.area = Some(AREA);
        let count = panel.tiles.len();
        let first = tile(0, count, AREA);
        let third = tile(2, count, AREA);
        let start = (first.x + first.w / 2.0, first.y + first.h / 2.0);
        let before: Vec<String> = panel.tiles.iter().map(|item| item.key.clone()).collect();

        panel.drag = Some(Drag {
            key: before[0].clone(),
            index: 0,
            before: before.clone(),
            origin: start,
            grab: (first.w / 2.0, first.h / 2.0),
            pointer: start,
            active: false,
        });

        panel.on_press_move(start.0 + 2.0, start.1 + 1.0);
        assert!(!panel.drag.as_ref().unwrap().active);
        assert_eq!(panel.tiles[0].key, before[0]);

        panel.on_press_move(third.x + third.w / 2.0, third.y + third.h / 2.0);
        assert!(panel.drag.as_ref().unwrap().active);
        assert_eq!(panel.tiles[2].key, before[0]);
        assert_eq!(panel.tiles[0].key, before[1]);

        let start = Instant::now();
        let after = |ms: u64| start + std::time::Duration::from_millis(ms);
        panel.step_motion(AREA, start, true);
        let shifted = panel.motion[&before[1]].x.value(after(30));
        assert!(shifted > first.x && shifted < tile(1, count, AREA).x, "{shifted}");
        let lifted = panel.motion[&before[0]].lift.value(after(30));
        assert!(lifted > 0.0 && lifted < 1.0, "{lifted}");
        assert!(panel.tick_ms().is_some());

        panel.drag = None;
        panel.step_motion(AREA, after(30), true);
        assert!(panel.tick_ms().is_some(), "it goes on to its place");
        panel.step_motion(AREA, after(3000), true);
        assert!(panel.tick_ms().is_none());
        assert!(panel.floating.is_none());
        assert!(panel.motion.is_empty());
    }

    #[test]
    fn cancelling_a_drag_restores_the_previous_order() {
        let mut panel = all();
        panel.area = Some(AREA);
        let count = panel.tiles.len();
        let first = tile(0, count, AREA);
        let second = tile(1, count, AREA);
        let before: Vec<String> = panel.tiles.iter().map(|item| item.key.clone()).collect();
        panel.drag = Some(Drag {
            key: before[0].clone(),
            index: 0,
            before: before.clone(),
            origin: (first.x + first.w / 2.0, first.y + first.h / 2.0),
            grab: (first.w / 2.0, first.h / 2.0),
            pointer: (first.x + first.w / 2.0, first.y + first.h / 2.0),
            active: false,
        });
        panel.on_press_move(second.x + second.w / 2.0, second.y + second.h / 2.0);
        assert_eq!(panel.tiles[1].key, before[0]);
        panel.cancel_drag();
        assert_eq!(panel.tiles.iter().map(|item| item.key.clone()).collect::<Vec<_>>(), before);
    }

    fn with(plans: Vec<Plan>) -> AiPanel {
        AiPanel { plans, ..all() }
    }

    /// Draws a panel that lives longer than the picture. Its logos may not:
    /// let go of after the device they were made for, they crash Direct2D now
    /// and then.
    fn draw_once(panel: &mut AiPanel, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        panel.draw(p, area, hits);
        panel.brands = Brands::default();
    }

    #[test]
    fn a_tile_keeps_its_logo_and_name_inside_at_every_height() {
        for h in [TILE_MIN, 47.0, 52.0, 60.0, TILE_FULL, 96.0, 202.0] {
            let (logo, space) = tile_look(h);
            assert!(logo + space + LABEL_H <= h, "{h}: {logo} {space}");
        }
        assert_eq!(tile_look(96.0), (LOGO, SPACE), "as it was without the cards");
        // Three in one row, over the whole tab.
        assert_eq!(tile_look(198.0), (LOGO_MOST, SPACE));
    }

    #[test]
    fn the_cards_never_cover_a_tile_and_what_doesnt_fit_scrolls() {
        for (w, h) in [(464.0, 138.0), (504.0, 198.0), (744.0, 298.0)] {
            let area = RectF { x: 16.0, y: 46.0, w, h };
            for n in 1..=super::super::MAX_TILES {
                assert_eq!(below(area, 0.0, n), (area, h), "no cards: nothing changes");
                for cards in [60.0, 93.0, 130.0, 260.0] {
                    let (tiles, content) = below(area, cards, n);
                    let (first, last) = (tile(0, n, tiles), tile(n - 1, n, tiles));
                    assert!(first.y >= area.y + cards + GAP - 0.01 && last.h >= TILE_MIN - 0.01);
                    assert!(last.y + last.h <= area.y + content + 0.01 && content >= h - 0.01);
                }
            }
        }
        // Two accounts and the usual fourteen tiles need no scrolling.
        assert_eq!(below(RectF { x: 0.0, y: 0.0, w: 504.0, h: 198.0 }, 93.0, 14).1, 198.0);
    }

    #[test]
    fn tiles_scrolled_out_of_view_take_no_clicks() {
        use limits::samples::{claude, codex, cursor};
        let view = RectF { x: 0.0, y: 0.0, w: 464.0, h: 138.0 };
        let mut panel = with(vec![claude(), codex(), cursor()]);
        let mut hits = Vec::new();
        crate::ui::painter::shot::take("ai-scrolled", 464, 138, |p| draw_once(&mut panel, p, view, &mut hits));
        let seen = crate::ui::scroll::take().expect("it scrolls");
        assert!(seen.max() > 0.0 && hits.len() < panel.tiles.len());
        assert!(hits.iter().all(|h| h.rect.y >= view.y && h.rect.y + h.rect.h <= view.y + view.h + 0.01));
        panel.scroll = 1.0e6;
        hits.clear();
        crate::ui::painter::shot::take("ai-scrolled-end", 464, 138, |p| draw_once(&mut panel, p, view, &mut hits));
        assert_eq!(crate::ui::scroll::take().map(|s| s.offset), Some(seen.max()));
        assert!(hits.iter().any(|h| h.action == Action::Ai(panel.tiles.len() - 1)));
        assert!(panel.tick_ms().is_some(), "the times on the cards move on");
    }

    #[test]
    fn agents_that_wait_stand_above_the_cards_and_nothing_overlaps() {
        use limits::samples::claude;
        let mut panel = AiPanel { agents: agents::samples::some(), ..with(vec![claude()]) };
        let mut hits = Vec::new();
        let view = RectF { x: 0.0, y: 0.0, w: 504.0, h: 298.0 };
        crate::ui::painter::shot::take("ai-agents", 504, 298, |p| draw_once(&mut panel, p, view, &mut hits));
        let to = |id: &str| hits.iter().position(|h| h.action == Action::Limits(LimitsAction::Agent(id.into())));
        assert!(to("2") < to("4") && to("4") < to("1") && to("2").is_some() && to("3").is_none(), "what waits comes first, what is done not at all");
        let first_tile = hits.iter().find(|h| h.action == Action::Ai(0)).unwrap().rect;
        let last = hits[to("1").unwrap()].rect;
        assert!(last.y + last.h <= first_tile.y);
        assert!(panel.strip_indicator().is_some());
    }

    #[test]
    fn clicked_on_the_dock_a_tab_without_limits_says_why() {
        let mut panel = with(Vec::new());
        let draw = |panel: &mut AiPanel| {
            let mut hits = Vec::new();
            crate::ui::painter::shot::take("ai-empty", 528, 202, |p| draw_once(panel, p, AREA, &mut hits));
            hits.iter().any(|h| h.action == Action::Limits(LimitsAction::Settings))
        };
        assert!(!draw(&mut panel));
        panel.asked = true;
        assert!(draw(&mut panel));
    }

    #[test]
    fn a_screen_reader_finds_a_name_for_everything() {
        use crate::access::names::check::read;
        let mut panel = AiPanel { agents: agents::samples::some(), ..with(vec![limits::samples::claude(), limits::samples::codex()]) };
        let all = read("ai", (528, 298), |p, area, hits| draw_once(&mut panel, p, area, hits));
        assert!(all.len() > 4, "{all:?}");
    }

    #[test]
    #[ignore = "a picture for the README"]
    fn picture_ai() {
        use limits::samples::{claude, codex};
        crate::ui::painter::shot::tab(PanelId::Ai, |p, area, hits| with(vec![claude(), codex()]).draw(p, area, hits));
    }

    /// As it is at first, with three assistants: alone, and below one and two plans.
    /// NP_LANG, NP_THEME.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_ai_first() {
        use limits::samples::{claude, codex};
        crate::ui::painter::shot::language();
        for (name, plans) in [("none", Vec::new()), ("one", vec![claude()]), ("two", vec![claude(), codex()])] {
            let mut panel = AiPanel { plans, ..Default::default() };
            crate::ui::painter::shot::tab_as(&format!("ai-first-{name}"), PanelId::Ai, |p, area, hits| draw_once(&mut panel, p, area, hits));
        }
    }

    /// Without accounts, asked for and not, and with one to four of them.
    /// NP_LANG: in another language.
    #[test]
    #[ignore = "pictures to look at"]
    fn picture_ai_limits() {
        use limits::samples::{claude, codex, cursor};
        crate::ui::painter::shot::language();
        let mut asked = with(Vec::new());
        asked.asked = true;
        let used = Ai { count: smooth_core::config::Count::Used, ..Ai::default() };
        let mut end = with(vec![claude(), codex(), cursor()]);
        end.scroll = 1.0e6;
        let all = [
            ("none", with(Vec::new())),
            ("none-asked", asked),
            ("one", with(vec![claude()])),
            ("two", with(vec![claude(), codex()])),
            ("two-used", AiPanel { limits: used, ..with(vec![claude(), codex()]) }),
            ("three", with(vec![claude(), codex(), cursor()])),
            ("three-end", end),
            ("four", with(vec![claude(), codex(), cursor(), claude()])),
            ("agents", AiPanel { agents: agents::samples::some(), ..with(vec![claude(), codex()]) }),
            ("agents-only", AiPanel { agents: agents::samples::some(), ..with(Vec::new()) }),
        ];
        for (name, mut panel) in all {
            crate::ui::painter::shot::tab_as(&format!("limits-{name}"), PanelId::Ai, |p, area, hits| draw_once(&mut panel, p, area, hits));
        }
    }
}
