//! The mono probe's AU bundle opened through AudioToolbox itself, as a host opens it that sets a stream of two channels
//! on a unit that reports mono alone: each channel is processed on its own. plughost sets other channels than a unit
//! reports only when asked to, so this checks them where an AU host sees them. The unit is an effect that gets no MIDI,
//! though the plugin takes it. Beside these, the ramps a host schedules of a parameter, and what the host gets of a
//! plugin that panics as it is saved.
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
