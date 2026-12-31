//! The wide probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: its mono and stereo
//! inputs, the notes that open its gate, its many parameters, and the host's automation of many of them in one block.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod wide;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[
    (
        "a_mono_input_plays_on_both_channels_of_the_output",
        wide::a_mono_input_plays_on_both_channels_of_the_output,
    ),
    (
        "a_stereo_input_passes_in_place_unchanged_with_notes_coming",
        wide::a_stereo_input_passes_in_place_unchanged_with_notes_coming,
    ),
    (
        "notes_open_the_gate_from_their_frames",
        wide::notes_open_the_gate_from_their_frames,
    ),
    (
        "a_host_that_asks_for_the_input_alone_keeps_the_output",
        wide::a_host_that_asks_for_the_input_alone_keeps_the_output,
    ),
    (
        "every_parameter_is_listed_in_its_group",
        wide::every_parameter_is_listed_in_its_group,
    ),
    (
        "a_saved_state_brings_many_parameters_back",
        wide::a_saved_state_brings_many_parameters_back,
    ),
    (
        "a_slotted_choice_spans_its_slots_and_reads_one_left_as_its_last_choice",
        wide::a_slotted_choice_spans_its_slots_and_reads_one_left_as_its_last_choice,
    ),
    (
        "a_change_after_many_others_in_a_block_takes_effect",
        wide::a_change_after_many_others_in_a_block_takes_effect,
    ),
];

fn main() -> ExitCode {
    // SAFETY: `main` has started no thread.
    unsafe { plugframe_test_host::run(TESTS, ALL_FORMATS) }
}
