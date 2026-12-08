//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the gain as each host sets it.

mod gain;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 2] = [
    ("the_gain_scales_the_audio", gain::the_gain_scales_the_audio),
    (
        "the_gain_scales_each_channel_of_a_surround_layout",
        gain::the_gain_scales_each_channel_of_a_surround_layout,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
