//! The instrument probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: the notes each
//! format's host plays it, at their frames, with the host's automation, the key, the note expressions and the factory
//! presets; and the probe after the MIDI effect probe in a chain, within the events a block holds.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod chain;
mod instrument;
mod skipped;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[
    (
        "notes_play_from_their_frames_around_an_automation_split",
        instrument::notes_play_from_their_frames_around_an_automation_split,
    ),
    (
        "a_block_of_no_frames_carries_its_events",
        instrument::a_block_of_no_frames_carries_its_events,
    ),
    (
        "a_mono_key_reaches_the_plugin",
        instrument::a_mono_key_reaches_the_plugin,
    ),
    (
        "a_stereo_key_reaches_the_plugin",
        instrument::a_stereo_key_reaches_the_plugin,
    ),
    (
        "note_expressions_shape_the_note_of_their_id",
        instrument::note_expressions_shape_the_note_of_their_id,
    ),
    (
        "a_note_past_the_voices_takes_the_oldest_s_place",
        instrument::a_note_past_the_voices_takes_the_oldest_s_place,
    ),
    (
        "bypassed_the_instrument_falls_silent",
        instrument::bypassed_the_instrument_falls_silent,
    ),
    (
        "the_factory_presets_are_listed_and_set_their_values_then_their_state",
        instrument::the_factory_presets_are_listed_and_set_their_values_then_their_state,
    ),
    (
        "a_factory_preset_the_plugin_refuses_changes_nothing",
        instrument::a_factory_preset_the_plugin_refuses_changes_nothing,
    ),
    (
        "a_state_saved_marked_is_refused_and_changes_nothing",
        instrument::a_state_saved_marked_is_refused_and_changes_nothing,
    ),
    (
        "an_edit_outside_the_editor_reaches_the_host_as_a_gesture",
        instrument::an_edit_outside_the_editor_reaches_the_host_as_a_gesture,
    ),
    (
        "a_setting_changed_outside_the_editor_marks_the_state_changed",
        instrument::a_setting_changed_outside_the_editor_marks_the_state_changed,
    ),
    (
        "all_notes_off_and_a_choke_end_the_notes_held",
        instrument::all_notes_off_and_a_choke_end_the_notes_held,
    ),
    (
        "a_note_off_of_an_id_alone_ends_that_note",
        instrument::a_note_off_of_an_id_alone_ends_that_note,
    ),
    (
        "a_note_held_keeps_the_plugin_awake",
        instrument::a_note_held_keeps_the_plugin_awake,
    ),
    (
        "a_midi_effect_s_notes_play_the_instrument_after_it",
        chain::a_midi_effect_s_notes_play_the_instrument_after_it,
    ),
    (
        "a_block_s_events_pass_the_chain_within_plughost_s_budget",
        chain::a_block_s_events_pass_the_chain_within_plughost_s_budget,
    ),
    (
        "events_past_plughost_s_budget_in_the_second_slot_fail_the_block",
        chain::events_past_plughost_s_budget_in_the_second_slot_fail_the_block,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(TESTS, ALL_FORMATS)
}
