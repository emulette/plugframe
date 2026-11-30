//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the latency the lookahead gives, the
//! audio delayed by it and kept to the ceiling, the delta, and a reset.

mod lookahead;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 5] = [
    (
        "the_latency_is_the_lookahead_in_samples",
        lookahead::the_latency_is_the_lookahead_in_samples,
    ),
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
    (
        "a_reset_clears_the_delay_and_the_gain",
        lookahead::a_reset_clears_the_delay_and_the_gain,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
