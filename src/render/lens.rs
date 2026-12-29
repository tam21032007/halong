//! Icons that grow under the pointer, the nearest the most, by a formula the
//! compositor works out for itself at the pace of the screen: the program only
//! says where the pointer is, and draws nothing for it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::time::Duration;

use windows::UI::Composition::{CompositionObject, CompositionPropertySet, Compositor};
use windows::core::{HSTRING, Interface, Result};

use super::spring;

/// How much larger the icon right under the pointer gets.
pub const GROWTH: f32 = 0.4;
/// How far the pointer reaches to both sides (DIP) with buttons of the usual size.
const REACH: f32 = 92.0;

/// The same with buttons `k` times as long: so many of them grow as ever, and each as
/// much as its place in the row says.
pub fn reach(k: f32) -> f32 {
    REACH * k
}

/// How many times as large as usual an icon is whose middle is `away` (DIP) from
/// the pointer, which has this `reach`: what the formula works out, for the few who
/// have to know.
pub fn grown(away: f32, reach: f32) -> f32 {
    let near = (1.0 - away.abs() / reach).max(0.0);
    1.0 + GROWTH * near * near * (3.0 - 2.0 * near)
}

/// One for each row of icons: where the pointer is along it (px, counted like the
/// icons' places), and how far the effect has come in.
pub struct Lens {
    props: CompositionPropertySet,
    /// Where it is, while it is on.
    at: Option<f32>,
}

impl Lens {
    pub fn new(c: &Compositor) -> Result<Lens> {
        let props = c.CreatePropertySet()?;
        props.InsertScalar(&HSTRING::from("x"), 0.0)?;
        props.InsertScalar(&HSTRING::from("k"), 0.0)?;
        Ok(Lens { props, at: None })
    }

    /// The pointer is there now, or not over the icons any more.
    pub fn point(&mut self, at: Option<f32>, pace: f32) -> Result<()> {
        let was = std::mem::replace(&mut self.at, at);
        if let Some(x) = at.filter(|_| at != was) {
            self.props.InsertScalar(&HSTRING::from("x"), x)?;
        }
        if was.is_some() == at.is_some() {
            return Ok(());
        }
        let c = self.props.Compositor()?;
        let a = c.CreateScalarKeyFrameAnimation()?;
        a.InsertKeyFrameWithEasingFunction(1.0, if at.is_some() { 1.0 } else { 0.0 }, &spring::ease(&c)?)?;
        a.SetDuration(spring::span(spring::motion().popover().max(Duration::from_millis(1)), pace))?;
        self.props.StartAnimation(&HSTRING::from("k"), &a)
    }

    pub fn at(&self) -> Option<f32> {
        self.at
    }

    /// From now on `v` grows by its place in the row. Which point of it stays where it
    /// is says its centre point. `reach`: how far the pointer's goes (px).
    pub fn attach(&self, v: &impl Interface, reach: f32) -> Result<()> {
        let v: CompositionObject = v.cast()?;
        let c = v.Compositor()?;
        let near = "Max(0, 1 - Abs(this.Target.Offset.X + this.Target.Size.X / 2 - l.x) / r)";
        let k = format!("1 + l.k * m * {near} * {near} * (3 - 2 * {near})");
        let e = c.CreateExpressionAnimationWithExpression(&HSTRING::from(format!("Vector3({k}, {k}, 1)")))?;
        e.SetReferenceParameter(&HSTRING::from("l"), &self.props)?;
        e.SetScalarParameter(&HSTRING::from("r"), reach)?;
        e.SetScalarParameter(&HSTRING::from("m"), GROWTH)?;
        v.StartAnimation(&HSTRING::from("Scale"), &e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_under_the_pointer_grows_the_most_and_far_ones_not_at_all() {
        let grown = |away| super::grown(away, reach(1.0));
        assert_eq!((grown(0.0), grown(REACH), grown(-400.0)), (1.0 + GROWTH, 1.0, 1.0));
        // Its neighbours, 42 further each, less and less.
        let v: Vec<f32> = (0..4).map(|i| grown(42.0 * i as f32)).collect();
        assert!(v.windows(2).all(|p| p[0] > p[1] || p[1] == 1.0), "{v:?}");
        assert!((v[1] - 1.23).abs() < 0.03, "as in Smooth: {v:?}");
        assert_eq!(grown(30.0), grown(-30.0));
    }

    #[test]
    fn equal_slot_distances_have_equal_growth() {
        // The third button from the pointer's, whatever their size.
        for i in 0..4 {
            let i = i as f32;
            let (usual, large) = (grown(42.0 * i, reach(1.0)), grown(52.5 * i, reach(1.25)));
            assert!((usual - large).abs() < 1e-5, "{i}: {usual} {large}");
        }
        assert!(grown(52.5, reach(1.25)) > grown(52.5, reach(1.0)), "which it wasn't while the reach stayed");
        assert_eq!((grown(92.0, reach(1.0)), grown(115.0, reach(1.25)), grown(-116.0, reach(1.25))), (1.0, 1.0, 1.0));
    }

    /// With Windows' own compositor, but in no window.
    #[test]
    fn the_compositor_understands_the_formula() {
        let _queue = crate::ui_thread().unwrap();
        let dev = crate::render::device::RenderDevice::new().unwrap();
        let mut l = Lens::new(&dev.compositor).unwrap();
        let v = dev.compositor.CreateContainerVisual().unwrap();
        l.attach(&v, reach(1.0) * 1.25).unwrap();
        l.point(Some(40.0), 1.0).unwrap();
        l.point(Some(60.0), 1.0).unwrap();
        assert_eq!(l.at(), Some(60.0));
        l.point(None, 1.0).unwrap();
        assert_eq!(l.at(), None);
    }
}
