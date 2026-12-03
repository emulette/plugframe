//! An editor whose zoom follows its size, as `EguiEditor::with_scaling` makes it: its layout has a base size in points,
//! and each frame zooms it by the smaller of the window's width and height over the base's, so that the layout fits
//! the window whatever its proportions, the larger side's room left to the layout. The user resizes it within its zoom
//! range, keeping the base's proportions; a host that keeps neither the proportions nor the least size, as REAPER does,
//! has the editor drawn smaller, not cut.

use egui::{Vec2, vec2};
use plugframe::ResizeLimits;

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
    /// The zoom for a window of `size` logical pixels: the smaller of its width and height over the base's; `None` for
    /// a size of no area, which keeps the zoom it had.
    pub(crate) fn zoom_for(&self, size: Vec2) -> Option<f32> {
        let zoom = (size.x / self.base.x).min(size.y / self.base.y);
        (zoom.is_finite() && zoom > 0.0).then_some(zoom)
    }

    /// The resize limits: the base times the least and the most zoom, in the base's proportions.
    pub(crate) fn limits(&self) -> ResizeLimits {
        let (least, most) = (self.base * self.least, self.base * self.most);
        ResizeLimits {
            min: (f64::from(least.x), f64::from(least.y)),
            max: (f64::from(most.x), f64::from(most.y)),
            aspect_ratio: Some((
                self.base.x.round().max(1.0) as u32,
                self.base.y.round().max(1.0) as u32,
            )),
        }
    }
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
        assert_eq!(METER.zoom_for(vec2(100.0, 300.0)), Some(0.25));
        assert_eq!(METER.zoom_for(vec2(0.0, 300.0)), None);
    }

    #[test]
    fn the_limits_run_over_the_zoom_range_in_the_base_s_proportions() {
        assert_eq!(
            METER.limits(),
            ResizeLimits {
                min: (200.0, 150.0),
                max: (1200.0, 900.0),
                aspect_ratio: Some((400, 300)),
            }
        );
    }

    #[test]
    fn a_size_is_fitted_within_the_limits_and_the_screen_keeping_its_proportions() {
        let limits = Some(METER.limits());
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
