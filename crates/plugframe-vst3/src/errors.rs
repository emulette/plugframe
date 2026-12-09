//! The VST3 adapter's error messages and the reasons its `expect`s give.

pub(crate) const VST3_INTERFACE: &str = "the class implements the interface it is cast to";
pub(crate) const STATE_TOO_LARGE: &str =
    "the state is not saved: it is 2 GiB or more, which a VST3 stream does not take";
pub(crate) const HANDLER_LOCK: &str =
    "no thread panicked while holding the host's component handler";
pub(crate) const NOTICES_TIMER: &str =
    "the system made no timer: the host is not told the plugin's notices";
pub(crate) const PROGRAM_ID_SHARED: &str = "a parameter's id hashes to the numeric id of the VST3 program change parameter, plugframe.program";
pub(crate) const MIDI_CONTROLLER_ID_SHARED: &str = "a parameter's id hashes into the ids of the VST3 MIDI controllers' parameters, from 2^31 - 2,080 up, which a plugin that takes notes and MIDI has: give the parameter another id";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the plugin is given its notifier as it is made";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
#[cfg(test)]
pub(crate) const TEST_LOG_LOCK: &str = "no test thread panicked while holding the processor's log";
#[cfg(test)]
pub(crate) const TEST_CONTROLLER_MAPPED: &str = "the controller has a parameter of its own";
#[cfg(test)]
pub(crate) const TEST_ID_TEXT: &str = "a test parameter's id is hexadecimal digits, which are text";
