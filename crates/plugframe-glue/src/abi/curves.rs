//! The curves the glue gives its host to draw, by their kinds, and the bands of an equalizer.

use std::mem::offset_of;
use std::slice;

use plugframe::{BandKind, BandState, CurveKind, panics};

use super::plugin::{PfPlugin, glued};

/// `plugframe_curve`'s kind of an equalizer's curve.
const PF_CURVE_EQUALIZER: u32 = 0;
/// `plugframe_curve`'s kind of the levels a dynamics plugin gives.
const PF_CURVE_DYNAMICS: u32 = 1;
/// `plugframe_curve`'s kind of how far a dynamics plugin lowers the gain.
const PF_CURVE_REDUCTION: u32 = 2;
/// A curve's meter where it has none.
const PF_NO_METER: u32 = u32::MAX;

/// `plugframe_equalizer_band`'s kinds of band.
const PF_BAND_HIGH_PASS: u32 = 0;
const PF_BAND_LOW_SHELF: u32 = 1;
const PF_BAND_BELL: u32 = 2;
const PF_BAND_HIGH_SHELF: u32 = 3;
const PF_BAND_LOW_PASS: u32 = 4;
const PF_BAND_NOTCH: u32 = 5;
/// `plugframe_equalizer_band`'s states of a band.
const PF_BAND_ON: u32 = 0;
const PF_BAND_BYPASSED: u32 = 1;
const PF_BAND_REMOVED: u32 = 2;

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

/// Notes the normalized `value` the host has for the parameter at `index`, or for the host bypass at the plugin's
/// parameter count, which the curves are drawn and the equalizer's bands given for from now: `plugframe_restore` has them
/// so for the values it sets.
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

/// Writes the kind (`PF_BAND_HIGH_PASS` to `PF_BAND_NOTCH`) and the state (`PF_BAND_ON` to `PF_BAND_REMOVED`) of the
/// band of the plugin's equalizer the parameter at `index` is one of; whether it is one of a band, and nothing written
/// where it is not. On any thread but the audio one, on several at a time.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `kind` and `state` are each null or writable.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_equalizer_band(
    plugin: *const PfPlugin,
    index: u32,
    kind: *mut u32,
    state: *mut u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let index = index as usize;
        // The host bypass, past the plugin's own, is no band's.
        if index >= glued.parameters().bypass_index() {
            return false;
        }
        let Some(band) = glued.equalizer_band(index) else {
            return false;
        };
        let kind_number = match band.kind() {
            BandKind::HighPass => PF_BAND_HIGH_PASS,
            BandKind::LowShelf => PF_BAND_LOW_SHELF,
            BandKind::Bell => PF_BAND_BELL,
            BandKind::HighShelf => PF_BAND_HIGH_SHELF,
            BandKind::LowPass => PF_BAND_LOW_PASS,
            BandKind::Notch => PF_BAND_NOTCH,
            // `BandKind` may gain a kind this format has no word for.
            _ => return false,
        };
        let state_number = match band.state() {
            BandState::On => PF_BAND_ON,
            BandState::Bypassed => PF_BAND_BYPASSED,
            BandState::Removed => PF_BAND_REMOVED,
            _ => return false,
        };
        // SAFETY: the caller passes writable numbers or null.
        let (Some(kind), Some(state)) = (unsafe { (kind.as_mut(), state.as_mut()) }) else {
            return false;
        };
        (*kind, *state) = (kind_number, state_number);
        true
    })
}

/// A frequency in hertz a host asks an equalizer's gain at, and the gain in decibels.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct PfResponseBin {
    frequency: f64,
    magnitude: f64,
}

// The layout `plugframe.h` gives it.
const _: () =
    assert!(size_of::<PfResponseBin>() == 16 && offset_of!(PfResponseBin, magnitude) == 8);

/// How many bins the plugin is asked for at a time: `Plugin::curve_values` is promised a few hundred.
const BINS_AT_A_TIME: usize = 256;

/// Writes the gain of the plugin's equalizer's curve at the frequency of each of the `count` bins, up to the first with
/// a negative one, from which on they are left as they are: a frequency that is not finite has the least of the curve's
/// axis up. Whether the plugin has the curve. On any thread but the audio one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`; `bins` is null or holds `count` bins, which nothing else refers to
/// during the call.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_frequency_response(
    plugin: *const PfPlugin,
    bins: *mut PfResponseBin,
    count: u32,
) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        let glued = unsafe { glued(plugin) };
        let Some(curve) = glued.curve(CurveKind::Equalizer) else {
            return false;
        };
        if bins.is_null() {
            return false;
        }
        // SAFETY: the caller passes `count` bins, not null, which nothing else refers to during the call.
        let bins = unsafe { slice::from_raw_parts_mut(bins, count as usize) };
        let asked = bins
            .iter()
            .position(|bin| bin.frequency < 0.0)
            .unwrap_or(bins.len());
        for bins in bins[..asked].chunks_mut(BINS_AT_A_TIME) {
            let (mut inputs, mut values) = ([0.0; BINS_AT_A_TIME], [0.0; BINS_AT_A_TIME]);
            let (inputs, values) = (&mut inputs[..bins.len()], &mut values[..bins.len()]);
            // One past an `f32`'s range is not finite either. The plugin is asked at a frequency of its axis instead.
            let finite = |bin: &PfResponseBin| (bin.frequency as f32).is_finite();
            for (input, bin) in inputs.iter_mut().zip(&*bins) {
                *input = if finite(bin) {
                    bin.frequency as f32
                } else {
                    curve.across().0
                };
            }
            glued.curve_values(CurveKind::Equalizer, inputs, values);
            for (bin, &value) in bins.iter_mut().zip(&*values) {
                bin.magnitude = f64::from(if finite(bin) { value } else { curve.up().0 });
            }
        }
        true
    })
}

#[cfg(test)]
mod tests {
    use plugframe::{
        Curve, EqualizerBand, Meter, MeterKind, Parameter, Parameters, Plugin, PluginError, Setup,
    };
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

    const BANDS: [Parameter; 3] = [
        Parameter::new("kind", "Kind", Range::Choice(&["Bell", "Low Cut"]), 0.0),
        Parameter::new("on", "On", Range::Toggle, 1.0),
        Parameter::new("mix", "Mix", Range::Toggle, 1.0),
    ];

    /// An equalizer of one band and no curve, whose third parameter is none of the band's.
    struct Banded;

    impl Plugin for Banded {
        const NAME: &'static str = "Banded";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &BANDS;
        type Processor = Passing;

        fn new() -> Self {
            Banded
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn equalizer_band(&self, index: usize, parameters: &Parameters) -> Option<EqualizerBand> {
            let kind = match parameters.plain(0usize) {
                0.0 => BandKind::Bell,
                _ => BandKind::HighPass,
            };
            let state = match parameters.plain(1usize) {
                0.0 => BandState::Removed,
                _ => BandState::On,
            };
            // Of the bypass, which the glue does not ask for, too.
            (index != 2).then(|| EqualizerBand::new(kind).with_state(state))
        }
    }

    #[test]
    fn an_equalizer_s_band_is_each_of_its_parameters_and_follows_the_host_s_values() {
        // SAFETY: the format is a nul-terminated string.
        let plugin = unsafe { new::<Banded>(c"test".as_ptr(), PF_KIND_EFFECT) };
        let band = |index| {
            let (mut kind, mut state) = (9, 9);
            // SAFETY: the instance is live and the numbers writable.
            let has = unsafe { plugframe_equalizer_band(plugin, index, &mut kind, &mut state) };
            assert!(has || (kind, state) == (9, 9), "nothing is written");
            has.then_some((kind, state))
        };
        for index in [0, 1] {
            assert_eq!(band(index), Some((PF_BAND_BELL, PF_BAND_ON)));
        }
        // SAFETY: the instance is live.
        unsafe {
            plugframe_set_curve_parameter(plugin, 0, 1.0);
            plugframe_set_curve_parameter(plugin, 1, 0.0);
        }
        for index in [0, 1] {
            assert_eq!(band(index), Some((PF_BAND_HIGH_PASS, PF_BAND_REMOVED)));
        }
        for index in [2, 3, u32::MAX] {
            assert_eq!(band(index), None, "{index}");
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

    /// An equalizer that gives each frequency's own number of hertz as its gain.
    struct Response;

    impl Plugin for Response {
        const NAME: &'static str = "Response";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const CURVES: &'static [Curve] = &[Curve::new(
            CurveKind::Equalizer,
            (20.0, 20_000.0),
            (-24.0, 24.0),
        )];
        type Processor = Passing;

        fn new() -> Self {
            Response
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
            _parameters: &Parameters,
            inputs: &[f32],
            values: &mut [f32],
        ) {
            assert!(inputs.len() <= 512 && inputs.iter().all(|input| input.is_finite()));
            values.copy_from_slice(inputs);
        }
    }

    /// The magnitudes `P` gives for `frequencies`, each 7 before; `None` for a plugin without the curve.
    fn response<P: Plugin>(frequencies: &[f64]) -> Option<Vec<f64>> {
        let mut bins: Vec<_> = frequencies
            .iter()
            .map(|&frequency| PfResponseBin {
                frequency,
                magnitude: 7.0,
            })
            .collect();
        // SAFETY: the format is a nul-terminated string; the instance is live, and freed once after; the bins are as
        // many as given.
        let has = unsafe {
            let plugin = new::<P>(c"test".as_ptr(), PF_KIND_EFFECT);
            let has = plugframe_frequency_response(plugin, bins.as_mut_ptr(), bins.len() as u32);
            plugframe_free(plugin);
            has
        };
        has.then(|| bins.iter().map(|bin| bin.magnitude).collect())
    }

    #[test]
    fn a_frequency_response_is_the_equalizer_s_up_to_the_first_negative_frequency() {
        assert_eq!(
            response::<Response>(&[100.0, f64::NAN, f64::INFINITY, 1e300, 0.0, -1.0, 200.0]),
            Some(vec![100.0, -24.0, -24.0, -24.0, 0.0, 7.0, 7.0])
        );
        let all: Vec<_> = (0..1_024).map(f64::from).collect();
        assert_eq!(response::<Response>(&all), Some(all.clone()));
        assert_eq!(response::<Limiter>(&[100.0]), None);
    }
}
