//! The editor's error messages, and the error it gives when the host refuses a size. Each system's side has its own as
//! well.

use std::fmt;

pub(crate) const TITLE: &str = "plugframe editor";
pub(crate) const EDITOR_NOT_OPENED: &str = "the editor did not open";
pub(crate) const EDITOR_NOT_DRAWN: &str = "the editor could not draw a frame";
pub(crate) const EDITOR_NOT_RESIZED: &str = "the editor's window did not resize";
pub(crate) const CURSOR_NOT_SHOWN: &str = "the editor's cursor is not shown";
pub(crate) const NO_ACCESSIBILITY: &str = "screen readers do not see the editor's window: the platform's accessibility adapter could not take it";
pub(crate) const TEXTURE_REFUSED: &str =
    "the GPU refused an editor texture for good, which is drawn without";
pub(crate) const SCALING_RANGE: &str = "an editor scales within a zoom range whose least and most are finite and above 0, the least no more than the most";
const RESIZE_REFUSED: &str = "the host refused to resize the editor";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the test panics";
#[cfg(test)]
pub(crate) const TEST_POPUP: &str = "the test's frame asked for a popup";

const POPUP_NOT_PLACED: &str = "the popup could not be placed beside the window that opened it";

/// A popup's window could not be placed and styled: the window that opened it is in no window on a screen.
#[derive(Debug)]
pub(crate) struct PopupNotPlaced;

impl fmt::Display for PopupNotPlaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(POPUP_NOT_PLACED)
    }
}

impl std::error::Error for PopupNotPlaced {}

/// The host did not resize its window to the editor's new size.
#[derive(Debug)]
pub(crate) struct ResizeRefused;

impl fmt::Display for ResizeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(RESIZE_REFUSED)
    }
}

impl std::error::Error for ResizeRefused {}
