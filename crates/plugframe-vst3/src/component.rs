//! The plugin class: one object that is the processor and its own edit controller, as the SDK's single component
//! effect is, so that both read the same parameters. Its audio buses are the main input and output of one of the
//! plugin's pairs of layouts, an instrument's output without an input and a MIDI effect's none, and for a plugin with a
//! key input an auxiliary input bus, mono, stereo or one of the plugin's layouts, which the host turns on as the user
//! picks a key. The plugin's auxiliary inputs are auxiliary input buses after the key's, and its auxiliary outputs
//! auxiliary output buses after the main output, each of its own layout alone and off until the host turns it on. A
//! plugin that takes notes and MIDI has an event input bus, and one that sends them an event output bus.
//! Its component state is plugframe's, the parameters and the plugin's own, a preset's or a project's as the host's
//! stream says.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use plugframe::panics;
#[cfg(not(target_os = "linux"))]
use plugframe::wrapper::MainTimer as NoticesTimer;
use plugframe::wrapper::{
    self, Active, AudioSlot, GetConfigVar, Instance, KeptEditor, MAX_AUX, NOTICE_PERIOD, Restored,
    Shape,
};
use plugframe::{
    AuxBus, AuxDirection, Host, HostEdits, Layout, Notice, Plugin, Preset, StateKind,
    TransportRequest,
};
#[cfg(target_os = "linux")]
use vst3::Steinberg::Linux::IRunLoop;
use vst3::Steinberg::Vst::ChannelContext::IInfoListener;
use vst3::Steinberg::Vst::RestartFlags_::{
    kIoTitlesChanged, kLatencyChanged, kNoteExpressionChanged, kParamTitlesChanged,
    kParamValuesChanged,
};
use vst3::Steinberg::Vst::{
    BusDirection, BusDirections_, BusInfo, BusInfo_, BusTypes_, IAudioProcessor, IComponent,
    IComponentHandler, IComponentHandler2, IComponentHandler2Trait, IComponentHandlerBusActivation,
    IComponentHandlerBusActivationTrait, IComponentHandlerTrait, IComponentTrait, IEditController,
    IEditControllerHostEditing, IHostApplication, IHostApplicationTrait, IMidiMapping,
    INoteExpressionController, INoteExpressionPhysicalUIMapping, IParameterFunctionName,
    IProcessContextRequirements, IRemapParamID, IUnitInfo, IoMode, IoModes_, MediaType,
    MediaTypes_, RoutingInfo, SpeakerArrangement, String128, ViewType,
};
use vst3::Steinberg::{
    FUnknown, IBStream, IPluginBaseTrait, TBool, TUID, kInternalError, kInvalidArgument,
    kNotImplemented, kResultFalse, kResultOk, kResultTrue, tresult,
};
use vst3::com_scrape_types::{Guid, InterfaceList, MakeHeader, Wrapper};
use vst3::{Class, ComPtr, ComRef, Interface};

use crate::Vst3Plugin;
use crate::enums;
use crate::events::{Incoming, Outgoing};
use crate::gain_reduction::ReductionMeter;
use crate::midi;
use crate::orchestral::IInfo;
use crate::presonus::IGainReductionInfo;
use crate::processing::HostProcessing;
use crate::programs;
use crate::progress::HostProgress;
use crate::reaper;
use crate::replaced;
#[cfg(target_os = "linux")]
use crate::run_loop::{self, Timer as NoticesTimer};
use crate::stream;
use crate::strings;
use crate::transport_control;
use crate::units::{self, Unit};

/// The host's component handler.
pub(crate) struct Handler(pub(crate) ComPtr<IComponentHandler>);

// SAFETY: the host gives its handler on its UI thread and it is called there alone, as the SDK asks; the other
// threads only move the pointer with the component, never call it.
unsafe impl Send for Handler {}

/// What the component and its editor's view share: the instance, the audio thread's side of it, and the host's
/// handler.
pub(crate) struct Shared<P: Vst3Plugin> {
    pub(crate) instance: Instance<P>,
    /// The audio thread's side while processing is active.
    pub(crate) audio: AudioSlot<<P as Plugin>::Processor>,
    /// Whether the host has processing active, between `setActive`'s calls. Held across turning processing on or off
    /// and across making and handing over a processor for a new latency, so that a processor made for processing set
    /// up before never takes the place of one put in after, whichever threads a host calls these on.
    active: Mutex<bool>,
    handler: Mutex<Option<Handler>>,
    /// The factory preset chosen last, by the host or the editor, by index; `NO_PROGRAM` before one is chosen or a
    /// state restored.
    program: AtomicUsize,
    /// Whether the host processes: it then sends the processor each change and tells the controller the values besides,
    /// at a time of its own.
    pub(crate) processing: HostProcessing,
    /// Whether the host set the I/O mode to offline processing, which the next set-up's `Setup::offline_edit` takes.
    pub(crate) offline_io: AtomicBool,
    /// Whether a timer of the contexts' or the handler's run loop tells the host the plugin's notices: the one of an
    /// editor's frame then leaves them to it.
    #[cfg(target_os = "linux")]
    pub(crate) ticks: AtomicBool,
}

/// What `Shared::program` holds before a factory preset is chosen or a state restored: the program change parameter is
/// at the first preset, and choosing that one applies it.
const NO_PROGRAM: usize = usize::MAX;

/// The key input's bus, for a plugin with one: whether the host turned it on. Its layout is the instance's.
#[derive(Default)]
pub(crate) struct KeyBus {
    /// Off until the host turns it on.
    pub(crate) active: AtomicBool,
    /// The surround layout of the main bus the key's was last brought to; `None` while the main bus is mono or stereo.
    pub(crate) followed: Mutex<Option<Followed>>,
}

/// The main bus's surround layout, as the key input's bus follows it.
pub(crate) struct Followed {
    pub(crate) main: Layout,
    /// The key's arrangement before the main bus became surround, which it takes again after.
    pub(crate) before: SpeakerArrangement,
}

/// The auxiliary buses, by their index among the plugin's auxiliary inputs and outputs: whether each is on, as the host
/// last said. Until it says, one the plugin has on from the start is on, as the host takes a default active bus to be,
/// and the others are off.
pub(crate) struct AuxBuses {
    pub(crate) inputs: [AtomicBool; MAX_AUX],
    pub(crate) outputs: [AtomicBool; MAX_AUX],
}

impl AuxBuses {
    /// The auxiliary buses of a plugin with `inputs` and `outputs`, before the host turns any on or off.
    fn new(inputs: &[AuxBus], outputs: &[AuxBus]) -> Self {
        let on = |buses: &[AuxBus]| {
            std::array::from_fn(|index| {
                AtomicBool::new(buses.get(index).is_some_and(AuxBus::is_on_from_start))
            })
        };
        Self {
            inputs: on(inputs),
            outputs: on(outputs),
        }
    }
}

/// The arrangement the host last gave each audio bus that took it, by the bus's index in its direction: 0 before any.
/// Two arrangements may be one layout, their channels in orders of their own, so that the process call reads here which
/// of them the host's buffers are in.
#[derive(Default)]
pub(crate) struct Arrangements {
    inputs: [AtomicU64; MAX_AUX + 2],
    outputs: [AtomicU64; MAX_AUX + 1],
}

impl Arrangements {
    /// The bus `index` of `dir`; `None` for an index no plugin has a bus of.
    fn bus(&self, dir: BusDirection, index: i32) -> Option<&AtomicU64> {
        let index = usize::try_from(index).ok()?;
        if dir == BusDirections_::kInput as BusDirection {
            self.inputs.get(index)
        } else {
            self.outputs.get(index)
        }
    }

    /// Notes that the bus `index` of `dir` took `arrangement`.
    pub(crate) fn set(&self, dir: BusDirection, index: i32, arrangement: SpeakerArrangement) {
        if let Some(bus) = self.bus(dir, index) {
            bus.store(arrangement, Ordering::Relaxed);
        }
    }

    /// The arrangement the bus `index` of `dir` last took; 0 for none yet.
    pub(crate) fn get(&self, dir: BusDirection, index: i32) -> SpeakerArrangement {
        self.bus(dir, index)
            .map_or(0, |bus| bus.load(Ordering::Relaxed))
    }
}

/// The event buses, for a plugin with them: whether the host has each on. On until the host turns one off, as hosts
/// that never turn buses on give events all the same.
pub(crate) struct EventBuses {
    /// The input's: off, the processor gets none of the host's events.
    pub(crate) input: AtomicBool,
    /// Each output's: off, the host gets none of the events the processor sends through it.
    pub(crate) outputs: Box<[AtomicBool]>,
}

impl EventBuses {
    /// Those of a plugin with `outputs` MIDI outputs.
    fn new(outputs: usize) -> Self {
        Self {
            input: AtomicBool::new(true),
            outputs: (0..outputs).map(|_| AtomicBool::new(true)).collect(),
        }
    }
}

pub(crate) struct Component<P: Vst3Plugin> {
    pub(crate) shared: Arc<Shared<P>>,
    /// For the UI thread, during an explicit program edit by the host: whether its first value is still to come.
    pub(crate) first_program_edit: Cell<Option<bool>>,
    /// The units below the root.
    pub(crate) units: Box<[Unit]>,
    /// The key input's bus, for a plugin with one.
    pub(crate) key: KeyBus,
    /// The auxiliary buses, for a plugin with them.
    pub(crate) aux: AuxBuses,
    /// The arrangement each audio bus last took.
    pub(crate) arrangements: Arrangements,
    /// The event buses, for a plugin with them.
    pub(crate) event_buses: EventBuses,
    /// Whether the main input's layout, as processing was last activated, is not the output's, as an instrument's, which
    /// has none: the input is then apart from the output's channels.
    pub(crate) apart: AtomicBool,
    /// What the audio thread keeps of the host's events between process calls, for a plugin that takes notes and MIDI.
    pub(crate) incoming: Mutex<Incoming>,
    /// The notes the plugin sent that have not ended, for a plugin that sends notes and MIDI. They outlive a reset and
    /// a processor handed over: plugframe ends them in the next block, under the ids kept here.
    pub(crate) outgoing: Mutex<Outgoing>,
    /// The values of the MIDI controllers' parameters the host reads back, by their index in the block, as `f64` bits:
    /// each as the host last set it or as the processor last got it. For a plugin that takes notes and MIDI, which has
    /// them.
    pub(crate) controllers: Box<[AtomicU64]>,
    /// The gain reduction the host reads, for a plugin with `GAIN_REDUCTION_METER`.
    pub(crate) reduction: ReductionMeter,
    /// The editor, made as the host first asks for a view and kept while the instance lives; on the host's UI thread
    /// alone, as the SDK makes and closes views.
    pub(crate) editor: RefCell<Option<Rc<KeptEditor>>>,
    /// What tells the host the plugin's notices, on its UI thread, from `initialize` to `terminate`; on Linux, where the
    /// contexts' run loop takes no timer, while the host gives a handler whose run loop does.
    notices: RefCell<Option<NoticesTimer>>,
    /// REAPER's function that says what it restores a state for, where REAPER is the host, from `initialize` to
    /// `terminate`.
    reaper: Mutex<Option<GetConfigVar>>,
    /// The run loop of the context the host initialized the component with, or of the one it set on the factory where
    /// that one gives none; on its UI thread alone.
    #[cfg(target_os = "linux")]
    context_run_loop: RefCell<Option<ComPtr<IRunLoop>>>,
    /// Whether that run loop took the notices' timer as the host initialized the component.
    #[cfg(target_os = "linux")]
    context_ticks: Cell<bool>,
}

/// Every interface the class has, those only some plugins offer last.
type All = (
    IComponent,
    IAudioProcessor,
    IProcessContextRequirements,
    IEditController,
    IUnitInfo,
    IParameterFunctionName,
    IInfoListener,
    IRemapParamID,
    IEditControllerHostEditing,
    IMidiMapping,
    INoteExpressionController,
    INoteExpressionPhysicalUIMapping,
    IGainReductionInfo,
    IInfo,
);

/// The interfaces of `P`'s class as hosts find them: host editing for a plugin with factory presets,
/// those for notes and MIDI only for a plugin that takes them, the
/// gain reduction's only for one that shows it, and the articulations' only for one that plays them, so that another is
/// the class it would be without them.
pub(crate) struct Interfaces<P>(PhantomData<fn() -> P>);

// SAFETY: the header is `All`'s, and `query` gives `All`'s offsets within it, or none.
unsafe impl<P: Vst3Plugin> InterfaceList for Interfaces<P> {
    type Header = <All as InterfaceList>::Header;

    fn query(iid: &Guid) -> Option<isize> {
        let midi = [
            IMidiMapping::IID,
            INoteExpressionController::IID,
            INoteExpressionPhysicalUIMapping::IID,
        ];
        if P::PRESETS.is_empty() && *iid == IEditControllerHostEditing::IID {
            return None;
        }
        if !P::MIDI_INPUT && midi.contains(iid) {
            return None;
        }
        if !P::GAIN_REDUCTION_METER && *iid == IGainReductionInfo::IID {
            return None;
        }
        if !P::ARTICULATIONS && *iid == IInfo::IID {
            return None;
        }
        All::query(iid)
    }
}

// SAFETY: the header is `All`'s for the same class and wrapper, which `query` gives the offsets of.
unsafe impl<P, C, W> MakeHeader<C, W> for Interfaces<P>
where
    P: Vst3Plugin,
    C: Class,
    W: Wrapper<C>,
    All: MakeHeader<C, W>,
{
    const HEADER: Self::Header = <All as MakeHeader<C, W>>::HEADER;
}

impl<P: Vst3Plugin> Class for Component<P> {
    type Interfaces = Interfaces<P>;
}

impl<P: Vst3Plugin> Component<P> {
    pub(crate) fn new() -> Self {
        // Each check a constant of its own, which the compiler gives as many steps as it allows one.
        const { programs::check(P::PARAMETERS) };
        const { replaced::check(P::CLASS_ID, P::REPLACES, P::PARAMETERS) };
        const {
            if P::MIDI_INPUT {
                midi::check(P::PARAMETERS);
            }
        };
        let controllers = (0..if P::MIDI_INPUT { midi::COUNT } else { 0 })
            .filter_map(midi::id_at)
            .map(|id| AtomicU64::new(midi::default_normalized(id).to_bits()))
            .collect();
        let instance = Instance::<P>::new();
        Self {
            first_program_edit: Cell::new(None),
            units: units::below_root(&instance.parameters),
            shared: Arc::new(Shared {
                instance,
                audio: AudioSlot::default(),
                active: Mutex::new(false),
                handler: Mutex::new(None),
                program: AtomicUsize::new(NO_PROGRAM),
                processing: HostProcessing::default(),
                offline_io: AtomicBool::new(false),
                #[cfg(target_os = "linux")]
                ticks: AtomicBool::new(false),
            }),
            key: KeyBus::default(),
            aux: AuxBuses::new(P::AUX_INPUTS, P::AUX_OUTPUTS),
            arrangements: Arrangements::default(),
            event_buses: EventBuses::new(wrapper::midi_outputs::<P>().len()),
            apart: AtomicBool::new(false),
            incoming: Mutex::new(
                Incoming::new(P::MIDI_INPUT, P::NOTE_EXPRESSIONS)
                    .with_articulations(P::ARTICULATIONS),
            ),
            outgoing: Mutex::new(Outgoing::new(P::MIDI_OUTPUT, P::NOTE_EXPRESSIONS)),
            controllers,
            reduction: ReductionMeter::default(),
            editor: RefCell::new(None),
            notices: RefCell::new(None),
            reaper: Mutex::new(None),
            #[cfg(target_os = "linux")]
            context_run_loop: RefCell::new(None),
            #[cfg(target_os = "linux")]
            context_ticks: Cell::new(false),
        }
    }

    /// What REAPER restores a state for, asked within the restore; a project for another host.
    fn reaper_restored_kind(&self) -> StateKind {
        let get_config_var = *self.reaper.lock().unwrap_or_else(PoisonError::into_inner);
        get_config_var.map_or(StateKind::Project, |get_config_var| {
            // SAFETY: the function is REAPER's, of the context it initialized the component with, and REAPER is
            // restoring a state on this thread.
            unsafe { wrapper::restored_kind(get_config_var) }
        })
    }

    /// Takes the run loop of the context the host set on the factory, before the host initializes the component.
    #[cfg(target_os = "linux")]
    pub(crate) fn set_run_loop(&self, run_loop: Option<ComPtr<IRunLoop>>) {
        *self.context_run_loop.borrow_mut() = run_loop;
    }

    /// The run loop of the host's contexts, or of its component handler where they give none.
    #[cfg(target_os = "linux")]
    pub(crate) fn run_loop(&self) -> Option<ComPtr<IRunLoop>> {
        let of_a_context = self.context_run_loop.borrow().clone();
        of_a_context.or_else(|| self.handler_run_loop())
    }

    #[cfg(target_os = "linux")]
    fn handler_run_loop(&self) -> Option<ComPtr<IRunLoop>> {
        self.shared.handler()?.cast()
    }

    /// Has the run loop of the handler the host gave now tell it the plugin's notices, where its contexts' took no
    /// timer: the contexts' tells them from `initialize` to `terminate`, whatever the handler.
    #[cfg(target_os = "linux")]
    pub(crate) fn handler_changed(&self) {
        if !self.context_ticks.get() {
            self.start_notices(self.handler_run_loop());
        }
    }

    /// Has `run_loop`, where the host gave it, tell the host the plugin's notices from here on; whether it does.
    #[cfg(target_os = "linux")]
    fn start_notices(&self, run_loop: Option<ComPtr<IRunLoop>>) -> bool {
        let timer = run_loop.and_then(|run_loop| {
            let tick = |shared: &Arc<Shared<P>>| shared.tell_notices();
            self.shared.notices_timer(run_loop, tick)
        });
        let started = timer.is_some();
        self.shared.ticks.store(started, Ordering::Relaxed);
        // The one before is released once the cell is no longer borrowed, as its release calls the host.
        let _before = self.notices.replace(timer);
        started
    }
}

impl<P: Vst3Plugin> Shared<P> {
    /// A timer of `run_loop` that calls `tick`, which tells the host the plugin's notices, until it is dropped.
    #[cfg(target_os = "linux")]
    pub(crate) fn notices_timer(
        self: &Arc<Self>,
        run_loop: ComPtr<IRunLoop>,
        tick: impl Fn(&Arc<Self>) + 'static,
    ) -> Option<NoticesTimer> {
        let shared = Arc::clone(self);
        NoticesTimer::start(run_loop, NOTICE_PERIOD, Box::new(move || tick(&shared)))
    }

    /// On the host's UI thread: takes the host's handler, or lets it go. The progresses the one before shows end there,
    /// and the next is told of those that run.
    pub(crate) fn set_handler(&self, handler: Option<Handler>) {
        let mut held = self
            .handler
            .lock()
            .expect("no thread panicked while holding the host's component handler");
        let pointer =
            |handler: &Option<Handler>| handler.as_ref().map(|handler| handler.0.as_ptr());
        let changed = pointer(&held) != pointer(&handler);
        let before = std::mem::replace(&mut *held, handler);
        // The one before is called and released without the lock, as the host may call back.
        drop(held);
        if changed {
            self.instance
                .restart_progress(|| Some(HostProgress(before.as_ref()?.0.cast()?)));
        }
    }

    /// The host's handler, if it gave one, taken out of its lock so that the host may call back while it is used.
    pub(crate) fn handler(&self) -> Option<ComPtr<IComponentHandler>> {
        self.handler
            .lock()
            .expect("no thread panicked while holding the host's component handler")
            .as_ref()
            .map(|handler| handler.0.clone())
    }

    /// Tells the host, on its UI thread, to read again what `flags` name.
    pub(crate) fn restart(&self, flags: i32) {
        if let Some(handler) = self.handler() {
            // SAFETY: the host's handler is alive while it is held, and is called on the UI thread.
            unsafe { handler.restartComponent(flags) };
        }
    }

    /// The factory preset chosen last, by index; none before one is chosen or a state restored.
    pub(crate) fn program(&self) -> Option<usize> {
        let program = self.program.load(Ordering::Relaxed);
        (program != NO_PROGRAM).then_some(program)
    }

    /// On the host's UI thread: applies a program and tells the host to read the values and latency again.
    /// The first value of an explicit host edit can choose even the program last chosen. Otherwise the same value
    /// is a host syncing its parameters, which leaves the user's edits and the restored state alone.
    pub(crate) fn choose_program(&self, index: usize, first_edit: bool) -> bool {
        if !first_edit && self.program() == Some(index) {
            return true;
        }
        if !self.instance.apply_preset(index) {
            // The host moved the program change parameter itself: it reads back the program still chosen, the first if
            // none was, which it may send back without the parameters taking that preset.
            self.keep_program();
            self.restart(kParamValuesChanged);
            return false;
        }
        self.program.store(index, Ordering::Relaxed);
        let latency = if self.update_latency() {
            kLatencyChanged
        } else {
            0
        };
        self.restart(kParamValuesChanged | latency);
        true
    }

    /// On the host's UI thread, after the editor set the parameters to the factory preset `preset`: the program change
    /// parameter takes it, and the host reads it again.
    pub(crate) fn preset_applied(&self, preset: &Preset) {
        let Some(index) = P::PRESETS
            .iter()
            .position(|factory| factory.id() == preset.id() && factory.values() == preset.values())
        else {
            return;
        };
        if self.program.swap(index, Ordering::Relaxed) != index {
            self.restart(kParamValuesChanged);
        }
    }

    /// After a state is restored: the program change parameter's value, the first preset if none was chosen, counts as
    /// chosen, so that a host sending it back as it syncs its values leaves the restored parameters as they are.
    fn keep_program(&self) {
        let _ = self
            .program
            .compare_exchange(NO_PROGRAM, 0, Ordering::Relaxed, Ordering::Relaxed);
    }

    /// On the host's UI thread: drops the processor the audio thread took a new one's place of, and tells the host the
    /// plugin's notices, and the edits it made through its `ParameterEdits`, once it gave its handler, which takes
    /// them, and what its progresses did; before, they wait. Then it calls the plugin's `on_main_thread` where it asked
    /// for that. A new latency reaches the processing as `update_latency` says; a tail the host reads again itself, new
    /// names as it is told the titles changed, the parameters' or the buses', and new texts as it is told the values
    /// did.
    pub(crate) fn tell_notices(self: &Arc<Self>) {
        self.audio.drop_retired();
        let Some(handler) = self.handler() else {
            return;
        };
        let notices = self.instance.take_notices();
        if notices.contains(Notice::Latency) && self.update_latency() {
            // SAFETY: the host's handler is alive while it is held, and is called on the UI thread.
            unsafe { handler.restartComponent(kLatencyChanged) };
        }
        if notices.contains(Notice::ParameterNames) {
            // SAFETY: as above.
            unsafe { handler.restartComponent(kParamTitlesChanged) };
        }
        if notices.contains(Notice::ParameterTexts) {
            // SAFETY: as above.
            unsafe { handler.restartComponent(kParamValuesChanged) };
        }
        if notices.contains(Notice::AuxNames) {
            // SAFETY: as above.
            unsafe { handler.restartComponent(kIoTitlesChanged) };
        }
        if notices.contains(Notice::Articulations) {
            // The articulations' interface names no flag of its own; the note expressions', which VST3 has the
            // articulations' tags be, is the nearest there is, so that a host reading it so asks for both again.
            // SAFETY: as above.
            unsafe { handler.restartComponent(kNoteExpressionChanged) };
        }
        if notices.contains(Notice::State)
            && let Some(handler) = handler.cast::<IComponentHandler2>()
        {
            // SAFETY: as above.
            unsafe { handler.setDirty(1) };
        }
        // The host may let the component go within a call, as it runs its own loop in one: the timer that calls this
        // holds what is shared until it returns, and `handler` the host's object.
        self.instance
            .tell_progress(|| handler.cast().map(HostProgress));
        let edits = || HandlerEdits(Arc::downgrade(self));
        self.instance.take_edits(&edits());
        if let Some(call) = self.instance.main_thread_call(|| Rc::new(edits())) {
            call();
        }
    }

    /// On the host's UI thread, after a parameter that changes the latency changed: tells the host if it did.
    pub(crate) fn latency_may_have_changed(&self) {
        if self.update_latency() {
            self.restart(kLatencyChanged);
        }
    }

    /// On the host's UI thread: notes the latency the parameters give now; whether it changed. While processing is
    /// active a processor is made with it before the host is told, which the audio thread takes as its next call
    /// starts, as a host may read the new latency and go on processing without setting processing up again, as REAPER
    /// does, and would then compensate for a latency the processor does not have. One that cannot be made leaves the
    /// processor and the latency as they are.
    fn update_latency(&self) -> bool {
        let active = self.active_lock();
        if !*active {
            return self.instance.update_latency();
        }
        if !self.instance.latency_changes() {
            return false;
        }
        let told = self.instance.latency();
        let Some(made) = self.make_processor() else {
            return false;
        };
        self.audio.hand_over(made);
        self.instance.latency() != told
    }

    /// Whether processing is on, held while it is turned on or off or a processor is handed over. A plugin's panic
    /// while it is held, as it makes or drops a processor, poisons it; the flag is off before a processor goes and on
    /// only once one is in place, so it is still true, and the host's next call goes on from it.
    fn active_lock(&self) -> MutexGuard<'_, bool> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The processor for the processing set up; none where the plugin could not make one.
    fn make_processor(&self) -> Option<Active<P>> {
        match self.instance.activate() {
            Ok((active, _latency)) => Some(active),
            Err(error) => {
                log::error!("{error}");
                None
            }
        }
    }

    /// On the host's UI thread, as it turns processing on or off: the processor made for it, or dropped, once a
    /// process call running now has returned; whether it could be made. Without one, the audio thread processes
    /// nothing.
    fn set_active(&self, active: bool) -> bool {
        let mut is_active = self.active_lock();
        *is_active = false;
        self.audio.set(None);
        // After the process call running now, which may have noted its block meanwhile.
        self.processing.stop();
        if !active {
            return true;
        }
        let Some(made) = self.make_processor() else {
            return false;
        };
        self.audio.set(Some(made));
        *is_active = true;
        true
    }

    /// The numeric id of the parameter at `index`.
    pub(crate) fn id(&self, index: usize) -> Option<u32> {
        self.instance
            .parameters
            .info(index)
            .map(|parameter| parameter.numeric_id())
    }

    /// On the host's UI thread: asks the host's handler to start or stop playing; whether it took the request.
    pub(crate) fn request_transport(&self, request: TransportRequest) -> bool {
        self.handler()
            .is_some_and(|handler| transport_control::request(&handler, request))
    }

    /// On the host's UI thread: tells the host's handler, if it gave one, that a change of the parameter at `index`
    /// begins.
    pub(crate) fn begin_edit(&self, index: usize) {
        if let (Some(id), Some(handler)) = (self.id(index), self.handler()) {
            // SAFETY: the host's handler is alive while it is held, and is called on the UI thread.
            unsafe { handler.beginEdit(id) };
        }
    }

    /// On the host's UI thread: tells the host's handler, if it gave one, that the parameter at `index` is now
    /// `normalized`, and the host the latency, if the parameter changed it.
    pub(crate) fn perform_edit(&self, index: usize, normalized: f64) {
        if let (Some(id), Some(handler)) = (self.id(index), self.handler()) {
            // SAFETY: as in `begin_edit`.
            unsafe { handler.performEdit(id, normalized) };
        }
        if self.instance.changes_latency(index) {
            self.latency_may_have_changed();
        }
    }

    /// On the host's UI thread: tells the host's handler, if it gave one, that the change of the parameter at `index`
    /// ends.
    pub(crate) fn end_edit(&self, index: usize) {
        if let (Some(id), Some(handler)) = (self.id(index), self.handler()) {
            // SAFETY: as in `begin_edit`.
            unsafe { handler.endEdit(id) };
        }
    }

    /// On the host's UI thread: tells the host's handler, if it has groups of edits, that the edits from here to
    /// `finish_group` are made at one time.
    pub(crate) fn start_group(&self) {
        if let Some(handler) = self.handler_2() {
            // SAFETY: as in `begin_edit`.
            unsafe { handler.startGroupEdit() };
        }
    }

    /// On the host's UI thread: tells the host's handler, if it has groups of edits, that those made at one time are
    /// done.
    pub(crate) fn finish_group(&self) {
        if let Some(handler) = self.handler_2() {
            // SAFETY: as in `begin_edit`.
            unsafe { handler.finishGroupEdit() };
        }
    }

    /// On the host's UI thread: asks the host's handler to show the editor; whether it says it did or will. It may ask
    /// for the view within the call.
    pub(crate) fn open_editor(&self) -> bool {
        self.handler_2()
            // SAFETY: as in `begin_edit`; the name is a constant of the SDK's.
            .is_some_and(|handler| unsafe {
                handler.requestOpenEditor(ViewType::kEditor) == kResultOk
            })
    }

    /// On the host's UI thread: asks the host's handler to turn the plugin's key input on or off; whether it took the
    /// request.
    pub(crate) fn activate_sidechain(&self, on: bool) -> bool {
        self.activate_bus(
            BusDirections_::kInput as BusDirection,
            Component::<P>::key_bus(),
            on,
        )
    }

    /// On the host's UI thread: asks the host's handler to turn the auxiliary bus at `index` among the plugin's of
    /// `direction` on or off; whether it took the request.
    pub(crate) fn activate_aux(&self, direction: AuxDirection, index: usize, on: bool) -> bool {
        let dir = match direction {
            AuxDirection::Input => BusDirections_::kInput,
            AuxDirection::Output => BusDirections_::kOutput,
        } as BusDirection;
        i32::try_from(index)
            .is_ok_and(|index| self.activate_bus(dir, Component::<P>::first_aux(dir) + index, on))
    }

    /// Asks the host's handler to turn the audio bus `index` of `dir` on or off; whether it took the request, which it
    /// may answer with `activateBus` within the call.
    fn activate_bus(&self, dir: BusDirection, index: i32, on: bool) -> bool {
        self.handler()
            .and_then(|handler| handler.cast::<IComponentHandlerBusActivation>())
            // SAFETY: as in `begin_edit`.
            .is_some_and(|handler| unsafe {
                let audio = MediaTypes_::kAudio as MediaType;
                handler.requestBusActivation(audio, dir, index, TBool::from(on)) == kResultOk
            })
    }

    /// The host's handler, if it gave one that has the second interface.
    fn handler_2(&self) -> Option<ComPtr<IComponentHandler2>> {
        self.handler()?.cast()
    }
}

/// What the host does for the plugin outside its editor, on its UI thread: its handler takes the edits, the presets
/// applied and the transport's requests, as it takes the editor's. A context the plugin keeps past the component, or
/// past `terminate`, which lets the handler go, reaches nothing.
struct HandlerEdits<P: Vst3Plugin>(Weak<Shared<P>>);

impl<P: Vst3Plugin> HostEdits for HandlerEdits<P> {
    fn begin(&self, index: usize) {
        if let Some(shared) = self.0.upgrade() {
            shared.begin_edit(index);
        }
    }

    fn perform(&self, index: usize, normalized: f64) {
        if let Some(shared) = self.0.upgrade() {
            shared.perform_edit(index, normalized);
        }
    }

    fn end(&self, index: usize) {
        if let Some(shared) = self.0.upgrade() {
            shared.end_edit(index);
        }
    }

    fn start_group(&self) {
        if let Some(shared) = self.0.upgrade() {
            shared.start_group();
        }
    }

    fn finish_group(&self) {
        if let Some(shared) = self.0.upgrade() {
            shared.finish_group();
        }
    }

    fn resize(&self, _width: f64, _height: f64) -> bool {
        false
    }

    fn preset_applied(&self, preset: &Preset) {
        if let Some(shared) = self.0.upgrade() {
            shared.preset_applied(preset);
        }
    }

    fn request_transport(&self, request: TransportRequest) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shared| shared.request_transport(request))
    }

    fn open_editor(&self) -> bool {
        self.0.upgrade().is_some_and(|shared| shared.open_editor())
    }

    fn activate_sidechain(&self, on: bool) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shared| shared.activate_sidechain(on))
    }

    fn activate_aux(&self, direction: AuxDirection, index: usize, on: bool) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shared| shared.activate_aux(direction, index, on))
    }
}

impl<P: Vst3Plugin> Component<P> {
    /// The index of the key input's bus among the audio input buses: after the main input, or first for a plugin
    /// without one.
    pub(crate) fn key_bus() -> i32 {
        i32::from(Shape::of::<P>().input)
    }

    /// Whether the bus `index` of `media_type` in `dir` is the key input's.
    pub(crate) fn is_key_bus(&self, media_type: MediaType, dir: BusDirection, index: i32) -> bool {
        P::SIDECHAIN
            && media_type == MediaTypes_::kAudio as MediaType
            && dir == BusDirections_::kInput as BusDirection
            && index == Self::key_bus()
    }

    /// The index of the first auxiliary bus among the audio buses of `dir`: after the main input and the key's, or
    /// after the main output.
    pub(crate) fn first_aux(dir: BusDirection) -> i32 {
        let shape = Shape::of::<P>();
        if dir == BusDirections_::kInput as BusDirection {
            i32::from(shape.input) + i32::from(P::SIDECHAIN)
        } else {
            i32::from(shape.output)
        }
    }

    /// The plugin's auxiliary inputs, or its outputs, as `dir` says.
    pub(crate) fn aux_buses(dir: BusDirection) -> &'static [AuxBus] {
        if dir == BusDirections_::kInput as BusDirection {
            P::AUX_INPUTS
        } else {
            P::AUX_OUTPUTS
        }
    }

    /// The index among the plugin's auxiliary inputs, or its outputs, of the bus `index` of `media_type` in `dir`, with
    /// the bus; `None` where it is not an auxiliary bus.
    pub(crate) fn aux_bus(
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
    ) -> Option<(usize, AuxBus)> {
        if media_type != MediaTypes_::kAudio as MediaType {
            return None;
        }
        let aux = usize::try_from(index.checked_sub(Self::first_aux(dir))?).ok()?;
        Self::aux_buses(dir).get(aux).map(|&bus| (aux, bus))
    }

    /// Whether the bus `index` of `media_type` in `dir` is the main input's or output's: an instrument has no main
    /// input, and a MIDI effect neither.
    pub(crate) fn is_main_bus(media_type: MediaType, dir: BusDirection, index: i32) -> bool {
        let shape = Shape::of::<P>();
        let main = if dir == BusDirections_::kInput as BusDirection {
            shape.input
        } else {
            shape.output
        };
        media_type == MediaTypes_::kAudio as MediaType && index == 0 && main
    }

    /// The names of the plugin's event buses in `dir`: an input one for a plugin that takes notes and MIDI, and an
    /// output one for each MIDI output of one that sends them.
    fn event_buses(dir: BusDirection) -> &'static [&'static str] {
        if dir != BusDirections_::kInput as BusDirection {
            wrapper::midi_outputs::<P>()
        } else if P::MIDI_INPUT {
            &["MIDI In"]
        } else {
            &[]
        }
    }

    /// The place among the plugin's event buses in `dir`, and the name, of the bus `index` of `media_type`, where it is
    /// one of them.
    fn event_bus(
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
    ) -> Option<(usize, &'static str)> {
        let index = usize::try_from(index)
            .ok()
            .filter(|_| media_type == MediaTypes_::kEvent as MediaType)?;
        Self::event_buses(dir).get(index).map(|&name| (index, name))
    }
}

impl<P: Vst3Plugin> IPluginBaseTrait for Component<P> {
    /// On the host's UI thread, as the SDK calls it.
    unsafe fn initialize(&self, context: *mut FUnknown) -> tresult {
        panics::caught(kInternalError, || {
            #[cfg(target_os = "linux")]
            // SAFETY: as below.
            if let Some(run_loop) = unsafe { run_loop::given(context) } {
                // The one before is released once the cell is no longer borrowed, as its release calls the host.
                let _before = self.context_run_loop.replace(Some(run_loop));
            }
            // SAFETY: the host passes its live context, or null.
            if let Some(context) = unsafe { ComRef::from_raw(context) }
                && let Some(application) = context.cast::<IHostApplication>()
            {
                let mut name: String128 = [0; 128];
                // SAFETY: the host's application is alive for the call, and the name writable.
                let result = unsafe { application.getName(&mut name) };
                if result == kResultOk || result == kResultTrue {
                    let mut host = Host::default();
                    host.name = Some(strings::read_utf16(&name));
                    self.shared.instance.plugin.set_host(&host);
                }
            }
            // SAFETY: as above.
            let get_config_var = unsafe { reaper::get_config_var(context) };
            *self.reaper.lock().unwrap_or_else(PoisonError::into_inner) = get_config_var;
            #[cfg(not(target_os = "linux"))]
            {
                let shared = Arc::clone(&self.shared);
                let timer =
                    NoticesTimer::start(NOTICE_PERIOD, Box::new(move || shared.tell_notices()));
                if timer.is_none() {
                    log::warn!(
                        "the system made no timer: the host is not told the plugin's notices"
                    );
                }
                *self.notices.borrow_mut() = timer;
            }
            #[cfg(target_os = "linux")]
            {
                let of_a_context = self.context_run_loop.borrow().clone();
                self.context_ticks.set(self.start_notices(of_a_context));
                self.handler_changed();
                if !self.shared.ticks.load(Ordering::Relaxed) {
                    log::info!(
                        "the host's contexts give no run loop that takes a timer: it is told the plugin's notices once its handler or its editor's frame gives one"
                    );
                }
            }
            kResultOk
        })
    }

    unsafe fn terminate(&self) -> tresult {
        panics::caught(kInternalError, || {
            // Released once the cell is no longer borrowed, as its release calls the host.
            drop(self.notices.take());
            #[cfg(target_os = "linux")]
            self.shared.ticks.store(false, Ordering::Relaxed);
            *self.reaper.lock().unwrap_or_else(PoisonError::into_inner) = None;
            self.shared.set_handler(None);
            kResultOk
        })
    }
}

impl<P: Vst3Plugin> IComponentTrait for Component<P> {
    unsafe fn getControllerClassId(&self, _class_id: *mut TUID) -> tresult {
        panics::caught(kInternalError, || {
            // The component is its own controller.
            kNotImplemented
        })
    }

    /// Cubase's Direct Offline Processing sets offline processing before `initialize`; a mode set later is held for
    /// the next `setupProcessing` too. The advanced mode is real time.
    unsafe fn setIoMode(&self, mode: IoMode) -> tresult {
        panics::caught(kInternalError, || {
            self.shared.offline_io.store(
                mode == enums::as_i32(IoModes_::kOfflineProcessing),
                Ordering::Relaxed,
            );
            kResultOk
        })
    }

    unsafe fn getBusCount(&self, media_type: MediaType, dir: BusDirection) -> i32 {
        panics::caught(0, || {
            if media_type == MediaTypes_::kEvent as MediaType {
                Self::event_buses(dir).len() as i32
            } else if media_type != MediaTypes_::kAudio as MediaType {
                0
            } else {
                Self::first_aux(dir) + Self::aux_buses(dir).len() as i32
            }
        })
    }

    unsafe fn getBusInfo(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
        bus: *mut BusInfo,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let input = dir == BusDirections_::kInput as BusDirection;
            let key = self.is_key_bus(media_type, dir, index);
            let events = Self::event_bus(media_type, dir, index);
            let layouts = self.shared.instance.prepared().bus;
            let aux = Self::aux_bus(media_type, dir, index);
            if !(Self::is_main_bus(media_type, dir, index)
                || key
                || events.is_some()
                || aux.is_some())
                || bus.is_null()
            {
                return kInvalidArgument;
            }
            // SAFETY: the host passes a valid, writable `BusInfo`, checked not null above.
            let bus = unsafe { &mut *bus };
            bus.mediaType = media_type;
            bus.direction = dir;
            if let Some((_, name)) = events {
                // MIDI's channels.
                bus.channelCount = 16;
                strings::copy_utf16(name, &mut bus.name);
                bus.busType = enums::as_i32(BusTypes_::kMain);
                bus.flags = enums::as_u32(BusInfo_::BusFlags_::kDefaultActive);
                return kResultOk;
            }
            if key {
                // Off until the user picks a key.
                bus.channelCount = layouts.key.map_or(0, Layout::channels) as i32;
                strings::copy_utf16("Sidechain", &mut bus.name);
                bus.busType = enums::as_i32(BusTypes_::kAux);
                bus.flags = 0;
                return kResultOk;
            }
            if let Some((index, aux)) = aux {
                let direction = if input {
                    AuxDirection::Input
                } else {
                    AuxDirection::Output
                };
                let name = self.shared.instance.aux_name(direction, index);
                bus.channelCount = aux.layout().channels() as i32;
                strings::copy_utf16(name.as_deref().unwrap_or(aux.name()), &mut bus.name);
                bus.busType = enums::as_i32(BusTypes_::kAux);
                // Off until the user routes it, unless the plugin has it on from the start.
                bus.flags = 0;
                if aux.is_on_from_start() {
                    bus.flags |= enums::as_u32(BusInfo_::BusFlags_::kDefaultActive);
                }
                if aux.is_control_voltage() {
                    bus.flags |= enums::as_u32(BusInfo_::BusFlags_::kIsControlVoltage);
                }
                return kResultOk;
            }
            let (layout, name) = if input {
                (layouts.buses.input(), "Input")
            } else {
                (layouts.buses.output(), "Output")
            };
            bus.channelCount = layout.map_or(0, Layout::channels) as i32;
            strings::copy_utf16(name, &mut bus.name);
            bus.busType = enums::as_i32(BusTypes_::kMain);
            bus.flags = enums::as_u32(BusInfo_::BusFlags_::kDefaultActive);
            kResultOk
        })
    }

    unsafe fn getRoutingInfo(
        &self,
        _in_info: *mut RoutingInfo,
        _out_info: *mut RoutingInfo,
    ) -> tresult {
        panics::caught(kInternalError, || kNotImplemented)
    }

    /// The host turns a bus on or off: the key input's is off until the user picks a key, and the processor gets none
    /// while it is, nor an auxiliary bus while it is off; while an event bus is off, no events pass through it.
    unsafe fn activateBus(
        &self,
        media_type: MediaType,
        dir: BusDirection,
        index: i32,
        state: TBool,
    ) -> tresult {
        panics::caught(kInternalError, || {
            if self.is_key_bus(media_type, dir, index) {
                self.key.active.store(state != 0, Ordering::Relaxed);
            } else if let Some((aux, _)) = Self::aux_bus(media_type, dir, index) {
                let buses = if dir == BusDirections_::kInput as BusDirection {
                    &self.aux.inputs
                } else {
                    &self.aux.outputs
                };
                buses[aux].store(state != 0, Ordering::Relaxed);
            } else if let Some((index, _)) = Self::event_bus(media_type, dir, index) {
                let bus = if dir == BusDirections_::kInput as BusDirection {
                    &self.event_buses.input
                } else {
                    &self.event_buses.outputs[index]
                };
                bus.store(state != 0, Ordering::Relaxed);
            }
            kResultOk
        })
    }

    unsafe fn setActive(&self, state: TBool) -> tresult {
        panics::caught(kInternalError, || {
            self.shared.set_active(false);
            if state == 0 {
                return kResultOk;
            }
            // The notes the host gave ids and its controllers' values end with the processing they played in, and so do
            // the notes the plugin sent, which the processor made next knows nothing of and does not end.
            self.restart_incoming();
            self.outgoing
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .restart();
            // The buses stay as they are while processing is active.
            let buses = self.shared.instance.prepared().bus.buses;
            self.apart
                .store(buses.input() != buses.output(), Ordering::Relaxed);
            if self.shared.set_active(true) {
                kResultOk
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn setState(&self, state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid stream or null.
            let Some(state) = (unsafe { ComRef::from_raw(state) }) else {
                return kInvalidArgument;
            };
            let Some(bytes) = stream::read_all(state) else {
                return kResultFalse;
            };
            // The host learns the values the state set, though the plugin did not take back its own part of it.
            let (bytes, marked) = stream::unmarked(&bytes);
            let kind = stream::kind(state)
                .or(marked)
                .unwrap_or_else(|| self.reaper_restored_kind());
            let plugin = match self.shared.instance.take_back(bytes, kind) {
                Restored::Nothing(_) => return kResultFalse,
                Restored::Parameters(plugin) => plugin,
            };
            self.shared.keep_program();
            let latency = if self.shared.update_latency() {
                kLatencyChanged
            } else {
                0
            };
            self.shared.restart(kParamValuesChanged | latency);
            if plugin.is_ok() {
                kResultOk
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn getState(&self, state: *mut IBStream) -> tresult {
        panics::caught(kInternalError, || {
            // SAFETY: the host passes a valid stream or null.
            let Some(state) = (unsafe { ComRef::from_raw(state) }) else {
                return kInvalidArgument;
            };
            let kind = stream::kind(state).unwrap_or(StateKind::Project);
            stream::write_all(
                state,
                &stream::marked(self.shared.instance.save(kind), kind),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ptr;
    use std::sync::atomic::{AtomicI32, AtomicU32};
    use std::sync::{Mutex, OnceLock};

    use plugframe::{
        EditorContext, HostNotifier, Param, Parameter, ParameterEdits, Parameters, PluginError,
        ProgressKind, Range, Setup, StateKind,
    };
    use vst3::ComWrapper;
    use vst3::Steinberg::Vst::{
        IEditControllerHostEditingTrait, IEditControllerTrait, IProgress, IProgress_,
        IProgressTrait, ParamID, ParamValue,
    };
    use vst3::Steinberg::int32;

    use super::*;
    use crate::stream::tests::Passing;
    use crate::stream::tests::Stream;

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];

    /// A gain that takes back no state of its own.
    struct Refusing;

    impl Plugin for Refusing {
        const NAME: &'static str = "Refusing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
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

    impl Vst3Plugin for Refusing {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// A host's component handler that keeps the flags of the restarts it is asked for.
    struct Restarts(Arc<AtomicI32>);

    impl Class for Restarts {
        type Interfaces = (IComponentHandler,);
    }

    impl IComponentHandlerTrait for Restarts {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, flags: int32) -> tresult {
            self.0.fetch_or(flags, Ordering::Relaxed);
            kResultOk
        }
    }

    #[test]
    fn a_state_the_plugin_refuses_fails_and_the_host_learns_the_values_it_set() {
        let saved = Component::<Refusing>::new();
        saved.shared.instance.parameters.set_plain(0usize, 3.0);
        let project = Stream::host(None, saved.shared.instance.save(StateKind::Project));
        let restarts = Arc::new(AtomicI32::new(0));
        let handler = ComWrapper::new(Restarts(Arc::clone(&restarts)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let restored = Component::<Refusing>::new();
        // SAFETY: the component, the handler and the streams are alive for each call.
        unsafe {
            assert_eq!(restored.setComponentHandler(handler.as_ptr()), kResultOk);
            assert_eq!(
                IComponentTrait::setState(&restored, project.as_ptr()),
                kResultFalse
            );
            assert_ne!(restarts.load(Ordering::Relaxed) & kParamValuesChanged, 0);
            // Not a state plugframe saved: nothing changed, and the host is told nothing.
            let untouched = Component::<Refusing>::new();
            assert_eq!(untouched.setComponentHandler(handler.as_ptr()), kResultOk);
            restarts.store(0, Ordering::Relaxed);
            let other = Stream::host(None, b"not a state".to_vec());
            assert_eq!(
                IComponentTrait::setState(&untouched, other.as_ptr()),
                kResultFalse
            );
            assert_eq!(untouched.shared.program(), None);
        }
        assert_eq!(restarts.load(Ordering::Relaxed), 0);
        assert_eq!(restored.shared.instance.parameters.plain(0usize), 3.0);
    }

    /// A delay the user sets beside its parameters, which it tells the host of, counting the processors it makes and
    /// keeping the delay it made the last with, and naming its auxiliary output for it.
    struct Delaying {
        notifier: OnceLock<HostNotifier>,
        delay: AtomicU32,
        made: AtomicU32,
        made_with: AtomicU32,
    }

    impl Plugin for Delaying {
        const NAME: &'static str = "Delaying";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        const AUX_INPUTS: &'static [AuxBus] = &[
            AuxBus::new("Return", Layout::Stereo),
            AuxBus::new("Pitch", Layout::Mono).control_voltage(),
        ];
        const AUX_OUTPUTS: &'static [AuxBus] =
            &[AuxBus::new("Direct", Layout::Stereo).on_from_start()];
        type Processor = Passing;

        fn new() -> Self {
            Delaying {
                notifier: OnceLock::new(),
                delay: AtomicU32::new(0),
                made: AtomicU32::new(0),
                made_with: AtomicU32::new(0),
            }
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.notifier.set(notifier);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            self.made.fetch_add(1, Ordering::Relaxed);
            let delay = self.delay.load(Ordering::Relaxed);
            if delay == Self::REFUSED {
                return Err("the test plugin takes back no state of its own".into());
            }
            self.made_with.store(delay, Ordering::Relaxed);
            Ok(Passing)
        }

        fn latency(&self, _setup: &Setup, _parameters: &Parameters) -> u32 {
            self.delay.load(Ordering::Relaxed)
        }

        fn aux_name(
            &self,
            direction: AuxDirection,
            _index: usize,
            _parameters: &Parameters,
        ) -> Option<String> {
            let delay = self.delay.load(Ordering::Relaxed);
            (direction == AuxDirection::Output && delay != 0).then(|| format!("Late {delay}"))
        }
    }

    impl Delaying {
        /// The delay the plugin makes no processor for.
        const REFUSED: u32 = 999;
    }

    impl Vst3Plugin for Delaying {
        const CLASS_ID: [u32; 4] = [9, 10, 11, 12];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// A host's component handler, with the second interface, that keeps the flags of the restarts it is asked for and
    /// whether it was told the state is dirty.
    struct Dirtying {
        restarts: Arc<AtomicI32>,
        dirty: Arc<AtomicBool>,
    }

    impl Class for Dirtying {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }

    impl IComponentHandlerTrait for Dirtying {
        unsafe fn beginEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn performEdit(&self, _id: ParamID, _value: ParamValue) -> tresult {
            kResultOk
        }

        unsafe fn endEdit(&self, _id: ParamID) -> tresult {
            kResultOk
        }

        unsafe fn restartComponent(&self, flags: int32) -> tresult {
            self.restarts.fetch_or(flags, Ordering::Relaxed);
            kResultOk
        }
    }

    impl IComponentHandler2Trait for Dirtying {
        unsafe fn setDirty(&self, state: TBool) -> tresult {
            self.dirty.store(state != 0, Ordering::Relaxed);
            kResultOk
        }

        unsafe fn requestOpenEditor(&self, _name: vst3::Steinberg::FIDString) -> tresult {
            kResultFalse
        }

        unsafe fn startGroupEdit(&self) -> tresult {
            kResultOk
        }

        unsafe fn finishGroupEdit(&self) -> tresult {
            kResultOk
        }
    }

    /// Sets processing up for `component`, in real time.
    fn set_up(component: &Component<Delaying>) {
        let mut setup = vst3::Steinberg::Vst::ProcessSetup {
            processMode: crate::enums::as_i32(vst3::Steinberg::Vst::ProcessModes_::kRealtime),
            symbolicSampleSize: crate::enums::as_i32(
                vst3::Steinberg::Vst::SymbolicSampleSizes_::kSample32,
            ),
            maxSamplesPerBlock: 64,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        let set_up = unsafe {
            vst3::Steinberg::Vst::IAudioProcessorTrait::setupProcessing(component, &mut setup)
        };
        assert_eq!(set_up, kResultOk);
    }

    /// A `Delaying`'s notifier.
    fn notifier(component: &Component<Delaying>) -> &HostNotifier {
        component
            .shared
            .instance
            .plugin
            .notifier
            .get()
            .expect("the plugin is given its notifier as it is made")
    }

    #[test]
    fn notices_wait_for_the_host_s_handler_and_then_reach_it() {
        let component = Component::<Delaying>::new();
        let shared = &component.shared;
        let notifier = notifier(&component);
        set_up(&component);
        shared.instance.plugin.delay.store(64, Ordering::Relaxed);
        notifier.notify(Notice::Latency);
        notifier.notify(Notice::State);
        shared.tell_notices();
        assert_eq!(shared.instance.latency(), 0, "not told before the handler");

        let restarts = Arc::new(AtomicI32::new(0));
        let dirty = Arc::new(AtomicBool::new(false));
        let handler = ComWrapper::new(Dirtying {
            restarts: Arc::clone(&restarts),
            dirty: Arc::clone(&dirty),
        })
        .to_com_ptr::<IComponentHandler>()
        .expect("the class implements the interface it is cast to");
        // SAFETY: the component and the handler are alive for the call.
        let connected = unsafe { component.setComponentHandler(handler.as_ptr()) };
        assert_eq!(connected, kResultOk);
        shared.tell_notices();
        assert_eq!(restarts.load(Ordering::Relaxed), kLatencyChanged);
        assert!(dirty.load(Ordering::Relaxed));
        assert_eq!(shared.instance.latency(), 64);

        restarts.store(0, Ordering::Relaxed);
        dirty.store(false, Ordering::Relaxed);
        shared.tell_notices();
        assert_eq!(restarts.load(Ordering::Relaxed), 0, "told once");
        assert!(!dirty.load(Ordering::Relaxed));
    }

    #[test]
    fn an_auxiliary_bus_tells_the_host_its_name_now_that_it_is_on_from_the_start_and_carries_voltages()
     {
        let component = Component::<Delaying>::new();
        let bus = |direction, index| {
            // SAFETY: zeroed, a bus's info is all numbers and arrays of them; the component is alive for the call,
            // which writes the info.
            unsafe {
                let mut info: BusInfo = std::mem::zeroed();
                assert_eq!(
                    component.getBusInfo(
                        MediaTypes_::kAudio as MediaType,
                        direction as BusDirection,
                        index,
                        &mut info,
                    ),
                    kResultOk
                );
                (strings::read_utf16(&info.name), info.flags)
            }
        };
        let (input, output) = (BusDirections_::kInput, BusDirections_::kOutput);
        let on = enums::as_u32(BusInfo_::BusFlags_::kDefaultActive);
        let voltage = enums::as_u32(BusInfo_::BusFlags_::kIsControlVoltage);
        assert_eq!(bus(input, 1), ("Return".to_owned(), 0));
        assert_eq!(bus(input, 2), ("Pitch".to_owned(), voltage));
        assert_eq!(bus(output, 1), ("Direct".to_owned(), on));
        // On without the host turning it on, until it turns it off.
        let active = |buses: &[AtomicBool; MAX_AUX]| {
            buses
                .iter()
                .map(|bus| bus.load(Ordering::Relaxed))
                .collect::<Vec<_>>()
        };
        assert_eq!(active(&component.aux.inputs), [false; MAX_AUX]);
        assert!(active(&component.aux.outputs)[0]);
        // SAFETY: the component is alive for the call.
        let turned_off = unsafe {
            component.activateBus(
                MediaTypes_::kAudio as MediaType,
                output as BusDirection,
                1,
                0,
            )
        };
        assert_eq!(turned_off, kResultOk);
        assert_eq!(active(&component.aux.outputs), [false; MAX_AUX]);

        let restarts = Arc::new(AtomicI32::new(0));
        let handler = ComWrapper::new(Restarts(Arc::clone(&restarts)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        // SAFETY: the component and the handler are alive for the call.
        let connected = unsafe { component.setComponentHandler(handler.as_ptr()) };
        assert_eq!(connected, kResultOk);
        let plugin = &component.shared.instance.plugin;
        plugin.delay.store(64, Ordering::Relaxed);
        notifier(&component).notify(Notice::AuxNames);
        component.shared.tell_notices();
        assert_eq!(restarts.load(Ordering::Relaxed), kIoTitlesChanged);
        assert_eq!(bus(output, 1), ("Late 64".to_owned(), on));
        notifier(&component).notify(Notice::Articulations);
        component.shared.tell_notices();
        assert_eq!(
            restarts.load(Ordering::Relaxed),
            kIoTitlesChanged | kNoteExpressionChanged
        );
    }

    #[test]
    fn a_new_latency_while_processing_is_active_makes_the_processor_again_with_it() {
        let component = Component::<Delaying>::new();
        let shared = &component.shared;
        let plugin = &shared.instance.plugin;
        let restarts = Arc::new(AtomicI32::new(0));
        let handler = ComWrapper::new(Restarts(Arc::clone(&restarts)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        set_up(&component);
        // SAFETY: the component and the handler are alive for each call.
        unsafe {
            assert_eq!(component.setComponentHandler(handler.as_ptr()), kResultOk);
            assert_eq!(component.setActive(1), kResultOk);
        }
        assert_eq!(plugin.made.load(Ordering::Relaxed), 1);

        plugin.delay.store(64, Ordering::Relaxed);
        notifier(&component).notify(Notice::Latency);
        shared.tell_notices();
        assert_eq!(restarts.load(Ordering::Relaxed), kLatencyChanged);
        assert_eq!(plugin.made.load(Ordering::Relaxed), 2);
        assert_eq!(plugin.made_with.load(Ordering::Relaxed), 64);
        // The audio thread takes it as its next call starts, once.
        assert!(shared.audio.take_handed_over());
        assert!(!shared.audio.take_handed_over());

        // A processor the plugin cannot make leaves the one there, and the latency the host was told.
        restarts.store(0, Ordering::Relaxed);
        plugin.delay.store(Delaying::REFUSED, Ordering::Relaxed);
        notifier(&component).notify(Notice::Latency);
        shared.tell_notices();
        assert_eq!(plugin.made.load(Ordering::Relaxed), 3);
        assert!(!shared.audio.take_handed_over());
        assert_eq!(restarts.load(Ordering::Relaxed), 0);
        assert_eq!(shared.instance.latency(), 64);

        // SAFETY: the component is alive for the call.
        assert_eq!(unsafe { component.setActive(0) }, kResultOk);
        restarts.store(0, Ordering::Relaxed);
        plugin.delay.store(32, Ordering::Relaxed);
        notifier(&component).notify(Notice::Latency);
        shared.tell_notices();
        assert_eq!(restarts.load(Ordering::Relaxed), kLatencyChanged);
        assert_eq!(
            plugin.made.load(Ordering::Relaxed),
            3,
            "none made while processing is not active"
        );
    }

    thread_local! {
        /// The context `Remote` got in its last call on the main thread.
        static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
    }

    /// A gain that keeps its `ParameterEdits` and its notifier, with a factory preset whose bytes it refuses, as a
    /// newer version's. Its call on the main thread keeps the context.
    struct Remote {
        edits: OnceLock<ParameterEdits>,
        notifier: OnceLock<HostNotifier>,
    }

    impl Plugin for Remote {
        const NAME: &'static str = "Remote";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        const PRESETS: &'static [Preset] = &[
            Preset::new("plain", "Plain", &[("gain", -12.0)]),
            Preset::new("newer", "Newer", &[("gain", 6.0)]),
        ];
        type Processor = Passing;

        fn new() -> Self {
            Remote {
                edits: OnceLock::new(),
                notifier: OnceLock::new(),
            }
        }

        fn set_host_notifier(&self, notifier: HostNotifier) {
            let _ = self.notifier.set(notifier);
        }

        fn on_main_thread(&self, context: &EditorContext) {
            CONTEXT.replace(Some(context.clone()));
        }

        fn set_parameter_edits(&self, edits: ParameterEdits) {
            let _ = self.edits.set(edits);
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
            if bytes == b"newer" {
                return Err("the test plugin takes no state a newer version saved".into());
            }
            Ok(())
        }

        fn preset_state(&self, preset: usize) -> Option<Vec<u8>> {
            (preset == 1).then(|| b"newer".to_vec())
        }
    }

    impl Vst3Plugin for Remote {
        const CLASS_ID: [u32; 4] = [13, 14, 15, 16];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// A host's edit, as `Edits` records it.
    #[derive(Debug, PartialEq)]
    enum Edit {
        Begin(ParamID),
        Perform(ParamID, ParamValue),
        End(ParamID),
        StartGroup,
        FinishGroup,
    }

    /// A host's component handler that records the edits and their groups it is told and the flags of the restarts it
    /// is asked for.
    struct Edits {
        edits: Arc<Mutex<Vec<Edit>>>,
        restarts: Arc<AtomicI32>,
    }

    impl Class for Edits {
        type Interfaces = (IComponentHandler, IComponentHandler2);
    }

    impl IComponentHandler2Trait for Edits {
        unsafe fn setDirty(&self, _state: TBool) -> tresult {
            kResultOk
        }

        unsafe fn requestOpenEditor(&self, _name: vst3::Steinberg::FIDString) -> tresult {
            kResultFalse
        }

        unsafe fn startGroupEdit(&self) -> tresult {
            self.record(Edit::StartGroup);
            kResultOk
        }

        unsafe fn finishGroupEdit(&self) -> tresult {
            self.record(Edit::FinishGroup);
            kResultOk
        }
    }

    impl Edits {
        fn record(&self, edit: Edit) {
            self.edits
                .lock()
                .expect(
                    "no test thread panicked while holding the edits the host's handler recorded",
                )
                .push(edit);
        }
    }

    impl IComponentHandlerTrait for Edits {
        unsafe fn beginEdit(&self, id: ParamID) -> tresult {
            self.record(Edit::Begin(id));
            kResultOk
        }

        unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
            self.record(Edit::Perform(id, value));
            kResultOk
        }

        unsafe fn endEdit(&self, id: ParamID) -> tresult {
            self.record(Edit::End(id));
            kResultOk
        }

        unsafe fn restartComponent(&self, flags: int32) -> tresult {
            self.restarts.fetch_or(flags, Ordering::Relaxed);
            kResultOk
        }
    }

    /// A `Remote`, its host's handler recording what it is told.
    fn remote() -> (Component<Remote>, Arc<Mutex<Vec<Edit>>>, Arc<AtomicI32>) {
        let component = Component::<Remote>::new();
        let edits = Arc::new(Mutex::new(Vec::new()));
        let restarts = Arc::new(AtomicI32::new(0));
        let handler = ComWrapper::new(Edits {
            edits: Arc::clone(&edits),
            restarts: Arc::clone(&restarts),
        })
        .to_com_ptr::<IComponentHandler>()
        .expect("the class implements the interface it is cast to");
        // SAFETY: the component and the handler are alive for the call.
        let connected = unsafe { component.setComponentHandler(handler.as_ptr()) };
        assert_eq!(connected, kResultOk);
        (component, edits, restarts)
    }

    #[test]
    fn the_plugin_s_edits_wait_for_the_host_s_handler_and_then_reach_it() {
        let component = Component::<Remote>::new();
        let shared = &component.shared;
        let plugin_edits = shared
            .instance
            .plugin
            .edits
            .get()
            .cloned()
            .expect("the plugin is given its parameter edits as it is made");
        plugin_edits.edit(0usize, 0.5);
        shared.tell_notices();
        let recorded = Arc::new(Mutex::new(Vec::new()));
        let handler = ComWrapper::new(Edits {
            edits: Arc::clone(&recorded),
            restarts: Arc::new(AtomicI32::new(0)),
        })
        .to_com_ptr::<IComponentHandler>()
        .expect("the class implements the interface it is cast to");
        // SAFETY: the component and the handler are alive for the call.
        let connected = unsafe { component.setComponentHandler(handler.as_ptr()) };
        assert_eq!(connected, kResultOk);
        shared.tell_notices();
        let id = GAIN[0].numeric_id();
        assert_eq!(
            *recorded.lock().expect(
                "no test thread panicked while holding the edits the host's handler recorded"
            ),
            [Edit::Begin(id), Edit::Perform(id, 0.5), Edit::End(id)]
        );
    }

    #[test]
    fn a_context_of_the_plugin_s_call_on_the_main_thread_edits_until_the_component_ends() {
        let (component, edits, _) = remote();
        let shared = &component.shared;
        shared.tell_notices();
        assert!(CONTEXT.take().is_none(), "none was asked for");
        let notifier = shared.instance.plugin.notifier.get();
        notifier
            .expect("the plugin is given its notifier as it is made")
            .call_on_main_thread();
        shared.tell_notices();
        let context = CONTEXT.take().expect("the plugin is called with a context");
        context.edit(Param::new(&GAIN, 0), 6.0);
        let taken = || {
            std::mem::take(&mut *edits.lock().expect(
                "no test thread panicked while holding the edits the host's handler recorded",
            ))
        };
        let id = GAIN[0].numeric_id();
        let normalized = GAIN[0].normalized(6.0);
        assert_eq!(
            taken(),
            [
                Edit::Begin(id),
                Edit::Perform(id, normalized),
                Edit::End(id)
            ]
        );
        shared.tell_notices();
        assert!(CONTEXT.take().is_none(), "called once");
        context.apply_preset(&Remote::PRESETS[0]);
        let preset = [
            Edit::StartGroup,
            Edit::Begin(id),
            Edit::Perform(id, GAIN[0].normalized(-12.0)),
            Edit::End(id),
            Edit::FinishGroup,
        ];
        assert_eq!(taken(), preset);
        // A host without groups takes the edits as they are.
        let restarts = Arc::new(AtomicI32::new(0));
        let handler = ComWrapper::new(Restarts(Arc::clone(&restarts)))
            .to_com_ptr::<IComponentHandler>()
            .expect("the class implements the interface it is cast to");
        let edits_handler = shared.handler().expect("the component has a handler");
        shared.set_handler(Some(Handler(handler)));
        context.apply_preset(&Remote::PRESETS[0]);
        shared.set_handler(Some(Handler(edits_handler)));
        assert_eq!(taken(), []);
        // SAFETY: the component is alive for the call.
        assert_eq!(unsafe { component.terminate() }, kResultOk);
        context.edit(Param::new(&GAIN, 0), 0.0);
        drop(component);
        context.edit(Param::new(&GAIN, 0), 3.0);
        assert_eq!(taken(), []);
    }

    /// A host's component handler that shows progresses, noting what it is told of them, each under its name.
    struct Showing {
        name: &'static str,
        told: Arc<Mutex<Vec<String>>>,
    }

    impl Class for Showing {
        type Interfaces = (IComponentHandler, IProgress);
    }

    impl Showing {
        /// The handler named `name`, noting what it is told in `told`.
        fn handler(name: &'static str, told: &Arc<Mutex<Vec<String>>>) -> Option<Handler> {
            let showing = ComWrapper::new(Showing {
                name,
                told: Arc::clone(told),
            });
            showing.to_com_ptr().map(Handler)
        }

        fn note(&self, told: std::fmt::Arguments<'_>) -> tresult {
            let told = format!("{}: {told}", self.name);
            self.told
                .lock()
                .expect("no test thread panicked")
                .push(told);
            kResultOk
        }
    }

    impl IComponentHandlerTrait for Showing {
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

    impl IProgressTrait for Showing {
        unsafe fn start(
            &self,
            kind: IProgress_::ProgressType,
            description: *const vst3::Steinberg::tchar,
            id: *mut IProgress_::ID,
        ) -> tresult {
            // SAFETY: the plugin passes a nul-terminated description and a writable id.
            let description = unsafe {
                *id = 7;
                let length = (0..).take_while(|&at| *description.add(at) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(description, length))
            };
            self.note(format_args!("{kind} {description}"))
        }

        unsafe fn update(&self, id: IProgress_::ID, done: ParamValue) -> tresult {
            self.note(format_args!("{id} {done}"))
        }

        unsafe fn finish(&self, id: IProgress_::ID) -> tresult {
            self.note(format_args!("{id} finished"))
        }
    }

    #[test]
    fn a_progress_shows_in_the_host_s_handler_as_it_has_one_that_shows_them_and_ends_with_it() {
        let component = Component::<Remote>::new();
        let shared = &component.shared;
        let notifier = shared.instance.plugin.notifier.get();
        let notifier = notifier.expect("the plugin is given its notifier as it is made");
        let told = Arc::new(Mutex::new(Vec::new()));
        let taken = || {
            shared.tell_notices();
            std::mem::take(&mut *told.lock().expect("no test thread panicked"))
        };
        let samples = notifier.start_progress(ProgressKind::StateRestoration, "샘플");
        samples.set(0.5);
        let task = notifier.start_progress(ProgressKind::Task, "Task");
        assert!(taken().is_empty(), "no handler yet");
        let without = ComWrapper::new(Restarts(Arc::default()))
            .to_com_ptr::<IComponentHandler>()
            .map(Handler);
        shared.set_handler(without);
        assert!(taken().is_empty(), "a handler that shows none");

        shared.set_handler(Showing::handler("one", &told));
        assert_eq!(taken(), ["one: 0 샘플", "one: 7 0.5", "one: 1 Task"]);
        drop(task);
        assert_eq!(taken(), ["one: 7 finished"]);
        // The same handler again changes nothing.
        shared.set_handler(shared.handler().map(Handler));
        assert!(taken().is_empty());
        shared.set_handler(Showing::handler("two", &told));
        assert_eq!(taken(), ["one: 7 finished", "two: 0 샘플", "two: 7 0.5"]);
        // SAFETY: the component is alive for the call.
        assert_eq!(unsafe { component.terminate() }, kResultOk);
        assert_eq!(taken(), ["two: 7 finished"]);
    }

    #[test]
    fn a_program_whose_bytes_the_plugin_refuses_leaves_the_first_for_the_host_to_send_back() {
        let (component, _, restarts) = remote();
        // SAFETY: the component is alive for each call.
        unsafe {
            assert_eq!(
                component.setParamNormalized(programs::PROGRAM_ID, 1.0),
                kResultOk
            );
            assert_eq!(restarts.load(Ordering::Relaxed), kParamValuesChanged);
            assert_eq!(component.getParamNormalized(programs::PROGRAM_ID), 0.0);
            // The host sends back the value it read.
            assert_eq!(
                component.setParamNormalized(programs::PROGRAM_ID, 0.0),
                kResultOk
            );
        }
        assert_eq!(
            component.shared.instance.parameters.plain(0usize),
            0.0,
            "the parameters as they were"
        );
        let component = ComWrapper::new(component);
        let editing = component
            .to_com_ptr::<IEditControllerHostEditing>()
            .expect("a host can choose a program explicitly");
        // SAFETY: both interfaces of the controller live across each call.
        unsafe {
            assert_eq!(editing.beginEditFromHost(programs::PROGRAM_ID), kResultOk);
            assert_eq!(
                component.setParamNormalized(programs::PROGRAM_ID, 1.0),
                kResultFalse
            );
            assert_eq!(editing.endEditFromHost(programs::PROGRAM_ID), kResultOk);
            assert_eq!(component.getParamNormalized(programs::PROGRAM_ID), 0.0);
        }
        assert_eq!(component.shared.instance.parameters.plain(0usize), 0.0);
    }

    #[test]
    fn the_editor_s_preset_is_the_factory_one_of_its_id_only_with_its_values() {
        let (component, _, _) = remote();
        component
            .shared
            .preset_applied(&Preset::new("newer", "Newer", &[("gain", 3.0)]));
        assert_eq!(component.shared.program(), None);
        component.shared.preset_applied(&Remote::PRESETS[1]);
        assert_eq!(component.shared.program(), Some(1));
    }

    /// A host application of a name.
    struct Application(&'static str);

    impl Class for Application {
        type Interfaces = (IHostApplication,);
    }

    impl IHostApplicationTrait for Application {
        unsafe fn getName(&self, name: *mut String128) -> tresult {
            // SAFETY: the plugin passes a writable name.
            strings::copy_utf16(self.0, unsafe { &mut *name });
            kResultOk
        }

        unsafe fn createInstance(
            &self,
            _cid: *mut TUID,
            _iid: *mut TUID,
            _obj: *mut *mut std::ffi::c_void,
        ) -> tresult {
            kNotImplemented
        }
    }

    /// Notes each host it is told.
    struct Hosted(Mutex<Vec<Host>>);

    impl Plugin for Hosted {
        const NAME: &'static str = "Hosted";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &GAIN;
        type Processor = Passing;

        fn new() -> Self {
            Hosted(Mutex::default())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }

        fn set_host(&self, host: &Host) {
            self.0
                .lock()
                .expect("the plugin is given its notifier as it is made")
                .push(host.clone());
        }
    }

    impl Vst3Plugin for Hosted {
        const CLASS_ID: [u32; 4] = [1, 2, 3, 4];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn the_plugin_is_told_the_host_application_s_name_as_it_is_initialized() {
        let application = ComWrapper::new(Application("Cubase"))
            .to_com_ptr::<FUnknown>()
            .expect("the plugin is given its notifier as it is made");
        for context in [application.as_ptr(), ptr::null_mut()] {
            let component = Component::<Hosted>::new();
            // SAFETY: the context is alive for the calls, or null.
            unsafe {
                assert_eq!(component.initialize(context), kResultOk);
                assert_eq!(component.terminate(), kResultOk);
            }
            let told = component
                .shared
                .instance
                .plugin
                .0
                .lock()
                .expect("the plugin is given its notifier as it is made")
                .clone();
            let names: Vec<_> = told
                .iter()
                .map(|host| (host.name.clone(), host.version.clone()))
                .collect();
            if context.is_null() {
                assert_eq!(names, [], "a host that gives no context");
            } else {
                assert_eq!(names, [(Some("Cubase".to_owned()), None)]);
            }
        }
    }
}
