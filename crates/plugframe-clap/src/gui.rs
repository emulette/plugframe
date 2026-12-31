//! The plugin's editor, embedded in the host's window: a Win32 window on Windows, a Cocoa view on macOS, an X11 window
//! on Linux. The editor
//! sizes itself: it starts at its own size, and when it asks for another, the host is asked to resize, and may answer
//! by setting the size. Its edits reach the host as events, and a change to a parameter that changes the latency asks
//! the host to restart the plugin while it is active and its latency changed.
//!
//! Sizes are in the host's units: points on macOS, which are the editor's logical pixels, and physical pixels on
//! Windows and Linux, where the host tells the editor its scale; the editor draws at it and gives the host its size in pixels at
//! that scale.

use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, HostGui,
    PluginGuiImpl, Window as HostWindow,
};
use clack_extensions::params::HostParams;
use clack_plugin::host::HostSharedHandle;
use clack_plugin::plugin::PluginError;
use plugframe::wrapper::{KeptEditor, OpenedEditor};
use plugframe::{HostEdits, Parameters, ParentWindow, ResizeLimits, TransportRequest};

use crate::ClapPlugin;
use crate::edits::{Edits, Queued};
use crate::errors::GuiError;
#[cfg(target_os = "linux")]
use crate::notices::Waking;
use crate::param_hovered::HostParamHovered;
use crate::plugin::MainThread;
use crate::transport_control::HostTransportControl;

/// The kind of window the editor opens in.
#[cfg(target_os = "macos")]
const API: GuiApiType<'static> = GuiApiType::COCOA;
#[cfg(windows)]
const API: GuiApiType<'static> = GuiApiType::WIN32;
#[cfg(target_os = "linux")]
const API: GuiApiType<'static> = GuiApiType::X11;

/// The plugin's editor, made once for the instance, and the window it is open in.
#[derive(Default)]
pub(crate) struct Gui {
    /// Made as the host first asks about the editor.
    editor: Rc<OnceCell<Option<KeptEditor>>>,
    /// Shared with the call that has it take its events, within which the host may close it.
    open: RefCell<Option<Rc<OpenedEditor>>>,
    /// The size the host has, or is asked for, and the scale it gave; shared with the editor's requests.
    sizing: Rc<Sizing>,
}

impl Gui {
    /// Has the open editor take what came to its windows.
    pub(crate) fn take_events(&self) {
        let open = self.open.borrow().clone();
        if let Some(open) = open {
            open.take_events();
        }
    }
}

#[derive(Default)]
struct Sizing {
    size: Cell<(u32, u32)>,
    /// The scale the host gave, which it measures sizes at; none until it gives one, as hosts on macOS never do.
    scale: Cell<Option<f64>>,
}

impl Sizing {
    /// `width` by `height` logical pixels in the host's units.
    fn host_size(&self, width: f64, height: f64) -> (u32, u32) {
        let scale = self.scale.get().unwrap_or(1.0);
        (
            (width * scale).round() as u32,
            (height * scale).round() as u32,
        )
    }

    /// The size in logical pixels.
    fn logical(&self) -> (f64, f64) {
        let scale = self.scale.get().unwrap_or(1.0);
        let (width, height) = self.size.get();
        (f64::from(width) / scale, f64::from(height) / scale)
    }
}

/// A plugframe error as clack's.
fn failed(error: plugframe::PluginError) -> PluginError {
    PluginError::Error(error)
}

fn is_embedded(configuration: &GuiConfiguration) -> bool {
    configuration.api_type == API && !configuration.is_floating
}

/// The editor of `plugin` in `editor`, made if it is not yet.
fn made<'a, P: ClapPlugin>(
    editor: &'a OnceCell<Option<KeptEditor>>,
    plugin: &P,
) -> Option<&'a KeptEditor> {
    editor
        .get_or_init(|| plugin.editor().map(KeptEditor::new))
        .as_ref()
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// The plugin's editor, made as the host first asks about it: a state the host restores before then sets what the
    /// editor opens at, as its zoom.
    fn editor(&self) -> Option<&KeptEditor> {
        made(&self.gui.editor, &*self.shared.instance.plugin)
    }

    /// What says whether the plugin has an editor, which it makes as `editor` does, while the instance lives.
    pub(crate) fn has_editor(&self) -> Box<dyn Fn() -> bool> {
        let editor = Rc::downgrade(&self.gui.editor);
        let plugin = Arc::downgrade(&self.shared.instance.plugin);
        Box::new(move || {
            editor
                .upgrade()
                .zip(plugin.upgrade())
                .is_some_and(|(editor, plugin)| made(&editor, &*plugin).is_some())
        })
    }

    /// The editor's limits for the host's resizing.
    fn resize_limits(&self) -> Option<ResizeLimits> {
        self.editor()?.resize_limits()
    }
}

impl<P: ClapPlugin> PluginGuiImpl for MainThread<'_, P> {
    fn is_api_supported(&self, configuration: GuiConfiguration) -> bool {
        self.editor().is_some() && is_embedded(&configuration)
    }

    fn get_preferred_api(&self) -> Option<GuiConfiguration<'_>> {
        self.editor().is_some().then_some(GuiConfiguration {
            api_type: API,
            is_floating: false,
        })
    }

    fn create(&self, configuration: GuiConfiguration) -> Result<(), PluginError> {
        if !is_embedded(&configuration) {
            return Err(GuiError::OtherWindow.into());
        }
        let (width, height) = self.editor().ok_or(GuiError::NoEditor)?.size();
        let sizing = &self.gui.sizing;
        sizing.size.set(sizing.host_size(width, height));
        Ok(())
    }

    /// Closes the editor's window; the editor stays, for the next window to open as this one was left.
    fn destroy(&self) {
        // No longer borrowed as the window closes, within which the host may call the editor.
        drop(self.gui.open.take());
    }

    /// Takes the host's scale: the editor keeps its logical size, now so many pixels more or fewer, which an open
    /// editor draws at and the host is asked for. A Cocoa view is sized in points and takes no scale.
    fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
        if API.uses_logical_size() || !scale.is_finite() || scale <= 0.0 {
            return Err(GuiError::Scale.into());
        }
        let sizing = &self.gui.sizing;
        let (width, height) = sizing.logical();
        sizing.scale.set(Some(scale));
        let size = sizing.host_size(width, height);
        sizing.size.set(size);
        // Before the editor opens, it opens at the scale; the host asks for the size then.
        if let Some(open) = self.gui.open.borrow().as_ref() {
            open.set_scale(scale).map_err(failed)?;
            if let Some(gui) = self.host.get_extension::<HostGui>() {
                // The editor has the scale also where the host refuses the size.
                let _ = gui.request_resize(&self.host.shared(), size.0, size.1);
            }
        }
        Ok(())
    }

    fn get_size(&self) -> Option<GuiSize> {
        let (width, height) = self.gui.sizing.size.get();
        Some(GuiSize { width, height })
    }

    /// Whether the host may resize the editor by its window's edges; an editor without limits sets its own size and
    /// asks the host for it.
    fn can_resize(&self) -> bool {
        self.resize_limits().is_some()
    }

    fn get_resize_hints(&self) -> Option<GuiResizeHints> {
        let limits = self.resize_limits()?;
        Some(GuiResizeHints {
            can_resize_horizontally: true,
            can_resize_vertically: true,
            strategy: match limits.aspect_ratio() {
                Some((width, height)) => AspectRatioStrategy::Preserve { width, height },
                None => AspectRatioStrategy::Disregard,
            },
        })
    }

    /// The size nearest the host's within the editor's limits.
    fn adjust_size(&self, size: GuiSize) -> Option<GuiSize> {
        let limits = self.resize_limits()?;
        let sizing = &self.gui.sizing;
        let scale = sizing.scale.get().unwrap_or(1.0);
        let (width, height) = limits.constrain(
            f64::from(size.width) / scale,
            f64::from(size.height) / scale,
        );
        let (width, height) = sizing.host_size(width, height);
        Some(GuiSize { width, height })
    }

    fn set_size(&self, size: GuiSize) -> Result<(), PluginError> {
        let sizing = &self.gui.sizing;
        sizing.size.set((size.width, size.height));
        if let Some(open) = self.gui.open.borrow().as_ref() {
            let (width, height) = sizing.logical();
            open.set_size(width, height).map_err(failed)?;
        }
        Ok(())
    }

    fn set_parent(&self, parent: HostWindow) -> Result<(), PluginError> {
        if parent.api_type() != API {
            return Err(GuiError::OtherWindow.into());
        }
        // An X11 window's ID, which is as large as a pointer, comes as one too.
        let parent = NonNull::new(parent.as_generic_ptr()).ok_or(GuiError::OtherWindow)?;
        let host = Rc::new(GuiHost {
            parameters: Arc::clone(&self.shared.instance.parameters),
            edits: Arc::clone(&self.shared.edits),
            gui: self.host.get_extension::<HostGui>(),
            params: self.params,
            transport: self.host.get_extension(),
            hovered: self.host.get_extension(),
            lives: Rc::downgrade(&self.lives),
            // SAFETY: the host outlives this main-thread part, which `lives` goes with, and `GuiHost` reaches it only
            // while `lives` does.
            host: unsafe { self.host.shared().with_arbitrary_lifetime() },
            sizing: Rc::clone(&self.gui.sizing),
            #[cfg(target_os = "linux")]
            waking: Arc::clone(&self.shared.waking),
        });
        let context = self.shared.instance.editor_context(host);
        let scale = self.gui.sizing.scale.get();
        let editor = self.editor().ok_or(GuiError::NoEditor)?;
        // SAFETY: the host's window of the API it was asked for, which it keeps until it destroys the editor, closing
        // it, on the main thread, where the host sets the parent.
        let parent = unsafe { ParentWindow::new(parent) };
        let open = editor.open(parent, scale, context).map_err(failed)?;
        *self.gui.open.borrow_mut() = Some(Rc::new(open));
        Ok(())
    }

    /// Only a floating editor stays above another window; this one is embedded.
    fn set_transient(&self, _window: HostWindow) -> Result<(), PluginError> {
        Err(GuiError::OtherWindow.into())
    }

    fn show(&self) -> Result<(), PluginError> {
        if let Some(open) = self.gui.open.borrow().as_ref() {
            open.show().map_err(failed)?;
        }
        Ok(())
    }

    fn hide(&self) -> Result<(), PluginError> {
        if let Some(open) = self.gui.open.borrow().as_ref() {
            open.hide().map_err(failed)?;
        }
        Ok(())
    }
}

/// What the host does for the open editor, whose context the plugin may keep past the instance, as in a dialog within
/// which the host closes both.
struct GuiHost {
    /// The main-thread part's: gone with it, before the host it names is released.
    lives: Weak<()>,
    parameters: Arc<Parameters>,
    edits: Arc<Edits>,
    gui: Option<HostGui>,
    params: Option<HostParams>,
    transport: Option<HostTransportControl>,
    hovered: Option<HostParamHovered>,
    /// Reached only while `lives` does (`living`).
    host: HostSharedHandle<'static>,
    sizing: Rc<Sizing>,
    #[cfg(target_os = "linux")]
    waking: Arc<Waking>,
}

impl GuiHost {
    /// The host, while the instance lives.
    fn living(&self) -> Option<&HostSharedHandle<'static>> {
        (self.lives.strong_count() > 0).then_some(&self.host)
    }

    /// What queues the editor's edits for the host, while the instance lives.
    fn queued(&self) -> Option<Queued<'_>> {
        self.living().map(|&host| Queued {
            parameters: &self.parameters,
            edits: &self.edits,
            params: self.params,
            host,
        })
    }
}

impl HostEdits for GuiHost {
    fn begin(&self, index: usize) {
        if let Some(queued) = self.queued() {
            queued.begin(index);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(queued) = self.queued() {
            queued.perform(index, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(queued) = self.queued() {
            queued.end(index);
        }
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        let (Some(gui), Some(host)) = (&self.gui, self.living()) else {
            return false;
        };
        let size = self.sizing.host_size(width, height);
        // The host may ask for the size while resizing.
        let previous = self.sizing.size.replace(size);
        if gui.request_resize(host, size.0, size.1).is_ok() {
            return true;
        }
        self.sizing.size.set(previous);
        false
    }

    /// The host asks for the resize hints and the size again.
    fn resize_limits_changed(&self) {
        if let (Some(gui), Some(host)) = (&self.gui, self.living()) {
            gui.resize_hints_changed(host);
        }
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        self.transport
            .zip(self.living())
            .is_some_and(|(transport, host)| transport.request(host, request))
    }

    fn open_editor(&self) -> bool {
        self.gui
            .zip(self.living())
            .is_some_and(|(gui, host)| gui.request_show(host).is_ok())
    }

    fn hovered(&self, index: Option<usize>) {
        if let (Some(hovered), Some(host)) = (&self.hovered, self.living()) {
            let parameter = index.and_then(|index| self.parameters.info(index));
            hovered.update(host, parameter.map(|parameter| parameter.numeric_id()));
        }
    }

    #[cfg(target_os = "linux")]
    fn event_wake(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        let waking = Arc::clone(&self.waking);
        Some(Box::new(move || {
            waking.ask_host();
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use clack_plugin::extensions::Extension;
    use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
    use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_host_gui};
    use clap_sys::host::clap_host;
    use plugframe::{
        Editor, EditorContext, HostNotifier, OpenEditor, Parameter, Parameters, Plugin, Setup,
    };

    use clack_plugin::entry::DefaultPluginFactory;
    use clack_plugin::plugin::PluginMainThread;

    use super::*;
    use crate::param_hovered::tests::{HOVERED, TABLE};
    use crate::testing::{BARE_HOST, Passing, Remote};
    use crate::transport_control::tests::{ASKED, TRANSPORT};

    const NARROW: ResizeLimits = ResizeLimits::new((300.0, 200.0), (1200.0, 800.0)).unwrap();
    const WIDE: ResizeLimits = ResizeLimits::new((450.0, 300.0), (1200.0, 800.0)).unwrap();

    thread_local! {
        /// The limits the editor has now, which the test changes as an editor's frame would.
        static LIMITS: Cell<ResizeLimits> = const { Cell::new(NARROW) };
        /// The context the editor opened with, or the plugin's call on the main thread gave.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
        /// The plugin whose editor the host opens as it is asked to show it.
        static OPENS: Cell<*const MainThread<'static, Resizable>> =
            const { Cell::new(std::ptr::null()) };
        /// How often the host was asked to show an editor.
        static SHOWN: Cell<usize> = const { Cell::new(0) };
        /// How often the host was asked for a call on its main thread.
        static CALLBACKS: Cell<usize> = const { Cell::new(0) };
        /// The plugin whose editor the host sizes as it is asked to resize it.
        static SIZES: Cell<*const MainThread<'static, Resizable>> =
            const { Cell::new(std::ptr::null()) };
        /// Whether the editor took the size the host last gave it within a request.
        static SIZED: Cell<bool> = const { Cell::new(false) };
    }

    /// How often the host was told the resize hints changed.
    static HINTS_CHANGED: AtomicUsize = AtomicUsize::new(0);

    const LOOKAHEAD: [Parameter; 1] = [Parameter::new(
        "lookahead",
        "Lookahead",
        plugframe::Range::Choice(&["Off", "Short", "Also short"]),
        0.0,
    )
    .with_automation(plugframe::Automation::ChangesLatency)];

    extern "C" fn request_restart(_host: *const clap_host) {}

    extern "C" fn request_callback(_host: *const clap_host) {
        CALLBACKS.set(CALLBACKS.get() + 1);
    }

    /// An editor whose limits are `LIMITS`, which keeps its context in `CONTEXT` and draws nothing.
    struct Limited;

    impl Editor for Limited {
        fn size(&self) -> (f64, f64) {
            (300.0, 200.0)
        }

        fn resize_limits(&self) -> Option<ResizeLimits> {
            Some(LIMITS.get())
        }

        fn open(
            &mut self,
            _parent: ParentWindow,
            _scale: Option<f64>,
            context: EditorContext,
        ) -> Result<Box<dyn OpenEditor>, plugframe::PluginError> {
            CONTEXT.set(Some(context.clone()));
            Ok(Box::new(Shown(context)))
        }
    }

    /// It asks the host for its size as it closes.
    struct Shown(EditorContext);

    impl Drop for Shown {
        fn drop(&mut self) {
            self.0.request_resize(300.0, 200.0);
        }
    }

    impl OpenEditor for Shown {
        fn set_size(&self, _width: f64, _height: f64) -> Result<(), plugframe::PluginError> {
            Ok(())
        }

        fn set_scale(&self, _scale: f64) -> Result<(), plugframe::PluginError> {
            Ok(())
        }

        fn show(&self) -> Result<(), plugframe::PluginError> {
            Ok(())
        }

        fn hide(&self) -> Result<(), plugframe::PluginError> {
            Ok(())
        }
    }

    /// It keeps its notifier, and the context of its call on the main thread.
    struct Resizable(OnceLock<HostNotifier>);

    impl Plugin for Resizable {
        const NAME: &'static str = "Resizable";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const REQUESTS_TRANSPORT: bool = true;
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Resizable(OnceLock::new())
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.0.set(notifier);
        }

        fn on_main_thread(&self, context: &EditorContext) {
            CONTEXT.set(Some(context.clone()));
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            if parameters.plain(0usize) >= 1.0 {
                64
            } else {
                0
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            Ok(Passing)
        }

        fn editor(&self) -> Option<Box<dyn Editor>> {
            Some(Box::new(Limited))
        }
    }

    impl ClapPlugin for Resizable {
        const ID: &'static str = "dev.plugframe.test.resizable";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static CStr] = &[];
    }

    extern "C" fn resize_hints_changed(_host: *const clap_host) {
        HINTS_CHANGED.fetch_add(1, Ordering::Relaxed);
    }

    extern "C" fn refused(_host: *const clap_host) -> bool {
        false
    }

    /// Counts the request, and opens the editor of `OPENS` within it.
    extern "C" fn show(_host: *const clap_host) -> bool {
        SHOWN.set(SHOWN.get() + 1);
        // SAFETY: the test clears the pointer before the plugin is gone.
        if let Some(main_thread) = unsafe { OPENS.take().as_ref() } {
            open(main_thread);
        }
        true
    }

    /// Opens the editor of `main_thread`, as a host does.
    fn open(main_thread: &MainThread<'_, Resizable>) {
        let configuration = GuiConfiguration {
            api_type: API,
            is_floating: false,
        };
        assert!(main_thread.create(configuration).is_ok());
        // The editor ignores its parent, which only needs to be a window's pointer.
        let parent = HostWindow::from_generic_ptr(API, NonNull::<c_void>::dangling().as_ptr());
        assert!(main_thread.set_parent(parent).is_ok());
    }

    /// Refuses the request, and sizes the editor of `SIZES` within it.
    extern "C" fn resize_refused(_host: *const clap_host, width: u32, height: u32) -> bool {
        // SAFETY: the test clears the pointer before the plugin is gone.
        if let Some(main_thread) = unsafe { SIZES.take().as_ref() } {
            let size = GuiSize { width, height };
            // As clack catches a panic in a call of the host's.
            SIZED.set(plugframe::panics::caught(false, || {
                main_thread.set_size(size).is_ok()
            }));
        }
        false
    }

    static HOST_GUI: clap_host_gui = clap_host_gui {
        resize_hints_changed: Some(resize_hints_changed),
        request_resize: Some(resize_refused),
        request_show: Some(show),
        request_hide: Some(refused),
        closed: None,
    };

    /// The host's gui, transport control and hovered parameter extensions, and no other.
    ///
    /// # Safety
    ///
    /// `id` is a nul-terminated string, as CLAP gives an extension's id.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        let id = unsafe { CStr::from_ptr(id) };
        if id == CLAP_EXT_GUI {
            std::ptr::from_ref(&HOST_GUI).cast()
        } else if id == HostTransportControl::IDENTIFIERS[0] {
            std::ptr::from_ref(TRANSPORT).cast()
        } else if id == HostParamHovered::IDENTIFIERS[0] {
            std::ptr::from_ref(&TABLE).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        get_extension: Some(extension),
        request_restart: Some(request_restart),
        request_callback: Some(request_callback),
        ..BARE_HOST
    };

    /// Whether the editor gives the host resize hints, and the least size it takes.
    fn hints_and_least_size(main_thread: &MainThread<'_, Resizable>) -> (bool, Option<GuiSize>) {
        let least = main_thread.adjust_size(GuiSize {
            width: 1,
            height: 1,
        });
        (main_thread.get_resize_hints().is_some(), least)
    }

    #[test]
    fn the_host_is_told_the_limits_and_the_control_under_the_pointer_and_is_asked_to_play() {
        with_gui_host::<Resizable, _>(|main_thread| {
            let configuration = GuiConfiguration {
                api_type: API,
                is_floating: false,
            };
            assert!(main_thread.create(configuration).is_ok());
            assert_eq!(
                hints_and_least_size(main_thread),
                (
                    true,
                    Some(GuiSize {
                        width: 300,
                        height: 200
                    })
                )
            );
            // The editor ignores its parent, which only needs to be a window's pointer.
            let parent = HostWindow::from_generic_ptr(API, NonNull::<c_void>::dangling().as_ptr());
            assert!(main_thread.set_parent(parent).is_ok());

            LIMITS.set(WIDE);
            CONTEXT
                .with_borrow(|context| context.as_ref().map(EditorContext::resize_limits_changed));
            assert_eq!(HINTS_CHANGED.load(Ordering::Relaxed), 1);
            CONTEXT.with_borrow(|context| {
                let context = context
                    .as_ref()
                    .expect("the editor opened with its context");
                assert!(context.request_transport(TransportRequest::Start));
                context.hover(Some(0));
                context.hover(None);
            });
            let lookahead = LOOKAHEAD[0].numeric_id();
            assert_eq!(HOVERED.take(), [lookahead, clap_sys::id::CLAP_INVALID_ID]);
            assert_eq!(ASKED.take(), ["continue"]);
            assert_eq!(
                hints_and_least_size(main_thread),
                (
                    true,
                    Some(GuiSize {
                        width: 450,
                        height: 300
                    })
                )
            );
            main_thread.destroy();
        });
    }

    /// Runs `test` with the main thread's part of a new `P` of `HOST`.
    fn with_gui_host<P: ClapPlugin, R>(test: impl FnOnce(&MainThread<'_, P>) -> R) -> R {
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let shared =
            crate::plugin::Clap::<P>::new_shared(unsafe { HostSharedHandle::from_raw(raw) })
                .expect("the test panics");
        // SAFETY: as above.
        let main_thread = crate::plugin::Clap::<P>::new_main_thread(
            unsafe { HostMainThreadHandle::from_raw(raw) },
            &shared,
        )
        .expect("the test panics");
        test(&main_thread)
    }

    #[test]
    fn a_host_is_asked_to_show_the_editor_of_a_plugin_with_one_and_may_open_it_within_the_request()
    {
        with_gui_host::<Remote, _>(|main_thread| {
            let notifier = main_thread.shared.instance.plugin.notifier.get();
            notifier.expect("the test panics").call_on_main_thread();
            main_thread.on_main_thread();
            let context = crate::testing::CONTEXT.take().expect("the test panics");
            assert!(!context.request_open_editor(), "it has no editor");
        });
        assert_eq!(SHOWN.get(), 0);
        let (outside, editor) = with_gui_host::<Resizable, _>(|main_thread| {
            let notifier = main_thread.shared.instance.plugin.0.get();
            notifier.expect("the test panics").call_on_main_thread();
            main_thread.on_main_thread();
            let outside = CONTEXT.take().expect("the test panics");
            OPENS.set(std::ptr::from_ref(main_thread).cast());
            assert!(outside.request_open_editor());
            let editor = CONTEXT.take().expect("the editor opened with its context");
            assert!(editor.request_open_editor());
            assert_eq!(SHOWN.get(), 2);
            main_thread.destroy();
            (outside, editor)
        });
        for context in [outside, editor] {
            assert!(!context.request_open_editor(), "the instance is gone");
            assert!(!context.request_transport(TransportRequest::Start));
            context.hover(Some(0));
        }
        assert_eq!(SHOWN.get(), 2);
        assert!(HOVERED.take().is_empty());
    }

    #[test]
    fn a_host_may_size_the_editor_within_a_request_it_makes_as_it_closes() {
        with_gui_host::<Resizable, _>(|main_thread| {
            open(main_thread);
            SIZES.set(std::ptr::from_ref(main_thread).cast());
            main_thread.destroy();
        });
        assert!(SIZED.get());
    }

    /// A Cocoa view takes no scale.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_scale_the_editor_takes_is_applied_where_the_host_refuses_the_size() {
        with_gui_host::<Resizable, _>(|main_thread| {
            open(main_thread);
            assert!(main_thread.set_scale(1.5).is_ok());
            main_thread.destroy();
        });
    }

    #[test]
    fn an_editor_edit_of_a_latency_parameter_asks_for_the_main_thread_s_call() {
        with_gui_host::<Resizable, _>(|main_thread| {
            main_thread
                .shared
                .instance
                .set_up(plugframe::wrapper::Processing {
                    sample_rate: 48_000.0,
                    max_frames: 64,
                    mode: plugframe::ProcessMode::Realtime,
                });
            open(main_thread);
            let context = CONTEXT.take().expect("the editor opened with its context");
            let before = CALLBACKS.get();
            context.edit(plugframe::Param::new(&LOOKAHEAD, 0), 1usize);
            assert!(CALLBACKS.get() > before);
            main_thread.destroy();
        });
    }
}
