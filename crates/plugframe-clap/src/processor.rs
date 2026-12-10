//! The plugin while the host has it active: activation makes the processor, each process call takes the parameter
//! changes, holds the key's audio where there is one, and the main input's where its layout is not the output's, and
//! processes the audio in place with the host's notes and MIDI, sending the host the processor's, and a reset clears
//! what the processor holds. A plugin without audio, a MIDI effect, is processed for as many frames as the host says.

use std::sync::atomic::Ordering;

use clack_extensions::tail::{HostTail, PluginTailImpl, TailLength};
use clack_plugin::events::event_types::{TransportEvent, TransportFlags};
use clack_plugin::host::HostAudioProcessorHandle;
use clack_plugin::plugin::{PluginAudioProcessor, PluginError};
use clack_plugin::process::audio::ChannelPair;
use clack_plugin::process::{
    Audio as ProcessAudio, Events, PluginAudioConfiguration, Process, ProcessStatus,
};
use plugframe::wrapper::{Active, MAX_CHANNELS, Processing};
use plugframe::{Setup, Tail, TimeSignature, Transport};

use crate::ClapPlugin;
use crate::errors;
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
        let mode = shared.mode();
        let before = shared.instance.latency();
        shared.instance.set_up(Processing {
            sample_rate: config.sample_rate,
            max_frames: config.max_frames_count as usize,
            mode,
        });
        let setup = shared
            .instance
            .prepared()
            .setup()
            .expect(errors::PROCESSING_SET_UP);
        let (active, latency) = shared
            .instance
            .activate()
            .map_err(|error| PluginError::Error(error))?;
        if latency != before
            && let Some(host_latency) = &main_thread.latency
        {
            host_latency.changed(&main_thread.host);
        }
        shared.restart_asked.store(false, Ordering::Release);
        shared.active.store(true, Ordering::Release);
        Ok(Self {
            shared,
            active,
            host_tail: host.get_extension(),
            host,
            setup,
            tail: shared.instance.tail(),
            ports: Ports::of::<P>(),
            held: notes::Held::new(),
        })
    }

    fn deactivate(self, _main_thread: &MainThread<'a, P>) {
        self.shared.active.store(false, Ordering::Release);
    }

    /// The processor starts over, holding no note.
    fn reset(&mut self) {
        self.active.reset();
        self.held.clear();
    }

    /// The host stopped processing, as it does to let a quiet plugin sleep: the next block does not follow on from the
    /// last, so the processor starts over, holding no note.
    fn stop_processing(&mut self) {
        self.active.reset();
        self.held.clear();
    }

    fn process(
        &mut self,
        process: Process,
        audio: ProcessAudio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        let processed = self.process_audio(process, audio, events);
        // After the call's changes, which a call without audio takes too.
        self.tell_tail();
        // An infinite tail keeps sounding over silence, a note held may sound later, as a gate's opens, and a plugin
        // without an audio output is always quiet while it may still have notes to send: the host must not stop
        // processing any, which would start the processor over.
        Ok(
            if processed? && self.ports.output && self.tail != Tail::Infinite && !self.held.any() {
                ProcessStatus::ContinueIfNotQuiet
            } else {
                ProcessStatus::Continue
            },
        )
    }
}

impl<P: ClapPlugin> AudioProcessor<'_, P> {
    /// Takes the call's changes and processes its audio, in place where the main input is as the output is, with the
    /// host's notes and MIDI; whether it processed.
    fn process_audio(
        &mut self,
        process: Process,
        mut audio: ProcessAudio,
        events: Events,
    ) -> Result<bool, PluginError> {
        // Before anything else: hosts send parameter changes in calls without audio too.
        self.take_changes(events.input);
        // The editor's edits at the block's start, before the processor's events.
        self.shared.edits.send(events.output, self.shared.host);
        // Before the outputs are written, which a host may give the key's buffers as.
        self.hold_key(&audio);
        let mut buffers: [&mut [f32]; MAX_CHANNELS] =
            std::array::from_fn(|_| <&mut [f32]>::default());
        let mut taken = 0;
        let frames = audio.frames_count() as usize;
        if !self.ports.output {
            // No audio, as a MIDI effect has: the block is as long as the host says.
            self.run(frames, &mut [], process, events);
            return Ok(true);
        }
        if self.setup.input != Some(self.setup.layout) {
            // Before the outputs are written, which a host may give the input's buffers as.
            self.hold_input(&audio);
            let Some(mut port) = audio.output_port(0) else {
                return self.skip(Ok(false), frames, process, events);
            };
            let channels = match port.channels() {
                Ok(channels) => channels.into_f32(),
                Err(error) => return self.skip(Err(error.into()), frames, process, events),
            };
            let Some(mut channels) = channels else {
                let error = PluginError::Message(errors::SAMPLES_NOT_F32);
                return self.skip(Err(error), frames, process, events);
            };
            let count = self.setup.layout.channels();
            for (index, output) in channels.iter_mut().enumerate() {
                match buffers.get_mut(taken) {
                    Some(slot) if index < count => {
                        *slot = output;
                        taken += 1;
                    }
                    // A channel past the layout's has nothing of the processor's.
                    _ => output.fill(0.0),
                }
            }
            self.run(frames, &mut buffers[..taken], process, events);
            return Ok(true);
        }
        let Some(mut port) = audio.port_pair(0) else {
            return self.skip(Ok(false), frames, process, events);
        };
        let channels = match port.channels() {
            Ok(channels) => channels.into_f32(),
            Err(error) => return self.skip(Err(error.into()), frames, process, events),
        };
        let Some(channels) = channels else {
            let error = PluginError::Message(errors::SAMPLES_NOT_F32);
            return self.skip(Err(error), frames, process, events);
        };
        for pair in channels {
            let output: &mut [f32] = match pair {
                ChannelPair::InPlace(samples) => samples,
                ChannelPair::InputOutput(input, output) => {
                    output.copy_from_slice(input);
                    output
                }
                // An input without its output has nowhere to go.
                ChannelPair::InputOnly(_) => continue,
                ChannelPair::OutputOnly(output) => {
                    output.fill(0.0);
                    output
                }
            };
            if let Some(slot) = buffers.get_mut(taken) {
                *slot = output;
                taken += 1;
            }
        }
        let frames = buffers[..taken]
            .first()
            .map_or(frames, |channel| channel.len());
        self.run(frames, &mut buffers[..taken], process, events);
        Ok(true)
    }

    /// Ends a call without audio to process with `result`. A plugin that takes notes processes a block of `frames`
    /// frames without channels, so that it hears the host's notes and MIDI, its note offs among them; another takes the
    /// block's changes at once.
    fn skip(
        &mut self,
        result: Result<bool, PluginError>,
        frames: usize,
        process: Process,
        events: Events,
    ) -> Result<bool, PluginError> {
        if P::MIDI_INPUT {
            self.run(frames, &mut [], process, events);
        } else {
            self.active.apply_changes(&self.shared.instance.parameters);
        }
        result
    }

    /// Processes a block of `frames` frames, `channels` in place, with the host's notes and MIDI, and sends the host
    /// the processor's after what the call already sent. Allocates nothing.
    fn run(
        &mut self,
        frames: usize,
        channels: &mut [&mut [f32]],
        process: Process,
        events: Events,
    ) {
        if P::MIDI_INPUT {
            let active = &mut self.active;
            // An event past the block's room is dropped, and counted.
            notes::receive(events.input, &mut self.held, |event| {
                active.push_event(event)
            });
        }
        let transport = match process.transport {
            Some(time) => self.transport(time),
            None => Transport::default(),
        };
        self.active.process_frames(
            frames,
            channels,
            &self.shared.instance.parameters,
            transport,
            self.shared.mode(),
        );
        if P::MIDI_OUTPUT {
            notes::send(self.active.output_events(), events.output);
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

    /// Holds the key's audio for the call: none while its port is off, or holds no 32-bit channels.
    fn hold_key(&mut self, audio: &ProcessAudio) {
        let channels = self
            .ports
            .key
            .filter(|_| self.shared.key.active.load(Ordering::Relaxed))
            .and_then(|index| audio.input_port(index as usize))
            .and_then(|port| port.channels().ok())
            .and_then(|channels| channels.into_f32());
        let Some(channels) = channels else {
            self.active.hold_key(None);
            return;
        };
        let mut key: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
        let mut taken = 0;
        for (slot, samples) in key.iter_mut().zip(channels.iter()) {
            *slot = samples;
            taken += 1;
        }
        self.active.hold_key(Some(&key[..taken]));
    }

    /// Holds the main input's audio for the call, where its layout is not the output's: none where the plugin has no
    /// input, or the host gives no 32-bit channels.
    fn hold_input(&mut self, audio: &ProcessAudio) {
        let channels = self
            .ports
            .input
            .then(|| audio.input_port(0))
            .flatten()
            .and_then(|port| port.channels().ok())
            .and_then(|channels| channels.into_f32());
        let Some(channels) = channels else {
            self.active.hold_input(None);
            return;
        };
        let mut input: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
        let mut taken = 0;
        for (slot, samples) in input.iter_mut().zip(channels.iter()) {
            *slot = samples;
            taken += 1;
        }
        self.active.hold_input(Some(&input[..taken]));
    }

    /// What the host's transport event says. The timeline position is in seconds, at 2^31 steps a second, which the
    /// sample rate turns back into the host's sample.
    fn transport(&self, time: &TransportEvent) -> Transport {
        let flags = time.flags;
        let beats = flags.contains(TransportFlags::HAS_BEATS_TIMELINE);
        Transport {
            playing: flags.contains(TransportFlags::IS_PLAYING),
            recording: flags.contains(TransportFlags::IS_RECORDING),
            looping: flags.contains(TransportFlags::IS_LOOP_ACTIVE),
            position: flags
                .contains(TransportFlags::HAS_SECONDS_TIMELINE)
                .then(|| {
                    (time.song_pos_seconds.to_float() * self.setup.sample_rate).round() as i64
                }),
            tempo: flags
                .contains(TransportFlags::HAS_TEMPO)
                .then_some(time.tempo),
            beats: beats.then(|| time.song_pos_beats.to_float()),
            bar_start: beats.then(|| time.bar_start.to_float()),
            time_signature: (flags.contains(TransportFlags::HAS_TIME_SIGNATURE)
                && time.time_signature_numerator > 0
                && time.time_signature_denominator > 0)
                .then(|| TimeSignature {
                    numerator: u32::from(time.time_signature_numerator),
                    denominator: u32::from(time.time_signature_denominator),
                }),
            loop_range: (beats && flags.contains(TransportFlags::IS_LOOP_ACTIVE)).then(|| {
                (
                    time.loop_start_beats.to_float(),
                    time.loop_end_beats.to_float(),
                )
            }),
            // CLAP's transport has no timecode.
            timecode: None,
        }
    }
}

impl<P: ClapPlugin> PluginTailImpl for AudioProcessor<'_, P> {
    fn get(&self) -> TailLength {
        match self.tail_now() {
            Tail::None => TailLength::Finite(0),
            Tail::Samples(samples) => TailLength::Finite(samples),
            Tail::Infinite => TailLength::Infinite,
        }
    }
}

#[cfg(test)]
mod tests {
    use clack_plugin::events::event_types::{
        MidiEvent, MidiSysExEvent, NoteChokeEvent, NoteOnEvent, ParamValueEvent,
    };
    use clack_plugin::events::io::EventBuffer;
    use clack_plugin::events::spaces::CoreEventSpace;
    use clack_plugin::events::{Pckn, UnknownEvent};
    use clack_plugin::utils::ClapId;
    use plugframe::{Message, Note};

    use super::*;
    use crate::edits::Edit;
    use crate::errors::TEST_PANICS;
    use crate::testing::{
        Arpeggiator, Effect, GAIN, Heard, Part, Recorded, Synth, Vocoder, Widening, process,
        process_in_place, with_processor,
    };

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
            // The host stops every note: each held ends, each channel is silenced, and the host may let the plugin
            // sleep.
            let mut input = EventBuffer::new();
            input.push(&NoteChokeEvent::new(2, Pckn::from_raw(-1, -1, -1, -1)));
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
            };
            let keyed = || vec![vec![0.125; 32], vec![0.25; 32]];
            let mut stopped = vec![
                Heard::Message(2, Message::NoteOff(Note::new(0, 60, 0.0))),
                Heard::Message(2, Message::NoteOff(Note::new(0, 61, 0.0))),
            ];
            stopped.extend((0..16).map(|channel| sound_off(2, channel)));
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
                panic!("{TEST_PANICS}");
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
            assert_eq!(status.ok(), Some(ProcessStatus::ContinueIfNotQuiet));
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
    fn an_effect_processes_its_input_in_place_or_copied_to_its_output() {
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(10, Pckn::from_raw(0, 0, 60, -1), 1.0));
        with_processor::<Effect, _>(|processor, main_thread| {
            let mut ports = [vec![vec![0.25; 64]; 2]];
            let (status, _) = process_in_place(processor, 64, &mut ports, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::ContinueIfNotQuiet));
            assert!(ports[0].iter().flatten().all(|&sample| sample == 0.5));
            let mut inputs = [vec![vec![0.25; 64]; 2]];
            let mut outputs = [vec![vec![0.0; 64]; 2]];
            let (status, _) = process(processor, 64, &mut inputs, &mut outputs, &input);
            assert_eq!(status.ok(), Some(ProcessStatus::ContinueIfNotQuiet));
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
            };
            assert_eq!(
                main_thread.shared.instance.plugin.parts(),
                [processed.clone(), processed]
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
