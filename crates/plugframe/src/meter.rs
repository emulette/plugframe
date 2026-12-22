//! The meters a plugin shows its host beside its own editor.

/// A meter the plugin shows the host, as Pro Tools shows an AAX plugin's in its mixer and on its insert: its name, and
/// what it measures, which tells the host how to show it. Its value over each block is the processor's
/// (`Processor::meters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Meter {
    name: &'static str,
    kind: MeterKind,
}

impl Meter {
    /// A meter named `name`, as hosts show it to the user, of `kind`.
    pub const fn new(name: &'static str, kind: MeterKind) -> Self {
        Self { name, kind }
    }

    /// The meter's name, as hosts show it to the user.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// What the meter measures.
    pub const fn kind(&self) -> MeterKind {
        self.kind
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
}

/// The most meters a plugin shows.
pub(crate) const MAX_METERS: usize = 16;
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
