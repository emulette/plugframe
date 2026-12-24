//! What the bundle tests say in more than one place when they fail.

pub const BUNDLES_BUILT: &str = "the bundles are built and plughost is installed in target/plughost: run the script of this OS, scripts/verify-macos.sh, scripts/verify-windows.ps1 or scripts/verify-linux.sh";
pub const CHANNELS_PLAYED: &str = "a test plays one channel for each of the main input's, the key's and the auxiliary input's channels, all as long as the play";
pub const AU_BUILT: &str = "the AU bundle is built, with its factory: run `cargo plugframe au --package` with its package,";
pub const AU_OPENS: &str = "AudioToolbox opens and initializes the AU";
