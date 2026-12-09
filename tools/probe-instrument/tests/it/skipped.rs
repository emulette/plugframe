//! Why a bundle test of the instrument probe skips a format: what it cannot judge there.

pub const NO_EVENTS_IN_NO_FRAMES: &str = "plughost takes an event only at an offset inside its block, so a block of no frames carries none";
pub const CLAP_NOTES_BY_KEY: &str = "plughost addresses each CLAP note event by its port, channel and key, and sends no choke: a note off of no key or channel, or of a note id alone, and a choke cannot be played";
pub const CLAP_SLEEP_UNSEEN: &str =
    "plughost does not say whether a CLAP plugin asks to sleep: it reads no process status";
pub const CLAP_ONLY: &str =
    "only CLAP ends notes of no key, of an id alone or by a choke, and lets a plugin sleep";
#[cfg(target_os = "macos")]
pub const AU_MIDI_ALONE: &str =
    "an AU takes MIDI alone: notes have no ids, and of their expressions only pressure comes";
