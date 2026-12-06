//! Exposes a plugframe plugin as a VST3 plugin, on the `vst3` bindings: one class that is the processor and its own
//! edit controller, as the SDK's single component effect is, with the plugin's parameters, in a unit for each of their
//! groups, the host bypass, and the factory presets as the root unit's program list.
//!
//! Export a plugin from its `cdylib` crate with `plugframe_vst3::export!(MyPlugin);`, its type implementing
//! [`Vst3Plugin`].

#![warn(missing_docs)]

mod component;
mod controller;
mod entry;
mod enums;
mod errors;
mod factory;
mod parameters;
mod processor;
mod programs;
mod stream;
mod strings;
mod units;
mod view;

pub use entry::{bundle_entry, bundle_exit, plugin_factory};

/// What VST3 hosts know a plugin by, beside its plugframe description.
pub trait Vst3Plugin: plugframe::Plugin {
    /// The class id sessions save the plugin by, as `vst3::uid` takes it: four 32-bit words.
    const CLASS_ID: [u32; 4];
    /// The plugin's subcategories, as `Fx|Dynamics`.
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
    };
}
