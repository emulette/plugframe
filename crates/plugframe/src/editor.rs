//! A plugin's editor, as the format adapters open it in the host's window, and what it reads and changes the plugin
//! through. `plugframe-ui` gives an editor drawn with egui; a plugin may give its own.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use crate::bypass::ResetRequest;
use crate::edits;
use crate::layout::AuxDirection;
use crate::open_editors::{CountedEditor, OpenEditors};
use crate::param::{Param, Value};
use crate::parameter::Parameter;
use crate::parameters::{Parameters, Values};
use crate::plugin::{PluginError, Role, Setup};
use crate::preset::{FactoryPresets, Preset, Settings};
use crate::wrapper::Configured;

/// The host's view the editor opens in: an `NSView` on macOS, an `HWND` on Windows, an X11 window's ID on Linux.
#[derive(Debug, Clone, Copy)]
pub struct ParentWindow(pub(crate) NonNull<c_void>);

impl ParentWindow {
    /// The view whose handle is `handle`: an `NSView` on macOS, an `HWND` on Windows, an X11 window's ID on Linux.
    ///
    /// # Safety
    ///
    /// `handle` is a live `NSView` on macOS, `HWND` on Windows, or X11 window on Linux, that outlives the editor opened
    /// in it, used on the main thread: `Editor::open` hands it to the system as one.
    pub const unsafe fn new(handle: NonNull<c_void>) -> Self {
        Self(handle)
    }

    /// The view's handle: an `NSView` on macOS, an `HWND` on Windows, an X11 window's ID on Linux.
    pub const fn handle(&self) -> NonNull<c_void> {
        self.0
    }
}

/// What the host does for the editor, as its format adapter tells it. Calls come on the host's main thread.
pub trait HostEdits {
    /// The user starts changing the parameter at `index`.
    fn begin(&self, index: usize);
    /// The parameter at `index` is now `normalized`, already set in the instance.
    fn perform(&self, index: usize, normalized: f64);
    /// The user stopped changing the parameter at `index`.
    fn end(&self, index: usize);
    /// The edits from here to `finish_group` are made at one time. Nothing by default.
    fn start_group(&self) {}
    /// The edits made at one time since `start_group` are done. Nothing by default.
    fn finish_group(&self) {}
    /// Asks the host to make the editor `width` by `height` logical pixels; whether it did.
    fn resize(&self, width: f64, height: f64) -> bool;
    /// The editor set the parameters to the factory preset `preset`, so that a host that shows the preset chosen shows
    /// it. Nothing by default.
    fn preset_applied(&self, _preset: &Preset) {}
    /// The editor's resize limits changed, so that a host that asked for them asks again. Nothing by default.
    fn resize_limits_changed(&self) {}
    /// Asks the host to run the analysis over the clips selected, without rendering them, as the analysis AudioSuite
    /// plugin's Analyze does. Nothing by default.
    fn request_analysis(&self) {}
    /// Asks the host to render the clips selected, as the AudioSuite plugin's Render does. Nothing by default.
    fn request_render(&self) {}
    /// Asks the host to start or stop playing; whether it took the request. No host takes one by default.
    fn request_transport(&self, _request: TransportRequest) -> bool {
        false
    }
    /// Asks the host to show the plugin's editor; whether the host says it did or will. No host does by default.
    fn open_editor(&self) -> bool {
        false
    }
    /// Asks the host to turn the plugin's key input on or off; whether it took the request. For a plugin with one. No
    /// host takes one by default.
    fn activate_sidechain(&self, _on: bool) -> bool {
        false
    }
    /// Asks the host to turn the auxiliary bus at `index` among the plugin's of `direction` on or off; whether it took
    /// the request. For a bus the plugin has. No host takes one by default.
    fn activate_aux(&self, _direction: AuxDirection, _index: usize, _on: bool) -> bool {
        false
    }
    /// Asks the host to open its menu of the parameter at `index`, `x` and `y` logical pixels from the editor's top left
    /// corner; whether it did. It may return once the menu has closed. A host without one by default.
    fn open_menu(&self, _index: usize, _x: f64, _y: f64) -> bool {
        false
    }
    /// Offers the host the mouse on the control of the parameter at `index`, `secondary` with the secondary button and
    /// not the primary one, before the editor takes it; whether the host took it, which counts for a press alone. No
    /// host takes one by default.
    fn mouse(&self, _index: usize, _phase: MousePhase, _secondary: bool) -> bool {
        false
    }
    /// As `mouse`, on a control that sets the parameters at `indices`, two or more. No host takes one by default.
    fn mouse_on_several(&self, _indices: &[usize], _phase: MousePhase, _secondary: bool) -> bool {
        false
    }
    /// The pointer is on the control of the parameter at `index`, or on none, which changed. Nothing by default.
    fn hovered(&self, _index: Option<usize>) {}
    /// What an editor whose window takes its input on a thread of its own, as on Linux, calls from there to have
    /// `OpenEditor::take_events` called on the main thread. None by default, as on macOS and Windows, where the system
    /// calls the editor's window on the main thread itself.
    fn event_wake(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        None
    }
}

/// What a plugin asks its host's transport to do, with `EditorContext::request_transport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportRequest {
    /// Start playing from where the transport is.
    Start,
    /// Stop where it is.
    Stop,
}

/// What the mouse does on a parameter's control, as `EditorContext::offer_mouse` tells the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MousePhase {
    /// A button was pressed.
    Press,
    /// The mouse moved since a press the host took.
    Drag,
    /// The button of a press the host took was released.
    Release,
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

/// The buses a plugin has besides the main ones, which its host may turn on and off.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct OptionalBuses {
    /// Whether it has a key input.
    pub(crate) sidechain: bool,
    /// How many auxiliary inputs.
    pub(crate) aux_inputs: usize,
    /// How many auxiliary outputs.
    pub(crate) aux_outputs: usize,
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
    /// The gestures the context and its clones began and did not end, which the instance's `ParameterEdits` learn of;
    /// none for a context made without an instance, whose gestures go to the host alone.
    gestures: Option<Rc<edits::EditorGestures>>,
    /// The plugin, which takes back a factory preset's bytes; none for a context made without an instance.
    plugin: Option<Weak<dyn FactoryPresets>>,
    /// Whether the plugin declares that it asks for the transport (`Plugin::REQUESTS_TRANSPORT`).
    requests_transport: bool,
    /// The count of the instance's open editors; one of its own for a context made without an instance.
    open_editors: OpenEditors,
    /// The buses it may ask the host to turn on and off; none for a context made without an instance.
    buses: OptionalBuses,
    /// How many `together` the context and its clones are in, of which the host is told the outermost.
    together: Rc<Cell<u32>>,
}

/// Edits the host is told as made at one time until this is dropped, also as they panic.
struct Group<'a>(&'a EditorContext);

impl Drop for Group<'_> {
    fn drop(&mut self) {
        let within = self.0.together.get() - 1;
        self.0.together.set(within);
        if within == 0 {
            self.0.host.finish_group();
        }
    }
}

impl EditorContext {
    /// The context of an editor of `parameters`, telling `host` of its edits, as a test or a window of the editor's own
    /// makes it: it knows no processing set-up or latency, and its `reset_processor` reaches no processor. An
    /// instance's, which knows them, is the one a host gives the editor, and in a test `TestHost::editor_context`.
    pub fn new(parameters: Arc<Parameters>, host: Rc<dyn HostEdits>) -> Self {
        Self {
            parameters,
            host,
            reset_request: ResetRequest::default(),
            configured: None,
            gestures: None,
            plugin: None,
            requests_transport: false,
            open_editors: OpenEditors::default(),
            buses: OptionalBuses::default(),
            together: Rc::default(),
        }
    }

    /// The context, asking for the processor's resets through `reset_request`.
    pub(crate) fn with_reset_request(mut self, reset_request: ResetRequest) -> Self {
        self.reset_request = reset_request;
        self
    }

    /// The context, reading the processing set-up and latency in `configured`.
    pub(crate) fn with_configured(mut self, configured: Arc<Configured>) -> Self {
        self.configured = Some(configured);
        self
    }

    /// The context of a plugin that asks the host to play and stop, if `requests_transport`.
    pub(crate) fn with_transport_requests(mut self, requests_transport: bool) -> Self {
        self.requests_transport = requests_transport;
        self
    }

    /// The context, of an instance whose open editors `open_editors` counts.
    pub(crate) fn with_open_editors(mut self, open_editors: OpenEditors) -> Self {
        self.open_editors = open_editors;
        self
    }

    /// Counts an editor opened with the context among the instance's, until what this returns is dropped.
    pub(crate) fn count_open(&self) -> CountedEditor {
        self.open_editors.count()
    }

    /// The context of a plugin with `buses` besides the main ones.
    pub(crate) fn with_buses(mut self, buses: OptionalBuses) -> Self {
        self.buses = buses;
        self
    }

    /// The context of an instance's editor, telling its `ParameterEdits` of the editor's gestures through `edits`, and
    /// applying a factory preset with the bytes `plugin` gives it.
    pub(crate) fn with_instance(
        mut self,
        edits: Weak<edits::Shared>,
        plugin: Weak<dyn FactoryPresets>,
    ) -> Self {
        self.gestures = Some(Rc::new(edits::EditorGestures::new(
            edits,
            Rc::clone(&self.host),
            self.parameters.count(),
        )));
        self.plugin = Some(plugin);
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

    /// What the instance is to its host, as `Plugin::set_role` learned it, known before processing is set up:
    /// `Role::Insert` unless Pro Tools made it as its AudioSuite plugin, and for a context made with `new`.
    pub fn role(&self) -> Role {
        self.configured
            .as_ref()
            .map_or(Role::Insert, |configured| configured.prepared().role)
    }

    /// Has the processor start over before its next block, clearing what it holds of the audio, as a Reset button
    /// does; the block is marked `starts_over`. The bypass's delay starts over too.
    pub fn reset_processor(&self) {
        self.reset_request.request();
    }

    /// The parameter at `index`, an index or a `Param`; the bypass after the plugin's.
    pub fn parameter(&self, index: impl Into<usize>) -> Option<&Parameter> {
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

    /// Whether the parameter at `index` is read-only.
    fn reads_only(&self, index: usize) -> bool {
        self.parameters
            .info(index)
            .is_some_and(Parameter::is_read_only)
    }

    /// Whether the parameter at `index` is hidden, whose edits are none to the host.
    fn hides(&self, index: usize) -> bool {
        self.parameters
            .info(index)
            .is_some_and(Parameter::is_hidden)
    }

    /// Whether the host may be told of the control of the parameter at `index`: it sets the parameter.
    fn shows_control(&self, index: usize) -> bool {
        self.parameters
            .info(index)
            .is_none_or(Parameter::is_the_hosts)
    }

    /// Tells the host the value of the parameter at `index`, which changed.
    fn tell_value(&self, index: usize) {
        if !self.hides(index) {
            self.host.perform(index, self.parameters.normalized(index));
        } else if let Some(gestures) = &self.gestures {
            gestures.hidden_changed(index);
        }
    }

    /// The parameters' values as they are now, for a parameter's text that reads others (`Parameter::text_in`).
    pub fn values(&self) -> Values<'_> {
        self.parameters.values()
    }

    /// Starts a change of the parameter at `index`, as a drag does; end it with `end`.
    ///
    /// In an instance's context, the host is told once of the gestures on a parameter that overlap, the context's, its
    /// clones' and another context's, and those of the instance's `ParameterEdits` (which see): a begin as the first
    /// begins and an end as the last ends. A gesture the context and its clones leave open ends as the last of them is
    /// dropped, as when the editor's window closes amid a drag.
    ///
    /// A read-only parameter (`Parameter::read_only`) takes no change, and the host is told of none. A hidden one
    /// (`Parameter::hidden`) does, of which the host is told as the change ends that the plugin's state changed, and
    /// nothing in a context made with `new`.
    pub fn begin(&self, index: impl Into<usize>) {
        let index = index.into();
        if self.reads_only(index) {
            return;
        }
        match &self.gestures {
            Some(gestures) => gestures.begin(index),
            None if self.hides(index) => {}
            None => self.host.begin(index),
        }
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
        // A value the instance's `ParameterEdits` set and the host was not told is the parameter's now: the host,
        // which knows the one before, is told this one though it is the same.
        let superseded = self
            .gestures
            .as_ref()
            .is_some_and(|gestures| gestures.supersede(index));
        if self.parameters.set_normalized(index, normalized) || superseded {
            self.tell_value(index);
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

    /// Tells the host the edits `edits` makes, on several parameters, as made at one time: a VST3 host gives them one
    /// time and may undo them as one (`IComponentHandler2::startGroupEdit`); the others have no word for it, and get
    /// the edits as they are. For what one gesture does at once, as an XY pad's two values, not around a whole drag:
    /// the host takes all of it as of the moment it began. Within another it is part of that one.
    pub fn together<R>(&self, edits: impl FnOnce(&Self) -> R) -> R {
        let _group = self.group();
        edits(self)
    }

    /// Starts edits made at one time, which end as what this gives is dropped.
    fn group(&self) -> Group<'_> {
        let within = self.together.get();
        self.together.set(within + 1);
        if within == 0 {
            self.host.start_group();
        }
        Group(self)
    }

    /// Sets the plugin's parameters to `preset`'s values, each change an edit of its own, as the user's, all of them
    /// made `together`, and tells the host which factory preset it was.
    ///
    /// For one of the plugin's `PRESETS`, the one of the same id and values, in an instance's context, the bytes `Plugin::preset_state` gives the preset
    /// come with it: the plugin's `check_state` is asked of them first, and a refusal leaves the parameters and the
    /// plugin as they are and tells the host nothing; after the values, the plugin's `restore` takes them back
    /// (`StateKind::Preset`), and a failure there leaves the values set. Both are logged. A parameter whose value the
    /// plugin's `restore` changes is told the host as an edit of its own too: one the host or the plugin's
    /// `ParameterEdits` change on another thread while `restore` runs is told so as well.
    pub fn apply_preset(&self, preset: &Preset) {
        let mut set = None;
        // Started with the first edit, as a preset refused tells the host nothing.
        let mut group = None;
        let mut set_values = || {
            group = Some(self.group());
            let values = self.parameters.values_by_index(preset.values);
            for (index, parameter) in self.parameters.in_presets() {
                self.begin(index);
                self.set_plain(index, values[index].unwrap_or(parameter.default));
                self.end(index);
            }
            set = Some(self.parameters.snapshot());
        };
        let applied = match self.plugin.as_ref().and_then(Weak::upgrade) {
            Some(plugin) => plugin.apply_factory(preset, &mut set_values),
            None => {
                set_values();
                true
            }
        };
        if !applied {
            return;
        }
        if let Some(set) = set {
            for index in 0..self.parameters.count() {
                // The processor's alone, which it may change meanwhile.
                if self.reads_only(index) {
                    continue;
                }
                let restored = self.parameters.normalized(index);
                if restored.to_bits() != set.normalized(index).to_bits() {
                    self.begin(index);
                    self.tell_value(index);
                    self.end(index);
                }
            }
        }
        drop(group);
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
    /// its own, as the user's, all of them made `together`; a parameter already at its value is left alone, unless a
    /// value the instance's `ParameterEdits` set waits to be told the host, which this one then takes the place of.
    pub fn apply_settings(&self, settings: &Settings) {
        let values = self.parameters.values_by_index(&settings.values);
        // Started with the first edit, as settings that change nothing tell the host nothing.
        let mut group = None;
        for (index, parameter) in self.parameters.in_presets() {
            let value = values[index].unwrap_or(parameter.default);
            let value = parameter.plain(parameter.normalized(value));
            // A value that waits would otherwise be told later, and the parameter take it again over the settings'.
            let waits = self
                .gestures
                .as_ref()
                .is_some_and(|gestures| gestures.waits(index));
            if value != self.parameters.plain(index) || waits {
                group.get_or_insert_with(|| self.group());
                self.begin(index);
                self.set_plain(index, value);
                self.end(index);
            }
        }
    }

    /// Ends the change of the parameter at `index` that `begin` started. In an instance's context, an end without a
    /// begin reaches the host only while it knows of no gesture on the parameter.
    pub fn end(&self, index: impl Into<usize>) {
        let index = index.into();
        if self.reads_only(index) {
            return;
        }
        match &self.gestures {
            Some(gestures) => gestures.end(index),
            None if self.hides(index) => {}
            None => self.host.end(index),
        }
    }

    /// Asks the host to make the editor `width` by `height` logical pixels; whether it did.
    pub fn request_resize(&self, width: f64, height: f64) -> bool {
        self.host.resize(width, height)
    }

    /// Tells the host the editor's resize limits changed, as `Editor::resize_limits` gives them now.
    pub fn resize_limits_changed(&self) {
        self.host.resize_limits_changed();
    }

    /// Asks the host to run the plugin's analysis (`Plugin::analysis`) over the clips selected, without rendering them,
    /// as Analyze does: Pro Tools does so for the analysis AudioSuite plugin while its window is open, telling the user
    /// where nothing is selected. Nothing happens in an insert, in the other formats, or while the window is closed.
    pub fn request_analysis(&self) {
        self.host.request_analysis();
    }

    /// Asks the host to render the clips selected, as Render does: Pro Tools does so for the plugin's AudioSuite plugin,
    /// a processing or an analysis one, while its window is open, and analyses them first for one that requires its
    /// analysis (the manifest's `analysis-required`). Nothing happens in an insert, in the other formats, or while the
    /// window is closed.
    pub fn request_render(&self) {
        self.host.request_render();
    }

    /// Asks the host to start or stop playing, as a play button of the editor's does; whether the host took the
    /// request, which it may carry out later or not at all: `Transport::playing` tells. VST3 hosts from the SDK 3.8.1
    /// on, CLAP hosts with the draft extension `transport-control` and Pro Tools take one; AU hosts take none. For a
    /// plugin with `Plugin::REQUESTS_TRANSPORT` alone; false for another, and for a context made with `new`. On the
    /// main thread, as every call here; outside the editor, through the context `Plugin::on_main_thread` gets.
    pub fn request_transport(&self, request: TransportRequest) -> bool {
        self.requests_transport && self.host.request_transport(request)
    }

    /// Asks the host to show the plugin's editor, as when it has something to tell the user while it is closed; whether
    /// the host says it did or will. VST3 (`requestOpenEditor`) and CLAP hosts (`request_show`) may; AU and AAX hosts
    /// have no such call. Useful from `Plugin::on_main_thread`; with the editor open it may bring its window to the
    /// front.
    pub fn request_open_editor(&self) -> bool {
        self.host.open_editor()
    }

    /// Asks the host to turn the plugin's key input (`Plugin::SIDECHAIN`) on or off, as an editor's own key switch
    /// does, so that the user need not look for the host's; whether the host took the request. VST3 hosts may
    /// (`IComponentHandlerBusActivation`); in the others the user turns it on. The processor learns of it as of the
    /// user's own (`Block::key`). False for a plugin without a key input, and for a context made with `new`.
    pub fn request_sidechain(&self, on: bool) -> bool {
        self.buses.sidechain && self.host.activate_sidechain(on)
    }

    /// Asks the host to turn the auxiliary bus at `index` in `Plugin::AUX_INPUTS` or `Plugin::AUX_OUTPUTS`, as
    /// `direction` says, on or off; whether the host took the request, as `request_sidechain` has it of the key input.
    /// The processor learns of it as `Block::aux_input` and `Block::aux_output` say. False without the bus.
    pub fn request_aux(&self, direction: AuxDirection, index: usize, on: bool) -> bool {
        let count = match direction {
            AuxDirection::Input => self.buses.aux_inputs,
            AuxDirection::Output => self.buses.aux_outputs,
        };
        index < count && self.host.activate_aux(direction, index, on)
    }

    /// Asks the host to open its menu of the parameter at `index`, an index or a `Param`, as for its automation and its
    /// controllers, `x` and `y` logical pixels from the editor's top left corner; whether it did, which it does in the
    /// VST3 hosts that have one. The call may return once the menu has closed, and the host may close the editor
    /// meanwhile. plugframe-ui opens it for a secondary click on a parameter's control (`Frame::control`). There is none
    /// of a read-only or a hidden parameter.
    pub fn open_host_menu(&self, index: impl Into<usize>, x: f64, y: f64) -> bool {
        let index = index.into();
        self.shows_control(index) && self.host.open_menu(index, x, y)
    }

    /// Offers the host a press on the control of the parameter at `index`, an index or a `Param`, with the secondary
    /// button if `secondary` and with the primary one otherwise, before the editor takes it; whether the host took it, as
    /// Pro Tools does with the modifiers it has clicks of its own for: ⌃⌥⌘ for the automation menu. The editor then
    /// leaves the press alone, with its drag and its release, which it offers the host too, whatever they return.
    /// plugframe-ui does so for the controls of its widgets and those told of with `Frame::control`. A host is offered
    /// none on a read-only or a hidden parameter's.
    pub fn offer_mouse(&self, index: impl Into<usize>, phase: MousePhase, secondary: bool) -> bool {
        let index = index.into();
        self.shows_control(index) && self.host.mouse(index, phase, secondary)
    }

    /// As `offer_mouse`, for a control that sets the parameters at `indices` at once, as an XY pad: Pro Tools takes its
    /// clicks for all of them. Read-only and hidden parameters are left out, one left alone is offered as `offer_mouse`
    /// does, and with none left the host is offered nothing. plugframe-ui does so for the controls told of with
    /// `Frame::control_of_several`.
    pub fn offer_mouse_on_several(
        &self,
        indices: &[usize],
        phase: MousePhase,
        secondary: bool,
    ) -> bool {
        let shown: Vec<usize> = indices
            .iter()
            .copied()
            .filter(|&index| self.shows_control(index))
            .collect();
        match shown[..] {
            [] => false,
            [index] => self.host.mouse(index, phase, secondary),
            _ => self.host.mouse_on_several(&shown, phase, secondary),
        }
    }

    /// Tells the host which parameter's control the pointer is on, by its index, or that it is on none, as that
    /// changes: a CLAP host with the draft extension `param-hovered` may act on that parameter, and Pro Tools may show
    /// it on a control surface. A VST3 host asks the editor instead (`OpenEditor::parameter_at`), and AU hosts have no
    /// such call. plugframe-ui does so for the controls of its widgets and those told of with `Frame::control`. A
    /// read-only or a hidden parameter is told as none.
    pub fn hover(&self, index: Option<usize>) {
        self.host
            .hovered(index.filter(|&index| self.shows_control(index)));
    }

    /// What has the host's main thread call `OpenEditor::take_events` soon, from any thread, on Linux; none where the
    /// system calls the editor's window on the main thread itself, and for a context without a host.
    pub fn event_wake(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        self.host.event_wake()
    }
}

/// How far a host may resize an editor by its window's edges, in logical pixels. Made with `new` and
/// `with_aspect_ratio`, which refuse limits no size can keep.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResizeLimits {
    min: (f64, f64),
    max: (f64, f64),
    aspect_ratio: Option<(u32, u32)>,
}

impl ResizeLimits {
    /// Limits from the least width and height `min` to the most `max`, of any aspect ratio; `None` where a least is
    /// below 0, infinite or above its most, or either is not a number. A most may be infinite, for no most.
    pub const fn new(min: (f64, f64), max: (f64, f64)) -> Option<Self> {
        // A comparison with NaN is false, which refuses it.
        if min.0 >= 0.0
            && min.1 >= 0.0
            && min.0 < f64::INFINITY
            && min.1 < f64::INFINITY
            && min.0 <= max.0
            && min.1 <= max.1
        {
            Some(Self {
                min,
                max,
                aspect_ratio: None,
            })
        } else {
            None
        }
    }

    /// The limits, keeping a width to height of `across` by `down`, as 16 by 9; `None` where either is 0, or no size
    /// within the limits has that ratio.
    pub const fn with_aspect_ratio(self, across: u32, down: u32) -> Option<Self> {
        if across == 0 || down == 0 {
            return None;
        }
        let ratio = across as f64 / down as f64;
        let widest_least = self.min.0.max(self.min.1 * ratio);
        let narrowest_most = self.max.0.min(self.max.1 * ratio);
        if widest_least > narrowest_most {
            return None;
        }
        Some(Self {
            aspect_ratio: Some((across, down)),
            ..self
        })
    }

    /// The least width and height.
    pub const fn min(&self) -> (f64, f64) {
        self.min
    }

    /// The most width and height.
    pub const fn max(&self) -> (f64, f64) {
        self.max
    }

    /// The width to height the editor keeps, as 16 by 9; `None` for any.
    pub const fn aspect_ratio(&self) -> Option<(u32, u32)> {
        self.aspect_ratio
    }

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
    /// size. VST3 and CLAP hosts take them; AU and AAX hosts do not resize an editor, and an AAX host is told the least
    /// size alone.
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
    /// the keys, as while a widget of it has the keyboard focus, a field typed in or a slider dragged, or while it
    /// takes this one: whether it took it. A host sends a key the editor took no further, to its own shortcuts or to
    /// the editor's view, so the editor handles the key itself. Not by default.
    fn take_key(&self) -> bool {
        false
    }
    /// The index of the parameter whose control is `x` and `y` logical pixels from the editor's top left corner, for a
    /// host that asks what is under the pointer, as a VST3 host does (`IParameterFinder`): Cubase for its AI Knob. None
    /// by default.
    fn parameter_at(&self, _x: f64, _y: f64) -> Option<usize> {
        None
    }
    /// Takes what came to the editor's windows since the last call, on the host's main thread, after the editor asked
    /// for the call through `EditorContext::event_wake`. Nothing by default, for an editor that asks for none.
    fn take_events(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{HostEdit, RecordingHost};

    const LIMITS: ResizeLimits = ResizeLimits::new((200.0, 100.0), (800.0, 400.0)).unwrap();

    #[test]
    fn a_factory_preset_comes_as_edits_then_tells_the_host_it_was_applied() {
        use crate::parameter::Range;
        const LIST: [Parameter; 1] = [Parameter::new("phase", "Phase", Range::Toggle, 0.0)];
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        context.apply_preset(&Preset::new("inverted", "Inverted", &[("phase", 1.0)]));
        assert_eq!(
            host.take(),
            [
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::Perform(0, 1.0),
                HostEdit::End(0),
                HostEdit::FinishGroup,
                HostEdit::PresetApplied("inverted")
            ]
        );
    }

    #[test]
    fn edits_made_together_are_one_group_whoever_makes_them_and_however_they_end() {
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&[])),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        let clone = context.clone();
        let given = context.together(|context| {
            context.begin(0usize);
            clone.together(|clone| clone.end(0usize));
            context.begin(1usize);
            7
        });
        assert_eq!(given, 7);
        assert_eq!(
            host.take(),
            [
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::End(0),
                HostEdit::Begin(1),
                HostEdit::FinishGroup
            ]
        );
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            context.together(|_| panic!("the edits panic"));
        }));
        assert!(panicked.is_err());
        clone.together(|_| {});
        assert_eq!(
            host.take(),
            [
                HostEdit::StartGroup,
                HostEdit::FinishGroup,
                HostEdit::StartGroup,
                HostEdit::FinishGroup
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
        let host = Rc::new(RecordingHost::default());
        let context = EditorContext::new(
            Arc::new(Parameters::new(&LIST)),
            Rc::clone(&host) as Rc<dyn HostEdits>,
        );
        context.set_plain(0usize, -6.0);
        let a = context.settings();
        assert_eq!(
            a.values,
            [("gain".to_owned(), -6.0), ("ceiling".to_owned(), -0.5)]
        );
        context.set_plain(0usize, 3.0);
        context.set_plain(2usize, 1.0);
        host.take();
        context.apply_settings(&a);
        assert_eq!(
            host.take(),
            [
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0),
                HostEdit::FinishGroup
            ]
        );
        context.apply_settings(&a);
        assert_eq!(host.take(), [], "nothing changed");
        assert_eq!(context.plain(0usize), -6.0);
        assert_eq!(context.plain(2usize), 1.0, "a view setting stays");
    }

    #[test]
    fn a_size_is_kept_within_the_limits() {
        assert_eq!(LIMITS.constrain(500.0, 300.0), (500.0, 300.0));
        assert_eq!(LIMITS.constrain(100.0, 900.0), (200.0, 400.0));
    }

    #[test]
    fn limits_no_size_can_keep_are_refused() {
        assert!(ResizeLimits::new((800.0, 100.0), (200.0, 400.0)).is_none());
        assert!(ResizeLimits::new((200.0, 500.0), (800.0, 400.0)).is_none());
        assert!(ResizeLimits::new((f64::NAN, 100.0), (800.0, 400.0)).is_none());
        assert!(ResizeLimits::new((200.0, 100.0), (800.0, f64::NAN)).is_none());
        assert!(LIMITS.with_aspect_ratio(0, 1).is_none());
        assert!(LIMITS.with_aspect_ratio(16, 0).is_none());
        assert!(LIMITS.with_aspect_ratio(16, 1).is_none());
        assert!(LIMITS.with_aspect_ratio(1, 8).is_none());
        assert!(LIMITS.with_aspect_ratio(8, 1).is_some());
        assert!(ResizeLimits::new((-1.0, 100.0), (800.0, 400.0)).is_none());
        let infinite = (f64::INFINITY, f64::INFINITY);
        assert!(ResizeLimits::new(infinite, infinite).is_none());
        let unbounded = ResizeLimits::new((200.0, 100.0), (f64::INFINITY, f64::INFINITY));
        assert_eq!(
            unbounded.map(|limits| limits.constrain(5_000.0, 50.0)),
            Some((5_000.0, 100.0))
        );
        assert_eq!(LIMITS.min(), (200.0, 100.0));
        assert_eq!(LIMITS.max(), (800.0, 400.0));
        assert_eq!(LIMITS.aspect_ratio(), None);
    }

    #[test]
    fn an_aspect_ratio_is_kept_within_the_size_asked_for() {
        let limits = LIMITS.with_aspect_ratio(2, 1).unwrap();
        assert_eq!(limits.constrain(600.0, 400.0), (600.0, 300.0));
        assert_eq!(limits.constrain(700.0, 200.0), (400.0, 200.0));
        assert_eq!(limits.constrain(50.0, 50.0), (200.0, 100.0));
        assert_eq!(limits.constrain(2000.0, 2000.0), (800.0, 400.0));
    }
}
