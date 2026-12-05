//! The VST3 adapter's error messages and the reasons its `expect`s give.

pub(crate) const VST3_INTERFACE: &str = "the class implements the interface it is cast to";
pub(crate) const STATE_FITS_STREAM: &str = "the saved state is smaller than 2 GiB";
pub(crate) const HANDLER_LOCK: &str =
    "no thread panicked while holding the host's component handler";
pub(crate) const PROGRAM_ID_SHARED: &str = "a parameter's id hashes to the numeric id of the VST3 program change parameter, plugframe.program";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
