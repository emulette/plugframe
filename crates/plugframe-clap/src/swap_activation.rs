//! How a hot reload shell activates an instance it swaps in for one the host has active. CLAP lets a plugin tell the
//! host its latency changed only as the host activates it, and the host does not activate the plugin in a swap: the
//! shell marks the activation as a swap's, and the instance then does not tell the host. The shell tells the host as it
//! activates the plugin again. Only the shell asks for the extension, which no host knows.

use std::ffi::CStr;
use std::sync::atomic::Ordering;

use clack_plugin::extensions::prelude::*;

use crate::ClapPlugin;
use crate::plugin::Clap;

/// The extension's id, versioned as its table is: a shell left loaded reads the table of a library built later.
pub(crate) const SWAP_ACTIVATION: &CStr = c"dev.plugframe.swap-activation/1";

/// The extension's table.
#[repr(C)]
pub(crate) struct SwapActivationTable {
    /// On the main thread, with the plugin not active: marks its next activation as a swap's.
    pub(crate) mark: Option<unsafe extern "C" fn(plugin: *const clap_plugin)>,
}

/// The extension, as clack registers it.
#[derive(Clone, Copy)]
pub(crate) struct PluginSwapActivation;

// SAFETY: the extension's table is `SwapActivationTable`, which the shell reads it as.
unsafe impl Extension for PluginSwapActivation {
    const IDENTIFIERS: &[&CStr] = &[SWAP_ACTIVATION];
    type ExtensionSide = PluginExtensionSide;

    unsafe fn from_raw(_raw: RawExtension<Self::ExtensionSide>) -> Self {
        Self
    }
}

// SAFETY: the table is the extension's, with a function of the type it names.
unsafe impl<P: ClapPlugin> ExtensionImplementation<Clap<P>> for PluginSwapActivation {
    const IMPLEMENTATION: RawExtensionImplementation =
        RawExtensionImplementation::new(&SwapActivationTable {
            mark: Some(mark::<P>),
        });
}

/// # Safety
///
/// `plugin` is null or a plugin of `P` clack made, not destroyed.
unsafe extern "C" fn mark<P: ClapPlugin>(plugin: *const clap_plugin) {
    // SAFETY: as the caller says.
    unsafe {
        PluginWrapper::<Clap<P>>::handle(plugin, |plugin| {
            plugin
                .shared()
                .swap_activation
                .store(true, Ordering::Release);
            Ok(())
        });
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_host_latency};
    use clap_sys::host::clap_host;
    use clap_sys::plugin::clap_plugin;

    use super::{SWAP_ACTIVATION, SwapActivationTable};
    use crate::testing::{BARE_HOST, Late, with_initialized};

    static CHANGES: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn changed(_host: *const clap_host) {
        CHANGES.fetch_add(1, Ordering::Relaxed);
    }

    extern "C" fn request(_host: *const clap_host) {}

    static HOST_LATENCY: clap_host_latency = clap_host_latency {
        changed: Some(changed),
    };

    /// The host's latency extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_LATENCY {
            std::ptr::from_ref(&HOST_LATENCY).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        request_restart: Some(request),
        request_process: Some(request),
        request_callback: Some(request),
        ..BARE_HOST
    };

    /// The host's latency changes told as a new `Late` activates at each of `rates` in turn, marked as a swap's
    /// first or not.
    fn changes_as_activated(swap: bool, rates: &[f64]) -> Vec<usize> {
        with_initialized::<Late, _>(&HOST, |plugin| {
            // SAFETY: clack's functions of the plugin it made, on the test's thread, its main thread, with the
            // extension's nul-terminated id; the plugin is not active as it is marked, and deactivated after each
            // activation.
            unsafe {
                let raw: &clap_plugin = &*plugin;
                if swap {
                    let table = raw.get_extension.expect("the test panics")(
                        plugin,
                        SWAP_ACTIVATION.as_ptr(),
                    )
                    .cast::<SwapActivationTable>()
                    .as_ref()
                    .expect("the test panics");
                    table.mark.expect("the test panics")(plugin);
                }
                rates
                    .iter()
                    .map(|&rate| {
                        let before = CHANGES.load(Ordering::Relaxed);
                        assert!(raw.activate.expect("the test panics")(plugin, rate, 1, 64));
                        raw.deactivate.expect("the test panics")(plugin);
                        CHANGES.load(Ordering::Relaxed) - before
                    })
                    .collect()
            }
        })
    }

    #[test]
    fn the_activation_marked_as_a_swap_does_not_tell_the_host_the_latency_and_the_next_does() {
        let rates = [48_000.0, 96_000.0];
        assert_eq!(
            changes_as_activated(false, &rates),
            [1, 1],
            "told as the host activates it"
        );
        assert_eq!(changes_as_activated(true, &rates), [0, 1]);
    }
}
