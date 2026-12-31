//! The instrument probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: the notes each
//! format's host plays it, at their frames, with the host's automation, the key, the note expressions and the factory
//! presets; and the probe after the MIDI effect probe in a chain.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod chain;
mod instrument;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[
    (
        "notes_play_from_their_frames_around_an_automation_split",
        instrument::notes_play_from_their_frames_around_an_automation_split,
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
        "a_note_s_own_gain_takes_the_place_of_the_parameter_s",
        instrument::a_note_s_own_gain_takes_the_place_of_the_parameter_s,
    ),
    (
        "an_articulation_plays_as_the_nearest_the_plugin_has",
        instrument::an_articulation_plays_as_the_nearest_the_plugin_has,
    ),
    (
        "mpe_s_bend_tunes_the_notes_of_its_channel_alone",
        instrument::mpe_s_bend_tunes_the_notes_of_its_channel_alone,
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
        "a_midi_effect_s_notes_play_the_instrument_after_it",
        chain::a_midi_effect_s_notes_play_the_instrument_after_it,
    ),
];

fn main() -> ExitCode {
    // SAFETY: `main` has started no thread.
    unsafe { plugframe_test_host::run(TESTS, ALL_FORMATS) }
}
