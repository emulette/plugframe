//! Why a bundle test of the probe's skips a format: what it cannot judge there.

#[cfg(target_os = "macos")]
pub const AU_VIEW_SIZE: &str = "plughost gives an AU's view no size it asks for: the view takes the size of the window plughost opens it in";
#[cfg(target_os = "macos")]
pub const AU_STATE: &str = "the class info's parameter data is an AU's alone";
pub const NO_5_1: &str = "the format offers the probe no 5.1 layout";
pub const CLAP_PREPARED_ANEW: &str = "plughost prepares a CLAP plugin again only as a new instance, which has measured nothing, where a CLAP host activates the one that asked again";
