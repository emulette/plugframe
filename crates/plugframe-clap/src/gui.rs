//! The plugin's editor, embedded in the host's window: a Win32 window on Windows, a Cocoa view on macOS. The editor
//! sizes itself: it starts at its own size, and when it asks for another, the host is asked to resize, and may answer
//! by setting the size. Its edits reach the host as events, and a change to a parameter that changes the latency asks
//! the host to restart the plugin.
//!
//! Sizes are in the host's units: points on macOS, which are the editor's logical pixels, and physical pixels on
//! Windows, where the host tells the editor its scale; the editor draws at it and gives the host its size in pixels at
//! that scale.

use std::cell::{Cell, RefCell};
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, HostGui,
    PluginGuiImpl, Window as HostWindow,
};
use clack_extensions::params::HostParams;
use clack_plugin::host::HostSharedHandle;
use clack_plugin::plugin::PluginError;
use plugframe::wrapper::Instance;
use plugframe::{Editor, HostEdits, OpenEditor, Parameter, ParentWindow, ResizeLimits};

use crate::ClapPlugin;
use crate::edits::{Edit, Edits};
use crate::errors;
use crate::plugin::MainThread;

/// The kind of window the editor opens in.
#[cfg(target_os = "macos")]
const API: GuiApiType<'static> = GuiApiType::COCOA;
#[cfg(windows)]
const API: GuiApiType<'static> = GuiApiType::WIN32;

/// The plugin's editor, made once for the instance, and the window it is open in.
pub(crate) struct Gui {
    editor: RefCell<Option<Box<dyn Editor>>>,
    open: RefCell<Option<Box<dyn OpenEditor>>>,
    /// The size the host has, or is asked for, and the scale it gave; shared with the editor's requests.
    sizing: Rc<Sizing>,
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

impl Gui {
    pub(crate) fn new(editor: Option<Box<dyn Editor>>) -> Self {
        Self {
            editor: RefCell::new(editor),
            open: RefCell::default(),
            sizing: Rc::default(),
        }
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// The editor's limits for the host's resizing, while the host has created it.
    fn resize_limits(&self) -> Option<ResizeLimits> {
        self.gui.editor.borrow().as_ref()?.resize_limits()
    }
}

impl<P: ClapPlugin> PluginGuiImpl for MainThread<'_, P> {
    fn is_api_supported(&self, configuration: GuiConfiguration) -> bool {
        self.gui.editor.borrow().is_some() && is_embedded(&configuration)
    }

    fn get_preferred_api(&self) -> Option<GuiConfiguration<'_>> {
        self.gui
            .editor
            .borrow()
            .is_some()
            .then_some(GuiConfiguration {
                api_type: API,
                is_floating: false,
            })
    }

    fn create(&self, configuration: GuiConfiguration) -> Result<(), PluginError> {
        if !is_embedded(&configuration) {
            return Err(PluginError::Message(errors::GUI_API));
        }
        let (width, height) = self
            .gui
            .editor
            .borrow()
            .as_ref()
            .ok_or(PluginError::Message(errors::GUI_NONE))?
            .size();
        let sizing = &self.gui.sizing;
        sizing.size.set(sizing.host_size(width, height));
        Ok(())
    }

    /// Closes the editor's window; the editor stays, for the next window to open as this one was left.
    fn destroy(&self) {
        self.gui.open.borrow_mut().take();
    }

    /// Takes the host's scale: the editor keeps its logical size, now so many pixels more or fewer, which an open
    /// editor draws at and the host is asked for. A Cocoa view is sized in points and takes no scale.
    fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
        if API.uses_logical_size() || !scale.is_finite() || scale <= 0.0 {
            return Err(PluginError::Message(errors::GUI_SCALE));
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
                gui.request_resize(&self.host.shared(), size.0, size.1)?;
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
            strategy: match limits.aspect_ratio {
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
            return Err(PluginError::Message(errors::GUI_API));
        }
        let parent =
            NonNull::new(parent.as_generic_ptr()).ok_or(PluginError::Message(errors::GUI_API))?;
        let host = Rc::new(GuiHost {
            instance_edits: InstanceEdits::of(self),
            gui: self.host.get_extension::<HostGui>(),
            params: self.params,
            // SAFETY: the editor and what it holds close when the host destroys the editor or, at the latest, when this
            // main-thread part is dropped: before the host it names is released.
            host: unsafe { self.host.shared().with_arbitrary_lifetime() },
            sizing: Rc::clone(&self.gui.sizing),
        });
        let context = self.shared.instance.editor_context(host);
        let scale = self.gui.sizing.scale.get();
        let mut editor = self.gui.editor.borrow_mut();
        let editor = editor
            .as_mut()
            .ok_or(PluginError::Message(errors::GUI_NONE))?;
        let open = editor
            .open(ParentWindow(parent), scale, context)
            .map_err(failed)?;
        *self.gui.open.borrow_mut() = Some(open);
        Ok(())
    }

    /// Only a floating editor stays above another window; this one is embedded.
    fn set_transient(&self, _window: HostWindow) -> Result<(), PluginError> {
        Err(PluginError::Message(errors::GUI_API))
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

/// What the editor's edits need of the instance, outliving the borrow of the main thread's part.
struct InstanceEdits {
    /// Each parameter, in the order hosts list them.
    parameters: Vec<&'static Parameter>,
    edits: Arc<Edits>,
}

impl InstanceEdits {
    fn of<P: ClapPlugin>(main_thread: &MainThread<'_, P>) -> Self {
        let instance: &Instance<P> = &main_thread.shared.instance;
        let parameters = (0..instance.parameters.count())
            .filter_map(|index| instance.parameters.info(index))
            .collect();
        Self {
            parameters,
            edits: Arc::clone(&main_thread.shared.edits),
        }
    }
}

/// What the host does for the open editor.
struct GuiHost {
    instance_edits: InstanceEdits,
    gui: Option<HostGui>,
    params: Option<HostParams>,
    host: HostSharedHandle<'static>,
    sizing: Rc<Sizing>,
}

impl GuiHost {
    /// Queues `edit` and asks the host to take it.
    fn send(&self, edit: Edit) {
        if !self.instance_edits.edits.push(edit) {
            log::warn!("{}", errors::EDITS_FULL);
        }
        if let Some(params) = &self.params {
            params.request_flush(&self.host);
        }
    }
}

impl HostEdits for GuiHost {
    fn begin(&self, index: usize) {
        if let Some(parameter) = self.instance_edits.parameters.get(index) {
            self.send(Edit::Begin(parameter.numeric_id()));
        }
    }

    /// CLAP hosts take plain values.
    fn perform(&self, index: usize, normalized: f64) {
        let Some(parameter) = self.instance_edits.parameters.get(index) else {
            return;
        };
        self.send(Edit::Value(
            parameter.numeric_id(),
            parameter.plain(normalized),
        ));
        if parameter.changes_latency() {
            self.host.request_restart();
        }
    }

    fn end(&self, index: usize) {
        if let Some(parameter) = self.instance_edits.parameters.get(index) {
            self.send(Edit::End(parameter.numeric_id()));
        }
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        let Some(gui) = &self.gui else {
            return false;
        };
        let size = self.sizing.host_size(width, height);
        // The host may ask for the size while resizing.
        let previous = self.sizing.size.replace(size);
        if gui.request_resize(&self.host, size.0, size.1).is_ok() {
            return true;
        }
        self.sizing.size.set(previous);
        false
    }

    /// The host asks for the resize hints and the size again.
    fn resize_limits_changed(&self) {
        if let Some(gui) = &self.gui {
            gui.resize_hints_changed(&self.host);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::ffi::{CStr, c_char, c_void};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use clack_plugin::host::{HostMainThreadHandle, HostSharedHandle};
    use clap_sys::ext::gui::{CLAP_EXT_GUI, clap_host_gui};
    use clap_sys::host::clap_host;
    use clap_sys::version::CLAP_VERSION;
    use plugframe::{
        Block, EditorContext, Parameter, Parameters, Plugin, Processor, Setup, wrapper,
    };

    use super::*;
    use crate::plugin::Shared;

    const NARROW: ResizeLimits = ResizeLimits {
        min: (300.0, 200.0),
        max: (1200.0, 800.0),
        aspect_ratio: None,
    };
    const WIDE: ResizeLimits = ResizeLimits {
        min: (450.0, 300.0),
        max: (1200.0, 800.0),
        aspect_ratio: None,
    };

    thread_local! {
        /// The limits the editor has now, which the test changes as an editor's frame would.
        static LIMITS: Cell<ResizeLimits> = const { Cell::new(NARROW) };
        /// The context the editor opened with.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
    }

    /// How often the host was told the resize hints changed.
    static HINTS_CHANGED: AtomicUsize = AtomicUsize::new(0);

    struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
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
            CONTEXT.set(Some(context));
            Ok(Box::new(Shown))
        }
    }

    struct Shown;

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

    struct Resizable;

    impl Plugin for Resizable {
        const NAME: &'static str = "Resizable";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Resizable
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

    unsafe extern "C" fn resize_hints_changed(_host: *const clap_host) {
        HINTS_CHANGED.fetch_add(1, Ordering::Relaxed);
    }

    unsafe extern "C" fn refused(_host: *const clap_host) -> bool {
        false
    }

    unsafe extern "C" fn resize_refused(
        _host: *const clap_host,
        _width: u32,
        _height: u32,
    ) -> bool {
        false
    }

    static HOST_GUI: clap_host_gui = clap_host_gui {
        resize_hints_changed: Some(resize_hints_changed),
        request_resize: Some(resize_refused),
        request_show: Some(refused),
        request_hide: Some(refused),
        closed: None,
    };

    /// The host's gui extension, and no other.
    unsafe extern "C" fn extension(_host: *const clap_host, id: *const c_char) -> *const c_void {
        // SAFETY: clack passes an extension's nul-terminated id.
        if unsafe { CStr::from_ptr(id) } == CLAP_EXT_GUI {
            std::ptr::from_ref(&HOST_GUI).cast()
        } else {
            std::ptr::null()
        }
    }

    static HOST: clap_host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: std::ptr::null_mut(),
        name: c"test".as_ptr(),
        vendor: c"plugframe".as_ptr(),
        url: c"".as_ptr(),
        version: c"0".as_ptr(),
        get_extension: Some(extension),
        request_restart: None,
        request_process: None,
        request_callback: None,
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
    fn the_host_is_told_the_limits_changed_and_gets_the_new_ones() {
        let raw = NonNull::from(&HOST);
        let shared = Shared {
            instance: wrapper::Instance::<Resizable>::new(),
            // SAFETY: the host is a static, valid for the test.
            host: unsafe { HostSharedHandle::from_raw(raw) },
            offline: AtomicBool::new(false),
            active: AtomicBool::new(false),
            key: Default::default(),
            edits: Arc::new(crate::edits::Edits::new()),
        };
        let main_thread = MainThread {
            shared: &shared,
            // SAFETY: as above.
            host: unsafe { HostMainThreadHandle::from_raw(raw) },
            latency: None,
            params: None,
            gui: Gui::new(shared.instance.plugin.editor()),
        };
        let configuration = GuiConfiguration {
            api_type: API,
            is_floating: false,
        };
        assert!(main_thread.create(configuration).is_ok());
        assert_eq!(
            hints_and_least_size(&main_thread),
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
        CONTEXT.with_borrow(|context| context.as_ref().map(EditorContext::resize_limits_changed));
        assert_eq!(HINTS_CHANGED.load(Ordering::Relaxed), 1);
        assert_eq!(
            hints_and_least_size(&main_thread),
            (
                true,
                Some(GuiSize {
                    width: 450,
                    height: 300
                })
            )
        );
        main_thread.destroy();
    }
}
