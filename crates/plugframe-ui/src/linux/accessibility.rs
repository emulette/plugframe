//! What screen readers see of the editor's window, over AT-SPI on the desktop's D-Bus. AccessKit's adapter connects on
//! a thread of its own, and asks for the tree only while the desktop says a reader is on.

use accesskit::{ActionHandler, ActivationHandler, DeactivationHandler, Rect, TreeUpdate};
use raw_window_handle::HasWindowHandle;
use x11rb::protocol::xproto::Window;

use super::x11;

/// A reader went: the tree stays built, and is given to no one.
struct Deactivation;

impl DeactivationHandler for Deactivation {
    fn deactivate_accessibility(&mut self) {}
}

pub(crate) struct Adapter {
    adapter: accesskit_unix::Adapter,
    window: Window,
}

impl Adapter {
    /// The accessibility of `window`; none for a window without an X11 ID.
    pub(crate) fn new(
        window: &impl HasWindowHandle,
        activation: impl 'static + ActivationHandler + Send,
        actions: impl 'static + ActionHandler + Send,
    ) -> Option<Self> {
        Some(Self {
            window: x11::id(window)?,
            adapter: accesskit_unix::Adapter::new(activation, actions, Deactivation),
        })
    }

    pub(crate) fn update(&mut self, update: TreeUpdate) {
        // A reader that works the screen by its coordinates finds the widgets by the window's.
        if let Some(rect) = x11::current().and_then(|display| display.rect(self.window)) {
            let bounds = Rect::new(
                f64::from(rect.min.x),
                f64::from(rect.min.y),
                f64::from(rect.max.x),
                f64::from(rect.max.y),
            );
            self.adapter.set_root_window_bounds(bounds, bounds);
        }
        self.adapter.update_if_active(|| update);
    }

    pub(crate) fn focus(&mut self, focused: bool) {
        self.adapter.update_window_focus_state(focused);
    }
}
