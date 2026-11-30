//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: as an insert, the plugin passes the
//! audio unchanged, and its editor opens.

mod analysis;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 2] = [
    (
        "the_audio_passes_unchanged",
        analysis::the_audio_passes_unchanged,
    ),
    (
        "the_editor_opens_and_closes",
        analysis::the_editor_opens_and_closes,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
