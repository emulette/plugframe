//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the audio delayed by the latency the
//! lookahead gives and kept to the ceiling, the delta, and the tail a CLAP host is told of.

mod lookahead;
mod skipped;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 4] = [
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
        "a_clap_host_is_told_of_the_tail_the_release_it_automates_gives",
        lookahead::a_clap_host_is_told_of_the_tail_the_release_it_automates_gives,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
