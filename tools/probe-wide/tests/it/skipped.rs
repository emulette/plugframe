//! Why a bundle test of the wide probe skips a format: what it cannot judge there.

pub const BOTH_SIDES_VST3: &str = "a VST3 host sets the input's and the output's arrangements in one call (setBusArrangements), so it cannot ask for one side alone";
