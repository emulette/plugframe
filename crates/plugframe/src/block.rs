//! One block of audio as the processor gets it: its channels to process in place, the parameters' values, and what the
//! host says of the block.

use crate::event::{Event, EventBuffer, Events};
use crate::param::{Param, Value};
use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::plugin::ProcessMode;

/// A host's frame rate for timecode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRate {
    pub(crate) frames_per_second: u32,
    pub(crate) pulled_down: bool,
    pub(crate) drop_frame: bool,
}

impl FrameRate {
    /// A rate of `frames_per_second` whole frames a second, not pulled down, without dropped frames.
    pub const fn new(frames_per_second: u32) -> Self {
        Self {
            frames_per_second,
            pulled_down: false,
            drop_frame: false,
        }
    }

    /// The rate, pulled down by 1000/1001 if `pulled_down`, as 29.97 is 30 pulled down.
    pub const fn with_pulled_down(self, pulled_down: bool) -> Self {
        Self {
            pulled_down,
            ..self
        }
    }

    /// The rate, counted in drop-frame timecode if `drop_frame`, which skips frame numbers to keep in step with the
    /// clock.
    pub const fn with_drop_frame(self, drop_frame: bool) -> Self {
        Self { drop_frame, ..self }
    }

    /// The whole frames a second, as 30 for 29.97.
    pub const fn frames_per_second(&self) -> u32 {
        self.frames_per_second
    }

    /// Whether the rate is pulled down by 1000/1001, as 29.97 is.
    pub const fn pulled_down(&self) -> bool {
        self.pulled_down
    }

    /// Whether the timecode is drop-frame, skipping frame numbers to keep in step with the clock.
    pub const fn drop_frame(&self) -> bool {
        self.drop_frame
    }
}

/// The host's timecode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timecode {
    pub(crate) rate: FrameRate,
    pub(crate) start: i64,
}

impl Timecode {
    /// A timecode counting in `rate` whose timecode at timeline position 0 is `start`, in 1/80 frames.
    pub const fn new(rate: FrameRate, start: i64) -> Self {
        Self { rate, start }
    }

    /// The frame rate the timecode counts in.
    pub const fn rate(&self) -> FrameRate {
        self.rate
    }

    /// The timecode of timeline position 0, in 1/80 frames.
    pub const fn start(&self) -> i64 {
        self.start
    }
}

/// A time signature: so many beats of a note value, as 6/8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignature {
    pub(crate) numerator: u32,
    pub(crate) denominator: u32,
}

impl TimeSignature {
    /// `numerator` beats of the note value `denominator` a bar, as 6 and 8 for 6/8.
    pub const fn new(numerator: u32, denominator: u32) -> Self {
        Self {
            numerator,
            denominator,
        }
    }

    /// The beats in a bar, as the 6 of 6/8.
    pub const fn numerator(&self) -> u32 {
        self.numerator
    }

    /// The note value of a beat, as the 8 of 6/8.
    pub const fn denominator(&self) -> u32 {
        self.denominator
    }
}

/// What the host's transport is doing, as it says. A host that says nothing leaves it stopped, with no position, as
/// `new` and `default` make it. Musical positions are in quarter notes, as hosts count them, whatever the time
/// signature.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transport {
    pub(crate) playing: bool,
    pub(crate) recording: bool,
    pub(crate) looping: bool,
    pub(crate) position: Option<i64>,
    pub(crate) tempo: Option<f64>,
    pub(crate) beats: Option<f64>,
    pub(crate) bar_start: Option<f64>,
    pub(crate) time_signature: Option<TimeSignature>,
    pub(crate) loop_range: Option<(f64, f64)>,
    pub(crate) timecode: Option<Timecode>,
    pub(crate) pre_roll: Option<bool>,
    pub(crate) scrubbing: bool,
}

impl Transport {
    /// A transport that is stopped, neither recording nor set to loop, with no position, tempo, musical position, bar
    /// start, time signature, loop range or timecode.
    pub const fn new() -> Self {
        Self {
            playing: false,
            recording: false,
            looping: false,
            position: None,
            tempo: None,
            beats: None,
            bar_start: None,
            time_signature: None,
            loop_range: None,
            timecode: None,
            pre_roll: None,
            scrubbing: false,
        }
    }

    /// The transport, playing if `playing`.
    pub const fn with_playing(self, playing: bool) -> Self {
        Self { playing, ..self }
    }

    /// The transport, recording if `recording`.
    pub const fn with_recording(self, recording: bool) -> Self {
        Self { recording, ..self }
    }

    /// The transport, set to loop playback if `looping`.
    pub const fn with_looping(self, looping: bool) -> Self {
        Self { looping, ..self }
    }

    /// The transport, the block's first frame at the timeline position `position`, in samples; at none if `None`.
    pub const fn with_position(self, position: Option<i64>) -> Self {
        Self { position, ..self }
    }

    /// The transport, at `tempo` beats per minute; at none if `None`.
    pub const fn with_tempo(self, tempo: Option<f64>) -> Self {
        Self { tempo, ..self }
    }

    /// The transport, the block's first frame at the musical position `beats`, in quarter notes; at none if `None`.
    pub const fn with_beats(self, beats: Option<f64>) -> Self {
        Self { beats, ..self }
    }

    /// The transport, the bar the block starts in having begun at `bar_start`, in quarter notes; at none if `None`.
    pub const fn with_bar_start(self, bar_start: Option<f64>) -> Self {
        Self { bar_start, ..self }
    }

    /// The transport, in `time_signature` at the block's first frame; in none if `None`.
    pub const fn with_time_signature(self, time_signature: Option<TimeSignature>) -> Self {
        Self {
            time_signature,
            ..self
        }
    }

    /// The transport, its loop from the start to the end of `loop_range`, in quarter notes; without one if `None`.
    pub const fn with_loop_range(self, loop_range: Option<(f64, f64)>) -> Self {
        Self { loop_range, ..self }
    }

    /// The transport, with the host's timecode `timecode`; without one if `None`.
    pub const fn with_timecode(self, timecode: Option<Timecode>) -> Self {
        Self { timecode, ..self }
    }

    /// The transport, in the host's pre-roll if `pre_roll` is `Some(true)`, and not if `Some(false)`; saying neither if
    /// `None`.
    pub const fn with_pre_roll(self, pre_roll: Option<bool>) -> Self {
        Self { pre_roll, ..self }
    }

    /// The transport, scrubbing if `scrubbing`.
    pub const fn with_scrubbing(self, scrubbing: bool) -> Self {
        Self { scrubbing, ..self }
    }

    /// Whether the host plays.
    pub const fn playing(&self) -> bool {
        self.playing
    }

    /// Whether the host records. False where the host does not say so, as some do not while they record.
    pub const fn recording(&self) -> bool {
        self.recording
    }

    /// Whether the host is set to loop playback.
    pub const fn looping(&self) -> bool {
        self.looping
    }

    /// The timeline position of the block's first frame, in samples. In Pro Tools' half-speed playback it moves on by
    /// each block's frames, twice as fast as the timeline; while Pro Tools scrubs or shuttles, playing, there is none.
    /// A host may play without moving it, as Audacity does, which gives every block as at 0.
    pub const fn position(&self) -> Option<i64> {
        self.position
    }

    /// Beats per minute.
    pub const fn tempo(&self) -> Option<f64> {
        self.tempo
    }

    /// The musical position of the block's first frame, in quarter notes.
    pub const fn beats(&self) -> Option<f64> {
        self.beats
    }

    /// Where the bar the block starts in began, in quarter notes.
    pub const fn bar_start(&self) -> Option<f64> {
        self.bar_start
    }

    /// The time signature at the block's first frame.
    pub const fn time_signature(&self) -> Option<TimeSignature> {
        self.time_signature
    }

    /// The loop's start and end, in quarter notes, when the host is set to loop.
    pub const fn loop_range(&self) -> Option<(f64, f64)> {
        self.loop_range
    }

    /// The host's timecode: VST3 and AAX hosts give theirs; CLAP and AU have none.
    pub const fn timecode(&self) -> Option<Timecode> {
        self.timecode
    }

    /// Whether the host plays its pre-roll, before where it was asked to start playing or recording from, as a CLAP
    /// host says; `None` in the other formats, which do not say. `playing` is as the host says, whatever this is. A CLAP
    /// host may pre-roll without saying so, as REAPER does, which then says `Some(false)`.
    pub const fn pre_roll(&self) -> Option<bool> {
        self.pre_roll
    }

    /// Whether the host scrubs or shuttles, as Pro Tools says to an AAX insert; false in the other formats and in
    /// AudioSuite, which do not say. Scrubbing, the transport plays and has no `position`, as a CLAP host's ordinary
    /// playback without a timeline in seconds may too: this tells the two apart, for a plugin that leaves scrubbed audio
    /// out of what it measures or learns.
    pub const fn scrubbing(&self) -> bool {
        self.scrubbing
    }
}

/// An auxiliary output's channels, or `None` while the host does not take it.
type AuxChannels<'a, 'b> = Option<&'a mut [&'b mut [f32]]>;

/// One block of audio: the host's, or a part of it, split where the block is longer than the processor was set up for,
/// where the host changes a parameter within it, so that the values the block gives hold for all its frames, or where
/// a CLAP host gives its transport within it, so that the transport is the one from the part's first frame. For a
/// processor the format adapters run, they are the values as the block starts, held apart: a host or the editor
/// changing a parameter meanwhile changes the next block's. plugframe makes it; a test makes one with
/// `testing::BlockBuilder`.
pub struct Block<'a, 'b> {
    channels: &'a mut [&'b mut [f32]],
    delayed_input: &'a [&'a [f32]],
    key: Option<&'a [&'a [f32]]>,
    aux_inputs: &'a [Option<&'a [&'a [f32]]>],
    aux_outputs: &'a mut [AuxChannels<'a, 'b>],
    frames: Option<usize>,
    input: &'a [&'a [f32]],
    events: Events<'a>,
    output: Output<'a>,
    parameters: &'a Parameters,
    /// The instance's parameters, which `show` sets for the host and the editor, where `parameters` holds the values
    /// apart from them.
    shared: Option<&'a Parameters>,
    /// Each parameter's modulation, in plain units; none past its end.
    modulation: &'a [f64],
    transport: Transport,
    mode: ProcessMode,
    bypassed: bool,
    starts_over: bool,
    failed: bool,
}

impl<'a, 'b> Block<'a, 'b> {
    /// A block of `channels`, all as long, with each channel's input delayed by the latency in `delayed_input`, and
    /// the parameters' values in `parameters`; `starts_over` when it does not follow on from the last block.
    pub(crate) fn new(
        channels: &'a mut [&'b mut [f32]],
        delayed_input: &'a [&'a [f32]],
        parameters: &'a Parameters,
        transport: Transport,
        mode: ProcessMode,
        bypassed: bool,
        starts_over: bool,
    ) -> Self {
        Self {
            channels,
            delayed_input,
            key: None,
            aux_inputs: &[],
            aux_outputs: &mut [],
            frames: None,
            input: &[],
            events: Events::empty(),
            output: Output::None,
            parameters,
            shared: None,
            modulation: &[],
            transport,
            mode,
            bypassed,
            starts_over,
            failed: false,
        }
    }

    /// The block, each parameter modulated by its amount in `modulation`, in plain units.
    pub(crate) fn with_modulation(mut self, modulation: &'a [f64]) -> Self {
        self.modulation = modulation;
        self
    }

    /// The block, what the processor shows (`show`) set in `shared` too, the instance's parameters.
    pub(crate) fn with_shared(mut self, shared: &'a Parameters) -> Self {
        self.shared = Some(shared);
        self
    }

    /// The block, its key input's channels `key`, each as long as the block's; `None` while there is no key.
    pub(crate) fn with_key(mut self, key: Option<&'a [&'a [f32]]>) -> Self {
        self.key = key;
        self
    }

    /// The block, its auxiliary inputs' channels `inputs` and its auxiliary outputs' `outputs`, by their index, each
    /// channel as long as the block's; `None` for a bus the host does not give or take.
    pub(crate) fn with_aux(
        mut self,
        inputs: &'a [Option<&'a [&'a [f32]]>],
        outputs: &'a mut [Option<&'a mut [&'b mut [f32]]>],
    ) -> Self {
        self.aux_inputs = inputs;
        self.aux_outputs = outputs;
        self
    }

    /// The block, `frames` long, whatever its channels: a block without channels, as a MIDI effect's, has its length
    /// from this alone.
    pub(crate) fn with_frames(mut self, frames: usize) -> Self {
        self.frames = Some(frames);
        self
    }

    /// The block, its main input's channels `input`, each as long as the block, where the input's layout is not the
    /// output's.
    pub(crate) fn with_input(mut self, input: &'a [&'a [f32]]) -> Self {
        self.input = input;
        self
    }

    /// The block, the events the host gives in it `events`, their offsets from its first frame.
    pub(crate) fn with_events(mut self, events: Events<'a>) -> Self {
        self.events = events;
        self
    }

    /// The block, the events the processor sends (`send`) going to `output`.
    pub(crate) fn with_output(mut self, output: &'a mut EventBuffer) -> Self {
        self.output = Output::Buffer {
            buffer: output,
            base: 0,
        };
        self
    }

    /// The block, the events the processor sends going to `output`, their offsets moved on by `base`: those of a part
    /// of a host's block, from the start of the host's.
    pub(crate) fn with_output_at(mut self, output: &'a mut EventBuffer, base: usize) -> Self {
        self.output = Output::Buffer {
            buffer: output,
            base,
        };
        self
    }

    /// The block, the events the processor sends dropped as though sent: a bypassed block's.
    pub(crate) fn discarding_output(mut self) -> Self {
        self.output = Output::Discard;
        self
    }

    /// The key input's channels, in the layout `Setup::key` gives, read-only and in step with the block, not delayed by
    /// the latency: a processor that looks ahead delays the key as it delays the main input. `None` for a plugin
    /// without a key input (`Plugin::SIDECHAIN`), and while the host gives no key: the user picked none, or the host
    /// turned it off; in Logic Pro also while the key plays the very samples of the input, as Logic feeds the input for
    /// none. A key that is there may be silent, which is the processor's to see; one that is not is for the editor to
    /// show. It outlives the borrow of the block, so that the processor reads it while it writes the channels.
    pub fn key(&self) -> Option<&'a [&'a [f32]]> {
        self.key
    }

    /// The auxiliary outputs' channels, by their index, as the processor left them.
    pub(crate) fn aux_outputs(&mut self) -> &mut [Option<&'a mut [&'b mut [f32]]>] {
        self.aux_outputs
    }

    /// The channels of the auxiliary input at `index` of `Plugin::AUX_INPUTS`, in its layout, read-only and in step
    /// with the block, not delayed by the latency, as the key is. `None` past the last, and while the host gives none:
    /// the user routed nothing to it, or the host turned it off. It outlives the borrow of the block, so that the
    /// processor reads it while it writes the channels.
    pub fn aux_input(&self, index: usize) -> Option<&'a [&'a [f32]]> {
        self.aux_inputs.get(index).copied().flatten()
    }

    /// The channels of the auxiliary output at `index` of `Plugin::AUX_OUTPUTS`, in its layout, silent as the block
    /// starts, for the processor to write. `None` past the last, and while the host does not take it: the user routed
    /// it nowhere, or the host turned it off. What they hold after `process` goes out on the bus; bypassed, it is not
    /// heard, as the bus is silent.
    pub fn aux_output(&mut self, index: usize) -> Option<&mut [&'b mut [f32]]> {
        self.aux_outputs
            .get_mut(index)
            .and_then(|channels| channels.as_deref_mut())
    }

    /// The channels and the auxiliary outputs' channels at once, the outputs by their index, for a processor that
    /// writes both in one pass: as `channels` and `aux_output` give them, `None` for an auxiliary output the host does
    /// not take.
    pub fn channels_and_aux_outputs(
        &mut self,
    ) -> (&mut [&'b mut [f32]], &mut [AuxChannels<'a, 'b>]) {
        (&mut *self.channels, &mut *self.aux_outputs)
    }

    /// The channels, to process in place: each holds the input, and what it holds after `process` is the output. Where
    /// the main input's layout is not the output's (`Setup::input`), they are the output's channels, silent as the
    /// block starts, and `input` gives the input. None for a plugin without audio.
    pub fn channels(&mut self) -> &mut [&'b mut [f32]] {
        self.channels
    }

    /// The main input's `channel` delayed by the plugin's latency, as the bypass gives it: in step with the output the
    /// processor makes of it, for what compares the two, as a delta or a gain match; empty past the input's last
    /// channel, and for a plugin without an input. A block that starts over starts it over from silence.
    pub fn delayed_input(&self, channel: usize) -> &[f32] {
        self.delayed_input.get(channel).copied().unwrap_or_default()
    }

    /// The frames in the block: each channel's length, and the length of a block without channels, as a MIDI effect's.
    pub fn frames(&self) -> usize {
        self.frames
            .unwrap_or_else(|| self.channels.first().map_or(0, |channel| channel.len()))
    }

    /// The main input's channels, read-only, where its layout is not the output's (`Setup::input`): the channels then
    /// start silent. Empty where the layouts are the same, as the channels hold the input, and for a plugin without an
    /// input, an instrument or a MIDI effect. It outlives the borrow of the block, so that the processor reads it while
    /// it writes the channels.
    pub fn input(&self) -> &'a [&'a [f32]] {
        self.input
    }

    /// The notes and MIDI the host gives in the block, in order, each at its offset from the block's first frame; none
    /// for a plugin that takes none (`Plugin::MIDI_INPUT`).
    pub fn events(&self) -> Events<'a> {
        self.events
    }

    /// Sends `event` to the host at its offset from the block's first frame, an offset past the block's last frame
    /// being the last, for a plugin that sends notes and MIDI (`Plugin::MIDI_OUTPUT`); whether it was sent. False for a
    /// plugin that sends none, and once the block's room for events (`MAX_BLOCK_EVENTS`, `MAX_BLOCK_SYSEX`) is full,
    /// which drops the event. While the host bypasses the plugin, what it sends is not heard: it is dropped as though
    /// sent. Allocates nothing.
    pub fn send(&mut self, event: Event<'_>) -> bool {
        let last = self.frames().saturating_sub(1);
        match &mut self.output {
            Output::None => false,
            Output::Discard => true,
            Output::Buffer { buffer, base } => buffer.push(Event {
                offset: event.offset.min(last) + *base,
                ..event
            }),
        }
    }

    /// The plain value of the plugin's parameter at `index`, an index or a `Param`: for a parameter a CLAP host
    /// modulates (`Parameter::modulatable`), its value plus the modulation's amount, within its range and on its steps.
    pub fn plain(&self, index: impl Into<usize>) -> f64 {
        let index = index.into();
        let plain = self.parameters.plain(index);
        match (self.modulation.get(index), self.parameters.info(index)) {
            (Some(&amount), Some(parameter)) if amount != 0.0 => {
                // The amount is in the host's units, the value within the parameter's bounds.
                let (min, max) = parameter.bounds();
                parameter.plain(parameter.normalized(plain.clamp(min, max) + amount))
            }
            _ => plain,
        }
    }

    /// The normalized value of the plugin's parameter at `index`, an index or a `Param`, modulated as `plain` is.
    pub fn normalized(&self, index: impl Into<usize>) -> f64 {
        let index = index.into();
        match (self.modulation.get(index), self.parameters.info(index)) {
            (Some(&amount), Some(parameter)) if amount != 0.0 => {
                parameter.normalized(self.plain(index))
            }
            _ => self.parameters.normalized(index),
        }
    }

    /// The value of the plugin's parameter `param`, modulated as `plain` is.
    pub fn value<T: Value>(&self, param: Param<T>) -> T {
        T::from_plain(self.plain(param))
    }

    /// The value of the plugin's parameter `param` without its modulation: the value the host and the editor show.
    pub fn unmodulated<T: Value>(&self, param: Param<T>) -> T {
        self.parameters.value(param)
    }

    /// Shows the host and the editor `value` as the value of the read-only parameter `parameter`
    /// (`Parameter::read_only`), clamped to its range, from now on: hosts get the last one shown in a block of theirs.
    /// For a parameter that is not read-only, nothing, and a panic in a debug build. Allocates nothing.
    pub fn show<T: Value>(&self, parameter: Param<T>, value: T) {
        let index = parameter.index();
        debug_assert!(
            self.parameters
                .info(index)
                .is_some_and(Parameter::is_read_only),
            "a block shows read-only parameters' values alone"
        );
        let plain = value.to_plain();
        self.parameters.show(index, plain);
        if let Some(shared) = self.shared {
            shared.show(index, plain);
        }
    }

    /// What the host's transport is doing at the block's first frame.
    pub fn transport(&self) -> &Transport {
        &self.transport
    }

    /// Whether the host processes the block in real time: the host's mode for this block, which may differ from the one
    /// it set processing up with (`Setup::mode`), as for a host that bounces while it plays in real time. The latency
    /// and the tail stay those of the set-up.
    pub fn mode(&self) -> ProcessMode {
        self.mode
    }

    /// Whether the host bypasses the plugin: what the block holds after `process` is then not heard, as plugframe
    /// passes the input on delayed by the latency. This follows the output: it switches the latency after the bypass
    /// parameter read with `value`, which follows the input, for analysis before the delay. In AudioSuite both switch
    /// at once.
    pub fn bypassed(&self) -> bool {
        self.bypassed
    }

    /// Whether the block does not follow on from the last one the processor got, so that what the processor holds of
    /// the audio before is of another place: the first block after the processor was made or reset, the first as the
    /// transport starts playing, and the first after the position jumped while playing, as a locate or a loop's wrap
    /// makes it, within a host's block too where a CLAP host gives its transport there. A block at the very position the
    /// last one started at jumped only where the host has moved the position on from a block to the next before, as some
    /// hosts play without moving it. A processor whose sound must not
    /// depend on where playback started resets itself here; hosts do not all reset a plugin as their transport starts
    /// (Pro Tools does not reset an AAX plugin).
    pub fn starts_over(&self) -> bool {
        self.starts_over
    }

    /// Says that the processor could not process the block, as one whose sound comes from elsewhere does when it did
    /// not come in time: the host's whole block then ends in its format's processing error, a VST3 call in
    /// `kResultFalse`, a CLAP one in `CLAP_PROCESS_ERROR`, an AU render in an error, and an AudioSuite render in one
    /// that ends it. What a host does with it is the host's: an offline render may stop, and playback may go on and
    /// play what the block holds, so leave in it what is to be heard, silence or the input. Few hosts tell the user:
    /// Pro Tools ends the AudioSuite render without a word and leaves an empty clip, and Logic Pro bounces silence for
    /// the block, so say in the editor what went wrong. An AAX insert has no way to tell its host, which plays the
    /// block. The parts of the host's block after this one are still processed, and the next block comes as ever. A
    /// failure while bypassed is not told, as the output is then the input. Allocates nothing, though in CLAP each call
    /// that ends in the error is a message to the host's log too, which allocates.
    pub fn fail(&mut self) {
        self.failed = true;
    }

    /// Whether the processor said it could not process the block (`fail`).
    pub(crate) fn failed(&self) -> bool {
        self.failed
    }
}

/// Where the events a processor sends go.
enum Output<'a> {
    /// Nowhere: the plugin sends none.
    None,
    /// Nowhere, as though sent: the block is bypassed.
    Discard,
    /// Into `buffer`, their offsets moved on by `base`.
    Buffer {
        buffer: &'a mut EventBuffer,
        base: usize,
    },
}
