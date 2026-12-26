//! A dynamic library cargo built, opened as a host opens it, to ask the plugin in it about itself. It is never closed:
//! the command ends soon after, and closing would run the library's exit code for nothing.

use std::ffi::{CStr, c_void};
use std::path::Path;
use std::ptr::NonNull;

use crate::errors::DescriptionError;

/// An open library.
pub(crate) struct Library(NonNull<c_void>);

impl Library {
    /// Opens the library at `path`, whose code runs as it loads.
    ///
    /// # Errors
    ///
    /// What the system says of a library that does not load here, as one built for another processor or system.
    pub(crate) fn open(path: &Path) -> Result<Self, DescriptionError> {
        system::open(path)
            .map(Self)
            .map_err(|said| DescriptionError::NotOpened {
                library: path.to_path_buf(),
                said,
            })
    }

    /// Where the library has the function or the variable it exports as `name`, where it exports one.
    pub(crate) fn symbol(&self, name: &CStr) -> Option<NonNull<c_void>> {
        system::symbol(self.0, name)
    }
}

#[cfg(unix)]
mod system {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::NonNull;

    /// Every symbol the library needs is looked up as it loads, the same number on macOS and Linux.
    const RTLD_NOW: c_int = 2;

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    pub(super) fn open(path: &Path) -> Result<NonNull<c_void>, String> {
        let path = CString::new(path.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
        // SAFETY: the path is nul-terminated. What the library runs as it loads is the plugin's, which the user builds.
        NonNull::new(unsafe { dlopen(path.as_ptr(), RTLD_NOW) }).ok_or_else(|| {
            // SAFETY: this thread's `dlopen` just failed, so the text is null or its own, there until the next call.
            unsafe {
                let said = dlerror();
                if said.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(said).to_string_lossy().into_owned()
                }
            }
        })
    }

    pub(super) fn symbol(library: NonNull<c_void>, name: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: the library is open, as it is never closed, and the name nul-terminated.
        NonNull::new(unsafe { dlsym(library.as_ptr(), name.as_ptr()) })
    }
}

#[cfg(windows)]
mod system {
    use std::ffi::{CStr, c_char, c_void};
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::NonNull;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(path: *const u16) -> *mut c_void;
        fn GetProcAddress(library: *mut c_void, name: *const c_char) -> *mut c_void;
    }

    pub(super) fn open(path: &Path) -> Result<NonNull<c_void>, String> {
        let path: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the path is nul-terminated. What the library runs as it loads is the plugin's, which the user builds.
        NonNull::new(unsafe { LoadLibraryW(path.as_ptr()) })
            .ok_or_else(|| io::Error::last_os_error().to_string())
    }

    pub(super) fn symbol(library: NonNull<c_void>, name: &CStr) -> Option<NonNull<c_void>> {
        // SAFETY: the library is open, as it is never closed, and the name nul-terminated.
        NonNull::new(unsafe { GetProcAddress(library.as_ptr(), name.as_ptr()) })
    }
}
