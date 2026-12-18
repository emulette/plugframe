//! The editor's accessibility on macOS: AccessKit's adapter, copied in `accesskit`, answers the accessibility methods
//! of the editor's view from egui's tree.

use accesskit::{ActionHandler, ActivationHandler, TreeUpdate};
use raw_window_handle::HasWindowHandle;

use super::accesskit::ViewAdapter;
use super::view;

/// The adapter of one window's view.
pub(crate) struct Adapter(ViewAdapter);

impl Adapter {
    /// The adapter of the view of `window`, which answers from now on; `None` if the window has no view, or its view
    /// answers on its own. On the main thread, where AppKit calls the handlers.
    pub(crate) fn new(
        window: &impl HasWindowHandle,
        activation: impl 'static + ActivationHandler,
        actions: impl 'static + ActionHandler + Send,
    ) -> Option<Self> {
        view::with_view(window, |view| {
            // SAFETY: the copy is written for the older objc2, whose `NSView` is the same Objective-C class; the view
            // lives while the window does, and the adapter retains it.
            let view = unsafe { &*std::ptr::from_ref(view).cast::<objc2_app_kit_v02::NSView>() };
            ViewAdapter::new(view, activation, actions)
        })
        .flatten()
        .map(Self)
    }

    /// Gives the reader `update`, if it asked for the tree.
    pub(crate) fn update(&mut self, update: TreeUpdate) {
        if let Some(events) = self.0.update_if_active(|| update) {
            events.raise();
        }
    }

    /// Tells the reader whether the view has the keyboard.
    pub(crate) fn focus(&mut self, focused: bool) {
        if let Some(events) = self.0.update_view_focus_state(focused) {
            events.raise();
        }
    }
}
