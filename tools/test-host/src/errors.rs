//! The reasons the bundle tests' `expect`s give.

pub const BUNDLES_BUILT: &str = "the bundles are built and plughost is installed in target/plughost: run scripts/verify-macos.sh or scripts/verify-windows.ps1";
pub const HOME_MADE: &str = "the test's home folder can be made";
pub const PLUGIN_LOADS: &str = "plughost loads the plugin";
pub const PLUGIN_PROCESSES: &str = "the plugin processes the block";
pub const PARAMETER_SETS: &str = "plughost sets the parameter";
pub const MPE_SETS: &str = "plughost turns MPE on or off";
pub const PARAMETER_LISTED: &str = "the plugin lists the parameter";
pub const STATE_SAVES: &str = "the plugin saves its state";
pub const STATE_RESTORES: &str = "the plugin restores its state";
pub const CHANGES_READ: &str = "plughost reports the plugin's changes";
pub const EVENTS_READ: &str = "plughost reports what the plugin told it";
pub const OUTPUT_WRITES: &str = "the test's output can be written";
pub const EDITOR_OPENS: &str = "plughost opens and closes the plugin's editor";
pub const EDITOR_SIZED: &str = "the open editor reports its size";
pub const EDITOR_RESIZED: &str = "the open editor takes a size the host asks for";
pub const PLUGIN_RESETS: &str = "plughost resets the plugin";
pub const PRESETS_LISTED: &str = "the plugin's factory presets are listed";
pub const PRESET_NAMED: &str = "each factory preset the provider lists has a name";
pub const PRESET_CHOSEN: &str = "the factory preset is chosen";
pub const KEY_BUS: &str = "the plugin has an input for the key";
pub const CHANNELS_PLAYED: &str = "a test plays one channel for each of the main input's and the key's channels, all as long as the play";
pub const BLOCKS_PLAYED: &str = "the blocks a test names add up to the frames it plays";
pub const EVENTS_PLAYED: &str = "the events a test plays fall within the frames it plays";
pub const AUTOMATION_PLAYED: &str = "the automation a test plays falls within the frames it plays";
pub const BLOCK_LENGTH: &str = "no block a test names is longer than BLOCK";
pub const VALUE_READ: &str = "plughost reads the parameter's value";
pub const MIDI_FORM: &str = "each event the plugin sends has a MIDI form";
pub const PROCESSOR_MADE: &str = "the plugin makes its processor";
pub const STATE_READ: &str = "the state file holds a state plughost saved";
pub const PARAMETER_DATA_FOUND: &str =
    "the AU state holds the parameter data of the global scope's first element";
pub const PARAMETER_TEXT: &str = "plughost gives the parameter's text and reads it back";
