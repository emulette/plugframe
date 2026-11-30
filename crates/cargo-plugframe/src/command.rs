//! The external commands cargo-plugframe runs.

use std::process::Command;

/// Runs `command`; an error naming `failure` unless it runs and succeeds.
pub(crate) fn run(command: &mut Command, failure: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("{failure}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{failure}: {status}"))
    }
}
