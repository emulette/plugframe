//! Why a bundle test of the instrument probe skips a format: what it cannot judge there.

#[cfg(target_os = "macos")]
pub const AU_MIDI_ALONE: &str =
    "an AU takes MIDI alone: notes have no ids, and of their expressions only pressure comes";
#[cfg(target_os = "macos")]
pub const AU_INSTRUMENT_BYPASS: &str = "plughost refuses to bypass an AU instrument without asking the unit, where a host sets the bypass property the instrument offers, as it sets an effect's";
