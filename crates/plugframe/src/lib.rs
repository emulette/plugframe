//! Build audio plugins in Rust: describe the plugin and its parameters, implement its processing, and export it with
//! the format adapters: [`plugframe-vst3`](https://docs.rs/plugframe-vst3/0.3.9) for VST3,
//! [`plugframe-clap`](https://docs.rs/plugframe-clap/0.3.9) for CLAP, and
//! [`plugframe-glue`](https://docs.rs/plugframe-glue/0.3.9) for Audio Unit and AAX, which `cargo plugframe` builds.
//! [`plugframe-ui`](https://docs.rs/plugframe-ui/0.3.9) gives it an editor drawn with egui. The
//! [README](https://github.com/emulette/plugframe/blob/v0.3.9/README.md) has the whole picture and the
//! [template](https://github.com/emulette/plugframe/blob/v0.3.9/template/README.md) the start guide.
//!
//! plugframe adds the host bypass to every plugin: the processor keeps running, and while bypassed the output is the
//! input delayed by the plugin's latency, crossfaded as the bypass switches. It saves the parameters in the state, with
//! whatever the plugin keeps beside them, and tells the host when a parameter that changes the latency changes it.
//!
//! A plugin is an audio effect by default. One that lists its pairs of main input and output layouts (`Plugin::BUSES`)
//! and takes or sends notes and MIDI (`Plugin::MIDI_INPUT`, `Plugin::MIDI_OUTPUT`) is an instrument, without an audio
//! input, an effect controlled by MIDI, or a MIDI effect, without audio: its processor gets the host's events in each
//! block (`Block::events`) and sends its own (`Block::send`), through several outputs where it names them
//! (`Plugin::MIDI_OUTPUTS`), without allocating; [`mpe`] reads MPE from the MIDI of hosts that do not turn it into note
//! expressions, [`rpn`] the parameter numbers controllers set, [`articulation`] how a note is to be played, and
//! [`voices`] gives a synthesizer's notes their voices. Bypassed, an instrument is silent, a MIDI effect passes the
//! host's events on delayed by the latency, and the notes the plugin left playing end.

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

mod analysis;
pub mod articulation;
pub mod audit;
mod block;
mod bypass;
mod curve;
mod denormals;
mod editor;
mod edits;
mod equalizer;
mod errors;
mod event;
pub mod handover;
mod harmony;
mod hashes;
mod host;
mod layout;
pub mod logging;
mod meter;
mod midi2;
pub mod mpe;
mod note_expressions;
mod notifier;
mod on_stack;
mod open_editors;
pub mod panics;
mod param;
mod parameter;
mod parameters;
mod plugin;
mod preset;
mod progress;
mod project;
pub mod ring;
pub mod rpn;
mod smoothed;
pub mod state;
pub mod support_folder;
pub mod testing;
pub mod text;
mod track;
pub mod units;
pub mod voices;
mod worker;
#[doc(hidden)]
pub mod wrapper;

pub use analysis::Analysis;
pub use block::{Block, FeetFrames, FrameRate, TimeSignature, Timecode, Transport};
pub use curve::{Curve, CurveKind};
pub use editor::{
    Editor, EditorContext, HostEdits, MousePhase, NoHost, OpenEditor, ParentWindow, ResizeLimits,
    TransportRequest,
};
pub use edits::ParameterEdits;
pub use equalizer::{BandKind, BandState, EqualizerBand};
pub use event::{
    Event, EventBuffer, Events, EventsIter, Expression, MAX_BLOCK_EVENTS, MAX_BLOCK_SYSEX, Message,
    Note, NoteExpression,
};
pub use harmony::{Chord, Scale};
pub use host::Host;
pub use layout::{AuxBus, AuxDirection, Buses, Layout, Speaker, SpeakerKind};
pub use meter::{Meter, MeterKind};
pub use note_expressions::NoteExpressionLane;
pub use notifier::{HostNotifier, Notice};
pub use param::{Param, Value};
pub use parameter::{Automation, Function, Parameter, Range, Ring, Segment, Taper};
pub use parameters::{BYPASS, Parameters, Values};
pub use plugin::{Plugin, PluginError, ProcessMode, Processor, Role, Setup, StateKind, Tail};
pub use preset::{Preset, PresetTag, Settings};
pub use progress::{Progress, ProgressKind};
pub use project::{Project, ProjectElement, ProjectElementKind, ProjectTrackKind};
pub use smoothed::Smoothed;
pub use track::{Track, TrackKind, TrackSlot};
pub use worker::Worker;
