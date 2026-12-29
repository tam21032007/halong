//! The AI plans in a panel above their ring on the dock (`Tall::Limits`): a card
//! for each account, one under the other, with each of its limits as a bar, when
//! that starts over, and whether it runs out before.
//!
//! From Smooth (GPL-3.0-only), changed since.

use smooth_core::config::{Ai, Count};
use smooth_core::usage::{Plan, Window};

use super::cards::{self, draw_logo, first_out, starts_over};
use super::limits::{self, LimitsAction};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::ui::brand::Brands;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, centred};

const W: f32 = 404.0;
const PAD: f32 = 18.0;
/// The title, and what is below it.
const TITLE_H: f32 = 34.0;
const MOST_H: f32 = 620.0;
/// What stands where there are no numbers yet, with its button.
const EMPTY_H: f32 = 210.0;
/// A card: above and below all of it, its head, a limit, a line of words, and
/// the gap to the next.
const CARD_PAD: f32 = 26.0;
const HEAD_H: f32 = 30.0;
const LIMIT_H: f32 = 44.0;
const LINE_H: f32 = 20.0;
const GAP: f32 = 10.0;
const BAR_H: f32 = 7.0;

const GLYPH_GEAR: char = '\u{E713}';
const GLYPH_BOLT: char = '\u{E945}';

fn text(size: f32, weight: u16, color: crate::config::Rgba) -> TextStyle {
    TextStyle { size, weight, color, ..TextStyle::default() }
}

/// With the gap below it. `now`: for whether something is about to run out.
fn card_height(p: &Plan, now: i64) -> f32 {
    let lines = usize::from(first_out(p, now).is_some()) + usize::from(p.spare > 0);
    CARD_PAD + HEAD_H + p.windows.len() as f32 * LIMIT_H + lines as f32 * LINE_H + GAP
}

fn cards_height(plans: &[Plan], now: i64) -> f32 {
    plans.iter().map(|p| card_height(p, now)).sum::<f32>() - GAP
}

/// How large it is, in at most this `room`.
pub fn size(plans: &[Plan], room: (f32, f32)) -> (f32, f32) {
    let below = if plans.is_empty() { EMPTY_H } else { cards_height(plans, limits::now()) };
    (W.min(room.0), (2.0 * PAD + TITLE_H + below).min(MOST_H).min(room.1))
}

/// Draws it, scrolled as far as it can be of `scroll`, which it gives back.
pub fn draw(p: &mut Painter, brands: &mut Brands, area: RectF, plans: &[Plan], cfg: &Ai, scroll: f32, hits: &mut Vec<HitRegion>) -> f32 {
    let mut a = Room(area.inset(PAD));
    let mut head = Room(a.top(TITLE_H));
    head.bottom(TITLE_H - 24.0);
    // The gear's light may go a little over the edge of what is below.
    let gear = RectF { x: head.0.x + head.0.w - 26.0, y: head.0.y - 3.0, w: 30.0, h: 30.0 };
    parts::icon_button(p, gear, GLYPH_GEAR);
    p.call(gear, tr("Settings"), None);
    let settings = |rect: RectF| HitRegion { rect, action: Action::Limits(LimitsAction::Settings), drag: false };
    hits.push(settings(gear));
    head.right(32.0);
    let title = text(15.0, 600, p.theme.text);
    let w = p.text_width(tr("AI limits"), &title).ceil() + 1.0;
    p.text(tr("AI limits"), head.left(w), &title);
    head.left(8.0);
    if plans.is_empty() {
        let foot = a.bottom(36.0);
        parts::empty(p, a.0, GLYPH_BOLT, tr("No AI limits yet"), tr("They show here once Codex, the Claude app or Claude Code was used on this PC."));
        parts::button(p, foot, Kind::Normal, None, tr("Choose sources"));
        hits.push(settings(foot));
        return 0.0;
    }
    let what = if cfg.count == Count::Left { tr("what is left") } else { tr("what is used") };
    p.text(what, RectF { y: head.0.y + 1.0, ..head.0 }, &text(12.5, 400, p.theme.faint()));

    let now = limits::now();
    let view = a.0;
    let total = cards_height(plans, now);
    let scroll = scroll.clamp(0.0, (total - view.h).max(0.0));
    crate::ui::scroll::report(view, scroll, total, false, LIMIT_H * 2.0);
    p.push_clip(view);
    let mut y = view.y - scroll;
    for plan in plans {
        let h = card_height(plan, now);
        if y + h > view.y && y < view.y + view.h {
            card(p, brands, RectF { y, h: h - GAP, ..view }, plan, cfg, now);
        }
        y += h;
    }
    p.pop_clip();
    scroll
}

fn card(p: &mut Painter, brands: &mut Brands, r: RectF, plan: &Plan, cfg: &Ai, now: i64) {
    parts::card(p, r);
    let mut a = Room(room::inset(r, 15.0, CARD_PAD / 2.0));
    let mut head = Room(a.top(HEAD_H));
    head.bottom(HEAD_H - 23.0);
    let logo = centred(head.left(22.0), 22.0, 22.0);
    draw_logo(p, brands, &plan.maker, logo);
    head.left(9.0);
    let old = now - plan.seen;
    if old > limits::FRESH {
        let words = trf("Last seen {}", &[&limits::age(old)]);
        let st = TextStyle { align: Align::Right, ..text(11.5, 400, p.theme.faint()) };
        let w = (p.text_width(&words, &st).ceil() + 1.0).min(head.0.w * 0.6);
        p.text(&words, head.right(w), &st);
        head.right(8.0);
    }
    let name = text(14.0, 600, p.theme.text);
    let w = p.text_width(&plan.name, &name).ceil() + 1.0;
    p.text(&plan.name, head.left(w), &name);
    if plan.name != plan.maker {
        head.left(7.0);
        p.text(&plan.maker, head.0, &text(12.0, 400, p.theme.faint()));
    }
    for w in &plan.windows {
        limit(p, a.top(LIMIT_H), &w.current(now), cfg, now);
    }
    if let Some((i, secs)) = first_out(plan, now) {
        let which = limits::window_name(&plan.windows[i]);
        let words = format!("{which}: {}", trf("at this pace runs out in {}", &[&limits::span(secs)]));
        p.text(&words, a.top(LINE_H), &text(12.0, 400, p.theme.warn()));
    }
    if plan.spare > 0 {
        p.text(&cards::spare_words(plan.spare), a.top(LINE_H), &text(12.0, 400, p.theme.dim()));
    }
}

/// `w`: as it is now.
fn limit(p: &mut Painter, r: RectF, w: &Window, cfg: &Ai, now: i64) {
    let mut a = Room(r);
    let mut line = Room(a.top(20.0));
    let used = w.used / 100.0;
    let shown = cfg.shown(used).clamp(0.0, 1.0);
    let ink = if p.theme.load(used) == p.theme.accent { p.theme.text } else { p.theme.load(used) };
    p.text(&format!("{:.0}%", shown * 100.0), line.right(42.0), &TextStyle { align: Align::Right, ..text(13.0, 600, ink) });
    if let Some(when) = starts_over(w, now) {
        let st = TextStyle { align: Align::Right, ..text(12.0, 400, p.theme.faint()) };
        let width = p.text_width(&when, &st).ceil() + 1.0;
        line.right(6.0);
        p.text(&when, line.right(width), &st);
        line.right(8.0);
    }
    p.text(&limits::window_name(w), line.0, &text(13.0, 400, p.theme.dim()));
    a.top(5.0);
    let bar = a.top(BAR_H);
    // With nothing left the empty part is all there is to see, so it says it too.
    p.round_rect(bar, BAR_H / 2.0, p.theme.load_track(used));
    if shown > 0.0 {
        p.round_rect(RectF { w: (bar.w * shown).max(BAR_H), ..bar }, BAR_H / 2.0, p.theme.load(used));
    }
    // Where it would be if it were used evenly.
    if let Some(gone) = w.gone(now) {
        let x = (bar.x + bar.w * cfg.shown(gone)).clamp(bar.x + 1.0, bar.x + bar.w - 3.0);
        p.round_rect(RectF { x, y: bar.y - 2.0, w: 2.0, h: BAR_H + 4.0 }, 1.0, p.theme.text.alpha(0.55));
    }
}

#[cfg(test)]
mod tests {
    use super::super::limits::samples::{claude, codex, cursor};
    use super::*;
    use crate::ui::painter::shot;

    const ROOM: (f32, f32) = (1920.0, 1000.0);

    #[test]
    fn it_is_as_high_as_its_accounts_and_no_higher_than_smooths() {
        let now = limits::now();
        // Two limits and nothing to say about them.
        assert_eq!(card_height(&claude(), now), 26.0 + 30.0 + 88.0 + 10.0);
        assert_eq!(card_height(&codex(), now) - card_height(&claude(), now), LINE_H, "it runs out early");
        assert_eq!(size(&[claude()], ROOM), (404.0, 36.0 + 34.0 + 144.0));
        assert_eq!(size(&[], ROOM).1, 280.0);
        assert_eq!(size(&[claude(), codex(), cursor(), claude(), codex()], ROOM).1, MOST_H);
        assert_eq!(size(&[claude(), codex()], (1280.0, 200.0)).1, 200.0);
    }

    #[test]
    fn many_accounts_scroll_and_the_gear_stays() {
        let all = [claude(), codex(), cursor(), claude(), codex()];
        let (w, h) = size(&all, ROOM);
        let mut hits = Vec::new();
        shot::take("tall-limits", w as u32, h as u32, |p| {
            let area = RectF { x: 0.0, y: 0.0, w, h };
            let end = draw(p, &mut Brands::default(), area, &all, &Ai::default(), 1.0e6, &mut hits);
            let seen = crate::ui::scroll::take().unwrap();
            assert!(end > 0.0 && (seen.max() - end).abs() < 0.01);
            assert_eq!(draw(p, &mut Brands::default(), area, &all[..1], &Ai::default(), end, &mut hits), 0.0, "fewer of them fit");
        });
        assert!(hits.iter().all(|h| h.action == Action::Limits(LimitsAction::Settings) && h.rect.x + h.rect.w <= w && h.rect.y >= 0.0));
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_tall_limits() {
        shot::language();
        let used = Ai { count: Count::Used, ..Ai::default() };
        for (name, plans, cfg) in [("two", vec![claude(), codex()], Ai::default()), ("three", vec![claude(), codex(), cursor()], used), ("none", vec![], Ai::default())] {
            let (w, h) = size(&plans, ROOM);
            shot::tall(&format!("tall-limits-{name}"), w, h, |p, area| {
                draw(p, &mut Brands::default(), area, &plans, &cfg, 0.0, &mut Vec::new());
            });
        }
    }
}
