//! The plugin class as the host's audio processor: its buses, its processing set-up, latency and tail, and each process
//! call, which takes the host's events and parameter changes, each at its frame, processes the audio in place, the
//! key input's audio and an input of another layout than the output's held first where there is one, and gives the
//! host the events the plugin sent.

use std::ptr;
use std::slice;
use std::sync::TryLockError;
use std::sync::atomic::Ordering;

use plugframe::wrapper::{MAX_CHANNELS, Processing, Shape};
use plugframe::{
    Buses, FrameRate, Layout, ProcessMode, Tail, TimeSignature, Timecode, Transport, panics,
};
use vst3::ComRef;
use vst3::Steinberg::Vst::FrameRate_::FrameRateFlags_::{kDropRate, kPullDownRate};
use vst3::Steinberg::Vst::IProcessContextRequirements_::Flags_::{
    kNeedBarPositionMusic, kNeedCycleMusic, kNeedFrameRate, kNeedProjectTimeMusic, kNeedTempo,
    kNeedTimeSignature, kNeedTransportState,
};
use vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::{
    kBarPositionValid, kCycleActive, kCycleValid, kPlaying, kProjectTimeMusicValid, kRecording,
    kSmpteValid, kTempoValid, kTimeSigValid,
};
use vst3::Steinberg::Vst::{
    AudioBusBuffers, BusDirection, BusDirections_, IAudioProcessorTrait,
    IProcessContextRequirementsTrait, MediaType, MediaTypes_, ProcessContext, ProcessData,
    ProcessModes_, ProcessSetup, SpeakerArr, SpeakerArrangement, SymbolicSampleSizes_,
    kInfiniteTail,
};
use vst3::Steinberg::{
    TBool, kInternalError, kInvalidArgument, kResultFalse, kResultOk, kResultTrue, tresult,
};

use crate::Vst3Plugin;
use crate::component::Component;
use crate::enums;
use crate::events;
use crate::parameters;

/// The processing mode a VST3 host names.
fn process_mode(mode: i32) -> ProcessMode {
    if mode == enums::as_i32(ProcessModes_::kOffline) {
        ProcessMode::Offline
    } else if mode == enums::as_i32(ProcessModes_::kPrefetch) {
        ProcessMode::Prefetch
    } else {
        ProcessMode::Realtime
    }
}

/// The host's timecode, when the process context gives a frame rate. With the SMPTE fields marked valid, the offset,
/// in 1/80 frames, is the timecode of timeline position 0. Without, the positions are on the host's timecode already:
/// REAPER gives its frame rate unmarked, and positions that count from 00:00:00:00, its project start included.
fn timecode(context: &ProcessContext) -> Option<Timecode> {
    let frames = context.frameRate.framesPerSecond;
    if frames == 0 {
        return None;
    }
    let start = if context.state & enums::as_u32(kSmpteValid) != 0 {
        i64::from(context.smpteOffsetSubframes)
    } else {
        0
    };
    Some(Timecode {
        rate: FrameRate {
            frames_per_second: frames,
            pulled_down: context.frameRate.flags & enums::as_u32(kPullDownRate) != 0,
            drop: context.frameRate.flags & enums::as_u32(kDropRate) != 0,
        },
        start,
    })
}

/// What the process context says of the transport.
fn transport(context: Option<&ProcessContext>) -> Transport {
    let Some(context) = context else {
        return Transport::default();
    };
    let state = context.state;
    let on = |flag| state & enums::as_u32(flag) != 0;
    Transport {
        playing: on(kPlaying),
        recording: on(kRecording),
        looping: on(kCycleActive),
        position: Some(context.projectTimeSamples),
        tempo: on(kTempoValid).then_some(context.tempo),
        beats: on(kProjectTimeMusicValid).then_some(context.projectTimeMusic),
        bar_start: on(kBarPositionValid).then_some(context.barPositionMusic),
        time_signature: (on(kTimeSigValid)
            && context.timeSigNumerator > 0
            && context.timeSigDenominator > 0)
            .then_some(TimeSignature {
                numerator: context.timeSigNumerator as u32,
                denominator: context.timeSigDenominator as u32,
            }),
        loop_range: (on(kCycleActive) && on(kCycleValid))
            .then_some((context.cycleStartMusic, context.cycleEndMusic)),
        timecode: timecode(context),
    }
}

impl<P: Vst3Plugin> Component<P> {
    /// Holds the key input's audio for the process call `data` of `frames` frames: none while its bus is off, holds no
    /// channels, or the call no frames.
    fn hold_key(&self, data: &ProcessData, frames: usize) {
        let index = Self::key_bus();
        if !P::SIDECHAIN
            || !self.key.active.load(Ordering::Relaxed)
            || data.numInputs <= index
            || data.inputs.is_null()
        {
            self.audio.hold_key(None);
            return;
        }
        // SAFETY: the host passes `numInputs` buses, more than the key's index as checked above, in an array checked
        // not null.
        let bus = unsafe { &*data.inputs.add(index as usize) };
        with_channels(bus, frames, |key| self.audio.hold_key(key));
    }

    /// Holds the main input's audio for the process call `data` of `frames` frames, where the input is apart from the
    /// output's channels: none for a plugin without an input, where the host gives none, and for a call of no frames.
    fn hold_input(&self, data: &ProcessData, frames: usize) {
        if !Shape::of::<P>().input || data.numInputs < 1 || data.inputs.is_null() {
            self.audio.hold_input(None);
            return;
        }
        // SAFETY: the host passes `numInputs` buses, at least one, in an array checked not null above.
        let bus = unsafe { &*data.inputs };
        with_channels(bus, frames, |input| self.audio.hold_input(input));
    }

    /// Gives the processor the host's events of the process call `data`, its controllers' parameter changes among
    /// them; how many it took. None for a plugin that takes no notes and MIDI, while the host has its event input bus
    /// off, and while another thread processes. Allocates nothing.
    fn take_events(&self, data: &ProcessData) -> usize {
        if !P::MIDI_INPUT || !self.event_buses.input.load(Ordering::Relaxed) {
            return 0;
        }
        let mut incoming = match self.incoming.try_lock() {
            Ok(incoming) => incoming,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return 0,
        };
        // SAFETY: the host passes valid parameter changes and events for the call, or null.
        let (changes, events) = unsafe {
            (
                ComRef::from_raw(data.inputParameterChanges),
                ComRef::from_raw(data.inputEvents),
            )
        };
        incoming.take(changes, events, &self.controllers, |event| {
            self.audio.push_event(event)
        })
    }

    /// Gives the host, in the process call `data`, the events the processor sent in it, for a plugin that sends notes
    /// and MIDI: none while the host has its event output bus off.
    fn send_events(&self, data: &ProcessData) {
        if !P::MIDI_OUTPUT || !self.event_buses.output.load(Ordering::Relaxed) {
            return;
        }
        // SAFETY: the host passes a valid event list for the call, or null.
        let Some(list) = (unsafe { ComRef::from_raw(data.outputEvents) }) else {
            return;
        };
        // The bytes of system exclusive data the host is given stay where they are, in the processor's output, until
        // the next process call: the host reads them before it.
        self.audio.output_events(|sent| events::send(sent, list));
    }
}

/// Runs `hold` with the channels of the host's input bus `bus`, `frames` long each and no more than a layout's, up to
/// the first the host gives no buffer for: none for a bus that holds no channels, and for a call of no frames, in
/// which hosts may give no buffers.
fn with_channels(bus: &AudioBusBuffers, frames: usize, hold: impl FnOnce(Option<&[&[f32]]>)) {
    // SAFETY: processing is set up in 32-bit samples only, so the buses hold `channelBuffers32`.
    let buffers = unsafe { bus.__field0.channelBuffers32 };
    if frames == 0 || bus.numChannels <= 0 || buffers.is_null() {
        hold(None);
        return;
    }
    let mut held: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
    let mut channels = 0;
    for (channel, samples) in held.iter_mut().enumerate().take(bus.numChannels as usize) {
        // SAFETY: a 32-bit bus holds `numChannels` channel pointers.
        let pointer = unsafe { *buffers.add(channel) };
        if pointer.is_null() {
            break;
        }
        // SAFETY: the channel points to `numSamples` samples, which nothing writes while the slices live: they end
        // with this call, before the outputs are written.
        *samples = unsafe { slice::from_raw_parts(pointer, frames) };
        channels += 1;
    }
    hold(Some(&held[..channels]));
}

/// Puts the channels of the host's output bus `bus` in `buffers`, `frames` long each and no more than a layout's, up
/// to the first the host gives no buffer for; how many.
fn output_channels(
    bus: &mut AudioBusBuffers,
    frames: usize,
    buffers: &mut [&mut [f32]; MAX_CHANNELS],
) -> usize {
    // SAFETY: processing is set up in 32-bit samples only, so the bus holds `channelBuffers32`.
    let pointers = unsafe { bus.__field0.channelBuffers32 };
    if pointers.is_null() {
        return 0;
    }
    let mut channels = 0;
    for (channel, samples) in buffers
        .iter_mut()
        .enumerate()
        .take(bus.numChannels.max(0) as usize)
    {
        // SAFETY: a 32-bit bus holds `numChannels` channel pointers.
        let pointer = unsafe { *pointers.add(channel) };
        if pointer.is_null() {
            break;
        }
        // SAFETY: the channel points to `numSamples` writable samples, which nothing else refers to during the call.
        *samples = unsafe { slice::from_raw_parts_mut(pointer, frames) };
        channels += 1;
    }
    channels
}

/// Fills the output channels of `bus` from `first` on with `frames` of silence.
fn silence(bus: &mut AudioBusBuffers, first: usize, frames: usize) {
    // SAFETY: processing is set up in 32-bit samples only, so the bus holds `channelBuffers32`.
    let buffers = unsafe { bus.__field0.channelBuffers32 };
    if buffers.is_null() {
        return;
    }
    for channel in first..bus.numChannels.max(0) as usize {
        // SAFETY: a 32-bit bus holds `numChannels` channel pointers, each to `numSamples` writable samples.
        let samples = unsafe { *buffers.add(channel) };
        if !samples.is_null() {
            // SAFETY: as above; nothing else refers to the channel during the call.
            unsafe { slice::from_raw_parts_mut(samples, frames) }.fill(0.0);
        }
    }
}

/// Each layout's arrangement: the arrangement whose speakers are the layout's. VST3 orders a bus's channels by speaker
/// bit, which is plugframe's order. 5.1.2's top speakers are the top side ones (`k51_2_TS`); `k51_2`'s are top front.
const ARRANGEMENTS: [(Layout, SpeakerArrangement); 13] = [
    (Layout::Mono, SpeakerArr::kMono),
    (Layout::Stereo, SpeakerArr::kStereo),
    (Layout::Lcr, SpeakerArr::k30Cine),
    (Layout::Quad, SpeakerArr::k40Music),
    (Layout::Surround50, SpeakerArr::k50),
    (Layout::Surround51, SpeakerArr::k51),
    (Layout::Surround70, SpeakerArr::k70Music),
    (Layout::Surround71, SpeakerArr::k71Music),
    (Layout::Surround512, SpeakerArr::k51_2_TS),
    (Layout::Surround514, SpeakerArr::k51_4),
    (Layout::Surround712, SpeakerArr::k71_2),
    (Layout::Surround714, SpeakerArr::k71_4),
    (Layout::Surround916, SpeakerArr::k91_6_W),
];

/// The layout of `arrangement`; `None` for one that is no layout's.
fn layout(arrangement: SpeakerArrangement) -> Option<Layout> {
    ARRANGEMENTS
        .iter()
        .find(|&&(_, each)| each == arrangement)
        .map(|&(layout, _)| layout)
}

/// The arrangement of `layout`; `None` for a layout VST3 has none for.
fn arrangement(layout: Layout) -> Option<SpeakerArrangement> {
    ARRANGEMENTS
        .iter()
        .find(|&&(each, _)| each == layout)
        .map(|&(_, arrangement)| arrangement)
}

/// The main buses of the arrangements `input` and `output`, `None` for a bus there is not; `None` for an arrangement
/// that is no layout's, and for an input without an output.
fn buses(input: Option<SpeakerArrangement>, output: Option<SpeakerArrangement>) -> Option<Buses> {
    match (input.map(layout), output.map(layout)) {
        (Some(Some(input)), Some(Some(output))) => Some(Buses::new(input, output)),
        (None, Some(Some(output))) => Some(Buses::instrument(output)),
        (None, None) => Some(Buses::NONE),
        _ => None,
    }
}

impl<P: Vst3Plugin> IAudioProcessorTrait for Component<P> {
    /// Takes each bus's arrangement it supports, as the VST3 interface asks of a plugin that cannot take them all: the
    /// main buses', one of the plugin's pairs of layouts (the same in and out for a plugin that lists its `LAYOUTS`
    /// alone, no input for an instrument, and no audio bus at all for a MIDI effect), and the key's, mono, stereo or
    /// one of the plugin's layouts. Only when it takes every one is the answer `kResultTrue`; otherwise the host reads
    /// back what the buses are.
    unsafe fn setBusArrangements(
        &self,
        inputs: *mut SpeakerArrangement,
        num_ins: i32,
        outputs: *mut SpeakerArrangement,
        num_outs: i32,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let shape = Shape::of::<P>();
            let main_ins = i32::from(shape.input);
            if !(main_ins..=main_ins + i32::from(P::SIDECHAIN)).contains(&num_ins)
                || num_outs != i32::from(shape.output)
                || (num_ins > 0 && inputs.is_null())
                || (num_outs > 0 && outputs.is_null())
            {
                return kResultFalse;
            }
            // SAFETY: the host passes one arrangement for each bus, the main input's first where there is one, in
            // arrays checked not null above where there are any.
            let input = shape.input.then(|| unsafe { *inputs });
            // SAFETY: as above, the main output's.
            let output = shape.output.then(|| unsafe { *outputs });
            let instance = &self.shared.instance;
            let main = buses(input, output).is_some_and(|buses| instance.set_buses(buses));
            let key = (num_ins > main_ins).then(|| {
                // SAFETY: as above, the bus after the main input's, the key's.
                let key = unsafe { *inputs.add(main_ins as usize) };
                layout(key).is_some_and(|key| instance.set_key(key))
            });
            if main && key != Some(false) {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn getBusArrangement(
        &self,
        dir: BusDirection,
        index: i32,
        arr: *mut SpeakerArrangement,
    ) -> tresult {
        panics::caught(kInternalError, || {
            let audio = MediaTypes_::kAudio as MediaType;
            let key = self.is_key_bus(audio, dir, index);
            if !(Self::is_main_bus(audio, dir, index) || key) || arr.is_null() {
                return kInvalidArgument;
            }
            let bus = self.shared.instance.prepared().bus;
            let layout = if key {
                Some(bus.key.unwrap_or(Layout::Stereo))
            } else if dir == BusDirections_::kInput as BusDirection {
                bus.buses.input()
            } else {
                bus.buses.output()
            };
            let Some(arrangement) = layout.and_then(arrangement) else {
                return kResultFalse;
            };
            // SAFETY: the host passes a writable arrangement, checked not null above.
            unsafe { *arr = arrangement };
            kResultOk
        })
    }

    unsafe fn canProcessSampleSize(&self, symbolic_sample_size: i32) -> tresult {
        panics::caught(kInternalError, || {
            if symbolic_sample_size == enums::as_i32(SymbolicSampleSizes_::kSample32) {
                kResultTrue
            } else {
                kResultFalse
            }
        })
    }

    unsafe fn getLatencySamples(&self) -> u32 {
        panics::caught(0, || self.shared.instance.latency())
    }

    unsafe fn setupProcessing(&self, setup: *mut ProcessSetup) -> tresult {
        panics::caught(kInternalError, || {
            if setup.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: the host passes a valid setup, checked not null above.
            let setup = unsafe { &*setup };
            if !(setup.sampleRate >= 1.0 && setup.sampleRate.is_finite())
                || setup.maxSamplesPerBlock <= 0
                || setup.symbolicSampleSize != enums::as_i32(SymbolicSampleSizes_::kSample32)
            {
                return kResultFalse;
            }
            self.shared.instance.set_up(Processing {
                sample_rate: setup.sampleRate,
                max_frames: setup.maxSamplesPerBlock as usize,
                mode: process_mode(setup.processMode),
            });
            kResultOk
        })
    }

    /// Processing stops: what comes when it starts again does not follow on, so the processor forgets what it holds.
    unsafe fn setProcessing(&self, state: TBool) -> tresult {
        panics::caught(kInternalError, || {
            if state == 0 {
                self.audio.reset();
                self.restart_incoming();
            }
            kResultOk
        })
    }

    unsafe fn process(&self, data: *mut ProcessData) -> tresult {
        panics::caught(kInternalError, || {
            if data.is_null() {
                return kInvalidArgument;
            }
            // SAFETY: the host passes valid process data for the call, checked not null above.
            let data = unsafe { &mut *data };
            let parameters = &self.shared.instance.parameters;
            let frames = data.numSamples.max(0) as usize;
            // SAFETY: the host passes valid parameter changes for the call, or null.
            let changes = unsafe { ComRef::from_raw(data.inputParameterChanges) };
            let shape = Shape::of::<P>();
            // The main input is apart from the output's channels where its layout is not the output's.
            let apart = self.apart.load(Ordering::Relaxed);
            let inputs = data.numInputs >= 1 && !data.inputs.is_null();
            let outputs = data.numOutputs >= 1 && !data.outputs.is_null();
            // The buses a block of audio needs: the output, where there is one, and the input too where it is in the
            // output's channels. A call that counts buses but gives no array of them has no audio.
            let audio = (!shape.output || outputs) && (apart || !shape.input || inputs);
            // The host's events reach the processor before its parameter changes are taken, which the controllers'
            // are among, and the call processes them whether or not it has audio.
            let taken = self.take_events(data);
            // Hosts send parameter changes in calls without audio too: those take effect at once.
            if (frames == 0 || !audio) && taken == 0 {
                parameters::take_changes(changes, parameters, |index, _, value| {
                    parameters.set_normalized(index, value);
                });
                // Without an input the outputs hold whatever the host left in them: they are silence.
                if frames > 0 && outputs {
                    // SAFETY: the host passes `numOutputs` buses, at least one, in an array checked not null.
                    silence(unsafe { &mut *data.outputs }, 0, frames);
                }
                return kResultOk;
            }
            parameters::take_changes(changes, parameters, |index, frame, value| {
                self.audio.change_at(parameters, index, frame, value);
            });
            // The key and an input apart, held before the outputs are written, which a host may give their buffers as.
            self.hold_key(data, frames);
            if apart {
                self.hold_input(data, frames);
            }
            let mut buffers: [&mut [f32]; MAX_CHANNELS] =
                std::array::from_fn(|_| <&mut [f32]>::default());
            // A call of no frames has no audio, and its buses may hold no buffers: none of them is read or written.
            let channels = if frames == 0 || !audio || !shape.output {
                // Events without the audio a block needs: the processor takes them in a block without channels, and
                // the outputs, if any, are silence.
                if frames > 0 && outputs {
                    // SAFETY: the host passes `numOutputs` buses, at least one, in an array checked not null.
                    silence(unsafe { &mut *data.outputs }, 0, frames);
                }
                0
            } else if apart {
                // SAFETY: the host passes `numOutputs` buses, at least one, in an array checked not null: `audio`
                // says so for a plugin with an output.
                let output = unsafe { &mut *data.outputs };
                // The processor writes its layout's channels, from silence; the host's others are silence too.
                silence(output, 0, frames);
                output.silenceFlags = 0;
                output_channels(output, frames, &mut buffers)
            } else {
                // SAFETY: the host passes `numInputs` and `numOutputs` buses, at least one each, in arrays checked not
                // null: `audio` says so for a plugin with an input in its output's channels.
                let (input, output) = unsafe { (&*data.inputs, &mut *data.outputs) };
                // SAFETY: processing is set up in 32-bit samples only, so the buses hold `channelBuffers32`.
                let (sources, targets) = unsafe {
                    (
                        input.__field0.channelBuffers32,
                        output.__field0.channelBuffers32,
                    )
                };
                let most = if sources.is_null() || targets.is_null() {
                    0
                } else {
                    input.numChannels.min(output.numChannels).max(0) as usize
                };
                let mut channels = 0;
                for (channel, samples) in buffers.iter_mut().enumerate().take(most) {
                    // SAFETY: a 32-bit bus holds `numChannels` channel pointers, in an array checked not null above.
                    let (from, to) = unsafe { (*sources.add(channel), *targets.add(channel)) };
                    // The channels end at the first the host gives no buffer for.
                    if from.is_null() || to.is_null() {
                        break;
                    }
                    if from != to {
                        // SAFETY: both point to `frames` samples; the host's input and output buffers do not overlap
                        // unless they are the same, which is skipped.
                        unsafe { ptr::copy_nonoverlapping(from, to, frames) };
                    }
                    // SAFETY: the output channel holds `frames` writable samples for the call, and nothing else
                    // refers to it while the slice lives.
                    *samples = unsafe { slice::from_raw_parts_mut(to, frames) };
                    channels += 1;
                }
                // The output channels without an input hold whatever the host left in them: they are silence.
                silence(output, channels, frames);
                output.silenceFlags = 0;
                channels
            };
            // SAFETY: the host passes a valid process context for the call, or null.
            let context = unsafe { data.processContext.as_ref() };
            let (transport, mode) = (transport(context), process_mode(data.processMode));
            if P::MIDI_INPUT || P::MIDI_OUTPUT || apart || !shape.output {
                self.audio.process_frames(
                    frames,
                    &mut buffers[..channels],
                    parameters,
                    transport,
                    mode,
                );
            } else {
                // An effect whose channels hold its input processes as many frames as they hold.
                self.audio
                    .process(&mut buffers[..channels], parameters, transport, mode);
            }
            self.send_events(data);
            kResultOk
        })
    }

    unsafe fn getTailSamples(&self) -> u32 {
        panics::caught(0, || match self.shared.instance.tail() {
            Tail::None => 0,
            Tail::Samples(samples) => samples,
            Tail::Infinite => kInfiniteTail,
        })
    }
}

impl<P: Vst3Plugin> IProcessContextRequirementsTrait for Component<P> {
    unsafe fn getProcessContextRequirements(&self) -> u32 {
        panics::caught(0, || {
            enums::as_u32(
                kNeedTransportState
                    | kNeedFrameRate
                    | kNeedTempo
                    | kNeedProjectTimeMusic
                    | kNeedBarPositionMusic
                    | kNeedTimeSignature
                    | kNeedCycleMusic,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use vst3::Steinberg::Vst::IComponentTrait;

    use super::*;
    use crate::stream::tests::Kinds;

    /// Each speaker of plugframe's layouts as a VST3 speaker bit.
    const SPEAKER_BITS: [(vst3::Steinberg::Vst::Speaker, plugframe::Speaker); 17] = {
        use plugframe::Speaker::*;
        use vst3::Steinberg::Vst::*;
        [
            (kSpeakerM, Mono),
            (kSpeakerL, Left),
            (kSpeakerR, Right),
            (kSpeakerC, Center),
            (kSpeakerLfe, Lfe),
            (kSpeakerLs, SurroundLeft),
            (kSpeakerRs, SurroundRight),
            (kSpeakerSl, SideLeft),
            (kSpeakerSr, SideRight),
            (kSpeakerTfl, TopFrontLeft),
            (kSpeakerTfr, TopFrontRight),
            (kSpeakerTsl, TopMiddleLeft),
            (kSpeakerTsr, TopMiddleRight),
            (kSpeakerTrl, TopRearLeft),
            (kSpeakerTrr, TopRearRight),
            (kSpeakerLw, WideLeft),
            (kSpeakerRw, WideRight),
        ]
    };

    #[test]
    fn each_layout_s_arrangement_has_its_speakers_in_plugframe_s_order() {
        for (layout, arrangement) in ARRANGEMENTS {
            // A bus's channels are its arrangement's speakers, by bit from the lowest.
            let channels: Vec<_> = (0..u64::BITS)
                .map(|bit| 1u64 << bit)
                .filter(|bit| arrangement & bit != 0)
                .map(|bit| {
                    SPEAKER_BITS
                        .iter()
                        .find(|&&(each, _)| each == bit)
                        .map(|&(_, speaker)| speaker)
                })
                .collect();
            let speakers: Vec<_> = layout.speakers().iter().copied().map(Some).collect();
            assert_eq!(channels, speakers, "{layout:?}");
            assert_eq!(super::layout(arrangement), Some(layout));
            assert_eq!(super::arrangement(layout), Some(arrangement));
        }
    }

    #[test]
    fn a_call_that_counts_buses_but_gives_no_arrays_of_them_has_no_audio() {
        let component = Component::<Kinds>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 64,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
        // SAFETY: a plain call on a component that is set up.
        assert_eq!(unsafe { component.setActive(1) }, kResultOk);
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 64;
        data.numInputs = 1;
        data.numOutputs = 1;
        // SAFETY: the data lives for the call; its bus arrays are null, which the call is to take as no audio.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
    }

    #[test]
    fn output_channels_without_an_input_are_silence() {
        let component = Component::<Kinds>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 8,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
        // SAFETY: a plain call on a component that is set up.
        assert_eq!(unsafe { component.setActive(1) }, kResultOk);
        let mut input = [0.5f32; 8];
        let mut left = [9.0f32; 8];
        let mut right = [9.0f32; 8];
        let mut inputs = [input.as_mut_ptr()];
        let mut outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
        // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
        let mut input_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        input_bus.numChannels = 1;
        input_bus.__field0.channelBuffers32 = inputs.as_mut_ptr();
        // SAFETY: as above.
        let mut output_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        output_bus.numChannels = 2;
        output_bus.__field0.channelBuffers32 = outputs.as_mut_ptr();
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 8;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut input_bus;
        data.outputs = &mut output_bus;
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!(left, [0.5; 8], "the input passes");
        assert_eq!(right, [0.0; 8]);
        // A host that turned the main input off.
        right.fill(9.0);
        data.numInputs = 0;
        // SAFETY: as above.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!((left, right), ([0.0; 8], [0.0; 8]));
    }
}
