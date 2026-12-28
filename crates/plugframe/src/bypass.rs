//! The host bypass on the audio thread. The processor always runs, so that it is ready when the bypass ends, and each
//! channel of the main input goes through a delay line as long as the latency. While bypassed, the output is that
//! delayed input, so the latency the host compensates for stays the same; switching crossfades between the two. The
//! output switches as the input the bypass came with gets there, the latency later, so that the switch lands on its
//! automation once the host has compensated; in AudioSuite it switches at once. An input of another layout than the
//! output's reaches the output as a mono input reaches every channel, and otherwise channel by channel, the output's
//! channels past the input's silent; without an input, as an instrument's, a bypassed output is silence.
//!
//! A host's parameter change at a frame within the block splits the block there: the processor gets the part before
//! it with the values before, and the part from it with the change, reading the parameters once a part. A transport
//! the host gives at a frame within the block, as a CLAP host may, splits it so too, the part from it with that
//! transport, which starts over where the transport jumps or starts; one at the block's first frame is the block's.
//!
//! The key input, a sidechain, is held before the block is processed, copied out of the host's buffers before the
//! output is written, as a host may give the key in a buffer it gives for the output too; each part gets the key's same
//! frames, not delayed. A main input of another layout than the output's is held so too. The room they are held in has
//! as many frames as a part, so a host block longer than that is processed in spans no longer, the key and the input
//! held anew for each from the host's buffers, which the spans before wrote only up to their own end. The auxiliary
//! inputs are held as the key is. The auxiliary outputs are silent as each part starts; while bypassed they are
//! silence, the processor's crossfaded out and in as the bypass switches, not delayed. A block splits
//! at most `MAX_SPLITS` times, at changes and transports alike; the changes and transports after the last split take
//! effect there, earlier than the host asked. Changes and transports at the same frame are one split, and changes take
//! effect in the order the host gave them, as the last transport at a frame does.
//!
//! The host's events go to the part of the block they fall in, their offsets from the part's start; those at or past
//! the block's end go to its last part, at its last frame. The events the processor sends come back at their offsets
//! from the host block's start. While bypassed, the processor's events are dropped, and a plugin that sends events
//! passes on instead the host's that came in bypassed, delayed by the latency; one that takes events and sends none
//! ignores them, as its output is its input. The events waiting to pass on share the room of a block's output, past
//! which they are dropped and counted. As the bypass switches, and after a reset, the output first ends each note it
//! left playing; a note that does not fit ends in a later part. A part that starts over as the transport starts or
//! jumps ends none, as a note held through a MIDI effect plays on as the user starts playback, but those whose note off
//! was waiting to pass on: the events waiting are dropped, and those notes end at the part's first frame.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::block::{Block, Transport};
use crate::denormals::Flushed;
use crate::event::{Event, EventBuffer, Events, Message, Note};
use crate::layout::{AuxBus, MAX_AUX, MAX_CHANNELS};
use crate::meter::{self, Meter};
use crate::on_stack::{AUX_CHANNELS, OnStack};
use crate::open_editors::OpenEditors;
use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

/// How long the crossfade takes when the bypass switches.
const CROSSFADE_S: f64 = 0.01;
/// The most times the host's parameter changes and transports split one block.
const MAX_SPLITS: usize = 32;
/// The most transports within a block held for its process call: one more than splits, for the block's first frame.
/// One more replaces the last.
const TRANSPORTS: usize = MAX_SPLITS + 1;
/// The most parameter changes within a block held for its process call; one more takes effect at once.
const CHANGES: usize = 1024;
/// How far a block's position may be from where the last one ended and still follow on: hosts that give the position in
/// seconds round it to a sample.
const POSITION_SLACK: u64 = 1;
/// MIDI's channels, and its keys.
const CHANNELS: usize = 16;
const KEYS: usize = 128;

/// How many notes play of each key, of each channel: more than one where a plugin plays a key again before it ends,
/// each note with an id of its own.
#[derive(Clone, Copy)]
struct Playing([[u16; KEYS]; CHANNELS]);

impl Playing {
    const NONE: Self = Self([[0; KEYS]; CHANNELS]);

    /// Whether no note plays.
    fn is_empty(&self) -> bool {
        self.0.as_flattened().iter().all(|&count| count == 0)
    }

    /// How many notes of `note`'s key play on its channel; `None` out of MIDI's range.
    fn of(&mut self, note: Note) -> Option<&mut u16> {
        self.0
            .get_mut(usize::from(note.channel))?
            .get_mut(usize::from(note.key))
    }

    /// Notes that `note` starts.
    fn start(&mut self, note: Note) {
        if let Some(count) = self.of(note) {
            *count = count.saturating_add(1);
        }
    }

    /// All Sound Off and All Notes Off leave no keys held on their channel. Whether any were held.
    fn end_channel(&mut self, channel: u8) -> bool {
        let Some(keys) = self.0.get_mut(usize::from(channel)) else {
            return false;
        };
        let held = keys.iter().any(|&count| count > 0);
        keys.fill(0);
        held
    }

    /// Notes that what `note` names ends, one note with an id and every note of its key without; whether one played.
    fn end(&mut self, note: Note) -> bool {
        let Some(count) = self.of(note) else {
            return false;
        };
        let played = *count > 0;
        *count = match note.id {
            Some(_) => count.saturating_sub(1),
            None => 0,
        };
        played
    }
}

/// The input's bypass switches still in flight, one slot per sample of latency. The processor
/// sees a constant output switch through each part, including across host buffer boundaries.
#[derive(Default)]
struct BypassDelay {
    switches: Vec<bool>,
    read: usize,
}

impl BypassDelay {
    /// The bypass at the output and the number of frames up to its next change, at most `frames`.
    fn take(&mut self, input: bool, frames: usize, starts_over: bool) -> (bool, usize) {
        if self.switches.is_empty() || frames == 0 {
            return (input, frames);
        }
        if starts_over {
            self.switches.fill(input);
            self.read = 0;
            return (input, frames);
        }
        let output = self.switches[self.read];
        let mut taken = 0;
        while taken < frames && self.switches[self.read] == output {
            self.switches[self.read] = input;
            self.read += 1;
            if self.read == self.switches.len() {
                self.read = 0;
            }
            taken += 1;
        }
        (output, taken)
    }

    /// Whether a bypass is still on its way to the output.
    fn holds_bypass(&self) -> bool {
        self.switches.contains(&true)
    }
}

/// Where the last block left the transport.
#[derive(Clone, Copy)]
struct Left {
    playing: bool,
    /// The position the last block started at; none where a transport within the block took its place.
    start: Option<i64>,
    /// The position the next block starts at if it follows on.
    next: Option<i64>,
}

/// The requests, from the editor, that the processor start over before its next block, as a Reset button asks: how many
/// there were, wrapping, so that each processor of an instance with several takes each one. Shared with the audio
/// thread, which takes them without allocating or locking.
#[derive(Debug, Clone, Default)]
pub struct ResetRequest(Arc<AtomicU32>);

impl ResetRequest {
    /// Asks for the reset.
    pub fn request(&self) {
        self.0.fetch_add(1, Ordering::Release);
    }

    /// How many resets were asked for, wrapping.
    fn asked(&self) -> u32 {
        self.0.load(Ordering::Acquire)
    }
}

/// A host's change of a parameter at a frame of the next block.
#[derive(Clone, Copy)]
struct Change {
    frame: usize,
    /// The order the host gave it in, among the block's changes.
    order: usize,
    index: usize,
    to: To,
}

/// What a change sets.
#[derive(Clone, Copy)]
enum To {
    /// The parameter's normalized value.
    Value(f64),
    /// The amount of the parameter's modulation, in plain units (`Bypassable::modulate_at`).
    Modulation(f64),
}

/// How far the processing of a block in spans got, for the span after.
#[derive(Clone, Copy, Default)]
struct Progress {
    /// The block's change to take effect next.
    next: usize,
    /// How many times the block split at a change.
    splits: usize,
    /// The block's event the next part takes first.
    first_event: usize,
    /// How many parts the block had.
    parts: usize,
    /// Whether the next part starts over.
    starts_over: bool,
    /// The transport the block has from the frame `transport_from` on, which a part starting later moves on.
    transport: Transport,
    transport_from: usize,
    /// The block's transport to take effect next.
    next_transport: usize,
}

/// The spans of a block of `frames` frames no longer than `max_frames` each, in order, from its first frame to its
/// end: one of no frames for a block of none.
pub(crate) fn spans(frames: usize, max_frames: usize) -> impl Iterator<Item = Range<usize>> {
    let max_frames = max_frames.max(1);
    let count = frames.div_ceil(max_frames).max(1);
    (0..count).map(move |index| {
        let start = index * max_frames;
        start..(start + max_frames).min(frames)
    })
}

/// The processor with its bypass, for blocks of up to `max_frames` frames.
pub struct Bypassable<T: Processor> {
    /// On the heap, so that the builder methods and the formats move a pointer rather than a processor of any size,
    /// which on the stack of a host's thread for setting processing up could overflow it.
    processor: Box<T>,
    /// How many output channels it processes.
    outputs: usize,
    /// The most frames a part of a block has.
    max_frames: usize,
    latency: usize,
    /// Each input channel's delay line of `latency + 1` slots; the delayed input is read from the slot after the one
    /// written.
    lines: Vec<Vec<f32>>,
    position: usize,
    /// The bypass follows the input it came with through the latency (`with_aligned_bypass`).
    bypass_delay: BypassDelay,
    /// Each input channel's delayed input for the part of the block being processed.
    delayed: Vec<Vec<f32>>,
    /// How much of the output is the processor's: 1 active, 0 bypassed, in between while switching.
    mix: f32,
    step: f32,
    sample_rate: f64,
    /// Where the last block left the transport; none before the first block, and after a reset.
    left: Option<Left>,
    /// Whether the host has moved the position on from one block of playing to the next. Until it has, a position that
    /// stands still is no jump, as some hosts play without moving it (Audacity gives every block as at 0). It is the
    /// host's way, which neither a reset nor a stop changes.
    moves: bool,
    /// The editor's requests to start over, and how many of them this processor took.
    reset_request: Option<(ResetRequest, u32)>,
    /// The count of the instance's open editors, and whether one was open as the block being processed started, which
    /// all its parts are told (`Block::editor_open`).
    open_editors: OpenEditors,
    editor_open: bool,
    /// The host's parameter changes within the next block.
    changes: Vec<Change>,
    /// Each parameter's modulation, in plain units, which its blocks add to its value (`Block::plain`); none for a
    /// processor whose blocks read the parameters themselves.
    modulation: Box<[f64]>,
    /// How many states the parameters had taken back (`Parameters::taken_back`) as the modulation was last cleared.
    taken_back: u32,
    /// How many changes the host gave for the next block, which orders those at one frame.
    given: usize,
    /// The transports the host gave at frames of the next block, each with the order it gave it in.
    transports: Vec<(usize, usize, Transport)>,
    /// The most the processor lowered the gain over the last block's parts it processed unbypassed, in decibels.
    reduction: f32,
    /// Whether the processor could not process a part of the last block that was not bypassed (`Block::fail`).
    failed: bool,
    /// The plugin's meters, what each read over the last block's parts processed unbypassed, joined as its kind says,
    /// and the room their values for one part are read into.
    metered: &'static [Meter],
    meters: Vec<f32>,
    part_meters: Vec<f32>,
    /// The key input's channels for the next block, as `hold_key` copied them.
    key: Vec<Vec<f32>>,
    /// How many of `key`'s channels, and of their frames, the next block has; none while it has no key.
    held: Option<(usize, usize)>,
    /// Whether the main input has another layout than the output, and comes apart from it, in `input`.
    apart: bool,
    /// The main input's channels for the next block, as `hold_input` copied them, where it comes apart.
    input: Vec<Vec<f32>>,
    /// How many of `input`'s channels, and of their frames, the next block has; none while it has no input.
    held_input: Option<(usize, usize)>,
    /// A part's frames of an input channel the host did not give.
    silence: Vec<f32>,
    /// Each auxiliary input's channels for the next block, as `hold_aux_input` copied them.
    aux_inputs: Vec<Vec<Vec<f32>>>,
    /// How many of each auxiliary input's channels, and of their frames, the next block has; none while it has none.
    aux_held: Vec<Option<(usize, usize)>>,
    /// How many channels each auxiliary output has.
    aux_outputs: Vec<usize>,
    /// The parameters' values as each part starts, which its block gives, so that they hold for all its frames while a
    /// host or the editor changes the parameters; none for a processor whose blocks read the parameters themselves.
    values: Option<Parameters>,
    /// The host's events for the next block, for a plugin that takes them.
    events: Option<EventBuffer>,
    /// The events of the last block's output, for a plugin that sends them.
    output: Option<EventBuffer>,
    /// The host's events to pass on while bypassed, at their offsets from the next block's start, delayed by the
    /// latency, for a plugin that takes and sends them.
    pending: Option<EventBuffer>,
    /// The notes each MIDI output left playing; none for a plugin that sends none.
    notes: Vec<Playing>,
    /// How many of `output`'s events `notes` follows.
    tracked: usize,
    /// Whether the last part processed was bypassed.
    was_bypassed: bool,
    /// Whether the next part ends the notes the output left playing: after a reset, and while some did not fit.
    release: bool,
    /// How far the block being processed got.
    progress: Progress,
}

/// Ends in `output`, at `offset`, each note of `playing` whose note off is in `waiting`, the events that were to pass
/// on, through the first output as `playing` does, and now do not. A note with an id that starts and ends in `waiting`
/// never played.
fn end_waiting(waiting: Events<'_>, mut playing: Playing, output: &mut EventBuffer, offset: usize) {
    let mut unplayed = [0u128; CHANNELS];
    for (index, event) in waiting.iter().enumerate() {
        match event.message {
            Message::NoteOn(note) => {
                if let Some(keys) = unplayed.get_mut(usize::from(note.channel))
                    && usize::from(note.key) < KEYS
                {
                    *keys |= 1 << note.key;
                }
            }
            Message::NoteOff(note) => {
                let starts_here = |earlier: Event<'_>| {
                    matches!(earlier.message, Message::NoteOn(on)
                        if (on.id, on.channel, on.key) == (note.id, note.channel, note.key))
                };
                let keys = unplayed.get(usize::from(note.channel)).copied();
                if note.id.is_some()
                    && usize::from(note.key) < KEYS
                    && keys.is_some_and(|keys| keys & (1 << note.key) != 0)
                    && waiting.iter().take(index).any(starts_here)
                {
                    continue;
                }
                if playing.end(note) {
                    let off = Note {
                        velocity: 0.0,
                        articulation: None,
                        ..note
                    };
                    output.push(Event::new(offset, Message::NoteOff(off)));
                }
            }
            Message::ControlChange {
                channel,
                controller: 120 | 123,
                ..
            } if playing.end_channel(channel) => {
                output.push(Event { offset, ..event });
            }
            _ => {}
        }
    }
}

/// Copies `given`'s channels into `buffers`, as many as both have and of as many frames as the shortest and the
/// buffers have; how many channels and frames it copied.
fn hold(buffers: &mut [Vec<f32>], given: &[&[f32]]) -> (usize, usize) {
    let channels = given.len().min(buffers.len());
    let capacity = buffers.first().map_or(0, Vec::len);
    let frames = given[..channels]
        .iter()
        .map(|channel| channel.len())
        .min()
        .unwrap_or(0)
        .min(capacity);
    for (held, given) in buffers.iter_mut().zip(&given[..channels]) {
        held[..frames].copy_from_slice(&given[..frames]);
    }
    (channels, frames)
}

/// Whether `transport` plays on from the very position the last block, playing, started at.
fn stands_still(left: Left, transport: &Transport) -> bool {
    left.playing
        && transport.playing
        && transport.position.is_some()
        && transport.position == left.start
}

/// Whether `transport` plays on at the position the last block, playing, moved it to.
fn moves_on(left: Left, transport: &Transport) -> bool {
    transport.playing
        && transport.position.is_some()
        && left.next.is_some()
        && !jumps(left, transport)
        && !stands_still(left, transport)
}

/// Whether `transport` does not follow on from where the transport was `left`: it plays, and did not, or is elsewhere.
fn jumps(left: Left, transport: &Transport) -> bool {
    if !transport.playing {
        return false;
    }
    if !left.playing {
        return true;
    }
    match (transport.position, left.next) {
        (Some(position), Some(next)) => position.abs_diff(next) > POSITION_SLACK,
        _ => false,
    }
}

/// The mix a frame after one at `mix` has, ramping toward `target` by `step`.
fn ramped(mix: f32, target: f32, step: f32) -> f32 {
    if mix < target {
        (mix + step).min(target)
    } else {
        (mix - step).max(target)
    }
}

/// Ramps the auxiliary outputs `aux`, `frames` long, toward silence or not as `Bypassable::mix` ramps the main output
/// from `mix` by `step`: silence at the bypassed end, which takes out a NaN or an infinity too, and the processor's at
/// the other.
fn fade_aux(
    aux: &mut [Option<&mut [&mut [f32]]>],
    mut mix: f32,
    step: f32,
    frames: usize,
    bypassed: bool,
) {
    let target = if bypassed { 0.0 } else { 1.0 };
    if mix == target && target == 1.0 {
        return;
    }
    for frame in 0..frames {
        mix = ramped(mix, target, step);
        for channel in aux.iter_mut().flatten().flat_map(|bus| bus.iter_mut()) {
            if mix == 0.0 {
                channel[frame] = 0.0;
            } else if mix < 1.0 {
                channel[frame] *= mix;
            }
        }
    }
}

/// Writes each channel of `source`, a part's frames, into its delay line of `lines`, from `position` on, reading what
/// the lines delayed into `delayed`.
fn delay<'s>(
    lines: &mut [Vec<f32>],
    delayed: &mut [Vec<f32>],
    position: &mut usize,
    source: impl Iterator<Item = &'s [f32]>,
) {
    let slots = lines.first().map_or(1, Vec::len);
    let start = *position;
    for ((line, delayed), channel) in lines.iter_mut().zip(delayed.iter_mut()).zip(source) {
        *position = start;
        for (frame, sample) in channel.iter().enumerate() {
            line[*position] = *sample;
            *position = (*position + 1) % slots;
            delayed[frame] = line[*position];
        }
    }
}

impl<T: Processor> Bypassable<T> {
    /// `processor` for `channels` channels and a key of `key_channels`, none for a plugin without a key input, lagging
    /// `latency` samples, at `sample_rate`, bypassed from the start if `bypassed`. Allocates; make it before processing
    /// starts.
    pub fn new(
        processor: T,
        channels: usize,
        key_channels: usize,
        latency: u32,
        max_frames: usize,
        sample_rate: f64,
        bypassed: bool,
    ) -> Self {
        let processor = Box::new(processor);
        let max_frames = max_frames.max(1);
        Self {
            processor,
            outputs: channels,
            max_frames,
            latency: latency as usize,
            lines: vec![vec![0.0; latency as usize + 1]; channels],
            position: 0,
            bypass_delay: BypassDelay::default(),
            delayed: vec![vec![0.0; max_frames]; channels],
            mix: if bypassed { 0.0 } else { 1.0 },
            step: (1.0 / (CROSSFADE_S * sample_rate)).min(1.0) as f32,
            sample_rate,
            left: None,
            moves: false,
            reset_request: None,
            open_editors: OpenEditors::default(),
            editor_open: false,
            changes: Vec::with_capacity(CHANGES),
            modulation: Box::default(),
            taken_back: 0,
            given: 0,
            transports: Vec::with_capacity(TRANSPORTS),
            reduction: 0.0,
            failed: false,
            metered: &[],
            meters: Vec::new(),
            part_meters: Vec::new(),
            key: vec![vec![0.0; max_frames]; key_channels.min(MAX_CHANNELS)],
            held: None,
            apart: false,
            input: Vec::new(),
            held_input: None,
            silence: Vec::new(),
            aux_inputs: Vec::new(),
            aux_held: Vec::new(),
            aux_outputs: Vec::new(),
            values: None,
            events: None,
            output: None,
            pending: None,
            notes: Vec::new(),
            tracked: 0,
            was_bypassed: bypassed,
            release: false,
            progress: Progress::default(),
        }
    }

    /// The processor with the bypass switched at the output as the input it came with gets there, the latency later:
    /// a host gives the bypass with the input, and moves the output back by the latency to line it up. Allocates one
    /// entry per sample of latency; make it before processing starts.
    pub(crate) fn with_aligned_bypass(mut self) -> Self {
        self.bypass_delay = BypassDelay {
            switches: vec![self.was_bypassed; self.latency],
            read: 0,
        };
        self
    }

    /// Gives each part's block the values the parameters `process` is given have as the part starts, held apart in
    /// `values`, a snapshot of them.
    pub(crate) fn holding_values(mut self, values: Parameters) -> Self {
        self.modulation = vec![0.0; values.count()].into();
        self.taken_back = values.taken_back();
        self.values = Some(values);
        self
    }

    /// The processor with a main input of `channels` channels, of another layout than its output's, or none for a
    /// plugin without an input: `hold_input` holds it for each block, whose channels start silent, and a bypassed
    /// output is this input delayed. Allocates; make it before processing starts.
    pub fn with_input_channels(mut self, channels: usize) -> Self {
        let channels = channels.min(MAX_CHANNELS);
        self.apart = true;
        self.lines = vec![vec![0.0; self.latency + 1]; channels];
        self.delayed = vec![vec![0.0; self.max_frames]; channels];
        self.input = vec![vec![0.0; self.max_frames]; channels];
        self.silence = vec![0.0; self.max_frames];
        self
    }

    /// The processor with the auxiliary inputs `inputs`, which `hold_aux_input` holds for each block, and the auxiliary
    /// outputs `outputs`, each in its layout, at most `MAX_AUX` of each. Allocates; make it before processing starts.
    pub(crate) fn with_aux(mut self, inputs: &[AuxBus], outputs: &[AuxBus]) -> Self {
        let channels = |bus: &AuxBus| bus.layout().channels().min(MAX_CHANNELS);
        self.aux_inputs = inputs
            .iter()
            .take(MAX_AUX)
            .map(|bus| vec![vec![0.0; self.max_frames]; channels(bus)])
            .collect();
        self.aux_held = vec![None; self.aux_inputs.len()];
        self.aux_outputs = outputs.iter().take(MAX_AUX).map(channels).collect();
        self
    }

    /// The processor read for `meters` after each part of a block. Allocates; make it before processing starts.
    pub(crate) fn with_meters(mut self, meters: &'static [Meter]) -> Self {
        self.metered = meters;
        self.meters = vec![0.0; meters.len()];
        self.part_meters = vec![0.0; meters.len()];
        meter::rest(meters, &mut self.meters);
        self
    }

    /// The processor taking the host's events (`push_event`) if `input`, and sending its own (`output_events`) if
    /// `output`, with room for a block's (`MAX_BLOCK_EVENTS`, `MAX_BLOCK_SYSEX`). For one that does both, the host's
    /// events waiting to pass on while bypassed have as much room, past which they are dropped and counted in the
    /// output's (`dropped_events`). Allocates; make it before processing starts.
    pub fn with_events(mut self, input: bool, output: bool) -> Self {
        self.events = input.then(EventBuffer::new);
        self.output = output.then(EventBuffer::new);
        self.pending = (input && output).then(EventBuffer::new);
        self.with_midi_outputs(usize::from(output))
    }

    /// The processor sending its events through `count` outputs rather than one (`with_events`), which share the room.
    /// Allocates; make it before processing starts.
    pub(crate) fn with_midi_outputs(mut self, count: usize) -> Self {
        self.notes = vec![Playing::NONE; count];
        self
    }

    /// Gives the processor the next frames of the clip it is about to render, `channels` and the `key`'s, as
    /// `Processor::scan_clip` takes them.
    pub(crate) fn scan_clip(&mut self, channels: &[&[f32]], key: Option<&[&[f32]]>) {
        self.processor.scan_clip(channels, key);
    }

    /// Holds `key`, the key input's channels, for the next block, or the next span of one (`process_span`), from its
    /// first frame, copied out of the host's buffers, which it may give for the output too: call it before writing the
    /// output. `None`, or no channels, for a block without a key. It holds as many frames as a part has
    /// (`max_frames`): a block longer than that is processed in spans, the key held for each, and a block processed
    /// whole (`process_frames`) has no key past them. Its channels past those it was made for are none of it.
    /// Allocates nothing.
    pub fn hold_key(&mut self, key: Option<&[&[f32]]>) {
        self.held = key
            .filter(|key| !key.is_empty())
            .map(|key| hold(&mut self.key, key));
    }

    /// Holds `input`, the main input's channels, for the next block, or the next span of one (`process_span`), from its
    /// first frame, where the input has another layout than the output (`with_input_channels`), copied out of the
    /// host's buffers, which it may give for the output too: call it before writing the output. `None`, or no channels,
    /// for a block without an input, which is then silent, as are its channels past those it was made for. It holds as
    /// many frames as a part has (`max_frames`): a block longer than that is processed in spans, the input held for
    /// each, and a block processed whole (`process_frames`) has a silent input past them. Nothing where the channels
    /// hold the input. Allocates nothing.
    pub fn hold_input(&mut self, input: Option<&[&[f32]]>) {
        self.held_input = input
            .filter(|input| !input.is_empty())
            .map(|input| hold(&mut self.input, input));
    }

    /// Holds `input`, the channels of the auxiliary input at `index`, for the next block, or the next span of one
    /// (`process_span`), from its first frame, as `hold_key` holds the key: call it before writing the output. `None`
    /// for a block without it, and so are channels fewer than its layout's; its channels past its layout's are none of
    /// it. Nothing for an index past the auxiliary inputs it was made with (`with_aux`). Allocates nothing.
    pub fn hold_aux_input(&mut self, index: usize, input: Option<&[&[f32]]>) {
        if let (Some(buffers), Some(held)) =
            (self.aux_inputs.get_mut(index), self.aux_held.get_mut(index))
        {
            *held = input
                .filter(|input| input.len() >= buffers.len())
                .map(|input| hold(buffers, input));
        }
    }

    /// Gives the next block the host's `event`, at its offset from the block's first frame, for a plugin that takes
    /// events (`with_events`); whether it was taken. False for a plugin that takes none, and once the block's room is
    /// full, which drops the event. Allocates nothing.
    pub fn push_event(&mut self, event: Event<'_>) -> bool {
        self.events
            .as_mut()
            .is_some_and(|events| events.push(event))
    }

    /// The events the last block sent, at their offsets from its first frame, in order; none for a plugin that sends
    /// none (`with_events`).
    pub fn output_events(&self) -> Events<'_> {
        self.output
            .as_ref()
            .map_or_else(Events::empty, EventBuffer::held)
    }

    /// How many events the last block's output dropped, as its room was full.
    pub fn dropped_events(&self) -> usize {
        self.output.as_ref().map_or(0, EventBuffer::dropped)
    }

    /// Starts over before the next block whenever `request` is made from now on.
    pub fn with_reset_request(mut self, request: ResetRequest) -> Self {
        let asked = request.asked();
        self.reset_request = Some((request, asked));
        self
    }

    /// Tells the processor in each block whether `open_editors` counts one.
    pub(crate) fn with_open_editors(mut self, open_editors: OpenEditors) -> Self {
        self.open_editors = open_editors;
        self
    }

    /// Sets the parameter at `index` of `parameters` to `normalized` from `frame` of the next block on, as a host's
    /// automation within a block does: at once at frame 0, and at a frame past the block's end once the block is
    /// processed. Allocates nothing; once the block holds as many changes as it can, a change takes effect at once and
    /// the parameter's earlier changes in the block are dropped. Nothing for a parameter hosts do not set.
    pub fn change_at(
        &mut self,
        parameters: &Parameters,
        index: usize,
        frame: usize,
        normalized: f64,
    ) {
        // A change of one would split the block for nothing.
        if !parameters.info(index).is_some_and(Parameter::is_the_hosts) {
            return;
        }
        if frame == 0 {
            parameters.set_normalized(index, normalized);
            return;
        }
        if self.changes.len() == self.changes.capacity() {
            // The parameter's modulations stay: they are not overtaken by its value.
            self.changes
                .retain(|change| change.index != index || matches!(change.to, To::Modulation(_)));
            parameters.set_normalized(index, normalized);
            return;
        }
        self.changes.push(Change {
            frame,
            order: self.given,
            index,
            to: To::Value(normalized),
        });
        self.given += 1;
    }

    /// A state taken back ends both held and pending modulation. Check before taking new amounts too:
    /// one at frame zero is already in effect when the first span starts.
    fn clear_old_modulation(&mut self) {
        if let Some(values) = &self.values {
            let taken_back = values.taken_back();
            if taken_back != self.taken_back {
                self.taken_back = taken_back;
                self.modulation.fill(0.0);
                self.changes
                    .retain(|change| matches!(change.to, To::Value(_)));
            }
        }
    }

    /// Modulates the parameter at `index` by `amount`, in plain units, from `frame` of the next block on, as a CLAP
    /// host's modulation does: the blocks read the parameter's value plus `amount`, within its range, until the next
    /// modulation or a state taken back; the value itself stays as it is. For a parameter past those the
    /// blocks are given values of, or an amount that is not finite, nothing. Splits the block as `change_at` does, at
    /// once at frame 0 and past the block's end once it is processed. Allocates nothing; once the block holds as many
    /// changes as it can, the modulation takes effect at once and the parameter's earlier modulations in the block are
    /// dropped.
    pub fn modulate_at(&mut self, index: usize, frame: usize, amount: f64) {
        if index >= self.modulation.len() || !amount.is_finite() {
            return;
        }
        self.clear_old_modulation();
        if frame == 0 {
            self.modulation[index] = amount;
            return;
        }
        if self.changes.len() == self.changes.capacity() {
            // The parameter's changes of its value stay: they are not overtaken by its modulation.
            self.changes
                .retain(|change| change.index != index || matches!(change.to, To::Value(_)));
            self.modulation[index] = amount;
            return;
        }
        self.changes.push(Change {
            frame,
            order: self.given,
            index,
            to: To::Modulation(amount),
        });
        self.given += 1;
    }

    /// Sets what `change` sets.
    fn apply(&mut self, change: Change, parameters: &Parameters) {
        match change.to {
            To::Value(normalized) => {
                parameters.set_normalized(change.index, normalized);
            }
            To::Modulation(amount) => {
                if let Some(modulation) = self.modulation.get_mut(change.index) {
                    *modulation = amount;
                }
            }
        }
    }

    /// Holds `transport` as the host's from `frame` of the next block on, as a CLAP host gives one within a block; at
    /// the block's first frame, it is the block's in place of the one `process_span` is given. Allocates nothing.
    pub fn transport_at(&mut self, frame: usize, transport: Transport) {
        if self.transports.len() == self.transports.capacity() {
            self.transports.pop();
        }
        self.transports
            .push((frame, self.transports.len(), transport));
    }

    /// Whether a block with `transport` does not follow on from the last block (`Block::starts_over`).
    fn starts_over(&self, transport: &Transport) -> bool {
        self.left.is_none_or(|left| {
            jumps(left, transport) && (self.moves || !stands_still(left, transport))
        })
    }

    /// Processes `channels` in place, a block of the first channel's length, as `process_frames` does. Allocates
    /// nothing.
    pub fn process(
        &mut self,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        let frames = channels.first().map_or(0, |channel| channel.len());
        self.process_frames(frames, channels, parameters, transport, mode);
    }

    /// The most frames a part of a block has, and a span of one (`process_span`): the blocks it was made for.
    pub fn max_frames(&self) -> usize {
        self.max_frames
    }

    /// How many output channels it processes.
    pub(crate) fn outputs(&self) -> usize {
        self.outputs
    }

    /// Whether the main input comes apart from the channels (`with_input_channels`).
    pub(crate) fn takes_input_apart(&self) -> bool {
        self.apart
    }

    /// Processes a block of `frames` frames, `channels` in place, in parts no longer than the blocks it was made for and
    /// split at the host's parameter changes (`change_at`), with denormals flushed to zero; channels past those it was
    /// made for, or past a layout's most, are left as they are, and frames past the shortest channel's are none of
    /// the block. The parts take the events `push_event` gave, and the output's (`output_events`) are the block's
    /// alone. A block of no frames, as a host gives to hand on events alone, is processed only for its events: one
    /// part of no frames takes them. The key and the input `hold_key` and `hold_input` held reach only the block's
    /// first `max_frames` frames: a longer block whose key or input the host gives is processed in spans
    /// (`process_span`). Allocates nothing.
    pub fn process_frames(
        &mut self,
        frames: usize,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        let frames = self.frames_of(frames, channels);
        self.process_span(
            frames,
            0..frames,
            &mut [channels],
            parameters,
            transport,
            mode,
        );
    }

    /// How many frames a block of `frames` frames processed in `channels` has: no more than the shortest channel it
    /// processes.
    pub(crate) fn frames_of(&self, frames: usize, channels: &[&mut [f32]]) -> usize {
        let count = channels.len().min(self.outputs).min(MAX_CHANNELS);
        channels[..count]
            .iter()
            .map(|channel| channel.len())
            .min()
            .map_or(frames, |shortest| frames.min(shortest))
    }

    /// Processes the frames `span` of a block of `frames` frames, as `process_frames` processes a whole block:
    /// `outputs` hold the span's frames of the channels, first, processed in place, and then of each auxiliary output,
    /// by its index, written over; an auxiliary output past them, one of fewer channels than its layout's, and one
    /// shorter than the span, is not taken. The key and the input `hold_key` and `hold_input` held before it are the
    /// span's, from its first frame, as are the auxiliary inputs `hold_aux_input` held. A host block longer than
    /// `max_frames` is processed so, in spans of up to `max_frames` frames, each holding its key and input from the
    /// host's buffers before writing its output, which a host may give them in. The spans come in order, the first from
    /// the block's first frame and each next from where the last ended, until one ends at the block's end; the first is
    /// processed with the block's changes (`change_at`) and events (`push_event`), at their frames and offsets from the
    /// block's first frame, given before it, and `transport` is the block's in each. The output's events
    /// (`output_events`) are the whole block's once its last span is processed. A block of no frames is one span of
    /// none. Allocates nothing.
    pub fn process_span(
        &mut self,
        frames: usize,
        span: Range<usize>,
        outputs: &mut [&mut [&mut [f32]]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        let _flushed = Flushed::new();
        let (channels, aux_outputs) = match outputs.split_first_mut() {
            Some((channels, aux_outputs)) => (&mut **channels, aux_outputs),
            None => (&mut [][..], &mut [][..]),
        };
        if span.start == 0 {
            self.clear_old_modulation();
            self.begin(frames, transport);
        }
        let count = channels.len().min(self.outputs).min(MAX_CHANNELS);
        let stop = channels[..count]
            .iter()
            .map(|channel| span.start + channel.len())
            .min()
            .map_or(span.end, |shortest| span.end.min(shortest))
            .min(frames);
        // How many channels of each auxiliary output the span has: its layout's, where the host takes it.
        let mut aux_taken = OnStack::<usize, MAX_AUX>::new();
        for (index, &layout) in self.aux_outputs.iter().enumerate() {
            let taken = aux_outputs
                .get(index)
                .and_then(|given| given.get(..layout))
                .is_some_and(|channels| {
                    channels
                        .iter()
                        .all(|channel| span.start + channel.len() >= stop)
                });
            aux_taken.push(if taken { layout } else { 0 });
        }
        let events = self.events.as_ref().map_or(0, EventBuffer::len);
        let mut start = span.start.min(stop);
        let Progress {
            mut next,
            mut splits,
            mut first_event,
            mut parts,
            mut starts_over,
            transport: mut block_transport,
            mut transport_from,
            mut next_transport,
        } = self.progress;
        while start < stop || (parts == 0 && events > 0 && frames == 0) {
            // Past the last split, every change left takes effect here.
            while let Some(change) = self
                .changes
                .get(next)
                .copied()
                .filter(|change| change.frame <= start || splits == MAX_SPLITS)
            {
                self.apply(change, parameters);
                next += 1;
            }
            // And every transport, the last of them the part's.
            let mut jumped = false;
            while let Some((frame, transport)) = self
                .transports
                .get(next_transport)
                .map(|&(frame, _, transport)| (frame, transport))
                .filter(|&(frame, _)| frame <= start || splits == MAX_SPLITS)
            {
                let at = frame.min(start);
                let left = Left {
                    playing: block_transport.playing,
                    start: None,
                    next: self.advanced(block_transport, at - transport_from).position,
                };
                jumped |= jumps(left, &transport);
                (block_transport, transport_from) = (transport, at);
                next_transport += 1;
            }
            if jumped {
                starts_over = true;
                self.start_over(start);
            }
            let mut end = (start + self.max_frames).min(stop);
            let next_change = self.changes.get(next).map(|change| change.frame);
            let next_frame = self
                .transports
                .get(next_transport)
                .map(|&(frame, _, _)| frame);
            let boundary = next_change
                .into_iter()
                .chain(next_frame)
                .min()
                .filter(|&frame| frame < end);
            if let Some(frame) = boundary {
                end = frame;
            }
            if let Some(values) = &self.values {
                values.copy_from(parameters);
            }
            let input_bypass = self.values.as_ref().unwrap_or(parameters).bypassed();
            let (bypassed, length) = self
                .bypass_delay
                .take(input_bypass, end - start, starts_over);
            end = start + length;
            // A pending bypass can end the part before the host's change. Count that split only once.
            if boundary == Some(end) {
                splits += 1;
            }
            // The output's events before the part come before all it adds.
            let part_first = self.output.as_ref().map_or(0, EventBuffer::len);
            if bypassed != self.was_bypassed || self.release {
                // Notes that do not fit end in a later part.
                self.release = !self.release_notes(start);
            }
            if self.was_bypassed
                && !bypassed
                && !self.bypass_delay.holds_bypass()
                && let Some(pending) = &mut self.pending
            {
                pending.clear();
            }
            self.was_bypassed = bypassed;
            // The part's events: those before its end, and at its end every one left.
            let last_event = match &self.events {
                Some(held) if end < frames => held.index_from(first_event, end),
                _ => events,
            };
            // An event passes on if the bypass was on as it came in, and by then the output is bypassed.
            if input_bypass {
                self.hold_passing(first_event..last_event, frames);
            }
            if bypassed {
                self.pass_on(start, end, frames);
            }
            // The part's frames within the span, which the channels and what was held for it start at.
            let (from, to) = (start - span.start, end - span.start);
            let mut input = OnStack::<&[f32], MAX_CHANNELS>::new();
            for (index, line) in self.input.iter().enumerate() {
                input.push(match self.held_input {
                    Some((held, held_frames)) if index < held && to <= held_frames => {
                        &line[from..to]
                    }
                    _ => &self.silence[..length],
                });
            }
            let inputs = if self.apart { input.len() } else { count };
            if self.apart {
                delay(
                    &mut self.lines,
                    &mut self.delayed,
                    &mut self.position,
                    input.iter().copied(),
                );
            } else {
                delay(
                    &mut self.lines,
                    &mut self.delayed,
                    &mut self.position,
                    channels[..count].iter().map(|channel| &channel[from..to]),
                );
            }
            let mut slices = OnStack::<&mut [f32], MAX_CHANNELS>::new();
            for channel in channels.iter_mut().take(count) {
                slices.push(&mut channel[from..to]);
            }
            if self.apart {
                for channel in slices.iter_mut() {
                    channel.fill(0.0);
                }
            }
            let mut transport = self.advanced(block_transport, start - transport_from);
            // Only a CLAP host gives the position in seconds.
            transport.seconds = transport.seconds.or_else(|| {
                transport
                    .position
                    .map(|position| position as f64 / self.sample_rate)
            });
            let mut delayed = OnStack::<&[f32], MAX_CHANNELS>::new();
            for line in self.delayed.iter().take(inputs) {
                delayed.push(&line[..length]);
            }
            // The key's frames of the part, where the key held reaches them.
            let mut key = OnStack::<&[f32], MAX_CHANNELS>::new();
            let held = self.held.filter(|&(_, held_frames)| to <= held_frames);
            if let Some((channels, _)) = held {
                for line in self.key.iter().take(channels) {
                    key.push(&line[from..to]);
                }
            }
            let part_events = self.events.as_ref().map_or_else(Events::empty, |held| {
                held.window(first_event..last_event, start, length.saturating_sub(1))
            });
            // The auxiliary inputs' frames of the part, where what was held reaches them: one input's channels after the
            // other's.
            let mut aux_frames = OnStack::<&[f32], AUX_CHANNELS>::new();
            let reaching = |held: &Option<(usize, usize)>| {
                held.filter(|&(_, held_frames)| to <= held_frames)
                    .map(|(channels, _)| channels)
            };
            for (held, buffers) in self.aux_held.iter().zip(&self.aux_inputs) {
                for line in buffers.iter().take(reaching(held).unwrap_or(0)) {
                    aux_frames.push(&line[from..to]);
                }
            }
            let mut aux_inputs = OnStack::<Option<&[&[f32]]>, MAX_AUX>::new();
            let mut rest = &aux_frames[..];
            for held in &self.aux_held {
                aux_inputs.push(reaching(held).map(|channels| {
                    let (input, after) = rest.split_at(channels);
                    rest = after;
                    input
                }));
            }
            // The auxiliary outputs' frames of the part, silent as it starts, laid out so too.
            let mut aux_parts = OnStack::<&mut [f32], AUX_CHANNELS>::new();
            for (given, &taken) in aux_outputs.iter_mut().zip(aux_taken.iter()) {
                for channel in given.iter_mut().take(taken) {
                    let channel = &mut channel[from..to];
                    channel.fill(0.0);
                    aux_parts.push(channel);
                }
            }
            let mut aux = OnStack::<Option<&mut [&mut [f32]]>, MAX_AUX>::new();
            let mut rest = &mut aux_parts[..];
            for &taken in aux_taken.iter() {
                let (output, after) = rest.split_at_mut(taken);
                aux.push((taken > 0).then_some(output));
                rest = after;
            }
            let mut block = Block::new(
                &mut slices,
                &delayed,
                self.values.as_ref().unwrap_or(parameters),
                transport,
                mode,
                bypassed,
                starts_over,
            )
            .with_shared(parameters)
            .with_modulation(&self.modulation)
            .with_key(held.map(|_| &key[..]))
            .with_aux(&aux_inputs, &mut aux)
            .with_frames(length)
            .with_input(self.apart.then_some(&input[..]))
            .with_events(part_events)
            .with_editor_open(self.editor_open);
            if let Some(output) = &mut self.output {
                block = if bypassed {
                    block.discarding_output()
                } else {
                    block.with_output_at(output, start)
                }
                .with_midi_outputs(self.notes.len());
            }
            starts_over = false;
            self.processor.process(&mut block);
            let failed = block.failed();
            fade_aux(block.aux_outputs(), self.mix, self.step, length, bypassed);
            if !bypassed {
                self.failed |= failed;
                self.reduction = self.reduction.max(self.processor.gain_reduction());
                if !self.meters.is_empty() {
                    meter::rest(self.metered, &mut self.part_meters);
                    self.processor.meters(&mut self.part_meters);
                    meter::join(self.metered, &mut self.meters, &self.part_meters);
                }
            }
            if let Some(output) = &mut self.output {
                output.sort_from(part_first);
            }
            self.mix(&mut slices, length, bypassed);
            first_event = last_event;
            parts += 1;
            start = end;
        }
        self.progress = Progress {
            next,
            splits,
            first_event,
            parts,
            starts_over,
            transport: block_transport,
            transport_from,
            next_transport,
        };
        // What was held was the span's.
        self.held = None;
        self.held_input = None;
        self.aux_held.fill(None);
        if span.end >= frames {
            self.finish(frames, parameters);
        }
    }

    /// Starts a block of `frames` frames with `transport`, or the one held at its first frame, before its first span.
    fn begin(&mut self, frames: usize, transport: Transport) {
        self.editor_open = self.open_editors.any();
        if let Some((request, taken)) = &mut self.reset_request {
            let asked = request.asked();
            if std::mem::replace(taken, asked) != asked {
                self.reset();
            }
        }
        // The transports in the order of their frames, the last given at a frame last.
        self.transports
            .sort_unstable_by_key(|&(frame, order, _)| (frame, order));
        let first = self
            .transports
            .iter()
            .take_while(|&&(frame, _, _)| frame == 0)
            .count();
        let transport = first
            .checked_sub(1)
            .and_then(|last| self.transports.get(last))
            .map_or(transport, |&(_, _, transport)| transport);
        let transport = &transport;
        // A block of no frames hands on events alone, and hosts may give it without their transport: it neither
        // starts over nor moves where the last block left the transport.
        let starts_over = frames > 0 && self.starts_over(transport);
        if let Some(output) = &mut self.output {
            output.clear();
        }
        self.tracked = 0;
        if starts_over {
            self.start_over(0);
        }
        if frames > 0 {
            self.moves |= self.left.is_some_and(|left| moves_on(left, transport));
            self.left = Some(Left {
                playing: transport.playing,
                start: transport.position,
                next: transport
                    .position
                    .map(|at| at.saturating_add_unsigned(frames as u64)),
            });
        }
        if let Some(events) = &mut self.events {
            events.sort_from(0);
        }
        self.changes
            .sort_unstable_by_key(|change| (change.frame, change.order));
        self.reduction = 0.0;
        self.failed = false;
        meter::rest(self.metered, &mut self.meters);
        self.progress = Progress {
            starts_over,
            transport: *transport,
            next_transport: first,
            ..Progress::default()
        };
    }

    /// Starts over at `offset` of the block, whose part from there does not follow on from the audio before it.
    fn start_over(&mut self, offset: usize) {
        // What the delay lines hold is of that audio: the bypass's output and the processor's delayed input start over
        // with the part, from silence.
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.position = 0;
        // With those the block's parts before this one started and ended.
        self.track_notes();
        if let (Some(pending), Some(output), Some(&playing)) =
            (&mut self.pending, &mut self.output, self.notes.first())
        {
            // The notes playing whose note off was waiting to pass on end as the part starts.
            end_waiting(pending.held(), playing, output, offset);
            pending.clear();
        }
    }

    /// Ends a block of `frames` frames, after its last span.
    fn finish(&mut self, frames: usize, parameters: &Parameters) {
        // The block left the transport where its last transport took it.
        let Progress {
            transport,
            transport_from,
            ..
        } = self.progress;
        if frames > 0 {
            self.left = Some(Left {
                playing: transport.playing,
                start: transport.position.filter(|_| transport_from == 0),
                next: transport.position.map(|at| {
                    at.saturating_add_unsigned((frames - transport_from.min(frames)) as u64)
                }),
            });
        }
        self.transports.clear();
        // Changes at or past the block's end are the next block's from its start.
        for at in self.progress.next.min(self.changes.len())..self.changes.len() {
            self.apply(self.changes[at], parameters);
        }
        self.changes.clear();
        self.given = 0;
        self.progress = Progress::default();
        self.track_notes();
        if let Some(events) = &mut self.events {
            events.clear();
        }
        if let Some(pending) = &mut self.pending {
            pending.advance(frames);
        }
    }

    /// Holds the host's events `indices`, of a part of a block of `frames` frames the host bypasses, to pass on the
    /// latency later.
    fn hold_passing(&mut self, indices: std::ops::Range<usize>, frames: usize) {
        let (Some(events), Some(pending), Some(output)) =
            (&self.events, &mut self.pending, &mut self.output)
        else {
            return;
        };
        let last = frames.saturating_sub(1);
        for event in events.window(indices, 0, last) {
            let delayed = Event {
                offset: event.offset + self.latency,
                ..event
            };
            if !pending.push(delayed) {
                output.count_dropped(1);
            }
        }
    }

    /// Passes on the events held that fall due in the part from `start` to `end` of a block of `frames` frames, as a
    /// part whose output is bypassed does.
    fn pass_on(&mut self, start: usize, end: usize, frames: usize) {
        let (Some(pending), Some(output)) = (&mut self.pending, &mut self.output) else {
            return;
        };
        let last = frames.saturating_sub(1);
        let due = pending.index_from(0, if end < frames { end } else { last + 1 });
        for event in pending.window(0..due, 0, last) {
            output.push(Event {
                offset: event.offset.max(start),
                ..event
            });
        }
        pending.remove_front(due);
    }

    /// Notes the notes the output's events since the last time start and end.
    fn track_notes(&mut self) {
        let Some(output) = &self.output else {
            return;
        };
        for event in output.window(self.tracked..output.len(), 0, usize::MAX) {
            let Some(notes) = self.notes.get_mut(usize::from(event.output)) else {
                continue;
            };
            match event.message {
                Message::NoteOn(note) => notes.start(note),
                Message::NoteOff(note) => {
                    notes.end(note);
                }
                Message::ControlChange {
                    channel,
                    controller: 120 | 123,
                    ..
                } => {
                    notes.end_channel(channel);
                }
                _ => {}
            }
        }
        self.tracked = output.len();
    }

    /// Takes the place of `old`, made for the same processing: the notes `old`'s output left playing end as this one's
    /// first block starts, and what `old` saw of how the host moves the position holds. Allocates nothing.
    pub(crate) fn take_over(&mut self, old: &mut Self) {
        self.moves = old.moves;
        old.track_notes();
        if !old.notes.iter().all(Playing::is_empty) {
            // Of the same plugin, `old` has as many outputs.
            std::mem::swap(&mut self.notes, &mut old.notes);
            self.release = true;
        }
    }

    /// Ends each note the output left playing, at `offset`, those of one key with one note off without an id, which is
    /// of each of them; whether every one ended, as there was room for each.
    fn release_notes(&mut self, offset: usize) -> bool {
        self.track_notes();
        let Some(output) = &mut self.output else {
            return true;
        };
        for (index, notes) in self.notes.iter_mut().enumerate() {
            for (channel, keys) in notes.0.iter_mut().enumerate() {
                for (key, count) in keys.iter_mut().enumerate() {
                    if *count > 0 {
                        let note = Note::new(channel as u8, key as u8, 0.0);
                        let off = Event::new(offset, Message::NoteOff(note));
                        if output.push(off.with_output(index as u8)) {
                            *count = 0;
                        }
                    }
                }
            }
        }
        self.tracked = output.len();
        self.notes.iter().all(Playing::is_empty)
    }

    /// Sets the parameters as every change `change_at` holds for the next block says, at once, in the order of their
    /// frames: for a call that ends without processing a block, so that the changes do not take effect in a later block
    /// after that block's own. The transports `transport_at` holds are dropped, as a later block has its own. Allocates
    /// nothing.
    pub fn apply_changes(&mut self, parameters: &Parameters) {
        self.clear_old_modulation();
        self.transports.clear();
        self.changes
            .sort_unstable_by_key(|change| (change.frame, change.order));
        for at in 0..self.changes.len() {
            self.apply(self.changes[at], parameters);
        }
        self.changes.clear();
        self.given = 0;
    }

    /// `transport` as it is `frames` into its block: its steady position and its system time moved on, and, while it
    /// plays, its position, in samples and in seconds, and its musical position. Its musical position moves at its
    /// tempo; without a tempo, it stays.
    fn advanced(&self, transport: Transport, frames: usize) -> Transport {
        if frames == 0 {
            return transport;
        }
        let mut transport = transport;
        let seconds = frames as f64 / self.sample_rate;
        transport.steady_position = transport
            .steady_position
            .map(|at| at.saturating_add_unsigned(frames as u64));
        let nanoseconds = (seconds * 1e9).round() as i64;
        transport.system_time = transport
            .system_time
            .map(|at| at.saturating_add(nanoseconds));
        if !transport.playing {
            return transport;
        }
        transport.position = transport
            .position
            .map(|at| at.saturating_add_unsigned(frames as u64));
        if let Some(tempo) = transport.tempo {
            let quarters = frames as f64 / self.sample_rate * tempo / 60.0;
            transport.beats = transport.beats.map(|beats| beats + quarters);
            if let (Some(beats), Some(start), Some(signature)) = (
                transport.beats,
                transport.bar_start,
                transport.time_signature,
            ) && signature.numerator > 0
                && signature.denominator > 0
            {
                // A beat of the host's timeline is always a quarter note.
                let length =
                    4.0 * f64::from(signature.numerator) / f64::from(signature.denominator);
                let bars = ((beats - start) / length).floor();
                if bars.is_finite() && bars >= 1.0 {
                    transport.bar_start = Some(start + bars * length);
                    transport.bar_number = transport
                        .bar_number
                        .map(|number| number.saturating_add_unsigned(bars as u32));
                }
            }
        }
        transport.seconds = transport.seconds.map(|at| at + seconds);
        transport
    }

    /// How far the processor lowered the gain over the last block, in decibels: the most of the block's parts, 0 for the
    /// parts processed while bypassed, whose output is not heard.
    pub fn gain_reduction(&self) -> f32 {
        self.reduction
    }

    /// Whether the processor could not process the last block (`Block::fail`), or a part of it: not for a part processed
    /// while bypassed, whose output is the input.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Each of the plugin's meters over the last block, as `Processor::meters` gives them, the block's parts joined as
    /// the meter's kind says, and at rest for the parts processed while bypassed, which take the plugin out of the
    /// signal. None for a plugin without meters.
    pub fn meters(&self) -> &[f32] {
        &self.meters
    }

    /// Clears the delay lines and the events waiting to pass on, and resets the processor, as at the start; the bypass
    /// and the parameters' modulation stay as they are, and the next block's output first ends the notes the last left playing. Allocates nothing.
    pub fn reset(&mut self) {
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.position = 0;
        self.left = None;
        if let Some(pending) = &mut self.pending {
            pending.clear();
        }
        self.release = true;
        // The modulation stays, as a parameter's value does: a CLAP host tells an amount only as it changes, and a
        // reset or a sleep the host started is no change of it.
        self.processor.reset();
    }

    /// Mixes the processor's output in `channels`, `frames` long, with the delayed input, ramping toward bypassed or not:
    /// a mono input's channel in each, and otherwise each input channel in its own, silence in those past the input's.
    /// At either end of the ramp a frame is the one side alone, copied, so that a NaN or an infinity of the other side,
    /// which no gain of 0 takes out, is not heard.
    fn mix(&mut self, channels: &mut [&mut [f32]], frames: usize, bypassed: bool) {
        let target = if bypassed { 0.0 } else { 1.0 };
        if self.mix == target && target == 1.0 {
            return;
        }
        let mono = self.delayed.len() == 1;
        for frame in 0..frames {
            self.mix = ramped(self.mix, target, self.step);
            for (index, channel) in channels.iter_mut().enumerate() {
                let source = if mono { 0 } else { index };
                let delayed = self.delayed.get(source).map_or(0.0, |line| line[frame]);
                if self.mix == 0.0 {
                    channel[frame] = delayed;
                } else if self.mix < 1.0 {
                    channel[frame] = channel[frame] * self.mix + delayed * (1.0 - self.mix);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meter::MeterKind;
    use crate::open_editors::CountedEditor;
    use crate::parameter::Parameter;

    const LIST: [Parameter; 0] = [];

    /// Delays by 2 samples and inverts.
    struct Inverted {
        line: [f32; 2],
    }

    impl Processor for Inverted {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for sample in block.channels()[0].iter_mut() {
                let out = -self.line[0];
                self.line = [self.line[1], *sample];
                *sample = out;
            }
        }

        fn reset(&mut self) {
            self.line = [0.0; 2];
        }
    }

    fn run(bypassed: bool, input: &[f32]) -> Vec<f32> {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), f64::from(u8::from(bypassed)));
        let mut processor =
            Bypassable::new(Inverted { line: [0.0; 2] }, 1, 0, 2, 3, 48_000.0, bypassed);
        play(&mut processor, &parameters, input)
    }

    /// Processes `channels` as a real-time block without a transport.
    fn process<T: Processor>(
        processor: &mut Bypassable<T>,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
    ) {
        processor.process(
            channels,
            parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
    }

    fn play(
        processor: &mut Bypassable<Inverted>,
        parameters: &Parameters,
        input: &[f32],
    ) -> Vec<f32> {
        let mut samples = input.to_vec();
        process(processor, &mut [samples.as_mut_slice()], parameters);
        samples
    }

    const LEVEL: [Parameter; 1] = [Parameter::new(
        "level",
        "Level",
        crate::parameter::Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        0.0,
    )];

    /// Notes each part's length and the level it read.
    struct Levels(Vec<(usize, f64)>);

    impl Processor for Levels {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push((block.frames(), block.plain(0usize)));
        }

        fn reset(&mut self) {}
    }

    fn levels(max_frames: usize) -> (Parameters, Bypassable<Levels>) {
        let processor = Bypassable::new(
            Levels(Vec::with_capacity(64)),
            1,
            0,
            0,
            max_frames,
            48_000.0,
            false,
        );
        (Parameters::new(&LEVEL), processor)
    }

    fn play_levels(processor: &mut Bypassable<Levels>, parameters: &Parameters, frames: usize) {
        let mut samples = vec![0.0; frames];
        process(processor, &mut [samples.as_mut_slice()], parameters);
    }

    #[test]
    fn a_change_within_a_block_reaches_the_processor_from_its_frame() {
        let (parameters, mut processor) = levels(64);
        processor.change_at(&parameters, 0, 10, 0.5);
        processor.change_at(&parameters, 0, 0, 0.25);
        play_levels(&mut processor, &parameters, 32);
        assert_eq!(processor.processor.0, [(10, 25.0), (22, 50.0)]);
        // A change past the block's end is the next block's from its start.
        processor.processor.0.clear();
        processor.change_at(&parameters, 0, 40, 1.0);
        play_levels(&mut processor, &parameters, 32);
        assert_eq!(processor.processor.0, [(32, 50.0)]);
        assert_eq!(parameters.plain(0usize), 100.0);
    }

    /// `LEVEL`, modulatable.
    const MODULATED: [Parameter; 1] = [LEVEL[0].with_modulation()];
    const MODULATED_LEVEL: crate::Param<f64> = crate::Param::new(&MODULATED, 0);

    /// Notes each part's length and the level it read, with and without its modulation.
    struct Modulated(Vec<(usize, f64, f64)>);

    impl Processor for Modulated {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push((
                block.frames(),
                block.plain(MODULATED_LEVEL),
                block.unmodulated(MODULATED_LEVEL),
            ));
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_modulation_adds_to_the_value_from_its_frame_through_a_reset_until_a_state_taken_back() {
        let parameters = Parameters::new(&MODULATED);
        parameters.set_plain(MODULATED_LEVEL, 50.0);
        let mut processor = Bypassable::new(Modulated(Vec::new()), 1, 0, 0, 64, 48_000.0, false)
            .holding_values(parameters.snapshot());
        let play = |processor: &mut Bypassable<Modulated>, frames: usize| {
            processor.processor.0.clear();
            let mut samples = vec![0.0; frames];
            process(processor, &mut [samples.as_mut_slice()], &parameters);
            processor.processor.0.clone()
        };
        // Within the range, from each modulation's frame, the value itself unchanged.
        processor.modulate_at(0, 10, 20.0);
        processor.modulate_at(0, 20, 80.0);
        assert_eq!(
            play(&mut processor, 32),
            [(10, 50.0, 50.0), (10, 70.0, 50.0), (12, 100.0, 50.0)]
        );
        // It holds in the blocks after.
        assert_eq!(play(&mut processor, 8), [(8, 100.0, 50.0)]);
        assert_eq!(parameters.plain(MODULATED_LEVEL), 50.0);
        // A reset keeps it, as a sleep does; a state taken back ends it.
        processor.reset();
        assert_eq!(play(&mut processor, 8), [(8, 100.0, 50.0)]);
        processor.modulate_at(0, 0, -10.0);
        assert_eq!(play(&mut processor, 8), [(8, 40.0, 50.0)]);
        parameters.note_taken_back();
        assert_eq!(play(&mut processor, 8), [(8, 50.0, 50.0)]);
        // An amount that is not finite is none.
        processor.modulate_at(0, 0, f64::NAN);
        assert_eq!(play(&mut processor, 8), [(8, 50.0, 50.0)]);
        // The first frame can carry a fresh amount after the host has taken a state back.
        processor.modulate_at(0, 3, 25.0);
        parameters.note_taken_back();
        processor.modulate_at(0, 0, -20.0);
        assert_eq!(play(&mut processor, 8), [(8, 30.0, 50.0)]);
    }

    #[test]
    fn past_a_full_block_a_change_and_a_modulation_keep_each_other_s_changes() {
        let parameters = Parameters::new(&MODULATED);
        let mut processor = Bypassable::new(Modulated(Vec::new()), 1, 0, 0, 64, 48_000.0, false)
            .holding_values(parameters.snapshot());
        let play = |processor: &mut Bypassable<Modulated>| {
            processor.processor.0.clear();
            let mut samples = vec![0.0; 64];
            process(processor, &mut [samples.as_mut_slice()], &parameters);
            processor.processor.0.clone()
        };
        // Full, a modulation takes effect at once and drops the parameter's earlier modulations alone.
        processor.change_at(&parameters, 0, 8, 0.5);
        for _ in 1..CHANGES {
            processor.modulate_at(0, 63, 30.0);
        }
        processor.modulate_at(0, 32, 20.0);
        assert_eq!(play(&mut processor), [(8, 20.0, 0.0), (56, 70.0, 50.0)]);
        // Full, a change does as much, the parameter's modulations kept.
        processor.modulate_at(0, 16, 10.0);
        for _ in 1..CHANGES {
            processor.change_at(&parameters, 0, 63, 0.75);
        }
        processor.change_at(&parameters, 0, 40, 0.25);
        assert_eq!(play(&mut processor), [(16, 45.0, 25.0), (48, 35.0, 25.0)]);
    }

    #[test]
    fn changes_a_call_did_not_process_take_effect_before_the_next_block_s() {
        let (parameters, mut processor) = levels(64);
        // A call queues a change, then ends without a block.
        processor.change_at(&parameters, 0, 40, 0.25);
        processor.apply_changes(&parameters);
        assert_eq!(parameters.plain(0usize), 25.0);
        // The next block's own change is the one that holds.
        processor.change_at(&parameters, 0, 8, 0.75);
        play_levels(&mut processor, &parameters, 16);
        assert_eq!(processor.processor.0, [(8, 25.0), (8, 75.0)]);
        assert_eq!(parameters.plain(0usize), 75.0);
    }

    #[test]
    fn changes_at_one_frame_are_one_split_and_keep_the_host_s_order() {
        let (parameters, mut processor) = levels(64);
        processor.change_at(&parameters, 0, 8, 0.75);
        processor.change_at(&parameters, 0, 8, 0.5);
        play_levels(&mut processor, &parameters, 16);
        assert_eq!(processor.processor.0, [(8, 0.0), (8, 50.0)]);
    }

    #[test]
    fn changes_past_the_last_split_take_effect_there() {
        let (parameters, mut processor) = levels(128);
        let changes = MAX_SPLITS + 8;
        for frame in 1..=changes {
            processor.change_at(&parameters, 0, frame, frame as f64 / 100.0);
        }
        play_levels(&mut processor, &parameters, 64);
        let parts = &processor.processor.0;
        assert_eq!(parts.len(), MAX_SPLITS + 1);
        assert_eq!(parts[MAX_SPLITS - 1], (1, (MAX_SPLITS - 1) as f64));
        // The last split, at the cap, takes every change left, the last one's value.
        assert_eq!(parts[MAX_SPLITS], (64 - MAX_SPLITS, changes as f64));
    }

    /// Notes for each part whether an editor is open, and closes the one it holds open, if any.
    struct Watching {
        counted: Option<CountedEditor>,
        told: Vec<bool>,
    }

    impl Processor for Watching {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.told.push(block.editor_open());
            self.counted = None;
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_block_s_parts_agree_on_the_editor_that_closes_meanwhile() {
        let parameters = Parameters::new(&LEVEL);
        let editors = OpenEditors::default();
        let watching = Watching {
            counted: Some(editors.count()),
            told: Vec::new(),
        };
        let mut processor = Bypassable::new(watching, 1, 0, 0, 8, 48_000.0, false)
            .with_open_editors(editors.clone());
        for _ in 0..2 {
            processor.change_at(&parameters, 0, 4, 0.5);
            process(&mut processor, &mut [&mut [0.0; 8]], &parameters);
        }
        assert_eq!(processor.processor.told, [true, true, false, false]);
    }

    #[test]
    fn a_split_block_switches_the_bypass_at_its_frame() {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        // A step short of instant: the crossfade takes one sample at a rate of 100 Hz.
        let mut processor = Bypassable::new(Inverted { line: [0.0; 2] }, 1, 0, 0, 8, 100.0, false);
        processor.change_at(&parameters, bypass, 2, 1.0);
        assert_eq!(
            play(&mut processor, &parameters, &[1.0, 2.0, 3.0, 4.0]),
            [0.0, 0.0, 3.0, 4.0]
        );
    }

    /// Lowers the gain by as many decibels as its level reads, in each part. Its meters are the reduction, one it
    /// leaves, how far the level is above 30, and a correlation, which falls from 1 at 0 to -1 at 100.
    struct Reducing(f32);

    impl Processor for Reducing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0 = block.plain(0usize) as f32;
        }

        fn reset(&mut self) {}

        fn gain_reduction(&self) -> f32 {
            self.0
        }

        fn meters(&self, values: &mut [f32]) {
            values[0] = self.0;
            values[2] = self.0 - 30.0;
            values[3] = 1.0 - self.0 / 50.0;
        }
    }

    #[test]
    fn a_block_s_meters_join_its_parts_heard_as_their_kinds_say() {
        const METERS: [Meter; 5] = [
            Meter::new("Reduction", MeterKind::CompressorReduction),
            Meter::new("Left", MeterKind::Output),
            Meter::new("Change", MeterKind::GainChange),
            Meter::new("Phase", MeterKind::Phase),
            Meter::new("Phase Left", MeterKind::Phase),
        ];
        let parameters = Parameters::new(&LEVEL);
        let mut processor =
            Bypassable::new(Reducing(0.0), 1, 0, 0, 64, 48_000.0, false).with_meters(&METERS);
        let play = |processor: &mut Bypassable<Reducing>| {
            let mut samples = [0.0; 32];
            process(processor, &mut [samples.as_mut_slice()], &parameters);
            processor.meters().to_vec()
        };
        processor.change_at(&parameters, 0, 0, 0.25);
        processor.change_at(&parameters, 0, 10, 0.5);
        processor.change_at(&parameters, 0, 20, 0.1);
        // The second meter and the last, which the processor leaves, at rest.
        assert_eq!(play(&mut processor), [50.0, 0.0, 20.0, 0.0, 1.0]);
        let last = play(&mut processor);
        assert_eq!(last[..3], [10.0, 0.0, -20.0], "each block's own");
        assert!((last[3] - 0.8).abs() < 1e-6, "{last:?}");
        processor.change_at(&parameters, parameters.bypass_index(), 0, 1.0);
        assert_eq!(
            play(&mut processor),
            [0.0, 0.0, 0.0, 1.0, 1.0],
            "a bypassed block's is not heard"
        );
    }

    #[test]
    fn a_block_s_gain_reduction_is_the_most_of_its_parts_heard() {
        let parameters = Parameters::new(&LEVEL);
        let mut processor = Bypassable::new(Reducing(0.0), 1, 0, 0, 64, 48_000.0, false);
        let play = |processor: &mut Bypassable<Reducing>| {
            let mut samples = [0.0; 32];
            process(processor, &mut [samples.as_mut_slice()], &parameters);
            processor.gain_reduction()
        };
        processor.change_at(&parameters, 0, 0, 0.25);
        processor.change_at(&parameters, 0, 10, 0.5);
        processor.change_at(&parameters, 0, 20, 0.1);
        assert_eq!(play(&mut processor), 50.0);
        assert_eq!(play(&mut processor), 10.0, "each block's own");
        processor.change_at(&parameters, parameters.bypass_index(), 0, 1.0);
        assert_eq!(play(&mut processor), 0.0, "a bypassed block's is not heard");
    }

    /// Fails each part whose level is above the middle.
    struct Failing;

    impl Processor for Failing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            if block.normalized(0usize) > 0.5 {
                block.fail();
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_block_failed_where_a_part_heard_did() {
        let parameters = Parameters::new(&LEVEL);
        let mut processor = Bypassable::new(Failing, 1, 0, 0, 64, 48_000.0, false);
        let failed = |processor: &mut Bypassable<Failing>| {
            let mut samples = [0.0; 32];
            process(processor, &mut [samples.as_mut_slice()], &parameters);
            processor.failed()
        };
        processor.change_at(&parameters, 0, 10, 1.0);
        processor.change_at(&parameters, 0, 20, 0.0);
        assert!(failed(&mut processor), "in its middle alone");
        assert!(!failed(&mut processor), "each block's own");
        processor.change_at(&parameters, 0, 0, 1.0);
        processor.change_at(&parameters, parameters.bypass_index(), 0, 1.0);
        assert!(!failed(&mut processor), "a bypassed block is its input");
    }

    /// Notes, for each part, its key's channels and the key's first sample in each, or none, and writes 9 over its
    /// output.
    struct Keyed(Vec<Option<Vec<f32>>>);

    impl Processor for Keyed {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let key = block
                .key()
                .map(|key| key.iter().map(|channel| channel[0]).collect());
            self.0.push(key);
            for channel in block.channels() {
                channel.fill(9.0);
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn the_key_is_held_from_before_the_output_is_written_and_split_with_the_block() {
        let parameters = Parameters::new(&LEVEL);
        let mut processor =
            Bypassable::new(Keyed(Vec::with_capacity(8)), 2, 2, 0, 64, 48_000.0, false);
        // A mono key, beside a stereo main input, in a buffer the host gives for the output too.
        let mut shared: Vec<f32> = (0..16).map(|frame| frame as f32).collect();
        processor.hold_key(Some(&[&shared[..]]));
        let mut other = [0.0; 16];
        processor.change_at(&parameters, 0, 10, 0.5);
        process(
            &mut processor,
            &mut [&mut shared[..], &mut other[..]],
            &parameters,
        );
        assert_eq!(
            processor.processor.0,
            [Some(vec![0.0]), Some(vec![10.0])],
            "each part has the key's same frames, though the output was written"
        );
        // The next block has no key until one is held for it.
        let mut samples = [0.0; 8];
        process(&mut processor, &mut [&mut samples[..]], &parameters);
        assert_eq!(processor.processor.0[2], None);
    }

    #[test]
    fn a_stereo_key_reaches_a_mono_processor_and_no_key_is_none() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Keyed(Vec::with_capacity(4)), 1, 2, 0, 8, 48_000.0, false);
        let (left, right) = ([1.0; 4], [2.0; 4]);
        let play = |processor: &mut Bypassable<Keyed>, key: Option<&[&[f32]]>| {
            let mut samples = [0.0; 4];
            processor.hold_key(key);
            process(processor, &mut [&mut samples[..]], &parameters);
        };
        play(&mut processor, Some(&[&left[..], &right[..]]));
        play(&mut processor, None);
        play(&mut processor, Some(&[]));
        assert_eq!(processor.processor.0, [Some(vec![1.0, 2.0]), None, None]);
    }

    #[test]
    fn a_block_longer_than_the_key_held_has_no_key_past_it() {
        // A host block longer than the most it set up for: the key's frames past that are none of it.
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Keyed(Vec::with_capacity(4)), 1, 2, 0, 4, 48_000.0, false);
        let key = [3.0; 6];
        processor.hold_key(Some(&[&key[..]]));
        let mut samples = [0.0; 6];
        process(&mut processor, &mut [&mut samples[..]], &parameters);
        assert_eq!(processor.processor.0, [Some(vec![3.0]), None]);
    }

    /// Notes, for each block, whether it started over.
    struct Starts(Vec<bool>);

    impl Processor for Starts {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push(block.starts_over());
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_block_starts_over_after_a_reset_a_start_or_a_jump_and_otherwise_follows_on() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Starts(Vec::with_capacity(16)), 1, 0, 0, 4, 48_000.0, false);
        let mut samples = [0.0; 4];
        let mut play = |processor: &mut Bypassable<Starts>,
                        playing: bool,
                        position: Option<i64>,
                        frames: usize| {
            let transport = Transport {
                playing,
                position,
                ..Transport::default()
            };
            processor.process(
                &mut [&mut samples[..frames]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        };
        play(&mut processor, false, Some(0), 4); // the first block
        play(&mut processor, false, Some(0), 4); // stopped
        play(&mut processor, true, Some(0), 4); // playback starts
        play(&mut processor, true, Some(4), 4); // follows on
        play(&mut processor, true, Some(9), 4); // one sample off: rounding, follows on
        play(&mut processor, true, Some(100), 4); // a locate
        play(&mut processor, true, Some(0), 4); // a loop's wrap
        play(&mut processor, true, None, 4); // no position: follows on
        processor.reset();
        play(&mut processor, true, Some(8), 4); // after a reset
        assert_eq!(
            processor.processor.0,
            [true, false, true, false, false, true, true, false, true]
        );
        // A block longer than the processor's parts starts over in its first part only.
        processor.reset();
        let mut long = [0.0; 10];
        process(&mut processor, &mut [&mut long], &parameters);
        assert_eq!(processor.processor.0[9..], [true, false, false]);
    }

    /// A block's transport and length: whether it plays, its position and its frames.
    type Played = (bool, Option<i64>, usize);

    /// Whether each block of `blocks` starts over in `processor`.
    fn starts_of(processor: &mut Bypassable<Starts>, blocks: &[Played]) -> Vec<bool> {
        let parameters = Parameters::new(&LIST);
        processor.processor.0.clear();
        for &(playing, position, frames) in blocks {
            let transport = Transport::new()
                .with_playing(playing)
                .with_position(position);
            let mut samples = vec![0.0; frames];
            processor.process(
                &mut [&mut samples[..]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        }
        processor.processor.0.clone()
    }

    #[test]
    fn a_position_that_stands_still_is_a_jump_only_from_a_host_that_moves_it() {
        let cases: [(&str, &[Played], &[bool]); 7] = [
            (
                "a host that plays without moving it, in blocks of any length",
                &[
                    (true, Some(0), 8),
                    (true, Some(0), 8),
                    (true, Some(0), 3),
                    (true, Some(0), 1),
                    (true, Some(0), 8),
                ],
                &[true, false, false, false, false],
            ),
            (
                "a locate one block back",
                &[
                    (true, Some(0), 8),
                    (true, Some(8), 8),
                    (true, Some(16), 8),
                    (true, Some(8), 8),
                ],
                &[true, false, false, true],
            ),
            (
                "a loop of one block's length",
                &[
                    (true, Some(0), 8),
                    (true, Some(8), 8),
                    (true, Some(8), 8),
                    (true, Some(8), 8),
                ],
                &[true, false, true, true],
            ),
            (
                "playback stopped and started again at the same place",
                &[
                    (true, Some(0), 8),
                    (true, Some(0), 8),
                    (false, Some(0), 8),
                    (true, Some(0), 8),
                    (true, Some(0), 8),
                ],
                &[true, false, false, true, false],
            ),
            (
                "a host that moved it before a stop",
                &[
                    (true, Some(0), 8),
                    (true, Some(8), 8),
                    (false, Some(0), 8),
                    (true, Some(0), 8),
                    (true, Some(0), 8),
                ],
                &[true, false, false, true, true],
            ),
            (
                "a jump elsewhere after standing still, and standing still there",
                &[
                    (true, Some(0), 8),
                    (true, Some(0), 8),
                    (true, Some(100), 8),
                    (true, Some(100), 8),
                ],
                &[true, false, true, false],
            ),
            (
                "a block without a position between",
                &[(true, Some(0), 8), (true, None, 8), (true, Some(0), 8)],
                &[true, false, false],
            ),
        ];
        for (case, blocks, expected) in cases {
            let mut processor = Bypassable::new(Starts(Vec::new()), 1, 0, 0, 16, 48_000.0, false);
            assert_eq!(starts_of(&mut processor, blocks), expected, "{case}");
        }
    }

    #[test]
    fn a_reset_and_a_processor_in_another_s_place_keep_that_the_host_moves_the_position() {
        let make = || Bypassable::new(Starts(Vec::new()), 1, 0, 0, 16, 48_000.0, false);
        let mut processor = make();
        starts_of(&mut processor, &[(true, Some(0), 8), (true, Some(8), 8)]);
        processor.reset();
        let twice = [(true, Some(0), 8), (true, Some(0), 8)];
        assert_eq!(starts_of(&mut processor, &twice), [true, true]);
        let mut next = make();
        next.take_over(&mut processor);
        assert_eq!(starts_of(&mut next, &twice), [true, true]);
    }

    #[test]
    fn a_position_a_transport_within_the_block_set_is_not_where_the_block_started() {
        let mut processor = Bypassable::new(Starts(Vec::new()), 1, 0, 0, 16, 48_000.0, false);
        let playing = |position| {
            Transport::new()
                .with_playing(true)
                .with_position(Some(position))
        };
        processor.transport_at(4, playing(100));
        assert_eq!(
            starts_of(&mut processor, &[(true, Some(0), 8), (true, Some(100), 8)]),
            [true, true, true]
        );
    }

    #[test]
    fn at_a_position_that_stands_still_the_delayed_input_and_the_bypass_run_on() {
        /// Notes the delayed input.
        struct Delayed(Vec<f32>);

        impl Processor for Delayed {
            fn process(&mut self, block: &mut Block<'_, '_>) {
                self.0.extend_from_slice(block.delayed_input(0));
            }

            fn reset(&mut self) {}
        }

        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor = Bypassable::new(Delayed(Vec::new()), 1, 0, 2, 4, 48_000.0, true);
        let mut samples: Vec<f32> = (1..=9).map(|sample| sample as f32).collect();
        for block in samples.chunks_mut(3) {
            processor.process(
                &mut [block],
                &parameters,
                Transport::new().with_playing(true).with_position(Some(0)),
                ProcessMode::Realtime,
            );
        }
        let delayed = [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        assert_eq!(processor.processor.0, delayed);
        assert_eq!(samples, delayed);
    }

    #[test]
    fn positions_at_the_ends_of_the_range_follow_on_and_jump_without_overflowing() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Starts(Vec::with_capacity(8)), 1, 0, 0, 4, 48_000.0, false);
        let mut samples = [0.0; 4];
        let mut play = |processor: &mut Bypassable<Starts>, position: i64| {
            let transport = Transport {
                playing: true,
                position: Some(position),
                ..Transport::default()
            };
            processor.process(
                &mut [&mut samples[..]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        };
        play(&mut processor, i64::MAX - 2); // the first block
        play(&mut processor, i64::MAX); // past the end, held there: follows on
        play(&mut processor, i64::MIN); // as far away as can be
        assert_eq!(processor.processor.0, [true, false, true]);
    }

    /// Notes each part's frames, where its transport plays from, and whether it started over.
    struct Moving(Vec<(usize, Option<i64>, bool)>);

    impl Processor for Moving {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let transport = block.transport();
            let at = transport.playing().then(|| transport.position()).flatten();
            self.0.push((block.frames(), at, block.starts_over()));
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_transport_within_a_block_splits_it_there_and_starts_over_where_it_jumps() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Moving(Vec::with_capacity(16)), 1, 0, 0, 64, 48_000.0, false);
        let playing = |position| {
            Transport::new()
                .with_playing(true)
                .with_position(Some(position))
        };
        let play = |processor: &mut Bypassable<Moving>, transport| {
            let mut samples = [0.0; 16];
            processor.process(
                &mut [&mut samples[..]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        };
        // A locate within a block: the part from it plays from there, and starts over.
        processor.transport_at(8, playing(108));
        play(&mut processor, playing(0));
        // The next block follows on from where the last transport left it.
        play(&mut processor, playing(116));
        // One at the block's first frame is the block's; one that follows on splits the block without starting over.
        processor.transport_at(4, playing(504));
        processor.transport_at(0, playing(500));
        play(&mut processor, playing(132));
        // Playback stopping within a block.
        processor.transport_at(8, Transport::new());
        play(&mut processor, playing(516));
        assert_eq!(
            processor.processor.0,
            [
                (8, Some(0), true),
                (8, Some(108), true),
                (16, Some(116), false),
                (4, Some(500), true),
                (12, Some(504), false),
                (8, Some(516), false),
                (8, None, false),
            ]
        );
    }

    #[test]
    fn a_block_of_no_frames_neither_starts_over_nor_moves_the_transport_on() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Starts(Vec::with_capacity(8)), 1, 0, 0, 4, 48_000.0, false)
                .with_events(true, false);
        let mut samples = [0.0; 4];
        let playing = |position| Transport {
            playing: true,
            position: Some(position),
            ..Transport::default()
        };
        processor.process_frames(
            4,
            &mut [&mut samples[..]],
            &parameters,
            playing(0),
            ProcessMode::Realtime,
        );
        // Events alone, without the host's transport, between two blocks that follow on.
        assert!(processor.push_event(Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)))));
        processor.process_frames(
            0,
            &mut [&mut samples[..0]],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        processor.process_frames(
            4,
            &mut [&mut samples[..]],
            &parameters,
            playing(4),
            ProcessMode::Realtime,
        );
        assert_eq!(processor.processor.0, [true, false, false]);
    }

    /// Notes each part's transport.
    struct Transports(Vec<Transport>);

    impl Processor for Transports {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push(*block.transport());
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_split_block_s_parts_move_on_at_the_tempo_and_the_sample_rate() {
        let parameters = Parameters::new(&LIST);
        // Parts of 24 frames at 48 kHz and 120 BPM: half a millisecond, and as a quarter note is 24,000 frames, 1/1000
        // of one.
        let mut processor = Bypassable::new(
            Transports(Vec::with_capacity(4)),
            1,
            0,
            0,
            24,
            48_000.0,
            false,
        );
        let transport = Transport::new()
            .with_playing(true)
            .with_tempo(Some(120.0))
            .with_beats(Some(8.0))
            .with_bar_start(Some(8.0))
            .with_bar_number(Some(2))
            .with_position(Some(96_000))
            .with_steady_position(Some(i64::MAX - 1))
            .with_system_time(Some(1_000))
            .with_selection(Some((5, 6)));
        let given = transport.with_seconds(Some(7.0));
        for transport in [transport, given] {
            processor.process(
                &mut [&mut [0.0; 48]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        }
        let later = transport
            .with_beats(Some(8.001))
            .with_position(Some(96_024))
            .with_steady_position(Some(i64::MAX))
            .with_system_time(Some(501_000));
        assert_eq!(
            processor.processor.0,
            [
                transport.with_seconds(Some(2.0)),
                later.with_seconds(Some(96_024.0 / 48_000.0)),
                given,
                later.with_seconds(Some(7.0005)),
            ]
        );
        // A 6/8 bar is three quarters long. The second part lands on its successor.
        let crossing = transport
            .with_beats(Some(10.999))
            .with_time_signature(Some(crate::TimeSignature::new(6, 8)));
        processor.process(
            &mut [&mut [0.0; 48]],
            &parameters,
            crossing,
            ProcessMode::Realtime,
        );
        let next = processor.processor.0.last().unwrap();
        assert_eq!(next.bar_start(), Some(11.0));
        assert_eq!(next.bar_number(), Some(3));
        // Stopped, the timeline stands still, while the host's own counts go on.
        let stopped = given.with_playing(false);
        processor.process(
            &mut [&mut [0.0; 48]],
            &parameters,
            stopped,
            ProcessMode::Realtime,
        );
        let next = processor.processor.0.last();
        let expected = stopped
            .with_steady_position(Some(i64::MAX))
            .with_system_time(Some(501_000));
        assert_eq!(next, Some(&expected));
    }

    #[test]
    fn a_transport_within_a_block_has_its_own_position_in_seconds() {
        let parameters = Parameters::new(&LIST);
        let mut processor = Bypassable::new(
            Transports(Vec::with_capacity(4)),
            1,
            0,
            0,
            64,
            48_000.0,
            false,
        );
        let playing = |position| {
            Transport::new()
                .with_playing(true)
                .with_position(Some(position))
        };
        processor.transport_at(8, playing(144_000));
        processor.process(
            &mut [&mut [0.0; 16]],
            &parameters,
            playing(48_000),
            ProcessMode::Realtime,
        );
        let seconds = processor.processor.0.iter().map(Transport::seconds);
        assert!(seconds.eq([Some(1.0), Some(3.0)]));
    }

    /// Notes whether a denormal computed while processing came out as zero.
    struct Denormal(Option<bool>);

    impl Processor for Denormal {
        fn process(&mut self, _block: &mut Block<'_, '_>) {
            let quarter = std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.25);
            self.0 = Some(quarter == 0.0);
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn the_processor_runs_with_denormals_flushed() {
        let parameters = Parameters::new(&LIST);
        let mut processor = Bypassable::new(Denormal(None), 1, 0, 0, 4, 48_000.0, false);
        let mut samples = [0.0; 4];
        process(&mut processor, &mut [&mut samples], &parameters);
        assert_eq!(processor.processor.0, Some(true));
    }

    #[test]
    fn a_reset_starts_the_processor_and_the_bypass_s_delay_over() {
        let input = [1.0, 2.0, 3.0, 4.0, 5.0];
        for bypassed in [false, true] {
            let parameters = Parameters::new(&LIST);
            parameters.set_normalized(parameters.bypass_index(), f64::from(u8::from(bypassed)));
            let mut processor =
                Bypassable::new(Inverted { line: [0.0; 2] }, 1, 0, 2, 3, 48_000.0, bypassed);
            play(&mut processor, &parameters, &input);
            processor.reset();
            assert_eq!(
                play(&mut processor, &parameters, &input),
                run(bypassed, &input)
            );
        }
    }

    #[test]
    fn active_the_output_is_the_processors() {
        assert_eq!(
            run(false, &[1.0, 2.0, 3.0, 4.0, 5.0]),
            [0.0, 0.0, -1.0, -2.0, -3.0]
        );
    }

    #[test]
    fn bypassed_the_output_is_the_input_delayed_by_the_latency() {
        assert_eq!(
            run(true, &[1.0, 2.0, 3.0, 4.0, 5.0]),
            [0.0, 0.0, 1.0, 2.0, 3.0]
        );
    }

    /// Outputs the input as the bypass delays it.
    struct Dry;

    impl Processor for Dry {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for frame in 0..block.frames() {
                let delayed = block.delayed_input(0)[frame];
                block.channels()[0][frame] = delayed;
            }
            assert!(block.delayed_input(1).is_empty());
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn the_delayed_input_is_in_step_with_the_latency_across_split_parts() {
        let parameters = Parameters::new(&LIST);
        let mut processor = Bypassable::new(Dry, 1, 0, 2, 3, 48_000.0, false);
        let mut samples = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        process(&mut processor, &mut [samples.as_mut_slice()], &parameters);
        assert_eq!(samples, [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn the_editor_s_reset_request_starts_the_next_block_over_once() {
        let parameters = Parameters::new(&LIST);
        let request = ResetRequest::default();
        // Two processors of one instance, as each channel's of an AU may be: the request reaches both.
        let mut processors = [(); 2].map(|()| {
            Bypassable::new(Starts(Vec::with_capacity(8)), 1, 0, 0, 4, 48_000.0, false)
                .with_reset_request(request.clone())
        });
        let mut samples = [0.0; 4];
        let mut play = || {
            for processor in &mut processors {
                process(processor, &mut [&mut samples[..]], &parameters);
            }
        };
        play();
        play();
        request.request();
        play();
        play();
        for processor in processors {
            assert_eq!(processor.processor.0, [true, false, true, false]);
        }
    }

    #[test]
    fn after_a_jump_the_bypass_s_delayed_input_starts_from_silence() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor =
            Bypassable::new(Inverted { line: [0.0; 2] }, 1, 0, 2, 3, 48_000.0, true);
        let play = |processor: &mut Bypassable<Inverted>, position: i64| {
            let mut samples = [1.0, 2.0, 3.0];
            let transport = Transport {
                playing: true,
                position: Some(position),
                ..Transport::default()
            };
            processor.process(
                &mut [samples.as_mut_slice()],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
            samples
        };
        assert_eq!(play(&mut processor, 0), [0.0, 0.0, 1.0]);
        assert_eq!(play(&mut processor, 3), [2.0, 3.0, 1.0], "follows on");
        assert_eq!(play(&mut processor, 100), [0.0, 0.0, 1.0], "a locate");
        let playing = Transport::new().with_playing(true);
        processor.transport_at(1, playing.with_position(Some(200)));
        assert_eq!(
            play(&mut processor, 103),
            [2.0, 0.0, 0.0],
            "one within the block"
        );
        assert_eq!(play(&mut processor, 202), [2.0, 3.0, 1.0], "follows on");
        processor.transport_at(1, playing.with_position(Some(206)));
        assert_eq!(
            play(&mut processor, 205),
            [2.0, 3.0, 1.0],
            "one within the block that follows on"
        );
    }

    #[test]
    fn a_jump_drops_the_bypass_on_its_way_to_the_output() {
        let parameters = Parameters::new(&LIST);
        let mut processor =
            Bypassable::new(Inverted { line: [0.0; 2] }, 1, 0, 2, 4, 48_000.0, false)
                .with_aligned_bypass();
        let mut play = |position: i64, bypassed: bool, frames: usize| {
            parameters.set_normalized(parameters.bypass_index(), f64::from(u8::from(bypassed)));
            let mut samples = vec![1.0; frames];
            let transport = Transport {
                playing: true,
                position: Some(position),
                ..Transport::default()
            };
            processor.process(
                &mut [samples.as_mut_slice()],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
            samples
        };
        assert_eq!(play(0, false, 4), [0.0, 0.0, -1.0, -1.0]);
        assert_eq!(play(4, true, 1), [-1.0], "on its way");
        // Had it stayed on its way, the input would mix into the processor's output after the jump's block.
        assert_eq!(play(100, false, 4), [-1.0; 4]);
        assert_eq!(play(104, false, 4), [-1.0; 4]);
    }

    /// Reads the level twice a part, changing it between the reads as another thread could.
    struct Rereading {
        parameters: Arc<Parameters>,
        reads: Vec<(f64, f64)>,
    }

    impl Processor for Rereading {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let first = block.plain(0usize);
            self.parameters.set_plain(0usize, first + 10.0);
            self.reads.push((first, block.plain(0usize)));
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_block_s_values_hold_while_another_thread_changes_the_parameters() {
        let parameters = Arc::new(Parameters::new(&LEVEL));
        let mut processor = Bypassable::new(
            Rereading {
                parameters: Arc::clone(&parameters),
                reads: Vec::new(),
            },
            1,
            0,
            0,
            4,
            48_000.0,
            false,
        )
        .holding_values(parameters.snapshot());
        let mut samples = [0.0f32; 8];
        process(&mut processor, &mut [&mut samples], &parameters);
        assert_eq!(
            processor.processor.reads,
            [(0.0, 0.0), (10.0, 10.0)],
            "each part reads its values as it starts"
        );
    }

    /// Notes each part's frames and its events' offsets, and sends each event back at its offset.
    struct Echo(Vec<(usize, Vec<usize>)>);

    impl Processor for Echo {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let events = block.events();
            self.0.push((
                block.frames(),
                events.iter().map(|event| event.offset).collect(),
            ));
            for event in events {
                block.send(event);
            }
        }

        fn reset(&mut self) {}
    }

    fn note_on(offset: usize, key: u8) -> Event<'static> {
        Event::new(offset, Message::NoteOn(Note::new(0, key, 1.0)))
    }

    fn note_off(offset: usize, key: u8) -> Event<'static> {
        Event::new(offset, Message::NoteOff(Note::new(0, key, 0.0)))
    }

    /// A MIDI effect, without audio, that echoes its events, lagging `latency`, in parts of up to `max_frames`.
    fn echo(latency: u32, max_frames: usize, bypassed: bool) -> Bypassable<Echo> {
        Bypassable::new(
            Echo(Vec::new()),
            0,
            0,
            latency,
            max_frames,
            48_000.0,
            bypassed,
        )
        .with_events(true, true)
    }

    /// Processes a block of `frames` frames without audio, with `events`; the events it sent.
    fn play_events<T: Processor>(
        processor: &mut Bypassable<T>,
        parameters: &Parameters,
        frames: usize,
        events: &[Event<'_>],
    ) -> Vec<(usize, Message<'static>)> {
        play_events_with(processor, parameters, frames, events, Transport::default())
    }

    /// Processes a block of `frames` frames without audio, with `events` and `transport`; the events it sent.
    fn play_events_with<T: Processor>(
        processor: &mut Bypassable<T>,
        parameters: &Parameters,
        frames: usize,
        events: &[Event<'_>],
        transport: Transport,
    ) -> Vec<(usize, Message<'static>)> {
        for &event in events {
            assert!(processor.push_event(event));
        }
        processor.process_frames(
            frames,
            &mut [],
            parameters,
            transport,
            ProcessMode::Realtime,
        );
        processor
            .output_events()
            .iter()
            .map(|event| {
                let message = match event.message {
                    Message::SysEx(_) => Message::SysEx(&[]),
                    Message::NoteOn(note) => Message::NoteOn(note),
                    Message::NoteOff(note) => Message::NoteOff(note),
                    _ => Message::ProgramChange {
                        channel: 0,
                        program: 0,
                    },
                };
                (event.offset, message)
            })
            .collect()
    }

    fn offsets(sent: &[(usize, Message<'static>)]) -> Vec<usize> {
        sent.iter().map(|&(offset, _)| offset).collect()
    }

    #[test]
    fn each_part_takes_the_events_it_holds_and_sends_them_back_from_the_block_s_start() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 4, false);
        let events: Vec<_> = [0, 3, 4, 7, 12].map(|offset| note_on(offset, 60)).to_vec();
        let sent = play_events(&mut processor, &parameters, 10, &events);
        assert_eq!(
            processor.processor.0,
            [(4, vec![0, 3]), (4, vec![0, 3]), (2, vec![1])],
            "an event past the block's end at its last part's last frame"
        );
        assert_eq!(offsets(&sent), [0, 3, 4, 7, 9]);
        // A block of no frames hands its events on in a part of none.
        processor.processor.0.clear();
        let sent = play_events(&mut processor, &parameters, 0, &[note_on(5, 61)]);
        assert_eq!(processor.processor.0, [(0, vec![0])]);
        assert_eq!(offsets(&sent), [0]);
        // Without events, a block of no frames is not processed, and sends nothing.
        processor.processor.0.clear();
        assert!(play_events(&mut processor, &parameters, 0, &[]).is_empty());
        assert!(processor.processor.0.is_empty());
    }

    #[test]
    fn a_change_splits_the_events_with_the_block() {
        let parameters = Parameters::new(&LEVEL);
        let mut processor =
            Bypassable::new(Echo(Vec::new()), 0, 0, 0, 64, 48_000.0, false).with_events(true, true);
        processor.change_at(&parameters, 0, 5, 0.5);
        let sent = play_events(
            &mut processor,
            &parameters,
            8,
            &[note_on(2, 60), note_on(5, 61), note_on(6, 62)],
        );
        assert_eq!(processor.processor.0, [(5, vec![2]), (3, vec![0, 1])]);
        assert_eq!(offsets(&sent), [2, 5, 6]);
    }

    #[test]
    fn bypassed_the_events_pass_on_delayed_by_the_latency_and_the_notes_left_playing_end() {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        parameters.set_normalized(bypass, 1.0);
        let mut processor = echo(3, 8, true);
        let sysex = Event::new(2, Message::SysEx(&[0xF0, 1, 0xF7]));
        let sent = play_events(&mut processor, &parameters, 4, &[note_on(0, 60), sysex]);
        assert_eq!(
            sent,
            [(3, Message::NoteOn(Note::new(0, 60, 1.0)))],
            "the processor's own events are not heard"
        );
        assert_eq!(
            processor.processor.0,
            [(4, vec![0, 2])],
            "the processor runs"
        );
        assert_eq!(processor.output_events().iter().count(), 1);
        let sent: Vec<Event<'_>> = {
            play_events(&mut processor, &parameters, 4, &[]);
            processor.output_events().iter().collect()
        };
        assert_eq!(sent, [Event::new(1, Message::SysEx(&[0xF0, 1, 0xF7]))]);
        // An event still waiting as the bypass ends is not passed on; the note passed on ends.
        assert!(play_events(&mut processor, &parameters, 4, &[note_on(3, 62)]).is_empty());
        parameters.set_normalized(bypass, 0.0);
        let sent = play_events(&mut processor, &parameters, 4, &[note_on(1, 64)]);
        assert_eq!(
            sent,
            [
                (0, Message::NoteOff(Note::new(0, 60, 0.0))),
                (1, Message::NoteOn(Note::new(0, 64, 1.0))),
            ]
        );
        // The bypass switching within a block ends the processor's notes at the switch.
        processor.change_at(&parameters, bypass, 2, 1.0);
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert_eq!(sent, [(2, Message::NoteOff(Note::new(0, 64, 0.0)))]);
    }

    #[test]
    fn a_live_event_stays_live_through_the_processor_and_passed_on_and_an_end_of_plugframe_s_is_none()
     {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        let live = |event: Event<'static>| Event {
            live: true,
            ..event
        };
        let sysex = Event::new(3, Message::SysEx(&[0xF0, 0xF7]));
        // A block of two parts.
        let played = [live(note_on(5, 60)), note_on(1, 61), live(sysex)];
        let mut processor = echo(2, 4, false);
        let sent = |processor: &mut Bypassable<Echo>, events: &[Event<'_>]| -> Vec<(usize, bool)> {
            play_events(processor, &parameters, 8, events);
            let sent = processor.output_events();
            sent.iter()
                .map(|event| (event.offset, event.live))
                .collect()
        };
        assert_eq!(
            sent(&mut processor, &played),
            [(1, false), (3, true), (5, true)]
        );
        parameters.set_normalized(bypass, 1.0);
        assert_eq!(
            sent(&mut processor, &played),
            [(0, false), (0, false), (3, false), (5, true), (7, true)],
            "the ends of the two notes left playing, then the host's events, the latency later"
        );
    }

    #[test]
    fn a_block_after_a_reset_first_ends_the_notes_left_playing() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 8, false);
        play_events(
            &mut processor,
            &parameters,
            4,
            &[note_on(0, 60), note_on(1, 61), note_off(2, 60)],
        );
        processor.reset();
        let sent = play_events(&mut processor, &parameters, 4, &[note_on(3, 62)]);
        assert_eq!(
            sent,
            [
                (0, Message::NoteOff(Note::new(0, 61, 0.0))),
                (3, Message::NoteOn(Note::new(0, 62, 1.0))),
            ]
        );
        for controller in [120, 123] {
            let mut processor = echo(0, 8, false);
            let end = Message::ControlChange {
                channel: 0,
                controller,
                value: 0.0,
            };
            let other = Event::new(1, Message::NoteOn(Note::new(1, 60, 1.0)));
            play_events(
                &mut processor,
                &parameters,
                4,
                &[note_on(0, 60), other, Event::new(2, end)],
            );
            processor.reset();
            assert_eq!(
                play_events(&mut processor, &parameters, 4, &[]),
                [(0, Message::NoteOff(Note::new(1, 60, 0.0)))],
                "controller {controller} ended channel 0 already"
            );
        }
    }

    /// Sends each note of the host's through the second of its two outputs, and its note ons through the first too.
    struct Splitter;

    impl Processor for Splitter {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for event in block.events() {
                assert!(block.send(event.with_output(1)));
                if matches!(event.message, Message::NoteOn(_)) {
                    block.send(event);
                }
                assert!(
                    !block.send(event.with_output(2)),
                    "an output the plugin has not"
                );
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_note_left_playing_ends_through_the_output_it_went_out_of_and_the_host_s_pass_on_through_the_first()
     {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        let mut processor = Bypassable::new(Splitter, 0, 0, 0, 8, 48_000.0, false)
            .with_events(true, true)
            .with_midi_outputs(2);
        let sent = |processor: &mut Bypassable<Splitter>, events: &[Event<'_>]| -> Vec<Event<'_>> {
            play_events(processor, &parameters, 4, events);
            processor
                .output_events()
                .iter()
                .map(|event| {
                    match event.message {
                        Message::NoteOn(note) => Event::new(event.offset, Message::NoteOn(note)),
                        Message::NoteOff(note) => Event::new(event.offset, Message::NoteOff(note)),
                        _ => Event::new(event.offset, Message::SysEx(&[])),
                    }
                    .with_output(event.output)
                })
                .collect()
        };
        let events = [note_on(0, 60), note_on(1, 61), note_off(2, 60)];
        assert_eq!(
            sent(&mut processor, &events),
            [
                note_on(0, 60).with_output(1),
                note_on(0, 60),
                note_on(1, 61).with_output(1),
                note_on(1, 61),
                note_off(2, 60).with_output(1),
            ]
        );
        let left = [
            note_off(0, 60),
            note_off(0, 61),
            note_off(0, 61).with_output(1),
        ];
        let mut new = Bypassable::new(Splitter, 0, 0, 0, 8, 48_000.0, false)
            .with_events(true, true)
            .with_midi_outputs(2);
        new.take_over(&mut processor);
        assert_eq!(sent(&mut new, &[]), left, "a processor in its place");
        sent(&mut new, &events);
        new.reset();
        assert_eq!(sent(&mut new, &[]), left, "a reset");
        parameters.set_normalized(bypass, 1.0);
        assert_eq!(sent(&mut new, &events), events, "bypassed");
    }

    #[test]
    fn of_two_notes_of_a_key_the_one_left_playing_ends_after_a_reset() {
        let parameters = Parameters::new(&LIST);
        let on =
            |offset, id| Event::new(offset, Message::NoteOn(Note::new(0, 60, 1.0).with_id(id)));
        let off = |id| Event::new(3, Message::NoteOff(Note::new(0, 60, 0.0).with_id(id)));
        let every = (0, Message::NoteOff(Note::new(0, 60, 0.0)));
        for (events, left) in [
            (&[on(0, 1), on(1, 2), off(1)][..], &[every][..]),
            (&[on(0, 1), on(1, 2)], &[every]),
            (&[on(0, 1), on(1, 2), off(1), off(2)], &[]),
            (&[on(0, 1), on(1, 2), note_off(3, 60)], &[]),
        ] {
            let mut processor = echo(0, 8, false);
            play_events(&mut processor, &parameters, 4, events);
            processor.reset();
            let sent = play_events(&mut processor, &parameters, 4, &[]);
            assert_eq!(sent, left, "after {events:?}");
        }
    }

    #[test]
    fn a_block_that_starts_over_bypassed_ends_of_a_key_the_note_whose_note_off_was_waiting() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor = echo(4, 8, true);
        let at = |position| Transport {
            playing: true,
            position: Some(position),
            ..Transport::default()
        };
        let note = |id| Note::new(0, 60, 0.0).with_id(id);
        let on = |offset, id| Event::new(offset, Message::NoteOn(note(id)));
        let off = |offset, id| Event::new(offset, Message::NoteOff(note(id)));
        play_events_with(&mut processor, &parameters, 8, &[], at(-8));
        play_events_with(
            &mut processor,
            &parameters,
            8,
            &[on(0, 1), on(1, 2), on(5, 3), off(6, 3), off(7, 2)],
            at(0),
        );
        let sent = play_events_with(&mut processor, &parameters, 8, &[], at(0));
        assert_eq!(
            sent,
            [(0, Message::NoteOff(note(2)))],
            "neither the note held nor the one that never played"
        );
        processor.reset();
        let sent = play_events_with(&mut processor, &parameters, 8, &[], at(8));
        assert_eq!(sent, [(0, Message::NoteOff(Note::new(0, 60, 0.0)))]);
    }

    #[test]
    fn a_processor_that_takes_another_s_place_first_ends_the_notes_it_left_playing() {
        let parameters = Parameters::new(&LIST);
        let mut old = echo(0, 8, false);
        play_events(
            &mut old,
            &parameters,
            4,
            &[note_on(0, 60), note_on(1, 61), note_off(2, 60)],
        );
        let mut new = echo(0, 8, false);
        new.take_over(&mut old);
        let sent = play_events(&mut new, &parameters, 4, &[note_on(3, 62)]);
        assert_eq!(
            sent,
            [
                (0, Message::NoteOff(Note::new(0, 61, 0.0))),
                (3, Message::NoteOn(Note::new(0, 62, 1.0))),
            ]
        );
        let mut quiet = echo(0, 8, false);
        quiet.take_over(&mut echo(0, 8, false));
        assert!(play_events(&mut quiet, &parameters, 4, &[]).is_empty());
    }

    #[test]
    fn a_full_output_drops_and_counts_what_does_not_fit() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 8, false);
        for _ in 0..crate::event::MAX_BLOCK_EVENTS {
            assert!(processor.push_event(note_on(0, 60)));
        }
        assert!(
            !processor.push_event(note_on(0, 60)),
            "the input's room is full"
        );
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert_eq!(sent.len(), crate::event::MAX_BLOCK_EVENTS);
        assert_eq!(processor.dropped_events(), 0);
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert!(sent.is_empty(), "each block's output is its own");
    }

    /// Notes each part's input and whether its channels started silent, and writes the input's first channel times
    /// one more than its index into each.
    struct Spread(Vec<(Vec<f32>, bool)>);

    impl Processor for Spread {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let input = block.input();
            let first = input
                .first()
                .map(|channel| channel.to_vec())
                .unwrap_or_default();
            let silent = block
                .channels()
                .iter()
                .all(|channel| channel.iter().all(|&sample| sample == 0.0));
            self.0.push((first.clone(), silent));
            for (index, channel) in block.channels().iter_mut().enumerate() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = first.get(frame).copied().unwrap_or(1.0) * (index + 1) as f32;
                }
            }
            // What was written is the output, not the input.
            assert_eq!(
                block.input_silent(),
                first.iter().all(|&sample| sample == 0.0)
            );
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn an_input_of_another_layout_comes_apart_from_the_channels_which_start_silent() {
        let parameters = Parameters::new(&LIST);
        // Mono in, stereo out.
        let mut processor =
            Bypassable::new(Spread(Vec::new()), 2, 0, 0, 8, 100.0, false).with_input_channels(1);
        let input = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        // The host gives the output in the input's buffer.
        let mut left = input;
        let mut right = [9.0; 6];
        // A change splits the block.
        processor.change_at(&parameters, parameters.bypass_index(), 4, 0.0);
        processor.hold_input(Some(&[&left[..]]));
        process(&mut processor, &mut [&mut left, &mut right], &parameters);
        assert_eq!(
            processor.processor.0,
            [(vec![1.0, 2.0, 3.0, 4.0], true), (vec![5.0, 6.0], true)]
        );
        assert_eq!(left, input);
        assert_eq!(right, input.map(|sample| sample * 2.0));
        // Bypassed, the mono input reaches both channels.
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut left = input;
        let mut right = [9.0; 6];
        processor.hold_input(Some(&[&left[..]]));
        process(&mut processor, &mut [&mut left, &mut right], &parameters);
        assert_eq!((left, right), (input, input));
        // A block without an input has a silent one.
        processor.processor.0.clear();
        let (mut left, mut right) = ([9.0; 2], [9.0; 2]);
        process(&mut processor, &mut [&mut left, &mut right], &parameters);
        assert_eq!(processor.processor.0, [(vec![0.0, 0.0], true)]);
        assert_eq!((left, right), ([0.0; 2], [0.0; 2]));
    }

    #[test]
    fn an_instrument_bypassed_fades_to_silence() {
        let parameters = Parameters::new(&LIST);
        // A crossfade of 4 samples at 400 Hz.
        let mut processor =
            Bypassable::new(Spread(Vec::new()), 1, 0, 0, 8, 400.0, false).with_input_channels(0);
        processor.change_at(&parameters, parameters.bypass_index(), 2, 1.0);
        let mut samples = [9.0; 8];
        process(&mut processor, &mut [&mut samples], &parameters);
        assert_eq!(samples, [1.0, 1.0, 0.75, 0.5, 0.25, 0.0, 0.0, 0.0]);
        assert!(
            processor
                .processor
                .0
                .iter()
                .all(|(input, _)| input.is_empty())
        );
    }

    #[test]
    fn a_midi_effect_given_channels_processes_its_frames_and_events() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 8, false);
        assert!(processor.push_event(note_on(1, 60)));
        let mut dummy = [0.0f32; 2];
        processor.process_frames(
            4,
            &mut [&mut dummy],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(processor.processor.0, [(4, vec![1])]);
        assert_eq!(processor.output_events().len(), 1);
    }

    /// In its first part unbypassed, sends a note on of each key of channel 0, then controller changes, past the
    /// output's room by one; notes how many sends failed.
    struct Flood {
        sent: bool,
        failed: usize,
    }

    impl Processor for Flood {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            if self.sent || block.bypassed() {
                return;
            }
            self.sent = true;
            for index in 0..=crate::event::MAX_BLOCK_EVENTS {
                let message = match u8::try_from(index) {
                    Ok(key) if key < 128 => Message::NoteOn(Note::new(0, key, 1.0)),
                    _ => Message::ControlChange {
                        channel: 0,
                        controller: 1,
                        value: 0.5,
                    },
                };
                if !block.send(Event::new(0, message)) {
                    self.failed += 1;
                }
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn notes_left_playing_that_do_not_fit_end_in_the_next_block() {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        let mut processor = Bypassable::new(
            Flood {
                sent: false,
                failed: 0,
            },
            0,
            0,
            0,
            8,
            48_000.0,
            false,
        )
        .with_events(false, true);
        processor.change_at(&parameters, bypass, 2, 1.0);
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert_eq!(processor.processor.failed, 1, "one past the room");
        assert_eq!(sent.len(), crate::event::MAX_BLOCK_EVENTS);
        assert_eq!(
            processor.dropped_events(),
            1 + 128,
            "and the note offs at the switch"
        );
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert_eq!(sent.len(), 128);
        assert!(sent.iter().enumerate().all(|(key, &(offset, message))| {
            offset == 0 && message == Message::NoteOff(Note::new(0, key as u8, 0.0))
        }));
        assert!(play_events(&mut processor, &parameters, 4, &[]).is_empty());
    }

    /// Sends nothing.
    struct Mute;

    impl Processor for Mute {
        fn process(&mut self, _block: &mut Block<'_, '_>) {}

        fn reset(&mut self) {}
    }

    #[test]
    fn with_the_bypass_aligned_the_events_that_came_in_bypassed_pass_on_alone() {
        let parameters = Parameters::new(&LIST);
        let bypass = parameters.bypass_index();
        let mut processor = Bypassable::new(Mute, 0, 0, 4, 16, 48_000.0, false)
            .with_events(true, true)
            .with_aligned_bypass();
        // On from 2 to 5 and from 6: the second is on its way as the first ends at the output.
        for (frame, value) in [(2, 1.0), (5, 0.0), (6, 1.0)] {
            processor.change_at(&parameters, bypass, frame, value);
        }
        let events: Vec<_> = [1, 3, 5, 7].map(|offset| note_on(offset, 60)).to_vec();
        let sent = play_events(&mut processor, &parameters, 10, &events);
        assert_eq!(
            offsets(&sent),
            [7, 9],
            "the note on at 7 ends the bypass at 9"
        );
        let sent = play_events(&mut processor, &parameters, 10, &[]);
        assert_eq!(offsets(&sent), [1]);
    }

    #[test]
    fn events_waiting_to_pass_on_past_the_room_are_dropped_and_counted() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor = echo(100, 8, true);
        let events = vec![note_on(0, 60); crate::event::MAX_BLOCK_EVENTS];
        assert!(play_events(&mut processor, &parameters, 4, &events).is_empty());
        assert_eq!(processor.dropped_events(), 0);
        assert!(play_events(&mut processor, &parameters, 4, &[note_on(0, 61)]).is_empty());
        assert_eq!(processor.dropped_events(), 1);
    }

    #[test]
    fn the_notes_left_playing_are_each_key_of_each_channel_once() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 8, false);
        let last = Event::new(0, Message::NoteOn(Note::new(15, 127, 1.0)));
        let silent = Event::new(1, Message::NoteOn(Note::new(0, 60, 0.0)));
        play_events(
            &mut processor,
            &parameters,
            4,
            &[last, silent, note_on(2, 61), note_on(3, 61)],
        );
        processor.reset();
        let sent = play_events(&mut processor, &parameters, 4, &[]);
        assert_eq!(
            sent,
            [
                (0, Message::NoteOff(Note::new(0, 60, 0.0))),
                (0, Message::NoteOff(Note::new(0, 61, 0.0))),
                (0, Message::NoteOff(Note::new(15, 127, 0.0))),
            ]
        );
    }

    #[test]
    fn a_block_that_starts_over_as_playback_starts_leaves_the_notes_playing() {
        let parameters = Parameters::new(&LIST);
        let mut processor = echo(0, 8, false);
        play_events(&mut processor, &parameters, 4, &[note_on(0, 60)]);
        processor.process_frames(
            4,
            &mut [],
            &parameters,
            Transport {
                playing: true,
                position: Some(0),
                ..Transport::default()
            },
            ProcessMode::Realtime,
        );
        assert!(processor.output_events().is_empty());
    }

    #[test]
    fn a_block_that_starts_over_bypassed_ends_the_notes_whose_note_off_was_waiting() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor = echo(4, 8, true);
        let at = |position| Transport {
            playing: true,
            position: Some(position),
            ..Transport::default()
        };
        // The host moves the position, so that the same one again is a loop's wrap.
        play_events_with(&mut processor, &parameters, 8, &[], at(-8));
        let sent = play_events_with(
            &mut processor,
            &parameters,
            8,
            &[note_on(0, 60), note_off(7, 60), note_on(7, 62)],
            at(0),
        );
        assert_eq!(sent, [(4, Message::NoteOn(Note::new(0, 60, 1.0)))]);
        // A loop's wrap drops the note off waiting, and the note on of a note not playing.
        let sent = play_events_with(&mut processor, &parameters, 8, &[], at(0));
        assert_eq!(sent, [(0, Message::NoteOff(Note::new(0, 60, 0.0)))]);
        let sent = play_events_with(&mut processor, &parameters, 8, &[], at(8));
        assert!(sent.is_empty(), "the note ended once");
        processor.reset();
        assert!(
            play_events_with(&mut processor, &parameters, 8, &[], at(16)).is_empty(),
            "and is no longer playing"
        );
        let end = Message::ControlChange {
            channel: 0,
            controller: 120,
            value: 0.0,
        };
        play_events_with(
            &mut processor,
            &parameters,
            8,
            &[note_on(0, 60), Event::new(7, end)],
            at(24),
        );
        play_events_with(&mut processor, &parameters, 8, &[], at(0));
        assert_eq!(
            processor.output_events().iter().collect::<Vec<_>>(),
            [Event::new(0, end)]
        );
        // A jump within a block, as a note the block's part before it played waits for its note off.
        processor.transport_at(5, at(100));
        let sent = play_events_with(
            &mut processor,
            &parameters,
            8,
            &[note_on(0, 64), note_off(2, 64), note_on(3, 65)],
            at(8),
        );
        assert_eq!(
            sent,
            [
                (4, Message::NoteOn(Note::new(0, 64, 1.0))),
                (5, Message::NoteOff(Note::new(0, 64, 0.0))),
            ]
        );
        let sent = play_events_with(&mut processor, &parameters, 8, &[], at(103));
        assert!(sent.is_empty(), "nothing waits, and the note ended once");
    }

    #[test]
    fn past_the_last_split_the_last_part_takes_the_events_left() {
        let parameters = Parameters::new(&LEVEL);
        let mut processor = Bypassable::new(Echo(Vec::new()), 0, 0, 0, 128, 48_000.0, false)
            .with_events(true, true);
        for frame in 1..=MAX_SPLITS + 8 {
            processor.change_at(&parameters, 0, frame, frame as f64 / 100.0);
        }
        let events: Vec<_> = [0, 35, 50, 70].map(|offset| note_on(offset, 60)).to_vec();
        let sent = play_events(&mut processor, &parameters, 64, &events);
        let parts = &processor.processor.0;
        assert_eq!(parts.len(), MAX_SPLITS + 1);
        assert_eq!(parts[0], (1, vec![0]));
        assert_eq!(parts[MAX_SPLITS], (64 - MAX_SPLITS, vec![3, 18, 31]));
        assert_eq!(offsets(&sent), [0, 35, 50, 63]);
    }

    /// Notes each part's delayed input, of its first two channels.
    struct Delayed(Vec<(Vec<f32>, Vec<f32>)>);

    impl Processor for Delayed {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push((
                block.delayed_input(0).to_vec(),
                block.delayed_input(1).to_vec(),
            ));
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn the_delayed_input_of_an_input_apart_is_the_input_s() {
        let parameters = Parameters::new(&LIST);
        let mut processor = Bypassable::new(Delayed(Vec::new()), 2, 0, 1, 8, 48_000.0, false)
            .with_input_channels(1);
        processor.hold_input(Some(&[&[1.0, 2.0, 3.0]]));
        let (mut left, mut right) = ([0.0; 3], [0.0; 3]);
        process(&mut processor, &mut [&mut left, &mut right], &parameters);
        assert_eq!(processor.processor.0, [(vec![0.0, 1.0, 2.0], vec![])]);
    }

    #[test]
    fn a_stereo_input_bypassed_to_a_mono_output_gives_its_first_channel() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor =
            Bypassable::new(Spread(Vec::new()), 1, 0, 0, 8, 100.0, true).with_input_channels(2);
        processor.hold_input(Some(&[&[1.0, 2.0], &[5.0, 6.0]]));
        let mut mono = [9.0; 2];
        process(&mut processor, &mut [&mut mono], &parameters);
        assert_eq!(mono, [1.0, 2.0]);
    }

    /// Writes a NaN, then an infinity, over each frame of its output.
    struct Broken;

    impl Processor for Broken {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            for channel in block.channels() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = if frame % 2 == 0 {
                        f32::NAN
                    } else {
                        f32::INFINITY
                    };
                }
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn bypassed_a_processor_s_nan_and_infinity_are_not_heard() {
        let parameters = Parameters::new(&LIST);
        parameters.set_normalized(parameters.bypass_index(), 1.0);
        let mut processor = Bypassable::new(Broken, 2, 0, 2, 4, 48_000.0, true);
        let input = [0.5, -0.25, 1.0, f32::MIN_POSITIVE, -0.0, 3.0];
        let (mut left, mut right) = (input, input.map(|sample| -sample));
        process(&mut processor, &mut [&mut left, &mut right], &parameters);
        let bits = |samples: &[f32]| {
            samples
                .iter()
                .map(|sample| sample.to_bits())
                .collect::<Vec<_>>()
        };
        let delayed =
            |samples: [f32; 6]| [0.0, 0.0, samples[0], samples[1], samples[2], samples[3]];
        assert_eq!(bits(&left), bits(&delayed(input)));
        assert_eq!(bits(&right), bits(&delayed(input.map(|sample| -sample))));
    }

    /// Notes, for each part, its frames, its key's and its input's first sample, its position and the offsets of its
    /// events, and sends its events back.
    struct Spanned(Vec<Noted>);

    /// A part's frames, its key's and input's first samples, its position, its events' offsets and its level.
    type Noted = (
        usize,
        Option<f32>,
        Option<f32>,
        Option<i64>,
        Vec<usize>,
        f64,
    );

    impl Processor for Spanned {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let key = block
                .key()
                .and_then(|key| key.first().map(|channel| channel[0]));
            let input = block.input().first().map(|channel| channel[0]);
            let events = block.events();
            self.0.push((
                block.frames(),
                key,
                input,
                block.transport().position,
                events.iter().map(|event| event.offset).collect(),
                block.plain(0usize),
            ));
            for event in events {
                block.send(event);
            }
            for channel in block.channels() {
                channel.fill(9.0);
            }
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_block_longer_than_the_most_processed_in_spans_keeps_its_key_and_input_to_its_end() {
        let parameters = Parameters::new(&LEVEL);
        // Mono in, stereo out, a mono key, in parts of up to 4 frames: a block of 12.
        let mut processor = Bypassable::new(Spanned(Vec::new()), 2, 1, 0, 4, 48_000.0, false)
            .with_input_channels(1)
            .with_events(true, true);
        let frames = 3 * processor.max_frames();
        // The host gives the key in the left output's buffer, and the input in the right's.
        let mut left: Vec<f32> = (0..frames).map(|frame| frame as f32).collect();
        let mut right: Vec<f32> = (0..frames).map(|frame| -(frame as f32)).collect();
        processor.change_at(&parameters, 0, 6, 0.5);
        assert!(processor.push_event(note_on(5, 60)));
        assert!(processor.push_event(note_off(10, 60)));
        let transport = Transport {
            playing: true,
            position: Some(100),
            ..Transport::default()
        };
        for span in spans(frames, processor.max_frames()) {
            processor.hold_key(Some(&[&left[span.clone()]]));
            processor.hold_input(Some(&[&right[span.clone()]]));
            processor.process_span(
                frames,
                span.clone(),
                &mut [&mut [&mut left[span.clone()], &mut right[span]]],
                &parameters,
                transport,
                ProcessMode::Realtime,
            );
        }
        assert_eq!(
            processor.processor.0,
            [
                (4, Some(0.0), Some(-0.0), Some(100), vec![], 0.0),
                (2, Some(4.0), Some(-4.0), Some(104), vec![1], 0.0),
                (2, Some(6.0), Some(-6.0), Some(106), vec![], 50.0),
                (4, Some(8.0), Some(-8.0), Some(108), vec![2], 50.0),
            ]
        );
        let sent: Vec<usize> = processor
            .output_events()
            .iter()
            .map(|event| event.offset)
            .collect();
        assert_eq!(
            sent,
            [5, 10],
            "the events sent are at their offsets in the whole block"
        );
        assert!(left.iter().chain(&right).all(|&sample| sample == 9.0));
        // The next block follows on from the spans' end.
        processor.processor.0.clear();
        let mut samples = [vec![0.0; 2], vec![0.0; 2]];
        let [first, second] = &mut samples;
        processor.process_frames(
            2,
            &mut [first, second],
            &parameters,
            Transport {
                playing: true,
                position: Some(112),
                ..Transport::default()
            },
            ProcessMode::Realtime,
        );
        assert_eq!(
            processor.processor.0,
            [(2, None, Some(0.0), Some(112), vec![], 50.0)]
        );
    }

    #[test]
    fn a_block_s_spans_are_no_longer_than_the_most_and_none_has_one_of_none() {
        assert_eq!(spans(9, 4).collect::<Vec<_>>(), [0..4, 4..8, 8..9]);
        assert_eq!(spans(8, 4).collect::<Vec<_>>(), [0..4, 4..8]);
        assert!(spans(0, 4).eq(std::iter::once(0..0)));
    }
}
