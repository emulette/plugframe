//! One instance as every format adapter holds it: the plugin, its parameters' values, what the host set processing up
//! with, and the latency the host was last told.

use std::borrow::Cow;
use std::cmp;
use std::rc::Rc;
#[cfg(test)]
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Weak};

use crate::bypass::{Bypassable, ResetRequest};
use crate::curve::{self, CurveKind};
use crate::editor::{EditorContext, HostEdits, OptionalBuses};
use crate::edits::{self, ParameterEdits};
use crate::errors::{NotSetUp, StateNotRestored};
use crate::hashes::Hashes;
use crate::layout::{self, AuxDirection, Buses, Layout};
use crate::meter;
use crate::note_expressions;
use crate::notifier::{HostNotifier, Notice, Notices};
use crate::open_editors::{CountedEditor, OpenEditors};
use crate::parameters::{self, Parameters};
use crate::plugin::{self, Plugin, PluginError, ProcessMode, Role, Setup, StateKind, Tail};
use crate::preset::{self, FactoryPresets};
use crate::progress::{ProgressHost, ProgressKind};
use crate::state::{self, Saved, StateError};
use crate::wrapper::setup::{Bus, Configured, Prepared, Processing};
use crate::wrapper::{self, Shown, shape};

/// The most frames a processor's block has, whatever most a host gives: the buffers plugframe and the plugin size by
/// it stay bounded where a host gives a most no block reaches, as a VST3 host may up to `i32::MAX`. 2^16 frames, 1.4
/// seconds at 48 kHz, is above the buffer sizes hosts and audio devices offer, so that only such a host's blocks are
/// split.
pub(crate) const MAX_BLOCK_FRAMES: usize = 1 << 16;

/// The processor the audio thread runs, with its host bypass.
pub type Active<P> = Bypassable<<P as Plugin>::Processor>;

/// The processors of the channels where each has its own, the first's and the further ones', and their latency.
pub type ActiveChannels<P> = (Active<P>, Vec<Active<P>>, u32);

/// A value's text for the host, as `Instance::value_text` gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueText {
    pub text: String,
    /// Whether the plugin gave it (`Plugin::parameter_text`), which may be of any length, rather than the parameter.
    pub given: bool,
}

/// What taking back a saved state changed, as `Instance::take_back` gives it.
#[derive(Debug)]
#[must_use]
pub enum Restored {
    /// Neither a state plugframe saved nor one the plugin adopts, one of a newer `Plugin::STATE_VERSION`, one the
    /// plugin's `migrate` could not take to its version, or one its `check_state` refused, with its error: nothing changed.
    Nothing(PluginError),
    /// The parameters took the state's values, and the plugin's `restore` gave this: a format adapter tells the host
    /// the new values either way, and reports an error to it.
    Parameters(Result<(), PluginError>),
}

/// The names a plugin gives at a moment, none where it gives none: those of one that never does allocate nothing.
struct GivenNames {
    /// Its parameters' (`Plugin::parameter_name`), each with the parameter's index.
    parameters: Vec<(usize, String)>,
    /// Its auxiliary buses' (`Plugin::aux_name`), each with the bus's place.
    buses: Vec<(AuxDirection, usize, String)>,
}

/// One instance of plugin `P`, as a format adapter holds it.
pub struct Instance<P: Plugin> {
    /// The plugin. The instance's editor contexts reach it weakly, so that it goes with the instance unless the format
    /// adapter keeps a clone.
    pub plugin: Arc<P>,
    /// The parameters' values, which the processor and the editor share.
    pub parameters: Arc<Parameters>,
    /// What the plugin's `ParameterEdits` and the editor contexts share, freed with the instance on the thread that
    /// drops it.
    edits: edits::Owner,
    /// The buses' layouts, what processing was set up with, once it was, and the latency the host was last told,
    /// which the editor's context reads too.
    configured: Arc<Configured>,
    /// The editor's requests that the processor start over.
    reset_request: ResetRequest,
    /// The count of the instance's open editors, which its processors read.
    open_editors: OpenEditors,
    /// What the plugin tells the host through, outside its parameters.
    notifier: HostNotifier,
    /// What the host was given of the read-only parameters, for a format that gives it their values.
    pub shown: Shown,
}

impl<P: Plugin> Default for Instance<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: Plugin> Instance<P> {
    /// The plugin's parameters' numeric ids, sorted once for the checks its build makes.
    const IDS: Hashes = Hashes::ids(P::PARAMETERS);

    /// A new instance, in the layout a host that chooses none gets, its parameters where the plugin's `initial_values`
    /// sets them, the plugin given its `HostNotifier` and its `ParameterEdits` before. A plugin whose declarations fail
    /// the checks its build makes, of its parameters, layouts, buses, meters, presets and notes, does not build.
    pub fn new() -> Self {
        let instance = Self::at_defaults();
        instance.plugin.initial_values(&instance.parameters);
        instance
    }

    /// A new instance as `new` makes it, its parameters at their defaults, without the plugin's `initial_values`.
    pub(crate) fn at_defaults() -> Self {
        // Each check a constant of its own, which the compiler gives as many steps as it allows one.
        const { parameters::check(P::PARAMETERS, &Self::IDS) };
        const { plugin::check_links([P::URL, P::EMAIL, P::MANUAL_URL, P::SUPPORT_URL]) };
        const { parameters::check_overview(P::PARAMETERS, &Self::IDS, P::OVERVIEW) };
        // A plugin that lists `BUSES` has its `LAYOUTS` not read.
        const {
            if P::BUSES.is_empty() {
                layout::check(P::LAYOUTS);
            }
        };
        const { layout::check_buses(P::BUSES, P::MIDI_INPUT, P::MIDI_OUTPUT, P::SIDECHAIN) };
        const { layout::check_default(P::DEFAULT_BUSES, P::BUSES, P::LAYOUTS) };
        const { layout::check_aux(P::AUX_INPUTS, P::AUX_OUTPUTS, P::BUSES) };
        const {
            layout::check_per_channel(
                P::PROCESSOR_PER_CHANNEL,
                P::BUSES,
                P::LAYOUTS,
                P::MIDI_OUTPUT,
                P::AUX_OUTPUTS,
            );
        };
        const { meter::check(P::METERS) };
        const { curve::check(P::CURVES, P::METERS.len()) };
        const { preset::check(P::PARAMETERS, &Self::IDS, P::PRESETS) };
        const { plugin::check_notes(P::MIDI_INPUT, P::MPE, P::VOICES, P::OVERLAPPING_NOTES) };
        const { plugin::check_midi_outputs(P::MIDI_OUTPUT, P::MIDI_OUTPUTS) };
        const { plugin::check_articulations(P::MIDI_INPUT, P::ARTICULATIONS) };
        const { note_expressions::check(P::NOTE_EXPRESSIONS, P::PARAMETERS, &Self::IDS) };
        let parameters = Arc::new(Parameters::new(P::PARAMETERS));
        let notifier = HostNotifier::default();
        let instance = Self {
            plugin: Arc::new(P::new()),
            edits: edits::Owner::new(edits::Shared::new(
                Arc::clone(&parameters),
                notifier.clone(),
            )),
            parameters,
            configured: Arc::new(Configured::new(Bus::new(
                shape::default_buses::<P>(),
                P::SIDECHAIN.then_some(Layout::Stereo),
            ))),
            reset_request: ResetRequest::default(),
            open_editors: OpenEditors::default(),
            notifier,
            shown: Shown::new(P::PARAMETERS),
        };
        instance.plugin.set_host_notifier(instance.notifier.clone());
        instance
            .plugin
            .set_parameter_edits(ParameterEdits::of(&instance.edits));
        instance
    }

    /// Has `wake` called, from any thread, as the plugin gives a notice not already pending, or its `ParameterEdits`
    /// an edit as none wait, and now if a notice or an edit waits: for a format whose host gives a way to ask for a call
    /// on its main thread, which then takes the notices and the edits. `wake` answers whether it asked the host for that
    /// call: one that answers `false` comes again with the next notice or edit, also one already pending, and the adapter
    /// asks the host itself, later, for what waits where none comes. Once an instance; later calls do nothing. The
    /// adapter keeps `wake` from reaching the host once the instance is gone.
    pub fn wake_on_notice(&self, wake: Box<dyn Fn() -> bool + Send + Sync>) {
        self.notifier.wake_with(wake);
    }

    /// The notices the plugin gave through its `HostNotifier` since the last time, and plugframe's own, as of names a
    /// state changed, each once; none are left. On the host's main thread, the format adapter tells the host of them,
    /// the latency through `update_latency` or `latency_changes`. A format that cannot tell the host yet leaves them be.
    pub fn take_notices(&self) -> Notices {
        self.notifier.take()
    }

    /// The name and the short name hosts show for the parameter at `index`: the one the plugin gives
    /// (`Plugin::parameter_name`) for both, or the parameter's own; `None` for an index past the parameters.
    /// plugframe's bypass keeps its own. Where the format asks for a parameter's info.
    pub fn parameter_names(&self, index: usize) -> Option<(Cow<'_, str>, Cow<'_, str>)> {
        let parameter = self.parameters.info(index)?;
        let given = if index < P::PARAMETERS.len() {
            self.plugin.parameter_name(index, &self.parameters)
        } else {
            None
        };
        Some(match given {
            Some(name) => (Cow::Owned(name.clone()), Cow::Owned(name)),
            None => (
                Cow::Borrowed(parameter.name()),
                Cow::Borrowed(parameter.short_name()),
            ),
        })
    }

    /// The names the plugin gives its parameters and its auxiliary buses now.
    fn given_names(&self) -> GivenNames {
        let parameters = (0..P::PARAMETERS.len()).filter_map(|index| {
            let name = self.plugin.parameter_name(index, &self.parameters)?;
            Some((index, name))
        });
        let buses = [
            (AuxDirection::Input, P::AUX_INPUTS.len()),
            (AuxDirection::Output, P::AUX_OUTPUTS.len()),
        ];
        let buses = buses.into_iter().flat_map(|(direction, count)| {
            (0..count).filter_map(move |index| {
                let name = self.plugin.aux_name(direction, index, &self.parameters)?;
                Some((direction, index, name))
            })
        });
        GivenNames {
            parameters: parameters.collect(),
            buses: buses.collect(),
        }
    }

    /// Has the host read the names again of which the plugin gives others than `before`, as `given_names` gave them
    /// before a state or a preset was taken: the plugin has no call as one sets its parameters.
    fn tell_names_changed_since(&self, before: &GivenNames) {
        let now = self.given_names();
        if now.parameters != before.parameters {
            self.notifier.notify(Notice::ParameterNames);
        }
        if now.buses != before.buses {
            self.notifier.notify(Notice::AuxNames);
        }
    }

    /// The name hosts show for the auxiliary bus at `index` of the plugin's `direction`: the one the plugin gives
    /// (`Plugin::aux_name`), or the bus's own; `None` for an index past the buses. Where the format asks for a bus's
    /// info.
    pub fn aux_name(&self, direction: AuxDirection, index: usize) -> Option<Cow<'static, str>> {
        let buses = match direction {
            AuxDirection::Input => P::AUX_INPUTS,
            AuxDirection::Output => P::AUX_OUTPUTS,
        };
        let bus = buses.get(index)?;
        let given = self.plugin.aux_name(direction, index, &self.parameters);
        Some(match given {
            Some(name) if !name.is_empty() => Cow::Owned(name),
            _ => Cow::Borrowed(bus.name()),
        })
    }

    /// How many variations the plugin has of each kind of articulation on `channel` (`Plugin::articulations`): a row
    /// for each class, in the order of their attributes' numbers, the two reserved ones among them.
    pub fn articulations(&self, channel: u8) -> [[u8; 16]; 16] {
        self.plugin.articulations(channel, &self.parameters).rows()
    }

    /// The text hosts show for the value `plain` of the parameter at `index`, with the unit after it if `with_unit`: the
    /// one the plugin gives (`Plugin::parameter_text`), or the parameter's own; `None` for an index past the parameters.
    /// plugframe's bypass keeps its own. Where the format asks for a value's text.
    pub fn value_text(&self, index: usize, plain: f64, with_unit: bool) -> Option<ValueText> {
        let parameter = self.parameters.info(index)?;
        let given = (index < P::PARAMETERS.len())
            .then(|| {
                let plain = parameter.plain(parameter.normalized(plain));
                self.plugin.parameter_text(index, plain, &self.parameters)
            })
            .flatten();
        let values = self.parameters.values();
        Some(match given {
            Some(text) => ValueText {
                text: if with_unit {
                    parameter.with_unit_after(text)
                } else {
                    text
                },
                given: true,
            },
            None => ValueText {
                text: if with_unit {
                    parameter.text_with_unit_in(plain, &values)
                } else {
                    parameter.text_in(plain, &values)
                },
                given: false,
            },
        })
    }

    /// The plain value of `text`, typed in the host for the parameter at `index`, with or without the unit: as the
    /// plugin reads it (`Plugin::parse_parameter_text`), or the parameter's own parse where it does not; `None` if it is
    /// not one, and for an index past the parameters.
    pub fn parse_value(&self, index: usize, text: &str) -> Option<f64> {
        let parameter = self.parameters.info(index)?;
        let read = (index < P::PARAMETERS.len())
            .then(|| {
                let text = parameter.without_unit(text);
                self.plugin
                    .parse_parameter_text(index, text, &self.parameters)
            })
            .flatten();
        match read {
            Some(_) => parameter.taken(read),
            None => parameter.parse_in(text, &self.parameters.values()),
        }
    }

    /// On the host's main thread, where the format adapter takes the notices (`take_notices`), as its timer fires or
    /// the host calls it back after `wake_on_notice`'s wake: tells `host`, the `HostEdits` the adapter gives the
    /// instance's editor, what the plugin's `ParameterEdits` did since the last time. For each parameter changed it
    /// calls `begin`, `perform` with the value the handles last set, and `end`, in that order, leaving out a begin or
    /// an end an editor's gesture on the parameter makes, or that a gesture still open waits for; the parameters hold
    /// the values already. `host` must reach the host without an open editor, and must not drop the instance: a format
    /// whose host may destroy the instance from within a call `host` makes, as an AU listener may, gathers the edits
    /// here and tells them after, checking before each that the instance lives. A format that cannot tell the host yet
    /// does not call it: the edits wait, and the values set meanwhile reach the host as the last of them.
    ///
    /// Dropping the instance waits for a `ParameterEdits` call on another thread to end, a second at most, so that what
    /// the edits share is freed on the thread that drops it.
    pub fn take_edits(&self, host: &dyn HostEdits) {
        self.edits.tell(host);
    }

    /// On the host's main thread, after the adapter told the notices: tells the host `host` gives, if it shows
    /// progresses, what those the plugin runs (`HostNotifier::start_progress`) did since the last time. `host` is not
    /// asked for while they did nothing. The host may run its own loop within a call, in which it terminates the
    /// instance: the adapter keeps the instance and the host's object until this returns.
    pub fn tell_progress<H: ProgressHost>(&self, host: impl FnOnce() -> Option<H>) {
        self.notifier.tell_progress(host);
    }

    /// On the host's main thread, as another host's object, or none, took the place of the one `tell_progress` told, or
    /// as the instance ends: the progresses the last one shows end there, and those that run are told the next. `host`
    /// gives the last one, and is asked for only where it shows any.
    pub fn restart_progress<H: ProgressHost>(&self, host: impl FnOnce() -> Option<H>) {
        self.notifier.restart_progress(host);
    }

    /// The progresses the plugin runs, in the order they started: what each is of, its description and how much is
    /// done.
    pub fn progresses(&self) -> Vec<(ProgressKind, String, f64)> {
        self.notifier.progresses().running()
    }

    /// On the host's main thread, after the adapter told the notices and the edits: the plugin's `on_main_thread`,
    /// where it asked for the call since the last time (`HostNotifier::call_on_main_thread`), for the adapter to run at
    /// once; `None` where it did not, and within that call, as in a modal dialog the plugin opens in it. `host` makes
    /// the `HostEdits` of the context it gives: it reaches the host without an open editor, refuses a resize, and does
    /// nothing once the instance is gone, as the plugin may keep the context. The call borrows nothing of the instance,
    /// which the host may free from within it.
    pub fn main_thread_call(
        &self,
        host: impl FnOnce() -> Rc<dyn HostEdits>,
    ) -> Option<Box<dyn FnOnce()>> {
        let calling = self.notifier.take_main_thread_call()?;
        let plugin = Arc::clone(&self.plugin);
        let context = self.editor_context(host());
        Some(Box::new(move || {
            let _calling = calling;
            plugin.on_main_thread(&context);
        }))
    }

    /// The buses, the role, and the processing once the host set it up.
    pub fn prepared(&self) -> Prepared {
        self.configured.prepared()
    }

    /// Notes what the instance is to its host, which its set-up and its editor's context give from then, and tells the
    /// plugin.
    pub fn set_role(&self, role: Role) {
        self.configured.change(|prepared| prepared.role = role);
        self.plugin.set_role(role);
    }

    /// Notes whether the host processes with the instance offline as an edit (`Setup::offline_edit`), for the set-up
    /// of the processors made from now on. Call it before setting processing up.
    pub fn set_offline_edit(&self, offline_edit: bool) {
        self.configured
            .change(|prepared| prepared.offline_edit = offline_edit);
    }

    /// Notes whether the host renders for the user to listen (`Setup::preview`), for the set-up of the processors made
    /// from now on.
    pub fn set_preview(&self, preview: bool) {
        self.configured
            .change(|prepared| prepared.preview = preview);
    }

    /// Whether the plugin's main input and output take `layout`, the same in and out: one of its `LAYOUTS`, for a
    /// plugin that lists no `BUSES`.
    pub fn takes_layout(&self, layout: Layout) -> bool {
        self.takes_buses(Buses::effect(layout))
    }

    /// Whether the plugin takes the main input and output `buses`: one of its pairs (`wrapper::buses`).
    pub fn takes_buses(&self, buses: Buses) -> bool {
        shape::listed::<P>().any(|each| each == buses)
    }

    /// Whether the plugin's key input takes `key`: a plugin with one (`Plugin::SIDECHAIN`) takes mono, stereo and the
    /// layouts of its pairs' inputs and outputs (`wrapper::buses`), its `LAYOUTS` where it lists no `BUSES`.
    pub fn takes_key(&self, key: Layout) -> bool {
        P::SIDECHAIN
            && shape::listed::<P>().any(|buses| {
                layout::takes_key(buses.input().as_slice(), key)
                    || layout::takes_key(buses.output().as_slice(), key)
            })
    }

    /// Sets the main input's and output's layout, the same in and out, which the host may change only while processing
    /// is not active; whether the plugin takes it (`takes_layout`). A layout it does not take leaves the one it had.
    pub fn set_layout(&self, layout: Layout) -> bool {
        self.set_buses(Buses::effect(layout))
    }

    /// Sets the main input's and output's layouts, which the host may change only while processing is not active;
    /// whether the plugin takes them (`takes_buses`). A pair it does not take leaves the one it had.
    pub fn set_buses(&self, buses: Buses) -> bool {
        let takes = self.takes_buses(buses);
        if takes {
            self.configured
                .change(|prepared| prepared.bus = Bus::new(buses, prepared.bus.key));
        }
        takes
    }

    /// Sets the key input's layout, which the host may change only while processing is not active; whether the
    /// plugin takes it (`takes_key`). A layout it does not take leaves the one it had.
    pub fn set_key(&self, key: Layout) -> bool {
        let takes = self.takes_key(key);
        if takes {
            self.configured
                .change(|prepared| prepared.bus.key = Some(key));
        }
        takes
    }

    /// The layout of a clip of `channels` channels, as a host that tells only how many gives it: the first of the
    /// plugin's layouts the same in and out (`takes_layout`) with as many; `None` where none has.
    pub fn layout_of(&self, channels: usize) -> Option<Layout> {
        shape::listed::<P>()
            .filter(|buses| buses.input() == buses.output())
            .filter_map(Buses::output)
            .find(|layout| layout.channels() == channels)
    }

    /// Notes what the host set processing up with, and the latency it gives, which hosts ask for before activating.
    /// The most frames of a block are those of the host's blocks, at most `MAX_BLOCK_FRAMES`: a longer block is
    /// processed in parts.
    pub fn set_up(&self, processing: Processing) {
        let processing = Processing {
            max_frames: processing.max_frames.clamp(1, MAX_BLOCK_FRAMES),
            ..processing
        };
        self.configured
            .change(|prepared| prepared.processing = Some(processing));
        self.update_latency();
    }

    /// The latency the host was last told.
    pub fn latency(&self) -> u32 {
        self.configured.latency()
    }

    /// Notes the latency the parameters give now at the processing set up; whether it changed. Call it on the main
    /// thread after a parameter that changes the latency changed, and tell the host if it did.
    pub fn update_latency(&self) -> bool {
        self.latency_now()
            .is_some_and(|latency| self.configured.tell_latency(latency) != latency)
    }

    /// Whether the parameters give another latency now, at the processing set up, than the host was last told; the
    /// latency the host was told stays as it is, for a format that tells the host only as it activates the plugin.
    pub fn latency_changes(&self) -> bool {
        self.latency_now()
            .is_some_and(|latency| latency != self.latency())
    }

    /// The latency the parameters give now, at the processing set up; none before it is.
    fn latency_now(&self) -> Option<u32> {
        let setup = self.prepared().setup()?;
        Some(self.plugin.latency(&setup, &self.parameters))
    }

    /// Whether the parameter at `index` changes the latency.
    pub fn changes_latency(&self, index: usize) -> bool {
        self.parameters
            .info(index)
            .is_some_and(|parameter| parameter.changes_latency())
    }

    /// The tail at the processing set up; none before it is. It never waits, for an audio thread asks too: while
    /// another thread changes the set-up, the tail last found.
    pub fn tail(&self) -> Tail {
        match self.configured.try_prepared() {
            Some(prepared) => self.tail_at(prepared),
            None => self.configured.last_tail(),
        }
    }

    /// The tail at `prepared`'s processing, noted as the one last found.
    fn tail_at(&self, prepared: Prepared) -> Tail {
        let tail = match prepared.setup() {
            Some(setup) => self.plugin.tail(&setup, &self.parameters),
            None => Tail::None,
        };
        self.configured.found_tail(tail);
        tail
    }

    /// The set-up processing at `sample_rate` in `buses` and `mode` would have, in blocks as long as those set up, or of
    /// one frame where none were, with the key and role as they are: for a host that asks before it sets processing up.
    /// None for buses the plugin does not take.
    fn setup_before_set_up(
        &self,
        sample_rate: f64,
        buses: Buses,
        mode: ProcessMode,
    ) -> Option<Setup> {
        if !self.takes_buses(buses) {
            return None;
        }
        let prepared = self.prepared();
        Prepared {
            bus: Bus::new(buses, prepared.bus.key),
            processing: Some(Processing {
                sample_rate,
                max_frames: prepared
                    .processing
                    .map_or(1, |processing| processing.max_frames.max(1)),
                mode,
            }),
            ..prepared
        }
        .setup()
    }

    /// The latency real-time processing set up at `sample_rate` in `buses` would have (`setup_before_set_up`). 0 for buses
    /// the plugin does not take.
    pub fn latency_before_set_up(&self, sample_rate: f64, buses: Buses) -> u32 {
        self.setup_before_set_up(sample_rate, buses, ProcessMode::Realtime)
            .map_or(0, |setup| self.plugin.latency(&setup, &self.parameters))
    }

    /// The tail offline processing set up at `sample_rate` in `layout` would have (`setup_before_set_up`). None for a
    /// layout the plugin does not take.
    pub fn tail_before_set_up(&self, sample_rate: f64, layout: Layout) -> Tail {
        self.setup_before_set_up(sample_rate, Buses::effect(layout), ProcessMode::Offline)
            .map_or(Tail::None, |setup| {
                self.plugin.tail(&setup, &self.parameters)
            })
    }

    /// The head offline processing set up at `sample_rate` in `layout` would have (`setup_before_set_up`), at most its
    /// latency. 0 for a layout the plugin does not take.
    pub fn head_before_set_up(&self, sample_rate: f64, layout: Layout) -> u32 {
        self.setup_before_set_up(sample_rate, Buses::effect(layout), ProcessMode::Offline)
            .map_or(0, |setup| {
                self.plugin
                    .head(&setup, &self.parameters)
                    .min(self.plugin.latency(&setup, &self.parameters))
            })
    }

    /// Notes the tail now as the one the host is told of; whether it is another than the host was last told of. Call it
    /// on the main thread, for a format that tells the host the tail changed.
    pub fn update_tail(&self) -> bool {
        let tail = self.tail_at(self.prepared());
        self.configured.tell_tail(tail) != tail
    }

    /// The processor for the processing set up, with its bypass, and the latency it has, which the host is told.
    /// Allocates; call it as processing starts.
    ///
    /// # Errors
    ///
    /// An `Err` when processing was not set up, or the plugin's `Err` from `Plugin::processor`; the latency the host
    /// was last told then stays as it was.
    pub fn activate(&self) -> Result<(Active<P>, u32), PluginError> {
        let (active, _, latency) = self.activate_channels(0)?;
        Ok((active, latency))
    }

    /// The processors for the processing set up, as `activate` makes one: one, and `further` more made with the same
    /// set-up and parameter values, for a format that processes each channel with a processor of its own
    /// (`Plugin::PROCESSOR_PER_CHANNEL`). They have one latency, found and told once.
    ///
    /// # Errors
    ///
    /// As `activate`, where any of them cannot be made.
    pub fn activate_channels(&self, further: usize) -> Result<ActiveChannels<P>, PluginError> {
        let prepared = self.prepared();
        let setup = prepared.setup().ok_or(NotSetUp)?;
        let buses = prepared.bus.buses;
        // The processors and their latency from the same values: a host or the editor may change them meanwhile.
        let parameters = self.parameters.snapshot();
        let latency = self.plugin.latency(&setup, &parameters);
        let first = self.plugin.processor(&setup, &parameters)?;
        let others = (0..further)
            .map(|_| self.plugin.processor(&setup, &parameters))
            .collect::<Result<Vec<_>, _>>()?;
        self.configured.tell_latency(latency);
        let others = others
            .into_iter()
            .map(|processor| self.bypassable(processor, &prepared, &setup, latency, &parameters))
            .collect();
        let active = self.bypassable(first, &prepared, &setup, latency, &parameters);
        log::info!(
            "processing set up: {} Hz, {:?} in, {:?} out, blocks of up to {} frames, {:?}, latency {latency}",
            setup.sample_rate,
            buses.input(),
            buses.output(),
            setup.max_frames,
            setup.mode
        );
        Ok((active, others, latency))
    }

    /// `processor`, made for `setup`, `prepared`'s, and `parameters`, with its bypass and what the plugin's
    /// declarations have it given.
    fn bypassable(
        &self,
        processor: P::Processor,
        prepared: &Prepared,
        setup: &Setup,
        latency: u32,
        parameters: &Parameters,
    ) -> Active<P> {
        let buses = prepared.bus.buses;
        let mut active = Bypassable::new(
            processor,
            buses.output().map_or(0, Layout::channels),
            setup.key.map_or(0, Layout::channels),
            latency,
            setup.max_frames,
            setup.sample_rate,
            parameters.bypassed(),
        )
        .with_reset_request(self.reset_request.clone())
        .with_open_editors(self.open_editors.clone())
        .holding_values(parameters.snapshot());
        if buses.input() != buses.output() {
            active = active.with_input_channels(buses.input().map_or(0, Layout::channels));
        }
        if P::MIDI_INPUT || P::MIDI_OUTPUT {
            active = active.with_events(P::MIDI_INPUT, P::MIDI_OUTPUT);
        }
        if P::MIDI_OUTPUTS.len() > 1 {
            active = active.with_midi_outputs(P::MIDI_OUTPUTS.len());
        }
        if !(P::AUX_INPUTS.is_empty() && P::AUX_OUTPUTS.is_empty()) {
            active = active.with_aux(P::AUX_INPUTS, P::AUX_OUTPUTS);
        }
        if !P::METERS.is_empty() {
            active = active.with_meters(P::METERS);
        }
        // A role that renders offline has no automation to line up with: its bypass is on or off for the whole render.
        if !wrapper::renders_offline(prepared.role) {
            active = active.with_aligned_bypass();
        }
        active
    }

    /// The context an editor of the instance reads and changes it through, its edits reaching the host through
    /// `host`, with the instance's latency and processing set-up; its gestures join the plugin's `ParameterEdits`, and
    /// its factory presets come with the bytes the plugin gives them.
    pub fn editor_context(&self, host: Rc<dyn HostEdits>) -> EditorContext {
        let plugin: Weak<dyn FactoryPresets> = Arc::downgrade(&self.plugin) as Weak<P>;
        EditorContext::new(Arc::clone(&self.parameters), host)
            .with_reset_request(self.reset_request.clone())
            .with_open_editors(self.open_editors.clone())
            .with_configured(Arc::clone(&self.configured))
            .with_transport_requests(P::REQUESTS_TRANSPORT)
            .with_buses(OptionalBuses {
                sidechain: P::SIDECHAIN,
                aux_inputs: P::AUX_INPUTS.len(),
                aux_outputs: P::AUX_OUTPUTS.len(),
            })
            .with_instance(self.edits.downgrade(), plugin)
    }

    /// Counts an editor among the instance's open ones until what this returns is dropped, for a test that opens none.
    pub(crate) fn count_editor(&self) -> CountedEditor {
        self.open_editors.count()
    }

    /// The state to save for `kind`.
    pub fn save(&self, kind: StateKind) -> Vec<u8> {
        self.save_at(kind, |index| self.parameters.plain(index))
    }

    /// The state to save for `kind`, with each parameter at the plain value `plain` gives for its index.
    pub fn save_at(&self, kind: StateKind, plain: impl Fn(usize) -> f64) -> Vec<u8> {
        state::encode_versioned(
            &self.parameters,
            plain,
            &self.plugin.save(kind),
            P::STATE_VERSION,
            kind,
        )
    }

    /// The plugin's curve of `kind` at each of `inputs`, into `values`, as many, for `parameters`, the plugin's as the
    /// host has them; whether the plugin has one. On any thread but the audio one.
    pub fn curve_values(
        &self,
        kind: CurveKind,
        parameters: &Parameters,
        inputs: &[f32],
        values: &mut [f32],
    ) -> bool {
        curve::values(&*self.plugin, kind, parameters, inputs, values)
    }

    /// The plugin's bytes of `saved`, a state of `kind`, as the plugin lays them out now: those of an earlier
    /// `Plugin::STATE_VERSION` through its `migrate`.
    fn plugin_bytes<'a>(
        &self,
        saved: &'a Saved,
        kind: StateKind,
    ) -> Result<Cow<'a, [u8]>, PluginError> {
        match saved.plugin_version().cmp(&P::STATE_VERSION) {
            cmp::Ordering::Equal => Ok(Cow::Borrowed(saved.plugin())),
            cmp::Ordering::Greater => {
                Err(StateError::NewerPluginVersion(saved.plugin_version()).into())
            }
            cmp::Ordering::Less => self
                .plugin
                .migrate(saved.plugin_version(), saved.plugin(), kind)
                .map(Cow::Owned),
        }
    }

    /// Takes back a saved state; an `Err` from the plugin's `restore` leaves the parameters at the state's values, which
    /// `take_back` tells apart.
    ///
    /// # Errors
    ///
    /// An `Err` for bytes that are neither a state plugframe saved nor one the plugin adopts, of a newer `Plugin::STATE_VERSION`, that the plugin's
    /// `migrate` cannot take to its version or that its `check_state` refuses, which leaves the instance as it was, or
    /// the plugin's `Err` from `Plugin::restore`, after the parameters took the state's values.
    pub fn restore(&self, bytes: &[u8], kind: StateKind) -> Result<(), PluginError> {
        match self.take_back(bytes, kind) {
            Restored::Nothing(error) => Err(error),
            Restored::Parameters(result) => result,
        }
    }

    /// Takes back a saved state: asks the plugin's `check_state` of its own part, then sets the parameters' values,
    /// then has the plugin take its own part back, which may fail after the parameters took theirs. Bytes that are not
    /// a state plugframe saved nor one the plugin adopts (`adopt_state`), or that `check_state` refuses, change nothing.
    /// Names it changed are among the notices then (`Notice::ParameterNames`, `Notice::AuxNames`).
    pub fn take_back(&self, bytes: &[u8], kind: StateKind) -> Restored {
        self.take_back_known(bytes, kind).unwrap_or_else(|| {
            Self::not_restored(StateNotRestored::Unread(StateError::NotPlugframe.into()))
        })
    }

    /// What `take_back` gives for a state it leaves the instance as it was for, which it logs.
    fn not_restored(error: StateNotRestored) -> Restored {
        log::warn!("{error}");
        Restored::Nothing(error.into_cause())
    }

    /// As `take_back`, but `None`, which is not logged, for bytes that are neither a state plugframe saved nor one the
    /// plugin adopts: for a format whose host gives bytes that may be no state at all, as an AU's class info holds.
    pub fn take_back_known(&self, bytes: &[u8], kind: StateKind) -> Option<Restored> {
        let nothing = |error| Some(Self::not_restored(error));
        let saved = match state::decode(bytes) {
            Ok(saved) => saved,
            Err(StateError::NotPlugframe) => {
                let mut adopted = self.plugin.adopt_state(bytes, kind)?;
                adopted.plugin_version = P::STATE_VERSION;
                log::info!("the plugin took a state plugframe did not save");
                adopted
            }
            Err(error) => return nothing(StateNotRestored::Unread(error.into())),
        };
        let plugin = match self.plugin_bytes(&saved, kind) {
            Ok(plugin) => plugin,
            Err(error) if error.is::<StateError>() => {
                return nothing(StateNotRestored::Unread(error));
            }
            Err(error) => return nothing(StateNotRestored::NotMigrated(error)),
        };
        if let Err(error) = self.plugin.check_state(&plugin, kind) {
            return nothing(StateNotRestored::Refused(error));
        }
        let names = self.given_names();
        for (index, _) in state::kept(&self.parameters, kind) {
            self.edits.supersede(index);
        }
        state::apply(&saved, &self.parameters, kind);
        self.parameters.note_taken_back();
        let restored = self.plugin.restore(&plugin, kind);
        // After `restore`, whose own state may name parameters too, and though it failed: the values are set.
        self.tell_names_changed_since(&names);
        Some(Restored::Parameters(restored))
    }

    /// Sets the parameters to the factory preset at `index`, with the bytes the plugin's `preset_state` gives it beside
    /// them: `check_state` is asked of the bytes first, then the values are set, then the plugin's `restore` takes the
    /// bytes back (`StateKind::Preset`). Whether the values were set: false for no preset at `index`, or bytes
    /// `check_state` refuses, which change nothing; true though `restore` fails after the values were set, which is
    /// logged. The format adapter tells the host the new values and checks the latency; names it changed are among the
    /// notices then (`Notice::ParameterNames`, `Notice::AuxNames`).
    pub fn apply_preset(&self, index: usize) -> bool {
        let Some(preset) = P::PRESETS.get(index) else {
            return false;
        };
        let names = self.given_names();
        let applied = preset::apply(&*self.plugin, self.plugin.preset_state(index), || {
            let values = self.parameters.values_by_index(preset.values);
            for (index, parameter) in self.parameters.in_presets() {
                self.edits.supersede(index);
                self.parameters
                    .set_plain(index, values[index].unwrap_or(parameter.default));
            }
        });
        if applied {
            self.tell_names_changed_since(&names);
            log::info!("factory preset {:?} applied", preset.name);
        }
        applied
    }

    /// Whether taking back the project's state `bytes` as a preset would leave the parameters and the plugin's settings
    /// as they are, as Pro Tools' Compare asks of a .tfx preset, which holds a project's state: the parameters presets
    /// hold, and the plugin's own state as the project's it is. Not for a state plugframe did not save.
    pub fn matches_as_preset(&self, bytes: &[u8]) -> bool {
        self.matches_as_preset_at(bytes, |index| self.parameters.plain(index))
    }

    /// `matches_as_preset`, with each parameter at the plain value `plain` gives for its index.
    pub fn matches_as_preset_at(&self, bytes: &[u8], plain: impl Fn(usize) -> f64) -> bool {
        state::decode(bytes).is_ok_and(|saved| {
            state::matches_as_preset(&saved, &self.parameters, plain)
                && self
                    .plugin_bytes(&saved, StateKind::Project)
                    .is_ok_and(|plugin| self.plugin.state_matches(&plugin, StateKind::Project))
        })
    }

    /// Whether taking back the saved state `bytes` would leave the parameters and the plugin's settings as they are;
    /// not for a state plugframe did not save.
    pub fn state_matches(&self, bytes: &[u8], kind: StateKind) -> bool {
        state::decode(bytes).is_ok_and(|saved| {
            state::matches(&saved, &self.parameters, kind)
                && self
                    .plugin_bytes(&saved, kind)
                    .is_ok_and(|plugin| self.plugin.state_matches(&plugin, kind))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::block::{Block, Transport};
    use crate::layout::AuxBus;
    use crate::parameter::{Automation, Parameter, Range};
    use crate::plugin::{ProcessMode, Processor, Setup};
    use crate::preset::Preset;
    use crate::wrapper::{Kind, Processing, Shape, buses, midi_outputs};

    const LOOKAHEAD: [Parameter; 1] =
        [
            Parameter::new("lookahead", "Lookahead", Range::Choice(&["Off", "On"]), 0.0)
                .with_automation(Automation::ChangesLatency),
        ];

    struct Passing;

    impl Processor for Passing {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    /// 64 samples late with its lookahead on.
    struct Lookahead;

    impl Plugin for Lookahead {
        const NAME: &'static str = "Lookahead";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Lookahead
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            64 * parameters.plain(0usize) as u32
        }
    }

    /// Its lookahead as its processor was made with it, and its latency from the lookahead, the instance's lookahead
    /// switched as either is asked for, as by a host's thread.
    struct Racing {
        shared: std::sync::OnceLock<Arc<Parameters>>,
        made_with: AtomicU32,
    }

    impl Racing {
        /// The lookahead of `parameters`; the instance's is then switched.
        fn read(&self, parameters: &Parameters) -> u32 {
            let read = parameters.plain(0usize);
            if let Some(shared) = self.shared.get() {
                shared.set_plain(0usize, 1.0 - shared.plain(0usize));
            }
            read as u32
        }
    }

    impl Plugin for Racing {
        const NAME: &'static str = "Racing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Racing {
                shared: std::sync::OnceLock::new(),
                made_with: AtomicU32::new(0),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            self.made_with
                .store(self.read(parameters), Ordering::Relaxed);
            Ok(Passing)
        }

        fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
            64 * self.read(parameters)
        }
    }

    #[test]
    fn the_latency_is_the_processor_s_while_a_host_changes_the_parameters() {
        let instance = Instance::<Racing>::new();
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        let _ = instance.plugin.shared.set(Arc::clone(&instance.parameters));
        let (_, latency) = instance.activate().expect("the test panics");
        assert_eq!(
            latency,
            64 * instance.plugin.made_with.load(Ordering::Relaxed)
        );
    }

    const SHORTENED: [Parameter; 1] =
        [
            Parameter::new("lookahead", "Lookahead", Range::Choice(&["Off", "On"]), 0.0)
                .with_short_name("Look"),
        ];

    /// Its lookahead named for how late it is while it is on, or as its state says while `assigned` is, and its values'
    /// texts the plugin's while `texts` is on.
    struct Named {
        assigned: std::sync::atomic::AtomicBool,
        texts: std::sync::atomic::AtomicBool,
    }

    impl Plugin for Named {
        const NAME: &'static str = "Named";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &SHORTENED;
        const PRESETS: &'static [Preset] = &[Preset::new("late", "Late", &[("lookahead", 1.0)])];
        const AUX_OUTPUTS: &'static [AuxBus] = &[AuxBus::new("Direct", Layout::Mono)];
        type Processor = Passing;

        fn new() -> Self {
            Named {
                assigned: std::sync::atomic::AtomicBool::new(false),
                texts: std::sync::atomic::AtomicBool::new(false),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn parameter_name(&self, index: usize, parameters: &Parameters) -> Option<String> {
            assert!(index < SHORTENED.len(), "the test panics");
            if self.assigned.load(Ordering::Relaxed) {
                return Some("Assigned".to_owned());
            }
            (parameters.plain(index) > 0.0).then(|| "64 Late".to_owned())
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            vec![u8::from(self.assigned.load(Ordering::Relaxed))]
        }

        fn restore(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            self.assigned.store(bytes == [1], Ordering::Relaxed);
            Ok(())
        }

        fn aux_name(
            &self,
            direction: AuxDirection,
            index: usize,
            parameters: &Parameters,
        ) -> Option<String> {
            assert_eq!((direction, index), (AuxDirection::Output, 0));
            Some(
                if parameters.plain(0usize) > 0.0 {
                    "Kick"
                } else {
                    ""
                }
                .to_owned(),
            )
        }

        fn parameter_text(&self, index: usize, plain: f64, _: &Parameters) -> Option<String> {
            assert!(index < SHORTENED.len(), "the test panics");
            self.texts
                .load(Ordering::Relaxed)
                .then(|| format!("{plain} blocks"))
        }

        fn parse_parameter_text(&self, index: usize, text: &str, _: &Parameters) -> Option<f64> {
            assert!(index < SHORTENED.len(), "the test panics");
            text.strip_suffix("blocks")?.trim().parse().ok()
        }
    }

    #[test]
    fn a_value_reads_as_the_plugin_gives_it_and_back_as_long_as_it_does() {
        let instance = Instance::<Named>::new();
        let text = |index, plain| {
            instance
                .value_text(index, plain, true)
                .map(|value| value.text)
        };
        assert_eq!(text(0, 1.0).as_deref(), Some("On"));
        instance.plugin.texts.store(true, Ordering::Relaxed);
        // A value off the steps or past the range is asked for at the parameter's nearest.
        for plain in [0.8, 1.0, 7.0] {
            assert_eq!(text(0, plain).as_deref(), Some("1 blocks"));
        }
        assert_eq!(instance.parse_value(0, " 1 blocks "), Some(1.0));
        assert_eq!(instance.parse_value(0, "7 blocks"), Some(1.0));
        assert_eq!(instance.parse_value(0, "NaN blocks"), None);
        // What the plugin does not read, the parameter's own parse does.
        assert_eq!(instance.parse_value(0, "On"), Some(1.0));
        let bypass = instance.parameters.bypass_index();
        assert_eq!(text(bypass, 1.0).as_deref(), Some("On"));
        assert_eq!(instance.parse_value(bypass, "On"), Some(1.0));
        assert_eq!(text(bypass + 1, 1.0), None);
        assert_eq!(instance.parse_value(bypass + 1, "On"), None);
    }

    #[test]
    fn a_name_the_plugin_gives_takes_the_place_of_the_name_and_the_short_name() {
        let instance = Instance::<Named>::new();
        let names = |index| {
            instance
                .parameter_names(index)
                .map(|(name, short)| (name.into_owned(), short.into_owned()))
        };
        assert_eq!(names(0), Some(("Lookahead".to_owned(), "Look".to_owned())));
        instance.parameters.set_plain(0usize, 1.0);
        assert_eq!(names(0), Some(("64 Late".to_owned(), "64 Late".to_owned())));
        let bypass = instance.parameters.bypass_index();
        let own = instance
            .parameters
            .info(bypass)
            .expect("the test panics")
            .name()
            .to_owned();
        assert_eq!(names(bypass).map(|(name, _)| name), Some(own));
        assert_eq!(names(bypass + 1), None);
    }

    #[test]
    fn a_state_or_a_preset_that_changes_a_name_has_the_host_read_the_names_again() {
        let told = |instance: &Instance<Named>| instance.take_notices().iter().collect::<Vec<_>>();
        let saved = Instance::<Named>::new();
        saved.parameters.set_plain(0usize, 1.0);
        let state = saved.save(StateKind::Project);

        // The parameter's name and the bus's follow the value.
        let instance = Instance::<Named>::new();
        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert_eq!(told(&instance), [Notice::ParameterNames, Notice::AuxNames]);
        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert_eq!(told(&instance), []);
        // A name the plugin's own state brings, the values staying.
        saved.plugin.assigned.store(true, Ordering::Relaxed);
        let assigned = saved.save(StateKind::Project);
        assert!(instance.restore(&assigned, StateKind::Project).is_ok());
        assert_eq!(told(&instance), [Notice::ParameterNames]);

        let instance = Instance::<Named>::new();
        assert!(instance.apply_preset(0));
        assert_eq!(told(&instance), [Notice::ParameterNames, Notice::AuxNames]);
        assert!(instance.apply_preset(0));
        assert_eq!(told(&instance), []);
    }

    #[test]
    fn a_name_the_plugin_gives_an_auxiliary_bus_takes_the_place_of_its_own_unless_it_is_empty() {
        let instance = Instance::<Named>::new();
        let name = |direction, index| instance.aux_name(direction, index);
        assert_eq!(name(AuxDirection::Output, 0).as_deref(), Some("Direct"));
        instance.parameters.set_plain(0usize, 1.0);
        assert_eq!(name(AuxDirection::Output, 0).as_deref(), Some("Kick"));
        assert_eq!(name(AuxDirection::Output, 1), None);
        assert_eq!(name(AuxDirection::Input, 0), None);
    }

    /// A lookahead that takes back no state of its own.
    struct Refusing;

    impl Plugin for Refusing {
        const NAME: &'static str = "Refusing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Refusing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn restore(&self, _bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            Err("the test plugin takes back no state of its own".into())
        }
    }

    #[test]
    fn a_state_the_plugin_refuses_leaves_the_parameters_it_took_and_says_so() {
        let saved = Instance::<Refusing>::new();
        saved.parameters.set_plain(0usize, 1.0);
        let state = saved.save(StateKind::Project);
        let instance = Instance::<Refusing>::new();
        assert!(matches!(
            instance.take_back(&state, StateKind::Project),
            Restored::Parameters(Err(_))
        ));
        assert_eq!(instance.parameters.plain(0usize), 1.0);
        // Taken back, so that the audio thread ends the modulation.
        assert_eq!(instance.parameters.taken_back(), 1);
        assert!(instance.restore(&state, StateKind::Project).is_err());
        // Not a state plugframe saved: nothing changes.
        let instance = Instance::<Refusing>::new();
        assert!(matches!(
            instance.take_back(b"not a state", StateKind::Project),
            Restored::Nothing(_)
        ));
        assert_eq!(instance.parameters.plain(0usize), 0.0);
        assert_eq!(instance.parameters.taken_back(), 0);
    }

    /// A lookahead that takes the place of a plugin whose states are `OLD` and the lookahead, on or off, and which has
    /// raised its own state's version since it took a layout of its own.
    struct Adopting(Mutex<Vec<u8>>);

    impl Plugin for Adopting {
        const NAME: &'static str = "Adopting";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        const STATE_VERSION: u32 = 3;
        type Processor = Passing;

        fn new() -> Self {
            Adopting(Mutex::default())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn migrate(
            &self,
            _from: u32,
            _bytes: &[u8],
            _kind: StateKind,
        ) -> Result<Vec<u8>, PluginError> {
            Err("the bytes adopted are laid out as the plugin lays them out now".into())
        }

        fn adopt_state(&self, bytes: &[u8], _kind: StateKind) -> Option<Saved> {
            let &[on] = bytes.strip_prefix(b"OLD")? else {
                return None;
            };
            Some(Saved::new(
                vec![("lookahead".to_owned(), f64::from(on))],
                b"adopted".to_vec(),
            ))
        }

        fn restore(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            *self.0.lock().expect("the test panics") = bytes.to_vec();
            Ok(())
        }
    }

    #[test]
    fn a_state_of_the_plugin_s_predecessor_is_taken_back_as_the_plugin_reads_it() {
        let instance = Instance::<Adopting>::new();
        assert!(instance.restore(b"OLD\x01", StateKind::Project).is_ok());
        assert_eq!(instance.parameters.plain(0usize), 1.0);
        assert_eq!(
            *instance.plugin.0.lock().expect("the test panics"),
            b"adopted"
        );
        assert!(matches!(
            instance.take_back(b"OLD", StateKind::Project),
            Restored::Nothing(_)
        ));
        assert!(
            instance
                .take_back_known(b"OLD", StateKind::Project)
                .is_none()
        );
        assert_eq!(instance.parameters.plain(0usize), 1.0);
    }

    #[test]
    fn an_edit_wakes_the_adapter_as_a_notice_does_and_waits_apart_from_the_notices() {
        let instance = Instance::<Lookahead>::new();
        let wakes = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&wakes);
        instance.wake_on_notice(Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
            true
        }));
        let edits = ParameterEdits::of(&instance.edits);
        edits.begin(0usize);
        edits.set(0usize, 1.0);
        assert_eq!(wakes.load(Ordering::Relaxed), 1, "once while edits wait");
        assert!(instance.take_notices().is_empty());
        let host = crate::testing::RecordingHost::default();
        instance.take_edits(&host);
        assert_eq!(
            host.take(),
            [
                crate::testing::HostEdit::Begin(0),
                crate::testing::HostEdit::Perform(0, 1.0)
            ]
        );
        edits.end(0usize);
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        instance.take_edits(&host);
        assert_eq!(host.take(), [crate::testing::HostEdit::End(0)]);
    }

    #[test]
    fn a_state_or_an_editor_s_value_set_after_a_handle_s_is_the_last() {
        let instance = Instance::<Lookahead>::new();
        let host = crate::testing::RecordingHost::default();
        let saved = instance.save(StateKind::Project);
        let edits = ParameterEdits::of(&instance.edits);
        edits.edit(0usize, 1.0);
        assert!(instance.restore(&saved, StateKind::Project).is_ok());
        instance.take_edits(&host);
        assert!(
            host.take().is_empty(),
            "the handle's older value is not told"
        );
        assert_eq!(instance.parameters.plain(0usize), 0.0);
        edits.edit(0usize, 1.0);
        let context = instance.editor_context(Rc::new(crate::editor::NoHost));
        context.set_normalized(0usize, 0.0);
        instance.take_edits(&host);
        assert!(host.take().is_empty(), "nor is it after the editor's");
        assert_eq!(instance.parameters.normalized(0usize), 0.0);
    }

    #[test]
    fn a_host_s_most_frames_past_the_bound_are_bounded() {
        let instance = Instance::<Lookahead>::new();
        assert!(instance.set_layout(Layout::Mono));
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: i32::MAX as usize,
            mode: ProcessMode::Realtime,
        });
        let setup = instance.prepared().setup().map(|setup| setup.max_frames);
        assert_eq!(setup, Some(MAX_BLOCK_FRAMES));
    }

    #[test]
    fn an_editor_s_value_the_parameter_has_from_a_handle_is_told() {
        use crate::testing::HostEdit;
        let instance = Instance::<Lookahead>::new();
        let edits = ParameterEdits::of(&instance.edits);
        edits.edit(0usize, 1.0);
        // The editor sets the value the handle gave before the host was told it.
        let editor_host = Rc::new(crate::testing::RecordingHost::default());
        let context = instance.editor_context(editor_host.clone());
        context.begin(0usize);
        context.set_normalized(0usize, 1.0);
        context.end(0usize);
        assert_eq!(
            editor_host.take(),
            [
                HostEdit::Begin(0),
                HostEdit::Perform(0, 1.0),
                HostEdit::End(0)
            ]
        );
        let host = crate::testing::RecordingHost::default();
        instance.take_edits(&host);
        assert!(host.take().is_empty(), "the handle's value is the editor's");
    }

    #[test]
    fn an_editor_reads_the_set_up_and_the_latency_the_host_was_told() {
        let instance = Instance::<Lookahead>::new();
        let context = instance.editor_context(Rc::new(crate::editor::NoHost));
        assert_eq!(context.setup(), None);
        assert_eq!(context.latency(), None, "before processing is set up");
        assert!(instance.set_layout(Layout::Mono));
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        assert_eq!(
            context.setup(),
            Some(Setup {
                sample_rate: 48_000.0,
                max_frames: 64,
                layout: Layout::Mono,
                input: Some(Layout::Mono),
                key: None,
                mode: ProcessMode::Realtime,
                role: Role::Insert,
                offline_edit: false,
                preview: false,
            })
        );
        assert_eq!(context.latency(), Some(0));
        // A lookahead switched on changes the latency once the host is told.
        instance.parameters.set_plain(0usize, 1.0);
        assert_eq!(context.latency(), Some(0));
        assert!(instance.update_latency());
        assert_eq!(context.latency(), Some(64));
        // A context made without the instance knows neither.
        let own = EditorContext::new(
            Arc::clone(&instance.parameters),
            Rc::new(crate::editor::NoHost),
        );
        assert_eq!((own.setup(), own.latency()), (None, None));
    }

    #[test]
    fn the_role_the_host_gives_is_the_editor_s_at_once_and_the_set_up_s() {
        let instance = Instance::<Lookahead>::new();
        let context = instance.editor_context(Rc::new(crate::editor::NoHost));
        assert_eq!(
            context.role(),
            Role::Insert,
            "until the host says otherwise"
        );
        instance.set_role(Role::AudioSuite);
        assert_eq!(
            context.role(),
            Role::AudioSuite,
            "before processing is set up"
        );
        assert!(instance.set_layout(Layout::Mono));
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Offline,
        });
        assert_eq!(
            context.setup().map(|setup| setup.role),
            Some(Role::AudioSuite)
        );
    }

    #[test]
    fn a_restored_state_s_latency_is_seen_and_the_host_s_kept() {
        let saved = Instance::<Lookahead>::new();
        saved.parameters.set_plain(0usize, 1.0);
        let state = saved.save(StateKind::Project);
        let instance = Instance::<Lookahead>::new();
        assert!(!instance.latency_changes(), "before processing is set up");
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        assert!(!instance.latency_changes());
        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert!(instance.latency_changes());
        assert_eq!(instance.latency(), 0);
        assert!(instance.update_latency());
        assert_eq!(instance.latency(), 64);
        assert!(!instance.latency_changes());
    }

    /// A target it keeps as a setting beside its parameters, and a count of the lines it heard, which is none.
    struct Counting {
        target: AtomicU32,
        heard: AtomicU32,
    }

    impl Plugin for Counting {
        const NAME: &'static str = "Counting";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Counting {
                target: AtomicU32::new(18),
                heard: AtomicU32::new(0),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn save(&self, _kind: StateKind) -> Vec<u8> {
            [&self.target, &self.heard]
                .map(|value| value.load(Ordering::Relaxed))
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect()
        }

        fn state_matches(&self, saved: &[u8], _kind: StateKind) -> bool {
            saved.get(..4) == Some(&self.target.load(Ordering::Relaxed).to_le_bytes()[..])
        }
    }

    #[test]
    fn a_state_matches_while_its_parameters_and_the_plugin_s_settings_do() {
        let instance = Instance::<Counting>::new();
        let state = instance.save(StateKind::Project);
        assert!(instance.state_matches(&state, StateKind::Project));
        instance.plugin.heard.store(3, Ordering::Relaxed);
        assert!(
            instance.state_matches(&state, StateKind::Project),
            "what was heard is no setting"
        );
        instance.plugin.target.store(23, Ordering::Relaxed);
        assert!(!instance.state_matches(&state, StateKind::Project));
        instance.plugin.target.store(18, Ordering::Relaxed);
        instance.parameters.set_plain(0usize, 1.0);
        assert!(!instance.state_matches(&state, StateKind::Project));
        assert!(!instance.state_matches(b"not a state", StateKind::Project));
    }

    #[test]
    fn a_refused_bypass_stays_off_whatever_sets_it() {
        let bypassed = Instance::<Lookahead>::new();
        let bypass = bypassed.parameters.bypass_index();
        bypassed.parameters.set_normalized(bypass, 1.0);
        let state = bypassed.save(StateKind::Project);

        let instance = Instance::<Lookahead>::new();
        let parameters = &instance.parameters;
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert!(parameters.bypassed());
        parameters.refuse_bypass();
        assert!(!parameters.bypassed(), "a bypass on already is turned off");

        assert!(!parameters.set_plain(bypass, 1.0), "the host's");
        assert!(!parameters.bypassed(), "the host's");

        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert!(!parameters.bypassed(), "a state's");

        let host = Rc::new(crate::testing::RecordingHost::default());
        instance
            .editor_context(host.clone())
            .set_normalized(bypass, 1.0);
        assert!(!parameters.bypassed(), "the editor's");
        assert!(host.take().is_empty(), "which the host is not told");

        ParameterEdits::of(&instance.edits).edit(bypass, 1.0);
        assert!(!parameters.bypassed(), "the plugin's");

        // A change held within a block, to a processor made since.
        let (mut active, _) = instance.activate().expect("the test plugin runs");
        active.change_at(parameters, bypass, 2, 1.0);
        let mut channels = [[0.5f32; 4]; 2];
        let mut channels = channels.each_mut().map(|channel| &mut channel[..]);
        active.process(
            &mut channels,
            parameters,
            Transport::new(),
            ProcessMode::Realtime,
        );
        assert!(!parameters.bypassed(), "a change's held for a frame");
    }

    #[test]
    fn a_project_s_state_compared_as_a_preset_leaves_out_the_bypass_but_not_the_plugin_s_settings()
    {
        let instance = Instance::<Counting>::new();
        let project = instance.save(StateKind::Project);
        instance
            .parameters
            .set_normalized(instance.parameters.bypass_index(), 1.0);
        assert!(!instance.state_matches(&project, StateKind::Project));
        assert!(
            instance.matches_as_preset(&project),
            "a preset leaves the bypass out"
        );
        instance.plugin.target.store(23, Ordering::Relaxed);
        assert!(
            !instance.matches_as_preset(&project),
            "the plugin's settings come from the project's state"
        );
        instance.plugin.target.store(18, Ordering::Relaxed);
        instance.parameters.set_plain(0usize, 1.0);
        assert!(!instance.matches_as_preset(&project));
    }

    /// Starts with its lookahead on, as a user's default preset could have it.
    struct LookingAhead;

    impl Plugin for LookingAhead {
        const NAME: &'static str = "Looking ahead";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            LookingAhead
        }

        fn initial_values(&self, parameters: &Parameters) {
            parameters.set_plain(0usize, 1.0);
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
    fn a_new_instance_starts_where_the_plugin_sets_it_and_a_state_still_restores() {
        let instance = Instance::<LookingAhead>::new();
        assert_eq!(instance.parameters.plain(0usize), 1.0);
        assert_eq!(
            LOOKAHEAD[0].default, 0.0,
            "the default stays the host's reset"
        );
        let state = Instance::<Lookahead>::new().save(StateKind::Project);
        assert!(instance.restore(&state, StateKind::Project).is_ok());
        assert_eq!(instance.parameters.plain(0usize), 0.0);
    }

    /// Two factory presets of the lookahead.
    struct Presets;

    impl Plugin for Presets {
        const NAME: &'static str = "Presets";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        const PRESETS: &'static [Preset] = &[
            Preset::new("ahead", "Ahead", &[("lookahead", 1.0)]),
            Preset::new("default", "Default", &[]),
        ];
        type Processor = Passing;

        fn new() -> Self {
            Presets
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
    fn a_factory_preset_sets_its_values_and_the_defaults_of_the_rest() {
        let instance = Instance::<Presets>::new();
        assert!(instance.apply_preset(0));
        assert_eq!(instance.parameters.plain(0usize), 1.0);
        assert!(instance.apply_preset(1));
        assert_eq!(instance.parameters.plain(0usize), 0.0);
        assert!(!instance.apply_preset(2));
    }

    /// How many parameters the wide plugin has.
    const WIDE: usize = 2_048;
    /// How many of its presets set every parameter.
    const WIDE_FULL: usize = 32;
    /// How long each wide parameter's id is: as long as `band_12_q_gain`.
    const WIDE_ID: usize = 14;
    /// The wide parameters' ids, one after another: each `parameter_` and four hexadecimal digits of its index.
    const WIDE_IDS: &[u8; WIDE * WIDE_ID] = &{
        const PREFIX: &[u8] = b"parameter_";
        let mut ids = [0; WIDE * WIDE_ID];
        let mut at = 0;
        while at < ids.len() {
            let place = at % WIDE_ID;
            ids[at] = if place < PREFIX.len() {
                PREFIX[place]
            } else {
                b"0123456789abcdef"[(at / WIDE_ID) >> (4 * (WIDE_ID - 1 - place)) & 0xF]
            };
            at += 1;
        }
        ids
    };

    /// The id of the wide parameter at `index`.
    const fn wide_id(index: usize) -> &'static str {
        let (id, _) = WIDE_IDS
            .as_slice()
            .split_at(WIDE_ID * index)
            .1
            .split_at(WIDE_ID);
        match std::str::from_utf8(id) {
            Ok(id) => id,
            Err(_) => panic!("a test parameter's id is hexadecimal digits, which are text"),
        }
    }

    static WIDE_PARAMETERS: [Parameter; WIDE] = {
        let mut list = [Parameter::new("", "", Range::Toggle, 0.0); WIDE];
        let mut index = 0;
        while index < WIDE {
            list[index] = Parameter::new(wide_id(index), wide_id(index), Range::Toggle, 0.0);
            index += 1;
        }
        list
    };

    /// Every wide parameter on.
    static WIDE_ON: [(&str, f64); WIDE] = {
        let mut values = [("", 0.0); WIDE];
        let mut index = 0;
        while index < WIDE {
            values[index] = (wide_id(index), 1.0);
            index += 1;
        }
        values
    };

    /// The last wide parameter on.
    const WIDE_LAST_ON: [(&str, f64); 1] = [(wide_id(WIDE - 1), 1.0)];

    /// The wide plugin's presets: its defaults, the last parameter on, then `WIDE_FULL` of every parameter on, each
    /// named by a parameter's id.
    static WIDE_PRESETS: [Preset; 2 + WIDE_FULL] = {
        let mut presets = [Preset::new("default", "Default", &[]); 2 + WIDE_FULL];
        presets[1] = Preset::new("last-on", "Last On", &WIDE_LAST_ON);
        let mut index = 2;
        while index < presets.len() {
            presets[index] = Preset::new(wide_id(index), wide_id(index), &WIDE_ON);
            index += 1;
        }
        presets
    };

    /// Thousands of toggles of ids as long as a plugin's, and presets that set each of them, which its build checks as
    /// any plugin's.
    struct Wide;

    impl Plugin for Wide {
        const NAME: &'static str = "Wide";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &WIDE_PARAMETERS;
        const PRESETS: &'static [Preset] = &WIDE_PRESETS;
        type Processor = Passing;

        fn new() -> Self {
            Wide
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
    fn a_plugin_of_thousands_of_parameters_builds_and_applies_its_presets() {
        let instance = Instance::<Wide>::new();
        assert_eq!(instance.parameters.count(), WIDE + 1);
        assert!(instance.apply_preset(WIDE_FULL + 1));
        assert_eq!(instance.parameters.plain(0usize), 1.0);
        assert_eq!(instance.parameters.plain(WIDE - 1), 1.0);
        assert!(instance.apply_preset(1));
        assert_eq!(instance.parameters.plain(0usize), 0.0);
        assert_eq!(instance.parameters.plain(WIDE - 1), 1.0);
        assert!(instance.apply_preset(0));
        assert_eq!(instance.parameters.plain(WIDE - 1), 0.0);
    }

    #[test]
    fn by_default_a_state_matches_while_the_plugin_saves_the_same() {
        let instance = Instance::<Lookahead>::new();
        let preset = instance.save(StateKind::Preset);
        instance
            .parameters
            .set_normalized(instance.parameters.bypass_index(), 1.0);
        assert!(
            instance.state_matches(&preset, StateKind::Preset),
            "a preset leaves the bypass out"
        );
        instance.parameters.set_plain(0usize, 1.0);
        assert!(!instance.state_matches(&preset, StateKind::Preset));
    }

    /// A tail as long as the lookahead's setting.
    struct Ringing;

    impl Plugin for Ringing {
        const NAME: &'static str = "Ringing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Passing;

        fn new() -> Self {
            Ringing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn tail(&self, _setup: &Setup, parameters: &Parameters) -> Tail {
            Tail::Samples(100 + parameters.plain(0usize) as u32)
        }
    }

    #[test]
    fn the_tail_never_waits_for_a_thread_that_changes_the_set_up() {
        let instance = Arc::new(Instance::<Ringing>::new());
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        assert_eq!(instance.tail(), Tail::Samples(100));
        let (told, heard) = std::sync::mpsc::channel();
        instance.configured.change(|_| {
            let instance = Arc::clone(&instance);
            std::thread::spawn(move || told.send(instance.tail()));
            assert_eq!(
                heard.recv_timeout(std::time::Duration::from_secs(10)).ok(),
                Some(Tail::Samples(100)),
                "the tail last found, at once"
            );
        });
        instance.parameters.set_plain(0usize, 1.0);
        assert_eq!(instance.tail(), Tail::Samples(101));
    }

    #[test]
    fn a_tail_is_told_the_host_once_it_changes() {
        let instance = Instance::<Ringing>::new();
        assert!(!instance.update_tail(), "none before processing is set up");
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        assert!(instance.update_tail());
        assert!(!instance.update_tail());
        instance.parameters.set_plain(0usize, 1.0);
        assert!(instance.update_tail());
    }

    /// An instrument that keeps the default tail, and takes notes and MIDI, a key or an auxiliary input as told.
    struct Sounding<const NOTES: bool, const KEY: bool, const AUX: bool>;

    impl<const NOTES: bool, const KEY: bool, const AUX: bool> Plugin for Sounding<NOTES, KEY, AUX> {
        const NAME: &'static str = "Sounding";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const BUSES: &'static [Buses] = &[Buses::instrument(Layout::Stereo)];
        const MIDI_INPUT: bool = NOTES;
        const SIDECHAIN: bool = KEY;
        const AUX_INPUTS: &'static [AuxBus] = if AUX {
            &[AuxBus::new("Return", Layout::Stereo)]
        } else {
            &[]
        };
        type Processor = Passing;

        fn new() -> Self {
            Sounding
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
    fn a_plugin_with_nothing_in_sounds_on_by_default() {
        fn tail<P: Plugin>() -> Tail {
            let instance = Instance::<P>::new();
            instance.set_up(Processing {
                sample_rate: 48_000.0,
                max_frames: 64,
                mode: ProcessMode::Realtime,
            });
            instance.tail()
        }
        for (what, tail, expected) in [
            (
                "nothing",
                tail::<Sounding<false, false, false>>(),
                Tail::Infinite,
            ),
            ("notes", tail::<Sounding<true, false, false>>(), Tail::None),
            ("a key", tail::<Sounding<false, true, false>>(), Tail::None),
            (
                "an auxiliary input",
                tail::<Sounding<false, false, true>>(),
                Tail::None,
            ),
            ("audio", tail::<Lookahead>(), Tail::None),
        ] {
            assert_eq!(tail, expected, "{what} in");
        }
    }

    /// Reads the lookahead twice a block, a host's thread changing it between the reads.
    struct Rereading {
        parameters: Arc<Parameters>,
        reads: Arc<std::sync::Mutex<Vec<(f64, f64)>>>,
    }

    impl Processor for Rereading {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let first = block.plain(0usize);
            self.parameters.set_plain(0usize, 1.0 - first);
            if let Ok(mut reads) = self.reads.lock() {
                reads.push((first, block.plain(0usize)));
            }
        }

        fn reset(&mut self) {}
    }

    /// Its processor changes the shared parameters it is given as it reads them.
    struct Changing {
        shared: std::sync::OnceLock<Arc<Parameters>>,
        reads: Arc<std::sync::Mutex<Vec<(f64, f64)>>>,
    }

    impl Plugin for Changing {
        const NAME: &'static str = "Changing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &LOOKAHEAD;
        type Processor = Rereading;

        fn new() -> Self {
            Changing {
                shared: std::sync::OnceLock::new(),
                reads: Arc::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Rereading, PluginError> {
            Ok(Rereading {
                parameters: Arc::clone(self.shared.get().ok_or("the test panics")?),
                reads: Arc::clone(&self.reads),
            })
        }
    }

    #[test]
    fn an_activated_processor_s_blocks_hold_their_values() {
        let instance = Instance::<Changing>::new();
        let _ = instance.plugin.shared.set(Arc::clone(&instance.parameters));
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        let (mut active, _) = instance.activate().expect("the test panics");
        let mut samples = [0.0f32; 64];
        active.process(
            &mut [&mut samples],
            &instance.parameters,
            crate::block::Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(
            *instance
                .plugin
                .reads
                .lock()
                .expect("no test thread panicked while holding the lock"),
            [(0.0, 0.0)]
        );
    }

    const LARGE_SAMPLES: usize = 8 * 1024;

    /// 32 KB, as a processor holding its engine's buffers in place.
    struct Large {
        samples: [f32; LARGE_SAMPLES],
    }

    impl Processor for Large {
        fn process(&mut self, _block: &mut Block<'_, '_>) {
            std::hint::black_box(&mut self.samples);
        }

        fn reset(&mut self) {}
    }

    struct Holding;

    impl Plugin for Holding {
        const NAME: &'static str = "Holding";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Large;

        fn new() -> Self {
            Holding
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Large, PluginError> {
            Ok(Large {
                samples: [0.0; LARGE_SAMPLES],
            })
        }
    }

    #[test]
    fn a_large_processor_starts_on_a_thread_of_a_small_stack() {
        // The stack of the thread pluginval sets an AU's processing up on.
        let started = std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(|| {
                let instance = Instance::<Holding>::new();
                instance.set_up(Processing {
                    sample_rate: 48_000.0,
                    max_frames: 64,
                    mode: ProcessMode::Realtime,
                });
                instance.activate().is_ok()
            })
            .expect("the test panics")
            .join()
            .expect("the test panics");
        assert!(started);
    }

    /// Declares a plugin of `Passing` named `$name`, with the items `$items`.
    macro_rules! shaped {
        ($name:ident, $($items:item)*) => {
            struct $name;

            impl Plugin for $name {
                const NAME: &'static str = stringify!($name);
                const VENDOR: &'static str = "plugframe";
                const VERSION: &'static str = "0";
                const PARAMETERS: &'static [Parameter] = &[];
                $($items)*
                type Processor = Passing;

                fn new() -> Self {
                    $name
                }

                fn processor(
                    &self,
                    _setup: &Setup,
                    _parameters: &Parameters,
                ) -> Result<Passing, PluginError> {
                    Ok(Passing)
                }
            }
        };
    }

    shaped! {
        Widening,
        const BUSES: &'static [Buses] = &[
            Buses::effect(Layout::Mono),
            Buses::new(Layout::Mono, Layout::Stereo),
            Buses::effect(Layout::Stereo),
        ];
        const SIDECHAIN: bool = true;
    }
    shaped! {
        Synth,
        const BUSES: &'static [Buses] = &[
            Buses::instrument(Layout::Surround51),
            Buses::instrument(Layout::Stereo),
        ];
        const MIDI_INPUT: bool = true;
    }
    shaped! {
        Arpeggiator,
        const BUSES: &'static [Buses] = &[Buses::NONE];
        const MIDI_INPUT: bool = true;
        const MIDI_OUTPUT: bool = true;
    }
    shaped! {
        Splitter,
        const MIDI_INPUT: bool = true;
        const MIDI_OUTPUT: bool = true;
        const MIDI_OUTPUTS: &'static [&'static str] = &["Kick", "Snare"];
    }
    shaped! {
        Vocoder,
        const MIDI_INPUT: bool = true;
    }
    shaped! {
        Surround,
        const LAYOUTS: &'static [Layout] = &[Layout::Stereo, Layout::Surround51];
        const DEFAULT_BUSES: Option<Buses> = Some(Buses::effect(Layout::Surround51));
    }
    shaped! {
        Narrowing,
        const BUSES: &'static [Buses] = &[
            Buses::effect(Layout::Stereo),
            Buses::new(Layout::Stereo, Layout::Mono),
        ];
        const DEFAULT_BUSES: Option<Buses> = Some(Buses::new(Layout::Stereo, Layout::Mono));
    }

    #[test]
    fn a_host_that_chooses_none_gets_the_plugin_s_default_pair() {
        let bus = Instance::<Surround>::new().prepared().bus;
        assert_eq!(
            (bus.buses, bus.layout),
            (Buses::effect(Layout::Surround51), Layout::Surround51)
        );
        let bus = Instance::<Narrowing>::new().prepared().bus;
        assert_eq!(
            (bus.buses, bus.layout),
            (Buses::new(Layout::Stereo, Layout::Mono), Layout::Mono)
        );
    }

    #[test]
    fn a_plugin_s_shape_and_kind_come_from_its_buses_and_its_midi() {
        assert_eq!(Shape::of::<Lookahead>().kind(), Kind::Effect);
        assert_eq!(Shape::of::<Widening>().kind(), Kind::Effect);
        assert_eq!(Shape::of::<Vocoder>().kind(), Kind::MidiControlledEffect);
        assert_eq!(
            Shape::of::<Synth>(),
            Shape {
                input: false,
                output: true,
                midi_input: true,
                midi_output: false,
            }
        );
        assert_eq!(midi_outputs::<Synth>(), &[] as &[&str]);
        assert_eq!(midi_outputs::<Arpeggiator>().len(), 1);
        assert_eq!(midi_outputs::<Splitter>(), ["Kick", "Snare"]);
        assert_eq!(Shape::of::<Synth>().kind(), Kind::Instrument);
        assert_eq!(Shape::of::<Arpeggiator>().kind(), Kind::MidiEffect);
        assert_eq!(
            [
                Kind::Effect,
                Kind::MidiControlledEffect,
                Kind::Instrument,
                Kind::MidiEffect
            ]
            .map(Kind::name),
            [
                "effect",
                "midi-controlled-effect",
                "instrument",
                "midi-effect"
            ]
        );
        assert_eq!(
            buses::<Lookahead>(),
            [Buses::effect(Layout::Mono), Buses::effect(Layout::Stereo)],
            "a plugin that lists no pairs takes its layouts the same in and out"
        );
    }

    #[test]
    fn a_host_chooses_among_the_pairs() {
        let instance = Instance::<Widening>::new();
        let bus = instance.prepared().bus;
        assert_eq!(
            (bus.buses, bus.layout),
            (Buses::new(Layout::Mono, Layout::Stereo), Layout::Stereo),
            "the first pair with a stereo output"
        );
        assert!(!instance.set_buses(Buses::new(Layout::Stereo, Layout::Mono)));
        assert!(instance.set_layout(Layout::Stereo));
        assert_eq!(instance.prepared().bus.buses, Buses::effect(Layout::Stereo));
        assert_eq!(instance.layout_of(1), Some(Layout::Mono));
        // A key takes the layouts of the pairs.
        assert!(instance.takes_key(Layout::Stereo));
        assert!(!instance.takes_key(Layout::Surround51));
        assert!(instance.set_buses(Buses::new(Layout::Mono, Layout::Stereo)));
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        let setup = instance.prepared().setup();
        assert_eq!(
            setup.map(|setup| (setup.input, setup.layout)),
            Some((Some(Layout::Mono), Layout::Stereo))
        );
    }

    #[test]
    fn an_instrument_and_a_midi_effect_have_no_input() {
        let instance = Instance::<Synth>::new();
        assert_eq!(
            instance.prepared().bus.buses,
            Buses::instrument(Layout::Stereo)
        );
        assert!(!instance.takes_layout(Layout::Stereo));
        assert_eq!(instance.layout_of(2), None);
        let instance = Instance::<Arpeggiator>::new();
        instance.set_up(Processing {
            sample_rate: 48_000.0,
            max_frames: 64,
            mode: ProcessMode::Realtime,
        });
        let setup = instance.prepared().setup();
        assert_eq!(
            setup.map(|setup| (setup.input, setup.layout)),
            Some((None, Layout::Mono)),
            "a plugin without audio is mono, of no channels"
        );
        assert!(instance.activate().is_ok());
    }
}
