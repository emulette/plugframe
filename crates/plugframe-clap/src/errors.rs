//! The CLAP adapter's error messages.

pub(crate) const SAMPLES_NOT_F32: &str =
    "the host processes 64-bit samples, which the plugin does not take";
pub(crate) const AUDIO_CONFIGURATION: &str = "the host activates the plugin at a sample rate below 1 Hz or not finite, or for blocks of no frames";
pub(crate) const STATE_TOO_LONG: &str =
    "the host's stream holds more than 8 GiB less 2 bytes, which no state plugframe saved holds";
pub(crate) const PROCESSING_SET_UP: &str = "processing is set up as the plugin activates";
pub(crate) const GUI_API: &str =
    "the editor opens embedded in a Cocoa view on macOS, a Win32 window on Windows";
pub(crate) const GUI_NONE: &str = "the plugin has no editor";
pub(crate) const GUI_SCALE: &str = "the editor takes a scale only on Windows, a positive one";
pub(crate) const EDITS_FULL: &str =
    "the editor's or the plugin's edits came faster than the host took them; one was lost";
pub(crate) const PRESET_LOCATION_REFUSED: &str = "the host refused the factory presets' location";
pub(crate) const PRESET_REFUSED: &str = "the host refused a factory preset";
pub(crate) const PRESET_STATE_REFUSED: &str =
    "the plugin refused the factory preset's state: the preset was not loaded";
pub(crate) const PRESET_TEXT_NUL: &str =
    "a factory preset's id or name, or the plugin's id, holds a nul";
pub(crate) const PRESET_UNKNOWN: &str = "no factory preset has that location and load key";
pub(crate) const REMOTE_CONTROLS_TOO_MANY: &str =
    "a page of remote controls has more than eight ids, one for each of its knobs";
pub(crate) const REMOTE_CONTROLS_ID_UNKNOWN: &str = "a page of remote controls has an id that names no parameter of the plugin, nor the bypass: give it one that does, or \"\" for a knob left empty";
pub(crate) const WAKING_UNFINISHED: &str = "the host's request_callback had not returned a second after the instance began to be destroyed: the instance is destroyed without waiting for it";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the test panics";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
