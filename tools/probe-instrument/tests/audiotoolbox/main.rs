//! The instrument probe's AU bundle opened through AudioToolbox itself, as a host opens it: a changed state is told as
//! the present preset changing too, which Logic Pro hears where it does not hear the class info. plughost hears no
//! property's change, so this checks it where an AU host sees it.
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
