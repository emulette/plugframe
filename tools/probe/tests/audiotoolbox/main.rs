//! The probe's AU bundle opened through AudioToolbox itself, on the main thread, as a host opens it: which thread the
//! unit tells the host's property listeners on, of a tail a parameter changed and of a latency a parameter scheduled on
//! another thread changed. plughost records neither, so this checks them where an AU host sees them.
//!
//! Its own runner, on the main thread, whose run loop the unit's timer needs: the tests run in turn.

#[cfg(target_os = "macos")]
mod au;
#[cfg(target_os = "macos")]
mod errors;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    return au::run();
    #[cfg(not(target_os = "macos"))]
    ExitCode::SUCCESS
}
