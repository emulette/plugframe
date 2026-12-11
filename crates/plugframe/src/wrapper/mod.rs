//! What plugframe's format adapters share: an instance between the host's calls and the audio thread's side of it,
//! and the values the formats take for plugframe's enums.
//! It is no part of plugframe's API: hidden from its documentation, it changes in any release as the adapters need. A
//! plugin's tests use [`testing`](crate::testing) instead.

mod audio_slot;
mod formats;
mod instance;
mod setup;
mod shape;
mod timer;

pub use crate::bypass::{Bypassable, ResetRequest};
pub use crate::event::{from_midi, to_midi};
pub use crate::notifier::Notices;
pub use audio_slot::{AudioSlot, HostBuffers, process_host};
pub use formats::{RangeShape, host_plain, host_text, range_shape, renders_offline, tail_samples};
pub use instance::{Active, Instance, Restored};
pub(crate) use setup::Configured;
pub use setup::{Bus, MAX_CHANNELS, Prepared, Processing};
pub use shape::{Kind, Shape, buses};
pub use timer::{MainTimer, NOTICE_PERIOD};
