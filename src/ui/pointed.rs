//! Which row of a list the pointer is on: its buttons show only there. A tab
//! draws itself again when that is another row, not with each move. Without a
//! pointer on the island (keys, a finger, a screen reader) every row has them.

use crate::layout::RectF;

/// Where the pointer is, as far as the rows care.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum On {
    /// Not on the island at all.
    #[default]
    Away,
    Beside,
    Row(usize),
}

#[derive(Default)]
pub struct Pointed {
    at: Option<(f32, f32)>,
    /// The rows as drawn last, and what was shown for the pointer then.
    rows: Vec<RectF>,
    on: On,
}

impl Pointed {
    fn find(&self) -> On {
        match self.at {
            None => On::Away,
            Some((x, y)) => self.rows.iter().position(|r| r.contains(x, y)).map_or(On::Beside, On::Row),
        }
    }

    /// The list is drawn anew.
    pub fn begin(&mut self) {
        self.rows.clear();
        self.on = self.find();
    }

    /// The next row, as far as it is in sight; whether it shows its buttons.
    pub fn row(&mut self, seen: RectF) -> bool {
        self.rows.push(seen);
        self.on = self.find();
        self.on == On::Away || self.on == On::Row(self.rows.len() - 1)
    }

    /// The pointer is here now, or gone. True: other buttons are to show.
    pub fn go(&mut self, at: Option<(f32, f32)>) -> bool {
        self.at = at;
        !self.rows.is_empty() && self.find() != self.on
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_another_row_is_news() {
        let row = |i: usize| RectF { x: 0.0, y: i as f32 * 30.0, w: 100.0, h: 30.0 };
        let mut p = Pointed::default();
        let draw = |p: &mut Pointed| {
            p.begin();
            (0..3).map(|i| p.row(row(i))).collect::<Vec<_>>()
        };
        assert_eq!(draw(&mut p), [true; 3], "no pointer: somebody uses keys or a finger");
        assert!(p.go(Some((10.0, 200.0))), "it comes, beside the list");
        assert_eq!(draw(&mut p), [false; 3]);
        assert!(p.go(Some((10.0, 40.0))));
        assert_eq!(draw(&mut p), [false, true, false]);
        assert!(!p.go(Some((90.0, 45.0))), "still the same one");
        assert!(p.go(Some((90.0, 75.0))));
        draw(&mut p);
        assert!(p.go(None));
        assert!(!Pointed::default().go(Some((1.0, 1.0))), "nothing was drawn");
    }
}
