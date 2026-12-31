//! The tone probe's VST3, CLAP and (on macOS) AU bundles, loaded by plughost as a host loads them: an instrument that
//! takes no notes, a generator as an AU, plays its tone.
//!
//! The runner moves the user's folders aside for the plugin before any test starts a thread or a helper, then runs
//! every test in turn, each for every format.

mod tone;

use std::process::ExitCode;

use plugframe_test_host::{ALL_FORMATS, Test};

const TESTS: &[Test] = &[(
    "the_tone_plays_at_its_level_without_notes",
    tone::the_tone_plays_at_its_level_without_notes,
)];

fn main() -> ExitCode {
    // SAFETY: `main` has started no thread.
    unsafe { plugframe_test_host::run(TESTS, ALL_FORMATS) }
}
