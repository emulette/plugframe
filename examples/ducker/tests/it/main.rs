//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them, a key routed to their key input as a
//! host routes another track: the input lowered while the key is loud, and left alone without one.

mod ducker;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 4] = [
    (
        "a_loud_mono_key_lowers_the_input_by_the_depth",
        ducker::a_loud_mono_key_lowers_the_input_by_the_depth,
    ),
    (
        "a_loud_stereo_key_lowers_the_input_by_the_depth",
        ducker::a_loud_stereo_key_lowers_the_input_by_the_depth,
    ),
    (
        "a_key_below_the_threshold_lowers_nothing",
        ducker::a_key_below_the_threshold_lowers_nothing,
    ),
    (
        "without_a_key_nothing_is_lowered",
        ducker::without_a_key_nothing_is_lowered,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
