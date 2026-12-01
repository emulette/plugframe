//! The plugin's editor in the glue's window: the glue gives its host's view, an `NSView` on macOS and a window on
//! Windows, and the editor opens in it as it does in a VST3 host. The editor sizes itself: it asks the glue, which asks
//! its host. Its edits reach the host through the callbacks the glue gave with `plugframe_set_edits`, by the
//! parameter's index; the host bypass's is the plugin's parameter count, and the glue edits its format's own bypass.

use std::cell::Cell;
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

/// Gives the plugin its context outside its editor (`Plugin::host_context`), its edits reaching the host through the
/// callbacks `plugframe_set_edits` gave, as the editor's do; on the host's main thread, once those are given.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn plugframe_host_connected(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        let host = Rc::new(InstanceHost {
            edits: Rc::clone(&plugin.edits),
        });
        plugin.glued().host_context(host);
    });
}

/// What the glue's host does for the instance outside its editor: its edits, while the instance lives, and no size to
/// ask for.
struct InstanceHost {
    edits: Rc<Cell<Option<PfEdits>>>,
}

impl HostEdits for InstanceHost {
    fn begin(&self, index: usize) {
        if let Some(edits) = self.edits.get() {
            (edits.begin)(edits.context, index as u32);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(edits) = self.edits.get() {
            (edits.perform)(edits.context, index as u32, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(edits) = self.edits.get() {
            (edits.end)(edits.context, index as u32);
        }
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use plugframe::{
        Block, EditorContext, Param, Parameter, Parameters, Plugin, PluginError, Processor, Range,
        Setup,
    };

    use super::*;
    use crate::abi::plugin::{new, plugframe_free, plugframe_set_edits};

    const PARAMETERS: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];
    const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);

    thread_local! {
        /// The context the test plugin was given outside its editor.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
        /// What reached the glue's callbacks: each edit's kind and parameter.
        static EDITS: RefCell<Vec<(&'static str, u32)>> = const { RefCell::new(Vec::new()) };
    }

    extern "C" fn begin(_context: *mut c_void, index: u32) {
        EDITS.with(|edits| edits.borrow_mut().push(("begin", index)));
    }

    extern "C" fn perform(_context: *mut c_void, index: u32, _normalized: f64) {
        EDITS.with(|edits| edits.borrow_mut().push(("perform", index)));
    }

    extern "C" fn end(_context: *mut c_void, index: u32) {
        EDITS.with(|edits| edits.borrow_mut().push(("end", index)));
    }

    struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    struct Connected;

    impl Plugin for Connected {
        const NAME: &'static str = "Connected";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Passing;

        fn new() -> Self {
            Connected
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn host_context(&self, context: EditorContext) {
            CONTEXT.with(|kept| *kept.borrow_mut() = Some(context));
        }
    }

    #[test]
    fn edits_outside_the_editor_reach_the_host_as_the_editor_s_do() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Connected>(c"test".as_ptr());
            plugframe_set_edits(
                plugin,
                PfEdits {
                    context: ptr::null_mut(),
                    begin,
                    perform,
                    end,
                },
            );
            plugframe_host_connected(plugin);
            CONTEXT.with(|kept| {
                let kept = kept.borrow();
                let context = kept.as_ref().expect(crate::errors::TEST_CONTEXT_GIVEN);
                context.edit(GAIN, -6.0);
                assert_eq!(context.value(GAIN), -6.0);
            });
            plugframe_free(plugin);
        }
        // A context the plugin kept past its instance reaches nothing.
        CONTEXT.with(|kept| {
            if let Some(context) = kept.borrow_mut().take() {
                context.edit(GAIN, 3.0);
            }
        });
        EDITS.with(|edits| {
            assert_eq!(*edits.borrow(), [("begin", 0), ("perform", 0), ("end", 0)]);
        });
    }
}
