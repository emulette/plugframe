//! Exposes a plugframe plugin as a VST3 plugin, on the `vst3` bindings: one class that is the processor and its own
//! edit controller, as the SDK's single component effect is, with the plugin's parameters, in a unit for each of their
//! groups, the host bypass, and the factory presets as the root unit's program list.
//!
//! Its main audio buses are those of the plugin's pairs of layouts (`Plugin::BUSES`): an instrument has a main output
//! alone, and a MIDI effect no main bus. A key input (`Plugin::SIDECHAIN`) is an auxiliary input bus after the main
//! input, off until the user picks a key, which takes the main bus's arrangement as that becomes surround until the
//! host gives it another, and each of the plugin's auxiliary inputs and outputs (`Plugin::AUX_INPUTS`,
//! `Plugin::AUX_OUTPUTS`) an auxiliary bus after those, off until the user routes it unless the plugin has it on from
//! the start (`AuxBus::on_from_start`), and marked where it carries control voltages. A plugin that takes notes and
//! MIDI (`Plugin::MIDI_INPUT`) has an event input bus, the note expressions it lists (`Plugin::NOTE_EXPRESSIONS`), and
//! a hidden, read-only parameter, not automatable, for each controller, the pressure and the pitch bend of each
//! channel, which hosts send them as (`IMidiMapping`) and which reach the processor as events: these 2,080 parameters
//! have the ids from 2^31 - 2,080 to 2^31 - 1, controller `c` of channel `n`, from 0, `2^31 - 2,080 + 130 n + c` (128
//! the pressure, 129 the pitch bend), and such a plugin one of whose own parameters' ids falls among them does not
//! build. A host that ignores `kIsHidden` lists them with the plugin's own. A plugin that sends notes and MIDI
//! (`Plugin::MIDI_OUTPUT`) has an event output bus, or one for each output it names (`Plugin::MIDI_OUTPUTS`), which the
//! host turns on and off for itself.
//!
//! The notes a plugin sends reach the host under ids plugframe gives them, of the range VST3 leaves to plugins, -10,000
//! to -1,000, which no note of the host's has; `Note::id` stays the plugin's own name of a note. An expression, poly
//! pressure or a note off the plugin sends with an id is of the note it sent with that id, key and channel; without an
//! id it is of every note of the key and channel, and the host gets one for each, as it does of the note offs plugframe
//! itself ends notes with; either way of the notes it sent through the same output. Where no such note plays, a note
//! off and poly pressure go out without an id, as of the key, and another expression not at all.
//! Sending All Sound Off or All Notes Off ends the ids on that channel of that output.
//!
//! A controller reaches the plugin only as it changes: one the host sends again at the value it has, as a pedal pressed
//! again, is no parameter change, and the plugin gets it once. Each starts at 0, the pitch bend at its centre, so a
//! first value of 0 does not reach the plugin: take every controller as 0 until an event says otherwise. Channel mode
//! messages, 120 to 127, as All Notes Off, reach it each time the host sends them.
//!
//! A plugin that plays articulations (`Plugin::ARTICULATIONS`) offers VST3 3.8.1's interface that says which it has
//! (`NoteOnOrchestralArticulation::IInfo`), and gets the host's with the note of the id and the frame they are given
//! for; one for a note at another frame is left out. The articulations of the notes any plugin sends reach the host as
//! the same note expressions, as integers.
//!
//! A plugin with a gain reduction meter (`Plugin::GAIN_REDUCTION_METER`) offers PreSonus' `IGainReductionInfo`, which
//! hosts read the most of the blocks since they last asked from.
//!
//! Export a plugin from its `cdylib` crate with `plugframe_vst3::export!(MyPlugin);`, its type implementing
//! [`Vst3Plugin`].

#![warn(missing_docs)]
#![warn(unreachable_pub)]
#![warn(clippy::unwrap_used)]

mod articulations;
mod component;
mod controller;
mod describe;
mod entry;
mod enums;
mod errors;
mod events;
mod expressions;
mod factory;
mod functions;
mod gain_reduction;
#[doc(hidden)]
pub mod hot_reload;
mod midi;
mod orchestral;
mod parameters;
mod presonus;
mod processing;
mod processor;
mod programs;
mod progress;
mod reaper;
mod replaced;
#[cfg(target_os = "linux")]
mod run_loop;
mod stream;
mod strings;
mod track;
mod transport_control;
mod units;
mod view;

/// Counts the allocations of the tests' process calls, which the events' tests find none of.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;

pub use entry::{bundle_entry, bundle_exit, plugin_factory};
pub use replaced::Replaced;

/// What VST3 hosts know a plugin by, beside its plugframe description.
pub trait Vst3Plugin: plugframe::Plugin {
    /// The class id sessions save the plugin by, as `vst3::uid` takes it: four 32-bit words.
    const CLASS_ID: [u32; 4];
    /// The plugin's subcategories, as `Fx|Dynamics`, or `Instrument|Synth` for an instrument, which hosts list as one
    /// by its subcategories.
    const SUBCATEGORIES: &'static str;
    /// The older classes the plugin takes the place of, as those of a version built with another framework: a host that
    /// asks for them opens a session saved with one with the plugin in its place, and may move the
    /// automation of the parameters each lists. A VST2 version is the class whose id Steinberg's rule makes from its
    /// unique id and its name. None by default.
    const REPLACES: &'static [Replaced] = &[];
}

/// Exports `$plugin` from the crate's library as a VST3 plugin: the factory and the bundle's entry points.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn GetPluginFactory() -> *mut ::std::ffi::c_void {
            $crate::plugin_factory::<$plugin>()
        }

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        pub extern "system" fn bundleEntry(_bundle: *mut ::std::ffi::c_void) -> bool {
            $crate::bundle_entry()
        }

        #[cfg(target_os = "macos")]
        #[unsafe(no_mangle)]
        pub extern "system" fn bundleExit() -> bool {
            $crate::bundle_exit()
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        pub extern "system" fn InitDll() -> bool {
            $crate::bundle_entry()
        }

        #[cfg(windows)]
        #[unsafe(no_mangle)]
        pub extern "system" fn ExitDll() -> bool {
            $crate::bundle_exit()
        }

        #[cfg(target_os = "linux")]
        #[unsafe(no_mangle)]
        pub extern "system" fn ModuleEntry(_library: *mut ::std::ffi::c_void) -> bool {
            $crate::bundle_entry()
        }

        #[cfg(target_os = "linux")]
        #[unsafe(no_mangle)]
        pub extern "system" fn ModuleExit() -> bool {
            $crate::bundle_exit()
        }
    };
}
