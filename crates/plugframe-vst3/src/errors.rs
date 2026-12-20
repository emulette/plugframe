//! The VST3 adapter's error messages and the reasons its `expect`s give.

pub(crate) const VST3_INTERFACE: &str = "the class implements the interface it is cast to";
pub(crate) const STATE_TOO_LARGE: &str =
    "the state is not saved: it is 2 GiB or more, which a VST3 stream does not take";
pub(crate) const STATE_TOO_LONG: &str =
    "the state is not restored: the host's stream holds 2 GiB or more, which no VST3 state saved";
pub(crate) const ACTIVE_LOCK: &str =
    "no thread panicked while turning processing on or off or handing a processor over";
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
pub(crate) const TEST_PROCESSOR: &str =
    "the test plugin makes a processor for the processing set up";
#[cfg(test)]
pub(crate) const TEST_LOG_LOCK: &str = "no test thread panicked while holding the processor's log";
#[cfg(test)]
pub(crate) const TEST_CONTROLLER_MAPPED: &str = "the controller has a parameter of its own";
#[cfg(test)]
pub(crate) const TEST_NEWER_STATE_REFUSED: &str =
    "the test plugin takes no state a newer version saved";
#[cfg(test)]
pub(crate) const TEST_EDITS_LOCK: &str =
    "no test thread panicked while holding the edits the host's handler recorded";
#[cfg(test)]
pub(crate) const TEST_PARAMETER_EDITS: &str =
    "the plugin is given its parameter edits as it is made";
#[cfg(test)]
pub(crate) const TEST_EXPRESSION_TAKEN: &str =
    "the note expression is one VST3 hosts give the plugin";
#[cfg(test)]
pub(crate) const TEST_EVENT_IN_RANGE: &str = "an event within MIDI's range goes to the host";
#[cfg(test)]
pub(crate) const TEST_STATE_READ: &str = "a test state is shorter than a state holds";
#[cfg(test)]
pub(crate) const TEST_ID_TEXT: &str = "a test parameter's id is hexadecimal digits, which are text";
