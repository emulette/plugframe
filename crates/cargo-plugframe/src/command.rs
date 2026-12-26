//! The external commands cargo-plugframe runs.

use std::process::Command;

use crate::errors::StepError;

/// Runs `command`; an error unless it runs and succeeds.
pub(crate) fn run(command: &mut Command) -> Result<(), StepError> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(StepError::Status(status))
    }
}
