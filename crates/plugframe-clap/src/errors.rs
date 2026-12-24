//! The CLAP adapter's error messages given in more than one place, or that its tests compare.

pub(crate) const SAMPLES_NOT_F32: &str =
    "the host processes 64-bit samples, which the plugin does not take";
pub(crate) const BLOCK_FAILED: &str = "the plugin could not process a block";
pub(crate) const GUI_API: &str = "the editor opens embedded in a Cocoa view on macOS, a Win32 window on Windows, an X11 window on Linux";
pub(crate) const GUI_NONE: &str = "the plugin has no editor";
pub(crate) const PRESET_STATE_REFUSED: &str =
    "the plugin refused the factory preset's state: the preset was not loaded";
pub(crate) const PRESET_TEXT_NUL: &str =
    "a factory preset's id or name, or the plugin's id, holds a nul";
pub(crate) const PRESET_UNKNOWN: &str = "no factory preset has that location and load key";
