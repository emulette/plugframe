//! The MIDI effect probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: the notes and
//! MIDI each format's host gives it, and what it sends back, at their offsets, through its delay and its bypass.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod midi;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[
    (
        "notes_are_transposed_and_other_messages_pass_on_at_their_offsets",
        midi::notes_are_transposed_and_other_messages_pass_on_at_their_offsets,
    ),
    (
        "controllers_pressure_and_bend_pass_on_each_at_its_offset",
        midi::controllers_pressure_and_bend_pass_on_each_at_its_offset,
    ),
    (
        "what_the_plugin_sends_comes_in_the_order_of_its_offsets",
        midi::what_the_plugin_sends_comes_in_the_order_of_its_offsets,
    ),
    (
        "a_note_s_echo_ends_with_it_whatever_echo_is_then",
        midi::a_note_s_echo_ends_with_it_whatever_echo_is_then,
    ),
    (
        "system_exclusive_data_passes_on_whole",
        midi::system_exclusive_data_passes_on_whole,
    ),
    (
        "a_delay_sends_everything_later_and_tells_the_host_its_latency",
        midi::a_delay_sends_everything_later_and_tells_the_host_its_latency,
    ),
    (
        "bypassed_the_events_pass_on_delayed_and_the_notes_left_playing_end",
        midi::bypassed_the_events_pass_on_delayed_and_the_notes_left_playing_end,
    ),
    (
        "a_block_of_no_frames_keeps_what_the_plugin_sends_later",
        midi::a_block_of_no_frames_keeps_what_the_plugin_sends_later,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(TESTS, ALL_FORMATS)
}
