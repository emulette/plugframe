//! The instrument probe's AU bundle opened through AudioToolbox itself, as a host opens it, for what plughost does not
//! show of a unit: the properties it tells the host's listeners of, the host's MIDI mappings, MPE's zones and the notes
//! a host starts and stops by ids.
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
