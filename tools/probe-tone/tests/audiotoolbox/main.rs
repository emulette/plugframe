//! The tone probe's AU bundle opened through AudioToolbox itself, as a host opens a generator: a unit of its type, which
//! takes no MIDI calls, and, as the plugin has no editor, names no Cocoa view, which a host that finds one waits for.
//! plughost asks for a view controller when the view a unit names gives none, so this checks it where an AU host sees
//! it.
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
