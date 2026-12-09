//! The VST3 adapter's error messages and the reasons its `expect`s give.

pub(crate) const VST3_INTERFACE: &str = "the class implements the interface it is cast to";
pub(crate) const STATE_TOO_LARGE: &str =
    "the state is not saved: it is 2 GiB or more, which a VST3 stream does not take";
pub(crate) const HANDLER_LOCK: &str =
    "no thread panicked while holding the host's component handler";
pub(crate) const NOTICES_TIMER: &str =
    "the system made no timer: the host is not told the plugin's notices";
pub(crate) const PROGRAM_ID_SHARED: &str = "a parameter's id hashes to the numeric id of the VST3 program change parameter, plugframe.program";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the plugin is given its notifier as it is made";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
