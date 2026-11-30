//! The plugin's editor in the glue's window: the glue gives its host's view, an `NSView` on macOS and a window on
//! Windows, and the editor opens in it as it does in a VST3 host. The editor sizes itself: it asks the glue, which asks
//! its host. Its edits reach the host through the callbacks the glue gave with `plugframe_set_edits`, by the
//! parameter's index; the host bypass's is the plugin's parameter count, and the glue edits its format's own bypass.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::{self, NonNull};
use std::rc::Rc;

use plugframe::{HostEdits, OpenEditor, ParentWindow, panics};

use super::plugin::{PfEdits, PfPlugin};

/// A size in logical pixels.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfSize {
    pub width: f64,
    pub height: f64,
}

/// How the editor asks the glue for a new size: `resize` is called with `context` and the size, and returns whether
/// the host took it.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfResizer {
    pub context: *mut c_void,
    pub resize: extern "C" fn(context: *mut c_void, size: PfSize) -> bool,
}

// The C header asserts the same layouts, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfSize>() == 16 && offset_of!(PfSize, height) == 8);
const _: () = assert!(size_of::<PfResizer>() == 16 && offset_of!(PfResizer, resize) == 8);

/// An open editor's window, as the glue holds it; the editor stays with the instance.
pub struct PfEditor {
    _open: Box<dyn OpenEditor>,
}

/// The size the plugin's editor opens at; zero for a plugin without one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_editor_size(plugin: *const PfPlugin) -> PfSize {
    let none = PfSize {
        width: 0.0,
        height: 0.0,
    };
    panics::caught(none, || {
        // SAFETY: the caller passes a live instance.
        let Some((width, height)) = unsafe { &*plugin }.with_editor(|editor| editor.size()) else {
            return none;
        };
        PfSize { width, height }
    })
}

/// Opens the plugin's editor in the host's view `parent`; it asks for new sizes through `resizer`. The editor, for the
/// glue to close with `plugframe_editor_close`, or null for a plugin without one or one that did not open.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new` that outlives the editor; `parent` is an `NSView` on macOS, an
/// `HWND` on Windows, that outlives the editor; `resizer` may be called, on the window's thread, until the editor is
/// closed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_editor_open(
    plugin: *const PfPlugin,
    parent: *mut c_void,
    resizer: PfResizer,
) -> *mut PfEditor {
    panics::caught(ptr::null_mut(), || {
        let Some(parent) = NonNull::new(parent) else {
            return ptr::null_mut();
        };
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        let host = Rc::new(GlueHost {
            edits: plugin.edits.get(),
            resizer,
        });
        let context = plugin.glued().editor_context(host);
        match plugin.with_editor(|editor| editor.open(ParentWindow(parent), None, context)) {
            Some(Ok(open)) => Box::into_raw(Box::new(PfEditor { _open: open })),
            Some(Err(error)) => {
                log::error!("{error}");
                ptr::null_mut()
            }
            None => ptr::null_mut(),
        }
    })
}

/// Closes an editor.
///
/// # Safety
///
/// `editor` comes from `plugframe_editor_open`, and nothing uses it after this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_editor_close(editor: *mut PfEditor) {
    panics::caught((), || {
        if !editor.is_null() {
            // SAFETY: the caller hands back the box `plugframe_editor_open` made, once; dropping it closes the editor.
            drop(unsafe { Box::from_raw(editor) });
        }
    });
}

/// What the glue's host does for the open editor.
struct GlueHost {
    edits: Option<PfEdits>,
    resizer: PfResizer,
}

impl HostEdits for GlueHost {
    fn begin(&self, index: usize) {
        if let Some(edits) = self.edits {
            (edits.begin)(edits.context, index as u32);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(edits) = self.edits {
            (edits.perform)(edits.context, index as u32, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(edits) = self.edits {
            (edits.end)(edits.context, index as u32);
        }
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        (self.resizer.resize)(self.resizer.context, PfSize { width, height })
    }
}
