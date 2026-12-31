//! The MIDI probe's AU bundle opened through AudioToolbox itself, as a host opens it: the event lists it takes, and the
//! packets of MIDI it gives the host's output callback. Logic Pro reads no more than 256 bytes of a packet, and each
//! packet as one message, so the unit sends each message in packets of its own, a long one in parts. plughost hears the
//! messages, not the packets that carry them, so this reads them where an AU host does.
//!
//! Its own runner, on the main thread, which registers the AU once: the tests run in turn.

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
