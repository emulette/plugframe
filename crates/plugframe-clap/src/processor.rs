//! The plugin while the host has it active: activation makes the processor, each process call takes the parameter
//! changes, holds the key's and the auxiliary inputs' audio where there are some, and the main input's where its layout
//! is not the output's, and processes the audio in place with the host's notes and MIDI, writing the auxiliary outputs
//! the host has on and silencing those it has off, marking the output channels that are constant, sending the host the
//! processor's, and a reset clears what the processor holds. A plugin without audio, a MIDI effect, is
//! processed for as many frames as the host says.

use std::ptr;
use std::sync::atomic::Ordering;

use clack_extensions::tail::{HostTail, PluginTailImpl, TailLength};
use clack_plugin::events::event_types::{TransportEvent, TransportFlags};
use clack_plugin::events::io::InputEvents;
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::host::HostAudioProcessorHandle;
use clack_plugin::plugin::{PluginAudioProcessor, PluginError};
use clack_plugin::process::audio::{ChannelPair, InputChannels};
use clack_plugin::process::{
    Audio as ProcessAudio, ConstantMask, Events, PluginAudioConfiguration, Process, ProcessStatus,
};
use plugframe::wrapper::{
    self, Active, AuxPointers, HostBuffers, MAX_AUX, MAX_CHANNELS, OnStack, PacketWriter,
    Processing,
};
use plugframe::{Setup, Tail, TimeSignature, Transport};

use crate::ClapPlugin;
use crate::errors::{BlockFailed, ProcessingRefused, SamplesNotF32};
use crate::notes;
use crate::plugin::{MainThread, Shared};
use crate::ports::Ports;

pub struct AudioProcessor<'a, P: ClapPlugin> {
    pub(crate) shared: &'a Shared<'a, P>,
    pub(crate) active: Active<P>,
    host: HostAudioProcessorHandle<'a>,
    /// The host's tail extension, which is told when the parameters change the tail.
    host_tail: Option<HostTail>,
    /// The processing set up at activation, which the audio thread reads the tail at without locking.
    setup: Setup,
    /// The tail the host was last told of.
    tail: Tail,
    /// The audio ports the plugin has.
    ports: Ports,
    /// The host's notes the processor took that it holds.
    held: notes::Held,
    /// For how many frames a plugin that takes notes was given and gave nothing to hear.
    quiet: u64,
    /// What writes the MIDI of each of the plugin's MIDI outputs as MIDI 2.0's packets, for a host that takes them;
    /// none for another.
    packets: Box<[PacketWriter]>,
}

impl<'a, P: ClapPlugin> PluginAudioProcessor<'a, Shared<'a, P>, MainThread<'a, P>>
    for AudioProcessor<'a, P>
{
    fn activate(
        host: HostAudioProcessorHandle<'a>,
        main_thread: &MainThread<'a, P>,
        shared: &'a Shared<'a, P>,
        config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        // Marked for this activation alone, whether it fails or not.
        let swap = shared.swap_activation.swap(false, Ordering::AcqRel);
        // A rate the processor cannot run at, or blocks of no frames, as VST3's set-up refuses them.
        if !(config.sample_rate >= 1.0 && config.sample_rate.is_finite())
            || config.max_frames_count == 0
        {
            return Err(ProcessingRefused.into());
        }
        let mode = shared.mode();
        shared.instance.set_up(Processing {
            sample_rate: config.sample_rate,
            max_frames: config.max_frames_count as usize,
            mode,
        });
        let setup = shared
            .instance
            .prepared()
            .setup()
            .expect("processing is set up as the plugin activates");
        let (active, latency) = shared
            .instance
            .activate()
            .map_err(|error| PluginError::Error(error))?;
        // A swap's activation does not tell the host the latency: the host has the plugin active, and CLAP lets a
        // plugin tell it only as it activates the plugin.
        if main_thread.told_latency.replace(latency) != latency
            && !swap
            && let Some(host_latency) = &main_thread.latency
        {
            host_latency.changed(&main_thread.host);
        }
        shared.restart_asked.store(false, Ordering::Release);
        shared.active.store(true, Ordering::Release);
        shared.waking.resume();
        Ok(Self {
            shared,
            active,
            host_tail: host.get_extension(),
            host,
            setup,
            tail: shared.instance.tail(),
            ports: Ports::of::<P>(),
            held: notes::Held::new(P::MIDI_INPUT, P::OVERLAPPING_NOTES),
            quiet: 0,
            packets: main_thread.packets(),
        })
    }

    fn deactivate(self, _main_thread: &MainThread<'a, P>) {
        let shared = self.shared;
        let _stopping = shared.waking.stop();
        shared.active.store(false, Ordering::Release);
        shared.reduction.clear();
        // Within the stop: the processor may tell the host something as it goes.
        drop(self);
    }

    fn start_processing(&mut self) -> Result<(), PluginError> {
        self.shared.waking.resume();
        Ok(())
    }

    /// The processor starts over, holding no note.
    fn reset(&mut self) {
        self.active.reset();
        self.held.clear();
        self.quiet = 0;
        self.shared.reduction.clear();
        for packets in &mut self.packets {
            packets.clear();
        }
    }

    /// The host stopped processing, as it does to let a quiet plugin sleep: the next block does not follow on from the
    /// last, so the processor starts over, holding no note.
    fn stop_processing(&mut self) {
        let _stopping = self.shared.waking.stop();
        self.active.reset();
        self.held.clear();
        self.quiet = 0;
        self.shared.reduction.clear();
        for packets in &mut self.packets {
            packets.clear();
        }
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: ProcessAudio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Before the output is written, which may be in the input's place.
        let fed = P::MIDI_INPUT && (hears(&audio) || takes_notes(events.input));
        let processed = self.process_audio(process, &mut audio, events);
        mark_constant(&mut audio);
        if P::MIDI_INPUT {
            self.quiet = if fed {
                0
            } else {
                quiet_for(&mut audio, self.quiet)
            };
        }
        // After the call's changes, which a call without audio takes too.
        self.tell_tail();
        self.shared.ask_to_tell_curves();
        // A call that processed nothing tells nothing of the output.
        if !processed? {
            return Ok(ProcessStatus::Continue);
        }
        Ok(status(
            self.ports.output,
            P::MIDI_INPUT,
            self.tail,
            self.shared.instance.latency(),
            self.held.any(),
            self.quiet,
        ))
    }
}

impl<P: ClapPlugin> AudioProcessor<'_, P> {
    /// Takes the call's changes and processes its audio, in place where the main input is as the output is, with the
    /// host's notes and MIDI; whether it processed.
    fn process_audio(
        &mut self,
        process: Process,
        audio: &mut ProcessAudio,
        events: Events,
    ) -> Result<bool, PluginError> {
        // Before anything else: hosts send parameter changes in calls without audio too.
        self.take_changes(events.input);
        // The editor's edits at the block's start, before the processor's events.
        self.shared.edits.send(events.output, self.shared.host);
        let mut key = Pointers::new();
        self.key_channels(audio, &mut key);
        let key = &key[..];
        let (mut aux_inputs, mut aux_outputs) = (AuxPointers::new(), AuxPointers::new());
        self.aux_input_channels(audio, &mut aux_inputs);
        self.aux_output_channels(audio, &mut aux_outputs);
        let (aux_inputs, aux_outputs) = (&aux_inputs.buses()[..], &aux_outputs.buses()[..]);
        let frames = audio.frames_count() as usize;
        let apart = self.setup.input != Some(self.setup.layout);
        if !self.ports.output {
            // No audio, as a MIDI effect has: the block is as long as the host says.
            let buffers = HostBuffers {
                key,
                apart,
                ..HostBuffers::default()
            };
            return self.run(frames, buffers, process, events);
        }
        let (mut inputs, mut outputs) = (Pointers::new(), Pointers::new());
        if apart {
            self.input_channels(audio, &mut inputs);
            let Some(mut port) = audio.output_port(0) else {
                return self.skip(Ok(false), frames, key, process, events);
            };
            let channels = match port.channels() {
                Ok(channels) => channels.into_f32(),
                Err(error) => return self.skip(Err(error.into()), frames, key, process, events),
            };
            let Some(mut channels) = channels else {
                return self.skip(Err(SamplesNotF32.into()), frames, key, process, events);
            };
            // A channel past the layout's has nothing of the processor's.
            for output in channels.iter_mut().take(self.setup.layout.channels()) {
                outputs.push(output.as_mut_ptr());
            }
            let buffers = HostBuffers {
                inputs: &inputs,
                outputs: &outputs,
                key,
                aux_inputs,
                aux_outputs,
                apart,
            };
            let processed = self.run(frames, buffers, process, events);
            if let Some(mut port) = audio.output_port(0)
                && let Ok(channels) = port.channels()
                && let Some(mut channels) = channels.into_f32()
            {
                for output in channels.iter_mut().skip(outputs.len()) {
                    output.fill(0.0);
                }
            }
            return processed;
        }
        let Some(mut port) = audio.port_pair(0) else {
            return self.skip(Ok(false), frames, key, process, events);
        };
        let channels = match port.channels() {
            Ok(channels) => channels.into_f32(),
            Err(error) => return self.skip(Err(error.into()), frames, key, process, events),
        };
        let Some(channels) = channels else {
            return self.skip(Err(SamplesNotF32.into()), frames, key, process, events);
        };
        let mut length = frames;
        for pair in channels {
            let (input, output): (*const f32, &mut [f32]) = match pair {
                ChannelPair::InPlace(samples) => (samples.as_ptr(), samples),
                ChannelPair::InputOutput(input, output) => (input.as_ptr(), output),
                // An input without its output has nowhere to go.
                ChannelPair::InputOnly(_) => continue,
                // An output without its input starts silent.
                ChannelPair::OutputOnly(output) => (ptr::null(), output),
            };
            if outputs.is_empty() {
                length = output.len();
            }
            // Those past the most a layout has are left out, of both.
            inputs.push(input);
            outputs.push(output.as_mut_ptr());
        }
        let buffers = HostBuffers {
            inputs: &inputs,
            outputs: &outputs,
            key,
            aux_inputs,
            aux_outputs,
            apart,
        };
        self.run(length, buffers, process, events)
    }

    /// Ends a call without audio to process with `result`. A plugin that takes notes processes a block of `frames`
    /// frames without channels, with the `key`, so that it hears the host's notes and MIDI, its note offs among them;
    /// another takes the block's changes at once.
    fn skip(
        &mut self,
        result: Result<bool, PluginError>,
        frames: usize,
        key: &[*const f32],
        process: Process,
        events: Events,
    ) -> Result<bool, PluginError> {
        if P::MIDI_INPUT {
            let buffers = HostBuffers {
                key,
                apart: true,
                ..HostBuffers::default()
            };
            self.run(frames, buffers, process, events)?;
        } else {
            self.active.apply_changes(&self.shared.instance.parameters);
        }
        result
    }

    /// Processes a block of `frames` frames of the host's `buffers`, in place, with the host's notes and MIDI, and
    /// sends the host the processor's after what the call already sent; `true`, as it processed. Allocates nothing.
    ///
    /// # Errors
    ///
    /// Where the processor could not process the block (`Block::fail`).
    fn run(
        &mut self,
        frames: usize,
        buffers: HostBuffers<'_>,
        process: Process,
        events: Events,
    ) -> Result<bool, PluginError> {
        if P::MIDI_INPUT {
            let active = &mut self.active;
            // An event past the block's room is dropped, and counted.
            notes::receive(events.input, &mut self.held, |event| {
                active.push_event(event)
            });
        }
        let steady = process
            .steady_time
            .and_then(|steady| i64::try_from(steady).ok());
        let transport = match process.transport {
            Some(time) => self.transport(time),
            None => Transport::default(),
        }
        .with_steady_position(steady);
        // The transport events within the block split it, and one at its first frame is its transport.
        for event in events.input {
            if let Some(CoreEventSpace::Transport(time)) = event.as_core_event() {
                let frame = event.header().time();
                let transport = self.transport(time).with_steady_position(
                    steady.map(|steady| steady.saturating_add(i64::from(frame))),
                );
                self.active.transport_at(frame as usize, transport);
            }
        }
        // SAFETY: the pointers are the host's channels of the call, each of `frames` samples, the outputs' writable:
        // clack gave them as slices, an output's apart from the others and from every input but its own, which it is
        // in place, and the key's, an auxiliary input's and an input apart's at most the same buffers as an output's.
        // The auxiliary outputs are ports of their own, paired with no input, each borrowed apart from the main
        // output's.
        unsafe {
            wrapper::process_host(
                &mut self.active,
                frames,
                buffers,
                &self.shared.instance.parameters,
                transport,
                self.shared.mode(),
            );
        }
        if P::GAIN_REDUCTION_METER && frames > 0 {
            self.shared.reduction.set(self.active.gain_reduction());
        }
        // At the block's start, before the processor's events, which are in the order of their times.
        self.send_shown(events.output);
        if P::MIDI_OUTPUT {
            notes::send(
                self.active.output_events(),
                &mut self.packets,
                events.output,
            );
        }
        if self.active.failed() {
            Err(BlockFailed.into())
        } else {
            Ok(true)
        }
    }

    /// The tail the parameters give now, at the processing set up at activation.
    fn tail_now(&self) -> Tail {
        let instance = &self.shared.instance;
        instance.plugin.tail(&self.setup, &instance.parameters)
    }

    /// Tells the host when the parameters changed the tail since it was last told: CLAP hosts read it again only then.
    fn tell_tail(&mut self) {
        let tail = self.tail_now();
        if tail == self.tail {
            return;
        }
        self.tail = tail;
        if let Some(host_tail) = &self.host_tail {
            host_tail.changed(&mut self.host);
        }
    }

    /// Puts the pointers to the key's channels of the call in `key`: none while its port is off, or holds no 32-bit
    /// channels.
    fn key_channels(&self, audio: &ProcessAudio, key: &mut Pointers) {
        let channels = self
            .ports
            .key
            .filter(|_| self.shared.key.active.load(Ordering::Relaxed))
            .and_then(|index| audio.input_port(index as usize))
            .and_then(|port| port.channels().ok())
            .and_then(|channels| channels.into_f32());
        put(channels, key);
    }

    /// Puts the pointers to the channels of each auxiliary input of the call in `inputs`, by its index among the
    /// plugin's: none for one whose port the host has off, or that holds no 32-bit channels or fewer than its layout's.
    fn aux_input_channels(&self, audio: &ProcessAudio, inputs: &mut AuxPointers<*const f32>) {
        let first = self.ports.first_aux(true) as usize;
        for (aux, bus) in P::AUX_INPUTS.iter().enumerate().take(MAX_AUX) {
            let channels = Some(aux)
                .filter(|&aux| self.shared.aux.inputs[aux].load(Ordering::Relaxed))
                .and_then(|aux| audio.input_port(first + aux))
                .and_then(|port| port.channels().ok())
                .and_then(|channels| channels.into_f32());
            inputs.push(
                bus.layout().channels(),
                channels
                    .iter()
                    .flat_map(|channels| channels.iter())
                    .map(<[f32]>::as_ptr),
            );
        }
    }

    /// Silences each auxiliary output of the call, which the processor writes over where it takes it, and puts the
    /// pointers to the channels of each in `outputs`, by its index among the plugin's: none for one whose port the host
    /// has off, or that holds no 32-bit channels or fewer than its layout's.
    fn aux_output_channels(&self, audio: &mut ProcessAudio, outputs: &mut AuxPointers<*mut f32>) {
        let first = self.ports.first_aux(false) as usize;
        for (aux, bus) in P::AUX_OUTPUTS.iter().enumerate().take(MAX_AUX) {
            let layout = bus.layout().channels();
            let mut port = audio.output_port(first + aux);
            let channels = port
                .as_mut()
                .and_then(|port| port.channels().ok())
                .and_then(|channels| channels.into_f32());
            let Some(mut channels) = channels else {
                outputs.push(layout, []);
                continue;
            };
            for channel in channels.iter_mut() {
                channel.fill(0.0);
            }
            let on = self.shared.aux.outputs[aux].load(Ordering::Relaxed);
            let taken = channels.iter_mut().filter(|_| on);
            outputs.push(layout, taken.map(|channel| channel.as_mut_ptr()));
        }
    }

    /// Puts the pointers to the main input's channels of the call in `input`, where its layout is not the output's:
    /// none where the plugin has no input, or the host gives no 32-bit channels.
    fn input_channels(&self, audio: &ProcessAudio, input: &mut Pointers) {
        let channels = self
            .ports
            .input
            .then(|| audio.input_port(0))
            .flatten()
            .and_then(|port| port.channels().ok())
            .and_then(|channels| channels.into_f32());
        put(channels, input);
    }

    /// What the host's transport event says. The timeline position is in seconds, at 2^31 steps a second, which the
    /// sample rate turns back into the host's sample. The steady position is the process call's, not the event's.
    fn transport(&self, time: &TransportEvent) -> Transport {
        let flags = time.flags;
        let beats = flags.contains(TransportFlags::HAS_BEATS_TIMELINE);
        let seconds = flags.contains(TransportFlags::HAS_SECONDS_TIMELINE);
        let looping = flags.contains(TransportFlags::IS_LOOP_ACTIVE);
        // CLAP's transport has no timecode. Its tempo increment is left out.
        Transport::new()
            .with_playing(flags.contains(TransportFlags::IS_PLAYING))
            .with_pre_roll(Some(flags.contains(TransportFlags::IS_WITHIN_PRE_ROLL)))
            .with_recording(flags.contains(TransportFlags::IS_RECORDING))
            .with_looping(looping)
            .with_position(seconds.then(|| {
                (time.song_pos_seconds.to_float() * self.setup.sample_rate).round() as i64
            }))
            .with_seconds(seconds.then(|| time.song_pos_seconds.to_float()))
            .with_tempo(
                flags
                    .contains(TransportFlags::HAS_TEMPO)
                    .then_some(time.tempo),
            )
            .with_beats(beats.then(|| time.song_pos_beats.to_float()))
            .with_bar_start(beats.then(|| time.bar_start.to_float()))
            .with_bar_number(beats.then_some(time.bar_number))
            .with_time_signature(
                (flags.contains(TransportFlags::HAS_TIME_SIGNATURE)
                    && time.time_signature_numerator > 0
                    && time.time_signature_denominator > 0)
                    .then(|| {
                        TimeSignature::new(
                            u32::from(time.time_signature_numerator),
                            u32::from(time.time_signature_denominator),
                        )
                    }),
            )
            .with_loop_range((beats && looping).then(|| {
                (
                    time.loop_start_beats.to_float(),
                    time.loop_end_beats.to_float(),
                )
            }))
            .with_loop_seconds((seconds && looping).then(|| {
                (
                    time.loop_start_seconds.to_float(),
                    time.loop_end_seconds.to_float(),
                )
            }))
    }
}

/// The pointers to the channels of a bus that is read.
type Pointers<T = *const f32> = OnStack<T, MAX_CHANNELS>;

/// Marks each output channel of the call `audio` whose samples are all as its first as constant, in place of the marks
/// the host left, whatever became of the block: a host may leave out what follows a silent channel. A channel past the
/// marks' 64 has none, nor has one of a call without frames or without 32-bit samples.
fn mark_constant(audio: &mut ProcessAudio) {
    for mut port in audio.output_ports() {
        let mut mask = ConstantMask::FULLY_DYNAMIC;
        let channels = port
            .channels()
            .ok()
            .and_then(|channels| channels.into_f32());
        for (index, channel) in (0..).zip(channels.iter().flat_map(|channels| channels.iter())) {
            let constant = channel
                .split_first()
                .is_some_and(|(first, rest)| rest.iter().all(|sample| sample == first));
            mask.set_channel_constant(index, constant);
        }
        port.set_constant_mask(mask);
    }
}

/// Puts the pointer to each of an input's `channels`, if any, in `pointers`, no more than a layout's. The port's
/// constant mask is not read: a host may leave it out or set it wrong, and the samples are there in any case.
fn put(channels: Option<InputChannels<'_, f32>>, pointers: &mut Pointers) {
    for channel in channels.iter().flat_map(|channels| channels.iter()) {
        pointers.push(channel.as_ptr());
    }
}

/// The most a sample is off 0 that counts as nothing to hear: -120 dBFS, below what 20 bits hold, so that an echo has
/// died out before it is taken as quiet, and high enough that a decay gets there.
const QUIET: f32 = 1e-6;

/// Whether `sample` is something to hear, as one that is not a number is taken to be.
fn audible(sample: &f32) -> bool {
    sample.is_nan() || sample.abs() > QUIET
}

/// Whether an input port of the call `audio` holds something to hear.
fn hears(audio: &ProcessAudio) -> bool {
    audio.input_ports().any(|port| {
        port.channels()
            .ok()
            .and_then(|channels| channels.into_f32())
            .is_some_and(|channels| channels.iter().flatten().any(audible))
    })
}

/// Whether the host's events `input` hold one for the processor, as a note or MIDI.
fn takes_notes(input: &InputEvents) -> bool {
    input.into_iter().any(|event| {
        matches!(event.as_core_event(), Some(CoreEventSpace::Midi2(_)))
            || notes::received(event).is_some()
    })
}

/// For how many frames the output has been quiet as the call `audio` ends, in every port, where it had been for `before`
/// as it started.
fn quiet_for(audio: &mut ProcessAudio, before: u64) -> u64 {
    let frames = audio.frames_count() as usize;
    let mut quiet = frames;
    for mut port in audio.output_ports() {
        let channels = port
            .channels()
            .ok()
            .and_then(|channels| channels.into_f32());
        for channel in channels.iter().flat_map(|channels| channels.iter()) {
            if let Some(last) = channel.iter().rposition(audible) {
                quiet = quiet.min(channel.len() - 1 - last);
            }
        }
    }
    if quiet == frames {
        before.saturating_add(frames as u64)
    } else {
        quiet as u64
    }
}

/// What the host is told of a processed call, for a plugin with an audio output or not, taking notes or not, of
/// `tail` and `latency`, holding notes or not, with nothing to hear in or out for `quiet` frames. A host stops
/// processing a plugin it lets sleep, which starts the processor over and loses what it still holds. Where the tail is finite, the host keeps processing until the input
/// has been quiet for the tail (`Tail`), rather than until the output is quiet, which an echo is between its repeats. A
/// latency, which the tail leaves out, delays the output past that: such a plugin, and one whose tail is infinite, is
/// not let sleep. Nor is one that holds a note, which may sound later, as a gate's opens, or one without an audio
/// output, which is always quiet while it may still have notes to send. A plugin that takes notes sleeps only once its
/// output is quiet: the tail leaves out a release after the last note ends, and notes the sustain pedal holds, which
/// are not counted as held. It has to have been quiet for the tail, as an echo of its is between its repeats too.
fn status(
    output: bool,
    notes: bool,
    tail: Tail,
    latency: u32,
    holding: bool,
    quiet: u64,
) -> ProcessStatus {
    let Some(samples) = wrapper::tail_samples(tail) else {
        return ProcessStatus::Continue;
    };
    if !output || latency > 0 || holding || (notes && quiet < u64::from(samples)) {
        ProcessStatus::Continue
    } else if notes {
        ProcessStatus::ContinueIfNotQuiet
    } else {
        ProcessStatus::Tail
    }
}

impl<P: ClapPlugin> PluginTailImpl for AudioProcessor<'_, P> {
    fn get(&self) -> TailLength {
        match wrapper::tail_samples(self.tail_now()) {
            Some(samples) => TailLength::Finite(samples),
            None => TailLength::Infinite,
        }
    }
}

#[cfg(test)]
mod tests {
    use clack_plugin::events::event_types::{
        MidiEvent, MidiSysExEvent, NoteChokeEvent, NoteOffEvent, NoteOnEvent, ParamModEvent,
        ParamValueEvent,
    };
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::events::{Pckn, UnknownEvent};
    use clack_plugin::utils::ClapId;
    use plugframe::{Message, Note};

    use super::*;
    use crate::edits::Edit;
    use crate::testing::{
        Arpeggiator, BARE_HOST, Effect, GAIN, Heard, LEVELED, Metering, Modulated, Part, Passing,
        Ramping, Recorded, Synth, Vocoder, Widening, activates, process, process_at,
        process_in_place, process_marked, with_initialized, with_processor,
    };
    use clack_plugin::events::{EventFlags, EventHeader};
    use clack_plugin::utils::{BeatTime, SecondsTime};

    #[test]
    fn an_activation_at_no_rate_or_for_no_frames_fails() {
        let config = |sample_rate, max_frames_count| PluginAudioConfiguration {
            sample_rate,
            min_frames_count: 1,
            max_frames_count,
        };
        assert!(activates::<Effect>(config(48_000.0, 64)));
        for (sample_rate, frames) in [
            (f64::NAN, 64),
            (0.0, 64),
            (f64::INFINITY, 64),
            (48_000.0, 0),
        ] {
            assert!(
                !activates::<Effect>(config(sample_rate, frames)),
                "{sample_rate} Hz, {frames} frames"
            );
        }
    }

    #[test]
    fn only_a_plugin_whose_output_ends_with_its_tail_may_sleep_after_it() {
        assert_eq!(
            status(true, false, Tail::Samples(48_000), 0, false, 0),
            ProcessStatus::Tail,
            "an echo sleeps after its tail, not as its output falls quiet between repeats"
        );
        assert_eq!(
            status(true, false, Tail::None, 64, false, 0),
            ProcessStatus::Continue,
            "a latency delays the output past the tail"
        );
        assert_eq!(
            status(true, false, Tail::Infinite, 0, false, 0),
            ProcessStatus::Continue
        );
        assert_eq!(
            status(true, true, Tail::None, 0, false, 0),
            ProcessStatus::ContinueIfNotQuiet,
            "a release after the last note, or notes the pedal holds, sound past the tail"
        );
    }

    /// How long after a note or an impulse `Echo` repeats it, in frames.
    const DELAY: usize = 150;

    /// Repeats the start of a note, and its input, once after `DELAY` frames, and gives nothing else.
    struct Echo(Vec<f32>);

    impl plugframe::Processor for Echo {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            let struck = block
                .events()
                .iter()
                .any(|event| matches!(event.message, Message::NoteOn(_)));
            for frame in 0..block.frames() {
                let input = block.channels()[0][frame];
                self.0.push(if struck && frame == 0 { 1.0 } else { input });
                let repeated = self.0.remove(0);
                for channel in block.channels().iter_mut() {
                    channel[frame] = repeated;
                }
            }
        }

        fn reset(&mut self) {
            self.0.fill(0.0);
        }
    }

    impl plugframe::Plugin for Echo {
        const NAME: &'static str = "Echo";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        const MIDI_INPUT: bool = true;
        type Processor = Echo;

        fn new() -> Self {
            Echo(Vec::new())
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<Echo, plugframe::PluginError> {
            Ok(Echo(vec![0.0; DELAY]))
        }

        fn tail(&self, _setup: &Setup, _parameters: &plugframe::Parameters) -> Tail {
            Tail::Samples(DELAY as u32)
        }
    }

    impl ClapPlugin for Echo {
        const ID: &'static str = "dev.plugframe.test.echo";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static std::ffi::CStr] = &[];
    }

    #[test]
    fn a_plugin_that_takes_notes_sleeps_only_after_it_was_quiet_for_its_tail() {
        with_processor::<Echo, _>(|processor, _| {
            // A block of 64 frames that starts with `impulse`, and whether the plugin may sleep after it.
            let mut sleeps = |impulse: f32, input: &EventBuffer| {
                let mut ports = [vec![vec![0.0; 64]; 2]];
                ports[0][0][0] = impulse;
                let (status, _) = process_in_place(processor, 64, &mut ports, input);
                match status {
                    Ok(ProcessStatus::Continue) => false,
                    Ok(ProcessStatus::ContinueIfNotQuiet) => true,
                    status => panic!("the test panics: {status:?}"),
                }
            };
            let nothing = EventBuffer::new();
            let mut note = EventBuffer::new();
            note.push(&NoteOnEvent::new(0, Pckn::from_raw(0, 0, 60, -1), 1.0));
            note.push(&NoteOffEvent::new(1, Pckn::from_raw(0, 0, 60, -1), 0.0));
            // Quiet from the start for 192 frames, past the tail.
            assert_eq!(
                [(); 3].map(|()| sleeps(0.0, &nothing)),
                [false, false, true]
            );
            // The repeat comes in the second block after, and the tail is over in the fourth.
            for (impulse, events) in [(0.0, &note), (1.0, &nothing)] {
                assert!(!sleeps(impulse, events), "it is given something");
                assert_eq!(
                    [(); 4].map(|()| sleeps(0.0, &nothing)),
                    [false, false, false, true]
                );
            }
        });
    }

    thread_local! {
        /// How often the host was told that the latency changed.
        static LATENCY_CHANGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Whether `Refusing` makes a processor.
        static MAKES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    }

    /// As many samples late as a tenth of the sample rate; it makes a processor while `MAKES` says so.
    struct Refusing;

    impl plugframe::Plugin for Refusing {
        const NAME: &'static str = "Refusing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            Refusing
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<Passing, plugframe::PluginError> {
            if MAKES.get() {
                Ok(Passing)
            } else {
                Err("the test refuses".into())
            }
        }

        fn latency(&self, setup: &Setup, _parameters: &plugframe::Parameters) -> u32 {
            (setup.sample_rate / 10.0) as u32
        }
    }

    impl ClapPlugin for Refusing {
        const ID: &'static str = "dev.plugframe.test.refusing-processor";
        const DESCRIPTION: &'static str = "";
        const FEATURES: &'static [&'static std::ffi::CStr] = &[];
    }

    #[test]
    fn a_latency_an_activation_that_failed_brought_is_told_with_the_next_that_succeeds() {
        use std::ffi::{CStr, c_char, c_void};

        use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_host_latency};
        use clap_sys::host::clap_host;

        extern "C" fn changed(_host: *const clap_host) {
            LATENCY_CHANGES.set(LATENCY_CHANGES.get() + 1);
        }

        static HOST_LATENCY: clap_host_latency = clap_host_latency {
            changed: Some(changed),
        };

        /// The host's latency extension, and no other.
        ///
        /// # Safety
        ///
        /// `id` is a nul-terminated string, as CLAP gives an extension's id.
        unsafe extern "C" fn extension(
            _host: *const clap_host,
            id: *const c_char,
        ) -> *const c_void {
            // SAFETY: clack passes an extension's nul-terminated id.
            if unsafe { CStr::from_ptr(id) } == CLAP_EXT_LATENCY {
                ptr::from_ref(&HOST_LATENCY).cast()
            } else {
                ptr::null()
            }
        }

        static HOST: clap_host = clap_host {
            get_extension: Some(extension),
            ..BARE_HOST
        };

        with_initialized::<Refusing, _>(&HOST, |plugin| {
            // Whether the plugin activates at `rate` where it makes a processor if `makes`, and how often the host was
            // told of a latency by then.
            let activate = |rate: f64, makes: bool| {
                MAKES.set(makes);
                // SAFETY: clack's functions of the plugin it made, on the test's thread, its main thread, the plugin
                // deactivated after each activation that succeeds.
                let active = unsafe {
                    let active = (*plugin).activate.expect("the test panics")(plugin, rate, 1, 64);
                    if active {
                        (*plugin).deactivate.expect("the test panics")(plugin);
                    }
                    active
                };
                (active, LATENCY_CHANGES.get())
            };
            assert_eq!(activate(48_000.0, true), (true, 1));
            assert_eq!(activate(96_000.0, false), (false, 1), "it is not active");
            assert_eq!(activate(96_000.0, true), (true, 2));
            assert_eq!(activate(96_000.0, true), (true, 2), "told once");
        });
    }

    const GAIN_ID: ClapId = ClapId::new(GAIN[0].numeric_id());

    fn note_on(offset: usize, key: u8) -> Heard {
        Heard::Message(offset, Message::NoteOn(Note::new(0, key, 1.0)))
    }

    /// All Sound Off on `channel`, as a choke of no key gives it.
    fn sound_off(offset: usize, channel: u8) -> Heard {
        Heard::Message(
            offset,
            Message::ControlChange {
                channel,
                controller: 120,
                value: 0.0,
            },
        )
    }

    /// The gain after `P` processed a block of 64 frames with the host's events `input`, and each part's frames and the
    /// gain it read.
    fn gains<P: ClapPlugin + Recorded>(input: &EventBuffer) -> (f64, Vec<(usize, f64)>) {
        with_processor::<P, _>(|processor, main_thread| {
            let mut channels = [vec![vec![0.0; 64]; 2]];
            let _ = process_in_place(processor, 64, &mut channels, input);
            let instance = &main_thread.shared.instance;
            let parts = instance.plugin.parts();
            (
                instance.parameters.plain(0usize),
                parts.iter().map(|part| (part.frames, part.gain)).collect(),
            )
        })
    }

    #[test]
    fn a_modulation_of_a_modulatable_parameter_reaches_the_blocks_from_its_frame() {
        let mut input = EventBuffer::new();
        input.push(&ParamValueEvent::new(0, GAIN_ID, Pckn::match_all(), 0.25));
        input.push(&ParamModEvent::new(32, GAIN_ID, Pckn::match_all(), 0.5));
        // A note's modulation is not the parameter's.
        input.push(&ParamModEvent::new(
            48,
            GAIN_ID,
            Pckn::from_raw(0, 0, 60, -1),
            -0.25,
        ));
        assert_eq!(
            gains::<Modulated>(&input),
            (0.25, vec![(32, 0.25), (32, 0.75)]),
            "the value itself stays"
        );
        // A parameter that is not modulatable takes none.
        assert_eq!(gains::<Effect>(&input), (0.25, vec![(64, 0.25)]));
    }

    #[test]
    fn an_instrument_takes_the_host_s_events_in_the_parts_its_automation_splits() {
        let sysex = [0xF0, 0x01, 0xF7];
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(8, Pckn::from_raw(0, 0, 60, -1), 1.0));
        input.push(&ParamValueEvent::new(32, GAIN_ID, Pckn::match_all(), 1.0));
        input.push(&MidiEvent::new(40, 0, [0xB0, 1, 127]));
        // SAFETY: the bytes outlast the process call.
        input.push(&unsafe { MidiSysExEvent::new(50, 0, &sysex) });
        input.push(&MidiEvent::new(60, 0, [0x90, 62, 0]));
        with_processor::<Synth, _>(|processor, main_thread| {
            // No main input: the first input is the key's.
            let mut inputs = [vec![vec![0.125; 64], vec![0.25; 64]]];
            let mut outputs = [vec![vec![0.0; 64]; 2]];
            let (status, _) = process(processor, 64, &mut inputs, &mut outputs, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Continue), "a note is held");
            assert!(outputs[0].iter().flatten().all(|&sample| sample == 0.5));
            // A block of no frames is processed for its events alone.
            let mut input = EventBuffer::new();
            input.push(&NoteOnEvent::new(0, Pckn::from_raw(0, 0, 61, -1), 1.0));
            let mut outputs = [vec![Vec::new(); 2]];
            let (status, _) = process(processor, 0, &mut [], &mut outputs, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Continue));
            // Every note held ends, and the host may let the plugin sleep.
            let mut input = EventBuffer::new();
            input.push(&NoteOffEvent::new(2, Pckn::from_raw(0, 0, 60, -1), 0.0));
            input.push(&NoteOffEvent::new(2, Pckn::from_raw(0, 0, 61, -1), 0.0));
            let mut outputs = [vec![vec![0.0; 16]; 2]];
            let (status, _) = process(processor, 16, &mut [], &mut outputs, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::ContinueIfNotQuiet));
            let part = |frames, key: Vec<Vec<f32>>, gain, events| Part {
                frames,
                channels: 2,
                first: vec![0.0; 2],
                input: Vec::new(),
                key,
                gain,
                events,
                transport: Transport::new(),
            };
            let keyed = || vec![vec![0.125; 32], vec![0.25; 32]];
            let stopped = vec![
                Heard::Message(2, Message::NoteOff(Note::new(0, 60, 0.0))),
                Heard::Message(2, Message::NoteOff(Note::new(0, 61, 0.0))),
            ];
            assert_eq!(
                main_thread.shared.instance.plugin.parts(),
                [
                    part(32, keyed(), 0.0, vec![note_on(8, 60)]),
                    part(
                        32,
                        keyed(),
                        1.0,
                        vec![
                            Heard::Message(
                                8,
                                Message::ControlChange {
                                    channel: 0,
                                    controller: 1,
                                    value: 1.0,
                                }
                            ),
                            Heard::SysEx(18, sysex.to_vec()),
                            Heard::Message(28, Message::NoteOff(Note::new(0, 62, 0.0))),
                        ]
                    ),
                    part(0, Vec::new(), 1.0, vec![note_on(0, 61)]),
                    part(16, Vec::new(), 1.0, stopped),
                ]
            );
        });
    }

    #[test]
    fn a_value_the_processor_shows_is_sent_once_it_changed_before_the_block_s_events() {
        let id = ClapId::new(LEVELED[1].numeric_id());
        with_processor::<Metering, _>(|processor, _| {
            let mut play = |level: f32| {
                let mut input = EventBuffer::new();
                // The host's, which sets nothing.
                input.push(&ParamValueEvent::new(0, id, Pckn::match_all(), 2.0));
                input.push(&NoteOnEvent::new(0, Pckn::from_raw(0, 0, 60, -1), 1.0));
                let mut inputs = [vec![vec![level; 8]]];
                let mut outputs = [vec![vec![0.0; 8]]];
                let (status, sent) = process(processor, 8, &mut inputs, &mut outputs, &input);
                assert!(status.is_ok());
                sent.iter()
                    .map(|event| match event.as_core_event() {
                        Some(CoreEventSpace::ParamValue(value)) => {
                            assert_eq!(value.param_id(), Some(id));
                            Some((event.header().time(), value.value()))
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(play(0.5), [Some((0, 0.5)), None]);
            assert_eq!(play(0.5), [None]);
            assert_eq!(play(0.0), [Some((0, 0.0)), None]);
        });
    }

    #[test]
    fn a_midi_effect_is_processed_without_audio_and_sends_its_events_after_the_editor_s() {
        let sysex = [0xF0, 0x02, 0xF7];
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(3, Pckn::from_raw(0, 0, 60, 4), 1.0));
        input.push(&MidiEvent::new(5, 0, [0xB0, 1, 127]));
        // SAFETY: the bytes outlast the process call.
        input.push(&unsafe { MidiSysExEvent::new(9, 0, &sysex) });
        with_processor::<Arpeggiator, _>(|processor, main_thread| {
            assert!(
                main_thread
                    .shared
                    .edits
                    .push(Edit::Value(GAIN_ID.get(), 0.5))
            );
            let (status, sent) = process(processor, 16, &mut [], &mut [], &input);
            // Always quiet, it may still have notes to send.
            assert_eq!(status.ok(), Some(ProcessStatus::Continue));
            let parts = main_thread.shared.instance.plugin.parts();
            assert_eq!(
                parts
                    .iter()
                    .map(|part| (part.frames, part.channels))
                    .collect::<Vec<_>>(),
                [(16, 0)]
            );
            let times: Vec<u32> = sent.iter().map(|event| event.header().time()).collect();
            assert_eq!(
                times,
                [0, 3, 5, 9],
                "the edit first, then the plugin's in order"
            );
            let events: Vec<_> = sent
                .iter()
                .filter_map(UnknownEvent::as_core_event)
                .collect();
            assert!(matches!(
                events[0],
                CoreEventSpace::ParamValue(value) if value.param_id() == Some(GAIN_ID)
            ));
            assert!(matches!(
                events[1],
                CoreEventSpace::NoteOn(on) if on.pckn() == Pckn::from_raw(0, 0, 60, 4)
            ));
            assert!(matches!(
                events[2],
                CoreEventSpace::Midi(midi) if midi.data() == [0xB0, 1, 127]
            ));
            let CoreEventSpace::MidiSysEx(bytes) = events[3] else {
                panic!("the test panics");
            };
            // SAFETY: the bytes are the processor's, which outlasts the read.
            assert_eq!(unsafe { bytes.data() }, sysex);
        });
    }

    #[test]
    fn an_input_of_another_layout_reaches_the_processor_apart() {
        with_processor::<Widening, _>(|processor, main_thread| {
            let ramp: Vec<f32> = (0..64).map(|frame| frame as f32).collect();
            let mut inputs = [vec![ramp.clone()]];
            // A channel more than the stereo output has.
            let mut outputs = [vec![vec![1.0; 64]; 3]];
            let (status, _) = process(
                processor,
                64,
                &mut inputs,
                &mut outputs,
                &EventBuffer::new(),
            );
            assert_eq!(status.ok(), Some(ProcessStatus::Tail));
            assert!(
                outputs[0][..2]
                    .iter()
                    .flatten()
                    .all(|&sample| sample == 0.5)
            );
            assert!(
                outputs[0][2].iter().all(|&sample| sample == 0.0),
                "a channel past the layout's is silent"
            );
            let parts = main_thread.shared.instance.plugin.parts();
            assert_eq!(
                parts
                    .iter()
                    .map(|part| (part.frames, part.channels, &part.input))
                    .collect::<Vec<_>>(),
                [(64, 2, &vec![ramp])]
            );
        });
    }

    #[test]
    fn the_output_channels_whose_samples_are_all_the_same_are_marked_as_constant() {
        with_processor::<Ramping, _>(|processor, _| {
            let ramp: Vec<f32> = (0..64).map(|frame| frame as f32).collect();
            let mut late = vec![0.5; 64];
            late[63] = 0.25;
            let below: Vec<f32> = ramp.iter().map(|sample| sample - 1.0).collect();
            // The main input's channels, whether the block succeeds, and the marks of the main output's first two.
            let cases = [
                ([vec![0.0; 64], vec![0.5; 64]], true, 0b11),
                ([vec![0.0; 64], ramp], true, 0b01),
                ([late, vec![0.0; 64]], true, 0b10),
                ([below, vec![0.5; 64]], false, 0b10),
            ];
            for (input, succeeds, marks) in cases {
                let mut inputs = [input.to_vec()];
                // More channels in the main output than the marks have bits, silent from the third on.
                let mut outputs = [
                    vec![vec![0.0; 64]; 65],
                    vec![vec![9.0; 64]],
                    vec![vec![9.0; 64]; 2],
                ];
                let (status, given) = process_marked(processor, 64, &mut inputs, &mut outputs);
                assert_eq!(status.is_ok(), succeeds);
                assert_eq!(outputs[0][..2], input);
                assert_eq!(given, [!0b11 | marks, 0, 0b11]);
            }
        });
    }

    #[test]
    fn an_effect_processes_its_input_in_place_or_copied_to_its_output() {
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(10, Pckn::from_raw(0, 0, 60, -1), 1.0));
        with_processor::<Effect, _>(|processor, main_thread| {
            let mut ports = [vec![vec![0.25; 64]; 2]];
            let (status, _) = process_in_place(processor, 64, &mut ports, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Tail));
            assert!(ports[0].iter().flatten().all(|&sample| sample == 0.5));
            let mut inputs = [vec![vec![0.25; 64]; 2]];
            let mut outputs = [vec![vec![0.0; 64]; 2]];
            let (status, _) = process(processor, 64, &mut inputs, &mut outputs, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Tail));
            assert!(outputs[0].iter().flatten().all(|&sample| sample == 0.5));
            assert!(inputs[0].iter().flatten().all(|&sample| sample == 0.25));
            // A call without audio processes nothing.
            let (status, _) = process(processor, 64, &mut [], &mut [], &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Continue));
            let processed = Part {
                frames: 64,
                channels: 2,
                first: vec![0.25; 2],
                input: Vec::new(),
                key: Vec::new(),
                gain: 0.0,
                events: Vec::new(),
                transport: Transport::new(),
            };
            assert_eq!(
                main_thread.shared.instance.plugin.parts(),
                [processed.clone(), processed]
            );
        });
    }

    /// The host's transport at `time`, playing from `seconds` at 120 beats per minute in its pre-roll if `pre_roll`, in
    /// a loop whose places are not the same in seconds as in beats. It has the timelines `timelines` say.
    fn playing(
        time: u32,
        seconds: f64,
        pre_roll: bool,
        timelines: TransportFlags,
    ) -> TransportEvent {
        let mut flags = TransportFlags::IS_PLAYING
            | TransportFlags::IS_LOOP_ACTIVE
            | TransportFlags::HAS_TEMPO
            | timelines;
        flags.set(TransportFlags::IS_WITHIN_PRE_ROLL, pre_roll);
        TransportEvent {
            header: EventHeader::new_core(time, EventFlags::empty()),
            flags,
            song_pos_beats: BeatTime::from_int(9),
            song_pos_seconds: SecondsTime::from_float(seconds),
            tempo: 120.0,
            tempo_inc: 0.0,
            loop_start_beats: BeatTime::from_int(4),
            loop_end_beats: BeatTime::from_int(12),
            loop_start_seconds: SecondsTime::from_int(2),
            loop_end_seconds: SecondsTime::from_int(6),
            bar_start: BeatTime::from_int(8),
            bar_number: 2,
            time_signature_numerator: 4,
            time_signature_denominator: 4,
        }
    }

    /// The transport of `playing` as the processor gets it, without what a timeline gives.
    fn heard(pre_roll: bool, steady: i64) -> Transport {
        Transport::new()
            .with_playing(true)
            .with_looping(true)
            .with_pre_roll(Some(pre_roll))
            .with_tempo(Some(120.0))
            .with_steady_position(Some(steady))
    }

    #[test]
    fn a_transport_event_within_a_block_is_the_transport_from_its_frame() {
        let mut input = EventBuffer::new();
        input.push(&playing(16, 2.0, false, TransportFlags::HAS_BEATS_TIMELINE));
        with_processor::<Effect, _>(|processor, main_thread| {
            let mut ports = [vec![vec![0.25; 64]; 2]];
            let first = playing(0, 1.0, true, TransportFlags::HAS_SECONDS_TIMELINE);
            let (status, _) = process_at(processor, 64, &mut ports, &input, &first, 500);
            assert!(status.is_ok());
            let transports: Vec<_> = main_thread
                .shared
                .instance
                .plugin
                .parts()
                .iter()
                .map(|part| (part.frames, part.transport))
                .collect();
            assert_eq!(
                transports,
                [
                    // 48 kHz: 1 s is sample 48 000.
                    (
                        16,
                        heard(true, 500)
                            .with_position(Some(48_000))
                            .with_seconds(Some(1.0))
                            .with_loop_seconds(Some((2.0, 6.0)))
                    ),
                    (
                        48,
                        heard(false, 516)
                            .with_beats(Some(9.0))
                            .with_bar_start(Some(8.0))
                            .with_bar_number(Some(2))
                            .with_loop_range(Some((4.0, 12.0)))
                    ),
                ]
            );
        });
    }

    #[test]
    fn an_effect_that_takes_notes_hears_them_with_its_audio_or_without() {
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(10, Pckn::from_raw(0, 0, 60, -1), 1.0));
        with_processor::<Vocoder, _>(|processor, main_thread| {
            let mut ports = [vec![vec![0.25; 64]; 2]];
            let (status, _) = process_in_place(processor, 64, &mut ports, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Continue), "a note is held");
            // A call without audio still ends the note.
            let mut input = EventBuffer::new();
            input.push(&NoteChokeEvent::new(5, Pckn::from_raw(0, 0, -1, -1)));
            let (status, _) = process(processor, 64, &mut [], &mut [], &input);
            assert_eq!(status.ok(), Some(ProcessStatus::Continue));
            let (status, _) = process_in_place(processor, 64, &mut ports, &EventBuffer::new());
            assert_eq!(status.ok(), Some(ProcessStatus::ContinueIfNotQuiet));
            let parts = main_thread.shared.instance.plugin.parts();
            assert_eq!(
                parts
                    .iter()
                    .map(|part| (part.frames, part.channels, part.events.clone()))
                    .collect::<Vec<_>>(),
                [
                    (64, 2, vec![note_on(10, 60)]),
                    (
                        64,
                        0,
                        vec![
                            Heard::Message(5, Message::NoteOff(Note::new(0, 60, 0.0))),
                            sound_off(5, 0),
                        ]
                    ),
                    (64, 2, Vec::new()),
                ]
            );
        });
    }
}
