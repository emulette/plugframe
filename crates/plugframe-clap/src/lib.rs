//! Exposes a plugframe plugin as a CLAP plugin, on clack: its audio ports, the plugin's parameters and the host bypass,
//! its state, latency, tail, render mode, editor and factory presets. clack catches a panic in any of these at the
//! host's call and returns the call's failure.
//!
//! Export a plugin from its `cdylib` crate with `plugframe_clap::export!(MyPlugin);`, its type implementing
//! [`ClapPlugin`].

#![warn(missing_docs)]

use std::ffi::CStr;

mod edits;
mod errors;
mod gui;
mod notices;
mod params;
mod plugin;
mod ports;
mod presets;
mod processor;
mod state;

pub use plugin::Clap;
pub use presets::Entry;

#[doc(hidden)]
pub use clack_plugin;
/// The CLAP features a plugin lists in [`ClapPlugin::FEATURES`].
pub use clack_plugin::plugin::features;

/// What CLAP hosts know a plugin by, beside its plugframe description.
pub trait ClapPlugin: plugframe::Plugin {
    /// The id sessions save the plugin by, as `com.example.gain`.
    const ID: &'static str;
    /// A sentence on what the plugin does, which hosts show with its name.
    const DESCRIPTION: &'static str;
    /// The CLAP features the plugin lists, as `features::DYNAMICS`. plugframe lists `audio-effect` beside them, and
    /// `mono`, `stereo` and `surround` as the plugin's `LAYOUTS` have them.
    const FEATURES: &'static [&'static CStr];
}

/// Exports `$plugin` from the crate's library as a CLAP plugin: the entry the host looks up, with the plugin factory and,
/// for a plugin with factory presets, the preset-discovery factory.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        $crate::clack_plugin::clack_export_entry!($crate::Entry<$plugin>);
    };
}
