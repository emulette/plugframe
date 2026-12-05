//! What the format adapters share: an instance between the host's calls and the audio thread's side of it. A plugin
//! does not use these; its format adapters do.

mod audio_slot;
mod instance;
mod setup;

pub use audio_slot::AudioSlot;
pub use instance::{Active, Instance, Restored};
pub(crate) use setup::Configured;
pub use setup::{Bus, MAX_CHANNELS, Prepared, Processing};
