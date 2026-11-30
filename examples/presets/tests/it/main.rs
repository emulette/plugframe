//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the saturator's sound, and what a
//! host's preset and project states hold of its parameters.

mod presets;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 3] = [
    (
        "a_hot_input_is_held_below_full_scale",
        presets::a_hot_input_is_held_below_full_scale,
    ),
    (
        "at_no_mix_the_input_passes",
        presets::at_no_mix_the_input_passes,
    ),
    (
        "a_hosts_preset_holds_the_sound_and_leaves_the_view_out",
        presets::a_hosts_preset_holds_the_sound_and_leaves_the_view_out,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
