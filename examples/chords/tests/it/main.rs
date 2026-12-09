//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the chords the notes play, at their
//! frames, the events passed on, and the example synth playing what the chords send it.

mod bundles;
mod chords;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 4] = [
    (
        "a_note_plays_its_chord_at_its_frame",
        chords::a_note_plays_its_chord_at_its_frame,
    ),
    (
        "a_chord_ends_as_it_started_whatever_the_chord_chosen_since",
        chords::a_chord_ends_as_it_started_whatever_the_chord_chosen_since,
    ),
    (
        "other_events_pass_on_as_they_came",
        chords::other_events_pass_on_as_they_came,
    ),
    (
        "the_chords_play_the_synth",
        chords::the_chords_play_the_synth,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
