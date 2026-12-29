//! The wallpapers in a small panel above their pill on the dock
//! (`Tall::Wallpapers`): the open section, three pictures beside each other, and
//! the way to Windows' own page.
//!
//! From Smooth (GPL-3.0-only), changed since.

use super::panel::{WallAction, WallPanel};
use crate::i18n::tr;
use crate::layout::RectF;
use crate::ui::hit::{Action, HitRegion};
use crate::ui::painter::Painter;
use crate::ui::parts::{self, Kind};
use crate::ui::room::{Room, columns};

const SIZE: (f32, f32) = (440.0, 460.0);
const PAD: f32 = 18.0;
const TITLE_H: f32 = 28.0;
/// The sections, in two rows.
const SECTIONS_H: f32 = 57.0;
const COLUMNS: usize = 3;
/// A row of pictures, with the gap below it.
const ROW_H: f32 = 88.0;
const GAP: f32 = 8.0;

pub fn size(room: (f32, f32)) -> (f32, f32) {
    (SIZE.0.min(room.0), SIZE.1.min(room.1))
}

impl WallPanel {
    pub(super) fn draw_above(&mut self, p: &mut Painter, area: RectF, hits: &mut Vec<HitRegion>) {
        let press = |rect: RectF, a: WallAction| HitRegion { rect, action: Action::Wall(a), drag: false };
        let mut a = Room(area.inset(PAD));
        let head = a.top(TITLE_H);
        let daily = self.draw_daily(p, head, hits);
        parts::title(p, RectF { w: daily.x - 8.0 - head.x, ..head }, tr("Wallpaper"), "");
        a.top(8.0);
        self.draw_sections_twice(p, a.top(SECTIONS_H), hits);
        a.top(10.0);
        let foot = a.bottom(34.0);
        a.bottom(10.0);
        parts::button(p, foot, Kind::Normal, None, tr("Personalisation"));
        hits.push(press(foot, WallAction::Personalise));

        let view = a.0;
        let cards = self.cards();
        let shelf = self.shelf();
        if shelf.pictures.is_empty() && shelf.files.is_empty() {
            self.draw_empty(p, view, hits);
        } else {
            let total = cards.len().div_ceil(COLUMNS) as f32 * ROW_H - GAP;
            shelf.scroll = shelf.scroll.clamp(0.0, (total - view.h).max(0.0));
            let scroll = shelf.scroll;
            crate::ui::scroll::report(view, scroll, total, false, ROW_H);
            p.push_clip(view);
            for (row, picks) in cards.chunks(COLUMNS).enumerate() {
                let r = RectF { y: view.y + row as f32 * ROW_H - scroll, h: ROW_H - GAP, ..view };
                let (top, bottom) = (r.y.max(view.y), (r.y + r.h).min(view.y + view.h));
                if bottom - top < 1.0 {
                    continue;
                }
                for (i, (pick, r)) in picks.iter().zip(columns(r, COLUMNS, GAP)).enumerate() {
                    let action = match pick {
                        Some(pick) => {
                            self.draw_card(p, r, pick, row == 0 && i == 0);
                            WallAction::Choose(pick.clone())
                        }
                        None => {
                            self.draw_folder(p, r);
                            WallAction::Folder
                        }
                    };
                    // Half scrolled out it is pressed only where it shows.
                    hits.push(press(RectF { y: top, h: bottom - top, ..r }, action));
                }
            }
            p.pop_clip();
        }
        let some = self.shelf().pictures.len() + self.shelf().files.len() > 0;
        if let Some(t) = self.trouble.as_ref().filter(|_| some) {
            self.draw_trouble(p, view, t);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::panel::tests::filled;
    use super::*;
    use crate::panels::{Panel, Tall};
    use crate::ui::painter::shot;

    #[test]
    fn three_beside_each_other_and_the_rest_scrolls_into_reach() {
        assert_eq!((size((1920.0, 1000.0)), size((400.0, 300.0))), (SIZE, (400.0, 300.0)));
        let area = RectF { x: 0.0, y: 0.0, w: 440.0, h: 460.0 };
        let chosen = |hits: &[HitRegion]| hits.iter().filter(|h| matches!(h.action, Action::Wall(WallAction::Choose(_)))).map(|h| h.rect).collect::<Vec<_>>();
        let (mut first, mut last) = (Vec::new(), Vec::new());
        shot::take("tall-wallpapers", 440, 460, |p| {
            let mut w = filled(p, true);
            w.draw_tall(p, area, Tall::Wallpapers, &mut first);
            w.set_scroll(1.0e6);
            w.draw_tall(p, area, Tall::Wallpapers, &mut last);
        });
        let r = chosen(&first);
        assert!(r[0].y == r[1].y && r[2].y > r[0].y, "a folder stands under none here: {r:?}");
        assert!(first.iter().chain(&last).all(|h| h.rect.x >= 0.0 && h.rect.x + h.rect.w <= 440.01 && h.rect.y + h.rect.h <= 460.0));
        assert!(first.iter().any(|h| h.action == Action::Wall(WallAction::Personalise)) && first.iter().any(|h| h.action == Action::Wall(WallAction::ToggleDaily)));
        assert!(chosen(&last).len() >= 6);
        // All ten sections, one well under the other's words.
        let sections: Vec<RectF> = first.iter().filter(|h| matches!(h.action, Action::Wall(WallAction::Section(_)))).map(|h| h.rect).collect();
        assert!(sections.len() == 10 && sections[5].y >= sections[0].y + sections[0].h && sections[0].w > 70.0, "{sections:?}");
    }

    #[test]
    #[ignore = "pictures to look at"]
    fn picture_tall_wallpapers() {
        shot::language();
        let (w, h) = SIZE;
        shot::tall("tall-wallpapers", w, h, |p, area| filled(p, false).draw_tall(p, area, Tall::Wallpapers, &mut Vec::new()));
        shot::tall("tall-wallpapers-here", w, h, |p, area| filled(p, true).draw_tall(p, area, Tall::Wallpapers, &mut Vec::new()));
        shot::tall("tall-wallpapers-none", w, h, |p, area| WallPanel::new().draw_tall(p, area, Tall::Wallpapers, &mut Vec::new()));
    }
}
