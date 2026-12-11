//! An editor whose zoom follows its size, as `EguiEditor::with_scaling` makes it: its layout has a base size in points,
//! and each frame zooms it by the smaller of the window's width and height over the base's, so that the layout fits the
//! window whatever its proportions, the larger side's room left to the layout. The zoom goes in steps, the room up to
//! the next step left to the layout too: egui draws its text anew at each zoom, and fills its font atlas with each
//! zoom's glyphs until it clears it, so that a zoom new in each frame of a drag has the drag stutter, and stall as the
//! atlas clears, where a step is drawn once and drawn again from the atlas. The steps are of 2.5%, so that the sizes a
//! menu of sizes commonly offers, as half, three quarters, one and a quarter, one and a half, two and three times the
//! base, are steps. The user resizes it within its zoom range, keeping the base's proportions. REAPER's window around a
//! VST3 or CLAP editor keeps neither the proportions nor the least size: a VST3 view keeps the size
//! `checkSizeConstraint` gives it, so that the window widened leaves room beside the editor, and shrunk below the least
//! size cuts it; a CLAP editor has the room beside it too, and shrunk below the least size is cut on Windows, where
//! REAPER gives it the size `adjust_size` gave it, while on macOS it takes the size it is given, drawn smaller, below
//! its least zoom.

use egui::{Vec2, vec2};
use plugframe::ResizeLimits;

/// The zoom's steps in a zoom of 1: steps of 2.5%.
const ZOOM_STEPS: f32 = 40.0;

/// The base size an editor scales from, and the range of its zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scaling {
    /// The base size, in points: the editor's size at zoom 1.
    pub(crate) base: Vec2,
    /// The least and the most zoom the user resizes it to.
    pub(crate) least: f32,
    pub(crate) most: f32,
}

impl Scaling {
    /// The zoom for a window of `size` logical pixels: the smaller of its width and height over the base's, down to its
    /// step, half a pixel taken as the window's rounding, so that a window of the base times a step is at that step;
    /// `None` for a size below the first step, which keeps the zoom it had.
    pub(crate) fn zoom_for(&self, size: Vec2) -> Option<f32> {
        let zoom = ((size.x + 0.5) / self.base.x).min((size.y + 0.5) / self.base.y);
        let steps = (zoom * ZOOM_STEPS).floor();
        (steps.is_finite() && steps >= 1.0).then_some(steps / ZOOM_STEPS)
    }

    /// The resize limits: the base times the least and the most zoom, in the base's proportions, rounded to whole
    /// pixels, or in none where no size within them has that ratio, as a fixed zoom of a base of fractional pixels;
    /// `None` for a base or a range that makes no limits, as one whose least is above its most.
    pub(crate) fn limits(&self) -> Option<ResizeLimits> {
        let (least, most) = (self.base * self.least, self.base * self.most);
        let limits = ResizeLimits::new(
            (f64::from(least.x), f64::from(least.y)),
            (f64::from(most.x), f64::from(most.y)),
        )?;
        // A base of fractional pixels rounds to a ratio its own size may not have: where no size within the limits has
        // it, the limits keep no ratio.
        Some(
            limits
                .with_aspect_ratio(
                    self.base.x.round().max(1.0) as u32,
                    self.base.y.round().max(1.0) as u32,
                )
                .unwrap_or(limits),
        )
    }

    /// Whether `least` to `most` is a zoom range an editor scales within: both finite and above 0, the least no more
    /// than the most.
    pub(crate) fn takes_range(least: f32, most: f32) -> bool {
        least.is_finite() && most.is_finite() && least > 0.0 && least <= most
    }
}

/// Whether `zoom` is one an editor draws at: finite and above 0.
pub(crate) fn takes_zoom(zoom: f32) -> bool {
    zoom.is_finite() && zoom > 0.0
}

/// `size` within `limits`, if any, then no larger than `fit`, if known, by one factor, keeping its proportions.
pub(crate) fn fitted(size: Vec2, limits: Option<ResizeLimits>, fit: Option<Vec2>) -> Vec2 {
    let size = limits.map_or(size, |limits| {
        let (width, height) = limits.constrain(f64::from(size.x), f64::from(size.y));
        vec2(width as f32, height as f32)
    });
    let factor = fit.map_or(1.0, |fit| (fit.x / size.x).min(fit.y / size.y).min(1.0));
    size * factor
}

#[cfg(test)]
mod tests {
    use super::*;

    const METER: Scaling = Scaling {
        base: vec2(400.0, 300.0),
        least: 0.5,
        most: 3.0,
    };

    #[test]
    fn the_zoom_is_the_smaller_of_the_window_s_sides_over_the_base_s() {
        assert_eq!(METER.zoom_for(vec2(800.0, 600.0)), Some(2.0));
        // Wider than the base's proportions: the height sets the zoom, and the layout has the width over.
        assert_eq!(METER.zoom_for(vec2(1000.0, 450.0)), Some(1.5));
        // A host that keeps no least size: the editor is drawn smaller, below its least zoom.
        assert_eq!(METER.zoom_for(vec2(120.0, 300.0)), Some(0.3));
        assert_eq!(METER.zoom_for(vec2(0.0, 300.0)), None);
    }

    #[test]
    fn a_drag_between_two_steps_keeps_the_zoom_of_the_lower() {
        // From 1.5 times the base, 600 by 450, to just short of 1.525 times it.
        for width in 600..610 {
            let size = vec2(width as f32, width as f32 * 0.75);
            assert_eq!(METER.zoom_for(size), Some(1.5), "{size:?}");
        }
        assert_eq!(METER.zoom_for(vec2(610.0, 457.5)), Some(1.525));
        // A window rounded half a pixel short of a step is at the step.
        assert_eq!(METER.zoom_for(vec2(599.6, 449.6)), Some(1.5));
    }

    #[test]
    fn a_window_asked_for_at_a_size_a_menu_offers_is_at_that_zoom() {
        for zoom in [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0] {
            assert_eq!(METER.zoom_for(METER.base * zoom), Some(zoom), "{zoom}");
        }
    }

    #[test]
    fn the_limits_run_over_the_zoom_range_in_the_base_s_proportions() {
        assert_eq!(
            METER.limits(),
            ResizeLimits::new((200.0, 150.0), (1200.0, 900.0))
                .and_then(|limits| limits.with_aspect_ratio(400, 300))
        );
    }

    #[test]
    fn a_fixed_base_of_fractional_pixels_keeps_its_limits() {
        let fixed = Scaling {
            base: vec2(401.3, 300.7),
            least: 1.0,
            most: 1.0,
        };
        assert_eq!(
            fixed.limits(),
            ResizeLimits::new(
                (401.3f32.into(), 300.7f32.into()),
                (401.3f32.into(), 300.7f32.into())
            )
        );
    }

    #[test]
    fn a_size_is_fitted_within_the_limits_and_the_screen_keeping_its_proportions() {
        let limits = METER.limits();
        assert_eq!(fitted(vec2(800.0, 600.0), limits, None), vec2(800.0, 600.0));
        assert_eq!(
            fitted(vec2(800.0, 600.0), limits, Some(vec2(1400.0, 450.0))),
            vec2(600.0, 450.0)
        );
        assert_eq!(
            fitted(vec2(2000.0, 1500.0), limits, None),
            vec2(1200.0, 900.0)
        );
    }
}
