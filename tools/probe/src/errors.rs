//! The probe's error messages.

pub(crate) const ZOOM_UNSAVED: &str =
    "the state's zoom is not one the probe saves: a finite one above 0";
pub(crate) const STATE_UNREAD: &str = "the state's part after the zoom is not one the probe saves: the mark, the record's length and the record, then a UTF-8 Name";
pub(crate) const NO_HANGUL_FONT: &str =
    "the system's Hangul font could not be read: the editor shows Hangul as boxes";
#[cfg(test)]
pub(crate) const TEST_ANALYSIS: &str = "the probe has an analysis";
#[cfg(test)]
pub(crate) const TEST_RECORD: &str = "a project's state keeps the record of what the probe saw";
