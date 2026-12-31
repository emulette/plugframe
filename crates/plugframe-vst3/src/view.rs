//! The editor view: the host's view, an `NSView` on macOS, an `HWND` on Windows and an X11 window on Linux, gets the plugin's editor. The
//! editor sizes itself: the view starts at the editor's size, and when the editor asks for another, the view asks the
//! host's frame to resize, and the host answers with `onSize`. The editor's edits go to the host through its handler.
//!
//! The host gives sizes in its own units: points on macOS, which are the editor's logical pixels, and physical pixels
//! on Windows and Linux. A host there that follows the screen's DPI tells the view its scale with `setContentScaleFactor`;
//! the view passes it to the editor, which draws at it, and gives the host its size in pixels at that scale.
//!
//! On Linux the editor's windows take their input on threads of their own, and the host's run loop has the UI thread
//! hand it to the editor: from the frame the host gives the view, as the SDK has it, or from its contexts or its
//! component handler.

use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::Ordering;

use plugframe::wrapper::{KeptEditor, OpenedEditor};
use plugframe::{AuxDirection, HostEdits, ParentWindow, Preset, TransportRequest, panics};
#[cfg(not(target_os = "macos"))]
use vst3::Steinberg::IPlugViewContentScaleSupport;
#[cfg(not(target_os = "macos"))]
use vst3::Steinberg::IPlugViewContentScaleSupport_::ScaleFactor;
#[cfg(not(target_os = "macos"))]
use vst3::Steinberg::IPlugViewContentScaleSupportTrait;
#[cfg(target_os = "linux")]
use vst3::Steinberg::Linux::IRunLoop;
use vst3::Steinberg::Vst::{
    IComponentHandler3, IComponentHandler3Trait, IContextMenuTrait, IParameterFinder,
    IParameterFinderTrait, ParamID,
};
#[cfg(windows)]
use vst3::Steinberg::kPlatformTypeHWND;
#[cfg(target_os = "macos")]
use vst3::Steinberg::kPlatformTypeNSView;
#[cfg(target_os = "linux")]
use vst3::Steinberg::kPlatformTypeX11EmbedWindowID;
use vst3::Steinberg::{
    FIDString, IPlugFrame, IPlugFrameTrait, IPlugView, IPlugViewTrait, TBool, ViewRect, char16,
    int16, kInternalError, kInvalidArgument, kResultFalse, kResultOk, kResultTrue, tresult,
};
use vst3::{Class, ComPtr, ComRef, ComWrapper};

use crate::Vst3Plugin;
use crate::component::Shared;
#[cfg(target_os = "linux")]
use crate::run_loop::{Calls, Timer};

/// The kind of view the editor opens in.
#[cfg(target_os = "macos")]
const PLATFORM_TYPE: FIDString = kPlatformTypeNSView;
#[cfg(windows)]
const PLATFORM_TYPE: FIDString = kPlatformTypeHWND;
#[cfg(target_os = "linux")]
const PLATFORM_TYPE: FIDString = kPlatformTypeX11EmbedWindowID;

/// The view's size in the host's units.
#[derive(Clone, Copy, PartialEq)]
struct Size {
    width: u32,
    height: u32,
}

impl Size {
    /// `width` by `height` logical pixels in the host's units at `scale`.
    fn from_logical(width: f64, height: f64, scale: Option<f64>) -> Self {
        let scale = scale.unwrap_or(1.0);
        Self {
            width: (width * scale).round() as u32,
            height: (height * scale).round() as u32,
        }
    }

    /// The rectangle of this size at the origin.
    fn rect(self) -> ViewRect {
        let mut rect = ViewRect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        self.reach_from(&mut rect);
        rect
    }

    /// Sets `rect`'s right and bottom so that it is this size from its left and top, as far as `i32` reaches.
    fn reach_from(self, rect: &mut ViewRect) {
        let length = |length: u32| i32::try_from(length).unwrap_or(i32::MAX);
        rect.right = rect.left.saturating_add(length(self.width));
        rect.bottom = rect.top.saturating_add(length(self.height));
    }

    /// The size of the host's `rect`, the most a `u32` holds where its sides are as far apart as `i32` reaches, and
    /// nothing where they are the wrong way round.
    fn from_rect(rect: &ViewRect) -> Self {
        let length =
            |from: i32, to: i32| u32::try_from(i64::from(to) - i64::from(from)).unwrap_or(0);
        Self {
            width: length(rect.left, rect.right),
            height: length(rect.top, rect.bottom),
        }
    }

    /// The editor's size in logical pixels, for this size in the host's units at `scale`.
    fn logical(self, scale: Option<f64>) -> (f64, f64) {
        let scale = scale.unwrap_or(1.0);
        (
            f64::from(self.width) / scale,
            f64::from(self.height) / scale,
        )
    }
}

/// What the view and its editor's requests share.
struct Frame {
    /// The size the host has, or is asked for.
    size: Cell<Size>,
    /// The scale the host gave, which it measures sizes at; none until it gives one, as hosts on macOS never do.
    scale: Cell<Option<f64>>,
    frame: RefCell<Option<ComPtr<IPlugFrame>>>,
    /// The view as the host holds it, without a reference of its own, to name it in resize requests.
    view: Cell<*mut IPlugView>,
}

pub(crate) struct View<P: Vst3Plugin> {
    editor: Rc<KeptEditor>,
    shared: Arc<Shared<P>>,
    frame: Rc<Frame>,
    open: Open,
    /// What has the open editor take what came to its windows.
    #[cfg(target_os = "linux")]
    calls: RefCell<Option<Calls>>,
    /// The run loop of the host's contexts or handler, for a host whose frame gives none.
    #[cfg(target_os = "linux")]
    run_loop: Option<ComPtr<IRunLoop>>,
    /// What tells the host the plugin's notices while no timer of its contexts' or its handler's run loop does.
    #[cfg(target_os = "linux")]
    notices: RefCell<Option<Timer>>,
}

/// The open editor, shared with the call that has it take its events, within which the host may close it.
type Open = Rc<RefCell<Option<Rc<OpenedEditor>>>>;

impl<P: Vst3Plugin> Class for View<P> {
    #[cfg(target_os = "macos")]
    type Interfaces = (IPlugView, IParameterFinder);
    #[cfg(not(target_os = "macos"))]
    type Interfaces = (IPlugView, IParameterFinder, IPlugViewContentScaleSupport);
}

impl<P: Vst3Plugin> View<P> {
    /// A view of `editor`, editing the instance in `shared`, with one reference, for the host.
    pub(crate) fn create(
        editor: Rc<KeptEditor>,
        shared: Arc<Shared<P>>,
        #[cfg(target_os = "linux")] run_loop: Option<ComPtr<IRunLoop>>,
    ) -> *mut IPlugView {
        let (width, height) = editor.size();
        let view = ComWrapper::new(View {
            editor,
            shared,
            frame: Rc::new(Frame {
                size: Cell::new(Size::from_logical(width, height, None)),
                scale: Cell::new(None),
                frame: RefCell::new(None),
                view: Cell::new(std::ptr::null_mut()),
            }),
            open: Rc::default(),
            #[cfg(target_os = "linux")]
            calls: RefCell::new(None),
            #[cfg(target_os = "linux")]
            run_loop,
            #[cfg(target_os = "linux")]
            notices: RefCell::new(None),
        });
        let pointer = view
            .to_com_ptr::<IPlugView>()
            .expect("the class implements the interface it is cast to")
            .into_raw();
        view.frame.view.set(pointer);
        pointer
    }
}

impl<P: Vst3Plugin> View<P> {
    /// The run loop the host gives by the view's frame.
    #[cfg(target_os = "linux")]
    fn frame_run_loop(&self) -> Option<ComPtr<IRunLoop>> {
        self.frame.frame.borrow().as_ref()?.cast()
    }

    /// The run loop's calls that have the open editor take what came to its windows.
    #[cfg(target_os = "linux")]
    fn calls(&self) -> Option<Calls> {
        let run_loop = self.frame_run_loop().or_else(|| self.run_loop.clone())?;
        let open = Rc::clone(&self.open);
        Calls::start(
            run_loop,
            Box::new(move || {
                let open = open.borrow().clone();
                if let Some(open) = open {
                    open.take_events();
                }
            }),
        )
    }

    /// `kResultTrue` if the open editor took the key the host is handling, and `kResultFalse` otherwise.
    fn took_key(&self) -> tresult {
        if self
            .open
            .borrow()
            .as_ref()
            .is_some_and(|open| open.take_key())
        {
            kResultTrue
        } else {
            kResultFalse
        }
    }
}

impl<P: Vst3Plugin> IPlugViewTrait for View<P> {
    unsafe fn isPlatformTypeSupported(&self, platform_type: FIDString) -> tresult {
        panics::caught(kInternalError, || {
            if is_platform_type(platform_type) {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn attached(&self, parent: *mut c_void, platform_type: FIDString) -> tresult {
        panics::caught(kInternalError, || {
            let Some(parent) = NonNull::new(parent) else {
                return kInvalidArgument;
            };
            if !is_platform_type(platform_type) {
                return kResultFalse;
            }
            #[cfg(target_os = "linux")]
            let Some(calls) = self.calls() else {
                log::error!(
                    "the host gave no run loop that takes a descriptor: the editor does not open"
                );
                return kResultFalse;
            };
            let host = Rc::new(ViewHost {
                shared: Arc::clone(&self.shared),
                frame: Rc::clone(&self.frame),
                #[cfg(target_os = "linux")]
                asking: Arc::new(calls.asking()),
            });
            let context = self.shared.instance.editor_context(host);
            let scale = self.frame.scale.get();
            // SAFETY: the host's view of the platform type checked above, alive until it calls `removed`, which closes
            // the editor first, on the main thread, where the host attaches it.
            let parent = unsafe { ParentWindow::new(parent) };
            match self.editor.open(parent, scale, context) {
                Ok(open) => {
                    *self.open.borrow_mut() = Some(Rc::new(open));
                    #[cfg(target_os = "linux")]
                    let _before = self.calls.replace(Some(calls));
                    kResultOk
                }
                Err(error) => {
                    log::error!("{error}");
                    kResultFalse
                }
            }
        })
    }

    unsafe fn removed(&self) -> tresult {
        panics::caught(kInternalError, || {
            drop(self.open.take());
            #[cfg(target_os = "linux")]
            drop(self.calls.take());
            kResultOk
        })
    }

    unsafe fn onWheel(&self, _distance: f32) -> tresult {
        panics::caught(kInternalError, || kResultFalse)
    }

    /// Whether the editor took the key: while it takes the keys, as while a field of it is typed in, or this one, so
    /// that the host does not take it as its own shortcut too, as REAPER takes Esc to close the plug-in's window. REAPER
    /// sends a key the editor took no further, not to the editor's view either, so the editor takes it from here.
    unsafe fn onKeyDown(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        panics::caught(kInternalError, || self.took_key())
    }

    unsafe fn onKeyUp(&self, _key: char16, _key_code: int16, _modifiers: int16) -> tresult {
        panics::caught(kInternalError, || self.took_key())
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable rectangle or null.
            let Some(size) = (unsafe { size.as_mut() }) else {
                return kInvalidArgument;
            };
            *size = self.frame.size.get().rect();
            kResultOk
        })
    }

    unsafe fn onSize(&self, new_size: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid rectangle or null.
            let Some(new_size) = (unsafe { new_size.as_ref() }) else {
                return kInvalidArgument;
            };
            let size = Size::from_rect(new_size);
            self.frame.size.set(size);
            if let Some(open) = self.open.borrow().as_ref() {
                let (width, height) = size.logical(self.frame.scale.get());
                if open.set_size(width, height).is_err() {
                    return kResultFalse;
                }
            }
            kResultOk
        })
    }

    unsafe fn onFocus(&self, _state: TBool) -> tresult {
        panics::caught(kInternalError, || kResultOk)
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid frame or null.
            *self.frame.frame.borrow_mut() =
                unsafe { ComRef::from_raw(frame) }.map(|frame| frame.to_com_ptr());
            #[cfg(target_os = "linux")]
            {
                // The handler may come after the frame, and its run loop's timer with it.
                let tick = |shared: &Arc<Shared<P>>| {
                    if !shared.ticks.load(Ordering::Relaxed) {
                        shared.tell_notices();
                    }
                };
                let timer = self
                    .frame_run_loop()
                    .filter(|_| !self.shared.ticks.load(Ordering::Relaxed))
                    .and_then(|run_loop| self.shared.notices_timer(run_loop, tick));
                let _before = self.notices.replace(timer);
            }
            kResultOk
        })
    }

    /// Whether the host may resize the editor by its window's edges; an editor without limits sets its own size and
    /// asks the host for it.
    unsafe fn canResize(&self) -> tresult {
        panics::caught(kInternalError, || {
            if self.editor.resize_limits().is_some() {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    /// Brings the size the host proposes within the editor's limits.
    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid rectangle or null.
            let Some(rect) = (unsafe { rect.as_mut() }) else {
                return kInvalidArgument;
            };
            let Some(limits) = self.editor.resize_limits() else {
                return kResultOk;
            };
            let scale = self.frame.scale.get();
            let (width, height) = Size::from_rect(rect).logical(scale);
            let (width, height) = limits.constrain(width, height);
            let size = Size::from_logical(width, height, scale);
            size.reach_from(rect);
            kResultOk
        })
    }
}

impl<P: Vst3Plugin> IParameterFinderTrait for View<P> {
    /// The parameter whose control the open editor has at the place, in the host's units from the view's top left corner.
    unsafe fn findParameter(&self, x: i32, y: i32, id: *mut ParamID) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a writable id or null.
            let Some(id) = (unsafe { id.as_mut() }) else {
                return kInvalidArgument;
            };
            let scale = self.frame.scale.get().unwrap_or(1.0);
            let (x, y) = (f64::from(x) / scale, f64::from(y) / scale);
            let found = self
                .open
                .borrow()
                .as_ref()
                .and_then(|open| open.parameter_at(x, y))
                .and_then(|index| self.shared.id(index));
            let Some(found) = found else {
                return kResultFalse;
            };
            *id = found;
            kResultOk
        })
    }
}

#[cfg(not(target_os = "macos"))]
impl<P: Vst3Plugin> IPlugViewContentScaleSupportTrait for View<P> {
    /// Takes the host's scale: the editor keeps its logical size, now so many pixels more or fewer, which the open
    /// editor draws at and the host is asked for.
    unsafe fn setContentScaleFactor(&self, factor: ScaleFactor) -> tresult {
        panics::caught(kInternalError, || {
            let factor = f64::from(factor);
            if !factor.is_finite() || factor <= 0.0 {
                return kInvalidArgument;
            }
            let frame = &self.frame;
            let (width, height) = frame.size.get().logical(frame.scale.get());
            frame.scale.set(Some(factor));
            let size = Size::from_logical(width, height, Some(factor));
            frame.size.set(size);
            // Before the editor opens, it opens at the scale; the host asks for the size then.
            if let Some(open) = self.open.borrow().as_ref() {
                if open.set_scale(factor).is_err() {
                    return kResultFalse;
                }
                if let Some(host_frame) = frame.frame.borrow().as_ref() {
                    let mut rect = size.rect();
                    // SAFETY: this view is alive while the host calls it, and `rect` outlives the call.
                    unsafe { host_frame.resizeView(frame.view.get(), &mut rect) };
                }
            }
            kResultOk
        })
    }
}

/// Whether `platform_type` names the kind of view the editor opens in.
fn is_platform_type(platform_type: FIDString) -> bool {
    if platform_type.is_null() {
        return false;
    }
    // SAFETY: the host passes a nul-terminated string, checked not null above, as is the SDK constant.
    unsafe { CStr::from_ptr(platform_type) == CStr::from_ptr(PLATFORM_TYPE) }
}

/// What the host does for the open editor: its handler takes the edits, its frame the resize requests.
struct ViewHost<P: Vst3Plugin> {
    shared: Arc<Shared<P>>,
    frame: Rc<Frame>,
    /// Asks for the UI thread, to take what came to the editor's windows.
    #[cfg(target_os = "linux")]
    asking: Arc<dyn Fn() + Send + Sync>,
}

impl<P: Vst3Plugin> HostEdits for ViewHost<P> {
    fn begin(&self, index: usize) {
        self.shared.begin_edit(index);
    }

    fn perform(&self, index: usize, normalized: f64) {
        self.shared.perform_edit(index, normalized);
    }

    fn end(&self, index: usize) {
        self.shared.end_edit(index);
    }

    fn start_group(&self) {
        self.shared.start_group();
    }

    fn finish_group(&self) {
        self.shared.finish_group();
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        let frame = &self.frame;
        let Some(host_frame) = frame.frame.borrow().clone() else {
            return false;
        };
        let size = Size::from_logical(width, height, frame.scale.get());
        // The host may ask the view for its size while resizing.
        let previous = frame.size.replace(size);
        let mut rect = size.rect();
        // SAFETY: the view is alive while its editor is open, and `rect` outlives the call.
        if unsafe { host_frame.resizeView(frame.view.get(), &mut rect) } == kResultOk {
            return true;
        }
        frame.size.set(previous);
        false
    }

    fn preset_applied(&self, preset: &Preset) {
        self.shared.preset_applied(preset);
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        self.shared.request_transport(request)
    }

    fn open_editor(&self) -> bool {
        self.shared.open_editor()
    }

    fn activate_sidechain(&self, on: bool) -> bool {
        self.shared.activate_sidechain(on)
    }

    fn activate_aux(&self, direction: AuxDirection, index: usize, on: bool) -> bool {
        self.shared.activate_aux(direction, index, on)
    }

    #[cfg(target_os = "linux")]
    fn event_wake(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        let asking = Arc::clone(&self.asking);
        Some(Box::new(move || asking()))
    }

    /// The menu the host fills with its own items for the parameter, as for its automation, with none of the plugin's.
    fn open_menu(&self, index: usize, x: f64, y: f64) -> bool {
        let Some(id) = self.shared.id(index) else {
            return false;
        };
        let Some(handler) = self
            .shared
            .handler()
            .and_then(|handler| handler.cast::<IComponentHandler3>())
        else {
            return false;
        };
        // SAFETY: the host's handler is alive while it is held and is called on the UI thread, the view is alive while
        // its editor is open, and `id` outlives the call.
        let menu = unsafe { handler.createContextMenu(self.frame.view.get(), &id) };
        // SAFETY: the host gives a menu with a reference for the caller, or null.
        let Some(menu) = (unsafe { ComPtr::from_raw(menu) }) else {
            return false;
        };
        let scale = self.frame.scale.get().unwrap_or(1.0);
        let units = |logical: f64| (logical * scale).round() as i32;
        // SAFETY: the menu is alive while it is held, which it is until the call returns.
        unsafe { menu.popup(units(x), units(y)) == kResultOk }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::Ordering;
    use std::sync::{Mutex, OnceLock};

    use plugframe::{
        AuxBus, Editor, EditorContext, HostNotifier, Layout, OpenEditor, Parameter, Parameters,
        Plugin, PluginError, Range, Setup,
    };

    use vst3::Steinberg::Vst::{
        BusDirection, IComponentHandler, IComponentHandler2, IComponentHandler2Trait,
        IComponentHandlerBusActivation, IComponentHandlerBusActivationTrait,
        IComponentHandlerTrait, IComponentTrait, IContextMenu, IContextMenuItem,
        IContextMenuTarget, IEditControllerTrait, MediaType, ParamValue, ViewType,
    };
    use vst3::Steinberg::int32;

    use super::*;
    use crate::component::{Component, Handler};
    use crate::stream::tests::Passing;
    use crate::transport_control::{
        ITransportControl, ITransportControlTrait, PLAYBACK_START, PLAYBACK_STOP,
    };

    const LIST: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.5),
        Parameter::new("mute", "Mute", Range::Toggle, 0.0),
    ];

    /// A plugin whose editor has the control of its second parameter from 100 logical pixels to the right on, that of a
    /// parameter it does not have from 200 on, and none before. Its call on the main thread keeps the context.
    struct Controlled(OnceLock<HostNotifier>);

    impl Plugin for Controlled {
        const NAME: &'static str = "Controlled";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LIST;
        const REQUESTS_TRANSPORT: bool = true;
        const SIDECHAIN: bool = true;
        const AUX_INPUTS: &'static [AuxBus] = &[AuxBus::new("Return", Layout::Stereo)];
        const AUX_OUTPUTS: &'static [AuxBus] = &[AuxBus::new("Send", Layout::Stereo)];
        type Processor = Passing;

        fn new() -> Self {
            Controlled(OnceLock::new())
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.0.set(notifier);
        }

        fn on_main_thread(&self, context: &EditorContext) {
            CONTEXT.set(Some(context.clone()));
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Controls))
        }
    }

    impl Vst3Plugin for Controlled {
        const CLASS_ID: [u32; 4] = [17, 18, 19, 20];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    thread_local! {
        /// The context the editor opened with, or the plugin's call on the main thread gave.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
        /// How often the editor took its events.
        static TOOK_EVENTS: Cell<usize> = const { Cell::new(0) };
    }

    /// An editor that keeps its context in `CONTEXT` and draws nothing.
    pub(crate) struct Controls;

    impl Editor for Controls {
        fn size(&self) -> (f64, f64) {
            (300.0, 200.0)
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, PluginError> {
            CONTEXT.set(Some(context));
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

        fn parameter_at(&self, x: f64, _y: f64) -> Option<usize> {
            match x {
                200.0.. => Some(9),
                100.0.. => Some(1),
                _ => None,
            }
        }

        fn take_events(&self) {
            TOOK_EVENTS.set(TOOK_EVENTS.get() + 1);
        }
    }

    /// A view of `editor` of `component`, with a run loop on Linux, as a host's context gives it.
    fn view_of(editor: Rc<KeptEditor>, component: &Component<Controlled>) -> *mut IPlugView {
        View::create(
            editor,
            Arc::clone(&component.shared),
            #[cfg(target_os = "linux")]
            Some(crate::run_loop::tests::Looping::given().1),
        )
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_editor_takes_its_events_as_it_asks_and_opens_only_with_a_run_loop() {
        let component = Component::<Controlled>::new();
        let (looping, run_loop) = crate::run_loop::tests::Looping::given();
        let parent = NonNull::<c_void>::dangling().as_ptr();
        let attach = |run_loop| {
            let editor = Rc::new(KeptEditor::new(Box::new(Controls)));
            let view = View::create(editor, Arc::clone(&component.shared), run_loop);
            // SAFETY: `create` gives the view with one reference, which this takes.
            let view = unsafe { ComPtr::from_raw(view) }.expect("the view is made");
            // SAFETY: the editor ignores its parent, which only needs to be a pointer, and the view is alive.
            let attached = unsafe { view.attached(parent, PLATFORM_TYPE) };
            (view, attached)
        };
        assert_eq!(attach(None).1, kResultFalse);

        let (view, attached) = attach(Some(run_loop));
        assert_eq!(attached, kResultOk);
        let context = CONTEXT.take().expect("the editor opened with its context");
        let wake = context.event_wake().expect("a Linux host is asked to call");
        TOOK_EVENTS.set(0);
        wake();
        assert_eq!((looping.answer(), TOOK_EVENTS.get()), (1, 1));
        // SAFETY: the view is alive.
        assert_eq!(unsafe { view.removed() }, kResultOk);
        wake();
        assert_eq!((looping.answer(), TOOK_EVENTS.get()), (0, 1));
    }

    #[test]
    fn a_host_finds_the_parameter_at_a_place_in_its_own_units() {
        let component = Component::<Controlled>::new();
        let editor = Rc::new(KeptEditor::new(Box::new(Controls)));
        // SAFETY: `create` gives the view with one reference, which this takes.
        let view =
            unsafe { ComPtr::from_raw(view_of(editor, &component)) }.expect("the view is made");
        let finder = view
            .cast::<IParameterFinder>()
            .expect("the view implements the interface");
        let find = |x| {
            let mut id = 0;
            // SAFETY: the view is alive, and `id` outlives the call.
            let result = unsafe { finder.findParameter(x, 0, &mut id) };
            (result == kResultOk).then_some(id)
        };
        assert_eq!(find(150), None, "the editor is not open");
        // SAFETY: the editor ignores its parent, which only needs to be a pointer, and the view is alive.
        let attached =
            unsafe { view.attached(NonNull::<c_void>::dangling().as_ptr(), PLATFORM_TYPE) };
        assert_eq!(attached, kResultOk);
        assert_eq!(find(50), None);
        assert_eq!(find(150), Some(LIST[1].numeric_id()));
        assert_eq!(find(250), None);
        #[cfg(not(target_os = "macos"))]
        {
            let scaled = view
                .cast::<IPlugViewContentScaleSupport>()
                .expect("the view implements the interface");
            // SAFETY: the view is alive.
            assert_eq!(unsafe { scaled.setContentScaleFactor(2.0) }, kResultOk);
            assert_eq!(find(150), None);
            assert_eq!(find(250), Some(LIST[1].numeric_id()));
        }
        // SAFETY: the view is alive.
        assert_eq!(unsafe { view.removed() }, kResultOk);
    }

    /// The parameter and the place of the menu a host opened.
    type Opened = Arc<Mutex<Option<(ParamID, i32, i32)>>>;

    /// A host's component handler that has a menu for the first parameter alone.
    struct Menus(Opened);

    impl Class for Menus {
        type Interfaces = (IComponentHandler, IComponentHandler3);
    }

    impl IComponentHandlerTrait for Menus {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl IComponentHandler3Trait for Menus {
        unsafe fn createContextMenu(
            &self,
            view: *mut IPlugView,
            id: *const ParamID,
        ) -> *mut IContextMenu {
            assert!(!view.is_null());
            // SAFETY: the view gives an id that outlives the call.
            let id = unsafe { *id };
            if id != LIST[0].numeric_id() {
                return std::ptr::null_mut();
            }
            ComWrapper::new(Menu {
                id,
                opened: Arc::clone(&self.0),
            })
            .to_com_ptr::<IContextMenu>()
            .expect("the class implements the interface it is cast to")
            .into_raw()
        }
    }

    struct Menu {
        id: ParamID,
        opened: Opened,
    }

    impl Class for Menu {
        type Interfaces = (IContextMenu,);
    }

    impl IContextMenuTrait for Menu {
        unsafe fn getItemCount(&self) -> int32 {
            0
        }

        unsafe fn getItem(
            &self,
            _index: int32,
            _item: *mut IContextMenuItem,
            _target: *mut *mut IContextMenuTarget,
        ) -> tresult {
            kResultFalse
        }

        unsafe fn addItem(
            &self,
            _item: *const IContextMenuItem,
            _target: *mut IContextMenuTarget,
        ) -> tresult {
            kResultFalse
        }

        unsafe fn removeItem(
            &self,
            _item: *const IContextMenuItem,
            _target: *mut IContextMenuTarget,
        ) -> tresult {
            kResultFalse
        }

        unsafe fn popup(&self, x: i32, y: i32) -> tresult {
            *self.opened.lock().expect("no test thread panicked") = Some((self.id, x, y));
            kResultOk
        }
    }

    #[test]
    fn the_editor_opens_the_host_s_menu_of_a_parameter() {
        let component = Component::<Controlled>::new();
        let editor = Rc::new(KeptEditor::new(Box::new(Controls)));
        // SAFETY: `create` gives the view with one reference, which this takes.
        let view =
            unsafe { ComPtr::from_raw(view_of(editor, &component)) }.expect("the view is made");
        // SAFETY: the editor ignores its parent, which only needs to be a pointer, and the view is alive.
        let attached =
            unsafe { view.attached(NonNull::<c_void>::dangling().as_ptr(), PLATFORM_TYPE) };
        assert_eq!(attached, kResultOk);
        let context = CONTEXT.take().expect("the editor opened with its context");
        assert!(
            !context.open_host_menu(0usize, 10.0, 20.0),
            "no handler yet"
        );

        let opened = Opened::default();
        let handler = ComWrapper::new(Menus(Arc::clone(&opened)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        component.shared.set_handler(Some(Handler(handler)));
        assert!(context.open_host_menu(0usize, 10.0, 20.0));
        let last = || opened.lock().expect("no test thread panicked").take();
        assert_eq!(last(), Some((LIST[0].numeric_id(), 10, 20)));
        assert!(
            !context.open_host_menu(1usize, 10.0, 20.0),
            "the host has none"
        );
        assert!(
            !context.open_host_menu(9usize, 10.0, 20.0),
            "no such parameter"
        );
        assert_eq!(last(), None);
        // SAFETY: the view is alive.
        assert_eq!(unsafe { view.removed() }, kResultOk);
    }

    /// A host's component handler that has a transport, noting the actions asked of it, and does not take a stop.
    struct Playing(Arc<Mutex<Vec<int32>>>);

    impl Class for Playing {
        type Interfaces = (IComponentHandler, ITransportControl);
    }

    impl IComponentHandlerTrait for Playing {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl ITransportControlTrait for Playing {
        unsafe fn requestAction(&self, action: int32, position: *mut c_void) -> tresult {
            assert!(position.is_null());
            self.0.lock().expect("no test thread panicked").push(action);
            if action == PLAYBACK_START {
                kResultOk
            } else {
                kResultFalse
            }
        }

        unsafe fn isActionSupported(&self, _action: int32) -> tresult {
            kResultTrue
        }
    }

    #[test]
    fn the_editor_asks_a_host_with_a_transport_to_play_and_stop() {
        let component = Component::<Controlled>::new();
        let editor = Rc::new(KeptEditor::new(Box::new(Controls)));
        // SAFETY: `create` gives the view with one reference, which this takes.
        let view =
            unsafe { ComPtr::from_raw(view_of(editor, &component)) }.expect("the view is made");
        // SAFETY: the editor ignores its parent, which only needs to be a pointer, and the view is alive.
        let attached =
            unsafe { view.attached(NonNull::<c_void>::dangling().as_ptr(), PLATFORM_TYPE) };
        assert_eq!(attached, kResultOk);
        let context = CONTEXT.take().expect("the editor opened with its context");
        let requests = || {
            [TransportRequest::Start, TransportRequest::Stop]
                .map(|request| context.request_transport(request))
        };
        assert_eq!(requests(), [false, false], "no handler yet");

        let menus = ComWrapper::new(Menus(Opened::default()))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        component.shared.set_handler(Some(Handler(menus)));
        assert_eq!(requests(), [false, false], "a host without the interface");

        let asked = Arc::new(Mutex::new(Vec::new()));
        let playing = ComWrapper::new(Playing(Arc::clone(&asked)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        component.shared.set_handler(Some(Handler(playing)));
        assert_eq!(requests(), [true, false]);
        assert_eq!(
            *asked.lock().expect("no test thread panicked"),
            [PLAYBACK_START, PLAYBACK_STOP]
        );
        // SAFETY: the view is alive.
        assert_eq!(unsafe { view.removed() }, kResultOk);
    }

    /// A host's component handler that has groups of edits, noting what is asked of it but the edits.
    struct Asked(Arc<Mutex<Vec<&'static str>>>);

    impl Class for Asked {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }

    impl Asked {
        fn note(&self, asked: &'static str) -> tresult {
            self.0.lock().expect("no test thread panicked").push(asked);
            kResultOk
        }
    }

    impl IComponentHandlerTrait for Asked {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl IComponentHandler2Trait for Asked {
        unsafe fn setDirty(&self, _state: TBool) -> tresult {
            kResultOk
        }

        unsafe fn requestOpenEditor(&self, _name: FIDString) -> tresult {
            kResultFalse
        }

        unsafe fn startGroupEdit(&self) -> tresult {
            self.note("start")
        }

        unsafe fn finishGroupEdit(&self) -> tresult {
            self.note("finish")
        }
    }

    /// A host's component handler that does what it is asked at once, within the call: it turns the component's bus on
    /// or off, and opens its editor in a view, or shows the one open.
    struct Answering {
        component: *const Component<Controlled>,
        view: Rc<RefCell<Option<ComPtr<IPlugView>>>>,
    }

    impl Class for Answering {
        type Interfaces = (
            IComponentHandler,
            IComponentHandler2,
            IComponentHandlerBusActivation,
        );
    }

    impl IComponentHandlerTrait for Answering {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, _flags: int32) -> tresult {
            kResultOk
        }
    }

    impl IComponentHandler2Trait for Answering {
        unsafe fn setDirty(&self, _state: TBool) -> tresult {
            kResultOk
        }

        unsafe fn requestOpenEditor(&self, name: FIDString) -> tresult {
            if self.view.borrow().is_some() {
                return kResultOk;
            }
            // SAFETY: the test keeps the component alive while its handler is called; `createView` gives a reference,
            // which this takes, and the editor ignores its parent, which only needs to be a pointer.
            unsafe {
                assert_eq!(CStr::from_ptr(name), CStr::from_ptr(ViewType::kEditor));
                let view = ComPtr::from_raw((*self.component).createView(name))
                    .expect("the plugin has an editor");
                let attached = view.attached(NonNull::<c_void>::dangling().as_ptr(), PLATFORM_TYPE);
                *self.view.borrow_mut() = Some(view);
                attached
            }
        }

        unsafe fn startGroupEdit(&self) -> tresult {
            kResultOk
        }

        unsafe fn finishGroupEdit(&self) -> tresult {
            kResultOk
        }
    }

    impl IComponentHandlerBusActivationTrait for Answering {
        unsafe fn requestBusActivation(
            &self,
            media_type: MediaType,
            dir: BusDirection,
            index: int32,
            state: TBool,
        ) -> tresult {
            // SAFETY: as above.
            unsafe { (*self.component).activateBus(media_type, dir, index, state) }
        }
    }

    #[test]
    fn a_host_may_turn_a_bus_on_and_open_the_editor_within_the_request() {
        let component = Component::<Controlled>::new();
        #[cfg(target_os = "linux")]
        component.set_run_loop(Some(crate::run_loop::tests::Looping::given().1));
        let shared = &component.shared;
        let without = ComWrapper::new(Menus(Opened::default()))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        shared.set_handler(Some(Handler(without)));
        let notifier = shared.instance.plugin.0.get();
        notifier
            .expect("the plugin is given its notifier as it is made")
            .call_on_main_thread();
        shared.tell_notices();
        let outside = CONTEXT.take().expect("the plugin is called with a context");
        assert!(!outside.request_sidechain(true));
        assert!(!outside.request_aux(AuxDirection::Output, 0, true));
        assert!(!outside.request_open_editor());

        let view = Rc::new(RefCell::new(None));
        let handler = ComWrapper::new(Answering {
            component: &component,
            view: Rc::clone(&view),
        })
        .to_com_ptr::<IComponentHandler>()
        .expect("the class implements the interface it is cast to");
        shared.set_handler(Some(Handler(handler)));
        let turns_each = |context: &EditorContext, on: bool| {
            assert!(context.request_sidechain(on));
            assert!(context.request_aux(AuxDirection::Input, 0, on));
            assert!(context.request_aux(AuxDirection::Output, 0, on));
            let aux = &component.aux;
            let buses = [&component.key.active, &aux.inputs[0], &aux.outputs[0]];
            assert_eq!(buses.map(|bus| bus.load(Ordering::Relaxed)), [on; 3]);
            assert!(context.request_open_editor());
        };
        turns_each(&outside, true);
        let editor = CONTEXT.take().expect("the editor opened with its context");
        turns_each(&editor, false);
        let view: Option<ComPtr<IPlugView>> = view.take();
        // SAFETY: the view is alive.
        let removed = unsafe { view.expect("the host opened the editor").removed() };
        assert_eq!(removed, kResultOk);
        shared.set_handler(None);
    }

    #[test]
    fn the_editor_s_edits_made_together_are_a_group_to_the_host() {
        let component = Component::<Controlled>::new();
        let editor = Rc::new(KeptEditor::new(Box::new(Controls)));
        // SAFETY: `create` gives the view with one reference, which this takes.
        let view =
            unsafe { ComPtr::from_raw(view_of(editor, &component)) }.expect("the view is made");
        // SAFETY: the editor ignores its parent, which only needs to be a pointer, and the view is alive.
        let attached =
            unsafe { view.attached(NonNull::<c_void>::dangling().as_ptr(), PLATFORM_TYPE) };
        assert_eq!(attached, kResultOk);
        let context = CONTEXT.take().expect("the editor opened with its context");
        let asked = Arc::new(Mutex::new(Vec::new()));
        let handler = ComWrapper::new(Asked(Arc::clone(&asked)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        component.shared.set_handler(Some(Handler(handler)));
        let within = context.together(|_| asked.lock().expect("no test thread panicked").clone());
        assert_eq!(within, ["start"]);
        assert_eq!(
            *asked.lock().expect("no test thread panicked"),
            ["start", "finish"]
        );
        // SAFETY: the view is alive.
        assert_eq!(unsafe { view.removed() }, kResultOk);
    }

    #[test]
    fn a_rect_at_the_ends_of_the_range_has_its_size_without_overflowing() {
        let rect = ViewRect {
            left: i32::MIN,
            top: -1,
            right: i32::MAX,
            bottom: -2,
        };
        let size = Size::from_rect(&rect);
        assert_eq!((size.width, size.height), (u32::MAX, 0));
        let mut rect = ViewRect {
            left: i32::MAX - 1,
            top: 10,
            right: 0,
            bottom: 0,
        };
        size.reach_from(&mut rect);
        assert_eq!((rect.right, rect.bottom), (i32::MAX, 10));
        let rect = size.rect();
        assert_eq!((rect.left, rect.right), (0, i32::MAX));
    }
}
