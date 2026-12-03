//! The editor's error messages, and the error it gives when the host refuses a size. Each system's side has its own as
//! well.

use std::fmt;

pub(crate) const TITLE: &str = "plugframe editor";
pub(crate) const EDITOR_NOT_OPENED: &str = "the editor did not open";
pub(crate) const EDITOR_NOT_DRAWN: &str = "the editor could not draw a frame";
pub(crate) const EDITOR_NOT_RESIZED: &str = "the editor's window did not resize";
const RESIZE_REFUSED: &str = "the host refused to resize the editor";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the test panics";

/// The host did not resize its window to the editor's new size.
#[derive(Debug)]
pub(crate) struct ResizeRefused;

impl fmt::Display for ResizeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(RESIZE_REFUSED)
    }
}

impl std::error::Error for ResizeRefused {}
