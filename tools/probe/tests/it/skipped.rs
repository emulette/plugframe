//! Why a bundle test of the probe's skips a format: what it cannot judge there.

#[cfg(target_os = "macos")]
pub const AU_VIEW_SIZE: &str = "plughost gives an AU's view no size it asks for: the view takes the size of the window plughost opens it in";
#[cfg(target_os = "macos")]
pub const AU_STATE: &str = "the class info's parameter data is an AU's alone";
#[cfg(target_os = "macos")]
pub const AU_AUX_CHANNELS: &str =
    "an auxiliary input takes another layout than its own in an AU alone";
pub const VST3_FUNCTIONS: &str = "only VST3 lets a host find a parameter by its function";
pub const CLAP_REMOTE_CONTROLS: &str = "only CLAP has remote control pages";
pub const CLAP_MODULATION: &str = "only CLAP has parameter modulation";
pub const CLAP_PREPARED_ANEW: &str = "plughost prepares a CLAP plugin again only as a new instance, which has measured nothing, where a CLAP host activates the one that asked again";
