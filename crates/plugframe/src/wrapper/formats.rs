//! The values the formats take for plugframe's `#[non_exhaustive]` enums, which other crates cannot match
//! exhaustively: the adapters ask here, so that a new variant must be handled in these matches rather than reaching a
//! wildcard arm of an adapter's.

use crate::parameter::{Parameter, Range};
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

/// `plain`, a value of `parameter`, as a format that takes plain values gives it to its host: within the parameter's
/// bounds, a taper's −∞ at its least, which the parameter reads back as −∞.
pub fn host_plain(parameter: &Parameter, plain: f64) -> f64 {
    let (min, max) = parameter.bounds();
    plain.clamp(min, max)
}

/// `plain`, a value of `parameter`, as a format whose host shows the unit within the text gives it, as CLAP's do: the
/// parameter's text and its unit, a taper's top label without it.
pub fn host_text(parameter: &Parameter, plain: f64) -> String {
    parameter.text_with_unit(plain)
}

/// How the formats list a parameter of a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RangeShape {
    /// A list of labels, one for each value: a VST3 list, a CLAP enum, an AU indexed parameter.
    pub list: bool,
    /// Off or on: an AU boolean parameter.
    pub toggle: bool,
    /// Along a logarithmic taper: an AU logarithmic parameter.
    pub logarithmic: bool,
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
        Range::Logarithmic { .. } => RangeShape {
            logarithmic: true,
            ..RangeShape::default()
        },
        Range::Linear { .. } | Range::Skewed { .. } | Range::Steps { .. } | Range::Tapered(_) => {
            RangeShape::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tail_is_counted_in_samples_and_an_infinite_one_in_none() {
        assert_eq!(tail_samples(Tail::None), Some(0));
        assert_eq!(tail_samples(Tail::Samples(480)), Some(480));
        assert_eq!(tail_samples(Tail::Infinite), None);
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
}
