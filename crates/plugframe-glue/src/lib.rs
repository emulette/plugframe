//! The C ABI that the Audio Unit and AAX C++ glue links against, and that glue's sources: `cpp/include/plugframe.h`
//! declares the functions, `cpp/au` builds an AU v2 effect with Apple's AudioUnitSDK, which `cpp/AudioUnitSDK` holds,
//! and `cpp/aax` an AAX insert and processing AudioSuite plugin. `cargo plugframe au` and `aax` build a plugin's
//! bundles from them.
//!
//! The plugin's crate builds as a static library too, and exports the one function that knows its type with
//! `plugframe_glue::export!(MyPlugin);`. The AAX SDK is not part of this crate: an AAX build takes the path of an SDK
//! the developer downloads from Avid.

mod abi;
#[cfg(target_os = "macos")]
mod au_view;
mod errors;
mod glued;

pub use abi::{
    PF_LABEL_ID, PF_LABEL_NAME, PF_LABEL_UNIT, PfBytes, PfEditor, PfEdits, PfParameterInfo,
    PfPlugin, PfResizer, PfSize, PfTransport, new,
};
#[cfg(target_os = "macos")]
pub use au_view::{PfCocoaView, plugframe_au_cocoa_view};
pub use glued::Glued;

/// Exports `$plugin` from the crate's static library for the C++ glue: `plugframe_new`, which makes an instance.
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        /// A new instance for the C++ glue; `format` names the format in the log.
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
    };
}
