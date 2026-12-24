//! The editor's errors, and the messages it gives in more than one place. Each system's side has its own as well.

use std::fmt;

pub(crate) const TITLE: &str = "plugframe editor";
#[cfg(not(target_os = "linux"))]
pub(crate) const TEXTURE_REFUSED: &str =
    "the GPU refused an editor texture for good, which is drawn without";
pub(crate) const SCALING_RANGE: &str = "an editor scales within a zoom range whose least and most are finite and above 0, the least no more than the most";

/// A popup's window could not be placed and styled: the window that opened it is in no window on a screen.
#[derive(Debug)]
pub(crate) struct PopupNotPlaced;

impl fmt::Display for PopupNotPlaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the popup could not be placed beside the window that opened it")
    }
}

impl std::error::Error for PopupNotPlaced {}

/// The host did not resize its window to the editor's new size.
#[derive(Debug)]
pub(crate) struct ResizeRefused;

impl fmt::Display for ResizeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the host refused to resize the editor")
    }
}

impl std::error::Error for ResizeRefused {}
