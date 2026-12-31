//! The probe's AU bundle opened through AudioToolbox itself, on the main thread, as a host opens it, for what plughost
//! does not show of a unit: which thread it tells the host's property listeners on, and the properties an AU host reads
//! and sets itself, as the class info, the channel layouts, the names and the parameters' flags.
//!
//! Its own runner, on the main thread, whose run loop the unit's timer needs: the tests run in turn.

#[cfg(target_os = "macos")]
mod au;

use std::process::ExitCode;

fn main() -> ExitCode {
    #[cfg(target_os = "macos")]
    // SAFETY: `main` has started no thread.
    return unsafe { au::run() };
    #[cfg(not(target_os = "macos"))]
    ExitCode::SUCCESS
}
