//! The Windows editor's errors, and the messages it gives in more than one place.

use std::fmt;

pub(crate) const NO_INPUT_METHOD: &str =
    "the editor's window could not take the text an input method composes";
pub(crate) const RECYCLE_FAILED: &str = "Windows could not move it to the Recycle Bin: error";

/// The editor could not set up Direct3D 11 to draw with, or a call to it failed.
#[derive(Debug)]
pub(super) struct NoDirect3D(pub windows::core::Error);

impl From<windows::core::Error> for NoDirect3D {
    fn from(error: windows::core::Error) -> Self {
        Self(error)
    }
}

impl fmt::Display for NoDirect3D {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor could not draw with Direct3D 11: {}", self.0)
    }
}

impl std::error::Error for NoDirect3D {}
