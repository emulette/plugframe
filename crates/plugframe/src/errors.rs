//! The error messages of the crate and the reasons its `expect`s give.

pub(crate) const PANICKED: &str = "panicked";
pub(crate) const WORKER_NAME_NUL: &str = "a worker's thread name has no nul";
pub(crate) const PREPARED_LOCK: &str = "no thread panicked while holding the processing set-up";
pub(crate) const PROCESSING_NOT_SET_UP: &str = "processing was not set up before it was activated";
pub(crate) const STATE_NOT_RESTORED: &str = "the state was not restored";
pub(crate) const EDITS_HELD: &str = "the instance holds its edits until it is dropped";
pub(crate) const EDITS_HELD_PAST_DROP: &str = "a call of the plugin's ParameterEdits held the instance's edits a second after the instance began to be dropped: the call frees them as it returns, on its own thread";
pub(crate) const STATE_REFUSED: &str = "the plugin refused the state, which was not restored";
pub(crate) const PRESET_REFUSED: &str =
    "the plugin refused the factory preset's state, and the preset was not applied";
pub(crate) const PRESET_STATE_NOT_RESTORED: &str =
    "the factory preset's values were set, but the plugin did not take back its state";
pub(crate) const STATE_NOT_PLUGFRAME: &str = "not a state plugframe saved";
pub(crate) const STATE_NEWER_VERSION: &str = "saved in a newer state format";
pub(crate) const STATE_NEWER_PLUGIN_VERSION: &str =
    "saved by a newer version of the plugin, whose state version is";
pub(crate) const STATE_NOT_MIGRATED: &str =
    "the plugin could not take its state from an older version, which was not restored";
pub(crate) const STATE_TRUNCATED: &str = "the state ends early";
pub(crate) const STATE_PLUGIN_TOO_LONG: &str = "the plugin's own state is longer than a state holds, 4 GiB less a byte, and was saved without it";
pub(crate) const STATE_ID_TOO_LONG: &str = "a parameter's id is longer than a state holds, 65,535 bytes, and was saved without the parameter";
pub(crate) const STATE_NOT_COMPRESSED: &str = "not compressed state, or larger than its limit";
pub(crate) const RING_WRITES_THROUGH: &str = "a new ring has room for every slot";
pub(crate) const RING_FITS: &str = "a block is written only when it fits";
pub(crate) const RING_SAMPLES_FOLLOW_HEADER: &str =
    "a block's samples are written before its header";
pub(crate) const PARAMETER_RANGE_UNMAPPED: &str = "a parameter's range cannot map its values: a logarithmic one must be above 0, a skewed one's factor finite and above 0, a continuous one's and a taper's least and most finite and its segments in order, rising and ending at 1, a slotted choice's choices at least one and no more than its slots, and every least below its most";
pub(crate) const PARAMETER_TYPE_UNFIT: &str = "a parameter handle's type does not fit the parameter's range: f64 reads a linear, logarithmic, skewed or tapered range, i32 steps, bool a toggle, usize a choice";
pub(crate) const PRESET_ID_UNKNOWN: &str = "a factory preset names no parameter of the plugin it holds: the ids its values name are the parameters' ids, the host bypass and the parameters excluded from presets not among them";
pub(crate) const PRESET_ID_SHARED: &str =
    "two factory presets share an id, which hosts know a preset by: give one another id";
pub(crate) const PRESET_ID_UNUSABLE: &str = "a factory preset's id is empty or holds a nul, which ends the text a host reads: give it one of letters and dashes";
pub(crate) const PRESET_NAME_SHARED: &str =
    "two factory presets share a name, which the user knows a preset by: give one another name";
pub(crate) const PARAMETER_FUNCTION_UNFIT: &str = "a parameter with the function LowLatencyMode is a toggle that changes the latency: give it Range::Toggle and Automation::ChangesLatency";
pub(crate) const PARAMETER_FUNCTION_SHARED: &str =
    "two parameters have one function, which a host finds one parameter by: give it to one";
pub(crate) const PARAMETER_MODULATES_LATENCY: &str = "a parameter that changes the latency is modulatable: a CLAP host would restart the plugin at each modulation; leave with_modulation off it";
pub(crate) const PARAMETER_ID_TOO_LONG: &str =
    "a parameter's id is longer than a saved state holds one, 65,535 bytes";
pub(crate) const PARAMETER_IDS_SHARED: &str = "two parameters, the host bypass among them, share a numeric id: their ids are the same, or hash the same; give one another id";
pub(crate) const LAYOUTS_NONE: &str = "a plugin takes no layout: its LAYOUTS lists at least one";
pub(crate) const LAYOUTS_REPEATED: &str = "a plugin's LAYOUTS lists a layout twice: list each once";
pub(crate) const BUSES_MIXED: &str = "a plugin's BUSES lists pairs with and without an input, or with and without an output: an effect lists inputs and outputs, an instrument outputs alone, a MIDI effect Buses::NONE";
pub(crate) const BUSES_REPEATED: &str = "a plugin's BUSES lists a pair twice: list each once";
pub(crate) const DEFAULT_BUSES_UNTAKEN: &str = "a plugin's DEFAULT_BUSES is not a pair it takes: name one of its BUSES, or where it lists none, one of its LAYOUTS the same in and out";
pub(crate) const BUSES_NONE: &str = "a plugin's BUSES lists no audio (Buses::NONE) beside other pairs, or for a plugin that does not both take and send MIDI: a MIDI effect lists it alone, with MIDI_INPUT and MIDI_OUTPUT";
pub(crate) const SIDECHAIN_WITHOUT_AUDIO: &str =
    "a plugin without audio (Buses::NONE) has a key input (SIDECHAIN): it has no audio to key";
pub(crate) const AUX_WITHOUT_AUDIO: &str = "a plugin without audio (Buses::NONE) has auxiliary buses (AUX_INPUTS, AUX_OUTPUTS): it has no audio for them";
pub(crate) const AUX_TOO_MANY: &str = "a plugin lists more than 8 auxiliary inputs or outputs (AUX_INPUTS, AUX_OUTPUTS): list at most 8 of each";
pub(crate) const METERS_TOO_MANY: &str =
    "a plugin lists more than 16 meters (METERS): list at most 16";
pub(crate) const METER_NAME_EMPTY: &str =
    "a meter's name is empty (METERS): hosts show the user each meter by its name";
pub(crate) const METER_NAME_TOO_LONG: &str =
    "a meter's name is longer than 255 bytes (METERS): shorten it";
pub(crate) const AUX_NAME_EMPTY: &str = "an auxiliary bus's name is empty (AUX_INPUTS, AUX_OUTPUTS): hosts show the user each bus by its name";
pub(crate) const BUSES_REFUSED: &str = "the plugin does not take the pair of buses, not one of its BUSES, or of its LAYOUTS where it lists none";
pub(crate) const EVENTS_OVERFLOW: &str = "a block's events do not fit in its room: at most MAX_BLOCK_EVENTS events and MAX_BLOCK_SYSEX bytes of system exclusive data";
pub(crate) const RENDER_BLOCKS: &str =
    "the blocks to render in are none, or one of them has no frames";
pub(crate) const RENDER_LENGTHS: &str =
    "a channel to render, or of its key, is not as long as the first channel";
pub(crate) const LAYOUT_REFUSED: &str = "the plugin does not take the layout the same in and out, not one of its BUSES, or of its LAYOUTS where it lists none";
pub(crate) const KEY_LAYOUT_REFUSED: &str = "the plugin does not take the key layout: it has no key input, or the layout is neither mono, stereo nor one of its LAYOUTS, or of its BUSES' inputs and outputs where it lists them";
#[cfg(test)]
pub(crate) const TEST_PANICS: &str = "the test panics";
#[cfg(test)]
pub(crate) const TEST_STATE_REFUSED: &str = "the test plugin takes back no state of its own";
#[cfg(test)]
pub(crate) const TEST_STATE_NEWER: &str = "the test plugin takes back no newer version's state";
#[cfg(test)]
pub(crate) const TEST_STATE_NOT_MIGRATED: &str =
    "the test plugin takes no broken state to its version";
#[cfg(test)]
pub(crate) const TEST_STATE_DECODES: &str = "the state just encoded decodes";
#[cfg(test)]
pub(crate) const TEST_LOG_OPENS: &str = "the test's log folder can be made";
#[cfg(test)]
pub(crate) const TEST_LOG_READS: &str = "the test's log was written";
#[cfg(test)]
pub(crate) const TEST_LAYOUT_REFUSED: &str = "the test plugin has no processor for the layout";
#[cfg(test)]
pub(crate) const TEST_INPUT_SOUNDS: &str = "the test's input is not silent";
#[cfg(test)]
pub(crate) const TEST_LOCK: &str = "no test thread panicked while holding the lock";
#[cfg(test)]
pub(crate) const TEST_ID_TEXT: &str = "a test parameter's id is hexadecimal digits, which are text";
