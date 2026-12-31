//! The meters a plugin shows its host beside its own editor.

/// A meter the plugin shows the host (`Plugin::METERS`): its name, and what it measures, which tells the host how and
/// where to show it. Its value over each block is the processor's (`Processor::meters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Meter {
    name: &'static str,
    kind: MeterKind,
    decays: bool,
}

impl Meter {
    /// A meter named `name`, as hosts show it to the user, of `kind`.
    pub const fn new(name: &'static str, kind: MeterKind) -> Self {
        Self {
            name,
            kind,
            decays: true,
        }
    }

    /// Shows each value as it comes, without the fall a host gives its meters.
    #[must_use]
    pub const fn without_decay(self) -> Self {
        Self {
            decays: false,
            ..self
        }
    }

    /// The meter's name, as hosts show it to the user.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What the meter measures.
    pub const fn kind(&self) -> MeterKind {
        self.kind
    }

    /// Whether the host lets the meter fall as it does its own: unless it is `without_decay`.
    pub const fn decays(&self) -> bool {
        self.decays
    }
}

/// What a meter measures, which says what its value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MeterKind {
    /// The level of the input, as the processor takes it (after its input gain, say): its peak over the block, as an
    /// amplitude, 1 at full scale.
    Input,
    /// The level of the output, as the processor gives it: its peak over the block, as an amplitude, 1 at full scale.
    Output,
    /// How far a compressor or a limiter lowers the gain, at most over the block, in decibels, as
    /// `Processor::gain_reduction`: 0 for none, 6 for a gain 6 dB down.
    CompressorReduction,
    /// How far an expander or a gate lowers the gain, at most over the block, in decibels: 0 for none.
    GateReduction,
    /// A level the plugin measures, as a band of a spectrum analyser's, from 0 to 1.
    Analysis,
    /// Anything else the plugin measures, from 0 to 1.
    Other,
    /// How far the plugin changes the gain, up or down, over the block, in decibels: 6 for a gain 6 dB up, -6 for one
    /// 6 dB down, 0 for none; of a block with both, the one farther from none. As a compressor's that also raises. The
    /// host's meter shows it from its middle, up or down.
    GainChange,
    /// The correlation of two channels, from -1, opposite, to 1, the same: the least over the block. One that is no
    /// number, as silence has none, shows as 1.
    Phase,
}

impl MeterKind {
    /// What a meter of the kind reads while the plugin changes and measures nothing, as over a bypassed block.
    pub(crate) fn rest(self) -> f32 {
        match self {
            MeterKind::Input
            | MeterKind::Output
            | MeterKind::CompressorReduction
            | MeterKind::GateReduction
            | MeterKind::Analysis
            | MeterKind::Other
            | MeterKind::GainChange => 0.0,
            MeterKind::Phase => 1.0,
        }
    }

    /// What a meter of the kind reads over two parts of a block, or two groups of channels, that read `one` and
    /// `other`: the most, but of `GainChange` the one farther from none, and of `Phase` the least. One that is no
    /// number leaves the other.
    pub(crate) fn joined(self, one: f32, other: f32) -> f32 {
        match self {
            MeterKind::Input
            | MeterKind::Output
            | MeterKind::CompressorReduction
            | MeterKind::GateReduction
            | MeterKind::Analysis
            | MeterKind::Other => one.max(other),
            MeterKind::GainChange => {
                if one.is_nan() || other.abs() > one.abs() {
                    other
                } else {
                    one
                }
            }
            MeterKind::Phase => one.min(other),
        }
    }
}

/// Puts each of `values`, one for each of `meters`, at its meter's rest.
pub fn rest(meters: &[Meter], values: &mut [f32]) {
    for (value, meter) in values.iter_mut().zip(meters) {
        *value = meter.kind.rest();
    }
}

/// Joins to each of `values`, one for each of `meters`, what another part of the block or another group of channels
/// read, `others`, as its meter's kind says.
pub fn join(meters: &[Meter], values: &mut [f32], others: &[f32]) {
    for ((value, &other), meter) in values.iter_mut().zip(others).zip(meters) {
        *value = meter.kind.joined(*value, other);
    }
}

/// The most meters a plugin shows. A choice of room: the glue reads a block's levels into arrays of as many on the
/// stack, 64 bytes, and `PF_MAX_METERS` in its `plugframe.h` is the same number.
pub const MAX_METERS: usize = 16;
/// The longest name of a meter, in bytes, which the glue's C++ takes the name in room for.
const MAX_NAME_BYTES: usize = 255;

/// Checks a plugin's meters as it builds: at most `MAX_METERS`, each with a name that is not empty and of at most
/// `MAX_NAME_BYTES`.
pub(crate) const fn check(meters: &[Meter]) {
    if meters.len() > MAX_METERS {
        panic!("a plugin lists more than 16 meters (METERS): list at most 16");
    }
    let mut each = 0;
    while each < meters.len() {
        if meters[each].name.is_empty() {
            panic!("a meter's name is empty (METERS): hosts show the user each meter by its name");
        }
        if meters[each].name.len() > MAX_NAME_BYTES {
            panic!("a meter's name is longer than 255 bytes (METERS): shorten it");
        }
        each += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVEL: Meter = Meter::new("Level", MeterKind::Output);

    #[test]
    fn named_meters_up_to_the_most_pass() {
        check(&[]);
        check(&[LEVEL; MAX_METERS]);
    }

    #[test]
    fn a_part_that_reads_no_number_leaves_what_the_others_read() {
        for kind in [
            MeterKind::Output,
            MeterKind::CompressorReduction,
            MeterKind::GainChange,
            MeterKind::Phase,
        ] {
            assert_eq!(kind.joined(-0.5, f32::NAN), -0.5, "{kind:?}");
            assert_eq!(kind.joined(f32::NAN, -0.5), -0.5, "{kind:?}");
        }
    }

    #[test]
    #[should_panic(expected = "more than 16 meters")]
    fn more_meters_than_the_most_are_refused() {
        check(&[LEVEL; MAX_METERS + 1]);
    }

    #[test]
    #[should_panic(expected = "meter's name is longer than 255 bytes")]
    fn a_meter_with_a_name_too_long_is_refused() {
        const LONG: &str = match str::from_utf8(&[b'm'; MAX_NAME_BYTES + 1]) {
            Ok(name) => name,
            Err(_) => "",
        };
        check(&[Meter::new(LONG, MeterKind::Input)]);
    }

    #[test]
    #[should_panic(expected = "meter's name is empty")]
    fn a_meter_without_a_name_is_refused() {
        check(&[LEVEL, Meter::new("", MeterKind::Input)]);
    }
}
