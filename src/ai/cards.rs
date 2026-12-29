//! The cards of the AI plans, above the tiles of the AI tab: for each account
//! its limits as bars, when they start over, and when they run out before that.
//!
//! From Smooth (GPL-3.0-only), changed since.

use smooth_core::config::Ai;
use smooth_core::usage::{Plan, Window};

use super::limits::{self, LimitsAction};
use crate::config::{Rgba, Theme};
use crate::i18n::{tr, trf};
use crate::layout::RectF;
use crate::ui::brand::{Brand, Brands};
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::{Align, Painter, TextStyle};
use crate::ui::parts::{self, Kind};
use crate::ui::room::{self, Room, centred};

/// As the tiles below them.
pub const GAP: f32 = 6.0;
const PAD_X: f32 = 12.0;
const PAD_TOP: f32 = 9.0;
const PAD_BOTTOM: f32 = 10.0;
/// The logo, the name and how old the numbers are.
const HEAD: f32 = 18.0;
const HEAD_GAP: f32 = 4.0;
const LOGO: f32 = 16.0;
const LOGO_GAP: f32 = 7.0;
/// A limit: its line of words, its bar, and lines below that.
const LINE: f32 = 15.0;
const BAR_GAP: f32 = 3.0;
const BAR: f32 = 5.0;
const NOTE: f32 = 13.0;
const SPARE_GAP: f32 = 5.0;
/// Between limits, one under the other and side by side.
const APART: f32 = 6.0;
const BESIDE: f32 = 18.0;
/// The narrowest a card and a limit may get.
const CARD_MIN: f32 = 140.0;
const LIMIT_MIN: f32 = 140.0;

/// The card that says why there are none.
pub const EMPTY_H: f32 = 64.0;
const GLYPH_LIMITS: char = '\u{E945}';
const BUTTON_H: f32 = 28.0;

/// How many of `n` stand side by side in `w`: four as two by two.
fn columns(n: usize, w: f32, gap: f32, least: f32) -> usize {
    let most = if n == 4 { 2 } else { n.clamp(1, 3) };
    most.min(((w + gap) / (least + gap)) as usize).max(1)
}

/// The colour of a limit that is nearly used up, `used` in per cent.
fn alarm(theme: &Theme, used: f32) -> Option<Rgba> {
    let c = theme.load(used / 100.0);
    (c != theme.accent).then_some(c)
}

/// When a limit starts over, if anybody said.
pub(super) fn starts_over(w: &Window, now: i64) -> Option<String> {
    match w.resets_at - now {
        _ if w.resets_at == 0 => None,
        left @ 1.. => Some(trf("resets in {}", &[&limits::span(left)])),
        _ => Some(tr("just reset").into()),
    }
}

/// In how many seconds it is used up, if that comes first. Old numbers say
/// nothing about how it goes on.
pub(super) fn runs_out(p: &Plan, w: &Window, now: i64) -> Option<i64> {
    let fresh = now - p.seen <= limits::FRESH;
    w.runs_out(now).filter(|_| fresh && w.used < 99.5)
}

fn runs_out_words(secs: i64) -> String {
    trf("runs out in {}", &[&limits::span(secs)])
}

/// The limit that is used up first, by its place, and in how many seconds.
pub(super) fn first_out(p: &Plan, now: i64) -> Option<(usize, i64)> {
    let all = p.windows.iter().enumerate().filter_map(|(i, w)| Some((i, runs_out(p, &w.current(now), now)?)));
    all.min_by_key(|(_, secs)| *secs)
}

/// Resets that can still be used.
pub(super) fn spare_words(n: u32) -> String {
    if n == 1 { tr("1 reset left to use").to_string() } else { trf("{} resets left to use", &[&n]) }
}

fn name(color: Rgba) -> TextStyle {
    TextStyle { size: 12.5, weight: 600, color, ..TextStyle::default() }
}

fn small(color: Rgba) -> TextStyle {
    TextStyle { size: 11.0, color, ..TextStyle::default() }
}

fn share(color: Rgba) -> TextStyle {
    TextStyle { size: 11.5, weight: 600, color, align: Align::Right, ..TextStyle::default() }
}

fn label(color: Rgba) -> TextStyle {
    TextStyle { size: 11.5, color, ..TextStyle::default() }
}

/// Where a line below a bar goes, `y` its top. A little taller than its step:
/// Vietnamese has marks below its letters.
fn note_line(r: RectF, y: f32) -> RectF {
    RectF { y: y - 2.0, h: NOTE + 4.0, ..r }
}

/// The cards of these accounts at one moment.
pub struct Cards<'a> {
    pub plans: &'a [Plan],
    pub cfg: &'a Ai,
    pub now: i64,
}

/// How one card is laid out.
struct Layout {
    /// Limits side by side.
    beside: usize,
    limit_w: f32,
    /// There is room for the reset time in a limit's first line, whatever it
    /// says: a card must not change its height with every minute.
    inline: bool,
    /// And beside the name for when the first of them runs out.
    in_head: bool,
    height: f32,
}

impl Cards<'_> {
    fn card_w(&self, w: f32) -> (usize, f32) {
        let n = columns(self.plans.len(), w, GAP, CARD_MIN);
        (n, (w - GAP * (n - 1) as f32) / n as f32)
    }

    fn limit_h(&self, plan: &Plan, w: &Window, inline: bool, in_head: bool) -> f32 {
        let below = usize::from(!inline && starts_over(w, self.now).is_some()) + usize::from(!in_head && runs_out(plan, w, self.now).is_some());
        LINE + BAR_GAP + BAR + below as f32 * NOTE
    }

    fn layout(&self, p: &Painter, plan: &Plan, card_w: f32) -> Layout {
        let inner = card_w - 2.0 * PAD_X;
        let beside = columns(plan.windows.len(), inner, BESIDE, LIMIT_MIN);
        let limit_w = (inner - BESIDE * (beside - 1) as f32) / beside as f32;
        let ink = p.theme.text;
        let widest = |st: TextStyle, s: &mut dyn Iterator<Item = String>| s.map(|s| p.text_width(&s, &st)).fold(0.0, f32::max);
        let names = widest(label(ink), &mut plan.windows.iter().map(limits::window_name));
        const LONGEST: i64 = 23 * 3600 + 59 * 60;
        let times = p.text_width(&trf("resets in {}", &[&limits::span(LONGEST)]), &small(ink));
        let shares = p.text_width(&limits::percent(self.cfg, 58.0), &share(ink));
        let inline = names + times + shares + 3.0 * 8.0 <= limit_w;
        let in_head = LOGO + LOGO_GAP + p.text_width(&plan.name, &name(ink)) + 10.0 + p.text_width(&runs_out_words(LONGEST), &small(ink)) <= inner;
        let rows: Vec<f32> = plan.windows.chunks(beside).map(|r| r.iter().map(|w| self.limit_h(plan, &w.current(self.now), inline, in_head)).fold(0.0, f32::max)).collect();
        let spare = if plan.spare > 0 { SPARE_GAP + NOTE } else { 0.0 };
        let height = PAD_TOP + HEAD + HEAD_GAP + rows.iter().sum::<f32>() + APART * rows.len().saturating_sub(1) as f32 + spare + PAD_BOTTOM;
        Layout { beside, limit_w, inline, in_head, height }
    }

    /// How tall they are together in this width.
    pub fn height(&self, p: &Painter, w: f32) -> f32 {
        let (n, card_w) = self.card_w(w);
        let rows = self.plans.chunks(n).map(|r| r.iter().map(|plan| self.layout(p, plan, card_w).height).fold(0.0, f32::max));
        rows.fold(-GAP, |sum, h| sum + GAP + h).max(0.0)
    }

    /// Draws them from the top of `area` down.
    pub fn draw(&self, p: &mut Painter, brands: &mut Brands, area: RectF) {
        let (n, card_w) = self.card_w(area.w);
        let mut y = area.y;
        for row in self.plans.chunks(n) {
            let laid: Vec<Layout> = row.iter().map(|plan| self.layout(p, plan, card_w)).collect();
            let h = laid.iter().map(|l| l.height).fold(0.0, f32::max);
            for (i, (plan, l)) in row.iter().zip(&laid).enumerate() {
                self.card(p, brands, plan, l, RectF { x: area.x + i as f32 * (card_w + GAP), y, w: card_w, h });
            }
            y += h + GAP;
        }
    }

    fn card(&self, p: &mut Painter, brands: &mut Brands, plan: &Plan, l: &Layout, r: RectF) {
        let theme = p.theme.clone();
        parts::card(p, r);
        let inner = RectF { x: r.x + PAD_X, y: r.y + PAD_TOP, w: r.w - 2.0 * PAD_X, h: r.h - PAD_TOP - PAD_BOTTOM };
        let first = first_out(plan, self.now).filter(|_| l.in_head);
        self.head(p, brands, plan, first.map(|(_, secs)| secs), RectF { h: HEAD, ..inner });
        let mut y = inner.y + HEAD + HEAD_GAP;
        for (at, row) in plan.windows.chunks(l.beside).enumerate() {
            let mut h: f32 = 0.0;
            for (i, w) in row.iter().enumerate() {
                let w = w.current(self.now);
                let lh = self.limit_h(plan, &w, l.inline, l.in_head);
                // Its name has the colour of what the head says about it.
                let meant = first.is_some_and(|(i_out, _)| i_out == at * l.beside + i);
                self.limit(p, plan, &w, l, meant, RectF { x: inner.x + i as f32 * (l.limit_w + BESIDE), y, w: l.limit_w, h: lh });
                h = h.max(lh);
            }
            y += h + APART;
        }
        if plan.spare > 0 {
            p.text(&spare_words(plan.spare), note_line(inner, y - APART + SPARE_GAP), &small(theme.dim()));
        }
    }

    /// `out`: in how many seconds the first limit runs out, if that is said here.
    fn head(&self, p: &mut Painter, brands: &mut Brands, plan: &Plan, out: Option<i64>, r: RectF) {
        let theme = p.theme.clone();
        let logo = RectF { x: r.x, y: r.y + (r.h - LOGO) / 2.0, w: LOGO, h: LOGO };
        draw_logo(p, brands, &plan.maker, logo);
        let mut right = r.x + r.w;
        let old = self.now - plan.seen;
        let said = match out {
            Some(secs) => Some((runs_out_words(secs), theme.warn())),
            None => (old > limits::FRESH).then(|| (limits::age(old), theme.dim())),
        };
        if let Some((words, color)) = said {
            let st = TextStyle { align: Align::Right, ..small(color) };
            let w = (p.text_width(&words, &st).ceil() + 1.0).min(r.w * 0.7);
            p.text(&words, RectF { x: right - w, w, ..r }, &st);
            right -= w + 8.0;
        }
        let name = name(theme.text);
        let x = logo.x + LOGO + LOGO_GAP;
        let w = (p.text_width(&plan.name, &name).ceil() + 1.0).min(right - x);
        p.text(&plan.name, RectF { x, w, ..r }, &name);
        // Whose service it is, where the name doesn't say it and there is room.
        let maker = small(theme.dim());
        let rest = right - x - w - 6.0;
        if plan.name != plan.maker && p.text_width(&plan.maker, &maker) <= rest {
            p.text(&plan.maker, RectF { x: x + w + 6.0, w: rest, ..r }, &maker);
        }
    }

    /// `w`: as it is now. `meant`: the head says when it runs out.
    fn limit(&self, p: &mut Painter, plan: &Plan, w: &Window, l: &Layout, meant: bool, r: RectF) {
        let theme = p.theme.clone();
        let alarm = alarm(&theme, w.used);
        let line = RectF { h: LINE, ..r };
        let words = limits::percent(self.cfg, w.used);
        let st = share(alarm.unwrap_or(theme.text));
        let share_w = (p.text_width(&words, &st).ceil() + 1.0).min(r.w);
        p.text(&words, RectF { x: r.x + r.w - share_w, w: share_w, ..line }, &st);
        let mut room = r.w - share_w - 8.0;
        let over = starts_over(w, self.now);
        if let Some(over) = over.as_ref().filter(|_| l.inline) {
            let st = TextStyle { align: Align::Right, ..small(theme.dim()) };
            let over_w = (p.text_width(over, &st).ceil() + 1.0).min(room);
            p.text(over, RectF { x: r.x + room - over_w, w: over_w, ..line }, &st);
            room -= over_w + 8.0;
        }
        p.text(&limits::window_name(w), RectF { w: room.max(0.0), ..line }, &label(if meant { theme.warn() } else { theme.text }));

        let bar = RectF { x: r.x, y: line.y + LINE + BAR_GAP, w: r.w, h: BAR };
        // With nothing left the empty part is all there is to see, so it says it too.
        p.round_rect(bar, BAR / 2.0, theme.load_track(w.used / 100.0));
        let shown = self.cfg.shown(w.used / 100.0).clamp(0.0, 1.0);
        if shown > 0.0 {
            p.round_rect(RectF { w: (bar.w * shown).max(BAR), ..bar }, BAR / 2.0, alarm.unwrap_or(theme.accent));
        }
        // Where it would be if it were used evenly.
        if let Some(gone) = w.gone(self.now) {
            let x = (bar.x + bar.w * self.cfg.shown(gone)).clamp(bar.x + 1.0, bar.x + bar.w - 3.0);
            p.round_rect(RectF { x, y: bar.y - 2.0, w: 2.0, h: BAR + 4.0 }, 1.0, theme.dim());
        }

        let mut y = bar.y + BAR + 1.0;
        let out = runs_out(plan, w, self.now).filter(|_| !l.in_head).map(runs_out_words);
        for (words, color) in [(over.filter(|_| !l.inline), theme.dim()), (out, theme.warn())] {
            if let Some(words) = words {
                p.text(&words, note_line(r, y), &small(color));
                y += NOTE;
            }
        }
    }
}

/// The logo of a service, where there is one.
fn brand(maker: &str) -> Option<Brand> {
    const KNOWN: [(&str, Brand); 9] = [
        ("claude", Brand::Claude),
        ("codex", Brand::ChatGpt),
        ("chatgpt", Brand::ChatGpt),
        ("gemini", Brand::Gemini),
        ("copilot", Brand::Copilot),
        ("grok", Brand::Grok),
        ("deepseek", Brand::DeepSeek),
        ("mistral", Brand::Mistral),
        ("kimi", Brand::Kimi),
    ];
    KNOWN.iter().find(|(name, _)| maker.eq_ignore_ascii_case(name)).map(|(_, b)| *b)
}

/// The logo of the service `maker`, or its first letter.
pub(super) fn draw_logo(p: &mut Painter, brands: &mut Brands, maker: &str, r: RectF) {
    match brand(maker) {
        Some(b) => brands.draw(p, b, r),
        None => parts::letter(p, r, maker),
    }
}

/// Why there is nothing to see, and where to change that.
pub fn draw_empty(p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
    parts::card(p, r);
    let mut a = Room(room::inset(r, PAD_X, 0.0));
    let ink = p.theme.dim();
    p.icon(GLYPH_LIMITS, a.left(24.0), 16.0, ink);
    a.left(10.0);
    let words = tr("Settings");
    let w = parts::button_width(p, None, words).min(r.w * 0.35);
    let b = centred(a.right(w), w, BUTTON_H);
    a.right(12.0);
    parts::button(p, b, Kind::Normal, None, words);
    hits.push(HitRegion { rect: b, action: Action::Limits(LimitsAction::Settings), drag: false });
    let (title, why) = (name(p.theme.text), TextStyle { ellipsis: false, ..small(p.theme.dim()) });
    p.text(tr("No AI limits yet"), RectF { y: r.y + 9.0, h: 17.0, ..a.0 }, &title);
    p.text(tr("They show here once Codex, the Claude app or Claude Code was used on this PC."), RectF { y: r.y + 27.0, h: 28.0, ..a.0 }, &why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::painter::shot;
    use limits::samples::{claude, codex, cursor};

    #[test]
    fn up_to_three_accounts_stand_side_by_side_and_four_two_by_two() {
        let of = |n| columns(n, 504.0, GAP, CARD_MIN);
        assert_eq!([of(0), of(1), of(2), of(3), of(4), of(5), of(9)], [1, 1, 2, 3, 2, 3, 3]);
        assert_eq!((columns(3, 464.0, GAP, CARD_MIN), columns(3, 300.0, GAP, CARD_MIN), columns(3, 90.0, GAP, CARD_MIN)), (3, 2, 1));
    }

    #[test]
    fn old_numbers_say_nothing_about_the_pace() {
        let mut p = codex();
        let now = limits::now();
        assert!(runs_out(&p, &p.windows[0], now).is_some_and(|s| s > 0));
        assert_eq!(first_out(&p, now).map(|(i, _)| i), Some(0));
        assert_eq!(runs_out(&p, &p.windows[1], now), None, "that one lasts");
        p.seen = now - limits::FRESH - 60;
        assert_eq!((runs_out(&p, &p.windows[0], now), first_out(&p, now)), (None, None));
        let used_up = Window { used: 100.0, ..p.windows[0].clone() };
        p.seen = now;
        assert_eq!(runs_out(&p, &used_up, now), None, "it has");
    }

    #[test]
    fn a_reset_is_only_said_when_somebody_knows_it() {
        let w = |resets_at| Window { label: String::new(), used: 1.0, resets_at, length: 3600 };
        assert_eq!((starts_over(&w(0), 100), starts_over(&w(3700), 100), starts_over(&w(100), 100)), (None, Some("resets in 1 h".into()), Some("just reset".into())));
    }

    #[test]
    fn everything_stays_inside_its_card_at_every_width() {
        let cfg = Ai::default();
        let now = limits::now();
        for plans in [vec![claude()], vec![claude(), codex()], vec![claude(), codex(), cursor()], vec![cursor(), cursor(), cursor(), cursor()]] {
            for w in [464u32, 504, 744] {
                shot::take("limits-cards", w, 300, |p| {
                    let c = Cards { plans: &plans, cfg: &cfg, now };
                    let (n, card_w) = c.card_w(w as f32);
                    assert!(n as f32 * card_w + (n - 1) as f32 * GAP <= w as f32 + 0.01);
                    let total = c.height(p, w as f32);
                    for plan in &plans {
                        let l = c.layout(p, plan, card_w);
                        // One that runs out early isn't taller where there is room beside its name.
                        assert!(!l.in_head || !l.inline || l.beside > 1 || plan.windows.len() != 2 || plan.spare > 0 || l.height == 93.0, "{}", l.height);
                        assert!(l.height <= total + 0.01 && l.limit_w >= 116.0, "{n} beside each other at {w}: {}", l.limit_w);
                        // Its name and its share have room side by side.
                        let ink = p.theme.text;
                        let need = |w: &Window| p.text_width(&limits::percent(&cfg, w.used), &share(ink)) + 8.0;
                        assert!(plan.windows.iter().all(|w| need(w) < l.limit_w * 0.6));
                    }
                    c.draw(p, &mut Brands::default(), RectF { x: 0.0, y: 0.0, w: w as f32, h: total });
                });
            }
        }
        assert_eq!(limits::percent(&cfg, 0.0), "100% left");
    }

    #[test]
    fn a_nearly_used_up_limit_has_a_colour_on_dark_and_on_light() {
        let dark = Theme::default();
        let light = crate::config::palette::glass(false, crate::config::palette::FALLBACK);
        assert_eq!((alarm(&dark, 80.0), alarm(&light, 50.0)), (None, None));
        assert!(alarm(&dark, 81.0) != alarm(&dark, 93.0) && alarm(&dark, 81.0) != alarm(&light, 81.0));
    }
}
