//! The example's error texts, and the reasons its tests' `expect`s give.

/// What the editor says beside its button when the user's default could not be written.
pub const DEFAULT_NOT_SAVED: &str = "The default could not be saved";
/// Why the test that writes a Default.preset expects it to be written.
pub const TEST_DEFAULT_SAVES: &str = "the test's Default.preset can be saved";
/// Why the test that made a home folder of its own expects to remove it.
pub const TEST_HOME_REMOVED: &str = "the test's home folder can be removed";
/// Why the bundle tests expect plughost to restore a state it saved.
pub const TEST_STATE_RESTORES: &str = "plughost restores the state it saved";
/// Why the bundle tests expect the host to list a parameter and give its value.
pub const TEST_PARAMETER_READS: &str = "the host lists the parameter and reads its value";
