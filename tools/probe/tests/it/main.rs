//! The probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: what each format's host sees of the
//! parameters, latency, bypass and state, and what the plugin does to the audio.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod probe;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[
    (
        "the_gain_scales_the_audio",
        probe::the_gain_scales_the_audio,
    ),
    (
        "a_lookahead_delays_the_audio_and_tells_the_host_the_latency",
        probe::a_lookahead_delays_the_audio_and_tells_the_host_the_latency,
    ),
    (
        "a_reset_clears_what_the_plugin_holds",
        probe::a_reset_clears_what_the_plugin_holds,
    ),
    (
        "a_saved_state_brings_the_parameters_back",
        probe::a_saved_state_brings_the_parameters_back,
    ),
    (
        "the_editor_opens_closes_and_opens_again",
        probe::the_editor_opens_closes_and_opens_again,
    ),
    (
        "the_editor_takes_each_size_the_host_asks_at_its_aspect_ratio",
        probe::the_editor_takes_each_size_the_host_asks_at_its_aspect_ratio,
    ),
    (
        "the_open_editor_takes_the_size_of_a_state_s_zoom",
        probe::the_open_editor_takes_the_size_of_a_state_s_zoom,
    ),
    (
        "each_parameter_is_listed_in_its_group",
        probe::each_parameter_is_listed_in_its_group,
    ),
    (
        "the_factory_presets_are_listed_and_set_their_values",
        probe::the_factory_presets_are_listed_and_set_their_values,
    ),
    (
        "a_state_saved_by_0_1_0_brings_its_parameters_back",
        probe::a_state_saved_by_0_1_0_brings_its_parameters_back,
    ),
    #[cfg(target_os = "macos")]
    (
        "an_au_state_whose_parameter_data_runs_short_brings_its_parameters_back",
        probe::an_au_state_whose_parameter_data_runs_short_brings_its_parameters_back,
    ),
    (
        "automation_within_a_block_takes_effect_at_its_frame",
        probe::automation_within_a_block_takes_effect_at_its_frame,
    ),
    (
        "a_mono_key_listened_to_is_the_output",
        probe::a_mono_key_listened_to_is_the_output,
    ),
    (
        "a_stereo_key_listened_to_is_the_output",
        probe::a_stereo_key_listened_to_is_the_output,
    ),
    (
        "a_5_1_key_listened_to_is_the_output_of_5_1",
        probe::a_5_1_key_listened_to_is_the_output_of_5_1,
    ),
    #[cfg(target_os = "macos")]
    (
        "a_mono_return_on_its_stereo_input_reaches_both_channels",
        probe::a_mono_return_on_its_stereo_input_reaches_both_channels,
    ),
    (
        "without_a_return_the_send_carries_the_main_input",
        probe::without_a_return_the_send_carries_the_main_input,
    ),
    (
        "the_send_carries_the_return",
        probe::the_send_carries_the_return,
    ),
    (
        "the_send_carries_the_input_before_the_gain_delayed_by_the_lookahead",
        probe::the_send_carries_the_input_before_the_gain_delayed_by_the_lookahead,
    ),
    (
        "in_each_layout_solo_leaves_only_its_speaker_s_channel",
        probe::in_each_layout_solo_leaves_only_its_speaker_s_channel,
    ),
    (
        "in_each_layout_bypassed_each_channel_passes_delayed_by_the_latency",
        probe::in_each_layout_bypassed_each_channel_passes_delayed_by_the_latency,
    ),
    (
        "a_main_layout_the_plugin_does_not_take_is_refused",
        probe::a_main_layout_the_plugin_does_not_take_is_refused,
    ),
    (
        "without_a_key_listening_is_silent",
        probe::without_a_key_listening_is_silent,
    ),
    (
        "a_key_refused_with_the_main_layout_leaves_the_main_layout_as_its_format_does",
        probe::a_key_refused_with_the_main_layout_leaves_the_main_layout_as_its_format_does,
    ),
    (
        "echo_repeats_the_output_and_tells_the_host_its_tail",
        probe::echo_repeats_the_output_and_tells_the_host_its_tail,
    ),
    (
        "a_latency_the_processor_measures_is_told_to_the_host",
        probe::a_latency_the_processor_measures_is_told_to_the_host,
    ),
    (
        "a_measured_latency_the_host_takes_delays_the_output",
        probe::a_measured_latency_the_host_takes_delays_the_output,
    ),
    (
        "a_parameter_s_text_is_plugframe_s_in_every_format",
        probe::a_parameter_s_text_is_plugframe_s_in_every_format,
    ),
    (
        "a_parameter_of_more_steps_than_a_surface_takes_keeps_every_step",
        probe::a_parameter_of_more_steps_than_a_surface_takes_keeps_every_step,
    ),
    (
        "a_taper_s_ends_read_as_negative_infinity_and_its_label_in_every_format",
        probe::a_taper_s_ends_read_as_negative_infinity_and_its_label_in_every_format,
    ),
    (
        "a_project_keeps_the_mode_transport_and_host_the_processor_last_saw",
        probe::a_project_keeps_the_mode_transport_and_host_the_processor_last_saw,
    ),
    (
        "the_track_the_host_tells_reaches_the_plugin_as_its_format_carries_it",
        probe::the_track_the_host_tells_reaches_the_plugin_as_its_format_carries_it,
    ),
    (
        "a_vst3_host_finds_the_low_latency_switch_by_its_function",
        probe::a_vst3_host_finds_the_low_latency_switch_by_its_function,
    ),
    (
        "a_vst3_host_finds_the_class_the_probe_replaces_and_its_parameters",
        probe::a_vst3_host_finds_the_class_the_probe_replaces_and_its_parameters,
    ),
    (
        "the_remote_control_pages_are_the_probe_s_in_order",
        probe::the_remote_control_pages_are_the_probe_s_in_order,
    ),
    (
        "a_text_that_reads_another_parameter_follows_it_in_every_format",
        probe::a_text_that_reads_another_parameter_follows_it_in_every_format,
    ),
    (
        "a_name_that_reads_another_parameter_reaches_the_host_as_it_changes",
        probe::a_name_that_reads_another_parameter_reaches_the_host_as_it_changes,
    ),
    (
        "a_block_the_processor_fails_is_a_processing_error_to_the_host",
        probe::a_block_the_processor_fails_is_a_processing_error_to_the_host,
    ),
    (
        "a_modulation_of_the_gain_moves_the_sound_and_leaves_the_value",
        probe::a_modulation_of_the_gain_moves_the_sound_and_leaves_the_value,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(TESTS, ALL_FORMATS)
}
