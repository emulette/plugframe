//! CLAP's draft extension `clap.param-hovered`, version 1, through which a plugin tells its host which parameter's
//! control the pointer is on, declared here by hand as `clap-sys` has none.

use std::ffi::CStr;

use clack_plugin::extensions::prelude::*;
use clap_sys::host::clap_host;
use clap_sys::id::{CLAP_INVALID_ID, clap_id};

/// The extension's table.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct ParamHoveredTable {
    /// The pointer is on the control of the parameter of this id, or of none, `CLAP_INVALID_ID`; on the main thread.
    update: Option<unsafe extern "C" fn(host: *const clap_host, hovered: clap_id)>,
}

/// The extension, as clack finds it in a host.
#[derive(Clone, Copy)]
pub(crate) struct HostParamHovered(RawExtension<HostExtensionSide, ParamHoveredTable>);

// SAFETY: the extension's table is `ParamHoveredTable`, as CLAP's header declares it.
unsafe impl Extension for HostParamHovered {
    const IDENTIFIERS: &[&CStr] = &[c"clap.param-hovered/1"];
    type ExtensionSide = HostExtensionSide;

    unsafe fn from_raw(raw: RawExtension<Self::ExtensionSide>) -> Self {
        // SAFETY: the caller passes the extension of the identifier above.
        Self(unsafe { raw.cast() })
    }
}

impl HostParamHovered {
    /// Tells `host`, on its main thread, that the pointer is on the control of the parameter of `id`, or on none.
    pub(crate) fn update(&self, host: &HostSharedHandle<'_>, id: Option<clap_id>) {
        if let Some(update) = host.use_extension(&self.0).update {
            // SAFETY: the host's own function, with the host, on the main thread, where the editor calls.
            unsafe { update(host.as_raw(), id.unwrap_or(CLAP_INVALID_ID)) };
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::cell::RefCell;

    use super::*;

    thread_local! {
        /// The ids the test's host was told.
        pub(crate) static HOVERED: RefCell<Vec<clap_id>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "C" fn update(_host: *const clap_host, hovered: clap_id) {
        HOVERED.with_borrow_mut(|told| told.push(hovered));
    }

    pub(crate) static TABLE: ParamHoveredTable = ParamHoveredTable {
        update: Some(update),
    };
}
