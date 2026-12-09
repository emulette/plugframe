//! Why a bundle test of the MIDI effect probe skips a format: what it cannot judge there.

pub const NO_EVENTS_IN_NO_FRAMES: &str = "plughost takes an event only at an offset inside its block, so a block of no frames carries none";
