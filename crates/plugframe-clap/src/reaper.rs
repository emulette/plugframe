//! REAPER's own function that says what it restores a state for (`plugframe::wrapper::restored_kind`), reached through
//! REAPER's host extension, `cockos.reaper_extension`, declared here by hand as CLAP has none of it.

use std::ffi::{CStr, c_char, c_int, c_void};

use clack_plugin::extensions::prelude::*;
use clack_plugin::host::HostMainThreadHandle;
use plugframe::StateKind;
use plugframe::wrapper::{self, GET_CONFIG_VAR, GetConfigVar};

/// The extension's table: what REAPER gives the plugins that extend it.
#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct ReaperTable {
    _caller_version: c_int,
    _main_window: *mut c_void,
    _register: Option<unsafe extern "C" fn(name: *const c_char, info: *mut c_void) -> c_int>,
    /// The function of REAPER's API of the name given, or null for one it does not have.
    get_function: Option<unsafe extern "C" fn(name: *const c_char) -> *mut c_void>,
}

/// The extension, as clack finds it in a host.
#[derive(Clone, Copy)]
pub(crate) struct HostReaper(RawExtension<HostExtensionSide, ReaperTable>);

// SAFETY: the extension's table is `ReaperTable`, as REAPER declares it.
unsafe impl Extension for HostReaper {
    const IDENTIFIERS: &[&CStr] = &[c"cockos.reaper_extension"];
    type ExtensionSide = HostExtensionSide;

    unsafe fn from_raw(raw: RawExtension<Self::ExtensionSide>) -> Self {
        // SAFETY: the caller passes the extension of the identifier above.
        Self(unsafe { raw.cast() })
    }
}

/// What `host` restores a state for, asked within the restore, where it is REAPER; a project for another host.
pub(crate) fn restored_kind(host: &HostMainThreadHandle<'_>) -> StateKind {
    get_config_var(host).map_or(StateKind::Project, |get_config_var| {
        // SAFETY: the function is REAPER's, and the state is restored on the main thread, whose handle `host` is.
        unsafe { wrapper::restored_kind(get_config_var) }
    })
}

/// REAPER's `get_config_var`; `None` for another host, and for a REAPER without the function.
fn get_config_var(host: &HostMainThreadHandle<'_>) -> Option<GetConfigVar> {
    let reaper = host.get_extension::<HostReaper>()?;
    let get_function = host.use_extension(&reaper.0).get_function?;
    // SAFETY: REAPER's function, with a nul-terminated name.
    let function = unsafe { get_function(GET_CONFIG_VAR.as_ptr()) };
    // SAFETY: REAPER gives a function of the type its name has, or null, which is `None`'s.
    unsafe { std::mem::transmute::<*mut c_void, Option<GetConfigVar>>(function) }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ptr::{self, NonNull};

    use clack_extensions::state_context::StateContextType;
    use clack_plugin::entry::DefaultPluginFactory as _;
    use clack_plugin::host::HostSharedHandle;
    use clap_sys::host::clap_host;

    use super::*;
    use crate::plugin::Clap;
    use crate::state::tests::{Kinds, load};
    use crate::testing::BARE_HOST;

    /// What the test's REAPER has of the variable.
    #[derive(Clone, Copy)]
    enum Variable {
        /// The byte it holds within a restore.
        Holds(u8),
        /// None of the name.
        Missing,
        /// Not the function that gives it either.
        NoFunction,
    }

    thread_local! {
        static VARIABLE: Cell<Variable> = const { Cell::new(Variable::NoFunction) };
        /// The byte the variable's pointer leads to.
        static BYTE: Cell<u8> = const { Cell::new(0) };
    }

    unsafe extern "C" fn config_var(name: *const c_char, size: *mut c_int) -> *mut c_void {
        // SAFETY: the plugin passes a nul-terminated name.
        assert_eq!(unsafe { CStr::from_ptr(name) }, c"__fx_loadstate_ctx");
        let Variable::Holds(byte) = VARIABLE.get() else {
            return ptr::null_mut();
        };
        BYTE.set(byte);
        // SAFETY: the plugin passes a writable size.
        unsafe { size.write(1) };
        BYTE.with(Cell::as_ptr).cast()
    }

    unsafe extern "C" fn function(name: *const c_char) -> *mut c_void {
        // SAFETY: the plugin passes a nul-terminated name.
        let known = unsafe { CStr::from_ptr(name) } == c"get_config_var";
        if known && !matches!(VARIABLE.get(), Variable::NoFunction) {
            config_var as *mut c_void
        } else {
            ptr::null_mut()
        }
    }

    /// REAPER's extension, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        const TABLE: &ReaperTable = &ReaperTable {
            _caller_version: 0x20E,
            _main_window: ptr::null_mut(),
            _register: None,
            get_function: Some(function),
        };
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == c"cockos.reaper_extension" {
            ptr::from_ref(TABLE).cast()
        } else {
            ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        ..BARE_HOST
    };

    /// The kind of state a plugin REAPER hosts takes one for, given with `context` where there is one.
    fn restored(variable: Variable, context: Option<StateContextType>) -> StateKind {
        VARIABLE.set(variable);
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let shared = Clap::<Kinds>::new_shared(unsafe { HostSharedHandle::from_raw(raw) })
            .expect("the test panics");
        // SAFETY: as above.
        let host = unsafe { HostMainThreadHandle::from_raw(raw) };
        let main_thread = Clap::<Kinds>::new_main_thread(host, &shared).expect("the test panics");
        let state = shared.instance.save(StateKind::Project);
        assert!(load(&main_thread, &state, context).is_ok());
        shared
            .instance
            .plugin
            .restored()
            .expect("the plugin takes the state back")
    }

    #[test]
    fn reaper_says_whether_it_restores_a_preset() {
        for (variable, expected) in [
            (Variable::Holds(b'P'), StateKind::Preset),
            (Variable::Holds(b'U'), StateKind::Project),
            (Variable::Holds(b'u'), StateKind::Project),
            (Variable::Holds(0), StateKind::Project),
            (Variable::Missing, StateKind::Project),
            (Variable::NoFunction, StateKind::Project),
        ] {
            assert_eq!(restored(variable, None), expected);
        }
    }

    #[test]
    fn a_state_whose_context_the_host_gives_is_not_asked_of_reaper() {
        assert_eq!(
            restored(Variable::Holds(b'P'), Some(StateContextType::ForProject)),
            StateKind::Project
        );
        assert_eq!(
            restored(Variable::Holds(0), Some(StateContextType::ForPreset)),
            StateKind::Preset
        );
    }
}
