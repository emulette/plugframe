//! Exposes a plugframe plugin as a VST3 plugin, on the `vst3` bindings: one class that is the processor and its own
//! edit controller, as the SDK's single component effect is, with the plugin's parameters, in a unit for each of their
//! groups, the host bypass, and the factory presets as the root unit's program list.
//!
//! Its main audio buses are those of the plugin's pairs of layouts (`Plugin::BUSES`): an instrument has a main output
//! alone, and a MIDI effect no main bus. A key input (`Plugin::SIDECHAIN`) is an auxiliary input bus after the main
//! input, off until the user picks a key, and each of the plugin's auxiliary inputs and outputs (`Plugin::AUX_INPUTS`,
//! `Plugin::AUX_OUTPUTS`) an auxiliary bus after those, off until the user routes it. A plugin that takes notes and
//! MIDI (`Plugin::MIDI_INPUT`) has an event input bus, its note expressions, and a hidden parameter, not automatable,
//! for each controller, the pressure and the pitch bend of each channel, which hosts send them as (`IMidiMapping`) and
//! which reach the processor as events: these 2,080 parameters have the ids from 2^31 - 2,080 to 2^31 - 1, controller
//! `c` of channel `n`, from 0, `2^31 - 2,080 + 130 n + c` (128 the pressure, 129 the pitch bend), and such a plugin one
//! of whose own parameters' ids falls among them does not build. A plugin that sends notes and MIDI
//! (`Plugin::MIDI_OUTPUT`) has an event output bus.
//!
//! Export a plugin from its `cdylib` crate with `plugframe_vst3::export!(MyPlugin);`, its type implementing
//! [`Vst3Plugin`].

#![warn(missing_docs)]

mod component;
mod controller;
mod entry;
mod enums;
mod errors;
mod events;
mod expressions;
mod factory;
mod functions;
mod midi;
mod parameters;
mod processor;
mod programs;
mod stream;
mod strings;
mod track;
mod units;
// Linux hosts get no editor: plugframe-ui opens no windows there.
#[cfg(not(target_os = "linux"))]
mod view;

/// Counts the allocations of the tests' process calls, which the events' tests find none of.
#[cfg(test)]
#[global_allocator]
static ALLOCATOR: plugframe::audit::CountingAllocator = plugframe::audit::CountingAllocator;

pub use entry::{bundle_entry, bundle_exit, plugin_factory};

/// What VST3 hosts know a plugin by, beside its plugframe description.
pub trait Vst3Plugin: plugframe::Plugin {
    /// The class id sessions save the plugin by, as `vst3::uid` takes it: four 32-bit words.
    const CLASS_ID: [u32; 4];
    /// The plugin's subcategories, as `Fx|Dynamics`, or `Instrument|Synth` for an instrument, which hosts list as one
    /// by its subcategories.
    const SUBCATEGORIES: &'static str;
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
