//! The editor's accessibility on Windows: AccessKit's adapter answers UI Automation for the editor's window from egui's
//! tree, taking the window's `WM_GETOBJECT` in a procedure it puts before the window's.

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use accesskit_windows::{HWND, SubclassingAdapter};
use raw_window_handle::HasWindowHandle;
use windows::Win32::UI::WindowsAndMessaging::IsWindowVisible;

use super::view;

/// The adapter of one window.
pub(crate) struct Adapter(SubclassingAdapter);

impl Adapter {
    /// The adapter of `window`, which answers from now on; `None` if the window has no handle or shows already, as
    /// UI Automation may have found it without an adapter then. On the window's thread, where Windows calls the
    /// activation handler; it may call the action handler on another.
    pub(crate) fn new(
        window: &impl HasWindowHandle,
        activation: impl 'static + ActivationHandler,
        actions: impl 'static + ActionHandler + Send,
    ) -> Option<Self> {
        let hwnd = view::hwnd(window)?;
        // SAFETY: `hwnd` is the window's handle, alive while it is.
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return None;
        }
        Some(Self(SubclassingAdapter::new(
            HWND(hwnd.0),
            activation,
            actions,
        )))
    }

    /// Gives the reader `update`, if it asked for the tree.
    pub(crate) fn update(&mut self, update: TreeUpdate) {
        if let Some(events) = self.0.update_if_active(|| update) {
            events.raise();
        }
    }

    /// The adapter follows the window's keyboard focus from its messages.
    pub(crate) fn focus(&mut self, _focused: bool) {}
}
