//! The CLAP adapter's error messages.

pub(crate) const SAMPLES_NOT_F32: &str =
    "the host processes 64-bit samples, which the plugin does not take";
pub(crate) const GUI_API: &str =
    "the editor opens embedded in a Cocoa view on macOS, a Win32 window on Windows";
pub(crate) const GUI_NONE: &str = "the plugin has no editor";
pub(crate) const GUI_SCALE: &str = "the editor takes a scale only on Windows, a positive one";
pub(crate) const EDITS_FULL: &str =
    "the editor's edits came faster than the host took them; one was lost";
