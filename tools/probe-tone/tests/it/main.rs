//! The tone probe's VST3 and CLAP bundles, loaded by plughost as a host loads them: an instrument that takes no notes
//! plays its tone. plughost finds no generator in an AU bundle, so the AU's tone is the other runner's to check.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod tone;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: &[Test] = &[(
    "the_tone_plays_at_its_level_without_notes",
    tone::the_tone_plays_at_its_level_without_notes,
)];

fn main() -> ExitCode {
    plugframe_test_host::run(TESTS, BUNDLE_FORMATS)
}
