//! Icons growing under the pointer, the nearest most, on one long dock: there they are
//! part of its drawing, so each step is a new one. It draws only what looks different,
//! and in no steps at all while nothing is to move. (On islands the compositor does all
//! of it: `render/lens.rs`.)

/// How much larger the icon right under the pointer gets.
pub const GROWTH: f32 = 0.35;
/// How far the effect reaches, in buttons.
const REACH: f32 = 2.0;
/// One frame, and how much the effect comes or goes in it.
pub const FRAME_MS: u32 = 15;
const STEP: f32 = 0.125;

/// The effect on one dock: the pointer's place along it (DIP), and how far
/// the effect has come in (0 to 1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lens {
    pub at: f32,
    pub strength: f32,
    pub on: bool,
}

impl Lens {
    /// How large the icon centred at `centre` is, buttons being `cell` long.
    pub fn scale(&self, centre: f32, cell: f32) -> f32 {
        let d = ((centre - self.at) / cell).abs() / REACH;
        if d >= 1.0 || self.strength <= 0.0 {
            return 1.0;
        }
        let near = (d * std::f32::consts::FRAC_PI_2).cos();
        1.0 + GROWTH * self.eased() * near * near
    }

    /// Starts and ends gently.
    fn eased(&self) -> f32 {
        self.strength * self.strength * (3.0 - 2.0 * self.strength)
    }

    /// The effect as it is in the end: fully in or out.
    pub fn arrived(self) -> Lens {
        Lens { strength: if self.on { 1.0 } else { 0.0 }, ..self }
    }

    /// Whether a pointer there makes any of `cells` grow (their middles and how long they
    /// are, DIP).
    fn is_near(&self, cells: &[(f32, f32)]) -> bool {
        cells.iter().any(|(centre, cell)| ((centre - self.at) / cell).abs() < REACH)
    }

    /// Whether those look the same with the one as with the other.
    fn looks_like(&self, other: &Lens, cells: &[(f32, f32)]) -> bool {
        cells.iter().all(|(centre, cell)| (self.scale(*centre, *cell) - other.scale(*centre, *cell)).abs() < 1e-3)
    }

    /// The pointer is at `at` along the dock now, or has left it. What is to be done about
    /// that; `still`: nothing is to move.
    pub fn point(&mut self, at: Option<f32>, still: bool, pace: f32, cells: &[(f32, f32)]) -> Turn {
        let was = *self;
        *self = match at {
            Some(at) => Lens { at, on: true, ..was },
            None => Lens { on: false, ..was },
        };
        let turned = self.on != was.on;
        // Too far from all of them nobody sees it come in, nor go.
        let steps = turned && !still && self.is_near(cells);
        if turned && !steps {
            *self = self.arrived();
        }
        // On its way in or out the timer draws it.
        let rests = self.step(pace).is_none();
        Turn { comes: turned && self.on, steps, draws: !steps && rests && !self.looks_like(&was, cells) }
    }

    /// The next frame; `None` when the effect is fully in or out. A `pace`
    /// over 1 takes longer (see `BarSpeed`).
    pub fn step(self, pace: f32) -> Option<Lens> {
        let to = if self.on { 1.0 } else { 0.0 };
        let by = STEP / pace.max(0.1);
        let strength = if self.on { (self.strength + by).min(1.0) } else { (self.strength - by).max(0.0) };
        (self.strength != to).then_some(Lens { strength, ..self })
    }
}

/// What a move of the pointer asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Turn {
    /// It has just come onto the dock.
    pub comes: bool,
    /// The effect comes or goes in steps from now on, on a timer.
    pub steps: bool,
    /// The dock looks different, and is drawn now.
    pub draws: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Eight buttons 36 long from 100 on; the signs begin at 500.
    fn buttons() -> Vec<(f32, f32)> {
        (0..8).map(|i| (118.0 + 36.0 * i as f32, 36.0)).collect()
    }

    /// The pointer comes to `from`, goes on to `to` in steps of 4 and leaves: how often the
    /// dock is drawn for it, and how many ticks of the timer there are.
    fn sweep(from: i32, to: i32, still: bool) -> (usize, usize) {
        let (mut l, mut draws, mut ticks) = (Lens::default(), 0, 0);
        let mut point = |at: Option<f32>| {
            let turn = l.point(at, still, 1.0, &buttons());
            draws += usize::from(turn.draws);
            // The timer runs to its end before the pointer goes on.
            while let Some(next) = l.step(1.0).filter(|_| turn.steps) {
                l = next;
                ticks += 1;
            }
        };
        for x in (from..=to).step_by(4) {
            point(Some(x as f32));
        }
        point(None);
        assert_eq!(l.strength, 0.0);
        (draws, ticks)
    }

    #[test]
    fn reduced_zoom_has_no_frame_ticks() {
        // Over the apps, 40 places of the pointer. In steps it was drawn 8 times more on
        // the way in and on the way out.
        assert_eq!(sweep(140, 296, false), (39, 16));
        assert_eq!(sweep(140, 296, true), (41, 0), "each place once, and once as it leaves");
        // At rest nothing is drawn, however often Windows says where the pointer is.
        let mut l = Lens::default();
        assert!(l.point(Some(150.0), true, 1.0, &buttons()).draws);
        assert!((0..10).all(|_| !l.point(Some(150.0), true, 1.0, &buttons()).draws));
        assert_eq!(l.step(1.0), None);
    }

    #[test]
    fn far_from_the_apps_the_zoom_draws_nothing() {
        // Along the signs and the clock: it was drawn at each move, though nothing grew.
        assert_eq!(sweep(500, 900, false), (0, 0));
        // Coming from there it grows as it gets near, and not all at once.
        let mut l = Lens::default();
        l.point(Some(500.0), false, 1.0, &buttons());
        let sizes: Vec<f32> = (0..30).map(|i| {
            l.point(Some(500.0 - 4.0 * i as f32), false, 1.0, &buttons());
            l.scale(370.0, 36.0)
        }).collect();
        assert!(sizes[0] == 1.0 && sizes.windows(2).all(|w| (w[1] - w[0]).abs() < 0.06), "{sizes:?}");
    }

    #[test]
    fn the_icon_under_the_pointer_grows_most_and_far_ones_not_at_all() {
        let l = Lens { at: 100.0, strength: 1.0, on: true };
        assert!((l.scale(100.0, 36.0) - (1.0 + GROWTH)).abs() < 1e-5);
        let (near, next) = (l.scale(136.0, 36.0), l.scale(160.0, 36.0));
        assert!(near > next && next > 1.0);
        assert_eq!(l.scale(200.0, 36.0), 1.0);
        assert_eq!(Lens { strength: 0.0, ..l }.scale(100.0, 36.0), 1.0);
    }

    fn run(mut l: Lens, pace: f32) -> (f32, i32) {
        let mut n = 0;
        while let Some(next) = l.step(pace) {
            (l, n) = (next, n + 1);
        }
        (l.strength, n)
    }

    #[test]
    fn it_comes_and_goes_in_steps_and_then_rests() {
        assert_eq!(run(Lens { at: 0.0, strength: 0.0, on: true }, 1.0), (1.0, 8));
        assert_eq!(run(Lens { at: 0.0, strength: 1.0, on: false }, 1.0), (0.0, 8));
    }

    #[test]
    fn a_calm_dock_zooms_in_more_steps_and_a_quick_one_in_fewer() {
        let steps = |pace| run(Lens { at: 0.0, strength: 0.0, on: true }, pace);
        assert_eq!(steps(1.5).0, 1.0);
        assert!(steps(1.5).1 > 8 && steps(0.6).1 < 8, "{:?} {:?}", steps(1.5), steps(0.6));
    }
}
