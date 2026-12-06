//! A plugin's editor, as the format adapters open it in the host's window, and what it reads and changes the plugin
//! through. `plugframe-ui` gives an editor drawn with egui; a plugin may give its own.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;

use crate::bypass::ResetRequest;
use crate::param::{Param, Value};
use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::plugin::{PluginError, Setup};
use crate::preset::{Preset, Settings};
use crate::wrapper::Configured;

/// The host's view the editor opens in: an `NSView` on macOS, an `HWND` on Windows.
#[derive(Debug, Clone, Copy)]
pub struct ParentWindow(pub NonNull<c_void>);

/// What the host does for the editor, as its format adapter tells it. Calls come on the host's main thread.
pub trait HostEdits {
    /// The user starts changing the parameter at `index`.
    fn begin(&self, index: usize);
    /// The parameter at `index` is now `normalized`, already set in the instance.
    fn perform(&self, index: usize, normalized: f64);
    /// The user stopped changing the parameter at `index`.
    fn end(&self, index: usize);
    /// Asks the host to make the editor `width` by `height` logical pixels; whether it did.
    fn resize(&self, width: f64, height: f64) -> bool;
    /// The editor set the parameters to the factory preset `preset`, so that a host that shows the preset chosen shows
    /// it. Nothing by default.
    fn preset_applied(&self, _preset: &Preset) {}
    /// The editor's resize limits changed, so that a host that asked for them asks again. Nothing by default.
    fn resize_limits_changed(&self) {}
}

/// No host: it takes no edits, which set the parameters alone, and refuses every resize. For an editor's tests, which
/// make its context with it, and for a window of the editor's own, which has no host to tell.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHost;

impl HostEdits for NoHost {
    fn begin(&self, _index: usize) {}

    fn perform(&self, _index: usize, _normalized: f64) {}

    fn end(&self, _index: usize) {}

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }
}

/// What an open editor reads and changes the instance through: its parameters, the host, and the processing the host
/// set up.
#[derive(Clone)]
pub struct EditorContext {
    parameters: Arc<Parameters>,
    host: Rc<dyn HostEdits>,
    reset_request: ResetRequest,
    /// The instance's processing set-up and latency; none for a context made without an instance.
    configured: Option<Arc<Configured>>,
}

impl EditorContext {
    /// The context of an editor of `parameters`, whose processor takes `reset_request`, as a test or a window of the
    /// editor's own makes it: it knows no processing set-up or latency. A format adapter makes an instance's with
    /// `Instance::editor_context`, which knows them.
    pub fn new(
        parameters: Arc<Parameters>,
        host: Rc<dyn HostEdits>,
        reset_request: ResetRequest,
    ) -> Self {
        Self {
            parameters,
            host,
            reset_request,
            configured: None,
        }
    }

    /// The context, reading the processing set-up and latency in `configured`.
    pub(crate) fn with_configured(mut self, configured: Arc<Configured>) -> Self {
        self.configured = Some(configured);
        self
    }

    /// The latency the host was last told, in samples: the one it compensates for. `None` before processing is set up,
    /// and for a context made with `new`.
    pub fn latency(&self) -> Option<u32> {
        let configured = self.configured.as_ref()?;
        configured
            .prepared()
            .processing
            .map(|_| configured.latency())
    }

    /// What the host set processing up with: the sample rate, the most frames a block has, the channels and the mode.
    /// `None` before processing is set up, and for a context made with `new`.
    pub fn setup(&self) -> Option<Setup> {
        self.configured.as_ref()?.prepared().setup()
    }

    /// Has the processor start over before its next block, clearing what it holds of the audio, as a Reset button
    /// does; the block is marked `starts_over`. The bypass's delay starts over too.
    pub fn reset_processor(&self) {
        self.reset_request.request();
    }

    /// The parameter at `index`, an index or a `Param`; the bypass after the plugin's.
    pub fn parameter(&self, index: impl Into<usize>) -> Option<&'static Parameter> {
        self.parameters.info(index)
    }

    /// The plain value of the parameter at `index`, an index or a `Param`.
    pub fn plain(&self, index: impl Into<usize>) -> f64 {
        self.parameters.plain(index)
    }

    /// The normalized value of the parameter at `index`, an index or a `Param`.
    pub fn normalized(&self, index: impl Into<usize>) -> f64 {
        self.parameters.normalized(index)
    }

    /// The value of the parameter `param`.
    pub fn value<T: Value>(&self, param: Param<T>) -> T {
        self.parameters.value(param)
    }

    /// Starts a change of the parameter at `index`, as a drag does; end it with `end`.
    pub fn begin(&self, index: impl Into<usize>) {
        self.host.begin(index.into());
    }

    /// Sets the parameter at `index` to the plain value `plain`, telling the host, between `begin` and `end`.
    pub fn set_plain(&self, index: impl Into<usize>, plain: f64) {
        let index = index.into();
        if let Some(parameter) = self.parameters.info(index) {
            self.set_normalized(index, parameter.normalized(plain));
        }
    }

    /// Sets the parameter at `index` to `normalized`, telling the host, between `begin` and `end`.
    pub fn set_normalized(&self, index: impl Into<usize>, normalized: f64) {
        let index = index.into();
        if self.parameters.set_normalized(index, normalized) {
            self.host.perform(index, self.parameters.normalized(index));
        }
    }

    /// Sets the parameter `param` to `value`, telling the host, between `begin` and `end`.
    pub fn set_value<T: Value>(&self, param: Param<T>, value: T) {
        self.set_plain(param, value.to_plain());
    }

    /// Sets the parameter `param` to `value` as one edit of its own, as a click or a menu's choice is: `begin`, the
    /// value, then `end`.
    pub fn edit<T: Value>(&self, param: Param<T>, value: T) {
        self.begin(param);
        self.set_value(param, value);
        self.end(param);
    }

    /// Sets the plugin's parameters to `preset`'s values, each change an edit of its own, as the user's, and tells the
    /// host which factory preset it was.
    pub fn apply_preset(&self, preset: &Preset) {
        for (index, parameter) in self.parameters.in_presets() {
            self.begin(index);
            self.set_plain(index, preset.value(parameter));
            self.end(index);
        }
        self.host.preset_applied(preset);
    }

    /// The values of the parameters presets hold, as they are now: to save as the user's preset, or to keep in an A/B
    /// slot.
    pub fn settings(&self) -> Settings {
        let values = self
            .parameters
            .in_presets()
            .map(|(index, parameter)| (parameter.id.to_owned(), self.parameters.plain(index)))
            .collect();
        Settings { values }
    }

    /// Sets the parameters presets hold to `settings`, those it does not name to their defaults, each change an edit of
    /// its own, as the user's; a parameter already at its value is left alone.
    pub fn apply_settings(&self, settings: &Settings) {
        for (index, parameter) in self.parameters.in_presets() {
            let value = parameter.plain(parameter.normalized(settings.value(parameter)));
            if value != self.parameters.plain(index) {
                self.begin(index);
                self.set_plain(index, value);
                self.end(index);
            }
        }
    }

    /// Ends the change of the parameter at `index` that `begin` started.
    pub fn end(&self, index: impl Into<usize>) {
        self.host.end(index.into());
    }

    /// Asks the host to make the editor `width` by `height` logical pixels; whether it did.
    pub fn request_resize(&self, width: f64, height: f64) -> bool {
        self.host.resize(width, height)
    }

    /// Tells the host the editor's resize limits changed, as `Editor::resize_limits` gives them now.
    pub fn resize_limits_changed(&self) {
        self.host.resize_limits_changed();
    }
}

/// How far a host may resize an editor by its window's edges, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeLimits {
    /// The least width and height.
    pub min: (f64, f64),
    /// The most width and height.
    pub max: (f64, f64),
    /// The width to height the editor keeps, as 16 by 9; `None` for any.
    pub aspect_ratio: Option<(u32, u32)>,
}

impl ResizeLimits {
    /// The size nearest `width` by `height` within the limits, the aspect ratio kept no larger than the size asked
    /// for unless that is below the least.
    pub fn constrain(&self, width: f64, height: f64) -> (f64, f64) {
        let width = width.clamp(self.min.0, self.max.0);
        let height = height.clamp(self.min.1, self.max.1);
        let Some((across, down)) = self.aspect_ratio else {
            return (width, height);
        };
        let ratio = f64::from(across) / f64::from(down);
        let width = width
            .min(height * ratio)
            .max(self.min.0)
            .max(self.min.1 * ratio);
        (width, width / ratio)
    }
}

/// An editor the host can open, as `Plugin::editor` gives it.
pub trait Editor {
    /// The size the editor opens at, in logical pixels.
    fn size(&self) -> (f64, f64);

    /// How far a host may resize the editor by its window's edges; `None`, by default, for an editor that sets its own
    /// size. VST3 and CLAP hosts take them; AU and AAX hosts do not resize an editor.
    fn resize_limits(&self) -> Option<ResizeLimits> {
        None
    }

    /// Opens the editor in `parent` at its size; `scale` is the scale the host gave, if any, as a Windows host that
    /// follows each monitor's DPI does. The editor closes when what this returns is dropped.
    ///
    /// # Errors
    ///
    /// An `Err` when the editor cannot open in `parent`: plugframe tells the host the view did not open.
    fn open(
        &mut self,
        parent: ParentWindow,
        scale: Option<f64>,
        context: EditorContext,
    ) -> Result<Box<dyn OpenEditor>, PluginError>;
}

/// An editor open in the host's view.
pub trait OpenEditor {
    /// The host made the view `width` by `height` logical pixels.
    ///
    /// # Errors
    ///
    /// An `Err` when the editor cannot take the size; plugframe tells the host it failed.
    fn set_size(&self, width: f64, height: f64) -> Result<(), PluginError>;
    /// The host's scale changed.
    ///
    /// # Errors
    ///
    /// An `Err` when the editor cannot take the scale; plugframe tells the host it failed.
    fn set_scale(&self, scale: f64) -> Result<(), PluginError>;
    /// The host shows the view again after hiding it.
    ///
    /// # Errors
    ///
    /// An `Err` when the editor cannot show itself; plugframe tells the host it failed.
    fn show(&self) -> Result<(), PluginError>;
    /// The host hides the view, keeping the editor open.
    ///
    /// # Errors
    ///
    /// An `Err` when the editor cannot hide itself; plugframe tells the host it failed.
    fn hide(&self) -> Result<(), PluginError>;
    /// Takes the key the host is handling, as a VST3 host offers it (`onKeyDown` and `onKeyUp`), while the editor takes
    /// the keys, as while a field of it is typed in: whether it took it. A host sends a key the editor took no further,
    /// to its own shortcuts or to the editor's view, so the editor handles the key itself. Not by default.
    fn take_key(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: ResizeLimits = ResizeLimits {
        min: (200.0, 100.0),
        max: (800.0, 400.0),
        aspect_ratio: None,
    };

    /// A host that notes each edit it is told of.
    #[derive(Default)]
    struct Noting(std::cell::RefCell<Vec<(&'static str, usize)>>);

    impl HostEdits for Noting {
        fn begin(&self, index: usize) {
            self.0.borrow_mut().push(("begin", index));
        }

        fn perform(&self, index: usize, _normalized: f64) {
            self.0.borrow_mut().push(("perform", index));
        }

        fn end(&self, index: usize) {
            self.0.borrow_mut().push(("end", index));
        }

        fn resize(&self, _width: f64, _height: f64) -> bool {
            false
        }

        fn preset_applied(&self, _preset: &Preset) {
            self.0.borrow_mut().push(("preset applied", 0));
        }
    }

    #[test]
    fn a_factory_preset_comes_as_edits_then_tells_the_host_it_was_applied() {
        use crate::parameter::Range;
        const LIST: [Parameter; 1] = [Parameter::new("phase", "Phase", Range::Toggle, 0.0)];
        let host = Rc::new(Noting::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
            ResetRequest::default(),
        );
        context.apply_preset(&Preset::new("Inverted", &[("phase", 1.0)]));
        assert_eq!(
            *host.0.borrow(),
            [
                ("begin", 0),
                ("perform", 0),
                ("end", 0),
                ("preset applied", 0)
            ]
        );
    }

    #[test]
    fn settings_come_back_as_edits_of_what_changed_and_leave_out_what_presets_do() {
        use crate::parameter::Range;
        const LIST: [Parameter; 3] = [
            Parameter::new(
                "gain",
                "Gain",
                Range::Linear {
                    min: -24.0,
                    max: 12.0,
                },
                0.0,
            ),
            Parameter::new(
                "ceiling",
                "Ceiling",
                Range::Linear {
                    min: -6.0,
                    max: 0.0,
                },
                -0.5,
            ),
            Parameter::new("view", "View", Range::Choice(&["A", "B"]), 0.0).excluded_from_presets(),
        ];
        let host = Rc::new(Noting::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
            ResetRequest::default(),
        );
        context.set_plain(0usize, -6.0);
        let a = context.settings();
        assert_eq!(
            a.values,
            [("gain".to_owned(), -6.0), ("ceiling".to_owned(), -0.5)]
        );
        context.set_plain(0usize, 3.0);
        context.set_plain(2usize, 1.0);
        host.0.borrow_mut().clear();
        context.apply_settings(&a);
        assert_eq!(*host.0.borrow(), [("begin", 0), ("perform", 0), ("end", 0)]);
        assert_eq!(context.plain(0usize), -6.0);
        assert_eq!(context.plain(2usize), 1.0, "a view setting stays");
    }

    #[test]
    fn a_size_is_kept_within_the_limits() {
        assert_eq!(LIMITS.constrain(500.0, 300.0), (500.0, 300.0));
        assert_eq!(LIMITS.constrain(100.0, 900.0), (200.0, 400.0));
    }

    #[test]
    fn an_aspect_ratio_is_kept_within_the_size_asked_for() {
        let limits = ResizeLimits {
            aspect_ratio: Some((2, 1)),
            ..LIMITS
        };
        assert_eq!(limits.constrain(600.0, 400.0), (600.0, 300.0));
        assert_eq!(limits.constrain(700.0, 200.0), (400.0, 200.0));
        assert_eq!(limits.constrain(50.0, 50.0), (200.0, 100.0));
        assert_eq!(limits.constrain(2000.0, 2000.0), (800.0, 400.0));
    }
}
