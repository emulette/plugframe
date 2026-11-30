//! The reasons the bundle tests' `expect`s give.

pub const BUNDLES_BUILT: &str = "the bundles are built and plughost is installed in target/plughost: run scripts/verify-macos.sh or scripts/verify-windows.ps1";
pub const HOME_MADE: &str = "the test's home folder can be made";
pub const PLUGIN_LOADS: &str = "plughost loads the plugin";
pub const PLUGIN_PROCESSES: &str = "the plugin processes the block";
pub const PARAMETER_SETS: &str = "plughost sets the parameter";
pub const STATE_SAVES: &str = "the plugin saves its state";
pub const CHANGES_READ: &str = "plughost reports the plugin's changes";
pub const OUTPUT_WRITES: &str = "the test's output can be written";
pub const EDITOR_OPENS: &str = "plughost opens and closes the plugin's editor";
pub const PLUGIN_RESETS: &str = "plughost resets the plugin";
