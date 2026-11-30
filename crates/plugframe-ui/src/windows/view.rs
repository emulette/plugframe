//! The editor's window on Windows, from the window's handle, for what baseview does not give: whether it can be seen,
//! and the keyboard while a field is typed in.
//!
//! baseview takes every key sent to its window and passes none on, so a host's shortcuts (the space bar) reach it only
//! while one of its own windows has the keyboard focus. The editor's window takes the focus when a field of the editor
//! starts being typed in, and gives it back to the host's window it is in when the typing ends, unless the user has
//! moved it elsewhere already.

use std::ffi::c_void;
use std::num::NonZeroIsize;
use std::ptr::NonNull;

use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, SetThreadDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetParent, IsIconic, IsWindowVisible,
};

/// The host's window, as the window library takes a parent.
pub(crate) struct ParentView(pub(crate) NonNull<c_void>);

impl HasWindowHandle for ParentView {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let hwnd = NonZeroIsize::new(self.0.as_ptr() as isize).ok_or(HandleError::Unavailable)?;
        let raw = RawWindowHandle::Win32(Win32WindowHandle::new(hwnd));
        // SAFETY: whoever gives the window keeps it alive while the editor's is attached to it.
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

/// The window of `window`; `None` when it has no Win32 window now.
pub(super) fn hwnd(window: &impl HasWindowHandle) -> Option<HWND> {
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return None;
    };
    Some(HWND(handle.hwnd.get() as *mut c_void))
}

/// Runs `run` with the thread in the DPI awareness of `hwnd`, so that the positions and sizes it gives and takes are
/// in that window's pixels: baseview makes the editor's window aware of each monitor's DPI where it can, which the
/// host's thread may not be.
pub(super) fn in_dpi_of<R>(hwnd: HWND, run: impl FnOnce() -> R) -> R {
    // SAFETY: the window's awareness is a valid context to set, and the thread's is set back before returning.
    let previous = unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(hwnd)) };
    let result = run();
    // SAFETY: as above.
    unsafe { SetThreadDpiAwarenessContext(previous) };
    result
}

/// Whether the window of `window` can be seen now: shown, in a host window that is not minimised.
pub(crate) fn window_shows(window: &impl HasWindowHandle) -> bool {
    hwnd(window).is_some_and(|hwnd| {
        // SAFETY: `hwnd` is the editor's window, alive while `window` is.
        unsafe {
            IsWindowVisible(hwnd).as_bool() && !IsIconic(GetAncestor(hwnd, GA_ROOT)).as_bool()
        }
    })
}

/// Gives the window of `window` the keyboard as a field of the editor starts being typed in, and gives it back to the
/// host's window it is in as the typing ends, if it still has it.
pub(crate) fn set_typing(window: &impl HasWindowHandle, typing: bool) {
    let Some(hwnd) = hwnd(window) else {
        return;
    };
    // SAFETY: `hwnd` is the editor's window, alive while `window` is, and its parent the host's window it is in.
    unsafe {
        if typing {
            let _ = SetFocus(Some(hwnd));
        } else if GetFocus() == hwnd
            && let Ok(parent) = GetParent(hwnd)
        {
            let _ = SetFocus(Some(parent));
        }
    }
}
