//! The plugin while the host has it active: activation makes the processor, each process call takes the parameter
//! changes, holds the key's audio where there is one, and processes the audio in place, and a reset clears what the
//! processor holds.

use std::sync::atomic::Ordering;

use clack_extensions::tail::{PluginTailImpl, TailLength};
use clack_plugin::events::event_types::{TransportEvent, TransportFlags};
use clack_plugin::host::HostAudioProcessorHandle;
use clack_plugin::plugin::{PluginAudioProcessor, PluginError};
use clack_plugin::process::audio::ChannelPair;
use clack_plugin::process::{
    Audio as ProcessAudio, Events, PluginAudioConfiguration, Process, ProcessStatus,
};
use plugframe::wrapper::{Active, MAX_CHANNELS, Processing};
use plugframe::{ProcessMode, Tail, TimeSignature, Transport};

use crate::ClapPlugin;
use crate::errors;
use crate::plugin::{MainThread, Shared};
use crate::ports::KEY_PORT;

pub struct AudioProcessor<'a, P: ClapPlugin> {
    pub(crate) shared: &'a Shared<'a, P>,
    pub(crate) active: Active<P>,
    sample_rate: f64,
    /// The tail at activation, which the audio thread answers with without locking.
    tail: Tail,
}

impl<'a, P: ClapPlugin> PluginAudioProcessor<'a, Shared<'a, P>, MainThread<'a, P>>
    for AudioProcessor<'a, P>
{
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        main_thread: &MainThread<'a, P>,
        shared: &'a Shared<'a, P>,
        config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        let mode = if shared.offline.load(Ordering::Acquire) {
            ProcessMode::Offline
        } else {
            ProcessMode::Realtime
        };
        let before = shared.instance.latency();
        shared.instance.set_up(Processing {
            sample_rate: config.sample_rate,
            max_frames: config.max_frames_count as usize,
            mode,
        });
        let (active, latency) = shared
            .instance
            .activate()
            .map_err(|error| PluginError::Error(error))?;
        if latency != before
            && let Some(host_latency) = &main_thread.latency
        {
            host_latency.changed(&main_thread.host);
        }
        shared.active.store(true, Ordering::Release);
        Ok(Self {
            shared,
            active,
            sample_rate: config.sample_rate,
            tail: shared.instance.tail(),
        })
    }

    fn deactivate(self, _main_thread: &MainThread<'a, P>) {
        self.shared.active.store(false, Ordering::Release);
    }

    fn reset(&mut self) {
        self.active.reset();
    }

    /// The host stopped processing, as it does to let a quiet plugin sleep: the next block does not follow on from the
    /// last, so the processor starts over.
    fn stop_processing(&mut self) {
        self.active.reset();
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: ProcessAudio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Before anything else: hosts send parameter changes in calls without audio too.
        self.take_changes(events.input);
        self.shared.edits.send(events.output);
        // A call without audio to process takes the block's changes at once.
        let parameters = &self.shared.instance.parameters;
        // Before the outputs are written, which a host may give the key's buffers as.
        self.hold_key(&audio);
        let Some(mut port) = audio.port_pair(0) else {
            self.active.apply_changes(parameters);
            return Ok(ProcessStatus::Continue);
        };
        let channels = match port.channels() {
            Ok(channels) => channels.into_f32(),
            Err(error) => {
                self.active.apply_changes(parameters);
                return Err(error.into());
            }
        };
        let Some(channels) = channels else {
            self.active.apply_changes(parameters);
            return Err(PluginError::Message(errors::SAMPLES_NOT_F32));
        };
        let mut buffers: [&mut [f32]; MAX_CHANNELS] = [&mut [], &mut []];
        let mut taken = 0;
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
        let transport = match process.transport {
            Some(time) => self.transport(time),
            None => Transport::default(),
        };
        let mode = if self.shared.offline.load(Ordering::Acquire) {
            ProcessMode::Offline
        } else {
            ProcessMode::Realtime
        };
        self.active.process(
            &mut buffers[..taken],
            &self.shared.instance.parameters,
            transport,
            mode,
        );
        // An infinite tail keeps sounding over silence, so the host must not stop processing it.
        Ok(match self.tail {
            Tail::Infinite => ProcessStatus::Continue,
            Tail::None | Tail::Samples(_) => ProcessStatus::ContinueIfNotQuiet,
        })
    }
}

impl<P: ClapPlugin> AudioProcessor<'_, P> {
    /// Holds the key's audio for the call: none while its port is off, or holds no 32-bit channels.
    fn hold_key(&mut self, audio: &ProcessAudio) {
        let channels = (P::SIDECHAIN && self.shared.key.active.load(Ordering::Relaxed))
            .then(|| audio.input_port(KEY_PORT as usize))
            .flatten()
            .and_then(|port| port.channels().ok())
            .and_then(|channels| channels.into_f32());
        let Some(channels) = channels.filter(|channels| channels.channel_count() > 0) else {
            self.active.hold_key(None);
            return;
        };
        let mut key: [&[f32]; 2] = [&[], &[]];
        let mut taken = 0;
        for (slot, samples) in key.iter_mut().zip(channels.iter()) {
            *slot = samples;
            taken += 1;
        }
        self.active.hold_key(Some(&key[..taken]));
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
                .then(|| (time.song_pos_seconds.to_float() * self.sample_rate).round() as i64),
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
        match self.tail {
            Tail::None => TailLength::Finite(0),
            Tail::Samples(samples) => TailLength::Finite(samples),
            Tail::Infinite => TailLength::Infinite,
        }
    }
}
