//! The host bypass on the audio thread. The processor always runs, so that it is ready when the bypass ends, and each
//! channel's input goes through a delay line as long as the latency. While bypassed, the output is that delayed
//! input, so the latency the host compensates for stays the same; switching crossfades between the two.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::block::{Block, Transport};
use crate::denormals::Flushed;
use crate::parameters::Parameters;
use crate::plugin::{ProcessMode, Processor};

/// How long the crossfade takes when the bypass switches.
const CROSSFADE_S: f64 = 0.01;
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
}

impl<T: Processor> Bypassable<T> {
    /// `processor` for `channels` channels lagging `latency` samples, at `sample_rate`, bypassed from the start if
    /// `bypassed`. Allocates; make it before processing starts.
    pub fn new(
        processor: T,
        channels: usize,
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
        }
    }

    /// Starts over before the next block whenever `request` is made.
    pub fn with_reset_request(mut self, request: ResetRequest) -> Self {
        self.reset_request = Some(request);
        self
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

    /// Processes `channels` in place, in parts no longer than the blocks it was made for, with denormals flushed to
    /// zero. Allocates nothing.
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
        let bypassed = parameters.bypassed();
        let count = channels.len().min(self.lines.len());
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
        let mut start = 0;
        while start < frames {
            let end = (start + part).min(frames);
            self.delay(&channels[..count], start, end);
            let mut slices: [&mut [f32]; 2] = [&mut [], &mut []];
            for (slot, channel) in slices.iter_mut().zip(channels.iter_mut()) {
                *slot = &mut channel[start..end];
            }
            let transport = self.advanced(transport, start);
            let mut delayed: [&[f32]; 2] = [&[], &[]];
            for (slot, line) in delayed.iter_mut().zip(&self.delayed) {
                *slot = &line[..end - start];
            }
            let mut block = Block::new(
                &mut slices[..count],
                &delayed[..count],
                parameters,
                transport,
                mode,
                bypassed,
                starts_over,
            );
            starts_over = false;
            self.processor.process(&mut block);
            self.mix(&mut slices[..count], end - start, bypassed);
            start = end;
        }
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
            Bypassable::new(Inverted { line: [0.0; 2] }, 1, 2, 3, 48_000.0, bypassed);
        play(&mut processor, &parameters, input)
    }

    fn play(
        processor: &mut Bypassable<Inverted>,
        parameters: &Parameters,
        input: &[f32],
    ) -> Vec<f32> {
        let mut samples = input.to_vec();
        processor.process(
            &mut [samples.as_mut_slice()],
            parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        samples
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
            Bypassable::new(Starts(Vec::with_capacity(16)), 1, 0, 4, 48_000.0, false);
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
        processor.process(
            &mut [&mut long],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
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
            Bypassable::new(Beats(Vec::with_capacity(4)), 1, 0, 24, 48_000.0, false);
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
        let mut processor = Bypassable::new(Denormal(None), 1, 0, 4, 48_000.0, false);
        let mut samples = [0.0; 4];
        processor.process(
            &mut [&mut samples],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(processor.processor.0, Some(true));
    }

    #[test]
    fn a_reset_starts_the_processor_and_the_bypass_s_delay_over() {
        let input = [1.0, 2.0, 3.0, 4.0, 5.0];
        for bypassed in [false, true] {
            let parameters = Parameters::new(&LIST);
            parameters.set_normalized(parameters.bypass_index(), f64::from(u8::from(bypassed)));
            let mut processor =
                Bypassable::new(Inverted { line: [0.0; 2] }, 1, 2, 3, 48_000.0, bypassed);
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
        let mut processor = Bypassable::new(Dry, 1, 2, 3, 48_000.0, false);
        let mut samples = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
        processor.process(
            &mut [samples.as_mut_slice()],
            &parameters,
            Transport::default(),
            ProcessMode::Realtime,
        );
        assert_eq!(samples, [0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
    }

    #[test]
    fn the_editor_s_reset_request_starts_the_next_block_over_once() {
        let parameters = Parameters::new(&LIST);
        let request = ResetRequest::default();
        let mut processor =
            Bypassable::new(Starts(Vec::with_capacity(8)), 1, 0, 4, 48_000.0, false)
                .with_reset_request(request.clone());
        let mut samples = [0.0; 4];
        let mut play = |processor: &mut Bypassable<Starts>| {
            processor.process(
                &mut [&mut samples[..]],
                &parameters,
                Transport::default(),
                ProcessMode::Realtime,
            );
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
        let mut processor = Bypassable::new(Inverted { line: [0.0; 2] }, 1, 2, 3, 48_000.0, true);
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
}
