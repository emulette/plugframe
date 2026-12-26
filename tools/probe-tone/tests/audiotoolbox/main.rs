//! The tone probe's AU bundle opened through AudioToolbox itself, as a host opens a generator: a unit of its type, which
//! takes no MIDI calls.
//!
//! Its own runner, on the main thread, whose run loop the unit's timer needs: the tests run in turn.

#[cfg(target_os = "macos")]
mod au;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    return au::run();
    #[cfg(not(target_os = "macos"))]
    ExitCode::SUCCESS
}
