//! What the adapter's tests share: plugins of each kind, whose processor notes what each block holds and sends the
//! host's events back, a host that offers nothing, and the plugin's parts and process calls as such a host makes them.

use std::cell::RefCell;
use std::ffi::CStr;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use clack_plugin::entry::DefaultPluginFactory as _;
use clack_plugin::events::event_types::TransportEvent;
use clack_plugin::events::io::EventBuffer;
use clack_plugin::host::{
    HostAudioProcessorHandle, HostInfo, HostMainThreadHandle, HostSharedHandle,
};
use clack_plugin::plugin::{PluginAudioProcessor, PluginError as ClapError, PluginInstance};
use clack_plugin::process::{
    Audio, Events as ClapEvents, PluginAudioConfiguration, Process, ProcessStatus,
};
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::host::clap_host;
use clap_sys::plugin::clap_plugin;
use clap_sys::process::{CLAP_PROCESS_ERROR, clap_process};
use clap_sys::version::CLAP_VERSION;
use plugframe::{
    Block, Buses, EditorContext, HostNotifier, Layout, Message, Param, Parameter, ParameterEdits,
    Parameters, Plugin, PluginError, Preset, Processor, Range, Setup, StateKind, Transport,
};

use crate::ClapPlugin;
use crate::plugin::{Clap, MainThread};
use crate::processor::AudioProcessor;

/// The parameter every test plugin has.
pub(crate) const GAIN: [Parameter; 1] = [Parameter::new(
    "gain",
    "Gain",
    Range::Linear { min: 0.0, max: 1.0 },
    0.0,
)];

/// `GAIN`, modulatable.
pub(crate) const MODULATED_GAIN: [Parameter; 1] = [GAIN[0].with_modulation()];

/// What one block, or part of one, held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Part {
    pub(crate) frames: usize,
    pub(crate) channels: usize,
    /// Each channel's first sample as the part took it.
    pub(crate) first: Vec<f32>,
    /// The main input apart from the channels.
    pub(crate) input: Vec<Vec<f32>>,
    /// The key input; none for a part without one.
    pub(crate) key: Vec<Vec<f32>>,
    /// The gain as the part read it.
    pub(crate) gain: f64,
    pub(crate) events: Vec<Heard>,
    /// The transport as the part has it.
    pub(crate) transport: Transport,
}

/// An event a part held, its system exclusive data copied.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Heard {
    Message(usize, Message<'static>),
    SysEx(usize, Vec<u8>),
}

/// Notes each part it processes, fills its channels with 0.5 and sends each of the host's events back, the last first.
pub(crate) struct Recording(Arc<Mutex<Vec<Part>>>);

impl Processor for Recording {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let events = block.events();
        let heard = events
            .iter()
            .filter_map(|event| {
                Some(match event.message {
                    Message::SysEx(bytes) => Heard::SysEx(event.offset, bytes.to_vec()),
                    message => Heard::Message(event.offset, owned(message)?),
                })
            })
            .collect();
        let first = block
            .channels()
            .iter()
            .map(|channel| channel.first().copied().unwrap_or(0.0))
            .collect();
        for channel in block.channels().iter_mut() {
            channel.fill(0.5);
        }
        for event in events.iter().rev() {
            block.send(event);
        }
        let part = Part {
            frames: block.frames(),
            channels: block.channels().len(),
            first,
            input: block
                .input()
                .iter()
                .map(|channel| channel.to_vec())
                .collect(),
            key: block
                .key()
                .unwrap_or_default()
                .iter()
                .map(|channel| channel.to_vec())
                .collect(),
            gain: block.plain(0usize),
            events: heard,
            transport: *block.transport(),
        };
        self.0.lock().expect("the test panics").push(part);
    }

    fn reset(&mut self) {}
}

thread_local! {
    /// The context `Remote` got in its last call on the main thread, on the test's thread.
    pub(crate) static CONTEXT: RefCell<Option<EditorContext>> = const { RefCell::new(None) };
}

/// A gain that keeps its `ParameterEdits` and its notifier, with two factory presets, the second's bytes refused, as a
/// newer version's. Its call on the main thread keeps the context.
pub(crate) struct Remote {
    pub(crate) edits: OnceLock<ParameterEdits>,
    pub(crate) notifier: OnceLock<HostNotifier>,
}

impl Plugin for Remote {
    const NAME: &'static str = "Remote";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &GAIN;
    const PRESETS: &'static [Preset] = &[
        Preset::new("plain", "Plain", &[("gain", 0.25)]),
        Preset::new("newer", "Newer", &[("gain", 0.75)]),
    ];
    type Processor = Recording;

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
    ) -> Result<Recording, PluginError> {
        Ok(Recording(Arc::default()))
    }

    fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
        if bytes == b"newer" {
            return Err("the test panics".into());
        }
        Ok(())
    }

    fn preset_state(&self, preset: usize) -> Option<Vec<u8>> {
        (preset == 1).then(|| b"newer".to_vec())
    }
}

impl ClapPlugin for Remote {
    const ID: &'static str = "dev.plugframe.test.remote";
    const DESCRIPTION: &'static str = "";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[];
}

/// `message`, which holds no system exclusive data, as one that lasts.
fn owned(message: Message<'_>) -> Option<Message<'static>> {
    Some(match message {
        Message::NoteOn(note) => Message::NoteOn(note),
        Message::NoteOff(note) => Message::NoteOff(note),
        Message::Expression(expression) => Message::Expression(expression),
        Message::ControlChange {
            channel,
            controller,
            value,
        } => Message::ControlChange {
            channel,
            controller,
            value,
        },
        Message::ChannelPressure { channel, pressure } => {
            Message::ChannelPressure { channel, pressure }
        }
        Message::PitchBend { channel, value } => Message::PitchBend { channel, value },
        Message::ProgramChange { channel, program } => Message::ProgramChange { channel, program },
        _ => return None,
    })
}

/// The parts the plugin's processors processed.
pub(crate) trait Recorded {
    fn parts(&self) -> Vec<Part>;
}

/// Declares a plugin `$name` of `Recording`, with the items `$items`, and the parameters `GAIN` or, after `@`, `$list`.
macro_rules! shaped {
    ($name:ident, $($items:item)*) => {
        shaped!(@ $name, GAIN, $($items)*);
    };
    (@ $name:ident, $list:ident, $($items:item)*) => {
        pub(crate) struct $name(Arc<Mutex<Vec<Part>>>);

        impl plugframe::Plugin for $name {
            const NAME: &'static str = stringify!($name);
            const VENDOR: &'static str = "plugframe";
            const VERSION: &'static str = "0";
            const PARAMETERS: &'static [Parameter] = &$list;
            $($items)*
            type Processor = Recording;

            fn new() -> Self {
                $name(Arc::default())
            }

            fn processor(
                &self,
                _setup: &Setup,
                _parameters: &Parameters,
            ) -> Result<Recording, PluginError> {
                Ok(Recording(Arc::clone(&self.0)))
            }
        }

        impl ClapPlugin for $name {
            const ID: &'static str = concat!("dev.plugframe.test.", stringify!($name));
            const DESCRIPTION: &'static str = "";
            const FEATURES: &'static [&'static std::ffi::CStr] = &[];
        }

        impl Recorded for $name {
            fn parts(&self) -> Vec<Part> {
                self.0.lock().expect("the test panics").clone()
            }
        }
    };
}

shaped! {
    Effect,
}
shaped! {
    Late,
    fn latency(&self, setup: &Setup, _parameters: &Parameters) -> u32 {
        if setup.sample_rate > 48_000.0 { 128 } else { 64 }
    }
}

shaped! {
    @ Modulated, MODULATED_GAIN,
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
    Splitter,
    const SIDECHAIN: bool = true;
    const AUX_INPUTS: &'static [plugframe::AuxBus] = &[plugframe::AuxBus::new("Return", Layout::Stereo)];
    const AUX_OUTPUTS: &'static [plugframe::AuxBus] = &[
        plugframe::AuxBus::new("Low", Layout::Mono),
        plugframe::AuxBus::new("High", Layout::Stereo),
    ];
}
shaped! {
    Vocoder,
    const MIDI_INPUT: bool = true;
}
shaped! {
    Synth,
    const BUSES: &'static [Buses] = &[
        Buses::instrument(Layout::Surround51),
        Buses::instrument(Layout::Stereo),
    ];
    const MIDI_INPUT: bool = true;
    const SIDECHAIN: bool = true;
    const VOICES: u32 = 16;
}
shaped! {
    Polyphonic,
    const MIDI_INPUT: bool = true;
    const VOICES: u32 = 16;
    const OVERLAPPING_NOTES: bool = true;
    /// None with the gain at 0, and past `VOICES` otherwise.
    fn voices(&self, parameters: &Parameters) -> u32 {
        if parameters.plain(0usize) == 0.0 { 0 } else { 100 }
    }
}
shaped! {
    Field,
    const LAYOUTS: &'static [Layout] = &[Layout::Stereo, Layout::Ambisonics1];
}
shaped! {
    Panner,
    const AUX_OUTPUTS: &'static [plugframe::AuxBus] = &[
        plugframe::AuxBus::new("Field", Layout::Ambisonics3),
        plugframe::AuxBus::new("Room", Layout::Quad),
    ];
}
shaped! {
    Arpeggiator,
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MPE: bool = true;
    const MIDI_OUTPUT: bool = true;
}
shaped! {
    Drums,
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
    const MIDI_OUTPUTS: &'static [&'static str] = &["Kick", "Snare"];
}

/// Passes its input, writes a ramp to its first auxiliary output, and fails a block that starts below 0.
pub(crate) struct Ramping;

impl Processor for Ramping {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        for channel in block.aux_output(0).into_iter().flatten() {
            for (frame, sample) in channel.iter_mut().enumerate() {
                *sample = frame as f32;
            }
        }
        if block.channels()[0][0] < 0.0 {
            block.fail();
        }
    }

    fn reset(&mut self) {}
}

impl Plugin for Ramping {
    const NAME: &'static str = "Ramping";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &[];
    const AUX_OUTPUTS: &'static [plugframe::AuxBus] = &[
        plugframe::AuxBus::new("Ramp", Layout::Mono).on_from_start(),
        plugframe::AuxBus::new("Rest", Layout::Stereo),
    ];
    type Processor = Ramping;

    fn new() -> Self {
        Ramping
    }

    fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Ramping, PluginError> {
        Ok(Ramping)
    }
}

impl ClapPlugin for Ramping {
    const ID: &'static str = "dev.plugframe.test.ramping";
    const DESCRIPTION: &'static str = "";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[];
}

/// `GAIN`, a level the processor shows, an angle and a parameter of the plugin's own.
pub(crate) const LEVELED: [Parameter; 4] = [
    GAIN[0],
    Parameter::new("level", "Level", Range::Linear { min: 0.0, max: 2.0 }, 0.0).read_only(),
    Parameter::new("angle", "Angle", Range::Steps { min: 0, max: 359 }, 0.0).wrapping(),
    Parameter::new("own", "Own", Range::Linear { min: 0.0, max: 1.0 }, 0.0).hidden(),
];
const LEVEL: Param<f64> = Param::new(&LEVELED, 1);

/// Shows the first sample of each block as its level, and sends each of the host's events back.
pub(crate) struct Metering;

impl Processor for Metering {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let level = block.channels()[0][0];
        block.show(LEVEL, f64::from(level));
        for event in block.events().iter() {
            block.send(event);
        }
    }

    fn reset(&mut self) {}
}

impl Plugin for Metering {
    const NAME: &'static str = "Metering";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = "0";
    const PARAMETERS: &'static [Parameter] = &LEVELED;
    const LAYOUTS: &'static [Layout] = &[Layout::Mono];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
    type Processor = Metering;

    fn new() -> Self {
        Metering
    }

    fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Metering, PluginError> {
        Ok(Metering)
    }
}

impl ClapPlugin for Metering {
    const ID: &'static str = "dev.plugframe.test.metering";
    const DESCRIPTION: &'static str = "";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[];
}

extern "C" fn request(_host: *const clap_host) {}

/// A processor that leaves each block as it came.
pub(crate) struct Passing;

impl Processor for Passing {
    fn process(&mut self, _block: &mut Block<'_, '_>) {}

    fn reset(&mut self) {}
}

/// A host's name, vendor and version with no extension and no callback, which a test's host fills in.
pub(crate) const BARE_HOST: clap_host = clap_host {
    clap_version: CLAP_VERSION,
    host_data: std::ptr::null_mut(),
    name: c"test".as_ptr(),
    vendor: c"plugframe".as_ptr(),
    url: c"".as_ptr(),
    version: c"0".as_ptr(),
    get_extension: None,
    request_restart: None,
    request_process: None,
    request_callback: None,
};

/// A host that offers no extension.
pub(crate) static HOST: clap_host = clap_host {
    request_restart: Some(request),
    request_process: Some(request),
    request_callback: Some(request),
    ..BARE_HOST
};

/// Runs `test` with the main thread's part of a new `P` of the host that offers nothing.
pub(crate) fn with_main_thread<P: ClapPlugin, R>(test: impl FnOnce(&MainThread<'_, P>) -> R) -> R {
    let raw = NonNull::from(&HOST);
    // SAFETY: the host is a static, valid for the test.
    let shared =
        Clap::<P>::new_shared(unsafe { HostSharedHandle::from_raw(raw) }).expect("the test panics");
    // SAFETY: as above.
    let main_thread =
        Clap::<P>::new_main_thread(unsafe { HostMainThreadHandle::from_raw(raw) }, &shared)
            .expect("the test panics");
    test(&main_thread)
}

/// Whether a new `P`, made and initialized as the host that offers nothing makes it, offers the host the extension
/// `id`.
pub(crate) fn offers<P: ClapPlugin>(id: &CStr) -> bool {
    with_initialized::<P, _>(&HOST, |plugin| {
        // SAFETY: clack's function of the plugin it made, on the test's thread, its main thread, with a nul-terminated
        // id.
        unsafe { !(*plugin).get_extension.expect("the test panics")(plugin, id.as_ptr()).is_null() }
    })
}

/// Runs `test` with a new `P`, made and initialized as `host` makes it, which `test` leaves not active; destroyed
/// after.
pub(crate) fn with_initialized<P: ClapPlugin, R>(
    host: &'static clap_host,
    test: impl FnOnce(*const clap_plugin) -> R,
) -> R {
    let descriptor = Clap::<P>::get_descriptor();
    // SAFETY: the host is a static, valid for the test.
    let host = unsafe { HostInfo::from_raw(NonNull::from(host)) };
    // The plugin's `destroy` frees what the instance holds, as a host's call frees a plugin a factory made: the
    // instance is not dropped as well.
    let instance = ManuallyDrop::new(PluginInstance::new::<Clap<P>>(
        host,
        &descriptor,
        Clap::<P>::new_shared,
        Clap::<P>::new_main_thread,
    ));
    let plugin: *const clap_plugin = instance.as_raw();
    // SAFETY: the plugin is clack's, valid until it is destroyed, last.
    let (init, destroy) = unsafe {
        (
            (*plugin).init.expect("the test panics"),
            (*plugin).destroy.expect("the test panics"),
        )
    };
    // SAFETY: clack's functions of the plugin it made, called on the test's thread, its main thread, the plugin
    // destroyed once and used no more.
    unsafe {
        assert!(init(plugin), "the test panics");
        let result = test(plugin);
        destroy(plugin);
        result
    }
}

/// Processes a block of 8 frames of a mono plugin in place, with the host's events `input`.
///
/// # Safety
///
/// `plugin` is processing, and this its audio thread.
pub(crate) unsafe fn process_mono(plugin: *const clap_plugin, input: &EventBuffer) {
    let mut samples = [0.5f32; 8];
    let mut channels = [samples.as_mut_ptr()];
    let mut port = clap_audio_buffer {
        data32: channels.as_mut_ptr(),
        data64: std::ptr::null_mut(),
        channel_count: 1,
        latency: 0,
        constant_mask: 0,
    };
    let taken = port;
    let mut sent = EventBuffer::new();
    let (events, mut sent) = (input.as_input(), sent.as_output());
    let call = clap_process {
        steady_time: -1,
        frames_count: 8,
        transport: std::ptr::null(),
        audio_inputs: &taken,
        audio_outputs: &mut port,
        audio_inputs_count: 1,
        audio_outputs_count: 1,
        in_events: events.as_raw(),
        out_events: sent.as_raw(),
    };
    // SAFETY: the plugin is processing, as the caller says; the call's buffers and events outlast it.
    let status = unsafe { (*plugin).process.expect("the test panics")(plugin, &call) };
    assert_ne!(status, CLAP_PROCESS_ERROR);
}

/// Runs `test` with a new `P` activated by the host that offers nothing, in blocks of up to 64 frames.
pub(crate) fn with_processor<P: ClapPlugin, R>(
    test: impl FnOnce(&mut AudioProcessor<'_, P>, &MainThread<'_, P>) -> R,
) -> R {
    with_main_thread::<P, R>(|main_thread| {
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let mut processor = AudioProcessor::activate(
            unsafe { HostAudioProcessorHandle::from_raw(raw) },
            main_thread,
            main_thread.shared,
            PluginAudioConfiguration {
                sample_rate: 48_000.0,
                min_frames_count: 1,
                max_frames_count: 64,
            },
        )
        .expect("the test panics");
        let result = test(&mut processor, main_thread);
        processor.deactivate(main_thread);
        result
    })
}

/// Whether `P` activates with `config`, and so is active, deactivated again after.
pub(crate) fn activates<P: ClapPlugin>(config: PluginAudioConfiguration) -> bool {
    with_main_thread::<P, _>(|main_thread| {
        let raw = NonNull::from(&HOST);
        // SAFETY: the host is a static, valid for the test.
        let activated = AudioProcessor::activate(
            unsafe { HostAudioProcessorHandle::from_raw(raw) },
            main_thread,
            main_thread.shared,
            config,
        );
        assert_eq!(
            activated.is_ok(),
            main_thread.shared.active.load(Ordering::Acquire),
            "active once activated alone"
        );
        activated
            .map(|processor| processor.deactivate(main_thread))
            .is_ok()
    })
}

/// A process call of `frames` frames with the audio ports `inputs` and `outputs`, each its channels, and the host's
/// events `input`: what it gave, and the events the plugin sent.
pub(crate) fn process<P: ClapPlugin>(
    processor: &mut AudioProcessor<'_, P>,
    frames: u32,
    inputs: &mut [Vec<Vec<f32>>],
    outputs: &mut [Vec<Vec<f32>>],
    input: &EventBuffer,
) -> (Result<ProcessStatus, ClapError>, EventBuffer) {
    let mut input_pointers = pointers(inputs);
    let mut output_pointers = pointers(outputs);
    let input_buffers = buffers(&mut input_pointers);
    let mut output_buffers = buffers(&mut output_pointers);
    call(
        processor,
        frames,
        &input_buffers,
        &mut output_buffers,
        input,
        None,
        None,
    )
}

/// A process call as `process` makes it, without events, the host having marked every output channel as constant: what
/// it gave, and the marks the plugin left on each output port.
pub(crate) fn process_marked<P: ClapPlugin>(
    processor: &mut AudioProcessor<'_, P>,
    frames: u32,
    inputs: &mut [Vec<Vec<f32>>],
    outputs: &mut [Vec<Vec<f32>>],
) -> (Result<ProcessStatus, ClapError>, Vec<u64>) {
    let mut input_pointers = pointers(inputs);
    let mut output_pointers = pointers(outputs);
    let input_buffers = buffers(&mut input_pointers);
    let mut output_buffers = buffers(&mut output_pointers);
    for port in &mut output_buffers {
        port.constant_mask = u64::MAX;
    }
    let (status, _) = call(
        processor,
        frames,
        &input_buffers,
        &mut output_buffers,
        &EventBuffer::new(),
        None,
        None,
    );
    let marks = output_buffers.iter().map(|port| port.constant_mask);
    (status, marks.collect())
}

/// A process call as `process` makes it, at the host's transport `transport` as the block starts and at its steady time
/// `steady_time`.
pub(crate) fn process_at<P: ClapPlugin>(
    processor: &mut AudioProcessor<'_, P>,
    frames: u32,
    ports: &mut [Vec<Vec<f32>>],
    input: &EventBuffer,
    transport: &TransportEvent,
    steady_time: u64,
) -> (Result<ProcessStatus, ClapError>, EventBuffer) {
    let mut pointers = pointers(ports);
    let input_buffers = buffers(&mut pointers);
    let mut output_buffers = buffers(&mut pointers);
    call(
        processor,
        frames,
        &input_buffers,
        &mut output_buffers,
        input,
        Some(transport),
        Some(steady_time),
    )
}

/// A process call as `process` makes it, the input and output ports one buffer each, `ports`, as a host processing in
/// place gives them.
pub(crate) fn process_in_place<P: ClapPlugin>(
    processor: &mut AudioProcessor<'_, P>,
    frames: u32,
    ports: &mut [Vec<Vec<f32>>],
    input: &EventBuffer,
) -> (Result<ProcessStatus, ClapError>, EventBuffer) {
    let mut pointers = pointers(ports);
    let input_buffers = buffers(&mut pointers);
    let mut output_buffers = buffers(&mut pointers);
    call(
        processor,
        frames,
        &input_buffers,
        &mut output_buffers,
        input,
        None,
        None,
    )
}

/// Where each channel of each of `ports` starts.
fn pointers(ports: &mut [Vec<Vec<f32>>]) -> Vec<Vec<*mut f32>> {
    ports
        .iter_mut()
        .map(|port| {
            port.iter_mut()
                .map(|channel| channel.as_mut_ptr())
                .collect()
        })
        .collect()
}

/// The ports whose channels start at `pointers`.
fn buffers(pointers: &mut [Vec<*mut f32>]) -> Vec<clap_audio_buffer> {
    pointers
        .iter_mut()
        .map(|channels| clap_audio_buffer {
            data32: channels.as_mut_ptr(),
            data64: std::ptr::null_mut(),
            channel_count: channels.len() as u32,
            latency: 0,
            constant_mask: 0,
        })
        .collect()
}

/// A process call of `frames` frames with the ports `inputs` and `outputs`, the host's events `input` and its
/// transport and its steady time as the block starts, if any.
fn call<P: ClapPlugin>(
    processor: &mut AudioProcessor<'_, P>,
    frames: u32,
    inputs: &[clap_audio_buffer],
    outputs: &mut [clap_audio_buffer],
    input: &EventBuffer,
    transport: Option<&TransportEvent>,
    steady_time: Option<u64>,
) -> (Result<ProcessStatus, ClapError>, EventBuffer) {
    let mut sent = EventBuffer::new();
    let status = {
        // SAFETY: the buffers point at channels of `frames` samples or more, which outlast the call.
        let audio = unsafe { Audio::from_raw_buffers(inputs, outputs, frames) };
        let input = input.as_input();
        let mut output = sent.as_output();
        processor.process(
            Process {
                transport,
                steady_time,
            },
            audio,
            ClapEvents {
                input: &input,
                output: &mut output,
            },
        )
    };
    (status, sent)
}
