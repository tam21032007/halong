//! What everything the compositor draws needs: a colour as it wants it, and
//! something that fades in or out by itself.

use std::time::Duration;

use windows::UI::Composition::{AnimationDelayBehavior, Compositor, ScalarKeyFrameAnimation};
use windows::core::Result;

use super::spring::{self, ease};
use crate::config::Rgba;

pub(super) fn color(c: Rgba) -> windows::UI::Color {
    windows::UI::Color { A: c.3, R: c.0, G: c.1, B: c.2 }
}

/// From `from`, or from where it is, to `to` in `ms`, after `wait` (ms).
pub(super) fn fade(c: &Compositor, from: Option<f32>, to: f32, ms: f32, wait: f32) -> Result<ScalarKeyFrameAnimation> {
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(c)?)?;
    a.SetDuration(spring::span_ms(ms, 1.0))?;
    if wait > 0.0 && !spring::still() {
        a.SetDelayTime(spring::span(Duration::from_secs_f32(wait / 1000.0), 1.0))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    Ok(a)
}
