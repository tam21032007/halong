//! Sharing out a rectangle: pieces are cut off its edges until what is left is
//! the last of them, or it is divided evenly.
//!
//! From Smooth (GPL-3.0-only), changed since.

use crate::layout::RectF;

/// What is still free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room(pub RectF);

impl Room {
    /// Cuts off the topmost `h`.
    pub fn top(&mut self, h: f32) -> RectF {
        let r = self.0;
        let h = h.min(r.h).max(0.0);
        self.0 = RectF { y: r.y + h, h: r.h - h, ..r };
        RectF { h, ..r }
    }

    pub fn bottom(&mut self, h: f32) -> RectF {
        let r = self.0;
        let h = h.min(r.h).max(0.0);
        self.0 = RectF { h: r.h - h, ..r };
        RectF { y: r.y + r.h - h, h, ..r }
    }

    pub fn left(&mut self, w: f32) -> RectF {
        let r = self.0;
        let w = w.min(r.w).max(0.0);
        self.0 = RectF { x: r.x + w, w: r.w - w, ..r };
        RectF { w, ..r }
    }

    pub fn right(&mut self, w: f32) -> RectF {
        let r = self.0;
        let w = w.min(r.w).max(0.0);
        self.0 = RectF { w: r.w - w, ..r };
        RectF { x: r.x + r.w - w, w, ..r }
    }
}

/// `n` of the same width beside each other, `gap` apart.
pub fn columns(r: RectF, n: usize, gap: f32) -> Vec<RectF> {
    let w = ((r.w - gap * n.saturating_sub(1) as f32) / n.max(1) as f32).max(0.0);
    (0..n).map(|i| RectF { x: r.x + (w + gap) * i as f32, w, ..r }).collect()
}

/// `w` by `h` in the middle of `r`.
pub fn centred(r: RectF, w: f32, h: f32) -> RectF {
    RectF { x: r.x + (r.w - w) / 2.0, y: r.y + (r.h - h) / 2.0, w, h }
}

/// Narrower by `x` on both sides, and lower by `y` above and below.
pub fn inset(r: RectF, x: f32, y: f32) -> RectF {
    RectF { x: r.x + x, y: r.y + y, w: (r.w - 2.0 * x).max(0.0), h: (r.h - 2.0 * y).max(0.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_cut_off_and_what_is_left_make_the_whole() {
        let all = RectF { x: 10.0, y: 20.0, w: 100.0, h: 60.0 };
        let mut r = Room(all);
        assert_eq!(r.top(20.0), RectF { h: 20.0, ..all });
        assert_eq!(r.bottom(10.0), RectF { y: 70.0, h: 10.0, ..all });
        assert_eq!(r.left(30.0), RectF { x: 10.0, y: 40.0, w: 30.0, h: 30.0 });
        assert_eq!(r.right(500.0), RectF { x: 40.0, y: 40.0, w: 70.0, h: 30.0 }, "no more than there is");
        assert_eq!(r.0.w, 0.0);
    }

    #[test]
    fn columns_share_the_width_and_the_gaps_between_them() {
        let c = columns(RectF { x: 0.0, y: 0.0, w: 352.0, h: 62.0 }, 4, 8.0);
        assert_eq!((c.len(), c[0].w, c[1].x, c[3].x + c[3].w), (4, 82.0, 90.0, 352.0));
        assert!(columns(c[0], 0, 8.0).is_empty());
        assert_eq!(centred(c[0], 20.0, 10.0), RectF { x: 31.0, y: 26.0, w: 20.0, h: 10.0 });
    }
}
