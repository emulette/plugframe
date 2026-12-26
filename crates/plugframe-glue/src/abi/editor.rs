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
use plugframe::wrapper::OpenedEditor;
use plugframe::{HostEdits, MousePhase, ParentWindow, TransportRequest, panics};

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
    /// Offers the host the mouse on the control of the parameters at the `count` indices at `indices`, one or more, the
    /// host bypass's being the plugin's parameter count: `phase` is one of `PF_MOUSE_*`, `secondary` with the secondary
    /// button; whether the host took it.
    pub mouse: extern "C" fn(
        context: *mut c_void,
        indices: *const u32,
        count: u32,
        phase: u32,
        secondary: bool,
    ) -> bool,
    /// The pointer came onto the control of the parameter at `index`, as for `mouse`, or onto none, `PF_NO_PARAMETER`.
    pub hover: extern "C" fn(context: *mut c_void, index: u32),
}

/// No parameter, where one's index is told.
const PF_NO_PARAMETER: u32 = u32::MAX;

/// A press.
const PF_MOUSE_PRESS: u32 = 0;
/// A move since a press the host took.
const PF_MOUSE_DRAG: u32 = 1;
/// The release of a press the host took.
const PF_MOUSE_RELEASE: u32 = 2;

// The C header asserts the same layouts, so that a field changed on one side only stops the build.
const _: () = assert!(size_of::<PfSize>() == 16 && offset_of!(PfSize, height) == 8);
const _: () = assert!(
    size_of::<PfEditorHost>() == 32
        && offset_of!(PfEditorHost, resize) == 8
        && offset_of!(PfEditorHost, mouse) == 16
        && offset_of!(PfEditorHost, hover) == 24
);

/// An open editor's window, as the glue holds it; the editor stays with the instance.
pub struct PfEditor {
    pub(crate) open: OpenedEditor,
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

/// The size the plugin's editor opens at; zero for a plugin without one. Not called while the editor opens.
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
        let Some((width, height)) = unsafe { &*plugin }.with_editor(|editor| editor.size()) else {
            return none;
        };
        PfSize { width, height }
    })
}

/// The least size the plugin's editor takes as it is resized, at its aspect ratio where it keeps one; zero for one
/// without resize limits, which has the size it sets, and for a plugin without an editor. Not called while the editor
/// opens.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new`.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_editor_least_size(plugin: *const PfPlugin) -> PfSize {
    let none = PfSize {
        width: 0.0,
        height: 0.0,
    };
    panics::caught(none, || {
        // SAFETY: the caller passes a live instance.
        let limits = unsafe { &*plugin }.with_editor(|editor| editor.resize_limits());
        let Some(limits) = limits.flatten() else {
            return none;
        };
        let (width, height) = limits.min();
        let (width, height) = limits.constrain(width, height);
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
        });
        let context = plugin.glued().editor_context(host);
        // SAFETY: the caller passes the host's view, alive until it closes the editor, on the main thread.
        let parent = unsafe { ParentWindow::new(parent) };
        match plugin.with_editor(|editor| OpenedEditor::open(&mut **editor, parent, None, context))
        {
            Some(Ok(open)) => Box::into_raw(Box::new(PfEditor { open })),
            Some(Err(error)) => {
                log::error!("{error}");
                ptr::null_mut()
            }
            None => ptr::null_mut(),
        }
    })
}

/// Gives an open editor the scale of the host's view, the pixels in a logical one, as the editor opens and as it changes;
/// the editor keeps its logical size. A scale that is not finite and above 0 is ignored.
///
/// # Safety
///
/// Called on the main thread. `editor` is null or comes from `plugframe_editor_open`, and is not closed.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_editor_set_scale(editor: *mut PfEditor, scale: f64) {
    panics::caught((), || {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        // SAFETY: the caller passes null or an open editor.
        let Some(editor) = (unsafe { editor.as_ref() }) else {
            return;
        };
        if let Err(error) = editor.open.set_scale(scale) {
            log::error!("{error}");
        }
    });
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
        });
    });
}

/// On the host's main thread, after the notices and the edits: calls the plugin's `on_main_thread` where it asked for
/// that since the last call, its context's edits reaching the host through the callbacks `plugframe_set_edits` gave.
/// Until those are given, the call waits. The instance is not reached once the plugin is called, which may have the
/// host free it, as a modal dialog does.
///
/// # Safety
///
/// `plugin` is a live instance from `plugframe_new` as the call begins.
#[cfg_attr(not(plugframe_bundle), unsafe(no_mangle))]
pub(super) unsafe extern "C" fn plugframe_call_main_thread(plugin: *const PfPlugin) {
    panics::caught((), || {
        let call = {
            // SAFETY: the caller passes a live instance, which nothing frees before the call runs.
            let plugin = unsafe { &*plugin };
            if plugin.edits.get().is_none() {
                return;
            }
            plugin.glued().main_thread_call(&|| {
                Rc::new(GlueHost {
                    edits: Rc::clone(&plugin.edits),
                    editor: None,
                })
            })
        };
        if let Some(call) = call {
            call();
        }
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
        self.editor
            .is_some_and(|editor| (editor.resize)(editor.context, PfSize { width, height }))
    }

    fn request_analysis(&self) {
        if let Some(edits) = self.edits.get()
            && let Some(request) = edits.request_analysis
        {
            request(edits.context);
        }
    }

    fn request_render(&self) {
        if let Some(edits) = self.edits.get()
            && let Some(request) = edits.request_render
        {
            request(edits.context);
        }
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        let start = match request {
            TransportRequest::Start => true,
            TransportRequest::Stop => false,
            // One the C ABI has no word for is not taken.
            _ => return false,
        };
        self.edits.get().is_some_and(|edits| {
            edits
                .request_transport
                .is_some_and(|ask| ask(edits.context, start))
        })
    }

    fn mouse(&self, index: usize, phase: MousePhase, secondary: bool) -> bool {
        self.mouse_on_several(&[index], phase, secondary)
    }

    fn mouse_on_several(&self, indices: &[usize], phase: MousePhase, secondary: bool) -> bool {
        let Some(editor) = self.editor else {
            return false;
        };
        let phase = match phase {
            MousePhase::Press => PF_MOUSE_PRESS,
            MousePhase::Drag => PF_MOUSE_DRAG,
            MousePhase::Release => PF_MOUSE_RELEASE,
            // One the C ABI has no number for is not offered.
            _ => return false,
        };
        let indices: Vec<u32> = indices.iter().map(|&index| index as u32).collect();
        (editor.mouse)(
            editor.context,
            indices.as_ptr(),
            indices.len() as u32,
            phase,
            secondary,
        )
    }

    fn hovered(&self, index: Option<usize>) {
        if let Some(editor) = self.editor {
            let index = index.map_or(PF_NO_PARAMETER, |index| index as u32);
            (editor.hover)(editor.context, index);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use plugframe::{
        Editor, EditorContext, HostNotifier, OpenEditor, Param, Parameter, ParameterEdits,
        Parameters, Plugin, PluginError, Range, ResizeLimits, Setup,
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

    type Errand = Box<dyn FnOnce(&EditorContext)>;

    thread_local! {
        /// The context the test plugin was given outside its editor.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
        /// The handle the test plugin was given for its edits outside the editor.
        static HANDLE: RefCell<Option<ParameterEdits>> = const { RefCell::new(None) };
        /// The notifier the test plugin was given.
        static NOTIFIER: RefCell<Option<HostNotifier>> = const { RefCell::new(None) };
        /// What the test plugin does in its call on the main thread, with the context it gets.
        static ERRAND: RefCell<Option<Errand>> = const { RefCell::new(None) };
        /// What reached the glue's callbacks: each edit's kind and parameter.
        static EDITS: RefCell<Vec<(&'static str, u32)>> = const { RefCell::new(Vec::new()) };
        /// The size the editor asked the glue's host for; none before it does.
        static ASKED: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
        /// The parameters of the control the mouse was last offered on.
        static PRESSED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        /// The parameters the glue's host was told the pointer is on.
        static HOVERED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        /// The scales the open editor was given.
        static SCALES: RefCell<Vec<f64>> = const { RefCell::new(Vec::new()) };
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

    extern "C" fn request_render(_context: *mut c_void) {
        EDITS.with(|edits| edits.borrow_mut().push(("render", 0)));
    }

    /// Takes a start and no stop.
    extern "C" fn request_transport(_context: *mut c_void, start: bool) -> bool {
        EDITS.with(|edits| edits.borrow_mut().push(("transport", u32::from(start))));
        start
    }

    struct Connected;

    impl Plugin for Connected {
        const NAME: &'static str = "Connected";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const REQUESTS_TRANSPORT: bool = true;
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
    fn edits_and_requests_outside_the_editor_reach_the_host_as_the_editor_s_do() {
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
                    request_transport: Some(request_transport),
                    request_render: Some(request_render),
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
                context.request_render();
                assert!(context.request_transport(TransportRequest::Start));
                assert!(!context.request_transport(TransportRequest::Stop));
            });
            plugframe_free(plugin);
        }
        // A context the plugin kept past its instance reaches nothing.
        CONTEXT.with(|kept| {
            if let Some(context) = kept.borrow_mut().take() {
                context.edit(GAIN, 3.0);
                context.request_analysis();
                context.request_render();
                assert!(!context.request_transport(TransportRequest::Start));
            }
        });
        EDITS.with(|edits| {
            assert_eq!(
                *edits.borrow(),
                [
                    ("begin", 0),
                    ("perform", 0),
                    ("end", 0),
                    ("analysis", 0),
                    ("render", 0),
                    ("transport", 1),
                    ("transport", 0)
                ]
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

        fn resize_limits(&self) -> Option<ResizeLimits> {
            ResizeLimits::new((200.0, 100.0), (800.0, 600.0))?.with_aspect_ratio(4, 3)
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

        fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
            SCALES.with(|scales| scales.borrow_mut().push(scale));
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

    /// Takes the size, keeping it in `ASKED`.
    extern "C" fn take_size(_context: *mut c_void, size: PfSize) -> bool {
        ASKED.set(Some((size.width, size.height)));
        true
    }

    /// Takes a press of the secondary button on a control of the first parameter's, alone or with others, as the AAX
    /// glue's host may, and nothing else; keeps the parameters in `PRESSED`.
    extern "C" fn take_secondary_presses(
        _context: *mut c_void,
        indices: *const u32,
        count: u32,
        phase: u32,
        secondary: bool,
    ) -> bool {
        // SAFETY: the editor's host passes as many indices.
        let indices = unsafe { std::slice::from_raw_parts(indices, count as usize) };
        PRESSED.set(indices.to_vec());
        indices[0] == 0 && phase == PF_MOUSE_PRESS && secondary
    }

    /// Keeps the parameter the pointer is on in `HOVERED`.
    extern "C" fn hover(_context: *mut c_void, index: u32) {
        HOVERED.with_borrow_mut(|told| told.push(index));
    }

    #[test]
    fn an_editor_reaches_the_glue_s_host_as_it_opens_and_once_open() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below, after its editor is closed, and
        // the editor takes any parent.
        unsafe {
            let plugin = new::<Resizing>(c"test".as_ptr(), PF_KIND_EFFECT);
            let host = PfEditorHost {
                context: ptr::null_mut(),
                resize: take_size,
                mouse: take_secondary_presses,
                hover,
            };
            let parent = NonNull::<c_void>::dangling().as_ptr();
            let editor = plugframe_editor_open(plugin, parent, host);
            assert!(!editor.is_null());
            let context = CONTEXT.take().expect("the editor opened with its context");
            assert!(!context.offer_mouse(GAIN, MousePhase::Press, false));
            assert!(context.offer_mouse(GAIN, MousePhase::Press, true));
            assert!(!context.offer_mouse(GAIN, MousePhase::Release, true));
            assert_eq!(PRESSED.take(), [0]);
            let bypass = PARAMETERS.len();
            assert!(context.offer_mouse_on_several(&[0, bypass], MousePhase::Press, true));
            assert_eq!(PRESSED.take(), [0, bypass as u32]);
            context.hover(Some(0));
            context.hover(None);
            drop(context);
            plugframe_editor_close(editor);
            plugframe_free(plugin);
        }
        assert_eq!(ASKED.get(), Some((600.0, 400.0)));
        assert_eq!(HOVERED.take(), [0, PF_NO_PARAMETER]);
    }

    #[test]
    fn an_editor_s_least_size_is_its_limits_and_none_without_them() {
        // SAFETY: the format is a nul-terminated string; each instance is freed once, after its last use.
        unsafe {
            let limited = new::<Resizing>(c"test".as_ptr(), PF_KIND_EFFECT);
            let size = plugframe_editor_least_size(limited);
            // The least width at the ratio, higher than the least height.
            assert_eq!((size.width, size.height), (200.0, 150.0));
            plugframe_free(limited);
            let none = new::<Connected>(c"test".as_ptr(), PF_KIND_EFFECT);
            assert_eq!(plugframe_editor_least_size(none).width, 0.0);
            plugframe_free(none);
        }
    }

    #[test]
    fn an_open_editor_gets_the_view_s_scale_and_no_scale_that_is_none() {
        // SAFETY: the format is a nul-terminated string; the instance is freed below, after its editor is closed, and
        // the editor takes any parent.
        unsafe {
            let plugin = new::<Resizing>(c"test".as_ptr(), PF_KIND_EFFECT);
            let host = PfEditorHost {
                context: ptr::null_mut(),
                resize: take_size,
                mouse: take_secondary_presses,
                hover,
            };
            let parent = NonNull::<c_void>::dangling().as_ptr();
            let editor = plugframe_editor_open(plugin, parent, host);
            for scale in [1.5, 0.0, -1.0, f64::NAN, f64::INFINITY, 2.0] {
                plugframe_editor_set_scale(editor, scale);
            }
            plugframe_editor_set_scale(ptr::null_mut(), 1.5);
            CONTEXT.take();
            plugframe_editor_close(editor);
            plugframe_free(plugin);
        }
        assert_eq!(SCALES.take(), [1.5, 2.0]);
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

        fn set_host_notifier(&self, notifier: HostNotifier) {
            NOTIFIER.replace(Some(notifier));
        }

        fn on_main_thread(&self, context: &EditorContext) {
            if let Some(errand) = ERRAND.take() {
                errand(context);
            }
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
                    request_transport: None,
                    request_render: None,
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

    #[test]
    fn a_call_on_the_main_thread_waits_for_the_callbacks_and_may_free_the_instance() {
        // SAFETY: the format is a nul-terminated string; the instance is freed within the plugin's call, which nothing
        // uses after.
        unsafe {
            let plugin = new::<Remote>(c"test".as_ptr(), PF_KIND_EFFECT);
            ERRAND.replace(Some(Box::new(move |context| {
                context.edit(GAIN, 0.5);
                plugframe_free(plugin);
                context.edit(GAIN, 1.0);
                CONTEXT.replace(Some(context.clone()));
            })));
            let notifier = NOTIFIER.take();
            notifier
                .expect("the instance gave the plugin its notifier")
                .call_on_main_thread();
            plugframe_call_main_thread(plugin);
            assert!(
                CONTEXT.with_borrow(Option::is_none),
                "not before the callbacks"
            );
            plugframe_set_edits(
                plugin,
                PfEdits {
                    context: ptr::null_mut(),
                    begin,
                    perform,
                    end,
                    request_analysis: None,
                    request_transport: None,
                    request_render: None,
                },
            );
            plugframe_call_main_thread(plugin);
        }
        let context = CONTEXT.take().expect("the plugin was called");
        context.edit(GAIN, 0.0);
        assert_eq!(EDITS.take(), [("begin", 0), ("perform", 0), ("end", 0)]);
    }

    /// The bypass's gestures are told by the unit's property, not as events, so that none reaches the unit here.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_context_kept_from_an_au_s_call_on_the_main_thread_reaches_no_unit_that_is_gone() {
        use crate::au_view::{
            plugframe_au_call_main_thread, plugframe_au_gesture_open, plugframe_au_unit_gone,
        };

        const BYPASS: usize = PARAMETERS.len();
        // SAFETY: the format is a nul-terminated string; the instance is freed below and used only before, and no call
        // reaches the unit, null.
        unsafe {
            let plugin = new::<Remote>(c"test".as_ptr(), PF_KIND_EFFECT);
            ERRAND.replace(Some(Box::new(|context| {
                CONTEXT.replace(Some(context.clone()));
            })));
            let notifier = NOTIFIER.take();
            notifier
                .expect("the instance gave the plugin its notifier")
                .call_on_main_thread();
            plugframe_au_call_main_thread(plugin, ptr::null_mut());
            let context = CONTEXT.take().expect("the plugin was called");
            context.begin(BYPASS);
            assert!(plugframe_au_gesture_open(plugin));
            context.end(BYPASS);
            assert!(!plugframe_au_gesture_open(plugin));
            plugframe_au_unit_gone(plugin);
            context.begin(BYPASS);
            assert!(!plugframe_au_gesture_open(plugin));
            plugframe_free(plugin);
        }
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
