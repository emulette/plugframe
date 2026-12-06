//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the audio delayed by the latency the
//! lookahead gives and kept to the ceiling, and the delta.

mod lookahead;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 3] = [
    (
        "a_signal_below_the_ceiling_comes_out_delayed_and_unchanged",
        lookahead::a_signal_below_the_ceiling_comes_out_delayed_and_unchanged,
    ),
    (
        "a_peak_above_the_ceiling_comes_out_no_higher_than_the_ceiling",
        lookahead::a_peak_above_the_ceiling_comes_out_no_higher_than_the_ceiling,
    ),
    (
        "the_delta_is_what_the_limiter_takes_away",
        lookahead::the_delta_is_what_the_limiter_takes_away,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
