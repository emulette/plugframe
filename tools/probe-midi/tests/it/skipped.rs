//! Why a bundle test of the MIDI effect probe skips a format: what it cannot judge there.

pub const NO_EVENTS_IN_NO_FRAMES: &str =
    "plughost never calls the plugin for a block of no frames, so it cannot give one events";
