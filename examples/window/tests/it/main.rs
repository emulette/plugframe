//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: the gain as each host sets it, and the
//! editor in the host's view.

mod window;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 2] = [
    (
        "the_gain_scales_the_audio",
        window::the_gain_scales_the_audio,
    ),
    (
        "the_editor_opens_in_the_host",
        window::the_editor_opens_in_the_host,
    ),
];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
