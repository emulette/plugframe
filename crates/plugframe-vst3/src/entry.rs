//! What the functions a VST3 host looks up in the bundle's binary do; `export!` defines them in the plugin's crate.

use std::ffi::c_void;
use std::ptr;

use plugframe::logging;
use plugframe::panics;
use vst3::ComWrapper;
use vst3::Steinberg::IPluginFactory;

use crate::Vst3Plugin;
use crate::factory::Factory;

/// The factory of `P`, with a reference for the host; logging starts.
pub fn plugin_factory<P: Vst3Plugin>() -> *mut c_void {
    panics::caught(ptr::null_mut(), || {
        logging::init::<P>("VST3");
        ComWrapper::new(Factory::<P>::new())
            .to_com_ptr::<IPluginFactory>()
            .map_or(ptr::null_mut(), |factory| factory.into_raw().cast())
    })
}

/// Called once when the host loads the bundle, which stays loaded on Linux; nothing else needs setting up.
pub fn bundle_entry() -> bool {
    #[cfg(target_os = "linux")]
    plugframe::wrapper::pin();
    true
}

/// Called once before the host unloads the bundle.
pub fn bundle_exit() -> bool {
    true
}
