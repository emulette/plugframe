//! The plugin class as the host's audio processor: its buses, its processing set-up, latency and tail, and each process
//! call, which takes the host's events and parameter changes, each at its frame, processes the audio in place, the
//! key input's and the auxiliary inputs' audio and an input of another layout than the output's held first where there
//! is one, writes the auxiliary outputs the host turned on, marks the silent output channels, and gives the host the
//! events the plugin sent.

use std::convert;
use std::ptr;
use std::slice;
use std::sync::atomic::Ordering;
use std::sync::{PoisonError, TryLockError};

use plugframe::wrapper::{
    self, AuxPointers, HostBuffers, MAX_CHANNELS, OnStack, Outcome, Processing, Shape,
};
use plugframe::{
    Buses, Chord, FrameRate, Layout, ProcessMode, Speaker, TimeSignature, Timecode, Transport,
    panics,
};
use vst3::ComRef;
use vst3::Steinberg::Vst::FrameRate_::FrameRateFlags_::{kDropRate, kPullDownRate};
use vst3::Steinberg::Vst::IProcessContextRequirements_::Flags_::{
    kNeedBarPositionMusic, kNeedChord, kNeedContinousTimeSamples, kNeedCycleMusic, kNeedFrameRate,
    kNeedProjectTimeMusic, kNeedSystemTime, kNeedTempo, kNeedTimeSignature, kNeedTransportState,
};
use vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::{
    kBarPositionValid, kChordValid, kContTimeValid, kCycleActive, kCycleValid, kPlaying,
    kProjectTimeMusicValid, kRecording, kSmpteValid, kSystemTimeValid, kTempoValid, kTimeSigValid,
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
use crate::component::{Component, Followed};
use crate::enums;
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
    Some(Timecode::new(
        FrameRate::new(frames)
            .with_pulled_down(context.frameRate.flags & enums::as_u32(kPullDownRate) != 0)
            .with_drop_frame(context.frameRate.flags & enums::as_u32(kDropRate) != 0),
        start,
    ))
}

/// The process context's chord. VST3 leaves its key note out of the mask, as it is always there, and the lowest bit is
/// the minor second above it.
fn chord(context: &ProcessContext) -> Chord {
    let above = context.chord.chordMask.cast_unsigned();
    Chord::new(
        context.chord.keyNote,
        context.chord.rootNote,
        above << 1 | 1,
    )
}

/// What the process context says of the transport.
fn transport(context: Option<&ProcessContext>) -> Transport {
    let Some(context) = context else {
        return Transport::default();
    };
    let state = context.state;
    let on = |flag| state & enums::as_u32(flag) != 0;
    Transport::new()
        .with_playing(on(kPlaying))
        .with_recording(on(kRecording))
        .with_looping(on(kCycleActive))
        .with_position(Some(context.projectTimeSamples))
        .with_tempo(on(kTempoValid).then_some(context.tempo))
        .with_beats(on(kProjectTimeMusicValid).then_some(context.projectTimeMusic))
        .with_bar_start(on(kBarPositionValid).then_some(context.barPositionMusic))
        .with_time_signature(
            (on(kTimeSigValid) && context.timeSigNumerator > 0 && context.timeSigDenominator > 0)
                .then_some(TimeSignature::new(
                    context.timeSigNumerator as u32,
                    context.timeSigDenominator as u32,
                )),
        )
        .with_loop_range(
            (on(kCycleActive) && on(kCycleValid))
                .then_some((context.cycleStartMusic, context.cycleEndMusic)),
        )
        .with_timecode(timecode(context))
        .with_steady_position(on(kContTimeValid).then_some(context.continousTimeSamples))
        .with_system_time(on(kSystemTimeValid).then_some(context.systemTime))
        .with_chord(on(kChordValid).then(|| chord(context)))
}

impl<P: Vst3Plugin> Component<P> {
    /// Puts the pointers to the key input's channels of the process call `data` in `key`: none while its bus is off or
    /// holds no channels.
    ///
    /// # Safety
    ///
    /// `data` is the host's process data of the call under way, its bus array holding `numInputs` buses, each valid
    /// as `channels` asks.
    unsafe fn key_channels(&self, data: &ProcessData, key: &mut Pointers<*const f32>) {
        let index = Self::key_bus();
        if !P::SIDECHAIN
            || !self.key.active.load(Ordering::Relaxed)
            || data.numInputs <= index
            || data.inputs.is_null()
        {
            return;
        }
        // SAFETY: the host passes `numInputs` buses, more than the key's index as checked above, in an array checked
        // not null.
        let bus = unsafe { &*data.inputs.add(index as usize) };
        // SAFETY: the caller passes valid buses.
        let channels =
            unsafe { channels(bus, self.arrangements.get(input_dir(), index), given(bus)) };
        for channel in channels {
            key.push(channel.cast_const());
        }
    }

    /// Puts the pointers to the channels of each auxiliary bus of `dir` of the process call `data`, as `cast` gives
    /// them, in `pointers`, by its index among the plugin's: none for a bus the host has off, gives no buffers for, or
    /// gives fewer channels than its layout's.
    ///
    /// # Safety
    ///
    /// `data` is the host's process data of the call under way, its bus arrays holding `numInputs` and `numOutputs`
    /// buses, each valid as `channels` asks.
    unsafe fn aux_channels<T>(
        &self,
        data: &ProcessData,
        dir: BusDirection,
        pointers: &mut AuxPointers<T>,
        cast: fn(*mut f32) -> T,
    ) {
        let input = dir == BusDirections_::kInput as BusDirection;
        let (count, buses, active) = if input {
            (data.numInputs, data.inputs, &self.aux.inputs)
        } else {
            (data.numOutputs, data.outputs, &self.aux.outputs)
        };
        let first = Self::first_aux(dir);
        for (aux, bus) in Self::aux_buses(dir).iter().enumerate() {
            let index = first + aux as i32;
            let layout = bus.layout().channels();
            if !active[aux].load(Ordering::Relaxed) || count <= index || buses.is_null() {
                pointers.push(layout, []);
                continue;
            }
            // SAFETY: the host passes `count` buses, more than the bus's index as checked above, in an array checked
            // not null, each valid as the caller passes them.
            let bus = unsafe { &*buses.add(index as usize) };
            // SAFETY: as above.
            let given = unsafe { channels(bus, self.arrangements.get(dir, index), given(bus)) };
            pointers.push(layout, given.map(cast));
        }
    }

    /// Fills the auxiliary output buses of the process call `data` with `frames` of silence, but the channels the
    /// processor wrote, by the bus's index among the plugin's, which `written` are: what the host left in the others is
    /// not heard. Each bus's silent channels are marked, as `silence` does.
    ///
    /// # Safety
    ///
    /// `data` is the host's process data of the call under way, its output bus array holding `numOutputs` buses, each
    /// valid as `silence` asks for `frames`.
    unsafe fn silence_aux(data: &mut ProcessData, frames: usize, written: &[&[*mut f32]]) {
        let first = Self::first_aux(BusDirections_::kOutput as BusDirection);
        if data.outputs.is_null() {
            return;
        }
        for index in first..data.numOutputs {
            // SAFETY: the host passes `numOutputs` buses, more than the bus's index, in an array checked not null.
            let bus = unsafe { &mut *data.outputs.add(index as usize) };
            let count = written
                .get((index - first) as usize)
                .map_or(0, |channels| channels.len());
            // SAFETY: the caller passes valid buses of `frames` samples.
            unsafe { silence(bus, count, frames) };
        }
    }

    /// Gives the processor the host's events of the process call `data`, its controllers' parameter changes among
    /// them; how many it took. None for a plugin that takes no notes and MIDI, while the host has its event input bus
    /// off, and while another thread processes. Allocates nothing.
    ///
    /// # Safety
    ///
    /// `data` is the host's process data of the call under way: its parameter changes and events are valid for the
    /// call, or null.
    unsafe fn take_events(&self, data: &ProcessData) -> usize {
        if !P::MIDI_INPUT || !self.event_buses.input.load(Ordering::Relaxed) {
            return 0;
        }
        let mut incoming = match self.incoming.try_lock() {
            Ok(incoming) => incoming,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return 0,
        };
        // SAFETY: the caller passes valid parameter changes and events for the call, or null.
        let (changes, events) = unsafe {
            (
                ComRef::from_raw(data.inputParameterChanges),
                ComRef::from_raw(data.inputEvents),
            )
        };
        incoming.take(changes, events, &self.controllers, |event| {
            self.shared.audio.push_event(event)
        })
    }

    /// Gives the host, in the process call `data`, the events the processor sent in it, for a plugin that sends notes
    /// and MIDI: none of an event output bus the host has off, none at all where it gives no list for them, and none
    /// while another thread turns processing on. Allocates nothing.
    ///
    /// # Safety
    ///
    /// `data` is the host's process data of the call under way: its output event list is valid for the call, or null.
    unsafe fn send_events(&self, data: &ProcessData) {
        if !P::MIDI_OUTPUT {
            return;
        }
        let mut outgoing = match self.outgoing.try_lock() {
            Ok(outgoing) => outgoing,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        // SAFETY: the caller passes a valid event list for the call, or null.
        let list = unsafe { ComRef::from_raw(data.outputEvents) };
        // The ends of the notes playing do not reach the host either way: a later note off is not theirs.
        let Some(list) = list else {
            outgoing.restart();
            return;
        };
        let on = &self.event_buses.outputs;
        for (output, on) in on.iter().enumerate() {
            if !on.load(Ordering::Relaxed) {
                outgoing.forget(output as u8);
            }
        }
        // The bytes of system exclusive data the host is given stay where they are, in the processor's output, until
        // the next process call: the host reads them before it.
        self.shared
            .audio
            .output_events(|sent| outgoing.send(sent, on, list));
    }
}

/// The pointers to a bus's channels.
type Pointers<T> = OnStack<T, MAX_CHANNELS>;

/// The direction of the audio inputs.
fn input_dir() -> BusDirection {
    BusDirections_::kInput as BusDirection
}

/// The direction of the audio outputs.
fn output_dir() -> BusDirection {
    BusDirections_::kOutput as BusDirection
}

/// How many channels the host's bus `bus` gives buffers for, up to the first it gives none for, and no more than a
/// layout's.
///
/// # Safety
///
/// `bus` is a host's bus of 32-bit samples for the call under way: its channel array, unless null, holds `numChannels`
/// channel pointers.
unsafe fn given(bus: &AudioBusBuffers) -> usize {
    // SAFETY: processing is set up in 32-bit samples only, so the bus holds `channelBuffers32`.
    let buffers = unsafe { bus.__field0.channelBuffers32 };
    if buffers.is_null() {
        return 0;
    }
    let count = (bus.numChannels.max(0) as usize).min(MAX_CHANNELS);
    (0..count)
        // SAFETY: the caller passes a 32-bit bus holding `numChannels` channel pointers.
        .take_while(|&channel| !unsafe { *buffers.add(channel) }.is_null())
        .count()
}

/// The pointers to the first `count` channels of the host's bus `bus`, which took `arrangement`, null for one it gives no
/// buffer for: in plugframe's order where they are all of the layout's, and in the host's where they are fewer, so that
/// the channels left out are the bus's last in both.
///
/// # Safety
///
/// `bus` is a host's bus of 32-bit samples for the call under way: its channel array, unless null, holds `numChannels`
/// channel pointers, and is valid for as long as it is read from what this gives.
unsafe fn channels(
    bus: &AudioBusBuffers,
    arrangement: SpeakerArrangement,
    count: usize,
) -> impl Iterator<Item = *mut f32> {
    // SAFETY: processing is set up in 32-bit samples only, so the bus holds `channelBuffers32`.
    let buffers = unsafe { bus.__field0.channelBuffers32 };
    let held = if buffers.is_null() {
        0
    } else {
        bus.numChannels.max(0) as usize
    };
    let pair = CenterPair::of(arrangement).filter(|pair| pair.channels <= count);
    (0..count).map(move |channel| {
        let channel = pair.map_or(channel, |pair| pair.host_channel(channel));
        if channel >= held {
            return ptr::null_mut();
        }
        // SAFETY: the channel is below `held`, as many as the caller says the array, checked not null, holds.
        unsafe { *buffers.add(channel) }
    })
}

/// Fills the output channels of `bus` from `first` on with `frames` of silence, and marks each channel whose samples
/// are all 0 as silent, in place of the marks the host left: a host may leave out what follows a silent channel. A
/// channel past the marks' 64 has none.
///
/// # Safety
///
/// `bus` is a host's bus of 32-bit samples for the call under way: its channel array, unless null, holds `numChannels`
/// channel pointers, each null or to `frames` writable samples nothing else refers to during the call.
unsafe fn silence(bus: &mut AudioBusBuffers, first: usize, frames: usize) {
    bus.silenceFlags = 0;
    // SAFETY: processing is set up in 32-bit samples only, so the bus holds `channelBuffers32`.
    let buffers = unsafe { bus.__field0.channelBuffers32 };
    if buffers.is_null() {
        return;
    }
    for channel in 0..bus.numChannels.max(0) as usize {
        // SAFETY: the caller passes a 32-bit bus holding `numChannels` channel pointers, each to `frames` writable
        // samples.
        let samples = unsafe { *buffers.add(channel) };
        if samples.is_null() {
            continue;
        }
        // SAFETY: as above; nothing else refers to the channel during the call.
        let samples = unsafe { slice::from_raw_parts_mut(samples, frames) };
        if channel >= first {
            samples.fill(0.0);
        }
        if samples.iter().all(|&sample| sample == 0.0) {
            bus.silenceFlags |= 1u64.checked_shl(channel as u32).unwrap_or(0);
        }
    }
}

/// Each layout's arrangement: the arrangement whose speakers are the layout's. VST3 orders a bus's channels by speaker
/// bit, which is plugframe's order, the ambisonic components' bits rising in ACN order; from the fifth order on, whose
/// components have no bits of their own, an arrangement is as many bits from the lowest on. 5.1.2's and 5.0.2's top
/// speakers are the top side ones (`k51_2_TS`, `k50_2_TS`); those of `k51_2` and `k50_2` are top front.
const ARRANGEMENTS: [(Layout, SpeakerArrangement); 34] = [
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
    (Layout::Surround702, SpeakerArr::k70_2),
    (Layout::Surround716, SpeakerArr::k71_6),
    (Layout::Lcrs, SpeakerArr::k40Cine),
    (Layout::Surround60, SpeakerArr::k60Cine),
    (Layout::Surround61, SpeakerArr::k61Cine),
    (Layout::Surround70Sdds, SpeakerArr::k70Cine),
    (Layout::Surround71Sdds, SpeakerArr::k71Cine),
    (Layout::Surround502, SpeakerArr::k50_2_TS),
    (Layout::Surround504, SpeakerArr::k50_4),
    (Layout::Surround704, SpeakerArr::k70_4),
    (Layout::Surround706, SpeakerArr::k70_6),
    (Layout::Surround904, SpeakerArr::k90_4_W),
    (Layout::Surround914, SpeakerArr::k91_4_W),
    (Layout::Surround906, SpeakerArr::k90_6_W),
    (Layout::Ambisonics1, SpeakerArr::kAmbi1stOrderACN),
    (Layout::Ambisonics2, SpeakerArr::kAmbi2cdOrderACN),
    (Layout::Ambisonics3, SpeakerArr::kAmbi3rdOrderACN),
    (Layout::Ambisonics4, SpeakerArr::kAmbi4thOrderACN),
    (Layout::Ambisonics5, SpeakerArr::kAmbi5thOrderACN),
    (Layout::Ambisonics6, SpeakerArr::kAmbi6thOrderACN),
    (Layout::Ambisonics7, SpeakerArr::kAmbi7thOrderACN),
];

/// The ITU arrangements of the layouts with wides: left and right of centre in the wides' place, which some hosts give
/// for what their users call 9.1.4 and 9.1.6.
const ITU_ARRANGEMENTS: [(Layout, SpeakerArrangement); 4] = [
    (Layout::Surround904, SpeakerArr::k90_4),
    (Layout::Surround914, SpeakerArr::k91_4),
    (Layout::Surround906, SpeakerArr::k90_6),
    (Layout::Surround916, SpeakerArr::k91_6),
];

/// The pair left and right of centre in an ITU arrangement's channels, by speaker bit: after the surrounds and before
/// the sides, where plugframe has the wides, which it stands for, last.
#[derive(Clone, Copy)]
struct CenterPair {
    /// The channel of the pair's left.
    first: usize,
    /// The arrangement's channels.
    channels: usize,
}

impl CenterPair {
    /// The pair in `arrangement`; `None` for an arrangement whose channels are in plugframe's order.
    fn of(arrangement: SpeakerArrangement) -> Option<Self> {
        let &(layout, _) = ITU_ARRANGEMENTS
            .iter()
            .find(|&&(_, each)| each == arrangement)?;
        Some(Self {
            first: layout.index(Speaker::SideLeft)?,
            channels: layout.channels(),
        })
    }

    /// The host's channel that is plugframe's `channel`, one past the arrangement's its own.
    fn host_channel(self, channel: usize) -> usize {
        let wides = self.channels - 2;
        if (self.first..wides).contains(&channel) {
            channel + 2
        } else if (wides..self.channels).contains(&channel) {
            channel - wides + self.first
        } else {
            channel
        }
    }
}

/// The layout of `arrangement`; `None` for one that is no layout's.
fn layout(arrangement: SpeakerArrangement) -> Option<Layout> {
    ARRANGEMENTS
        .iter()
        .chain(&ITU_ARRANGEMENTS)
        .find(|&&(_, each)| each == arrangement)
        .map(|&(layout, _)| layout)
}

/// The arrangement of `layout`, until the host gives a bus another of the same; `None` for a layout VST3 has none for.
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

impl<P: Vst3Plugin> Component<P> {
    /// The arrangement of the bus `index` of `dir`, of `layout`: the host's own, where the bus still has its layout.
    /// `None` for a layout VST3 has none for.
    fn arrangement_of(
        &self,
        dir: BusDirection,
        index: i32,
        layout: Layout,
    ) -> Option<SpeakerArrangement> {
        let given = self.arrangements.get(dir, index);
        if self::layout(given) == Some(layout) {
            Some(given)
        } else {
            arrangement(layout)
        }
    }

    /// Has the key's bus take `key`; whether it does.
    fn take_key(&self, key: SpeakerArrangement) -> bool {
        let taken = layout(key).is_some_and(|key| self.shared.instance.set_key(key));
        if taken {
            self.arrangements.set(input_dir(), Self::key_bus(), key);
        }
        taken
    }

    /// Brings the key's bus along as the main bus takes the arrangement `main`: to it as it becomes surround, and as it
    /// becomes mono or stereo again back to what the key had before. A host that arranges the main buses alone leaves
    /// the key to the plugin, and one that gives the key's as it read it before says nothing of it either. `given` is
    /// the key's arrangement the host gives with the main's: one of another layout than the key has, which the plugin
    /// takes, is the host's own choice and stays. Whether the key is brought along, with whether that leaves it as the
    /// host has it; `None` where it is not.
    fn follow_main(
        &self,
        main: SpeakerArrangement,
        given: Option<SpeakerArrangement>,
    ) -> Option<bool> {
        let main_layout = layout(main)?;
        let instance = &self.shared.instance;
        let had = instance.prepared().bus.key.unwrap_or(Layout::Stereo);
        let held = self.arrangement_of(input_dir(), Self::key_bus(), had)?;
        let chosen = given
            .and_then(layout)
            .is_some_and(|key| key != had && instance.takes_key(key));
        let surround = |layout| !matches!(layout, Layout::Mono | Layout::Stereo);
        let mut followed = self
            .key
            .followed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let to = if surround(main_layout) {
            if followed
                .as_ref()
                .is_some_and(|last| last.main == main_layout)
            {
                return None;
            }
            let before = followed.take().map_or(held, |last| last.before);
            *followed = Some(Followed {
                main: main_layout,
                before,
            });
            main
        } else {
            let last = followed.take()?;
            if !surround(had) {
                return None;
            }
            last.before
        };
        let kept = given.unwrap_or(held);
        // The host's own arrangement, where it gives another of the layout.
        let to = if layout(kept) == layout(to) { kept } else { to };
        (!chosen && self.take_key(to)).then_some(to == kept)
    }
}

impl<P: Vst3Plugin> IAudioProcessorTrait for Component<P> {
    /// Takes each bus's arrangement it supports, as the VST3 interface asks of a plugin that cannot take them all: the
    /// main buses', one of the plugin's pairs of layouts (the same in and out for a plugin that lists its `LAYOUTS`
    /// alone, no input for an instrument, and no audio bus at all for a MIDI effect), the key's, mono, stereo or one of
    /// the plugin's layouts, and each auxiliary bus's own layout alone. Only when it takes every one is the answer
    /// `kResultTrue`; otherwise the host reads back what the buses are.
    ///
    /// A main input and output of one layout take one arrangement of it, the input's: they are processed in place, where
    /// a buffer is the same channel on both sides.
    ///
    /// The key follows the main bus, the input where there is one: it takes a surround main's arrangement as the main
    /// bus becomes surround, and what it had before as the main bus becomes mono or stereo again, unless the host gives
    /// the key another layout with it. The answer is then `kResultFalse`, for the host to read the key's, and a key the
    /// host gives after that is taken as it is.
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
            let main_outs = i32::from(shape.output);
            let (input_dir, output_dir) = (input_dir(), output_dir());
            let all_ins = Self::first_aux(input_dir) + P::AUX_INPUTS.len() as i32;
            let all_outs = Self::first_aux(output_dir) + P::AUX_OUTPUTS.len() as i32;
            if !(main_ins..=all_ins).contains(&num_ins)
                || !(main_outs..=all_outs).contains(&num_outs)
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
            let taken = buses(input, output).filter(|&buses| instance.set_buses(buses));
            let main = taken.is_some_and(|buses| {
                let one = input.filter(|_| buses.input() == buses.output());
                if let Some(input) = input {
                    self.arrangements.set(input_dir, 0, input);
                }
                if let Some(output) = output {
                    self.arrangements.set(output_dir, 0, one.unwrap_or(output));
                }
                one.is_none() || one == output
            });
            // SAFETY: as above, the bus after the main input's, the key's.
            let given = (P::SIDECHAIN && num_ins > main_ins)
                .then(|| unsafe { *inputs.add(main_ins as usize) });
            let key = input
                .or(output)
                .filter(|_| P::SIDECHAIN && taken.is_some())
                .and_then(|main| self.follow_main(main, given))
                .or_else(|| given.map(|key| self.take_key(key)));
            // Each auxiliary bus takes its own layout alone.
            let own = |arrangements: *mut SpeakerArrangement, count: i32, dir: BusDirection| {
                (Self::first_aux(dir)..count).fold(true, |all, index| {
                    // SAFETY: as above, one of the buses the host passes.
                    let given = unsafe { *arrangements.add(index as usize) };
                    let taken = Self::aux_bus(MediaTypes_::kAudio as MediaType, dir, index)
                        .is_some_and(|(_, bus)| layout(given) == Some(bus.layout()));
                    if taken {
                        self.arrangements.set(dir, index, given);
                    }
                    all && taken
                })
            };
            let aux = own(inputs, num_ins, input_dir) & own(outputs, num_outs, output_dir);
            if main && key != Some(false) && aux {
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
            let aux = Self::aux_bus(audio, dir, index);
            if !(Self::is_main_bus(audio, dir, index) || key || aux.is_some()) || arr.is_null() {
                return kInvalidArgument;
            }
            let bus = self.shared.instance.prepared().bus;
            let layout = if let Some((_, aux)) = aux {
                Some(aux.layout())
            } else if key {
                Some(bus.key.unwrap_or(Layout::Stereo))
            } else if dir == BusDirections_::kInput as BusDirection {
                bus.buses.input()
            } else {
                bus.buses.output()
            };
            let Some(arrangement) =
                layout.and_then(|layout| self.arrangement_of(dir, index, layout))
            else {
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
            self.shared
                .instance
                .set_offline_edit(self.shared.offline_io.load(Ordering::Relaxed));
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
                self.shared.processing.stop();
                self.shared.audio.reset();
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
            // A processor made for a new latency takes over between calls; the notes the host gave ids and its
            // controllers' values end with the processor they played in, as when processing starts.
            if self.shared.audio.take_handed_over() {
                self.restart_incoming_now();
            }
            // SAFETY: the host passes a valid process context for the call, or null.
            let transport = transport(unsafe { data.processContext.as_ref() });
            let parameters = &self.shared.instance.parameters;
            let frames = data.numSamples.max(0) as usize;
            let mode = process_mode(data.processMode);
            // Noted before the block's changes are taken, which the controller's values would take effect ahead of. A
            // host that does not process hands over its changes in calls without frames, which are no processing.
            if frames > 0 {
                self.shared
                    .processing
                    .block(self.shared.processing.now(), mode);
            }
            // SAFETY: the host passes valid parameter changes for the call, or null.
            let changes = unsafe { ComRef::from_raw(data.inputParameterChanges) };
            let shape = Shape::of::<P>();
            let apart = self.apart.load(Ordering::Relaxed);
            let inputs_given = data.numInputs >= 1 && !data.inputs.is_null();
            let outputs_given = data.numOutputs >= 1 && !data.outputs.is_null();
            // A block of audio needs the output, where the plugin has one, and not the main input: a host that turned it
            // off may leave it out or give no buffers for it, and the processor goes on with silence, for its tail. A
            // call that counts buses but gives no array of them has no audio.
            let audio = !shape.output || outputs_given;
            // The host's events reach the processor before its parameter changes are taken, which the controllers'
            // are among, and the call processes them whether or not it has audio.
            // SAFETY: the host passes valid process data for the call.
            let taken = unsafe { self.take_events(data) };
            // Hosts send parameter changes in calls without audio too: those take effect at once.
            if (frames == 0 || !audio) && taken == 0 {
                parameters::take_changes(changes, parameters, |index, _, value| {
                    wrapper::set_by_host(parameters, index, value);
                });
                return kResultOk;
            }
            parameters::take_changes(changes, parameters, |index, frame, value| {
                self.shared.audio.change_at(parameters, index, frame, value);
            });
            let mut key = Pointers::new();
            // SAFETY: the host passes valid process data for the call.
            unsafe { self.key_channels(data, &mut key) };
            let (mut aux_inputs, mut aux_outputs) = (AuxPointers::new(), AuxPointers::new());
            if frames > 0 && audio {
                let dirs = (input_dir(), output_dir());
                // SAFETY: the host passes valid process data for the call.
                unsafe {
                    self.aux_channels(data, dirs.0, &mut aux_inputs, <*mut f32>::cast_const);
                    self.aux_channels(data, dirs.1, &mut aux_outputs, convert::identity);
                }
            }
            let (mut inputs, mut outputs) = (Pointers::new(), Pointers::new());
            // A call of no frames has no audio, and its buses may hold no buffers: none of them is read or written. A
            // call without the audio a block needs processes the processor's events in a block without channels.
            if frames > 0 && audio && shape.output {
                // SAFETY: the host passes `numInputs` valid buses, at least one, in an array checked not null.
                let input = (shape.input && inputs_given).then(|| unsafe { &*data.inputs });
                // SAFETY: the host passes `numOutputs` valid buses, at least one, in an array checked not null: `audio`
                // says so for a plugin with an output.
                let output = unsafe { &*data.outputs };
                // SAFETY: the host passes valid buses.
                let mut counts = unsafe { (input.map_or(0, |input| given(input)), given(output)) };
                if !apart {
                    // An input channel for each of the output's, null where the host gives none, which starts silent.
                    counts.0 = counts.1;
                }
                // The bus's `silenceFlags` are not read: a host may leave them out or set them wrong, and the samples are
                // there in any case.
                if let Some(input) = input {
                    let arrangement = self.arrangements.get(input_dir(), 0);
                    // SAFETY: the host passes a valid bus.
                    for channel in unsafe { channels(input, arrangement, counts.0) } {
                        inputs.push(channel.cast_const());
                    }
                }
                let arrangement = self.arrangements.get(output_dir(), 0);
                // SAFETY: as above.
                for channel in unsafe { channels(output, arrangement, counts.1) } {
                    outputs.push(channel);
                }
            }
            // An effect whose channels hold its input processes as many frames as they hold.
            let plain = !(P::MIDI_INPUT || P::MIDI_OUTPUT || apart || !shape.output);
            let block = if plain && outputs.is_empty() {
                0
            } else {
                frames
            };
            // A block of no frames writes no auxiliary output.
            if block == 0 {
                aux_outputs = AuxPointers::new();
            }
            let aux_outputs = aux_outputs.buses();
            let buffers = HostBuffers {
                inputs: &inputs,
                outputs: &outputs,
                key: &key,
                aux_inputs: &aux_inputs.buses(),
                aux_outputs: &aux_outputs,
                apart,
            };
            // SAFETY: each buffer the host gives holds the call's `frames` samples, the outputs' writable; an output,
            // auxiliary or main, overlaps no other and no input but its own, as the same buffer, and the key's
            // channels, the auxiliary inputs' and an input apart overlap an output only as the same buffer.
            let outcome = unsafe {
                self.shared
                    .audio
                    .process_host(block, buffers, parameters, transport, mode)
            };
            if P::GAIN_REDUCTION_METER && block > 0 && outcome != Outcome::NotProcessed {
                self.reduction.add(self.shared.audio.gain_reduction());
            }
            // The output channels the processor did not write hold whatever the host left in them: they are silence.
            if frames > 0 && outputs_given {
                // SAFETY: the host passes `numOutputs` valid buses of `frames` samples, at least one, in an array
                // checked not null.
                unsafe {
                    let output = &mut *data.outputs;
                    silence(output, outputs.len(), frames);
                    Self::silence_aux(data, frames, &aux_outputs);
                }
            }
            // SAFETY: the host passes valid parameter changes for the call, or null.
            let given = unsafe { ComRef::from_raw(data.outputParameterChanges) };
            parameters::give_shown(given, parameters, &self.shared.instance.shown);
            // SAFETY: the host passes valid process data for the call.
            unsafe { self.send_events(data) };
            if outcome == Outcome::Failed {
                kResultFalse
            } else {
                kResultOk
            }
        })
    }

    unsafe fn getTailSamples(&self) -> u32 {
        panics::caught(0, || {
            wrapper::tail_samples(self.shared.instance.tail()).unwrap_or(kInfiniteTail)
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
                    | kNeedCycleMusic
                    | kNeedSystemTime
                    | kNeedContinousTimeSamples
                    | kNeedChord,
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use vst3::Steinberg::Vst::{IComponentTrait, IoModes_};

    use std::sync::atomic::AtomicBool;

    use plugframe::{Parameter, Parameters, Plugin, PluginError, Setup};

    use super::*;
    use crate::stream::tests::{Kinds, Passing};

    /// Each speaker of plugframe's layouts as a VST3 speaker bit.
    const SPEAKER_BITS: [(vst3::Steinberg::Vst::Speaker, plugframe::Speaker); 45] = {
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
            (kSpeakerLc, LeftCenter),
            (kSpeakerRc, RightCenter),
            (kSpeakerCs, SurroundCenter),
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
            (kSpeakerACN0, Acn0),
            (kSpeakerACN1, Acn1),
            (kSpeakerACN2, Acn2),
            (kSpeakerACN3, Acn3),
            (kSpeakerACN4, Acn4),
            (kSpeakerACN5, Acn5),
            (kSpeakerACN6, Acn6),
            (kSpeakerACN7, Acn7),
            (kSpeakerACN8, Acn8),
            (kSpeakerACN9, Acn9),
            (kSpeakerACN10, Acn10),
            (kSpeakerACN11, Acn11),
            (kSpeakerACN12, Acn12),
            (kSpeakerACN13, Acn13),
            (kSpeakerACN14, Acn14),
            (kSpeakerACN15, Acn15),
            (kSpeakerACN16, Acn16),
            (kSpeakerACN17, Acn17),
            (kSpeakerACN18, Acn18),
            (kSpeakerACN19, Acn19),
            (kSpeakerACN20, Acn20),
            (kSpeakerACN21, Acn21),
            (kSpeakerACN22, Acn22),
            (kSpeakerACN23, Acn23),
            (kSpeakerACN24, Acn24),
        ]
    };

    #[test]
    fn each_layout_s_arrangement_has_its_speakers_in_plugframe_s_order() {
        for (layout, arrangement) in ARRANGEMENTS {
            let components = matches!(
                layout,
                Layout::Ambisonics5 | Layout::Ambisonics6 | Layout::Ambisonics7
            );
            // A bus's channels are its arrangement's speakers, by bit from the lowest.
            let channels: Vec<_> = (0..u64::BITS)
                .map(|bit| 1u64 << bit)
                .filter(|bit| arrangement & bit != 0)
                .map(|bit| {
                    if components {
                        let component = bit.trailing_zeros() as usize;
                        return Layout::Ambisonics7.speakers().get(component).copied();
                    }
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
    fn the_transport_has_of_the_optional_fields_those_the_host_marks_valid() {
        // SAFETY: ProcessContext is plain C data, all of it zero.
        let mut context: ProcessContext = unsafe { std::mem::zeroed() };
        context.projectTimeSamples = 100;
        context.continousTimeSamples = 900;
        context.systemTime = 7_000;
        // A minor seventh over its third, with a bit past the twelve.
        context.chord.keyNote = 9;
        context.chord.rootNote = 0;
        context.chord.chordMask = 0x1244;
        let unsaid = Transport::new().with_position(Some(100));
        assert_eq!(transport(Some(&context)), unsaid);
        for (flag, said) in [
            (kContTimeValid, unsaid.with_steady_position(Some(900))),
            (kSystemTimeValid, unsaid.with_system_time(Some(7_000))),
            (
                kChordValid,
                unsaid.with_chord(Some(Chord::new(9, 0, 0x489))),
            ),
        ] {
            context.state = enums::as_u32(flag);
            assert_eq!(transport(Some(&context)), said);
        }
    }

    #[test]
    fn processing_set_up_after_the_offline_i_o_mode_is_an_offline_edit() {
        let set_up = |component: &Component<Kinds>| {
            let mut setup = ProcessSetup {
                processMode: enums::as_i32(ProcessModes_::kOffline),
                symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
                maxSamplesPerBlock: 64,
                sampleRate: 48_000.0,
            };
            // SAFETY: the setup lives for the call.
            assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
            let setup = component.shared.instance.prepared().setup();
            setup.map(|setup| setup.offline_edit)
        };
        // Cubase's Export sets processing up offline alone.
        let exported = Component::<Kinds>::new();
        assert_eq!(set_up(&exported), Some(false));
        // Its Direct Offline Processing sets the I/O mode first.
        let edited = Component::<Kinds>::new();
        // SAFETY: a plain call on a component.
        let mode = unsafe { edited.setIoMode(enums::as_i32(IoModes_::kOfflineProcessing)) };
        assert_eq!(mode, kResultOk);
        assert_eq!(set_up(&edited), Some(true));
        // SAFETY: a plain call on a component.
        let mode = unsafe { edited.setIoMode(enums::as_i32(IoModes_::kAdvanced)) };
        assert_eq!(mode, kResultOk);
        assert_eq!(
            set_up(&edited),
            Some(false),
            "the advanced mode is real time"
        );
    }

    /// Panics as it makes a processor while `PANICS` is set.
    struct PanicsOnce;

    static PANICS: AtomicBool = AtomicBool::new(false);

    impl Plugin for PanicsOnce {
        const NAME: &'static str = "Panics once";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        type Processor = Passing;

        fn new() -> Self {
            PanicsOnce
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            assert!(
                !PANICS.swap(false, Ordering::Relaxed),
                "the test plugin panics making a processor, as it was set to"
            );
            Ok(Passing)
        }
    }

    impl Vst3Plugin for PanicsOnce {
        const CLASS_ID: [u32; 4] = [9, 10, 11, 12];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn processing_turns_on_after_a_plugin_panicked_turning_it_on() {
        let component = Component::<PanicsOnce>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 64,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
        PANICS.store(true, Ordering::Relaxed);
        // SAFETY: a plain call on a component that is set up.
        assert_eq!(unsafe { component.setActive(1) }, kInternalError);
        // SAFETY: as above.
        assert_eq!(unsafe { component.setActive(1) }, kResultOk);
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
        // More channels than the host's marks of silence have bits.
        let mut outputs = [[9.0f32; 8]; 65];
        let mut inputs = [input.as_mut_ptr()];
        let mut pointers = outputs.each_mut().map(|channel| channel.as_mut_ptr());
        // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
        let mut input_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        input_bus.numChannels = 1;
        input_bus.__field0.channelBuffers32 = inputs.as_mut_ptr();
        // SAFETY: as above.
        let mut output_bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        output_bus.numChannels = 65;
        output_bus.silenceFlags = 1;
        output_bus.__field0.channelBuffers32 = pointers.as_mut_ptr();
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 8;
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut input_bus;
        data.outputs = &mut output_bus;
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!(outputs[0], [0.5; 8], "the input passes");
        assert!(outputs[1..].iter().flatten().all(|&sample| sample == 0.0));
        assert_eq!(output_bus.silenceFlags, !1, "a constant channel sounds");
        // An input silent but for its last sample.
        let late = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5];
        // SAFETY: the pointer is to the input's 8 samples.
        unsafe { inputs[0].cast::<[f32; 8]>().write(late) };
        // SAFETY: as above.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!(output_bus.silenceFlags, !1);
        // A host that turned the main input off.
        outputs[1].fill(9.0);
        data.numInputs = 0;
        // SAFETY: as above.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert!(outputs.iter().flatten().all(|&sample| sample == 0.0));
        assert_eq!(output_bus.silenceFlags, !0);
    }

    /// Stereo in and out. Each sample is the input's and half the one a block before.
    struct Ringing;

    struct Tail([[f32; 8]; 2]);

    impl plugframe::Processor for Tail {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            for (channel, last) in block.channels().iter_mut().zip(&mut self.0) {
                for (sample, last) in channel.iter_mut().zip(last) {
                    *sample += *last / 2.0;
                    *last = *sample;
                }
            }
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Ringing {
        const NAME: &'static str = "Ringing";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[Layout::Stereo];
        type Processor = Tail;

        fn new() -> Self {
            Ringing
        }

        fn processor(&self, _: &Setup, _: &Parameters) -> Result<Tail, PluginError> {
            Ok(Tail([[0.0; 8]; 2]))
        }
    }

    impl Vst3Plugin for Ringing {
        const CLASS_ID: [u32; 4] = [21, 22, 23, 24];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn a_tail_goes_on_where_the_host_turns_the_main_input_off() {
        let component = Component::<Ringing>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 8,
            sampleRate: 48_000.0,
        };
        // SAFETY: plain calls on a component, the setup living for its call.
        unsafe {
            assert_eq!(component.setupProcessing(&mut setup), kResultOk);
            assert_eq!(component.setActive(1), kResultOk);
        }
        // The first sample of each output channel of a block given `input`, whose channels are null where it has none;
        // no array of them where it is `None`, and no bus where `buses` is 0.
        let play = |buses: i32, input: Option<[Option<f32>; 2]>| {
            let mut samples = input
                .unwrap_or_default()
                .map(|level| level.map(|level| [level; 8]));
            let mut inputs = samples.each_mut().map(|channel| {
                channel
                    .as_mut()
                    .map_or(ptr::null_mut(), |channel| channel.as_mut_ptr())
            });
            let mut outputs = [[9.0f32; 8]; 2];
            let mut pointers = outputs.each_mut().map(|channel| channel.as_mut_ptr());
            // SAFETY: the buses and the data are plain C data, all of it null or zero.
            let (mut input_bus, mut output_bus, mut data): (
                AudioBusBuffers,
                AudioBusBuffers,
                ProcessData,
            ) = unsafe { std::mem::zeroed() };
            input_bus.numChannels = 2;
            if input.is_some() {
                input_bus.__field0.channelBuffers32 = inputs.as_mut_ptr();
            }
            output_bus.numChannels = 2;
            output_bus.__field0.channelBuffers32 = pointers.as_mut_ptr();
            data.numSamples = 8;
            (data.numInputs, data.numOutputs) = (buses, 1);
            (data.inputs, data.outputs) = (&mut input_bus, &mut output_bus);
            // SAFETY: the data, its buses and their channels live for the call.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            outputs.map(|channel| channel[0])
        };
        assert_eq!(play(1, Some([Some(0.5), Some(1.0)])), [0.5, 1.0]);
        assert_eq!(play(0, None), [0.25, 0.5], "no input bus");
        assert_eq!(play(1, None), [0.125, 0.25], "no array of channels");
        assert_eq!(
            play(1, Some([None, None])),
            [0.0625, 0.125],
            "null channels"
        );
        let one = play(1, Some([None, Some(1.0)]));
        assert_eq!(one, [0.03125, 1.0625], "one null channel");
    }

    /// Stereo in and out, with a mono auxiliary output, Low, which it leaves silent.
    struct Splitter;

    impl plugframe::Plugin for Splitter {
        const NAME: &'static str = "Splitter";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [plugframe::Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[Layout::Stereo];
        const AUX_OUTPUTS: &'static [plugframe::AuxBus] =
            &[plugframe::AuxBus::new("Low", Layout::Mono)];
        type Processor = crate::stream::tests::Passing;

        fn new() -> Self {
            Splitter
        }

        fn processor(
            &self,
            _setup: &plugframe::Setup,
            _parameters: &plugframe::Parameters,
        ) -> Result<Self::Processor, plugframe::PluginError> {
            Ok(crate::stream::tests::Passing)
        }
    }

    impl Vst3Plugin for Splitter {
        const CLASS_ID: [u32; 4] = [9, 10, 11, 12];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    #[test]
    fn an_auxiliary_output_is_a_bus_of_its_own_layout_and_silent_where_the_processor_leaves_it() {
        use vst3::Steinberg::Vst::{BusInfo, BusTypes_};
        let component = Component::<Splitter>::new();
        let (audio, output) = (
            enums::as_i32(MediaTypes_::kAudio),
            enums::as_i32(BusDirections_::kOutput),
        );
        // SAFETY: plain calls on a new component.
        assert_eq!(unsafe { component.getBusCount(audio, output) }, 2);
        // SAFETY: BusInfo is plain C data, all of it zero.
        let mut info: BusInfo = unsafe { std::mem::zeroed() };
        // SAFETY: the info lives for the call.
        let found = unsafe { component.getBusInfo(audio, output, 1, &mut info) };
        assert_eq!(found, kResultOk);
        assert_eq!(
            (info.busType, info.channelCount, info.flags),
            (enums::as_i32(BusTypes_::kAux), 1, 0),
            "an auxiliary bus, mono, off until the host turns it on"
        );
        let stereo = SpeakerArr::kStereo;
        let mut inputs = [stereo];
        let mut taken = [stereo, SpeakerArr::kMono];
        let mut refused = [stereo, stereo];
        // SAFETY: the arrangements live for each call.
        unsafe {
            assert_eq!(
                component.setBusArrangements(inputs.as_mut_ptr(), 1, refused.as_mut_ptr(), 2),
                kResultFalse,
                "the auxiliary output takes its layout alone"
            );
            assert_eq!(
                component.setBusArrangements(inputs.as_mut_ptr(), 1, taken.as_mut_ptr(), 2),
                kResultTrue
            );
        }
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 8,
            sampleRate: 48_000.0,
        };
        // SAFETY: plain calls on a component, the setup living for its call.
        unsafe {
            assert_eq!(component.activateBus(audio, output, 1, 1), kResultOk);
            assert_eq!(component.setupProcessing(&mut setup), kResultOk);
            assert_eq!(component.setActive(1), kResultOk);
        }
        let (mut left, mut right) = ([0.5f32; 8], [0.25f32; 8]);
        // A host that gives the mono bus a second channel too: neither keeps what the host left in it.
        let (mut low, mut extra) = ([9.0f32; 8], [9.0f32; 8]);
        let mut main = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut aux = [low.as_mut_ptr(), extra.as_mut_ptr()];
        // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
        let mut buses: [AudioBusBuffers; 2] = unsafe { std::mem::zeroed() };
        buses[0].numChannels = 2;
        buses[0].silenceFlags = !0;
        buses[0].__field0.channelBuffers32 = main.as_mut_ptr();
        buses[1].numChannels = 2;
        buses[1].__field0.channelBuffers32 = aux.as_mut_ptr();
        // SAFETY: as above; the input bus is the main output's channels, in place.
        let mut input: AudioBusBuffers = unsafe { std::mem::zeroed() };
        input.numChannels = 2;
        input.__field0.channelBuffers32 = main.as_mut_ptr();
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = 8;
        data.numInputs = 1;
        data.numOutputs = 2;
        data.inputs = &mut input;
        data.outputs = buses.as_mut_ptr();
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!(
            (left, right),
            ([0.5; 8], [0.25; 8]),
            "the main output passes"
        );
        assert_eq!((low, extra), ([0.0; 8], [0.0; 8]));
        assert_eq!(buses.map(|bus| bus.silenceFlags), [0, 0b11]);
    }

    /// Takes the layouts with wides on every bus. It writes to each channel of the main output one more than its index
    /// where every input holds that there, or else -1, and the same to each channel of the auxiliary output.
    struct Wides;

    struct Indexing;

    impl plugframe::Processor for Indexing {
        fn process(&mut self, block: &mut plugframe::Block<'_, '_>) {
            let inputs = [block.key(), block.aux_input(0)];
            for (index, channel) in block.channels().iter_mut().enumerate() {
                let expected = index as f32 + 1.0;
                let held = channel[0] == expected
                    && inputs.iter().all(|input| {
                        input.is_some_and(|input| {
                            input
                                .get(index)
                                .is_none_or(|channel| channel[0] == expected)
                        })
                    });
                channel.fill(if held { expected } else { -1.0 });
            }
            for (index, channel) in block.aux_output(0).into_iter().flatten().enumerate() {
                channel.fill(index as f32 + 1.0);
            }
        }

        fn reset(&mut self) {}
    }

    impl Plugin for Wides {
        const NAME: &'static str = "Wides";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[
            Layout::Surround916,
            Layout::Surround904,
            Layout::Surround914,
            Layout::Surround906,
        ];
        const SIDECHAIN: bool = true;
        const AUX_INPUTS: &'static [plugframe::AuxBus] =
            &[plugframe::AuxBus::new("Return", Layout::Surround916)];
        const AUX_OUTPUTS: &'static [plugframe::AuxBus] =
            &[plugframe::AuxBus::new("Send", Layout::Surround914)];
        type Processor = Indexing;

        fn new() -> Self {
            Wides
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Indexing, PluginError> {
            Ok(Indexing)
        }
    }

    impl Vst3Plugin for Wides {
        const CLASS_ID: [u32; 4] = [13, 14, 15, 16];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// For each channel of a bus in `arrangement`, in the host's order, one more than plugframe's channel it is, left and
    /// right of centre standing for the wides.
    fn indices(arrangement: SpeakerArrangement) -> Vec<f32> {
        let layout = layout(arrangement).expect("the arrangement is a layout's");
        (0..u64::BITS)
            .map(|bit| 1u64 << bit)
            .filter(|bit| arrangement & bit != 0)
            .map(|bit| {
                let (_, speaker) = SPEAKER_BITS
                    .iter()
                    .find(|&&(each, _)| each == bit)
                    .expect("the bit is a speaker of plugframe's");
                let speaker = match speaker {
                    Speaker::LeftCenter => Speaker::WideLeft,
                    Speaker::RightCenter => Speaker::WideRight,
                    &speaker => speaker,
                };
                let index = layout.index(speaker);
                index.expect("the layout has the speaker") as f32 + 1.0
            })
            .collect()
    }

    /// The arrangements the host reads back of the main input, the key, the auxiliary input, the main output and the
    /// auxiliary output.
    fn arrangements(component: &Component<Wides>) -> [SpeakerArrangement; 5] {
        [
            (input_dir(), 0),
            (input_dir(), 1),
            (input_dir(), 2),
            (output_dir(), 0),
            (output_dir(), 1),
        ]
        .map(|(dir, index)| {
            let mut arrangement = 0;
            // SAFETY: the arrangement lives for the call.
            let status = unsafe { component.getBusArrangement(dir, index, &mut arrangement) };
            assert_eq!(status, kResultOk);
            arrangement
        })
    }

    #[test]
    fn a_layout_with_wides_is_taken_as_the_itu_arrangement_too_each_channel_at_its_place() {
        use SpeakerArr::{k90_4, k90_4_W, k90_6, k91_4, k91_4_W, k91_6, k91_6_W};
        let component = Component::<Wides>::new();
        let stereo = SpeakerArr::kStereo;
        assert_eq!(
            arrangements(&component),
            [k91_6_W, stereo, k91_6_W, k91_6_W, k91_4_W],
            "before the host sets any"
        );
        // The main buses', the key's, the auxiliary input's and the auxiliary output's.
        let cases = [
            [k91_6, k91_6, k91_6, k91_4],
            [k91_6_W, k91_6, k91_6_W, k91_4_W],
            [k90_4, k90_4_W, k91_6, k91_4],
            [k90_4_W, k90_4, k91_6, k91_4_W],
            [k91_4, k91_4, k91_6_W, k91_4],
            [k90_6, k90_6, k91_6, k91_4],
        ];
        for [main, key, aux_input, aux_output] in cases {
            let mut inputs = [main, key, aux_input];
            let mut outputs = [main, aux_output];
            let mut setup = ProcessSetup {
                processMode: enums::as_i32(ProcessModes_::kRealtime),
                symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
                maxSamplesPerBlock: 8,
                sampleRate: 48_000.0,
            };
            let audio = MediaTypes_::kAudio as MediaType;
            // SAFETY: plain calls on a component, the arrangements and the setup living for theirs.
            unsafe {
                assert_eq!(component.setActive(0), kResultOk);
                let (inputs, outputs) = (inputs.as_mut_ptr(), outputs.as_mut_ptr());
                assert_eq!(
                    component.setBusArrangements(inputs, 3, outputs, 2),
                    kResultTrue
                );
                for (dir, index) in [(input_dir(), 1), (input_dir(), 2), (output_dir(), 1)] {
                    assert_eq!(component.activateBus(audio, dir, index, 1), kResultOk);
                }
                assert_eq!(component.setupProcessing(&mut setup), kResultOk);
                assert_eq!(component.setActive(1), kResultOk);
            }
            assert_eq!(
                arrangements(&component),
                [main, key, aux_input, main, aux_output]
            );
            // Each bus's channels, the inputs' holding what the plugin expects of them; the main ones in place.
            let mut samples = [main, key, aux_input, aux_output].map(|arrangement| {
                let indices = indices(arrangement);
                indices.iter().map(|&index| [index; 8]).collect::<Vec<_>>()
            });
            samples[3].iter_mut().for_each(|channel| channel.fill(9.0));
            let mut pointers = samples.each_mut().map(|channels| {
                let channels = channels.iter_mut().map(|channel| channel.as_mut_ptr());
                channels.collect::<Vec<_>>()
            });
            let [main_bus, key_bus, aux_input_bus, aux_output_bus] =
                pointers.each_mut().map(|channels| {
                    // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
                    let mut bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
                    bus.numChannels = channels.len() as i32;
                    bus.__field0.channelBuffers32 = channels.as_mut_ptr();
                    bus
                });
            let mut input_buses = [main_bus, key_bus, aux_input_bus];
            let mut output_buses = [main_bus, aux_output_bus];
            output_buses[1].silenceFlags = !0;
            // SAFETY: ProcessData is plain C data, all of it null or zero.
            let mut data: ProcessData = unsafe { std::mem::zeroed() };
            data.numSamples = 8;
            data.numInputs = 3;
            data.numOutputs = 2;
            data.inputs = input_buses.as_mut_ptr();
            data.outputs = output_buses.as_mut_ptr();
            // SAFETY: the data, its buses and their channels live for the call.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            assert_eq!(output_buses[1].silenceFlags, 0, "the output written sounds");
            for (channels, arrangement) in [(&samples[0], main), (&samples[3], aux_output)] {
                let heard: Vec<_> = channels.iter().map(|channel| channel[7]).collect();
                assert_eq!(heard, indices(arrangement), "{main:#x} {arrangement:#x}");
            }
        }
    }

    /// An effect with a key, of the layouts a host tries on a track of 1, 2, 4 and 6 channels.
    struct Keyed;

    impl Plugin for Keyed {
        const NAME: &'static str = "Keyed";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &[];
        const LAYOUTS: &'static [Layout] = &[
            Layout::Stereo,
            Layout::Mono,
            Layout::Quad,
            Layout::Surround51,
        ];
        const SIDECHAIN: bool = true;
        type Processor = Passing;

        fn new() -> Self {
            Keyed
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Passing, PluginError> {
            Ok(Passing)
        }
    }

    impl Vst3Plugin for Keyed {
        const CLASS_ID: [u32; 4] = [17, 18, 19, 20];
        const SUBCATEGORIES: &'static str = "Fx";
    }

    /// The answer to the main buses' arrangement `main`, with the key's where the host gives one, and the main input's
    /// and the key's it reads back.
    fn arranged(
        component: &Component<Keyed>,
        main: SpeakerArrangement,
        key: Option<SpeakerArrangement>,
    ) -> (tresult, [SpeakerArrangement; 2]) {
        let (mut inputs, mut output) = ([main, key.unwrap_or_default()], main);
        let count = 1 + i32::from(key.is_some());
        let mut read = [0; 2];
        // SAFETY: the arrangements live for each call.
        let status = unsafe {
            let status = component.setBusArrangements(inputs.as_mut_ptr(), count, &mut output, 1);
            for (index, arrangement) in (0..).zip(&mut read) {
                let given = component.getBusArrangement(input_dir(), index, arrangement);
                assert_eq!(given, kResultOk);
            }
            status
        };
        (status, read)
    }

    #[test]
    fn the_key_follows_a_main_bus_that_becomes_surround_and_goes_back_with_it() {
        use SpeakerArr::{k51, kMono, kStereo};
        // A host that arranges the main buses alone, and one that gives the key's as it last read it.
        for gives_key in [false, true] {
            let component = Component::<Keyed>::new();
            let given = |key| gives_key.then_some(key);
            assert_eq!(
                arranged(&component, kStereo, given(kStereo)),
                (kResultTrue, [kStereo, kStereo])
            );
            assert_eq!(
                arranged(&component, k51, given(kStereo)),
                (kResultFalse, [k51, k51])
            );
            assert_eq!(
                arranged(&component, k51, given(k51)),
                (kResultTrue, [k51, k51])
            );
            assert_eq!(
                arranged(&component, kStereo, given(k51)),
                (kResultFalse, [kStereo, kStereo])
            );
            assert_eq!(
                arranged(&component, k51, given(kStereo)),
                (kResultFalse, [k51, k51])
            );
            assert_eq!(
                arranged(&component, kMono, given(k51)),
                (kResultFalse, [kMono, kStereo])
            );
            assert_eq!(
                arranged(&component, kMono, given(kStereo)),
                (kResultTrue, [kMono, kStereo])
            );
        }
    }

    #[test]
    fn a_key_the_host_gives_again_or_chooses_stays_as_it_gives_it() {
        use SpeakerArr::{k40Music, k51, kMono, kStereo};
        let component = Component::<Keyed>::new();
        let keyed = |main, key| arranged(&component, main, Some(key));
        assert_eq!(keyed(k51, kStereo), (kResultFalse, [k51, k51]));
        assert_eq!(keyed(k51, kStereo), (kResultTrue, [k51, kStereo]));
        assert_eq!(keyed(k51, kStereo), (kResultTrue, [k51, kStereo]));
        assert_eq!(
            arranged(&component, k51, None),
            (kResultTrue, [k51, kStereo])
        );
        // From one surround layout to another, as a host that tries what a track may have.
        assert_eq!(
            keyed(k40Music, kStereo),
            (kResultFalse, [k40Music, k40Music])
        );
        assert_eq!(keyed(k40Music, kStereo), (kResultTrue, [k40Music, kStereo]));
        assert_eq!(keyed(kStereo, kStereo), (kResultTrue, [kStereo, kStereo]));
        // Another layout than the key's, with the main bus's change.
        assert_eq!(keyed(k51, kMono), (kResultTrue, [k51, kMono]));
        assert_eq!(keyed(kStereo, k51), (kResultTrue, [kStereo, k51]));
        assert_eq!(keyed(k40Music, k51), (kResultFalse, [k40Music, k40Music]));
        // What the key had before the main bus became surround was the host's choice.
        assert_eq!(keyed(kStereo, k40Music), (kResultFalse, [kStereo, k51]));
        assert_eq!(
            keyed(kStereo, SpeakerArr::kEmpty),
            (kResultFalse, [kStereo, k51]),
            "not a key's"
        );
    }

    #[test]
    fn a_main_input_and_output_of_one_layout_take_the_input_s_arrangement_of_it() {
        use SpeakerArr::{k91_6, k91_6_W};
        let component = Component::<Wides>::new();
        let (mut inputs, mut outputs) = ([k91_6], [k91_6_W]);
        // SAFETY: the arrangements live for the call.
        let status = unsafe {
            component.setBusArrangements(inputs.as_mut_ptr(), 1, outputs.as_mut_ptr(), 1)
        };
        assert_eq!(status, kResultFalse);
        let [input, _, _, output, _] = arrangements(&component);
        assert_eq!((input, output), (k91_6, k91_6));
    }
}
