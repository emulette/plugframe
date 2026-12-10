//! The instrument probe's AU bundle opened through AudioToolbox itself, as a host opens it: a unit without an editor
//! names no Cocoa view, which a host that finds one waits for, and a changed state is told as the present preset
//! changing too, which Logic Pro hears where it does not hear the class info. plughost asks for a view controller when
//! the view a unit names gives none, and hears no property's change, so this checks them where an AU host sees them.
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
