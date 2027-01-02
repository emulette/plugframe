//! What a plugin's library says of the plugin: its VST3 factory, asked through an interface of plugframe's own that no
//! host asks for (`describe.rs` of plugframe-vst3), gives it in JSON, and the glue's C ABI gives an AU's presets.

use std::ffi::c_void;
use std::path::Path;
use std::ptr::{self, NonNull};

use serde_json::Value;

use crate::errors::DescriptionError;
use crate::library::Library;

/// What the factory is asked for.
#[derive(Clone, Copy)]
pub(crate) enum What {
    /// The module as its `moduleinfo.json` lists it, but for the bundle's name, its version and its pictures.
    Module = 0,
    /// The plugin and its factory presets, each with the state of an instance it is applied to.
    Presets = 1,
}

/// The interface's id, the same bytes on every system.
const DESCRIBE: [u8; 16] = [
    0x2d, 0x56, 0x80, 0x2c, 0x9b, 0xc0, 0x13, 0xbc, 0x95, 0x99, 0xcd, 0xc4, 0xbc, 0xe7, 0x49, 0xc5,
];
/// VST3's `kResultOk`.
const OK: i32 = 0;

/// Takes the `length` bytes at `data`, which are there for the call alone.
type Sink = unsafe extern "system" fn(context: *mut c_void, data: *const u8, length: usize);
type GetPluginFactory = unsafe extern "system" fn() -> *mut Object;

/// An object behind any VST3 interface: a pointer to its table of functions, `FUnknown`'s first.
#[repr(C)]
struct Object {
    vtbl: *const Vtbl,
}

#[repr(C)]
struct Vtbl {
    query_interface: unsafe extern "system" fn(
        this: *mut Object,
        id: *const [u8; 16],
        object: *mut *mut Object,
    ) -> i32,
    add_ref: unsafe extern "system" fn(this: *mut Object) -> u32,
    release: unsafe extern "system" fn(this: *mut Object) -> u32,
}

/// The table of the interface `DESCRIBE` names.
#[repr(C)]
struct DescribeVtbl {
    base: Vtbl,
    describe: unsafe extern "system" fn(
        this: *mut Object,
        what: u32,
        sink: Sink,
        context: *mut c_void,
    ) -> i32,
}

/// What the VST3 factory in `library` says of `what`.
///
/// # Errors
///
/// A library that does not open here, one without a VST3 factory, or one whose factory does not describe the plugin, as
/// an older plugframe-vst3's.
pub(crate) fn vst3(library: &Path, what: What) -> Result<Value, DescriptionError> {
    let opened = Library::open(library)?;
    let get = opened
        .symbol(c"GetPluginFactory")
        .ok_or_else(|| DescriptionError::NoFactory(library.to_path_buf()))?;
    // SAFETY: a VST3 plugin's library exports the function under this name, of this type.
    let get = unsafe { std::mem::transmute::<NonNull<c_void>, GetPluginFactory>(get) };
    // SAFETY: the library stays open; the factory comes with a reference, which is released below.
    let factory = NonNull::new(unsafe { get() })
        .ok_or_else(|| DescriptionError::NoFactory(library.to_path_buf()))?;
    // SAFETY: a factory is an object of VST3's, which is asked for the interface and released once.
    let json = unsafe {
        let json = described(factory, what);
        ((*(*factory.as_ptr()).vtbl).release)(factory.as_ptr());
        json
    };
    let json = json.ok_or(DescriptionError::NotDescribed {
        library: library.to_path_buf(),
        by: "plugframe-vst3",
    })?;
    serde_json::from_slice(&json).map_err(DescriptionError::NotJson)
}

/// The factory presets of the plugin in `library`, which the glue's C ABI gives (`plugframe_describe_presets`, which
/// `plugframe_glue::export!` exports).
///
/// # Errors
///
/// A library that does not open here, or one of an older plugframe-glue, without the function.
#[cfg(target_os = "macos")]
pub(crate) fn au_presets(library: &Path) -> Result<Value, DescriptionError> {
    type DescribePresets = unsafe extern "C" fn(sink: Sink, context: *mut c_void);
    let not_described = || DescriptionError::NotDescribed {
        library: library.to_path_buf(),
        by: "plugframe-glue",
    };
    let describe = Library::open(library)?
        .symbol(c"plugframe_describe_presets")
        .ok_or_else(not_described)?;
    let mut json: Option<Vec<u8>> = None;
    // SAFETY: plugframe-glue exports the function under this name, of this type; on macOS a system function is a C one.
    // The sink's context outlives the call.
    unsafe {
        let describe = std::mem::transmute::<NonNull<c_void>, DescribePresets>(describe);
        describe(keep, (&raw mut json).cast());
    }
    let json = json.ok_or_else(not_described)?;
    serde_json::from_slice(&json).map_err(DescriptionError::NotJson)
}

/// The JSON `factory` gives of `what`; `None` where it does not have the interface, or nothing to say.
///
/// # Safety
///
/// `factory` is a live object of VST3's.
unsafe fn described(factory: NonNull<Object>, what: What) -> Option<Vec<u8>> {
    let mut object: *mut Object = ptr::null_mut();
    let mut json: Option<Vec<u8>> = None;
    // SAFETY: the factory is live, as the caller says, and the interface it gives, whose table is `DescribeVtbl` by its
    // id, comes with a reference, released once. The sink's context outlives the call.
    unsafe {
        let factory = factory.as_ptr();
        let result = ((*(*factory).vtbl).query_interface)(factory, &DESCRIBE, &raw mut object);
        if result != OK {
            return None;
        }
        let object = NonNull::new(object)?.as_ptr();
        let vtbl = (*object).vtbl.cast::<DescribeVtbl>();
        let result = ((*vtbl).describe)(object, what as u32, keep, (&raw mut json).cast());
        ((*vtbl).base.release)(object);
        if result != OK {
            return None;
        }
    }
    json
}

/// Keeps the text it is given in `context`.
///
/// # Safety
///
/// `context` is an `Option<Vec<u8>>`'s, and `data` holds `length` readable bytes.
unsafe extern "system" fn keep(context: *mut c_void, data: *const u8, length: usize) {
    // SAFETY: as the caller says.
    unsafe {
        *context.cast::<Option<Vec<u8>>>() =
            Some(std::slice::from_raw_parts(data, length).to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_no_library_does_not_open_and_a_library_of_no_plugin_has_no_factory() {
        let file = tempfile::NamedTempFile::new().expect("the test's temporary file is made");
        assert!(matches!(
            vst3(file.path(), What::Module),
            Err(DescriptionError::NotOpened { .. })
        ));
        // A library every machine has.
        #[cfg(target_os = "macos")]
        let library = "/usr/lib/libSystem.B.dylib";
        #[cfg(target_os = "linux")]
        let library = "libc.so.6";
        #[cfg(windows)]
        let library = "kernel32.dll";
        assert!(matches!(
            vst3(Path::new(library), What::Module),
            Err(DescriptionError::NoFactory(_))
        ));
    }
}
