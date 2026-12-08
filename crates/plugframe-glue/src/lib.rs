//! The C ABI that the Audio Unit and AAX C++ glue links against, and that glue's sources: `cpp/include/plugframe.h`
//! declares the functions, `cpp/au` builds an AU v2 effect with Apple's AudioUnitSDK, which `cpp/AudioUnitSDK` holds,
//! and `cpp/aax` an AAX insert and AudioSuite plugin, which analyses too for a plugin with an `Analysis`. `cargo plugframe au` and `aax`
//! build a plugin's bundles from them.
//!
//! The plugin's crate builds as a static library too, and exports the one function that knows its type with
//! `plugframe_glue::export!(MyPlugin);`. The AAX SDK is not part of this crate: an AAX build takes the path of an SDK
//! the developer downloads from Avid.

#![warn(missing_docs)]

mod abi;
#[cfg(target_os = "macos")]
mod au_view;
mod errors;
mod glued;

pub use abi::{
    PF_LABEL_ID, PF_LABEL_NAME, PF_LABEL_UNIT, PfBytes, PfClipReader, PfEditor, PfEdits,
    PfParameterInfo, PfPlugin, PfResizer, PfSize, PfTransport, new,
};
#[cfg(target_os = "macos")]
pub use au_view::{PfCocoaView, plugframe_au_cocoa_view};
pub use glued::Glued;

/// Whether `P` shows the host its gain reduction (`Plugin::GAIN_REDUCTION_METER`), for `export!`.
pub fn gain_reduction_meter<P: plugframe::Plugin>() -> bool {
    P::GAIN_REDUCTION_METER
}

/// Whether `P` takes a key input (`Plugin::SIDECHAIN`), for `export!`.
pub fn sidechain<P: plugframe::Plugin>() -> bool {
    P::SIDECHAIN
}

/// Writes the numbers of the layouts `P`'s main input and output take (`Plugin::LAYOUTS`), in its order, up to
/// `capacity`, to `layouts`, and gives how many there are, for `export!`.
///
/// # Safety
///
/// `layouts` is null or holds `capacity` writable numbers.
pub unsafe fn layouts<P: plugframe::Plugin>(layouts: *mut u32, capacity: u32) -> u32 {
    // SAFETY: the caller passes `capacity` numbers or null.
    unsafe { abi::write_numbers(P::LAYOUTS, layouts, capacity) }
}

/// Exports `$plugin` from the crate's static library for the C++ glue: `plugframe_new`, which makes an instance, and
/// `plugframe_gain_reduction_meter`, `plugframe_sidechain` and `plugframe_layouts`, which say what the plugin shows the
/// host and takes before there is one.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        /// A new instance for the C++ glue; `format` names the format in the log. Null when the plugin panics as it is
        /// made.
        ///
        /// # Safety
        ///
        /// `format` is a nul-terminated string.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_new(
            format: *const ::std::ffi::c_char,
        ) -> *mut $crate::PfPlugin {
            // SAFETY: the caller passes a nul-terminated string.
            unsafe { $crate::new::<$plugin>(format) }
        }

        /// Whether the plugin shows the host its gain reduction, as the AAX plugin is described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_gain_reduction_meter() -> bool {
            $crate::gain_reduction_meter::<$plugin>()
        }

        /// Whether the plugin takes a key input, as the AU's and the AAX plugin's buses are described.
        #[unsafe(no_mangle)]
        pub extern "C" fn plugframe_sidechain() -> bool {
            $crate::sidechain::<$plugin>()
        }

        /// Writes the numbers of the layouts the plugin's main input and output take, up to `capacity`, to
        /// `layouts`, and gives how many there are, as the AU's channels are described.
        ///
        /// # Safety
        ///
        /// `layouts` is null or holds `capacity` writable numbers.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn plugframe_layouts(layouts: *mut u32, capacity: u32) -> u32 {
            // SAFETY: the caller passes `capacity` numbers or null.
            unsafe { $crate::layouts::<$plugin>(layouts, capacity) }
        }
    };
}
