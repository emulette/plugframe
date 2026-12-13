//! Why a bundle test of the instrument probe skips a format: what it cannot judge there.

pub const MPE_VST3_ALONE: &str = "plughost turns MPE into note expressions for VST3 alone, by the plugin's physical mapping; a CLAP or AU instrument takes MPE as MIDI";

#[cfg(target_os = "macos")]
pub const AU_MIDI_ALONE: &str =
    "an AU takes MIDI alone: notes have no ids, and of their expressions only pressure comes";
#[cfg(target_os = "macos")]
pub const AU_INSTRUMENT_BYPASS: &str = "plughost refuses to bypass an AU instrument without asking the unit, where a host sets the bypass property the instrument offers, as it sets an effect's";
#[cfg(target_os = "macos")]
pub const AU_STATE_REFUSED: &str = "plughost restores an AU's state through AUAudioUnit's fullStateForDocument, which tells it no error, into a fresh instance that then takes the unit's place, where a host that sets the class info is told the unit refused it and keeps the unit as it was";
