//! The glue's log messages, and the reasons its `expect`s give.

pub(crate) const TIMER_STARTED_ELSEWHERE: &str = "the plugin's main-thread timer was started on a thread other than the first timer's, taken for the host's main thread: the plugin's notices, as a changed latency or state, may not reach the host";
pub(crate) const KIND_DIFFERS: &str = "the bundle was built as another kind of plugin than the plugin's buses and MIDI make it, so the host is not given an instance";
pub(crate) const KIND_DIFFERS_HINT: &str = "set the manifest's `kind` to the plugin's";
pub(crate) const KIND_DIFFERS_DETAIL: &str = "the plugin is a";
pub(crate) const KIND_DIFFERS_BUNDLE: &str = "the bundle a";
pub(crate) const KIND_UNKNOWN: &str = "unknown";
pub(crate) const INSTANCE_ROLE: &str = "the host made an instance of role";
pub(crate) const OFFLINE_SWITCH_DEFERRED: &str = "the host told of a switch between offline and real-time processing off its main thread, so the processing was set up again at the timer's next tick, the blocks until then in the mode before; offline:";
pub(crate) const TIMER_STOPPED_ELSEWHERE: &str = "the plugin's main-thread timer was stopped on a thread other than its own, as the host freed an instance there: a notice its own thread was telling may reach the freed instance";

#[cfg(target_os = "macos")]
pub(crate) const AU_VIEW_CLASS_NAME: &str = "the AU view classes' names have no nul byte";
#[cfg(target_os = "macos")]
pub(crate) const AU_VIEW_CLASS_REGISTERED: &str = "an AU view class that could not be registered again was registered before, with its instance variable";
#[cfg(test)]
pub(crate) const TEST_CONTEXT_GIVEN: &str =
    "the glue gave the plugin its context outside the editor";
#[cfg(test)]
pub(crate) const TEST_EDITS_GIVEN: &str = "the instance gave the plugin its parameter edits";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
#[cfg(test)]
pub(crate) const TEST_PROCESSOR_REFUSED: &str =
    "the test plugin makes no processor at that latency";
#[cfg(test)]
pub(crate) const TEST_PANICKED: &str = "the test plugin panics as it is made";
#[cfg(test)]
pub(crate) const TEST_NOTIFIER_GIVEN: &str = "the instance gave the plugin its notifier";
#[cfg(test)]
pub(crate) const TEST_TEXT_UTF8: &str = "the glue writes a parameter's text as UTF-8";
#[cfg(test)]
pub(crate) const TEST_LABELS_NAME_LAYOUT: &str = "the labels name a layout";
