//! What plugframe's format adapters share: an instance between the host's calls and the audio thread's side of it,
//! and the values the formats take for plugframe's enums.
//! It is no part of plugframe's API: hidden from its documentation, it changes in any release as the adapters need. A
//! plugin's tests use [`testing`](crate::testing) instead.

mod audio_slot;
mod formats;
pub mod hot_reload;
mod instance;
mod json;
mod kept_editor;
#[cfg(target_os = "linux")]
mod pinned;
mod reaper;
mod setup;
mod shape;
mod shown;
mod timer;

pub use crate::bypass::{Bypassable, ResetRequest};
pub use crate::event::{from_midi, to_midi};
pub use crate::meter::{MAX_METERS, join as join_meters, rest as rest_meters};
pub use crate::midi2::{
    PacketReader, PacketWriter, articulation_attribute, attribute_articulation, packet_words,
    tuned, write_midi_1_0,
};
pub use crate::notifier::Notices;
pub use crate::on_stack::{AuxPointers, OnStack};
pub use crate::open_editors::{OpenEditors, OpenedEditor};
pub use crate::progress::ProgressHost;
pub use audio_slot::{AudioSlot, HostBuffers, Outcome, process_host};
pub use formats::{
    RangeShape, aax_meter_orientation, aax_meter_type, curve_axes, gain_adjustment, host_may_write,
    host_plain, meter_level, range_shape, renders_offline, set_by_host, tail_samples,
};
pub use instance::{Active, ActiveChannels, Instance, Restored, ValueText};
pub use json::{json_string, presets_json};
pub use kept_editor::KeptEditor;
#[cfg(target_os = "linux")]
pub use pinned::pin;
pub use reaper::{GET_CONFIG_VAR, GetConfigVar, restored_kind};
pub(crate) use setup::Configured;
pub use setup::{Bus, MAX_AUX, MAX_CHANNELS, Prepared, Processing};
pub use shape::{Kind, Shape, buses, midi_outputs, numeric_id};
pub use shown::Shown;
pub use timer::{MainTimer, NOTICE_PERIOD};
