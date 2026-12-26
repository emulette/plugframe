//! REAPER's own function that says what it restores a state for (`plugframe::wrapper::restored_kind`), reached through
//! the interface REAPER's host context has, `IReaperHostApplication`, declared here by hand as the SDK has none of it.

use std::ffi::{c_char, c_void};

use plugframe::wrapper::{GET_CONFIG_VAR, GetConfigVar};
use vst3::ComRef;
use vst3::Interface;
use vst3::Steinberg::{FUnknown, FUnknownVtbl};
use vst3::com_scrape_types::{Guid, Unknown};

/// The host context's interface to REAPER's functions.
#[repr(C)]
pub(crate) struct IReaperHostApplication {
    vtbl: *const IReaperHostApplicationVtbl,
}

/// The interface's functions up to the one plugframe calls. `getReaperParent` and `reaperExtended` follow it.
#[repr(C)]
pub(crate) struct IReaperHostApplicationVtbl {
    base: FUnknownVtbl,
    /// The function of REAPER's API of the name given, or null for one it does not have.
    get_reaper_api: unsafe extern "system" fn(
        this: *mut IReaperHostApplication,
        name: *const c_char,
    ) -> *mut c_void,
}

impl Unknown for IReaperHostApplication {
    unsafe fn query_interface(this: *mut Self, iid: &Guid) -> Option<*mut c_void> {
        // SAFETY: the interface derives from `FUnknown`, whose table its own starts with; the rest is the caller's.
        unsafe { FUnknown::query_interface(this.cast(), iid) }
    }

    unsafe fn add_ref(this: *mut Self) -> usize {
        // SAFETY: as above.
        unsafe { FUnknown::add_ref(this.cast()) }
    }

    unsafe fn release(this: *mut Self) -> usize {
        // SAFETY: as above.
        unsafe { FUnknown::release(this.cast()) }
    }
}

// SAFETY: the interface is a pointer to its table, which starts with `FUnknown`'s, the one interface it derives from.
unsafe impl Interface for IReaperHostApplication {
    type Vtbl = IReaperHostApplicationVtbl;

    const IID: Guid = {
        let iid = vst3::uid(0x7965_5E36, 0x77EE_4267, 0xA573_FEF7, 0x4912_C27C);
        let mut guid = [0; 16];
        let mut at = 0;
        while at < guid.len() {
            guid[at] = iid[at] as u8;
            at += 1;
        }
        guid
    };

    fn inherits(iid: &Guid) -> bool {
        *iid == Self::IID || FUnknown::inherits(iid)
    }
}

/// REAPER's `get_config_var`, of the context it initializes a plugin with; `None` for another host's context, for none,
/// and for a REAPER without the function. It is a function of REAPER's program, which the context does not keep alive.
///
/// # Safety
///
/// `context` is null or a live object of the host's.
pub(crate) unsafe fn get_config_var(context: *mut FUnknown) -> Option<GetConfigVar> {
    // SAFETY: the caller's.
    let application = unsafe { ComRef::from_raw(context) }?.cast::<IReaperHostApplication>()?;
    let this = application.as_ptr();
    // SAFETY: the interface is alive while `application` is, and the name is nul-terminated.
    let function = unsafe { ((*(*this).vtbl).get_reaper_api)(this, GET_CONFIG_VAR.as_ptr()) };
    // SAFETY: REAPER gives a function of the type its name has, or null, which is `None`'s.
    unsafe { std::mem::transmute::<*mut c_void, Option<GetConfigVar>>(function) }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::{CStr, c_int};
    use std::ptr;

    use plugframe::StateKind;
    use vst3::Steinberg::Vst::IComponentTrait;
    use vst3::Steinberg::{IPluginBaseTrait, TUID, kNoInterface, kResultOk, tresult, uint32};

    use super::*;
    use crate::component::Component;
    use crate::stream::tests::{Kinds, Stream};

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

    unsafe extern "system" fn api(
        _this: *mut IReaperHostApplication,
        name: *const c_char,
    ) -> *mut c_void {
        // SAFETY: the plugin passes a nul-terminated name.
        let known = unsafe { CStr::from_ptr(name) } == c"get_config_var";
        if known && !matches!(VARIABLE.get(), Variable::NoFunction) {
            config_var as *mut c_void
        } else {
            ptr::null_mut()
        }
    }

    unsafe extern "system" fn query(
        this: *mut FUnknown,
        iid: *const TUID,
        object: *mut *mut c_void,
    ) -> tresult {
        // SAFETY: the caller passes an interface's id and a writable pointer.
        unsafe {
            if !IReaperHostApplication::inherits(&*iid.cast::<Guid>()) {
                return kNoInterface;
            }
            object.write(this.cast());
        }
        kResultOk
    }

    /// The count of a reference taken or let go: the test's host outlives them all.
    unsafe extern "system" fn count(_this: *mut FUnknown) -> uint32 {
        1
    }

    const TABLE: IReaperHostApplicationVtbl = IReaperHostApplicationVtbl {
        base: FUnknownVtbl {
            queryInterface: query,
            addRef: count,
            release: count,
        },
        get_reaper_api: api,
    };

    /// The kind of state a component REAPER initialized takes `stream` for, by whether it sets the parameter presets
    /// leave out.
    fn restored(variable: Variable, state_type: Option<&'static str>) -> StateKind {
        VARIABLE.set(variable);
        let mut reaper = IReaperHostApplication { vtbl: &TABLE };
        let saved = Component::<Kinds>::new();
        saved.shared.instance.parameters.set_plain(1usize, 1.0);
        let stream = Stream::host(state_type, saved.shared.instance.save(StateKind::Project));
        let component = Component::<Kinds>::new();
        // SAFETY: the context and the stream are alive for the calls.
        unsafe {
            assert_eq!(
                component.initialize(ptr::from_mut(&mut reaper).cast()),
                kResultOk
            );
            assert_eq!(component.setState(stream.as_ptr()), kResultOk);
            assert_eq!(component.terminate(), kResultOk);
        }
        if component.shared.instance.parameters.plain(1usize) == 1.0 {
            StateKind::Project
        } else {
            StateKind::Preset
        }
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
    fn a_stream_that_says_what_it_is_for_is_not_asked_of_reaper() {
        assert_eq!(
            restored(Variable::Holds(b'P'), Some("Project")),
            StateKind::Project
        );
        assert_eq!(
            restored(Variable::Holds(0), Some("Default")),
            StateKind::Preset
        );
    }
}
