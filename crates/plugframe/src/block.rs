//! One block of audio as the processor gets it: its channels to process in place, the parameters' values, and what the
//! host says of the block.

use crate::param::{Param, Value};
use crate::parameters::Parameters;
use crate::plugin::ProcessMode;

/// A host's frame rate for timecode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameRate {
    /// The whole frames a second, as 30 for 29.97.
    pub frames_per_second: u32,
    /// Pulled down by 1000/1001, as 29.97 is.
    pub pulled_down: bool,
    /// Drop-frame timecode, which skips frame numbers to keep in step with the clock.
    pub drop: bool,
}

/// The host's timecode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timecode {
    /// The frame rate the timecode counts in.
    pub rate: FrameRate,
    /// The timecode of timeline position 0, in 1/80 frames.
    pub start: i64,
}

/// A time signature: so many beats of a note value, as 6/8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignature {
    /// The beats in a bar, as the 6 of 6/8.
    pub numerator: u32,
    /// The note value of a beat, as the 8 of 6/8.
    pub denominator: u32,
}

/// What the host's transport is doing, as it says. A host that says nothing leaves it stopped, with no position.
/// Musical positions are in quarter notes, as hosts count them, whatever the time signature.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Transport {
    /// The host plays.
    pub playing: bool,
    /// The host records. Pro Tools tells an AAX plugin from version 2021.10 on; some hosts say they are not while they
    /// record: Logic Pro to an Audio Unit, REAPER to a CLAP plugin. False there.
    pub recording: bool,
    /// The host is set to loop playback.
    pub looping: bool,
    /// The timeline position of the block's first frame, in samples.
    pub position: Option<i64>,
    /// Beats per minute.
    pub tempo: Option<f64>,
    /// The musical position of the block's first frame, in quarter notes.
    pub beats: Option<f64>,
    /// Where the bar the block starts in began, in quarter notes.
    pub bar_start: Option<f64>,
    /// The time signature at the block's first frame.
    pub time_signature: Option<TimeSignature>,
    /// The loop's start and end, in quarter notes, when the host is set to loop.
    pub loop_range: Option<(f64, f64)>,
    /// VST3 and AAX hosts give their timecode; CLAP and AU have none.
    pub timecode: Option<Timecode>,
}

/// One block of audio: the host's, or a part of it, split where the block is longer than the processor was set up for
/// or where the host changes a parameter within it, so that the values the block gives hold for all its frames. For a
/// processor the format adapters run, they are the values as the block starts, held apart: a host or the editor
/// changing a parameter meanwhile changes the next block's.
pub struct Block<'a, 'b> {
    channels: &'a mut [&'b mut [f32]],
    delayed_input: &'a [&'a [f32]],
    key: Option<&'a [&'a [f32]]>,
    parameters: &'a Parameters,
    transport: Transport,
    mode: ProcessMode,
    bypassed: bool,
    starts_over: bool,
}

impl<'a, 'b> Block<'a, 'b> {
    /// A block of `channels`, all as long, with each channel's input delayed by the latency in `delayed_input`, and
    /// the parameters' values in `parameters`; `starts_over` when it does not follow on from the last block.
    pub fn new(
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
            parameters,
            transport,
            mode,
            bypassed,
            starts_over,
        }
    }

    /// The block, its key input's channels `key`, each as long as the block's; `None` while there is no key.
    pub fn with_key(mut self, key: Option<&'a [&'a [f32]]>) -> Self {
        self.key = key;
        self
    }

    /// The key input's channels, in the layout `Setup::key` gives, read-only and in step with the block, not delayed by
    /// the latency: a processor that looks ahead delays the key as it delays the main input. `None` for a plugin
    /// without a key input (`Plugin::SIDECHAIN`), and while the host gives no key: the user picked none, or the host
    /// turned it off. A key that is there may be silent, which is the processor's to see; one that is not is for the
    /// editor to show. It outlives the borrow of the block, so that the processor reads it while it writes the channels.
    pub fn key(&self) -> Option<&'a [&'a [f32]]> {
        self.key
    }

    /// The channels, to process in place: each holds the input, and what it holds after `process` is the output.
    pub fn channels(&mut self) -> &mut [&'b mut [f32]] {
        self.channels
    }

    /// The input of `channel` delayed by the plugin's latency, as the bypass gives it: in step with the output the
    /// processor makes of it, for what compares the two, as a delta or a gain match; empty past the last channel. A
    /// block that starts over starts it over from silence.
    pub fn delayed_input(&self, channel: usize) -> &[f32] {
        self.delayed_input.get(channel).copied().unwrap_or_default()
    }

    /// The frames in the block, each channel's length.
    pub fn frames(&self) -> usize {
        self.channels.first().map_or(0, |channel| channel.len())
    }

    /// The plain value of the plugin's parameter at `index`, an index or a `Param`.
    pub fn plain(&self, index: impl Into<usize>) -> f64 {
        self.parameters.plain(index)
    }

    /// The normalized value of the plugin's parameter at `index`, an index or a `Param`.
    pub fn normalized(&self, index: impl Into<usize>) -> f64 {
        self.parameters.normalized(index)
    }

    /// The value of the plugin's parameter `param`.
    pub fn value<T: Value>(&self, param: Param<T>) -> T {
        self.parameters.value(param)
    }

    /// What the host's transport is doing at the block's first frame.
    pub fn transport(&self) -> &Transport {
        &self.transport
    }

    /// Whether the host processes the block in real time.
    pub fn mode(&self) -> ProcessMode {
        self.mode
    }

    /// Whether the host bypasses the plugin: what the block holds after `process` is then not heard, as plugframe
    /// passes the input on delayed by the latency.
    pub fn bypassed(&self) -> bool {
        self.bypassed
    }

    /// Whether the block does not follow on from the last one the processor got, so that what the processor holds of
    /// the audio before is of another place: the first block after the processor was made or reset, the first as the
    /// transport starts playing, and the first after the position jumped while playing, as a locate or a loop's wrap
    /// makes it. A processor whose sound must not depend on where playback started resets itself here; hosts do not
    /// all reset a plugin as their transport starts (Pro Tools does not reset an AAX plugin).
    pub fn starts_over(&self) -> bool {
        self.starts_over
    }
}
