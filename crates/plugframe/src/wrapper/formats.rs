//! The values the formats take for plugframe's `#[non_exhaustive]` enums, which other crates cannot match
//! exhaustively: the adapters ask here, so that a new variant must be handled in these matches rather than reaching a
//! wildcard arm of an adapter's.

use crate::curve::CurveKind;
use crate::meter::MeterKind;
use crate::parameter::{DEFAULT_DECIMALS, Parameter, Range};
use crate::parameters::Parameters;
use crate::plugin::{Role, Tail};

/// `tail` in samples; `None` for one that may sound on for ever.
pub fn tail_samples(tail: Tail) -> Option<u32> {
    match tail {
        Tail::None => Some(0),
        Tail::Samples(samples) => Some(samples),
        Tail::Infinite => None,
    }
}

/// Whether an instance of `role` renders offline whatever the host's processing mode, as Pro Tools' AudioSuite
/// plugin does.
pub fn renders_offline(role: Role) -> bool {
    match role {
        Role::Insert => false,
        Role::AudioSuite => true,
    }
}

/// AAX's meter type (`AAX_EMeterType`) of a meter of `kind`. A change of the gain is of another type than a reduction's,
/// whose scale a host turns round.
pub fn aax_meter_type(kind: MeterKind) -> u32 {
    match kind {
        MeterKind::Input => 0,
        MeterKind::Output => 1,
        MeterKind::CompressorReduction => 2,
        MeterKind::GateReduction => 3,
        MeterKind::Analysis => 4,
        MeterKind::Other | MeterKind::GainChange | MeterKind::Phase => 5,
    }
}

/// AAX's orientation (`AAX_EMeterOrientation`) of a meter of `kind`: a level from the bottom, a gain reduction from the
/// top, as the gain reduction meter's, a change of the gain from the centre, and a correlation as a phase meter's dot.
pub fn aax_meter_orientation(kind: MeterKind) -> u32 {
    match kind {
        MeterKind::Input | MeterKind::Output | MeterKind::Analysis | MeterKind::Other => 0,
        MeterKind::CompressorReduction | MeterKind::GateReduction => 1,
        MeterKind::GainChange => 2,
        MeterKind::Phase => 3,
    }
}

/// A meter's value, as `Processor::meters` gives it for `kind`, as a host's meter takes it, from 0 for none to 1 for
/// full: a level as it is, a gain reduction as 1 less the gain, as Pro Tools takes them, a change of the gain from 0.5
/// for none by half of what a reduction as far takes, up or down, and a correlation from 0 for -1. A value that is no
/// number is the meter's at rest.
pub fn meter_level(kind: MeterKind, value: f32) -> f32 {
    let value = if value.is_nan() { kind.rest() } else { value };
    let lowered = |decibels: f32| 1.0 - 10f32.powf(-decibels / 20.0);
    let level = match kind {
        MeterKind::Input | MeterKind::Output | MeterKind::Analysis | MeterKind::Other => value,
        MeterKind::CompressorReduction | MeterKind::GateReduction => lowered(value),
        MeterKind::GainChange => 0.5 + 0.5 * lowered(value.abs()).copysign(value),
        MeterKind::Phase => (value + 1.0) / 2.0,
    };
    level.clamp(0.0, 1.0)
}

/// How a host draws the axes of a kind of curve.
pub struct CurveAxes {
    /// The axis across, with its unit.
    pub across: &'static str,
    /// The axis up, with its unit.
    pub up: &'static str,
    /// The axis across is of frequencies, spaced logarithmically.
    pub logarithmic: bool,
}

/// How a host draws the axes of a curve of `kind`.
pub fn curve_axes(kind: CurveKind) -> CurveAxes {
    let (across, up, logarithmic) = match kind {
        CurveKind::Equalizer => ("Frequency (Hz)", "Gain (dB)", true),
        CurveKind::Dynamics => ("Input (dB)", "Output (dB)", false),
        CurveKind::Reduction => ("Input (dB)", "Reduction (dB)", false),
    };
    CurveAxes {
        across,
        up,
        logarithmic,
    }
}

/// The most a gain reduction shows, in decibels: the range of 24-bit audio, past which nothing is left to lower.
const MOST_REDUCTION_DB: f32 = 144.0;

/// `reduction`, as `Processor::gain_reduction` gives it, as VST3 and CLAP hosts take a change of the gain: in decibels,
/// below 0 for a gain lowered, 0 for none or a value that is no number, and finite, a gain lowered to nothing at
/// `MOST_REDUCTION_DB`.
pub fn gain_adjustment(reduction: f32) -> f64 {
    if reduction > 0.0 {
        -f64::from(reduction.min(MOST_REDUCTION_DB))
    } else {
        0.0
    }
}

/// Sets the parameter at `index` of `parameters` to `normalized`, as a host's change does; whether that changed its
/// value. Nothing for one hosts do not set: a read-only or a hidden one. Allocates nothing.
pub fn set_by_host(parameters: &Parameters, index: usize, normalized: f64) -> bool {
    parameters.info(index).is_some_and(Parameter::is_the_hosts)
        && parameters.set_normalized(index, normalized)
}

/// `plain`, a value of `parameter`, as a format that takes plain values gives it to its host: within the parameter's
/// bounds, a taper's −∞ at its least, which the parameter reads back as −∞.
pub fn host_plain(parameter: &Parameter, plain: f64) -> f64 {
    let (min, max) = parameter.bounds();
    plain.clamp(min, max)
}

/// Whether a host that knows the parameter's unit may write its values itself and lose nothing of their text: numbers
/// of the usual decimals, without a text of the plugin's own or a value read as a name.
pub fn host_may_write(parameter: &Parameter) -> bool {
    let numbers = match parameter.range() {
        Range::Linear { .. }
        | Range::Logarithmic { .. }
        | Range::Skewed { .. }
        | Range::Steps { .. } => true,
        Range::Tapered(taper) => !taper.has_negative_infinity() && taper.top_label().is_none(),
        Range::Toggle | Range::Choice(_) | Range::SlottedChoice { .. } => false,
    };
    numbers && parameter.own_text.is_none() && parameter.decimals() == DEFAULT_DECIMALS
}

/// How the formats list a parameter of a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RangeShape {
    /// A list of labels, one for each value: a VST3 list, a CLAP enum, an AU indexed parameter.
    pub list: bool,
    /// Off or on: an AU boolean parameter.
    pub toggle: bool,
}

/// How the formats list a parameter of `range`.
pub fn range_shape(range: &Range) -> RangeShape {
    match range {
        Range::Choice(_) => RangeShape {
            list: true,
            ..RangeShape::default()
        },
        Range::Toggle => RangeShape {
            toggle: true,
            ..RangeShape::default()
        },
        // Steps, not a list, so that a host that lists only a list's values lists no slot left for later choices. AU
        // glue lists a slotted choice's choices alone, from the parameter's own range.
        Range::Linear { .. }
        | Range::Logarithmic { .. }
        | Range::Skewed { .. }
        | Range::Steps { .. }
        | Range::SlottedChoice { .. }
        | Range::Tapered(_) => RangeShape::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meter_s_level_is_its_value_or_1_less_the_gain_from_0_to_1() {
        assert_eq!(meter_level(MeterKind::Output, 0.5), 0.5);
        assert_eq!(meter_level(MeterKind::Input, 2.0), 1.0);
        assert_eq!(meter_level(MeterKind::Analysis, -1.0), 0.0);
        assert_eq!(meter_level(MeterKind::Other, f32::NAN), 0.0);
        assert_eq!(meter_level(MeterKind::GateReduction, 0.0), 0.0);
        // 6 dB down: half the gain, near enough.
        let half = meter_level(MeterKind::CompressorReduction, 6.0206);
        assert!((half - 0.5).abs() < 1e-4, "{half}");
        assert_eq!(
            meter_level(MeterKind::CompressorReduction, f32::INFINITY),
            1.0
        );
    }

    #[test]
    fn a_change_of_the_gain_shows_from_the_middle_and_a_correlation_from_opposite_to_the_same() {
        let change = |decibels| meter_level(MeterKind::GainChange, decibels);
        assert_eq!(change(0.0), 0.5);
        assert_eq!(change(f32::NAN), 0.5);
        // 6 dB down or up: half of half the scale, near enough.
        assert!((change(-6.0206) - 0.25).abs() < 1e-4);
        assert!((change(6.0206) - 0.75).abs() < 1e-4);
        assert_eq!(change(f32::NEG_INFINITY), 0.0);
        assert_eq!(change(f32::INFINITY), 1.0);
        let phase = |correlation| meter_level(MeterKind::Phase, correlation);
        assert_eq!([phase(-1.0), phase(0.0), phase(1.0)], [0.0, 0.5, 1.0]);
        assert_eq!([phase(-2.0), phase(2.0)], [0.0, 1.0]);
        assert_eq!(phase(f32::NAN), 1.0, "silence, which has none");
    }

    #[test]
    fn a_gain_reduction_is_a_finite_change_of_the_gain_never_above_0() {
        assert_eq!(gain_adjustment(6.0), -6.0);
        assert_eq!(gain_adjustment(-6.0), 0.0);
        assert_eq!(gain_adjustment(f32::NAN), 0.0);
        let silenced = gain_adjustment(f32::INFINITY);
        assert!(silenced.is_finite() && silenced < gain_adjustment(100.0));
    }

    #[test]
    fn a_host_takes_a_taper_s_negative_infinity_as_its_least() {
        use crate::parameter::Taper;
        let level = Parameter::new(
            "level",
            "Level",
            Range::Tapered(
                Taper::new(-60.0, 12.0, |n| -60.0 + 72.0 * n, |p| (p + 60.0) / 72.0)
                    .with_negative_infinity(),
            ),
            0.0,
        );
        assert_eq!(host_plain(&level, f64::NEG_INFINITY), -60.0);
        assert_eq!(level.normalized(host_plain(&level, f64::NEG_INFINITY)), 0.0);
        assert_eq!(level.plain(level.normalized(-60.0)), f64::NEG_INFINITY);
        assert_eq!(host_plain(&level, -6.0), -6.0);
        assert_eq!(range_shape(&level.range()), RangeShape::default());
    }

    #[test]
    fn a_slotted_choice_is_steps_where_a_choice_is_a_list() {
        let labels: &[&str] = &["Bell", "Shelf"];
        assert!(range_shape(&Range::Choice(labels)).list);
        assert!(!range_shape(&Range::SlottedChoice { labels, slots: 24 }).list);
    }
}
