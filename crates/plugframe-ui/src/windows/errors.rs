//! The Windows editor's error messages.

use std::fmt;

pub(crate) const NO_INPUT_METHOD: &str =
    "the editor's window could not take the text an input method composes";
pub(crate) const TEXTURE_REFUSED: &str =
    "Direct3D refused an editor texture, which is drawn without";
pub(crate) const RECYCLE_FAILED: &str = "Windows could not move it to the Recycle Bin: error";

const NO_DIRECT3D: &str = "the editor could not draw with Direct3D 11";

/// The editor could not set up Direct3D 11 to draw with, or a call to it failed.
#[derive(Debug)]
pub struct NoDirect3D(pub windows::core::Error);

impl From<windows::core::Error> for NoDirect3D {
    fn from(error: windows::core::Error) -> Self {
        Self(error)
    }
}

impl fmt::Display for NoDirect3D {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{NO_DIRECT3D}: {}", self.0)
    }
}

impl std::error::Error for NoDirect3D {}
