//! The probe's VST3 and CLAP on Linux, opened as a host opens them that unloads the plugins it closes: the library
//! stays loaded, as the host's threads may still run code of it as they end. plughost keeps what it opens loaded, so
//! these open the bundles themselves.
#![cfg(target_os = "linux")]

use std::ffi::{CStr, CString, c_void};
use std::path::Path;

use plugframe_clap::clack_plugin::entry::EntryDescriptor;
use plugframe_test_host::errors::BUNDLES_BUILT;

/// The library at `path` in the folder of the bundles.
fn library(path: &str) -> CString {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/bundles")
        .join(path);
    assert!(path.exists(), "{BUNDLES_BUILT}");
    CString::new(path.into_os_string().into_encoded_bytes()).unwrap()
}

fn open(library: &CStr) -> *mut c_void {
    // SAFETY: the path ends in a null; the library is the probe's, whose loading runs no code that asks for more.
    let handle = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    assert!(!handle.is_null());
    handle
}

fn symbol(handle: *mut c_void, name: &CStr) -> *mut c_void {
    // SAFETY: the library is open, and the name ends in a null.
    let symbol = unsafe { libc::dlsym(handle, name.as_ptr()) };
    assert!(!symbol.is_null());
    symbol
}

fn close(handle: *mut c_void) {
    // SAFETY: `open` gave the handle, which is not used again.
    assert_eq!(unsafe { libc::dlclose(handle) }, 0);
}

fn is_loaded(library: &CStr) -> bool {
    // SAFETY: the path ends in a null, and nothing is loaded that is not.
    let handle = unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LAZY | libc::RTLD_NOLOAD) };
    !handle.is_null()
}

#[test]
fn a_closed_vst3_stays_loaded() {
    let folder = format!("{}-linux", std::env::consts::ARCH);
    let library = library(&format!(
        "plugframe Probe.vst3/Contents/{folder}/plugframe Probe.so"
    ));
    let handle = open(&library);
    // SAFETY: the functions have these signatures in VST3, and are called in the order a host calls them.
    unsafe {
        let entry = std::mem::transmute::<*mut c_void, extern "system" fn(*mut c_void) -> bool>(
            symbol(handle, c"ModuleEntry"),
        );
        let exit = std::mem::transmute::<*mut c_void, extern "system" fn() -> bool>(symbol(
            handle,
            c"ModuleExit",
        ));
        assert!(entry(handle));
        assert!(exit());
    }
    close(handle);
    assert!(is_loaded(&library));
}

#[test]
fn a_closed_clap_stays_loaded() {
    let library = library("plugframe Probe.clap");
    let handle = open(&library);
    // SAFETY: the symbol is CLAP's entry, whose functions are called in the order a host calls them.
    unsafe {
        let entry = &*symbol(handle, c"clap_entry").cast::<EntryDescriptor>();
        assert!(entry.init.unwrap()(library.as_ptr()));
        entry.deinit.unwrap()();
    }
    close(handle);
    assert!(is_loaded(&library));
}
