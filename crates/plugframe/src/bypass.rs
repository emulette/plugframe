//! The host bypass on the audio thread. The processor always runs, so that it is ready when the bypass ends, and each
//! channel's input goes through a delay line as long as the latency. While bypassed, the output is that delayed
//! input, so the latency the host compensates for stays the same; switching crossfades between the two.
//!
//! A host's parameter change at a frame within the block splits the block there: the processor gets the part before
//! it with the values before, and the part from it with the change, reading the parameters once a part.
//!
//! The key input, a sidechain, is held before the block is processed, copied out of the host's buffers before the
//! output is written, as a host may give the key in a buffer it gives for the output too; each part gets the key's same
//! frames, not delayed. A block splits
//! at most `MAX_SPLITS` times; the changes after the last split take effect there, earlier than the host asked. Changes
//! at the same frame are one split, and take effect in the order the host gave them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::block::{Block, Transport};
use crate::denormals::Flushed;
use crate::layout::MAX_CHANNELS;
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

/// How long the crossfade takes when the bypass switches.
const CROSSFADE_S: f64 = 0.01;
/// The most times the host's parameter changes split one block.
const MAX_SPLITS: usize = 32;
/// The most parameter changes within a block held for its process call; one more takes effect at once.
const CHANGES: usize = 1024;
/// How far a block's position may be from where the last one ended and still follow on: hosts that give the position in
/// seconds round it to a sample.
const POSITION_SLACK: i64 = 1;

/// Where the last block left the transport.
#[derive(Clone, Copy)]
struct Left {
    playing: bool,
    /// The position the next block starts at if it follows on.
    next: Option<i64>,
}

/// A request, from the editor, that the processor start over before its next block, as a Reset button asks; shared
/// with the audio thread, which takes it without allocating or locking.
#[derive(Debug, Clone, Default)]
pub struct ResetRequest(Arc<AtomicBool>);

impl ResetRequest {
    /// Asks for the reset.
    pub fn request(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Whether a reset was asked for since the last take.
    fn take(&self) -> bool {
        self.0.swap(false, Ordering::Acquire)
    }
}

/// A host's change of a parameter at a frame of the next block.
#[derive(Clone, Copy)]
struct Change {
    frame: usize,
    /// The order the host gave it in, among the block's changes.
    order: usize,
    index: usize,
    normalized: f64,
}

/// The processor with its bypass, for blocks of up to `max_frames` frames.
pub struct Bypassable<T: Processor> {
    processor: T,
    /// Each channel's delay line of `latency + 1` slots; the delayed input is read from the slot after the one written.
    lines: Vec<Vec<f32>>,
    position: usize,
    /// Each channel's delayed input for the part of the block being processed.
    delayed: Vec<Vec<f32>>,
    /// How much of the output is the processor's: 1 active, 0 bypassed, in between while switching.
    mix: f32,
    step: f32,
    sample_rate: f64,
    /// Where the last block left the transport; none before the first block, and after a reset.
    left: Option<Left>,
    /// The editor's requests to start over.
    reset_request: Option<ResetRequest>,
    /// The host's parameter changes within the next block.
    changes: Vec<Change>,
    /// How many changes the host gave for the next block, which orders those at one frame.
    given: usize,
    /// The most the processor lowered the gain over the last block's parts it processed unbypassed, in decibels.
    reduction: f32,
    /// The key input's channels for the next block, as `hold_key` copied them.
    key: Vec<Vec<f32>>,
    /// How many of `key`'s channels, and of their frames, the next block has; none while it has no key.
    held: Option<(usize, usize)>,
    /// The parameters' values as each part starts, which its block gives, so that they hold for all its frames while a
    /// host or the editor changes the parameters; none for a processor whose blocks read the parameters themselves.
    values: Option<Parameters>,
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
        Self {
            processor,
            lines: vec![vec![0.0; latency as usize + 1]; channels],
            position: 0,
            delayed: vec![vec![0.0; max_frames.max(1)]; channels],
            mix: if bypassed { 0.0 } else { 1.0 },
            step: (1.0 / (CROSSFADE_S * sample_rate)).min(1.0) as f32,
            sample_rate,
            left: None,
            reset_request: None,
            changes: Vec::with_capacity(CHANGES),
            given: 0,
            reduction: 0.0,
            key: vec![vec![0.0; max_frames.max(1)]; key_channels.min(MAX_CHANNELS)],
            held: None,
            values: None,
        }
    }

    /// Gives each part's block the values the parameters `process` is given have as the part starts, held apart in
    /// `values`, a snapshot of them.
    pub(crate) fn holding_values(mut self, values: Parameters) -> Self {
        self.values = Some(values);
        self
    }

    /// Holds `key`, the key input's channels, for the next block, copied out of the host's buffers, which it may give
    /// for the output too: call it before writing the output. `None`, or no channels, for a block without a key. The
    /// key's frames past the most a block has here are none of it, as are its channels past those it was made for.
    /// Allocates nothing.
    pub fn hold_key(&mut self, key: Option<&[&[f32]]>) {
        self.held = key.filter(|key| !key.is_empty()).map(|key| {
            let channels = key.len().min(self.key.len());
            let capacity = self.key.first().map_or(0, Vec::len);
            let frames = key[..channels]
                .iter()
                .map(|channel| channel.len())
                .min()
                .unwrap_or(0)
                .min(capacity);
            for (held, given) in self.key.iter_mut().zip(&key[..channels]) {
                held[..frames].copy_from_slice(&given[..frames]);
            }
            (channels, frames)
        });
    }

    /// Starts over before the next block whenever `request` is made.
    pub fn with_reset_request(mut self, request: ResetRequest) -> Self {
        self.reset_request = Some(request);
        self
    }

    /// Sets the parameter at `index` of `parameters` to `normalized` from `frame` of the next block on, as a host's
    /// automation within a block does: at once at frame 0, and at a frame past the block's end once the block is
    /// processed. Allocates nothing; once the block holds as many changes as it can, a change takes effect at once and
    /// the parameter's earlier changes in the block are dropped.
    pub fn change_at(
        &mut self,
        parameters: &Parameters,
        index: usize,
        frame: usize,
        normalized: f64,
    ) {
        if frame == 0 {
            parameters.set_normalized(index, normalized);
            return;
        }
        if self.changes.len() == self.changes.capacity() {
            self.changes.retain(|change| change.index != index);
            parameters.set_normalized(index, normalized);
            return;
        }
        self.changes.push(Change {
            frame,
            order: self.given,
            index,
            normalized,
        });
        self.given += 1;
    }

    /// Whether a block with `transport` does not follow on from the last block (`Block::starts_over`).
    fn starts_over(&self, transport: &Transport) -> bool {
        let Some(left) = self.left else {
            return true;
        };
        if !transport.playing {
            return false;
        }
        if !left.playing {
            return true;
        }
        match (transport.position, left.next) {
            (Some(position), Some(next)) => (position - next).abs() > POSITION_SLACK,
            _ => false,
        }
    }

    /// Processes `channels` in place, in parts no longer than the blocks it was made for and split at the host's
    /// parameter changes (`change_at`), with denormals flushed to zero; channels past those it was made for, or past a
    /// layout's most, are left as they are. Allocates nothing.
    pub fn process(
        &mut self,
        channels: &mut [&mut [f32]],
        parameters: &Parameters,
        transport: Transport,
        mode: ProcessMode,
    ) {
        let _flushed = Flushed::new();
        if self.reset_request.as_ref().is_some_and(ResetRequest::take) {
            self.reset();
        }
        let count = channels.len().min(self.lines.len()).min(MAX_CHANNELS);
        let frames = channels.first().map_or(0, |channel| channel.len());
        let part = self.delayed.first().map_or(1, Vec::len);
        let mut starts_over = self.starts_over(&transport);
        if starts_over {
            // What the delay lines hold is of audio this block does not follow on from: the bypass's output and the
            // processor's delayed input start over with the block, from silence.
            for line in &mut self.lines {
                line.fill(0.0);
            }
            self.position = 0;
        }
        self.left = Some(Left {
            playing: transport.playing,
            next: transport.position.map(|at| at + frames as i64),
        });
        self.changes
            .sort_unstable_by_key(|change| (change.frame, change.order));
        let mut next = 0;
        let mut splits = 0;
        let mut start = 0;
        self.reduction = 0.0;
        while start < frames {
            // Past the last split, every change left takes effect here.
            while let Some(change) = self
                .changes
                .get(next)
                .copied()
                .filter(|change| change.frame <= start || splits == MAX_SPLITS)
            {
                parameters.set_normalized(change.index, change.normalized);
                next += 1;
            }
            let mut end = (start + part).min(frames);
            if let Some(change) = self.changes.get(next).filter(|change| change.frame < end) {
                end = change.frame;
                splits += 1;
            }
            if let Some(values) = &self.values {
                values.copy_from(parameters);
            }
            let bypassed = self.values.as_ref().unwrap_or(parameters).bypassed();
            self.delay(&channels[..count], start, end);
            let mut slices: [&mut [f32]; MAX_CHANNELS] =
                std::array::from_fn(|_| <&mut [f32]>::default());
            for (slot, channel) in slices.iter_mut().zip(channels.iter_mut()) {
                *slot = &mut channel[start..end];
            }
            let transport = self.advanced(transport, start);
            let mut delayed: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
            for (slot, line) in delayed.iter_mut().zip(&self.delayed) {
                *slot = &line[..end - start];
            }
            // The key's frames of the part, where the key held reaches them.
            let mut key: [&[f32]; MAX_CHANNELS] = [&[]; MAX_CHANNELS];
            let held = self.held.filter(|&(_, frames)| end <= frames);
            if let Some((channels, _)) = held {
                for (slot, line) in key.iter_mut().zip(&self.key).take(channels) {
                    *slot = &line[start..end];
                }
            }
            let mut block = Block::new(
                &mut slices[..count],
                &delayed[..count],
                self.values.as_ref().unwrap_or(parameters),
                transport,
                mode,
                bypassed,
                starts_over,
            )
            .with_key(held.map(|(channels, _)| &key[..channels]));
            starts_over = false;
            self.processor.process(&mut block);
            if !bypassed {
                self.reduction = self.reduction.max(self.processor.gain_reduction());
            }
            self.mix(&mut slices[..count], end - start, bypassed);
            start = end;
        }
        // Changes at or past the block's end are the next block's from its start.
        for change in &self.changes[next..] {
            parameters.set_normalized(change.index, change.normalized);
        }
        self.changes.clear();
        self.given = 0;
        self.held = None;
    }

    /// Sets the parameters as every change `change_at` holds for the next block says, at once, in the order of their
    /// frames: for a call that ends without processing a block, so that the changes do not take effect in a later block
    /// after that block's own. Allocates nothing.
    pub fn apply_changes(&mut self, parameters: &Parameters) {
        self.changes
            .sort_unstable_by_key(|change| (change.frame, change.order));
        for change in &self.changes {
            parameters.set_normalized(change.index, change.normalized);
        }
        self.changes.clear();
        self.given = 0;
    }

    /// `transport` as it is `frames` into its block: its position and its musical position moved on. Its musical
    /// position moves at its tempo; without a tempo, it stays.
    fn advanced(&self, transport: Transport, frames: usize) -> Transport {
        if frames == 0 {
            return transport;
        }
        let mut transport = transport;
        transport.position = transport.position.map(|at| at + frames as i64);
        if let Some(tempo) = transport.tempo {
            let quarters = frames as f64 / self.sample_rate * tempo / 60.0;
            transport.beats = transport.beats.map(|beats| beats + quarters);
        }
        transport
    }

    /// How far the processor lowered the gain over the last block, in decibels: the most of the block's parts, 0 for the
    /// parts processed while bypassed, whose output is not heard.
    pub fn gain_reduction(&self) -> f32 {
        self.reduction
    }

    /// Clears the delay lines and resets the processor, as at the start; the bypass stays as it is. Allocates nothing.
    pub fn reset(&mut self) {
        for line in &mut self.lines {
            line.fill(0.0);
        }
        self.position = 0;
        self.left = None;
        self.processor.reset();
    }

    /// Writes frames `start..end` of `channels` into the delay lines, reading what they delayed.
    fn delay(&mut self, channels: &[&mut [f32]], start: usize, end: usize) {
        let slots = self.lines.first().map_or(1, Vec::len);
        let mut position = self.position;
        for ((line, delayed), channel) in self.lines.iter_mut().zip(&mut self.delayed).zip(channels)
        {
            position = self.position;
            for (frame, sample) in channel[start..end].iter().enumerate() {
                line[position] = *sample;
                position = (position + 1) % slots;
                delayed[frame] = line[position];
            }
        }
        self.position = position;
    }

    /// Mixes the processor's output in `channels`, `frames` long, with the delayed input, ramping toward bypassed or not.
    fn mix(&mut self, channels: &mut [&mut [f32]], frames: usize, bypassed: bool) {
        let target = if bypassed { 0.0 } else { 1.0 };
        if self.mix == target && target == 1.0 {
            return;
        }
        for frame in 0..frames {
            self.mix = if self.mix < target {
                (self.mix + self.step).min(target)
            } else {
                (self.mix - self.step).max(target)
            };
            for (channel, delayed) in channels.iter_mut().zip(&self.delayed) {
                channel[frame] = channel[frame] * self.mix + delayed[frame] * (1.0 - self.mix);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

    /// Lowers the gain by as many decibels as its level reads, in each part.
    struct Reducing(f32);

    impl Processor for Reducing {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0 = block.plain(0usize) as f32;
        }

        fn reset(&mut self) {}

        fn gain_reduction(&self) -> f32 {
            self.0
        }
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

    /// Notes each part's musical position.
    struct Beats(Vec<Option<f64>>);

    impl Processor for Beats {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            self.0.push(block.transport().beats);
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn a_split_block_s_parts_move_on_in_beats_at_the_tempo() {
        let parameters = Parameters::new(&LIST);
        // Parts of 24 frames at 48 kHz and 120 BPM: a quarter note is 24,000 frames, so each part is 1/1000 of one.
        let mut processor =
            Bypassable::new(Beats(Vec::with_capacity(4)), 1, 0, 0, 24, 48_000.0, false);
        let mut samples = [0.0; 48];
        let transport = Transport {
            playing: true,
            tempo: Some(120.0),
            beats: Some(8.0),
            ..Transport::default()
        };
        processor.process(
            &mut [&mut samples],
            &parameters,
            transport,
            ProcessMode::Realtime,
        );
        assert_eq!(processor.processor.0, [Some(8.0), Some(8.001)]);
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
        let mut processor =
            Bypassable::new(Starts(Vec::with_capacity(8)), 1, 0, 0, 4, 48_000.0, false)
                .with_reset_request(request.clone());
        let mut samples = [0.0; 4];
        let mut play = |processor: &mut Bypassable<Starts>| {
            process(processor, &mut [&mut samples[..]], &parameters);
        };
        play(&mut processor);
        play(&mut processor);
        request.request();
        play(&mut processor);
        play(&mut processor);
        assert_eq!(processor.processor.0, [true, false, true, false]);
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
}
