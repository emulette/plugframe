//! The Windows editor's errors.

use std::fmt;

/// The editor's window could not take the messages it handles itself, as Windows refused its procedure.
#[derive(Debug)]
pub(super) struct NotSubclassed(pub(super) windows::core::Error);

impl fmt::Display for NotSubclassed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the editor's window could not take the messages baseview leaves: {}",
            self.0
        )
    }
}

impl std::error::Error for NotSubclassed {}

/// The editor's window could not take the text an input method composes, as Windows refused its hook.
#[derive(Debug)]
pub(super) struct NoInputMethod(pub(super) windows::core::Error);

impl fmt::Display for NoInputMethod {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the editor's window could not take the text an input method composes: {}",
            self.0
        )
    }
}

impl std::error::Error for NoInputMethod {}

/// The editor could not put text on the clipboard, as while another program has it open.
#[derive(Debug)]
pub(super) struct NotCopied(pub(super) windows::core::Error);

impl fmt::Display for NotCopied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the editor's text did not reach the clipboard: {}",
            self.0
        )
    }
}

impl std::error::Error for NotCopied {}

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
