//! Build audio plugins in Rust: describe the plugin and its parameters, implement its processing, and export it with
//! the format adapters: [`plugframe-vst3`](https://docs.rs/plugframe-vst3/0.2.1) for VST3,
//! [`plugframe-clap`](https://docs.rs/plugframe-clap/0.2.1) for CLAP, and
//! [`plugframe-glue`](https://docs.rs/plugframe-glue/0.2.1) for Audio Unit and AAX, which `cargo plugframe` builds.
//! [`plugframe-ui`](https://docs.rs/plugframe-ui/0.2.1) gives it an editor drawn with egui. The
//! [README](https://github.com/emulette/plugframe/blob/v0.2.1/README.md) has the whole picture and the
//! [template](https://github.com/emulette/plugframe/blob/v0.2.1/template/README.md) the start guide.
//!
//! plugframe adds the host bypass to every plugin: the processor keeps running, and while bypassed the output is the
//! input delayed by the plugin's latency, crossfaded as the bypass switches. It saves the parameters in the state, with
//! whatever the plugin keeps beside them, and tells the host when a parameter that changes the latency changes it.

#![warn(missing_docs)]

mod analysis;
pub mod audit;
mod block;
mod bypass;
mod denormals;
mod editor;
mod errors;
mod event;
mod layout;
pub mod logging;
mod notifier;
pub mod panics;
mod param;
mod parameter;
mod parameters;
mod plugin;
mod preset;
pub mod ring;
mod smoothed;
pub mod state;
pub mod support_folder;
pub mod testing;
mod worker;
#[doc(hidden)]
pub mod wrapper;

pub use analysis::Analysis;
pub use block::{Block, FrameRate, TimeSignature, Timecode, Transport};
pub use bypass::{Bypassable, ResetRequest};
pub use editor::{
    Editor, EditorContext, HostEdits, NoHost, OpenEditor, ParentWindow, ResizeLimits,
};
pub use event::{
    Event, EventBuffer, Events, EventsIter, Expression, MAX_BLOCK_EVENTS, MAX_BLOCK_SYSEX, Message,
    Note, NoteExpression,
};
pub use layout::{Buses, Layout, Speaker};
pub use notifier::{HostNotifier, Notice};
pub use param::{Param, Value};
pub use parameter::{Automation, Parameter, Range};
pub use parameters::{BYPASS, Parameters};
pub use plugin::{Plugin, PluginError, ProcessMode, Processor, Role, Setup, StateKind, Tail};
pub use preset::{Preset, Settings};
pub use smoothed::Smoothed;
pub use worker::Worker;
