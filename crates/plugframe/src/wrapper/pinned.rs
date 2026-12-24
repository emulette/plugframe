//! Keeps the plugin's library in the host's process on Linux, where a host that closes it would unload it. Rust has a
//! thread that took its own handle, as `std::thread::current` does, run code of the library's as the thread ends, and
//! the host's threads outlive the plugin, as may those an editor reaches the desktop's services on (the clipboard, D-Bus
//! and what screen readers see).

use std::ffi::c_void;
use std::mem::MaybeUninit;
use std::sync::Once;

static PINNED: Once = Once::new();

/// Has the library this code is in stay loaded until the process ends. A program, which is never unloaded, is left as
/// it is.
pub fn pin() {
    PINNED.call_once(|| {
        let mut found = MaybeUninit::<libc::Dl_info>::uninit();
        let here = (&raw const PINNED).cast::<c_void>();
        // SAFETY: `here` is an address in this library, and `found` is written before it is read, as the call says.
        let path = unsafe {
            if libc::dladdr(here, found.as_mut_ptr()) == 0 {
                return;
            }
            found.assume_init().dli_fname
        };
        // SAFETY: the path is a string of the loader's, alive while the library is; the library, open already, is
        // neither loaded nor run again. The handle is left open, as the library is to stay.
        unsafe {
            libc::dlopen(
                path,
                libc::RTLD_LAZY | libc::RTLD_NOLOAD | libc::RTLD_NODELETE,
            )
        };
    });
}
