//! The curves a plugin gives its host to draw, apart from its own editor.

use crate::parameters::Parameters;
use crate::plugin::Plugin;

/// A curve the plugin gives the host to draw, one of `Plugin::CURVES`, which says what hosts do: what it shows and the
/// ends of its axes, and the meters that move a point along it. Its values are `Plugin::curve_values`'.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    kind: CurveKind,
    across: (f32, f32),
    up: (f32, f32),
    meters: Option<(usize, usize)>,
}

impl Curve {
    /// A curve of `kind`, drawn from the least to the most of `across` and of `up`, each in the unit the kind says. A
    /// host may ask for values past them, and draw axes of its own, as an AU host always does.
    pub const fn new(kind: CurveKind, across: (f32, f32), up: (f32, f32)) -> Self {
        Self {
            kind,
            across,
            up,
            meters: None,
        }
    }

    /// With the meters that say where on the curve the audio is now, which an AAX host that shows it moves a point by:
    /// the indices in `Plugin::METERS` of the one across, a compressor's input, and of the one up, its output or how
    /// far it lowers the gain.
    #[must_use]
    pub const fn with_meters(self, across: usize, up: usize) -> Self {
        Self {
            meters: Some((across, up)),
            ..self
        }
    }

    /// What the curve shows.
    pub const fn kind(&self) -> CurveKind {
        self.kind
    }

    /// The least and the most of the axis across.
    pub const fn across(&self) -> (f32, f32) {
        self.across
    }

    /// The least and the most of the axis up.
    pub const fn up(&self) -> (f32, f32) {
        self.up
    }

    /// The indices in `Plugin::METERS` of the meters across and up.
    pub const fn meters(&self) -> Option<(usize, usize)> {
        self.meters
    }
}

/// What a curve shows, and so the units of its axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CurveKind {
    /// An equalizer's gain in decibels at each frequency in hertz. Pro Tools asks it of a plugin in its EQ category; it
    /// is a CLAP host's gain response and an AU host's frequency response.
    Equalizer,
    /// The level a compressor, a limiter, an expander or a gate gives for each level of its input, both in decibels.
    /// Pro Tools asks it of a plugin in its dynamics category, as the next; it is a CLAP host's transfer curve.
    Dynamics,
    /// How far such a plugin lowers the gain for each level of its input, both in decibels. A CLAP host has no kind of
    /// its own for it.
    Reduction,
}

/// The values of `P`'s curve of `kind` at each of `inputs`, into `values`, as `Plugin::curve_values` gives them, one
/// not a number as the least of the axis up and an infinite one as its end that way: whether the plugin has the curve.
/// `values` holds as many as `inputs`.
pub(crate) fn values<P: Plugin>(
    plugin: &P,
    kind: CurveKind,
    parameters: &Parameters,
    inputs: &[f32],
    values: &mut [f32],
) -> bool {
    let Some(curve) = P::CURVES.iter().find(|curve| curve.kind == kind) else {
        return false;
    };
    let (least, most) = curve.up;
    values.fill(0.0);
    plugin.curve_values(kind, parameters, inputs, values);
    for value in values {
        if !value.is_finite() {
            *value = if *value == f32::INFINITY { most } else { least };
        }
    }
    true
}

/// Panics if two of `curves` are of one kind, an axis is not from a finite least to a greater finite most, or a meter is
/// none of the plugin's `meters`. Evaluated as a constant, it stops the plugin's build.
pub(crate) const fn check(curves: &[Curve], meters: usize) {
    let mut each = 0;
    while each < curves.len() {
        let curve = &curves[each];
        let mut earlier = 0;
        while earlier < each {
            if curves[earlier].kind as u8 == curve.kind as u8 {
                panic!("CURVES lists two curves of a kind: a host asks for a curve by its kind");
            }
            earlier += 1;
        }
        if !rises(curve.across) || !rises(curve.up) {
            panic!("an axis of a curve (CURVES) does not go from a finite least to a greater most");
        }
        if let Some((across, up)) = curve.meters
            && (across >= meters || up >= meters)
        {
            panic!("a curve (CURVES) names a meter past the last of METERS");
        }
        each += 1;
    }
}

/// Whether `axis` goes from a finite least to a greater finite most.
const fn rises((least, most): (f32, f32)) -> bool {
    least.is_finite() && most.is_finite() && least < most
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: (f32, f32) = (-60.0, 0.0);
    const DYNAMICS: Curve = Curve::new(CurveKind::Dynamics, LEVELS, LEVELS);

    #[test]
    #[should_panic(expected = "two curves of a kind")]
    fn two_curves_of_a_kind_are_refused() {
        check(&[DYNAMICS, DYNAMICS], 0);
    }

    #[test]
    #[should_panic(expected = "an axis of a curve")]
    fn an_axis_that_does_not_rise_is_refused() {
        check(&[Curve::new(CurveKind::Reduction, LEVELS, (0.0, -60.0))], 0);
    }

    #[test]
    #[should_panic(expected = "past the last of METERS")]
    fn a_meter_the_plugin_does_not_have_is_refused() {
        check(&[DYNAMICS.with_meters(0, 2)], 2);
    }
}
