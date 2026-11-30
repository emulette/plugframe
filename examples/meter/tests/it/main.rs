//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the meter measures and draws what it
//! hears, and the host's audio comes out as it went in.

mod meter;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 2] = [
    (
        "the_audio_passes_unchanged",
        meter::the_audio_passes_unchanged,
    ),
    (
        "the_audio_passes_unchanged_while_the_editor_is_open",
        meter::the_audio_passes_unchanged_while_the_editor_is_open,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
