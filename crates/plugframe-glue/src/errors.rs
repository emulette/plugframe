//! The reasons the glue's `expect`s give.

#[cfg(target_os = "macos")]
pub(crate) const AU_VIEW_CLASS_NAME: &str = "the AU view classes' names have no nul byte";
#[cfg(target_os = "macos")]
pub(crate) const AU_VIEW_CLASS_REGISTERED: &str = "an AU view class that could not be registered again was registered before, with its instance variable";
#[cfg(test)]
pub(crate) const TEST_CONTEXT_GIVEN: &str =
    "the glue gave the plugin its context outside the editor";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
#[cfg(test)]
pub(crate) const TEST_PANICKED: &str = "the test plugin panics as it is made";
#[cfg(test)]
pub(crate) const TEST_NOTIFIER_GIVEN: &str = "the instance gave the plugin its notifier";
