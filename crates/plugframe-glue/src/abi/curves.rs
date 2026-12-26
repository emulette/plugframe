//! The curves the glue gives its host to draw, by their kinds.

use std::mem::offset_of;
use std::slice;

use plugframe::{CurveKind, panics};

use super::plugin::{PfPlugin, glued};

/// `plugframe_curve`'s kind of an equalizer's curve.
const PF_CURVE_EQUALIZER: u32 = 0;
/// `plugframe_curve`'s kind of the levels a dynamics plugin gives.
const PF_CURVE_DYNAMICS: u32 = 1;
/// `plugframe_curve`'s kind of how far a dynamics plugin lowers the gain.
const PF_CURVE_REDUCTION: u32 = 2;
/// A curve's meter where it has none.
const PF_NO_METER: u32 = u32::MAX;

/// A curve's axes and the meters along them, by their indices among the plugin's.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PfCurve {
    across_min: f32,
    across_max: f32,
    up_min: f32,
    up_max: f32,
    across_meter: u32,
    up_meter: u32,
}

// The layout `plugframe.h` gives it.
const _: () = assert!(size_of::<PfCurve>() == 24 && offset_of!(PfCurve, across_meter) == 16);

/// The kind of curve numbered `kind`; `None` for a number of none.
fn curve_kind(kind: u32) -> Option<CurveKind> {
    match kind {
        PF_CURVE_EQUALIZER => Some(CurveKind::Equalizer),
        PF_CURVE_DYNAMICS => Some(CurveKind::Dynamics),
        PF_CURVE_REDUCTION => Some(CurveKind::Reduction),
        _ => None,
    }
}

/// Writes the axes and the meters of the plugin's curve of `kind` (`PF_CURVE_*`) to `curve`; whether the plugin has one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `curve` is null or writable.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_curve(
    plugin: *const PfPlugin,
    kind: u32,
    curve: *mut PfCurve,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a writable curve or null.
        let Some(curve) = (unsafe { curve.as_mut() }) else {
            return false;
        };
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let Some(found) = curve_kind(kind).and_then(|kind| glued.curve(kind)) else {
            return false;
        };
        let meter = |index: Option<usize>| {
            index
                .and_then(|index| u32::try_from(index).ok())
                .unwrap_or(PF_NO_METER)
        };
        *curve = PfCurve {
            across_min: found.across().0,
            across_max: found.across().1,
            up_min: found.up().0,
            up_max: found.up().1,
            across_meter: meter(found.meters().map(|(across, _)| across)),
            up_meter: meter(found.meters().map(|(_, up)| up)),
        };
        true
    })
}

/// Notes the normalized `value` an AAX host has for the parameter at `index`, or for the host bypass at the plugin's
/// parameter count, which the curves are drawn for from now: `plugframe_restore` has them drawn for the values it sets.
/// On any thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_set_curve_parameter(
    plugin: *const PfPlugin,
    index: u32,
    value: f64,
) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.set_curve_parameter(index as usize, value);
    });
}

/// Writes the plugin's curve of `kind` (`PF_CURVE_*`) at each of `inputs` to `values`, `count` of each; whether the
/// plugin has one. On any thread but the audio one, on several at a time.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `inputs` is null or holds `count` values, and `values` is null or
/// holds as many writable ones, none of them of `inputs`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_curve_values(
    plugin: *const PfPlugin,
    kind: u32,
    inputs: *const f32,
    values: *mut f32,
    count: u32,
) -> bool {
    panics::caught(false, || {
        let Some(kind) = curve_kind(kind) else {
            return false;
        };
        let (inputs, values) = if count == 0 {
            (&[][..], &mut [][..])
        } else if inputs.is_null() || values.is_null() {
            return false;
        } else {
            // SAFETY: the caller passes `count` of each, the values written nowhere else during the call.
            unsafe {
                (
                    slice::from_raw_parts(inputs, count as usize),
                    slice::from_raw_parts_mut(values, count as usize),
                )
            }
        };
        // SAFETY: the caller passes a live instance.
        unsafe { glued(plugin) }.curve_values(kind, inputs, values)
    })
}

#[cfg(test)]
mod tests {
    use plugframe::{Curve, Meter, MeterKind, Parameter, Parameters, Plugin, PluginError, Setup};
    use plugframe::{Param, Range};

    use super::*;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free};

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new(
            "threshold",
            "Threshold",
            Range::Linear {
                min: -60.0,
                max: 0.0,
            },
            -20.0,
        ),
        Parameter::new(
            "trim",
            "Trim",
            Range::Linear {
                min: -12.0,
                max: 12.0,
            },
            0.0,
        )
        .hidden(),
    ];
    const THRESHOLD: Param<f64> = Param::new(&PARAMETERS, 0);
    const TRIM: Param<f64> = Param::new(&PARAMETERS, 1);

    /// A limiter at its threshold and its trim, which hosts do not have, whose curve is not a number at an input that is
    /// not one, and falls to nothing below -100 dB.
    struct Limiter;

    impl Plugin for Limiter {
        const NAME: &'static str = "Limiter";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const METERS: &'static [Meter] = &[
            Meter::new("Output", MeterKind::Output),
            Meter::new("Input", MeterKind::Input),
        ];
        const CURVES: &'static [Curve] =
            &[Curve::new(CurveKind::Dynamics, (-60.0, 0.0), (-48.0, 6.0)).with_meters(1, 0)];
        type Processor = Passing;

        fn new() -> Self {
            Limiter
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn curve_values(
            &self,
            _kind: CurveKind,
            parameters: &Parameters,
            inputs: &[f32],
            values: &mut [f32],
        ) {
            let threshold = (parameters.value(THRESHOLD) + parameters.value(TRIM)) as f32;
            for (value, &input) in values.iter_mut().zip(inputs) {
                *value = if input < -100.0 {
                    f32::NEG_INFINITY
                } else if input > threshold {
                    threshold
                } else {
                    input
                };
            }
        }
    }

    #[test]
    fn a_curve_follows_the_host_s_parameters_and_its_values_are_finite() {
        // SAFETY: the format is a nul-terminated string.
        let plugin = unsafe { new::<Limiter>(c"test".as_ptr(), PF_KIND_EFFECT) };
        // SAFETY: `plugin` is the live instance made above.
        let glued = unsafe { glued(plugin) };
        let values = |kind| {
            let inputs = [-30.0, -10.0, -120.0, f32::NAN];
            let mut values = [1.0; 4];
            // SAFETY: the instance is live, and each array holds as many values as passed.
            let has = unsafe {
                plugframe_curve_values(plugin, kind, inputs.as_ptr(), values.as_mut_ptr(), 4)
            };
            has.then_some(values)
        };
        assert_eq!(
            values(PF_CURVE_DYNAMICS),
            Some([-30.0, -20.0, -48.0, -48.0])
        );
        let audio = glued.parameters().value(THRESHOLD);
        // SAFETY: the instance is live.
        unsafe { plugframe_set_curve_parameter(plugin, 0, 1.0 / 3.0) };
        assert_eq!(
            glued.parameters().value(THRESHOLD),
            audio,
            "the audio takes the value the host gives it with the buffer"
        );
        assert_eq!(
            values(PF_CURVE_DYNAMICS),
            Some([-40.0, -40.0, -48.0, -48.0])
        );
        glued.parameters().set_value(TRIM, -12.0);
        assert_eq!(
            values(PF_CURVE_DYNAMICS),
            Some([-52.0, -52.0, -48.0, -48.0]),
            "a hidden parameter as the instance has it"
        );
        for none in [PF_CURVE_EQUALIZER, PF_CURVE_REDUCTION, 3] {
            assert_eq!(values(none), None);
        }
        // SAFETY: the instance is live, freed once.
        unsafe { plugframe_free(plugin) };
    }

    #[test]
    fn a_curve_s_axes_and_meters_are_the_plugin_s() {
        // SAFETY: the format is a nul-terminated string.
        let plugin = unsafe { new::<Limiter>(c"test".as_ptr(), PF_KIND_EFFECT) };
        let curve = |kind| {
            let mut curve = PfCurve {
                across_min: 0.0,
                across_max: 0.0,
                up_min: 0.0,
                up_max: 0.0,
                across_meter: 0,
                up_meter: 0,
            };
            // SAFETY: the instance is live and the curve writable.
            unsafe { plugframe_curve(plugin, kind, &mut curve) }.then_some(curve)
        };
        assert_eq!(
            curve(PF_CURVE_DYNAMICS),
            Some(PfCurve {
                across_min: -60.0,
                across_max: 0.0,
                up_min: -48.0,
                up_max: 6.0,
                across_meter: 1,
                up_meter: 0,
            })
        );
        assert_eq!(curve(PF_CURVE_REDUCTION), None);
        // SAFETY: the instance is live, freed once.
        unsafe { plugframe_free(plugin) };
    }
}
