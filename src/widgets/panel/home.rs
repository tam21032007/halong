//! The timer's row on Home: a box for any length, the lengths asked for most and
//! the time of focus; while one runs, how much is left of it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::*;
use crate::ui::parts::{self, Kind};

/// How high it is (DIP).
pub(super) const HEIGHT: f32 = 52.0;
const BUTTON_H: f32 = 34.0;
const MINUTES_HERE: [u32; 2] = [5, 15];

impl WidgetsPanel {
    /// Home begins to show the timer, or ends it. Nothing else of the tab is
    /// read for that: the weather would go online.
    pub(super) fn timer_at_home(&mut self, how: AtHome, ctx: &Ctx) {
        self.tx = Some(ctx.tx.clone());
        self.focus_minutes = ctx.cfg.widgets.focus_minutes;
        if how == AtHome::Gone {
            self.stop_typing();
        }
    }

    pub(super) fn draw_timer_row(&self, p: &mut Painter, r: RectF, hits: &mut Vec<HitRegion>) {
        parts::card(p, r);
        let a = RectF { x: r.x + 10.0, y: r.y + 9.0, w: r.w - 20.0, h: BUTTON_H };
        if self.timer().state == State::Idle { self.offer(p, a, hits) } else { self.runs(p, a, hits) }
    }

    fn offer(&self, p: &mut Painter, a: RectF, hits: &mut Vec<HitRegion>) {
        let mut end = a.x + a.w;
        let mut push = |p: &mut Painter, w: f32, gap: f32, kind: Kind, glyph: Option<char>, label: &str, act: WidgetAction| {
            end -= w;
            let b = RectF { x: end, w, ..a };
            parts::button(p, b, kind, glyph, label);
            hits.push(HitRegion { rect: b, action: Action::Widget(act), drag: false });
            end -= gap;
            b
        };
        let focus = format!("{} {}", tr("Focus"), self.focus_minutes.max(1));
        let w = parts::button_width(p, Some(GLYPH_FOCUS), &focus);
        push(p, w, 8.0, Kind::Primary, Some(GLYPH_FOCUS), &focus, WidgetAction::Focus);
        for m in MINUTES_HERE.into_iter().rev() {
            let label = format!("{m} {}", tr("min"));
            let w = parts::button_width(p, None, &label) - 6.0;
            let b = push(p, w, 6.0, Kind::Normal, None, &label, WidgetAction::Start(m));
            p.call(b, &format!("{} {label}", tr("Timer")), None);
        }
        // What is left is the box, which has no edge of its own: the card is one.
        let field = RectF { w: (end - 2.0 - a.x).max(0.0), ..a };
        let typing = self.typing(Typing::Length);
        if typing {
            p.round_rect(field, parts::round(field.h), p.theme.raised());
        }
        p.light_as(field, parts::round(field.h));
        let dim = p.theme.dim();
        p.icon(GLYPH_TIMER, RectF { x: field.x + 6.0, w: 20.0, ..field }, 15.0, dim);
        let words = RectF { x: field.x + 32.0, w: (field.w - 40.0).max(0.0), ..field };
        if typing {
            // How it is understood, at its end.
            let read = timer::typed(self.field.text.trim()).map(left_text).unwrap_or_default();
            let st = TextStyle { align: Align::Right, ..style(11.5, 400, p.theme.accent) };
            let w = p.text_width(&read, &st).ceil();
            self.field.draw(p, RectF { w: (words.w - w - 6.0).max(0.0), ..words }, "", 13.0);
            p.text(&read, words, &st);
        } else {
            let faint = p.theme.faint();
            let st = style(13.0, 400, faint);
            let hint = tr("Timer: 1h 30…");
            // Short of room the example is enough: the sign says what it is for.
            let short = hint.split_once([':', '\u{ff1a}']).map_or(hint, |(_, example)| example.trim());
            p.text(if p.text_width(hint, &st) <= words.w { hint } else { short }, words, &st);
        }
        hits.push(HitRegion { rect: field, action: Action::Widget(WidgetAction::TypeLength), drag: false });
    }

    fn runs(&self, p: &mut Painter, a: RectF, hits: &mut Vec<HitRegion>) {
        let (t, now) = (self.timer(), now_ms());
        let done = t.state == State::Done;
        let (accent, track, ink, dim) = (p.theme.accent, p.theme.track(), p.theme.text, p.theme.dim());
        let (cx, cy) = (a.x + 17.0, a.y + a.h / 2.0);
        p.stroke(&arc(cx, cy, 13.0, 1.0), 3.2, if done { accent } else { track });
        let part = t.fraction(now);
        if part > 0.004 {
            p.stroke(&arc(cx, cy, 13.0, part), 3.2, accent);
        }
        let left = if done { tr("Time's up").to_string() } else { left_text(t.left(now).unwrap_or(0)) };
        let st = style(20.0, 600, ink);
        // As wide as it ever gets, so that what follows stays put.
        let w = p.text_width(&if done { left.clone() } else { left_text(t.total_ms) }, &st).ceil() + 2.0;
        let x = a.x + 44.0;
        p.text(&left, RectF { x, w, ..a }, &st);
        let mut end = a.x + a.w;
        let stop = RectF { x: end - BUTTON_H, w: BUTTON_H, ..a };
        parts::icon_button(p, stop, if done { GLYPH_DONE } else { GLYPH_STOP });
        hits.push(HitRegion { rect: stop, action: Action::Widget(WidgetAction::Stop), drag: false });
        end = stop.x;
        if !done {
            let b = RectF { x: end - 4.0 - BUTTON_H, ..stop };
            parts::icon_button(p, b, if t.running() { GLYPH_PAUSE } else { GLYPH_PLAY });
            hits.push(HitRegion { rect: b, action: Action::Widget(WidgetAction::PauseOrGoOn), drag: false });
            end = b.x;
        }
        let what = match () {
            _ if !t.running() && !done => tr("Paused"),
            _ if t.focus => tr("Focus"),
            _ => tr("Timer"),
        };
        let from = x + w + 10.0;
        p.text(what, RectF { x: from, w: (end - 8.0 - from).max(0.0), ..a }, &style(12.5, 400, dim));
    }

    /// Its next second while it runs.
    pub(super) fn timer_tick(&self) -> Option<u32> {
        let t = self.timer();
        t.running().then(|| (t.left(now_ms()).unwrap_or(0) % 1000) as u32 + 16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_row_offers_a_timer_and_shows_the_one_that_runs() {
        let mut w = WidgetsPanel { focus_minutes: 25, ..WidgetsPanel::default() };
        let acts = |w: &WidgetsPanel, width: f32| {
            let mut hits = Vec::new();
            crate::ui::painter::shot::take("timer-row", width as u32, 52, |p| w.draw_timer_row(p, RectF { x: 0.0, y: 0.0, w: width, h: HEIGHT }, &mut hits));
            assert!(hits.iter().all(|h| h.rect.w >= 30.0 && h.rect.x >= 0.0 && h.rect.x + h.rect.w <= width), "{hits:?}");
            hits.into_iter().map(|h| h.action).collect::<Vec<_>>()
        };
        w.pretend = Some(Timer::default());
        for width in [420.0, 528.0] {
            assert_eq!(acts(&w, width), [WidgetAction::Focus, WidgetAction::Start(15), WidgetAction::Start(5), WidgetAction::TypeLength].map(Action::Widget));
        }
        assert_eq!(w.timer_tick(), None);
        w.pretend = Some(Timer { state: State::Running { end: now_ms() + 60_000 }, total_ms: 90_000, focus: false, run: 1 });
        assert_eq!(acts(&w, 420.0), [WidgetAction::Stop, WidgetAction::PauseOrGoOn].map(Action::Widget));
        assert!(w.timer_tick().is_some_and(|ms| ms <= 1016));
        w.pretend = Some(Timer { state: State::Done, total_ms: 90_000, focus: false, run: 1 });
        assert_eq!(acts(&w, 420.0), [Action::Widget(WidgetAction::Stop)]);
    }
}
