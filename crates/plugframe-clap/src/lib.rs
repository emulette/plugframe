//! Exposes a plugframe plugin as a CLAP plugin, on clack: its audio ports, its note ports, the plugin's parameters and
//! the host bypass, its state, latency, tail, render mode, editor, factory presets and, for a plugin that tells them
//! (`plugframe::Plugin::VOICES`), its voices, how many it plays now and whether it plays overlapping notes. An effect,
//! an instrument, a MIDI effect and an effect that takes notes are each listed as their kind. clack catches a panic in
//! any of these at the host's call and returns the call's failure. A plugin that sends notes and MIDI has a note output
//! port, or one for each MIDI output it names (`plugframe::Plugin::MIDI_OUTPUTS`), whose id is its place among them.
//!
//! A plugin that takes notes gets CLAP's note events and MIDI's as plugframe's messages. A choke ends each note it
//! names with a note off of velocity 0. One that names no key and no note id, as a host's panic or stop does, is then
//! MIDI's All Sound Off (controller 120 at 0) on each channel it names, all 16 where it names none, which silences notes
//! already released as well. Where the block has too little room for both, the choke ends overlapping notes together
//! by key, giving All Sound Off priority. A choke of a single key or note id is its note off alone, as plugframe has
//! no message that silences one key. A note has an articulation (`plugframe::Note::articulation`) where the host sends it
//! as MIDI 2.0. CLAP's own note events have no field for one, so that a note the plugin sends goes out without.
//!
//! A plugin with a gain reduction meter (`Plugin::GAIN_REDUCTION_METER`) offers CLAP's draft
//! `gain-adjustment-metering`, which gives the most of the last block, not its last sample's. Every plugin offers the
//! drafts `octave-number` and `project-location`, through which a host tells it the octave it writes middle C with
//! (`plugframe::Host::middle_c_octave`) and where in the project it is (`plugframe::Plugin::set_project`).
//!
//! Export a plugin from its `cdylib` crate with `plugframe_clap::export!(MyPlugin);`, its type implementing
//! [`ClapPlugin`].

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

use std::ffi::CStr;

#[cfg(test)]
mod audit;
mod edits;
mod errors;
mod gain_reduction;
mod gui;
#[doc(hidden)]
pub mod hot_reload;
mod mini_curve_display;
mod notes;
mod notices;
mod octave_number;
mod param_hovered;
mod params;
mod plugin;
mod ports;
mod presets;
mod processor;
mod project_location;
mod reaper;
mod remote_controls;
mod state;
mod swap_activation;
#[cfg(test)]
mod testing;
mod text;
mod track;
mod transport_control;

/// Counts the allocations of the tests' process calls, which `audit`'s tests find none of.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;

pub use plugin::Clap;
pub use presets::Entry;
pub use remote_controls::RemoteControls;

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
    /// The CLAP features the plugin lists, as `features::COMPRESSOR`. plugframe lists the plugin's kind beside them,
    /// `instrument` for a plugin without a main input, `note-effect` for one without audio and `audio-effect` for the
    /// rest, and `mono`, `stereo`, `surround` and `ambisonic` as the layouts of the plugin's pairs
    /// (`plugframe::Plugin::BUSES`, or else its `LAYOUTS`) have them.
    const FEATURES: &'static [&'static CStr];
    /// The pages of parameters the host maps its controller's knobs to, in order (`remote-controls`); none by
    /// default, a host then mapping them as it maps a plugin's without pages.
    const REMOTE_CONTROLS: &'static [RemoteControls] = &[];
}

/// Exports `$plugin` from the crate's library as a CLAP plugin: the entry the host looks up, with the plugin factory and,
/// for a plugin with factory presets, the preset-discovery factory.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        $crate::clack_plugin::clack_export_entry!($crate::Entry<$plugin>);
    };
}
