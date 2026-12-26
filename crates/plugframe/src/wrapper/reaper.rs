//! What REAPER restores a state for. REAPER gives a state neither by CLAP's `state-context` nor with a VST3 stream's
//! attributes, but tells it through a function of its own, `get_config_var`, which each adapter reaches in its format's
//! way.
//!
//! The same road gives the track's GUID and the plugin's place in the chain. Neither is told a plugin as its track's
//! identifier: a CLAP instance REAPER duplicates is given the original's GUID, and `Track::uid` promises a duplicate
//! another.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

use crate::plugin::StateKind;

/// The name REAPER gives its `get_config_var` under, as an adapter asks for it.
pub const GET_CONFIG_VAR: &CStr = c"get_config_var";

/// REAPER's `get_config_var`: a pointer to the variable of the name given, whose size in bytes it writes, or null for
/// none.
pub type GetConfigVar = unsafe extern "C" fn(name: *const c_char, size: *mut c_int) -> *mut c_void;

/// The variable that says what the state being restored is for, a `char`. It is about loading alone: a state being
/// saved has none.
const LOAD_CONTEXT: &CStr = c"__fx_loadstate_ctx";

/// What REAPER restores a state for, asked within the restore: a preset or a project. An undo is a project's: it brings
/// back all of what a project holds.
///
/// # Safety
///
/// `get_config_var` is REAPER's, or does what REAPER's does, called on the thread REAPER restores the state on.
pub unsafe fn restored_kind(get_config_var: GetConfigVar) -> StateKind {
    let mut size = 0;
    // SAFETY: the name is nul-terminated and the size writable; the rest is the caller's.
    let context = unsafe { get_config_var(LOAD_CONTEXT.as_ptr(), ptr::from_mut(&mut size)) };
    if context.is_null() || size < 1 {
        return StateKind::Project;
    }
    // SAFETY: the variable is not null and holds a byte at least, as the function says of it.
    kind(unsafe { context.cast::<u8>().read() })
}

/// The kind of state `context` stands for: `P` for a preset, `U` for an undo of a live instance, `u` for an undo that
/// makes the instance again, and 0 for anything else.
fn kind(context: u8) -> StateKind {
    if context == b'P' {
        StateKind::Preset
    } else {
        StateKind::Project
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_preset_s_letter_is_a_preset() {
        assert_eq!(kind(b'P'), StateKind::Preset);
        for context in [b'U', b'u', b'p', 0, 0xFF] {
            assert_eq!(kind(context), StateKind::Project, "{context}");
        }
    }

    #[test]
    fn a_variable_of_no_size_is_not_read() {
        unsafe extern "C" fn empty(_name: *const c_char, size: *mut c_int) -> *mut c_void {
            static PRESET: u8 = b'P';
            // SAFETY: the caller passes a writable size.
            unsafe { size.write(0) };
            ptr::from_ref(&PRESET).cast_mut().cast()
        }
        // SAFETY: the function writes the size it is given and gives a variable that lives on.
        assert_eq!(unsafe { restored_kind(empty) }, StateKind::Project);
    }
}
