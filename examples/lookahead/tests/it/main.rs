//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the latency each lookahead gives the
//! host, and the tail a CLAP host is told of.

mod lookahead;
mod skipped;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 2] = [
    (
        "the_host_takes_the_latency_of_each_lookahead",
        lookahead::the_host_takes_the_latency_of_each_lookahead,
    ),
    (
        "a_clap_host_is_told_of_the_tail_the_release_it_automates_gives",
        lookahead::a_clap_host_is_told_of_the_tail_the_release_it_automates_gives,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
