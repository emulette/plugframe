//! A host for a plugin's tests, without a format: the instance as a format's adapter holds it, set up and processed
//! block by block as a host does, its editor's context and its state, so that a plugin's tests need no format; and a
//! host that records what the instance tells it, for an editor's tests. A whole signal processed as a host's blocks
//! of chosen lengths, with its automation at chosen frames (`TestHost::render`), and numbers read from what came out,
//! how two outputs differ (`compare`), how one settles (`settling`) and how late it follows its input
//! (`measured_latency`), let a test measure what a plugin gives; whether the numbers pass is the test's to say.
//!
//! ```
//! # use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup};
//! # struct Silence;
//! # impl Processor for Silence {
//! #     fn process(&mut self, block: &mut Block<'_, '_>) {
//! #         for channel in block.channels() {
//! #             channel.fill(0.0);
//! #         }
//! #     }
//! #     fn reset(&mut self) {}
//! # }
//! # struct Mute;
//! # impl Plugin for Mute {
//! #     const NAME: &'static str = "Mute";
//! #     const VENDOR: &'static str = "plugframe";
//! #     const VERSION: &'static str = "0";
//! #     const PARAMETERS: &'static [Parameter] = &[];
//! #     type Processor = Silence;
//! #     fn new() -> Self {
//! #         Mute
//! #     }
//! #     fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Silence, PluginError> {
//! #         Ok(Silence)
//! #     }
//! # }
//! use plugframe::testing::TestHost;
//! use plugframe::{ProcessMode, Transport};
//!
//! let host = TestHost::<Mute>::new();
//! host.activate(48_000.0, 512, ProcessMode::Realtime).unwrap();
//! let mut left = [0.5f32; 64];
//! let mut right = [0.5f32; 64];
//! host.process(&mut [&mut left, &mut right], Transport::default());
//! assert!(left.iter().all(|&sample| sample == 0.0));
//! ```

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::block::{Block, Transport};
use crate::bypass::Bypassable;
use crate::editor::{EditorContext, HostEdits, NoHost, TransportRequest};
use crate::event::{Event, EventBuffer, Events};
use crate::host::Host;
use crate::layout::{AuxDirection, Buses, Layout};
use crate::meter;
use crate::notifier::Notice;
use crate::open_editors::CountedEditor;
use crate::parameters::Parameters;
use crate::plugin::{Plugin, PluginError, ProcessMode, Processor, Role, StateKind, Tail};
use crate::preset::Preset;
use crate::progress::ProgressKind;
use crate::project::Project;
mod measure;

use crate::wrapper::{
    Active, AuxPointers, HostBuffers, Instance, MAX_CHANNELS, OnStack, Processing, Restored,
    process_host, set_by_host,
};
pub use measure::{
    BLOCK_LENGTHS, Change, Difference, Latency, SAMPLE_RATES, Settling, compare, measured_latency,
    settling,
};

/// The buses a test gives a block besides its channels, `None` for one it does not.
#[derive(Default)]
struct Given<'a, 'o, 'c> {
    key: Option<&'a [&'a [f32]]>,
    /// The main input, for a plugin whose input is apart from the channels, where they do not hold it.
    input: Option<&'a [&'a [f32]]>,
    /// Whether the channels hold the main input, as a host's that gives the input in the output's buffers do.
    in_channels: bool,
    aux_inputs: &'a [Option<&'a [&'a [f32]]>],
    aux_outputs: &'a mut [Option<&'o mut [&'c mut [f32]]>],
}

/// The pointers to a bus's channels, as a host gives them.
type Pointers<T> = OnStack<T, MAX_CHANNELS>;

/// The pointers to the channels of an input `bus`, none for one with a channel shorter than `frames`.
fn input_pointers(bus: &[&[f32]], frames: usize) -> Pointers<*const f32> {
    let mut pointers = Pointers::new();
    if bus.iter().all(|channel| channel.len() >= frames) {
        for channel in bus {
            pointers.push(channel.as_ptr());
        }
    }
    pointers
}

/// The pointers to the channels of an output `bus`, none for one with a channel shorter than `frames`.
fn output_pointers(bus: &mut [&mut [f32]], frames: usize) -> Pointers<*mut f32> {
    let mut pointers = Pointers::new();
    if bus.iter().all(|channel| channel.len() >= frames) {
        for channel in bus {
            pointers.push(channel.as_mut_ptr());
        }
    }
    pointers
}

/// Processes a block of `frames` frames, or as many as the shortest of `channels` has, `channels` in place, with
/// `active`, as a format adapter does (`process_host`).
fn process_block<T: Processor>(
    active: &mut Bypassable<T>,
    frames: usize,
    channels: &mut [&mut [f32]],
    given: Given<'_, '_, '_>,
    parameters: &Parameters,
    transport: Transport,
    mode: ProcessMode,
) {
    let frames = active.frames_of(frames, channels);
    let apart = active.takes_input_apart();
    let count = channels.len().min(active.outputs());
    // The rest are channels of an input that has more than the output, which the block only reads.
    let (processed, rest) = channels.split_at_mut(count);
    let outputs = output_pointers(processed, frames);
    let inputs = if apart && !given.in_channels {
        input_pointers(given.input.unwrap_or_default(), frames)
    } else {
        // As many as `count`: none of them is shorter than `frames`.
        let mut inputs = Pointers::new();
        for &output in outputs.iter() {
            inputs.push(output.cast_const());
        }
        for channel in rest.iter().take_while(|channel| channel.len() >= frames) {
            inputs.push(channel.as_ptr());
        }
        inputs
    };
    let key = given.key.map(|key| input_pointers(key, frames));
    let mut aux_inputs = AuxPointers::new();
    for bus in given.aux_inputs {
        let pointers = input_pointers(bus.unwrap_or_default(), frames);
        aux_inputs.push(pointers.len(), pointers.iter().copied());
    }
    let mut aux_outputs = AuxPointers::new();
    for bus in given.aux_outputs.iter_mut() {
        let pointers = output_pointers(bus.as_deref_mut().unwrap_or_default(), frames);
        aux_outputs.push(pointers.len(), pointers.iter().copied());
    }
    let buffers = HostBuffers {
        inputs: &inputs,
        outputs: &outputs,
        key: key.as_deref().unwrap_or_default(),
        aux_inputs: &aux_inputs.buses(),
        aux_outputs: &aux_outputs.buses(),
        apart,
    };
    // SAFETY: each pointer that is not null is a channel's of at least `frames` samples, borrowed for this call, the
    // outputs' exclusively; so none overlaps another but the input's in the channels, which are the same buffers as the
    // outputs of their indices.
    unsafe { process_host(active, frames, buffers, parameters, transport, mode) };
}

/// One instance of `P`, as a host holds it: in the layout a host that chooses none gets unless `with_layout` says
/// otherwise, its editor's edits reaching the host `with_host` gives, or none. It processes through a shared reference,
/// so that a test may hold what the plugin shows, as its meters, while it processes.
pub struct TestHost<P: Plugin> {
    instance: Instance<P>,
    host: Rc<dyn HostEdits>,
    /// The processor, from `activate` to `deactivate`, and the mode its blocks are processed in: the one processing was
    /// set up in, until `set_mode`.
    active: RefCell<Option<(Active<P>, ProcessMode)>>,
    /// The editor `set_editor_open` has the instance count.
    editor: RefCell<Option<CountedEditor>>,
}

impl<P: Plugin> Default for TestHost<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: Plugin> TestHost<P> {
    /// A new instance, in the layout a host that chooses none gets, its parameters where the plugin's `initial_values` sets them, and its edits reaching no
    /// host: they set the parameters alone.
    pub fn new() -> Self {
        Self::holding(Instance::new())
    }

    /// A new instance as `new` makes it, its parameters at their defaults: the plugin's `initial_values` is not called,
    /// so that a test does not depend on what it reads, as the user's default preset.
    pub fn at_defaults() -> Self {
        Self::holding(Instance::at_defaults())
    }

    fn holding(instance: Instance<P>) -> Self {
        Self {
            instance,
            host: Rc::new(NoHost),
            active: RefCell::new(None),
            editor: RefCell::new(None),
        }
    }

    /// The instance with its main input and output in `layout`, as a host sets its buses before processing.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `layout` the same in and out, not one of its `BUSES`, or of its `LAYOUTS` where it
    /// lists none, as a host's would be refused.
    pub fn with_layout(self, layout: Layout) -> Self {
        assert!(
            self.instance.set_layout(layout),
            "the plugin does not take the layout the same in and out, not one of its BUSES, or of its LAYOUTS where it lists none: {layout:?}"
        );
        self
    }

    /// The instance with its main input and output in `buses`, as a host sets its buses before processing: a plugin's
    /// that lists `BUSES`. `with_layout(layout)` is `with_buses(Buses::effect(layout))`.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `buses`, not one of its `BUSES`, or of its `LAYOUTS` the same in and out where it
    /// lists none, as a host's would be refused.
    pub fn with_buses(self, buses: Buses) -> Self {
        assert!(
            self.instance.set_buses(buses),
            "the plugin does not take the pair of buses, not one of its BUSES, or of its LAYOUTS where it lists none: {buses:?}"
        );
        self
    }

    /// The instance with its key input in `key`, as a host sets its buses before processing; stereo until then.
    ///
    /// # Panics
    ///
    /// If the plugin does not take `key`: it has no key input (`Plugin::SIDECHAIN`), or `key` is neither mono, stereo
    /// nor one of its `LAYOUTS`, or of its `BUSES`' inputs and outputs where it lists them, as a host's would be
    /// refused.
    pub fn with_key(self, key: Layout) -> Self {
        assert!(
            self.instance.set_key(key),
            "the plugin does not take the key layout: it has no key input, or the layout is neither mono, stereo nor one of its LAYOUTS, or of its BUSES' inputs and outputs where it lists them: {key:?}"
        );
        self
    }

    /// The instance as a host that processes with it offline as an edit sets it up, or not: `Setup::offline_edit`, as
    /// Cubase's Direct Offline Processing gives it. Not one until then.
    pub fn with_offline_edit(self, offline_edit: bool) -> Self {
        self.instance.set_offline_edit(offline_edit);
        self
    }

    /// The instance as a host that renders for the user to listen sets it up, or not: `Setup::preview`, as Pro Tools'
    /// Preview of an AudioSuite plugin gives it. Not so until then.
    pub fn with_preview(self, preview: bool) -> Self {
        self.instance.set_preview(preview);
        self
    }

    /// The instance told it runs in `host` (`Plugin::set_host`), as a format tells it once it knows.
    pub fn with_host_info(self, host: &Host) -> Self {
        self.instance.plugin.set_host(host);
        self
    }

    /// The instance told it is in `project` (`Plugin::set_project`), as a host tells it.
    pub fn with_project(self, project: &Project) -> Self {
        self.instance.plugin.set_project(project);
        self
    }

    /// The instance with its editor's edits, and those through the context outside it, reaching `host`, as a test that
    /// records them gives.
    pub fn with_host(mut self, host: Rc<dyn HostEdits>) -> Self {
        self.host = host;
        self
    }

    /// The plugin instance.
    pub fn plugin(&self) -> &P {
        &self.instance.plugin
    }

    /// The instance's parameters, as the processor and the editor read them.
    pub fn parameters(&self) -> &Arc<Parameters> {
        &self.instance.parameters
    }

    /// Tells the plugin what the instance is to its host, as an AAX host does before processing is set up.
    pub fn set_role(&self, role: Role) {
        self.instance.set_role(role);
    }

    /// Gives the plugin its context outside the editor, as an AAX host does on its main thread.
    pub fn give_host_context(&self) {
        self.instance.plugin.host_context(self.editor_context());
    }

    /// The context an editor of the instance reads and changes it through, with the latency and set-up processing has.
    pub fn editor_context(&self) -> EditorContext {
        self.instance.editor_context(Rc::clone(&self.host))
    }

    /// Has the blocks from now on processed with an editor of the instance open, or without one, as `Block::editor_open`
    /// tells the processor; without one until then. It opens no editor: a test runs an editor's with `editor_context`.
    pub fn set_editor_open(&self, open: bool) {
        *self.editor.borrow_mut() = open.then(|| self.instance.count_editor());
    }

    /// Sets processing up at `sample_rate`, in blocks of up to `max_frames`, in `mode`, and makes the processor, as a
    /// host does as processing starts; the latency the host is told.
    ///
    /// # Errors
    ///
    /// The plugin's `Err` from `Plugin::processor`; the instance is then not active.
    pub fn activate(
        &self,
        sample_rate: f64,
        max_frames: usize,
        mode: ProcessMode,
    ) -> Result<u32, PluginError> {
        let mut active = self.active.borrow_mut();
        *active = None;
        self.instance.set_up(Processing {
            sample_rate,
            max_frames,
            mode,
        });
        let (processor, latency) = self.instance.activate()?;
        *active = Some((processor, mode));
        Ok(latency)
    }

    /// Ends processing, dropping the processor, as a host does as processing stops.
    pub fn deactivate(&self) {
        *self.active.borrow_mut() = None;
    }

    /// Whether the instance has a processor: `activate` made one, and `deactivate` has not dropped it.
    pub fn is_active(&self) -> bool {
        self.active.borrow().is_some()
    }

    /// Processes `channels` in place as one host block with `transport`, without a key; nothing while the instance is
    /// not active. For a plugin whose input's layout is not its output's (`Setup::input`), the input is the first of
    /// `channels`, as many as it has, as a host that gives the input in the output's buffers does.
    pub fn process(&self, channels: &mut [&mut [f32]], transport: Transport) {
        self.process_keyed(channels, None, transport);
    }

    /// Processes `channels` in place as `process` does, with `key` as the block's key input, each of its channels as
    /// long as the block's; `None` for no key, as a host that gives none. A plugin without a key input
    /// (`Plugin::SIDECHAIN` false) gets none, as from every host.
    pub fn process_keyed(
        &self,
        channels: &mut [&mut [f32]],
        key: Option<&[&[f32]]>,
        transport: Transport,
    ) {
        self.process_with_aux(channels, key, &[], &mut [], transport);
    }

    /// Processes `channels` in place as `process_keyed` does, with `aux_inputs` as the block's auxiliary inputs and
    /// `aux_outputs` as its auxiliary outputs, by their index of `Plugin::AUX_INPUTS` and `Plugin::AUX_OUTPUTS`, each
    /// channel as long as the block's. `None`, or past the end, for a bus the host does not give, or does not take, as
    /// one the user routed nowhere; an input of fewer channels than its layout's is none, and an output of fewer, or
    /// past the plugin's, is not taken. Each auxiliary output taken holds what the processor wrote in it after the
    /// call, silence where it wrote nothing, as while bypassed.
    pub fn process_with_aux(
        &self,
        channels: &mut [&mut [f32]],
        key: Option<&[&[f32]]>,
        aux_inputs: &[Option<&[&[f32]]>],
        aux_outputs: &mut [Option<&mut [&mut [f32]]>],
        transport: Transport,
    ) {
        let mut active = self.active.borrow_mut();
        let Some((active, mode)) = &mut *active else {
            return;
        };
        let frames = channels.first().map_or(0, |channel| channel.len());
        process_block(
            active,
            frames,
            channels,
            Given {
                key: key.filter(|_| P::SIDECHAIN),
                input: None,
                in_channels: true,
                aux_inputs,
                aux_outputs,
            },
            &self.instance.parameters,
            transport,
            *mode,
        );
    }

    /// Processes a block of `frames` frames as `process` does, `channels` in place, with the main input `input`, where
    /// its layout is not the output's (`Setup::input`; `None` for none, as a host that gives none), and the host's
    /// `events`, at their offsets from the block's first frame; what the block sent, for a plugin that sends events
    /// (`Plugin::MIDI_OUTPUT`), with how many were dropped. A plugin without audio, a MIDI effect, has no channels: its
    /// blocks are `frames` long alone. A plugin that takes no events (`Plugin::MIDI_INPUT` false) gets none, as from
    /// every host, and `input` is not read where the channels hold the input. Nothing is processed, or sent, while the
    /// instance is not active.
    ///
    /// # Panics
    ///
    /// If `events` do not fit in a block's room (`MAX_BLOCK_EVENTS`, `MAX_BLOCK_SYSEX`), for a plugin that takes
    /// events, as a test that gives a block more than a host can is mistaken.
    pub fn process_events(
        &self,
        frames: usize,
        channels: &mut [&mut [f32]],
        input: Option<&[&[f32]]>,
        events: &[Event<'_>],
        transport: Transport,
    ) -> EventBuffer {
        let mut sent = EventBuffer::new();
        let mut active = self.active.borrow_mut();
        let Some((active, mode)) = &mut *active else {
            return sent;
        };
        for &event in events {
            assert!(
                active.push_event(event) || !P::MIDI_INPUT,
                "a block's events do not fit in its room: at most MAX_BLOCK_EVENTS events and MAX_BLOCK_SYSEX bytes of system exclusive data"
            );
        }
        process_block(
            active,
            frames,
            channels,
            Given {
                input,
                ..Given::default()
            },
            &self.instance.parameters,
            transport,
            *mode,
        );
        for event in active.output_events() {
            sent.push(event);
        }
        sent.count_dropped(active.dropped_events());
        sent
    }

    /// Processes the blocks from now on in `mode`, as a host whose mode changes from block to block gives it, as one
    /// that bounces while it plays in real time: `Block::mode` gives it, while the set-up's (`Setup::mode`), and the
    /// latency and the tail with it, stay those `activate` set up. Until the next `activate`; nothing while the instance
    /// is not active.
    pub fn set_mode(&self, mode: ProcessMode) {
        if let Some((_, active_mode)) = &mut *self.active.borrow_mut() {
            *active_mode = mode;
        }
    }

    /// Sets the parameter at `index`, an index or a `Param`, to `normalized` from frame `frame` of the next block on, as
    /// a host's automation within a block does; at once while the instance is not active.
    pub fn change_at(&self, index: impl Into<usize>, frame: usize, normalized: f64) {
        let index = index.into();
        match &mut *self.active.borrow_mut() {
            Some((active, _)) => {
                active.change_at(&self.instance.parameters, index, frame, normalized);
            }
            None => {
                set_by_host(&self.instance.parameters, index, normalized);
            }
        }
    }

    /// Modulates the parameter at `index`, an index or a `Param`, by `amount` in plain units from frame `frame` of the
    /// next block on, as a CLAP host's modulator does a modulatable parameter (`Parameter::with_modulation`): the blocks
    /// read its value plus `amount`. Nothing while the instance is not active, as activation starts every amount at 0.
    pub fn modulate_at(&self, index: impl Into<usize>, frame: usize, amount: f64) {
        if let Some((active, _)) = &mut *self.active.borrow_mut() {
            active.modulate_at(index.into(), frame, amount);
        }
    }

    /// Whether the processor could not process the last block (`Block::fail`), for which a host gets its format's
    /// processing error; false while the instance is not active.
    pub fn failed(&self) -> bool {
        self.active
            .borrow()
            .as_ref()
            .is_some_and(|(active, _)| active.failed())
    }

    /// How far the processor lowered the gain over the last block, in decibels; 0 while the instance is not active.
    pub fn gain_reduction(&self) -> f32 {
        self.active
            .borrow()
            .as_ref()
            .map_or(0.0, |(active, _)| active.gain_reduction())
    }

    /// Each of the plugin's meters (`Plugin::METERS`) over the last block, in their order, as `Processor::meters` gives
    /// them, the block's parts heard joined as it says; all at rest while the instance is not active.
    pub fn meters(&self) -> Vec<f32> {
        self.active.borrow().as_ref().map_or_else(
            || {
                let mut meters = vec![0.0; P::METERS.len()];
                meter::rest(P::METERS, &mut meters);
                meters
            },
            |(active, _)| active.meters().to_vec(),
        )
    }

    /// Clears what the processor holds, as a host's reset does.
    pub fn reset(&self) {
        if let Some((active, _)) = &mut *self.active.borrow_mut() {
            active.reset();
        }
    }

    /// The latency the host was last told.
    pub fn latency(&self) -> u32 {
        self.instance.latency()
    }

    /// Notes the latency the parameters give now, at the processing `activate` set up, as the one the host is told;
    /// whether it changed, as a format adapter checks after a parameter that changes the latency changed, and false
    /// before `activate`. A host then activates the instance again.
    pub fn update_latency(&self) -> bool {
        self.instance.update_latency()
    }

    /// The tail at the processing `activate` set up; none before it.
    pub fn tail(&self) -> Tail {
        self.instance.tail()
    }

    /// Whether the parameters give a latency other than the one the host was last told, as after an edit of a
    /// parameter that changes it: a host then activates the instance again.
    pub fn latency_changes(&self) -> bool {
        self.instance.latency_changes()
    }

    /// The notices the plugin gave through its `HostNotifier` since the last call, from any thread, and plugframe's own,
    /// as of names a state changed (`Plugin::parameter_name`), each once however many times it was given, as a host is
    /// told them: in the order of `Notice`'s variants.
    pub fn take_notices(&self) -> Vec<Notice> {
        self.instance.take_notices().iter().collect()
    }

    /// The progresses the plugin runs (`HostNotifier::start_progress`), in the order they started, each as far as it is
    /// now, as a host that shows them is told: a finished one is gone.
    pub fn progresses(&self) -> Vec<RunningProgress> {
        self.instance
            .progresses()
            .into_iter()
            .map(|(kind, description, done)| RunningProgress {
                kind,
                description,
                done,
            })
            .collect()
    }

    /// Tells the host `with_host` gave what the plugin did through its `ParameterEdits` since the last call, on whichever
    /// threads it did it, as a format's adapter does on the host's main thread: for each parameter changed, `begin`,
    /// `perform` with the value it has now, and `end`, as a `RecordingHost` records them (`HostEdit`). A begin or an end
    /// is left out where an editor's context holds a gesture on the parameter, or where the plugin's gesture is still
    /// open.
    pub fn tell_edits(&self) {
        self.instance.take_edits(&*self.host);
    }

    /// Calls the plugin's `on_main_thread` where it asked for that since the last time
    /// (`HostNotifier::call_on_main_thread`), as a format's adapter does on the host's main thread, its context's edits
    /// reaching the host `with_host` gave; whether it did. A call asked for within it comes with the next.
    pub fn call_main_thread(&self) -> bool {
        let call = self.instance.main_thread_call(|| Rc::clone(&self.host));
        let asked = call.is_some();
        if let Some(call) = call {
            call();
        }
        asked
    }

    /// The state a host saves for `kind`.
    pub fn save(&self, kind: StateKind) -> Vec<u8> {
        self.instance.save(kind)
    }

    /// Takes back a state `save` gave, or one the plugin adopts (`Plugin::adopt_state`), as a host does: the plugin's
    /// `check_state` first, then the parameters, then the plugin's `restore`.
    ///
    /// # Errors
    ///
    /// An `Err` for bytes that are neither a state plugframe saved nor one the plugin adopts, of a newer
    /// `Plugin::STATE_VERSION`, that the plugin's `migrate` cannot take to its version or that its `check_state`
    /// refuses, which leaves the instance as it was, or the plugin's `Err` from `Plugin::restore`, after the parameters
    /// took the state's values.
    pub fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        self.instance.restore(bytes, kind)
    }

    /// Takes back a state, as `restore` does; what changed: nothing, for bytes that are neither a state plugframe saved
    /// nor one the plugin adopts, of a newer `Plugin::STATE_VERSION`, that the plugin's `migrate` cannot take to its
    /// version or that its `check_state` refuses, or the parameters, with what the plugin's `restore` gave.
    pub fn take_back(&self, bytes: &[u8], kind: StateKind) -> TakenBack {
        match self.instance.take_back(bytes, kind) {
            Restored::Nothing(error) => TakenBack::Nothing(error),
            Restored::Parameters(restored) => TakenBack::Parameters(restored),
        }
    }

    /// Whether taking back the state `bytes` would leave the parameters and the plugin's settings as they are; false for
    /// bytes that are not a state plugframe saved.
    pub fn state_matches(&self, bytes: &[u8], kind: StateKind) -> bool {
        self.instance.state_matches(bytes, kind)
    }

    /// Sets the parameters to the plugin's factory preset at `index`, as a host's preset menu does, with the bytes the
    /// plugin's `preset_state` gives it: `check_state` first, then the values, then the plugin's `restore`. Whether the
    /// values were set: false for no preset at `index`, or bytes `check_state` refuses, which change nothing. The host
    /// `with_host` gave is told nothing, as the format's host chose the preset itself; an editor's
    /// `EditorContext::apply_preset` tells it.
    pub fn apply_preset(&self, index: usize) -> bool {
        self.instance.apply_preset(index)
    }
}

/// What an instance told its host, as a `RecordingHost` records it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum HostEdit {
    /// The user started changing the parameter at this index.
    Begin(usize),
    /// The parameter at this index is now this normalized value.
    Perform(usize, f64),
    /// The user stopped changing the parameter at this index.
    End(usize),
    /// The edits from here to `FinishGroup` are made at one time (`EditorContext::together`), as a preset's are.
    StartGroup,
    /// The edits made at one time are done.
    FinishGroup,
    /// The editor asked to be this wide and this high, in logical pixels.
    Resize(f64, f64),
    /// The editor set the parameters to the factory preset of this id.
    PresetApplied(&'static str),
    /// The editor asked for the host's menu of the parameter at this index, this far right and down of its top left
    /// corner, in logical pixels.
    Menu(usize, f64, f64),
    /// The pointer came onto the control of the parameter at this index, or onto none.
    Hovered(Option<usize>),
    /// The editor asked the host to start or stop playing, of a plugin with `Plugin::REQUESTS_TRANSPORT`.
    Transport(TransportRequest),
    /// The editor asked the host to render the clips selected.
    Render,
    /// The host was asked to show the editor.
    OpenEditor,
    /// The host was asked to turn the plugin's key input on, or off.
    Sidechain(bool),
    /// The host was asked to turn the auxiliary bus at this index among those of this direction on, or off.
    Aux(AuxDirection, usize, bool),
}

/// A progress the plugin runs, as `TestHost::progresses` gives it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunningProgress {
    /// What it is of.
    pub kind: ProgressKind,
    /// The text the host shows beside it.
    pub description: String,
    /// How much is done, from 0 to 1.
    pub done: f64,
}

/// What taking back a saved state changed, as `TestHost::take_back` gives it.
#[derive(Debug)]
#[must_use]
#[non_exhaustive]
pub enum TakenBack {
    /// Neither a state plugframe saved nor one the plugin adopts, one of a newer `Plugin::STATE_VERSION`, one the
    /// plugin's `migrate` could not take to its version, or one its `check_state` refused, with its error: nothing changed.
    Nothing(PluginError),
    /// The parameters took the state's values, and the plugin's `restore` gave this.
    Parameters(Result<(), PluginError>),
}

/// Makes a `Block` for a test, to hand to code of its processor that takes one, as a plugin's own helpers do: `Block`
/// itself is made only by plugframe. The block's channels, as long as each other, and the parameters it reads are given; the
/// rest starts as a host's plain block has it: no delayed input, no key or auxiliary bus, no events, the transport
/// stopped, processed in real time, neither bypassed nor starting over, no editor open, and no room for events the
/// processor sends, as for a plugin that sends none.
pub struct BlockBuilder<'a, 'b> {
    channels: &'a mut [&'b mut [f32]],
    parameters: &'a Parameters,
    delayed_input: &'a [&'a [f32]],
    key: Option<&'a [&'a [f32]]>,
    aux_inputs: &'a [Option<&'a [&'a [f32]]>],
    aux_outputs: &'a mut [Option<&'a mut [&'b mut [f32]]>],
    frames: Option<usize>,
    input: Option<&'a [&'a [f32]]>,
    events: Events<'a>,
    output: Option<&'a mut EventBuffer>,
    midi_outputs: &'a [&'a str],
    transport: Transport,
    mode: ProcessMode,
    bypassed: bool,
    starts_over: bool,
    editor_open: bool,
}

impl<'a, 'b> BlockBuilder<'a, 'b> {
    /// A block of `channels`, all as long, reading the parameters' values in `parameters`.
    pub fn new(channels: &'a mut [&'b mut [f32]], parameters: &'a Parameters) -> Self {
        Self {
            channels,
            parameters,
            delayed_input: &[],
            key: None,
            aux_inputs: &[],
            aux_outputs: &mut [],
            frames: None,
            input: None,
            events: Events::empty(),
            output: None,
            midi_outputs: &[],
            transport: Transport::new(),
            mode: ProcessMode::Realtime,
            bypassed: false,
            starts_over: false,
            editor_open: false,
        }
    }

    /// The block, each channel's input delayed by the latency in `delayed_input`, as `Block::delayed_input` gives it.
    pub fn with_delayed_input(mut self, delayed_input: &'a [&'a [f32]]) -> Self {
        self.delayed_input = delayed_input;
        self
    }

    /// The block, its key input's channels `key`, each as long as the block's; `None` while there is no key.
    pub fn with_key(mut self, key: Option<&'a [&'a [f32]]>) -> Self {
        self.key = key;
        self
    }

    /// The block, its auxiliary inputs' channels `aux_inputs`, by their index, as `Block::aux_input` gives them, each
    /// channel as long as the block's; `None` for a bus the host does not give.
    pub fn with_aux_inputs(mut self, aux_inputs: &'a [Option<&'a [&'a [f32]]>]) -> Self {
        self.aux_inputs = aux_inputs;
        self
    }

    /// The block, its auxiliary outputs' channels `aux_outputs`, by their index, as `Block::aux_output` gives them,
    /// each channel as long as the block's; `None` for a bus the host does not take.
    pub fn with_aux_outputs(
        mut self,
        aux_outputs: &'a mut [Option<&'a mut [&'b mut [f32]]>],
    ) -> Self {
        self.aux_outputs = aux_outputs;
        self
    }

    /// The block, `frames` long, whatever its channels: a block without channels, as a MIDI effect's, has its length
    /// from this alone.
    pub fn with_frames(mut self, frames: usize) -> Self {
        self.frames = Some(frames);
        self
    }

    /// The block, its main input's channels `input`, each as long as the block, where the input's layout is not the
    /// output's; an empty `input` is that of a plugin without one, as an instrument.
    pub fn with_input(mut self, input: &'a [&'a [f32]]) -> Self {
        self.input = Some(input);
        self
    }

    /// The block, the events the host gives in it `events`, their offsets from its first frame.
    pub fn with_events(mut self, events: Events<'a>) -> Self {
        self.events = events;
        self
    }

    /// The block, the events the processor sends (`Block::send`) going to `output`.
    pub fn with_output(mut self, output: &'a mut EventBuffer) -> Self {
        self.output = Some(output);
        self
    }

    /// The block of a plugin whose MIDI outputs are `names`, its `Plugin::MIDI_OUTPUTS`: `Block::send` takes an event
    /// for each of them (`Event::output`), and for the first alone without this.
    pub fn with_midi_outputs(mut self, names: &'a [&'a str]) -> Self {
        self.midi_outputs = names;
        self
    }

    /// The block, with the host's transport `transport`.
    pub fn with_transport(mut self, transport: Transport) -> Self {
        self.transport = transport;
        self
    }

    /// The block, processed in `mode`.
    pub fn with_mode(mut self, mode: ProcessMode) -> Self {
        self.mode = mode;
        self
    }

    /// The block, bypassed by the host if `bypassed`.
    pub fn with_bypassed(mut self, bypassed: bool) -> Self {
        self.bypassed = bypassed;
        self
    }

    /// The block, not following on from the last if `starts_over`.
    pub fn with_starts_over(mut self, starts_over: bool) -> Self {
        self.starts_over = starts_over;
        self
    }

    /// The block, processed with an editor of the instance open if `editor_open`.
    pub fn with_editor_open(mut self, editor_open: bool) -> Self {
        self.editor_open = editor_open;
        self
    }

    /// The block.
    pub fn build(self) -> Block<'a, 'b> {
        let block = Block::new(
            self.channels,
            self.delayed_input,
            self.parameters,
            self.transport,
            self.mode,
            self.bypassed,
            self.starts_over,
        )
        .with_key(self.key)
        .with_aux(self.aux_inputs, self.aux_outputs)
        .with_input(self.input)
        .with_events(self.events)
        .with_midi_outputs(self.midi_outputs.len().max(1))
        .with_editor_open(self.editor_open);
        let block = match self.frames {
            Some(frames) => block.with_frames(frames),
            None => block,
        };
        match self.output {
            Some(output) => block.with_output(output),
            None => block,
        }
    }
}

/// A host that records each edit, applied preset and request an editor's context tells it of, as `HostEdit` lists them,
/// and each edit of the plugin's `ParameterEdits` that `TestHost::tell_edits` tells it of, in order, and refuses every
/// request, as `NoHost` does. It does not record `EditorContext::request_analysis`, `resize_limits_changed` nor the
/// mouse offered (`offer_mouse`), which a test hears of from a `HostEdits` of its own. A test gives it to the instance
/// with `TestHost::with_host`, or to an editor's context made with `EditorContext::new`. A preset's and settings' edits
/// come between a `HostEdit::StartGroup` and a `FinishGroup`, which a test that compares all it took sees too.
#[derive(Debug, Default)]
pub struct RecordingHost {
    edits: RefCell<Vec<HostEdit>>,
}

impl RecordingHost {
    /// What the host was told since the last `take`, in order.
    pub fn take(&self) -> Vec<HostEdit> {
        self.edits.take()
    }

    fn record(&self, edit: HostEdit) {
        self.edits.borrow_mut().push(edit);
    }
}

impl HostEdits for RecordingHost {
    fn begin(&self, index: usize) {
        self.record(HostEdit::Begin(index));
    }

    fn perform(&self, index: usize, normalized: f64) {
        self.record(HostEdit::Perform(index, normalized));
    }

    fn end(&self, index: usize) {
        self.record(HostEdit::End(index));
    }

    fn start_group(&self) {
        self.record(HostEdit::StartGroup);
    }

    fn finish_group(&self) {
        self.record(HostEdit::FinishGroup);
    }

    fn resize(&self, width: f64, height: f64) -> bool {
        self.record(HostEdit::Resize(width, height));
        false
    }

    fn preset_applied(&self, preset: &Preset) {
        self.record(HostEdit::PresetApplied(preset.id()));
    }

    fn open_menu(&self, index: usize, x: f64, y: f64) -> bool {
        self.record(HostEdit::Menu(index, x, y));
        false
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        self.record(HostEdit::Transport(request));
        false
    }

    fn request_render(&self) {
        self.record(HostEdit::Render);
    }

    fn open_editor(&self) -> bool {
        self.record(HostEdit::OpenEditor);
        false
    }

    fn activate_sidechain(&self, on: bool) -> bool {
        self.record(HostEdit::Sidechain(on));
        false
    }

    fn activate_aux(&self, direction: AuxDirection, index: usize, on: bool) -> bool {
        self.record(HostEdit::Aux(direction, index, on));
        false
    }

    fn hovered(&self, index: Option<usize>) {
        self.record(HostEdit::Hovered(index));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, OnceLock};

    use super::*;
    use crate::block::Block;
    use crate::edits::ParameterEdits;
    use crate::event::{Message, Note};
    use crate::layout::AuxBus;
    use crate::meter::{Meter, MeterKind};
    use crate::notifier::HostNotifier;
    use crate::param::Param;
    use crate::parameter::{Automation, Parameter, Range};
    use crate::plugin::{Processor, Setup};
    use crate::state::StateError;

    const PARAMETERS: [Parameter; 2] = [
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 1.0).with_modulation(),
        Parameter::new("delay", "Delay", Range::Steps { min: 0, max: 4 }, 0.0)
            .with_automation(Automation::ChangesLatency),
    ];
    const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);
    const DELAY: Param<i32> = Param::new(&PARAMETERS, 1);

    /// The input times the gain, plus the key's first channel; its gain reduction the gain's, in decibels, and its first
    /// meter's too.
    struct Keyed {
        reduction: f32,
    }

    impl Processor for Keyed {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let gain = block.value(GAIN) as f32;
            let key = block.key().map(|key| key[0]);
            for channel in block.channels() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = *sample * gain + key.map_or(0.0, |key| key[frame]);
                }
            }
            self.reduction = -20.0 * gain.log10();
        }

        fn gain_reduction(&self) -> f32 {
            self.reduction
        }

        fn meters(&self, values: &mut [f32]) {
            if let Some(first) = values.first_mut() {
                *first = self.reduction;
            }
        }

        fn reset(&mut self) {}
    }

    struct Tested {
        roles: Mutex<Vec<Role>>,
    }

    impl Plugin for Tested {
        const NAME: &'static str = "Tested";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const SIDECHAIN: bool = true;
        const METERS: &'static [Meter] = &[
            Meter::new("Gain", MeterKind::CompressorReduction),
            Meter::new("Output", MeterKind::Output),
        ];
        type Processor = Keyed;

        fn new() -> Self {
            Tested {
                roles: Mutex::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.value(DELAY) as u32
        }

        fn set_role(&self, role: Role) {
            self.roles
                .lock()
                .expect("no test thread panicked while holding the lock")
                .push(role);
        }
    }

    /// Notes whether an editor was open at the last block.
    struct Watching(Arc<AtomicBool>);

    impl Processor for Watching {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.store(block.editor_open(), Ordering::Relaxed);
        }

        fn reset(&mut self) {}
    }

    #[derive(Default)]
    struct Watched {
        open: Arc<AtomicBool>,
    }

    impl Plugin for Watched {
        const NAME: &'static str = "Watched";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Watching;

        fn new() -> Self {
            Self::default()
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Watching, PluginError> {
            Ok(Watching(Arc::clone(&self.open)))
        }
    }

    #[test]
    fn the_processor_learns_whether_the_test_has_an_editor_open() {
        let host = TestHost::<Watched>::new();
        host.activate(48_000.0, 8, ProcessMode::Realtime)
            .expect("the plugin activates");
        let told = || {
            host.process(&mut [&mut [0.0; 8], &mut [0.0; 8]], Transport::default());
            host.plugin().open.load(Ordering::Relaxed)
        };
        assert!(!told());
        host.set_editor_open(true);
        host.set_editor_open(true);
        assert!(told());
        host.set_editor_open(false);
        assert!(!told());
    }

    static RESETS: AtomicU32 = AtomicU32::new(0);

    /// Counts its resets in `RESETS`.
    struct Counting;

    impl Processor for Counting {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {
            RESETS.fetch_add(1, Ordering::Relaxed);
        }
    }

    struct Resetting;

    impl Plugin for Resetting {
        const NAME: &'static str = "Resetting";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Counting;

        fn new() -> Self {
            Resetting
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Counting, PluginError> {
            Ok(Counting)
        }
    }

    #[test]
    fn the_instance_s_editor_context_resets_its_processor_and_one_of_its_own_does_not() {
        let host = TestHost::<Resetting>::new();
        host.activate(48_000.0, 64, ProcessMode::Realtime).unwrap();
        let mut left = [0.0f32; 64];
        let mut process = || host.process(&mut [&mut left], Transport::default());
        process();
        let before = RESETS.load(Ordering::Relaxed);
        EditorContext::new(Arc::clone(host.parameters()), Rc::new(NoHost)).reset_processor();
        process();
        assert_eq!(RESETS.load(Ordering::Relaxed), before);
        host.editor_context().reset_processor();
        process();
        assert_eq!(RESETS.load(Ordering::Relaxed), before + 1);
        process();
        assert_eq!(RESETS.load(Ordering::Relaxed), before + 1);
    }

    #[test]
    fn a_built_block_is_as_its_builder_says_and_otherwise_a_plain_one() {
        let parameters = Parameters::new(&PARAMETERS);
        let mut left = [0.5f32; 4];
        let mut channels = [left.as_mut_slice()];
        let mut block = BlockBuilder::new(&mut channels, &parameters).build();
        assert_eq!(block.frames(), 4);
        assert!(!block.send(Event::new(0, Message::NoteOff(Note::new(0, 60, 0.0)))));
        assert_eq!(
            (block.key(), block.input().len(), block.events().len()),
            (None, 0, 0)
        );
        assert_eq!(block.delayed_input(0), &[] as &[f32]);
        assert!(block.aux_input(0).is_none() && block.aux_output(0).is_none());
        assert_eq!(*block.transport(), Transport::new());
        assert_eq!(block.mode(), ProcessMode::Realtime);
        assert!(!block.bypassed() && !block.starts_over());

        let key = [0.25f32; 4];
        let delayed = [0.1f32; 4];
        let (keys, delays) = ([key.as_slice()], [delayed.as_slice()]);
        let mut given = EventBuffer::new();
        given.push(Event::new(1, Message::NoteOn(Note::new(0, 60, 1.0))));
        let mut output = EventBuffer::new();
        let mut block = BlockBuilder::new(&mut channels, &parameters)
            .with_delayed_input(&delays)
            .with_key(Some(&keys))
            .with_input(&keys)
            .with_events(given.events())
            .with_output(&mut output)
            .with_transport(Transport::new().with_playing(true))
            .with_mode(ProcessMode::Offline)
            .with_bypassed(true)
            .with_starts_over(true)
            .build();
        assert_eq!(block.key().map(|key| key[0][0]), Some(0.25));
        assert_eq!((block.input().len(), block.events().len()), (1, 1));
        assert_eq!(block.delayed_input(0), &delayed);
        assert!(block.transport().playing());
        assert_eq!(block.mode(), ProcessMode::Offline);
        assert!(block.bypassed() && block.starts_over());
        let off = Event::new(2, Message::NoteOff(Note::new(0, 60, 0.0)));
        assert!(block.send(off));
        assert!(
            !block.send(off.with_output(1)),
            "an output the plugin has not"
        );
        assert_eq!(output.events().len(), 1);
        output.clear();
        let mut block = BlockBuilder::new(&mut channels, &parameters)
            .with_output(&mut output)
            .with_midi_outputs(&["Main", "Dry"])
            .build();
        assert!(block.send(off.with_output(1)) && !block.send(off.with_output(2)));
        assert_eq!(
            output.events().iter().collect::<Vec<_>>(),
            [off.with_output(1)]
        );

        let mut send = [0.0f32; 4];
        let mut sends = [send.as_mut_slice()];
        let mut aux_outputs = [None, Some(sends.as_mut_slice())];
        let aux_inputs = [Some(keys.as_slice())];
        let mut block = BlockBuilder::new(&mut channels, &parameters)
            .with_aux_inputs(&aux_inputs)
            .with_aux_outputs(&mut aux_outputs)
            .build();
        assert_eq!(block.aux_input(0).map(|input| input[0][0]), Some(0.25));
        assert!(block.aux_input(1).is_none() && block.aux_output(0).is_none());
        if let Some(output) = block.aux_output(1) {
            output[0][3] = 1.0;
        }
        assert_eq!(send, [0.0, 0.0, 0.0, 1.0]);

        let mut nothing: [&mut [f32]; 0] = [];
        let block = BlockBuilder::new(&mut nothing, &parameters)
            .with_frames(16)
            .build();
        assert_eq!(block.frames(), 16);
    }

    #[test]
    fn a_block_s_input_is_silent_where_each_of_its_samples_is_0() {
        let parameters = Parameters::new(&PARAMETERS);
        let (silence, mut last) = ([0.0f32; 4], [0.0f32; 4]);
        last[3] = 1e-9;
        // In place, the channels are the input, as they are now.
        let (mut left, mut right) = (silence, last);
        let mut channels = [left.as_mut_slice(), right.as_mut_slice()];
        let mut block = BlockBuilder::new(&mut channels, &parameters).build();
        assert!(!block.input_silent());
        block.channels()[1].fill(-0.0);
        assert!(block.input_silent());
        block.channels()[0][0] = 0.5;
        assert!(!block.input_silent());
        // With an input apart, or none, the channels are the output's alone.
        let inputs = [silence.as_slice(), last.as_slice()];
        for (input, silent) in [(&inputs[..], false), (&inputs[..1], true), (&[], true)] {
            let mut left = [0.5f32; 4];
            let mut channels = [left.as_mut_slice()];
            let block = BlockBuilder::new(&mut channels, &parameters)
                .with_input(input)
                .build();
            assert_eq!(block.input_silent(), silent);
        }
        let block = BlockBuilder::new(&mut [], &parameters).build();
        assert!(block.input_silent(), "without channels");
    }

    #[test]
    fn a_test_host_processes_blocks_with_the_key_and_reads_the_gain_reduction() {
        let host = TestHost::<Tested>::new().with_layout(Layout::Mono);
        host.set_role(Role::AudioSuite);
        assert_eq!(
            host.plugin()
                .roles
                .lock()
                .expect("no test thread panicked while holding the lock")
                .as_slice(),
            [Role::AudioSuite]
        );
        let mut samples = [1.0f32; 4];
        // Not active: nothing is processed.
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(samples, [1.0; 4]);
        assert_eq!(host.meters(), [0.0, 0.0]);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Offline).ok(),
            Some(0)
        );
        host.change_at(GAIN, 0, 0.5);
        let key = [0.25f32; 4];
        host.process_keyed(&mut [&mut samples], Some(&[&key]), Transport::default());
        assert_eq!(samples, [0.75; 4]);
        assert!((host.gain_reduction() - 6.02).abs() < 0.01);
        // The meter the processor gives, and the other left at 0.
        assert_eq!(host.meters(), [host.gain_reduction(), 0.0]);
        // The editor's context reads the set-up and the latency.
        let context = host.editor_context();
        assert_eq!(context.latency(), Some(0));
        assert_eq!(
            context.setup().map(|setup| setup.layout),
            Some(Layout::Mono)
        );
    }

    /// Inverts its input, 4 samples later.
    struct Inverting;

    impl Processor for Inverting {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for frame in 0..block.frames() {
                let sample = block.delayed_input(0)[frame];
                block.channels()[0][frame] = -sample;
            }
        }

        fn reset(&mut self) {}
    }

    struct Inverts;

    impl Plugin for Inverts {
        const NAME: &'static str = "Inverts";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Inverting;

        fn new() -> Self {
            Inverts
        }

        fn processor(&self, _: &Setup, _: &Parameters) -> Result<Inverting, PluginError> {
            Ok(Inverting)
        }

        fn latency(&self, _: &Setup, _: &Parameters) -> u32 {
            4
        }
    }

    #[test]
    fn a_bypass_follows_the_input_it_came_with_through_the_latency_but_in_audiosuite() {
        const BYPASS: Param<bool> = Param::bypass(Inverts::PARAMETERS);
        for (role, expected) in [
            // Bypassed from frame 3 to 6 of the input, which is out 4 later.
            (
                Role::Insert,
                [0., 0., 0., 0., -1., -1., -1., 1., 1., 1., -1., -1.],
            ),
            (
                Role::AudioSuite,
                [0., 0., 0., 0., 1., 1., -1., -1., -1., -1., -1., -1.],
            ),
        ] {
            let host = TestHost::<Inverts>::new().with_layout(Layout::Mono);
            host.set_role(role);
            // The crossfade takes one sample at 100 Hz.
            assert_eq!(
                host.activate(100.0, 64, ProcessMode::Realtime).ok(),
                Some(4)
            );
            host.change_at(BYPASS, 3, 1.0);
            host.change_at(BYPASS, 6, 0.0);
            let mut samples = [1.0f32; 12];
            host.process(&mut [&mut samples], Transport::default());
            assert_eq!(samples, expected, "{role:?}");
        }
    }

    /// Writes its auxiliary output with its auxiliary input where the host gives one, and otherwise with the main
    /// input, which it leaves as it is.
    struct Sending;

    impl Processor for Sending {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            assert!(block.aux_input(1).is_none() && block.aux_output(1).is_none());
            let source = block.aux_input(0);
            let frames = block.frames();
            let (channels, outputs) = block.channels_and_aux_outputs();
            let Some(output) = outputs[0].as_deref_mut() else {
                return;
            };
            for channel in 0..2 {
                for frame in 0..frames {
                    output[channel][frame] =
                        source.map_or(channels[channel][frame], |source| source[channel][frame]);
                }
            }
        }

        fn reset(&mut self) {}
    }

    struct Sends;

    impl Plugin for Sends {
        const NAME: &'static str = "Sends";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[Layout::Stereo];
        const AUX_INPUTS: &'static [AuxBus] = &[AuxBus::new("Return", Layout::Stereo)];
        const AUX_OUTPUTS: &'static [AuxBus] = &[AuxBus::new("Send", Layout::Stereo)];
        type Processor = Sending;

        fn new() -> Self {
            Sends
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Sending, PluginError> {
            Ok(Sending)
        }
    }

    #[test]
    fn an_auxiliary_output_carries_what_the_processor_writes_in_step_with_the_block() {
        let host = TestHost::<Sends>::new();
        // Blocks longer than the most, as a host's in spans.
        assert!(host.activate(48_000.0, 4, ProcessMode::Realtime).is_ok());
        let input: [f32; 12] = std::array::from_fn(|frame| frame as f32);
        let ret: [f32; 12] = std::array::from_fn(|frame| -(frame as f32));
        let (mut left, mut right) = (input, input);
        let (mut send_left, mut send_right) = ([9.0f32; 12], [9.0f32; 12]);
        let mut sends = [send_left.as_mut_slice(), send_right.as_mut_slice()];
        let returns = [ret.as_slice(), ret.as_slice()];
        host.process_with_aux(
            &mut [&mut left, &mut right],
            None,
            &[Some(&returns)],
            &mut [Some(&mut sends)],
            Transport::default(),
        );
        assert_eq!(
            (send_left, send_right),
            (ret, ret),
            "the auxiliary input, not delayed"
        );
        assert_eq!((left, right), (input, input));
        // Without an auxiliary input, or with one of fewer channels than its layout's, the main input.
        for returns in [None, Some(&returns[..1])] {
            let (mut left, mut right) = (input, input);
            let (mut send_left, mut send_right) = ([9.0f32; 12], [9.0f32; 12]);
            let mut sends = [send_left.as_mut_slice(), send_right.as_mut_slice()];
            host.process_with_aux(
                &mut [&mut left, &mut right],
                None,
                &[returns],
                &mut [Some(&mut sends)],
                Transport::default(),
            );
            assert_eq!((send_left, send_right), (input, input));
        }
        // An output the host does not take, or one of fewer channels than its layout's, is left as it is.
        let mut send_left = [9.0f32; 12];
        let mut sends = [send_left.as_mut_slice()];
        host.process_with_aux(
            &mut [&mut left, &mut right],
            None,
            &[],
            &mut [Some(&mut sends)],
            Transport::default(),
        );
        assert_eq!(send_left, [9.0; 12]);
        host.process(&mut [&mut left, &mut right], Transport::default());
    }

    #[test]
    fn a_bypassed_plugin_s_auxiliary_outputs_are_silent_and_crossfade_as_it_switches() {
        let host = TestHost::<Sends>::new();
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let bypass = host.parameters().bypass_index();
        let play = || {
            let (mut left, mut right) = ([1.0f32; 960], [1.0f32; 960]);
            let (mut send_left, mut send_right) = ([9.0f32; 960], [9.0f32; 960]);
            let mut sends = [send_left.as_mut_slice(), send_right.as_mut_slice()];
            host.process_with_aux(
                &mut [&mut left, &mut right],
                None,
                &[],
                &mut [Some(&mut sends)],
                Transport::default(),
            );
            assert_eq!(send_left, send_right);
            send_left
        };
        assert_eq!(play(), [1.0; 960]);
        // The crossfade takes 10 ms: 480 frames at 48 kHz.
        host.change_at(bypass, 0, 1.0);
        let fading = play();
        assert!(
            fading[..479]
                .iter()
                .all(|&sample| sample > 0.0 && sample < 1.0)
        );
        assert!(fading[479..].iter().all(|&sample| sample == 0.0));
        assert_eq!(play(), [0.0; 960]);
        host.change_at(bypass, 0, 0.0);
        let fading = play();
        assert!(
            fading[..479]
                .iter()
                .all(|&sample| sample > 0.0 && sample < 1.0)
        );
        assert!(fading[479..].iter().all(|&sample| sample == 1.0));
    }

    /// `Tested`'s processor, without a key input.
    struct Unkeyed;

    impl Plugin for Unkeyed {
        const NAME: &'static str = "Unkeyed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Keyed;

        fn new() -> Self {
            Unkeyed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }
    }

    #[test]
    fn a_plugin_without_a_key_input_gets_no_key() {
        let host = TestHost::<Unkeyed>::new().with_layout(Layout::Mono);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(0)
        );
        let mut samples = [1.0f32; 4];
        let key = [0.25f32; 4];
        host.process_keyed(&mut [&mut samples], Some(&[&key]), Transport::default());
        assert_eq!(samples, [1.0; 4]);
    }

    const PRESETS: [Preset; 1] = [Preset::new(
        "half",
        "Half",
        &[("gain", 0.5), ("delay", 2.0)],
    )];

    /// `Tested`'s processor, its gain starting at a quarter as a user's default preset would set it, with a factory
    /// preset, its latency the delay's, and no state of its own it takes back.
    struct Started;

    impl Plugin for Started {
        const NAME: &'static str = "Started";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const PRESETS: &'static [Preset] = &PRESETS;
        type Processor = Keyed;

        fn new() -> Self {
            Started
        }

        fn initial_values(&self, parameters: &Parameters) {
            parameters.set_value(GAIN, 0.25);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.value(DELAY) as u32
        }

        fn restore(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            Err("the test plugin takes back no state of its own".into())
        }
    }

    #[test]
    fn a_test_host_sets_processing_up_as_an_offline_edit_or_a_preview_once_told() {
        let told = |host: TestHost<Started>| {
            assert!(host.activate(48_000.0, 64, ProcessMode::Offline).is_ok());
            host.editor_context()
                .setup()
                .map(|setup| (setup.offline_edit, setup.preview))
        };
        let host = || TestHost::<Started>::at_defaults().with_layout(Layout::Mono);
        assert_eq!(told(host()), Some((false, false)));
        assert_eq!(told(host().with_offline_edit(true)), Some((true, false)));
        assert_eq!(told(host().with_preview(true)), Some((false, true)));
    }

    #[test]
    fn a_test_host_at_the_defaults_skips_the_plugin_s_initial_values() {
        assert_eq!(TestHost::<Started>::new().parameters().value(GAIN), 0.25);
        assert_eq!(
            TestHost::<Started>::at_defaults().parameters().value(GAIN),
            1.0
        );
    }

    #[test]
    fn a_test_host_processes_while_the_test_holds_the_plugin() {
        let host = TestHost::<Started>::at_defaults().with_layout(Layout::Mono);
        // Held across the processing, as a test holds the meters a plugin shows.
        let parameters = host.parameters();
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        host.change_at(GAIN, 2, 0.5);
        let mut samples = [1.0f32; 4];
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(samples, [1.0, 1.0, 0.5, 0.5]);
        assert_eq!(parameters.value(GAIN), 0.5);
        host.deactivate();
        assert!(!host.is_active());
    }

    #[test]
    fn a_test_host_modulates_a_modulatable_parameter_while_active() {
        let host = TestHost::<Started>::at_defaults().with_layout(Layout::Mono);
        // Not active, nothing is modulated.
        host.modulate_at(GAIN, 0, -0.5);
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let mut samples = [1.0f32; 4];
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(samples, [1.0; 4]);
        host.modulate_at(GAIN, 2, -0.5);
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(samples, [1.0, 1.0, 0.5, 0.5]);
        assert_eq!(host.parameters().value(GAIN), 1.0);
    }

    const LEVEL_AND_GAIN: [Parameter; 3] = [
        Parameter::new("level", "Level", Range::Linear { min: 0.0, max: 1.0 }, 0.0).read_only(),
        Parameter::new("gain", "Gain", Range::Linear { min: 0.0, max: 1.0 }, 0.0),
        Parameter::new("view", "View", Range::Linear { min: 0.0, max: 1.0 }, 0.0).hidden(),
    ];
    const LEVEL: Param<f64> = Param::new(&LEVEL_AND_GAIN, 0);
    const VIEW: Param<f64> = Param::new(&LEVEL_AND_GAIN, 2);

    /// Shows the first sample of each block, and what the block then reads, in its first two samples.
    struct Showing;

    impl Processor for Showing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let level = f64::from(block.channels()[0][0]);
            block.show(LEVEL, level / 2.0);
            block.show(LEVEL, level);
            let read = block.value(LEVEL) as f32;
            block.channels()[0][1] = read;
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Showing {
        const NAME: &'static str = "Showing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LEVEL_AND_GAIN;
        const LAYOUTS: &'static [Layout] = &[Layout::Mono];
        type Processor = Showing;

        fn new() -> Self {
            Showing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Showing, PluginError> {
            Ok(Showing)
        }
    }

    #[test]
    fn a_value_the_processor_shows_is_the_parameter_s_and_no_one_else_sets_it() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Showing>::new()
            .with_layout(Layout::Mono)
            .with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        host.activate(48_000.0, 4, ProcessMode::Realtime)
            .expect("the processor is made");
        let mut channel = [0.25; 4];
        host.process(&mut [&mut channel], Transport::default());
        assert_eq!(host.parameters().value(LEVEL), 0.25, "the last shown");
        assert_eq!(channel[1], 0.25, "the block reads it");
        // A host's change of it splits no block.
        host.change_at(LEVEL, 2, 1.0);
        let mut channel = [0.5; 4];
        host.process(&mut [&mut channel], Transport::default());
        assert_eq!(channel, [0.5; 4]);
        let context = host.editor_context();
        context.edit(LEVEL, 1.0);
        assert!(!context.open_host_menu(LEVEL, 0.0, 0.0));
        context.apply_settings(&context.settings());
        assert_eq!(host.parameters().value(LEVEL), 0.5);
        assert_eq!(recording.take(), []);
    }

    #[test]
    fn a_hidden_parameter_is_the_editor_s_a_preset_s_and_a_state_s_and_not_the_host_s() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Showing>::new()
            .with_layout(Layout::Mono)
            .with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        host.change_at(VIEW, 0, 1.0);
        host.activate(48_000.0, 4, ProcessMode::Realtime)
            .expect("the processor is made");
        host.change_at(VIEW, 0, 1.0);
        host.change_at(VIEW, 2, 1.0);
        host.process(&mut [&mut [0.0; 4]], Transport::default());
        assert_eq!(host.parameters().value(VIEW), 0.0);
        let saved = host.save(StateKind::Project);
        let context = host.editor_context();
        context.begin(VIEW);
        context.set_value(VIEW, 0.5);
        assert_eq!(host.parameters().value(VIEW), 0.5);
        assert_eq!(host.take_notices(), []);
        context.end(VIEW);
        assert_eq!(host.take_notices(), [Notice::State]);
        assert!(!context.open_host_menu(VIEW, 0.0, 0.0));
        assert!(!host.state_matches(&saved, StateKind::Project));
        assert_eq!(recording.take(), []);
        context.apply_preset(&Preset::new("wide", "Wide", &[("view", 1.0)]));
        assert_eq!(host.parameters().value(VIEW), 1.0);
        assert_eq!(host.take_notices(), [Notice::State]);
        let told = recording.take();
        assert!(!told.contains(&HostEdit::Begin(VIEW.index())), "{told:?}");
        host.restore(&saved, StateKind::Project)
            .expect("the state is the plugin's");
        assert_eq!(host.parameters().value(VIEW), 0.0);
    }

    #[test]
    fn a_recording_host_records_the_edits_applied_presets_and_requests() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Started>::at_defaults()
            .with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        let context = host.editor_context();
        context.edit(GAIN, 0.75);
        assert!(!context.request_resize(400.0, 300.0));
        context.apply_preset(&PRESETS[0]);
        context.request_render();
        assert_eq!(
            recording.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.75),
                HostEdit::End(0),
                HostEdit::Resize(400.0, 300.0),
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0),
                HostEdit::Begin(1),
                HostEdit::Perform(1, 0.5),
                HostEdit::End(1),
                HostEdit::FinishGroup,
                HostEdit::PresetApplied("half"),
                HostEdit::Render,
            ]
        );
        assert!(recording.take().is_empty());
    }

    #[test]
    fn a_host_is_asked_for_the_buses_the_plugin_has_and_for_its_editor() {
        let recording = Rc::new(RecordingHost::default());
        let host = || Rc::clone(&recording) as Rc<dyn HostEdits>;
        let asked = |context: &EditorContext| {
            context.request_sidechain(true);
            context.request_aux(AuxDirection::Input, 0, true);
            context.request_aux(AuxDirection::Output, 0, false);
            context.request_aux(AuxDirection::Output, 1, true);
            recording.take()
        };
        let sends = TestHost::<Sends>::new().with_host(host());
        assert_eq!(
            asked(&sends.editor_context()),
            [
                HostEdit::Aux(AuxDirection::Input, 0, true),
                HostEdit::Aux(AuxDirection::Output, 0, false),
            ]
        );
        let keyed = TestHost::<Tested>::new().with_host(host());
        assert_eq!(asked(&keyed.editor_context()), [HostEdit::Sidechain(true)]);
        assert!(!keyed.editor_context().request_open_editor());
        assert_eq!(recording.take(), [HostEdit::OpenEditor]);
    }

    #[test]
    fn only_a_plugin_that_declares_it_asks_the_host_to_play() {
        let recording = Rc::new(RecordingHost::default());
        let host = || Rc::clone(&recording) as Rc<dyn HostEdits>;
        let undeclared = TestHost::<Started>::new().with_host(host());
        undeclared
            .editor_context()
            .request_transport(TransportRequest::Start);
        assert!(recording.take().is_empty());
        let declared = TestHost::<Remote>::new().with_host(host());
        declared
            .editor_context()
            .request_transport(TransportRequest::Stop);
        assert_eq!(
            recording.take(),
            [HostEdit::Transport(TransportRequest::Stop)]
        );
    }

    /// Keeps the `ParameterEdits` it is given, noting whether it had them before its initial values.
    struct Remote {
        edits: OnceLock<ParameterEdits>,
        edits_before_initial_values: AtomicBool,
    }

    impl Plugin for Remote {
        const NAME: &'static str = "Remote";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const REQUESTS_TRANSPORT: bool = true;
        type Processor = Keyed;

        fn new() -> Self {
            Remote {
                edits: OnceLock::new(),
                edits_before_initial_values: AtomicBool::new(false),
            }
        }

        fn set_parameter_edits(&self, edits: ParameterEdits) {
            let _ = self.edits.set(edits);
        }

        fn initial_values(&self, _parameters: &Parameters) {
            self.edits_before_initial_values
                .store(self.edits.get().is_some(), Ordering::Relaxed);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }
    }

    #[test]
    fn a_plugin_s_edits_from_another_thread_reach_the_host_and_join_the_editor_s_gesture() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Remote>::new().with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        assert!(
            host.plugin()
                .edits_before_initial_values
                .load(Ordering::Relaxed)
        );
        let edits = host.plugin().edits.get().cloned().expect("the test panics");
        let remote = edits.clone();
        std::thread::spawn(move || remote.edit(GAIN, 0.5))
            .join()
            .expect("the test panics");
        assert_eq!(host.parameters().value(GAIN), 0.5, "at once");
        assert!(recording.take().is_empty(), "the host is told later");
        host.tell_edits();
        assert_eq!(
            recording.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0)
            ]
        );
        let context = host.editor_context();
        context.begin(GAIN);
        edits.edit(GAIN, 0.25);
        host.tell_edits();
        context.end(GAIN);
        assert_eq!(
            recording.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.25),
                HostEdit::End(0)
            ],
            "the editor's gesture holds the plugin's value"
        );
        drop(context);
        drop(host);
        edits.edit(GAIN, 1.0);
    }

    #[test]
    fn settings_applied_are_not_overtaken_by_a_plugin_s_edit_that_waited() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Remote>::new().with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        let edits = host.plugin().edits.get().cloned().expect("it has edits");
        let context = host.editor_context();
        let settings = context.settings();
        let before = host.parameters().normalized(GAIN);
        edits.edit(GAIN, if before == 0.5 { 0.25 } else { 0.5 });
        // The host gives back the value it knows, which is the settings', before it is told the plugin's.
        host.parameters().set_normalized(GAIN, before);
        context.apply_settings(&settings);
        host.tell_edits();
        assert_eq!(host.parameters().normalized(GAIN), before);
        assert_eq!(
            recording.take(),
            [
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::Perform(0, before),
                HostEdit::End(0),
                HostEdit::FinishGroup
            ],
            "the settings' value alone"
        );
        context.apply_settings(&settings);
        assert_eq!(recording.take(), [], "nothing waits");
    }

    const SAMPLED: [Preset; 3] = [
        Preset::new("kick", "Kick", &[("gain", 0.5)]),
        Preset::new("newer-kick", "Newer kick", &[("gain", 0.25)]),
        Preset::new("plain", "Plain", &[("gain", 0.75)]),
    ];

    /// Keeps bytes beside its first two factory presets' values, refuses bytes that start with "newer", as a newer
    /// version's, and notes each state it takes back with the gain the parameters have then.
    struct Sampled {
        parameters: OnceLock<Arc<Parameters>>,
        saving: Mutex<Vec<u8>>,
        restored: Mutex<Vec<(Vec<u8>, StateKind, f64)>>,
    }

    impl Plugin for Sampled {
        const NAME: &'static str = "Sampled";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const PRESETS: &'static [Preset] = &SAMPLED;
        type Processor = Keyed;

        fn new() -> Self {
            Sampled {
                parameters: OnceLock::new(),
                saving: Mutex::default(),
                restored: Mutex::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            self.saving
                .lock()
                .expect("no test thread panicked while holding the lock")
                .clone()
        }

        fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            if bytes.starts_with(b"newer") {
                return Err("the test plugin takes back no newer version's state".into());
            }
            Ok(())
        }

        fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
            let gain = self
                .parameters
                .get()
                .map_or(f64::NAN, |parameters| parameters.value(GAIN));
            self.restored
                .lock()
                .expect("no test thread panicked while holding the lock")
                .push((bytes.to_vec(), kind, gain));
            if bytes == b"kick"
                && let Some(parameters) = self.parameters.get()
            {
                parameters.set_value(DELAY, 3);
            }
            Ok(())
        }

        fn preset_state(&self, preset: usize) -> Option<Vec<u8>> {
            match preset {
                0 => Some(b"kick".to_vec()),
                1 => Some(b"newer kick".to_vec()),
                _ => None,
            }
        }
    }

    /// A `Sampled` at its defaults, its edits reaching `recording`.
    fn sampled(recording: &Rc<RecordingHost>) -> TestHost<Sampled> {
        let host =
            TestHost::<Sampled>::at_defaults().with_host(Rc::clone(recording) as Rc<dyn HostEdits>);
        let _ = host.plugin().parameters.set(Arc::clone(host.parameters()));
        host
    }

    fn restored(host: &TestHost<Sampled>) -> Vec<(Vec<u8>, StateKind, f64)> {
        std::mem::take(
            &mut *host
                .plugin()
                .restored
                .lock()
                .expect("no test thread panicked while holding the lock"),
        )
    }

    #[test]
    fn a_factory_preset_s_bytes_are_taken_back_after_its_values() {
        let recording = Rc::new(RecordingHost::default());
        let host = sampled(&recording);
        assert!(host.apply_preset(0));
        assert_eq!(host.parameters().value(GAIN), 0.5);
        assert_eq!(
            restored(&host),
            [(b"kick".to_vec(), StateKind::Preset, 0.5)]
        );
        assert_eq!(host.parameters().value(DELAY), 3, "the bytes' own delay");
        assert!(host.apply_preset(2));
        assert_eq!(host.parameters().value(GAIN), 0.75);
        assert!(restored(&host).is_empty(), "a preset of values alone");
        host.editor_context().apply_preset(&SAMPLED[0]);
        assert_eq!(
            recording.take(),
            [
                HostEdit::StartGroup,
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.5),
                HostEdit::End(0),
                HostEdit::Begin(1),
                HostEdit::End(1),
                HostEdit::Begin(1),
                HostEdit::Perform(1, 0.75),
                HostEdit::End(1),
                HostEdit::FinishGroup,
                HostEdit::PresetApplied("kick"),
            ],
            "the delay the bytes set is told after the preset's values"
        );
        assert_eq!(
            restored(&host),
            [(b"kick".to_vec(), StateKind::Preset, 0.5)]
        );
        // A preset of a factory preset's id and other values is not it.
        host.editor_context()
            .apply_preset(&Preset::new("kick", "Kick", &[("gain", 0.25)]));
        assert_eq!(host.parameters().value(GAIN), 0.25);
        assert!(restored(&host).is_empty());
    }

    #[test]
    fn a_factory_preset_whose_bytes_the_plugin_refuses_changes_nothing() {
        let recording = Rc::new(RecordingHost::default());
        let host = sampled(&recording);
        assert!(!host.apply_preset(1));
        host.editor_context().apply_preset(&SAMPLED[1]);
        assert_eq!(host.parameters().value(GAIN), 1.0);
        assert!(recording.take().is_empty(), "the host is told nothing");
        assert!(restored(&host).is_empty());
    }

    #[test]
    fn a_state_the_plugin_refuses_changes_nothing_and_one_it_takes_comes_after_the_values() {
        let recording = Rc::new(RecordingHost::default());
        let saved = sampled(&recording);
        saved.parameters().set_value(GAIN, 0.25);
        *saved
            .plugin()
            .saving
            .lock()
            .expect("no test thread panicked while holding the lock") = b"newer".to_vec();
        let newer = saved.save(StateKind::Project);
        *saved
            .plugin()
            .saving
            .lock()
            .expect("no test thread panicked while holding the lock") = b"mine".to_vec();
        let mine = saved.save(StateKind::Project);
        let host = sampled(&recording);
        assert!(host.restore(&newer, StateKind::Project).is_err());
        assert!(matches!(
            host.take_back(&newer, StateKind::Preset),
            TakenBack::Nothing(_)
        ));
        assert_eq!(host.parameters().value(GAIN), 1.0);
        assert!(restored(&host).is_empty());
        assert!(host.restore(&mine, StateKind::Project).is_ok());
        assert_eq!(
            restored(&host),
            [(b"mine".to_vec(), StateKind::Project, 0.25)]
        );
    }

    /// Saves `v` and its state version, takes the bytes of an earlier version to its own by putting the version they
    /// came from before them, but for bytes `broken`, checks that it is given its own or migrated bytes alone, and
    /// notes the bytes of each state it takes back.
    struct Versioned<const V: u32> {
        saving: Mutex<Vec<u8>>,
        restored: Mutex<Vec<Vec<u8>>>,
    }

    impl<const V: u32> Plugin for Versioned<V> {
        const NAME: &'static str = "Versioned";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const STATE_VERSION: u32 = V;
        type Processor = Keyed;

        fn new() -> Self {
            Versioned {
                saving: Mutex::new(format!("v{V}").into_bytes()),
                restored: Mutex::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            self.saving
                .lock()
                .expect("no test thread panicked while holding the lock")
                .clone()
        }

        fn migrate(
            &self,
            from: u32,
            bytes: &[u8],
            _kind: StateKind,
        ) -> Result<Vec<u8>, PluginError> {
            if bytes == b"broken" {
                return Err("the test plugin takes no broken state to its version".into());
            }
            Ok([format!("from {from}: ").as_bytes(), bytes].concat())
        }

        fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            if bytes.starts_with(b"from ") || bytes == format!("v{V}").as_bytes() {
                Ok(())
            } else {
                Err("the test plugin takes no broken state to its version".into())
            }
        }

        fn restore(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            self.restored
                .lock()
                .expect("no test thread panicked while holding the lock")
                .push(bytes.to_vec());
            Ok(())
        }
    }

    #[test]
    fn a_state_of_an_earlier_version_is_migrated_and_one_of_a_newer_refused() {
        let unversioned = TestHost::<Versioned<0>>::at_defaults();
        unversioned.parameters().set_value(GAIN, 0.25);
        let first = TestHost::<Versioned<1>>::at_defaults().save(StateKind::Project);
        let host = TestHost::<Versioned<2>>::at_defaults();
        assert!(
            host.restore(&unversioned.save(StateKind::Project), StateKind::Project)
                .is_ok()
        );
        assert_eq!(host.parameters().value(GAIN), 0.25);
        assert!(host.restore(&first, StateKind::Preset).is_ok());
        assert_eq!(
            *host
                .plugin()
                .restored
                .lock()
                .expect("no test thread panicked while holding the lock"),
            [b"from 0: v0".to_vec(), b"from 1: v1".to_vec()]
        );
        assert!(!host.state_matches(&first, StateKind::Project));
        *host
            .plugin()
            .saving
            .lock()
            .expect("no test thread panicked while holding the lock") = b"from 1: v1".to_vec();
        assert!(
            host.state_matches(&first, StateKind::Project),
            "the migrated bytes are compared"
        );

        let newer = TestHost::<Versioned<3>>::at_defaults();
        newer.parameters().set_value(GAIN, 0.5);
        let newer = newer.save(StateKind::Project);
        let TakenBack::Nothing(error) = host.take_back(&newer, StateKind::Project) else {
            panic!("a newer version's state is refused");
        };
        assert_eq!(
            error.downcast_ref::<StateError>(),
            Some(&StateError::NewerPluginVersion(3))
        );
        assert_eq!(
            host.parameters().value(GAIN),
            1.0,
            "the parameters are left alone"
        );
        *unversioned
            .plugin()
            .saving
            .lock()
            .expect("no test thread panicked while holding the lock") = b"broken".to_vec();
        let broken = unversioned.save(StateKind::Project);
        assert!(matches!(
            host.take_back(&broken, StateKind::Project),
            TakenBack::Nothing(_)
        ));
        assert_eq!(host.parameters().value(GAIN), 1.0, "nothing changed");
        assert_eq!(
            host.plugin()
                .restored
                .lock()
                .expect("no test thread panicked while holding the lock")
                .len(),
            2
        );
    }

    /// Adds each channel's index to it, and the key's channel of the same index, where the key has one.
    struct Marked;

    impl Processor for Marked {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let key = block.key();
            for (index, channel) in block.channels().iter_mut().enumerate() {
                let keyed = key.and_then(|key| key.get(index));
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample += index as f32 + keyed.map_or(0.0, |keyed| keyed[frame]);
                }
            }
        }

        fn reset(&mut self) {}
    }

    /// Takes 5.1, 7.1.4 and 9.1.6 and a key, lags by the delay, and has no processor for 9.1.6 with a 5.1 key.
    struct Surround;

    impl Plugin for Surround {
        const NAME: &'static str = "Surround";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const LAYOUTS: &'static [Layout] =
            &[Layout::Surround51, Layout::Surround714, Layout::Surround916];
        const SIDECHAIN: bool = true;
        type Processor = Marked;

        fn new() -> Self {
            Surround
        }

        fn processor(
            &self,
            setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Marked, PluginError> {
            if (setup.layout, setup.key) == (Layout::Surround916, Some(Layout::Surround51)) {
                return Err("the test plugin has no processor for the layout".into());
            }
            Ok(Marked)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.value(DELAY) as u32
        }
    }

    #[test]
    fn a_surround_key_reaches_the_processor_in_its_layout() {
        let host = TestHost::<Surround>::new()
            .with_layout(Layout::Surround51)
            .with_key(Layout::Surround51);
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        assert_eq!(
            host.editor_context().setup().and_then(|setup| setup.key),
            Some(Layout::Surround51)
        );
        let key: Vec<[f32; 4]> = (0..6).map(|index| [10.0 * index as f32; 4]).collect();
        let key: Vec<&[f32]> = key.iter().map(|channel| &channel[..]).collect();
        let mut samples = [[1.0f32; 4]; 6];
        let mut channels: Vec<&mut [f32]> =
            samples.iter_mut().map(|channel| &mut channel[..]).collect();
        host.process_keyed(&mut channels, Some(&key), Transport::default());
        for (index, channel) in samples.iter().enumerate() {
            assert_eq!(*channel, [1.0 + 11.0 * index as f32; 4], "channel {index}");
        }
    }

    #[test]
    #[should_panic(expected = "does not take the layout")]
    fn a_layout_the_plugin_does_not_take_is_refused() {
        let _host = TestHost::<Surround>::new().with_layout(Layout::Stereo);
    }

    #[test]
    #[should_panic(expected = "does not take the key layout")]
    fn a_key_layout_the_plugin_does_not_take_is_refused() {
        let _host = TestHost::<Surround>::new().with_key(Layout::Lcr);
    }

    #[test]
    #[should_panic(expected = "does not take the key layout")]
    fn a_plugin_without_a_key_input_takes_no_key_layout() {
        let _host = TestHost::<Unkeyed>::new().with_key(Layout::Mono);
    }

    #[test]
    fn a_layout_the_processor_refuses_does_not_start_processing() {
        let host = TestHost::<Surround>::new()
            .with_layout(Layout::Surround916)
            .with_key(Layout::Surround51);
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_err());
        assert!(!host.is_active());
    }

    /// Sets its gain to 0.75 each time the host's main thread calls it, and asks for another call from within one while
    /// `again` is set.
    struct Errand {
        notifier: OnceLock<HostNotifier>,
        again: AtomicBool,
        runs: Arc<AtomicU32>,
    }

    impl Plugin for Errand {
        const NAME: &'static str = "Errand";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        type Processor = Keyed;

        fn new() -> Self {
            Errand {
                notifier: OnceLock::new(),
                again: AtomicBool::new(false),
                runs: Arc::default(),
            }
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.notifier.set(notifier);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed { reduction: 0.0 })
        }

        fn on_main_thread(&self, context: &EditorContext) {
            self.runs.fetch_add(1, Ordering::Relaxed);
            context.edit(GAIN, 0.75);
            if self.again.load(Ordering::Relaxed)
                && let Some(notifier) = self.notifier.get()
            {
                notifier.call_on_main_thread();
            }
        }
    }

    #[test]
    fn a_test_sees_the_progresses_the_plugin_runs() {
        let host = TestHost::<Errand>::new();
        let notifier = host.plugin().notifier.get();
        let notifier = notifier.expect("the test panics");
        let samples = notifier.start_progress(ProgressKind::StateRestoration, "Samples");
        samples.set(0.5);
        assert_eq!(
            host.progresses(),
            [RunningProgress {
                kind: ProgressKind::StateRestoration,
                description: "Samples".to_owned(),
                done: 0.5,
            }]
        );
        assert!(host.take_notices().is_empty(), "it is no notice");
        drop(samples);
        assert!(host.progresses().is_empty());
    }

    #[test]
    fn a_call_on_the_main_thread_comes_once_with_a_context_that_edits_and_not_within_itself() {
        let recording = Rc::new(RecordingHost::default());
        let host = TestHost::<Errand>::new().with_host(Rc::clone(&recording) as Rc<dyn HostEdits>);
        assert!(!host.call_main_thread(), "none was asked for");
        let runs = Arc::clone(&host.plugin().runs);
        let notifier = host
            .plugin()
            .notifier
            .get()
            .cloned()
            .expect("the test panics");
        let asking = notifier.clone();
        std::thread::spawn(move || {
            asking.call_on_main_thread();
            asking.call_on_main_thread();
        })
        .join()
        .expect("the test panics");
        assert_eq!(runs.load(Ordering::Relaxed), 0, "not from another thread");
        assert!(host.call_main_thread());
        assert_eq!(runs.load(Ordering::Relaxed), 1);
        assert_eq!(
            recording.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 0.75),
                HostEdit::End(0)
            ]
        );
        assert!(!host.call_main_thread());

        host.plugin().again.store(true, Ordering::Relaxed);
        notifier.call_on_main_thread();
        assert!(host.call_main_thread());
        assert_eq!(runs.load(Ordering::Relaxed), 2, "not within itself");
        host.plugin().again.store(false, Ordering::Relaxed);
        assert!(host.call_main_thread());
        assert_eq!(runs.load(Ordering::Relaxed), 3);

        drop(host);
        notifier.call_on_main_thread();
        assert_eq!(
            runs.load(Ordering::Relaxed),
            3,
            "none once the instance is gone"
        );
    }

    /// A delay the user sets beside its parameters, and a command, a parameter, that the audio thread takes to set it.
    struct Commanded {
        notifier: OnceLock<HostNotifier>,
        delay: Arc<AtomicU32>,
        notified_before_initial_values: AtomicBool,
    }

    const COMMAND: [Parameter; 1] = [Parameter::new("command", "Command", Range::Toggle, 0.0)];

    struct Commanding {
        notifier: HostNotifier,
        delay: Arc<AtomicU32>,
    }

    impl Processor for Commanding {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            if block.plain(0usize) >= 0.5 {
                self.delay.store(64, Ordering::Relaxed);
                self.notifier.notify(Notice::Latency);
            }
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Commanded {
        const NAME: &'static str = "Commanded";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &COMMAND;
        type Processor = Commanding;

        fn new() -> Self {
            Commanded {
                notifier: OnceLock::new(),
                delay: Arc::default(),
                notified_before_initial_values: AtomicBool::new(false),
            }
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.notifier.set(notifier);
        }

        fn initial_values(&self, _parameters: &Parameters) {
            self.notified_before_initial_values
                .store(self.notifier.get().is_some(), Ordering::Relaxed);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Commanding, PluginError> {
            Ok(Commanding {
                notifier: self.notifier.get().cloned().unwrap_or_default(),
                delay: Arc::clone(&self.delay),
            })
        }

        fn latency(&self, _setup: &Setup, _parameters: &Parameters) -> u32 {
            self.delay.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn a_latency_the_audio_thread_changes_is_told_through_the_notifier() {
        let host = TestHost::<Commanded>::new();
        assert!(
            host.plugin()
                .notified_before_initial_values
                .load(Ordering::Relaxed)
        );
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(0)
        );
        let mut samples = [0.0f32; 64];
        host.process(&mut [&mut samples], Transport::default());
        assert!(host.take_notices().is_empty());
        host.parameters().set_plain(0usize, 1.0);
        host.process(&mut [&mut samples], Transport::default());
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(host.take_notices(), [Notice::Latency], "told once");
        assert!(host.take_notices().is_empty());
        assert!(host.update_latency());
        assert_eq!(host.latency(), 64);
    }

    /// Plays each note at its velocity from its frame on until it ends, on every channel, adding the input's first
    /// channel where it has one; notes each block's mode.
    struct Voice {
        level: f32,
        modes: Arc<Mutex<Vec<ProcessMode>>>,
    }

    impl Processor for Voice {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            if let Ok(mut modes) = self.modes.lock() {
                modes.push(block.mode());
            }
            let input = block.input().first().copied();
            let events = block.events();
            let mut events = events.iter().peekable();
            for frame in 0..block.frames() {
                while let Some(event) = events.next_if(|event| event.offset <= frame) {
                    match event.message {
                        Message::NoteOn(note) => self.level = note.velocity,
                        Message::NoteOff(_) => self.level = 0.0,
                        _ => {}
                    }
                }
                let dry = input.map_or(0.0, |input| input[frame]);
                for channel in block.channels() {
                    channel[frame] = self.level + dry;
                }
            }
        }

        fn reset(&mut self) {
            self.level = 0.0;
        }
    }

    /// An instrument of `Voice`, stereo or mono.
    struct Synth {
        modes: Arc<Mutex<Vec<ProcessMode>>>,
    }

    impl Plugin for Synth {
        const NAME: &'static str = "Synth";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const BUSES: &'static [Buses] = &[
            Buses::instrument(Layout::Stereo),
            Buses::instrument(Layout::Mono),
        ];
        const MIDI_INPUT: bool = true;
        type Processor = Voice;

        fn new() -> Self {
            Synth {
                modes: Arc::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Voice, PluginError> {
            Ok(Voice {
                level: 0.0,
                modes: Arc::clone(&self.modes),
            })
        }

        fn latency(&self, setup: &Setup, _parameters: &Parameters) -> u32 {
            match setup.mode {
                ProcessMode::Offline => 0,
                _ => 16,
            }
        }
    }

    #[test]
    fn an_instrument_plays_the_notes_it_is_given_from_silent_channels() {
        let host = TestHost::<Synth>::new();
        assert_eq!(
            host.editor_context()
                .setup()
                .map(|setup| (setup.input, setup.layout)),
            None
        );
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let setup = host.editor_context().setup();
        assert_eq!(
            setup.map(|setup| (setup.input, setup.layout)),
            Some((None, Layout::Stereo))
        );
        let (mut left, mut right) = ([9.0f32; 6], [9.0f32; 6]);
        let events = [
            Event::new(2, Message::NoteOn(Note::new(0, 60, 0.5))),
            Event::new(4, Message::NoteOff(Note::new(0, 60, 0.0))),
        ];
        let mut sent = host.process_events(
            6,
            &mut [&mut left, &mut right],
            None,
            &events,
            Transport::default(),
        );
        assert_eq!(left, [0.0, 0.0, 0.5, 0.5, 0.0, 0.0]);
        assert_eq!(right, left);
        assert!(sent.events().is_empty(), "an instrument sends nothing");
        // Bypassed, an instrument is silent.
        host.parameters()
            .set_normalized(host.parameters().bypass_index(), 1.0);
        let mut mono = [9.0f32; 4];
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let events = [Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)))];
        host.process_events(4, &mut [&mut mono], None, &events, Transport::default());
        assert_eq!(mono, [0.0; 4]);
    }

    #[test]
    fn a_block_s_mode_is_the_host_s_while_the_latency_stays_the_set_up_s() {
        let host = TestHost::<Synth>::new().with_buses(Buses::instrument(Layout::Mono));
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(16)
        );
        let mut samples = [0.0f32; 4];
        host.process(&mut [&mut samples], Transport::default());
        host.set_mode(ProcessMode::Offline);
        host.process(&mut [&mut samples], Transport::default());
        assert_eq!(
            *host
                .plugin()
                .modes
                .lock()
                .expect("no test thread panicked while holding the lock"),
            [ProcessMode::Realtime, ProcessMode::Offline]
        );
        assert_eq!(
            host.editor_context().setup().map(|setup| setup.mode),
            Some(ProcessMode::Realtime)
        );
        assert_eq!(host.latency(), 16);
        assert!(!host.latency_changes());
    }

    #[test]
    #[should_panic(expected = "does not take the pair of buses")]
    fn a_pair_of_buses_the_plugin_does_not_take_is_refused() {
        let _host = TestHost::<Synth>::new().with_buses(Buses::effect(Layout::Stereo));
    }

    /// `Voice` with a mono input and a stereo output.
    struct Widening;

    impl Plugin for Widening {
        const NAME: &'static str = "Widening";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const BUSES: &'static [Buses] = &[
            Buses::effect(Layout::Stereo),
            Buses::new(Layout::Mono, Layout::Stereo),
        ];
        type Processor = Voice;

        fn new() -> Self {
            Widening
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Voice, PluginError> {
            Ok(Voice {
                level: 0.0,
                modes: Arc::default(),
            })
        }
    }

    #[test]
    fn an_effect_s_input_of_another_layout_reaches_the_processor_apart() {
        let host = TestHost::<Widening>::new().with_buses(Buses::new(Layout::Mono, Layout::Stereo));
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let input = [1.0f32, 2.0, 3.0];
        let (mut left, mut right) = (input, [9.0f32; 3]);
        host.process_events(
            3,
            &mut [&mut left, &mut right],
            Some(&[&input]),
            &[Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)))],
            Transport::default(),
        );
        assert_eq!((left, right), (input, input), "it takes no events");
        // A plain block gives the input in the output's first channel, as a host that shares their buffers.
        let (mut left, mut right) = (input, [9.0f32; 3]);
        host.process(&mut [&mut left, &mut right], Transport::default());
        assert_eq!((left, right), (input, input));
    }

    #[test]
    #[should_panic(expected = "do not fit in its room")]
    fn events_past_a_block_s_room_are_a_test_s_mistake() {
        let host = TestHost::<Synth>::new();
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let events = vec![
            Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)));
            crate::event::MAX_BLOCK_EVENTS + 1
        ];
        let (mut left, mut right) = ([0.0f32; 4], [0.0f32; 4]);
        host.process_events(
            4,
            &mut [&mut left, &mut right],
            None,
            &events,
            Transport::default(),
        );
    }

    /// Sends each event an octave up, and system exclusive data as it is.
    struct Transposing;

    impl Processor for Transposing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for event in block.events() {
                let message = match event.message {
                    Message::NoteOn(note) => {
                        Message::NoteOn(Note::new(note.channel, note.key + 12, note.velocity))
                    }
                    other => other,
                };
                block.send(Event::new(event.offset, message));
            }
        }

        fn reset(&mut self) {}
    }

    struct Transpose;

    impl Plugin for Transpose {
        const NAME: &'static str = "Transpose";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const BUSES: &'static [Buses] = &[Buses::NONE];
        const MIDI_INPUT: bool = true;
        const MIDI_OUTPUT: bool = true;
        type Processor = Transposing;

        fn new() -> Self {
            Transpose
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Transposing, PluginError> {
            Ok(Transposing)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            parameters.value(DELAY) as u32
        }
    }

    #[test]
    fn a_midi_effect_sends_its_events_and_bypassed_passes_the_host_s_on() {
        let host = TestHost::<Transpose>::new();
        assert!(host.activate(48_000.0, 64, ProcessMode::Realtime).is_ok());
        let mut events = [
            Event::new(1, Message::NoteOn(Note::new(0, 60, 1.0))),
            Event::new(2, Message::SysEx(&[0xF0, 0x7E, 0xF7])),
        ];
        let mut sent = host.process_events(4, &mut [], None, &events, Transport::default());
        assert_eq!(
            sent.events().iter().collect::<Vec<_>>(),
            [
                Event::new(1, Message::NoteOn(Note::new(0, 60 + 12, 1.0))),
                Event::new(2, Message::SysEx(&[0xF0, 0x7E, 0xF7])),
            ]
        );
        assert_eq!(sent.dropped(), 0);
        // Bypassed, lagging 2 samples: the host's events pass on as late.
        host.parameters().set_plain(DELAY, 2.0);
        host.parameters()
            .set_normalized(host.parameters().bypass_index(), 1.0);
        assert_eq!(
            host.activate(48_000.0, 64, ProcessMode::Realtime).ok(),
            Some(2)
        );
        // The note, played live, passes on as it.
        events[0].live = true;
        host.process_events(4, &mut [], None, &events[..1], Transport::default());
        let mut sent = host.process_events(4, &mut [], None, &events, Transport::default());
        assert_eq!(
            sent.events().iter().collect::<Vec<_>>(),
            [Event {
                offset: 3,
                ..events[0]
            }]
        );
        let mut sent = host.process_events(4, &mut [], None, &[], Transport::default());
        assert_eq!(
            sent.events().iter().collect::<Vec<_>>(),
            [Event::new(0, Message::SysEx(&[0xF0, 0x7E, 0xF7]))]
        );
    }
}
