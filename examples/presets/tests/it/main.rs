//! The example's VST3 and CLAP bundles, loaded by plughost as a host loads them: what a host's preset and project
//! states hold of its parameters.

mod presets;

use std::process::ExitCode;

use plugframe_test_host::{BUNDLE_FORMATS, Test};

const TESTS: [Test; 1] = [(
    "a_hosts_preset_holds_the_sound_and_leaves_the_view_out",
    presets::a_hosts_preset_holds_the_sound_and_leaves_the_view_out,
)];

fn main() -> ExitCode {
    plugframe_test_host::run(&TESTS, BUNDLE_FORMATS)
}
