//! The plugin's editor in the glue's window: the glue gives its host's view, an `NSView` on macOS and a window on
//! Windows, and the editor opens in it as it does in a VST3 host. The editor sizes itself: it asks the glue, which asks
//! its host. Its edits reach the host through the callbacks the glue gave with `plugframe_set_edits`, by the
//! parameter's index; the host bypass's is the plugin's parameter count, and the glue edits its format's own bypass.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr::{self, NonNull};
use std::rc::Rc;
#[cfg(any(target_os = "macos", test))]
use std::sync::Arc;

#[cfg(any(target_os = "macos", test))]
use plugframe::Parameters;
use plugframe::{HostEdits, MousePhase, OpenEditor, ParentWindow, panics};

use super::plugin::{PfEdits, PfPlugin};

/// A size in logical pixels.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfSize {
    /// The width.
    pub width: f64,
    /// The height.
    pub height: f64,
}

/// What the glue does for an open editor, each called with `context`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PfEditorHost {
    /// What each function is called with.
    pub context: *mut c_void,
    /// Asks the host for the size; whether it took it.
    pub resize: extern "C" fn(context: *mut c_void, size: PfSize) -> bool,
    /// Offers the host the mouse on the control of the parameter at `index`, the host bypass's being the plugin's
    /// parameter count: `phase` is one of `PF_MOUSE_*`, `secondary` with the secondary button; whether the host took it.
    pub mouse: extern "C" fn(context: *mut c_void, index: u32, phase: u32, secondary: bool) -> bool,
}

/// A press.
const PF_MOUSE_PRESS: u32 = 0;
/// A move since a press the host took.
const PF_MOUSE_DRAG: u32 = 1;
/// The release of a press the host took.
const PF_MOUSE_RELEASE: u32 = 2;

// The C header asserts the same layouts, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfSize>() == 16 && offset_of!(PfSize, height) == 8);
const _: () = assert!(
    size_of::<PfEditorHost>() == 24
        && offset_of!(PfEditorHost, resize) == 8
        && offset_of!(PfEditorHost, mouse) == 16
);

/// An open editor's window, as the glue holds it; the editor stays with the instance.
pub struct PfEditor {
    pub(crate) _open: Box<dyn OpenEditor>,
}

/// Whether the plugin has an editor, which it makes the first time; on the host's main thread.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_has_editor(plugin: *const PfPlugin) -> bool {
    panics::caught(false, || {
        // SAFETY: the caller passes a live instance.
        unsafe { &*plugin }.with_editor(|_| ()).is_some()
    })
}

/// The size the plugin's editor opens at, and as it opens the size it has or asks the glue for; zero for a plugin
/// without one.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_editor_size(plugin: *const PfPlugin) -> PfSize {
    let none = PfSize {
        width: 0.0,
        height: 0.0,
    };
    panics::caught(none, || {
        // SAFETY: the caller passes a live instance.
        let Some((width, height)) = unsafe { &*plugin }.editor_size() else {
            return none;
        };
        PfSize { width, height }
    })
}

/// Opens the plugin's editor in the host's view `parent`; it reaches the glue's host through `host`. The editor, for the
/// glue to close with `plugframe_editor_close`, or null for a plugin without one or one that did not open.
///
/// # Safety
///
/// Called on the main thread. `plugin` is a live instance from `plugframe_new` that outlives the editor; `parent` is an
/// `NSView` on macOS, an `HWND` on Windows, that outlives the editor; `host` may be called, on the window's thread,
/// until the editor is closed.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_editor_open(
    plugin: *const PfPlugin,
    parent: *mut c_void,
    host: PfEditorHost,
) -> *mut PfEditor {
    panics::caught(ptr::null_mut(), || {
        let Some(parent) = NonNull::new(parent) else {
            return ptr::null_mut();
        };
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        let host = Rc::new(GlueHost {
            edits: Rc::clone(&plugin.edits),
            editor: Some(host),
            opening: Rc::clone(&plugin.opening),
        });
        let context = plugin.glued().editor_context(host);
        // SAFETY: the caller passes the host's view, alive until it closes the editor, on the main thread.
        let parent = unsafe { ParentWindow::new(parent) };
        let opened = plugin.with_editor(|editor| {
            plugin.opening.set(Some(editor.size()));
            let opened = editor.open(parent, None, context);
            plugin.opening.set(None);
            opened
        });
        match opened {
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
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_editor_close(editor: *mut PfEditor) {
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
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_host_connected(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        let host = Rc::new(GlueHost {
            edits: Rc::clone(&plugin.edits),
            editor: None,
            opening: Rc::default(),
        });
        plugin.glued().host_context(host);
    });
}

/// On the host's main thread: tells the host the edits the plugin made through its `ParameterEdits` since the last call,
/// through the callbacks `plugframe_set_edits` gave, as the editor's are, with or without an editor open. Until those
/// are given, the edits wait.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`, which the callbacks do not free.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_take_edits(plugin: *const PfPlugin) {
    panics::caught((), || {
        // SAFETY: the caller passes a live instance.
        let plugin = unsafe { &*plugin };
        if plugin.edits.get().is_none() {
            return;
        }
        plugin.glued().take_edits(&GlueHost {
            edits: Rc::clone(&plugin.edits),
            editor: None,
            opening: Rc::default(),
        });
    });
}

/// Takes the edits the plugin made through its `ParameterEdits` from `plugin`, then tells each to the host `host`
/// makes, of the instance's parameters, while `alive` says the instance lives: the instance is not reached after the
/// edits are taken, so that a call of the host's that frees it, as an AU listener disposing of the unit, frees nothing
/// in use, and the edits after are not told.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new` as the call begins.
#[cfg(any(target_os = "macos", test))]
pub(crate) unsafe fn tell_gathered<H: HostEdits>(
    plugin: *const PfPlugin,
    host: impl FnOnce(Arc<Parameters>) -> H,
    mut alive: impl FnMut() -> bool,
) {
    let gathered = Gathered::default();
    let parameters = {
        // SAFETY: the caller passes a live instance, which nothing frees before the edits are taken.
        let glued = unsafe { &*plugin }.glued();
        glued.take_edits(&gathered);
        Arc::clone(glued.parameters())
    };
    let host = host(parameters);
    for edit in gathered.0.into_inner() {
        if !alive() {
            return;
        }
        match edit {
            Gather::Begin(index) => host.begin(index),
            Gather::Perform(index, normalized) => host.perform(index, normalized),
            Gather::End(index) => host.end(index),
        }
    }
}

/// One of the plugin's edits, by the parameter's index.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy)]
enum Gather {
    Begin(usize),
    Perform(usize, f64),
    End(usize),
}

/// The plugin's edits, gathered in order to be told after.
#[cfg(any(target_os = "macos", test))]
#[derive(Default)]
struct Gathered(std::cell::RefCell<Vec<Gather>>);

#[cfg(any(target_os = "macos", test))]
impl HostEdits for Gathered {
    fn begin(&self, index: usize) {
        self.0.borrow_mut().push(Gather::Begin(index));
    }

    fn perform(&self, index: usize, normalized: f64) {
        self.0.borrow_mut().push(Gather::Perform(index, normalized));
    }

    fn end(&self, index: usize) {
        self.0.borrow_mut().push(Gather::End(index));
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
}

/// What the glue's host does for the instance: its edits, while the instance lives, and, for an open editor, its
/// resizing.
struct GlueHost {
    edits: Rc<Cell<Option<PfEdits>>>,
    editor: Option<PfEditorHost>,
    /// The instance's size of its editor while it opens (`PfPlugin::opening`).
    opening: Rc<Cell<Option<(f64, f64)>>>,
}

impl HostEdits for GlueHost {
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

    fn resize(&self, width: f64, height: f64) -> bool {
        let Some(editor) = self.editor else {
            return false;
        };
        // While the editor opens, the host may ask the glue's view for its size within the request, which the AAX glue's
        // view takes from the instance then: the size asked for while the host answers, kept if it takes it.
        let before = self.opening.get();
        if before.is_some() {
            self.opening.set(Some((width, height)));
        }
        let resized = (editor.resize)(editor.context, PfSize { width, height });
        if !resized {
            self.opening.set(before);
        }
        resized
    }

    fn request_analysis(&self) {
        if let Some(edits) = self.edits.get()
            && let Some(request) = edits.request_analysis
        {
            request(edits.context);
        }
    }

    fn mouse(&self, index: usize, phase: MousePhase, secondary: bool) -> bool {
        let Some(editor) = self.editor else {
            return false;
        };
        let phase = match phase {
            MousePhase::Press => PF_MOUSE_PRESS,
            MousePhase::Drag => PF_MOUSE_DRAG,
            MousePhase::Release => PF_MOUSE_RELEASE,
        };
        (editor.mouse)(editor.context, index as u32, phase, secondary)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use plugframe::{
        Editor, EditorContext, Param, Parameter, ParameterEdits, Parameters, Plugin, PluginError,
        Range, Setup,
    };

    use super::*;
    use crate::abi::plugin::tests::Passing;
    use crate::abi::plugin::{PF_KIND_EFFECT, new, plugframe_free, plugframe_set_edits};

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
        /// The handle the test plugin was given for its edits outside the editor.
        static HANDLE: RefCell<Option<ParameterEdits>> = const { RefCell::new(None) };
        /// What reached the glue's callbacks: each edit's kind and parameter.
        static EDITS: RefCell<Vec<(&'static str, u32)>> = const { RefCell::new(Vec::new()) };
        /// The editor's size the instance gave within the glue's resize; none before it is asked.
        static ASKED: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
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

    extern "C" fn request_analysis(_context: *mut c_void) {
        EDITS.with(|edits| edits.borrow_mut().push(("analysis", 0)));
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
    fn edits_and_a_request_for_analysis_outside_the_editor_reach_the_host_as_the_editor_s_do() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Connected>(c"test".as_ptr(), PF_KIND_EFFECT);
            plugframe_set_edits(
                plugin,
                PfEdits {
                    context: ptr::null_mut(),
                    begin,
                    perform,
                    end,
                    request_analysis: Some(request_analysis),
                },
            );
            plugframe_host_connected(plugin);
            CONTEXT.with(|kept| {
                let kept = kept.borrow();
                let context = kept
                    .as_ref()
                    .expect("the glue gave the plugin its context outside the editor");
                context.edit(GAIN, -6.0);
                assert_eq!(context.value(GAIN), -6.0);
                context.request_analysis();
            });
            plugframe_free(plugin);
        }
        // A context the plugin kept past its instance reaches nothing.
        CONTEXT.with(|kept| {
            if let Some(context) = kept.borrow_mut().take() {
                context.edit(GAIN, 3.0);
                context.request_analysis();
            }
        });
        EDITS.with(|edits| {
            assert_eq!(
                *edits.borrow(),
                [("begin", 0), ("perform", 0), ("end", 0), ("analysis", 0)]
            );
        });
    }

    /// An editor that asks the host for a size of its own as it opens, as a view on macOS does as it takes the screen's
    /// scale, and draws nothing.
    struct Asking;

    impl Editor for Asking {
        fn size(&self) -> (f64, f64) {
            (300.0, 200.0)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            context.request_resize(600.0, 400.0);
            CONTEXT.with(|kept| *kept.borrow_mut() = Some(context));
            Ok(Box::new(Shown))
        }
    }

    struct Shown;

    impl OpenEditor for Shown {
        fn set_size(&self, _width: f64, _height: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn set_scale(&self, _scale: f64) -> Result<(), PluginError> {
            Ok(())
        }

        fn show(&self) -> Result<(), PluginError> {
            Ok(())
        }

        fn hide(&self) -> Result<(), PluginError> {
            Ok(())
        }
    }

    /// A plugin with the editor `Asking`.
    struct Resizing;

    impl Plugin for Resizing {
        const NAME: &'static str = "Resizing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Passing;

        fn new() -> Self {
            Resizing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Asking))
        }
    }

    /// Asks the instance in `context` for its editor's size within the request, as the AAX glue's view may be asked
    /// for its size as it resizes, keeping it in `ASKED`, and takes the size.
    extern "C" fn resize_asking_back(context: *mut c_void, _size: PfSize) -> bool {
        // SAFETY: the test passes its live instance as the context.
        let size = unsafe { plugframe_editor_size(context.cast()) };
        ASKED.set(Some((size.width, size.height)));
        true
    }

    /// Takes a press of the secondary button on the first parameter's control, as the AAX glue's host may, and nothing
    /// else.
    extern "C" fn take_secondary_presses(
        _context: *mut c_void,
        index: u32,
        phase: u32,
        secondary: bool,
    ) -> bool {
        index == 0 && phase == PF_MOUSE_PRESS && secondary
    }

    #[test]
    fn an_open_editor_reaches_the_glue_s_host_which_may_ask_for_its_size_as_it_resizes() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below, after its editor is closed, and
        // the editor takes any parent.
        unsafe {
            let plugin = new::<Resizing>(c"test".as_ptr(), PF_KIND_EFFECT);
            let host = PfEditorHost {
                context: plugin.cast(),
                resize: resize_asking_back,
                mouse: take_secondary_presses,
            };
            let parent = NonNull::<c_void>::dangling().as_ptr();
            let editor = plugframe_editor_open(plugin, parent, host);
            assert!(!editor.is_null());
            let context = CONTEXT.take().expect("the editor opened with its context");
            assert!(!context.offer_mouse(GAIN, MousePhase::Press, false));
            assert!(context.offer_mouse(GAIN, MousePhase::Press, true));
            assert!(!context.offer_mouse(GAIN, MousePhase::Release, true));
            drop(context);
            plugframe_editor_close(editor);
            plugframe_free(plugin);
        }
        assert_eq!(
            ASKED.get(),
            Some((600.0, 400.0)),
            "the size asked for, not the one before"
        );
    }

    struct Remote;

    impl Plugin for Remote {
        const NAME: &'static str = "Remote";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Passing;

        fn new() -> Self {
            Remote
        }

        fn set_parameter_edits(&self, edits: ParameterEdits) {
            HANDLE.with(|kept| *kept.borrow_mut() = Some(edits));
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    #[test]
    fn the_plugin_s_edits_wait_for_the_glue_s_callbacks_and_then_reach_them() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before.
        unsafe {
            let plugin = new::<Remote>(c"test".as_ptr(), PF_KIND_EFFECT);
            let edits = HANDLE.with(|kept| kept.borrow().clone());
            edits
                .expect("the instance gave the plugin its parameter edits")
                .edit(0usize, 0.5);
            plugframe_take_edits(plugin);
            plugframe_set_edits(
                plugin,
                PfEdits {
                    context: ptr::null_mut(),
                    begin,
                    perform,
                    end,
                    request_analysis: None,
                },
            );
            EDITS.with(|edits| assert!(edits.borrow().is_empty(), "not before a call"));
            plugframe_take_edits(plugin);
            plugframe_take_edits(plugin);
            plugframe_free(plugin);
        }
        EDITS.with(|edits| {
            assert_eq!(*edits.borrow(), [("begin", 0), ("perform", 0), ("end", 0)]);
        });
    }

    /// A host that frees the instance as it is told a begin, as an AU listener may dispose of the unit.
    struct Freeing {
        /// The instance, null once freed.
        plugin: Rc<Cell<*mut PfPlugin>>,
        told: Rc<RefCell<Vec<&'static str>>>,
    }

    impl HostEdits for Freeing {
        fn begin(&self, _index: usize) {
            self.told.borrow_mut().push("begin");
            // SAFETY: the instance is live until this frees it, once.
            unsafe { plugframe_free(self.plugin.replace(ptr::null_mut())) };
        }

        fn perform(&self, _index: usize, _normalized: f64) {
            self.told.borrow_mut().push("perform");
        }

        fn end(&self, _index: usize) {
            self.told.borrow_mut().push("end");
        }

        fn resize(&self, _width: f64, _height: f64) -> bool {
            false
        }
    }

    #[test]
    fn a_host_that_frees_the_instance_amid_the_edits_is_told_no_more() {
        let told = Rc::new(RefCell::new(Vec::new()));
        // SAFETY: the format is a nul-terminated string; the host frees the instance, which nothing uses after.
        unsafe {
            let plugin = new::<Remote>(c"test".as_ptr(), PF_KIND_EFFECT);
            let edits = HANDLE.with(|kept| kept.borrow().clone());
            edits
                .expect("the instance gave the plugin its parameter edits")
                .edit(0usize, 0.5);
            let live = Rc::new(Cell::new(plugin));
            tell_gathered(
                plugin,
                |_parameters| Freeing {
                    plugin: Rc::clone(&live),
                    told: Rc::clone(&told),
                },
                || !live.get().is_null(),
            );
        }
        assert_eq!(*told.borrow(), ["begin"]);
    }
}
