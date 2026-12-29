//! Pure geometry for the animated seek wave, the smoothed graphs and the rings.

use windows::Foundation::Numerics::Vector2;

/// A Catmull-Rom curve through `values` (0..=1), sampled `per_seg` times
/// between neighbours. Passes through every value; stays within 0..=1.
pub fn smooth(values: &[f32], per_seg: usize) -> Vec<f32> {
    if values.len() < 2 || per_seg < 2 {
        return values.to_vec();
    }
    let at = |i: isize| values[i.clamp(0, values.len() as isize - 1) as usize];
    let mut out = Vec::with_capacity((values.len() - 1) * per_seg + 1);
    for i in 0..values.len() as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for j in 0..per_seg {
            let t = j as f32 / per_seg as f32;
            let (t2, t3) = (t * t, t * t * t);
            let v = 0.5
                * (2.0 * p1
                    + (p2 - p0) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                    + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t3);
            out.push(v.clamp(0.0, 1.0));
        }
    }
    out.push(values[values.len() - 1]);
    out
}

/// Points round a circle from the top, clockwise, for `part` (0..=1) of it.
pub fn arc(cx: f32, cy: f32, r: f32, part: f32) -> Vec<Vector2> {
    const STEPS: f32 = 96.0;
    let part = part.clamp(0.0, 1.0);
    let n = (STEPS * part).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let (sin, cos) = (std::f32::consts::TAU * part * i as f32 / n as f32).sin_cos();
            Vector2 { x: cx + r * sin, y: cy - r * cos }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ring_starts_at_the_top_and_ends_where_its_part_ends() {
        let near = |p: Vector2, x: f32, y: f32| (p.x - x).abs() < 0.01 && (p.y - y).abs() < 0.01;
        let quarter = arc(0.0, 0.0, 10.0, 0.25);
        assert!(near(quarter[0], 0.0, -10.0) && near(*quarter.last().unwrap(), 10.0, 0.0));
        assert!(near(*arc(0.0, 0.0, 10.0, 1.0).last().unwrap(), 0.0, -10.0));
    }

    #[test]
    fn smooth_passes_through_every_value() {
        let v = [0.1, 0.9, 0.2, 0.5];
        let s = smooth(&v, 4);
        assert_eq!(s.len(), 3 * 4 + 1);
        for (i, x) in v.iter().enumerate() {
            assert!((s[i * 4] - x).abs() < 1e-5);
        }
    }

    #[test]
    fn smooth_stays_in_range() {
        let s = smooth(&[0.0, 1.0, 0.0, 1.0, 0.0], 8);
        assert!(s.iter().all(|x| (0.0..=1.0).contains(x)));
    }

    #[test]
    fn smooth_of_short_input_is_unchanged() {
        assert_eq!(smooth(&[0.4], 4), vec![0.4]);
        assert!(smooth(&[], 4).is_empty());
    }
}
