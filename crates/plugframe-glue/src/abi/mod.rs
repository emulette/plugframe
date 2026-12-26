//! The C functions the formats' C++ glue calls, which its C header declares. Each hands one host call over; the
//! instance is an opaque pointer, made by `plugframe_new` and freed by `plugframe_free`. Nothing here knows a format
//! SDK's types: the glue turns what its host says into the plain values these take.

mod aax;
mod analysis;
mod changes;
mod curves;
mod editor;
mod layout;
mod midi_maps;
mod parameters;
mod plugin;
mod render;

// The C functions are exported by their names; only the types are Rust's to name.
#[cfg(target_os = "macos")]
pub(crate) use editor::tell_gathered;
pub use editor::{PfEditor, PfEditorHost, PfSize};
pub(crate) use layout::{write_buses, write_numbers};
pub(crate) use parameters::write as write_text;
pub use parameters::{
    PF_LABEL_ID, PF_LABEL_NAME, PF_LABEL_SHORT_NAME, PF_LABEL_UNIT, PF_PARAMETER_DYNAMICS_BYPASS,
    PF_PARAMETER_EQUALIZER_BYPASS, PF_PARAMETER_FOR_EXPERTS, PF_PARAMETER_HAS_DEPENDENTS,
    PF_PARAMETER_HIDDEN, PF_PARAMETER_RAMPS, PF_PARAMETER_READ_ONLY, PF_PARAMETER_REVERSED,
    PF_PARAMETER_WRAPPING, PF_RING_BOOST_CUT, PF_RING_DOT, PF_RING_SPREAD, PF_RING_WRAP,
    PF_UNIT_CUSTOM, PF_UNIT_DECIBELS, PF_UNIT_HERTZ, PF_UNIT_MILLISECONDS, PF_UNIT_PERCENT,
    PF_UNIT_SECONDS, PfParameterInfo,
};
pub(crate) use plugin::shape_bits;
pub use plugin::{
    PF_KIND_EFFECT, PF_KIND_INSTRUMENT, PF_KIND_MIDI_CONTROLLED_EFFECT, PF_KIND_MIDI_EFFECT,
    PF_SHAPE_INPUT, PF_SHAPE_MIDI_INPUT, PF_SHAPE_MIDI_OUTPUT, PF_SHAPE_MPE, PF_SHAPE_OUTPUT,
    PfBytes, PfEdits, PfMidiSender, PfPacketSender, PfPlugin, PfTransport, new,
};
pub use render::PfClipReader;
