//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the notes the host plays, at their
//! frames, velocities and pitches, their release, the pitch bend and a note's own tuning.

mod bundles;
mod synth;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 5] = [
    (
        "a_note_plays_from_its_frame_at_its_key_s_pitch",
        synth::a_note_plays_from_its_frame_at_its_key_s_pitch,
    ),
    (
        "a_note_s_velocity_sets_its_level",
        synth::a_note_s_velocity_sets_its_level,
    ),
    (
        "a_note_ends_through_its_release",
        synth::a_note_ends_through_its_release,
    ),
    (
        "the_pitch_bend_tunes_the_channel_s_notes",
        synth::the_pitch_bend_tunes_the_channel_s_notes,
    ),
    (
        "a_note_s_tuning_expression_tunes_it",
        synth::a_note_s_tuning_expression_tunes_it,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
