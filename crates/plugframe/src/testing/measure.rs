//! Measurements for a plugin's tests: a whole signal processed in blocks of chosen lengths with the host's parameter
//! changes at chosen frames (`TestHost::render`), and numbers read from what came out: how two outputs differ
//! (`compare`), how an output settles (`settling`) and how late it follows its input (`measured_latency`). They give
//! numbers alone; whether those pass is the test's to say.

use std::fmt;

use super::TestHost;
use crate::block::Transport;
use crate::plugin::Plugin;

/// Block lengths to compare a plugin's output in against one long block: 1; primes up to 257, which no power of two
/// divides, so that a part of a block that a plugin handles apart, as a smoothing step or a frame of analysis, falls
/// across their ends; and 512, a block as long as hosts commonly give.
pub const BLOCK_LENGTHS: [usize; 8] = [1, 3, 7, 13, 37, 113, 257, 512];

/// The sample rates hosts commonly run at, in hertz: 44.1 and 48 kHz and their doubles and quadruples.
pub const SAMPLE_RATES: [f64; 6] = [44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];

/// A host's change of a parameter at a frame of a whole signal, for `TestHost::render`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Change {
    frame: usize,
    index: usize,
    normalized: f64,
}

impl Change {
    /// The parameter at `index`, an index or a `Param`, set to `normalized` from frame `frame` of the signal on.
    pub fn new(frame: usize, index: impl Into<usize>, normalized: f64) -> Self {
        Self {
            frame,
            index: index.into(),
            normalized,
        }
    }
}

impl<P: Plugin> TestHost<P> {
    /// Processes `channels` in place, a whole signal, as a host does: in blocks of `blocks`' lengths in turn, starting
    /// over at the first after the last, each block as `process_keyed` processes it, with the frames of `key` that fall
    /// in it as its key (`None` for none), and with `changes` made at their frames, as a host's automation within a
    /// block is (`change_at`), changes at the same frame in the order given. Changes at or past the signal's end are
    /// not made. Each block's transport is `transport` moved on by the frames before it, as within a block split at a
    /// change: its steady position and its system time, and, while it plays, its position, in samples and in seconds,
    /// and, where it has a tempo, its beats and its bar. Nothing is processed while the instance is not active, though
    /// the changes are made.
    ///
    /// The outputs of blocks of different lengths may be compared (`compare`) to see whether a plugin's output depends
    /// on where the host's blocks end. plugframe splits a block at the changes it holds, so that a plugin whose output
    /// does not depend on it gives the same in any, while each block holds fewer than 32 changes: plugframe splits a
    /// block 32 times at most, and makes the changes past the last split there, earlier than the host asked.
    ///
    /// # Examples
    ///
    /// Comparing a plugin's output in blocks of `BLOCK_LENGTHS` against one long block:
    ///
    /// ```
    /// # use plugframe::{Block, Parameter, Parameters, Plugin, PluginError, Processor, Setup};
    /// # struct Half;
    /// # impl Processor for Half {
    /// #     fn process(&mut self, block: &mut Block<'_, '_>) {
    /// #         for channel in block.channels() {
    /// #             for sample in channel.iter_mut() {
    /// #                 *sample *= 0.5;
    /// #             }
    /// #         }
    /// #     }
    /// #     fn reset(&mut self) {}
    /// # }
    /// # struct Halving;
    /// # impl Plugin for Halving {
    /// #     const NAME: &'static str = "Halving";
    /// #     const VENDOR: &'static str = "plugframe";
    /// #     const VERSION: &'static str = "0";
    /// #     const PARAMETERS: &'static [Parameter] = &[];
    /// #     type Processor = Half;
    /// #     fn new() -> Self {
    /// #         Halving
    /// #     }
    /// #     fn processor(&self, _setup: &Setup, _parameters: &Parameters) -> Result<Half, PluginError> {
    /// #         Ok(Half)
    /// #     }
    /// # }
    /// use plugframe::testing::{BLOCK_LENGTHS, TestHost, compare};
    /// use plugframe::{ProcessMode, Transport};
    ///
    /// let signal: Vec<f32> = (0..4096).map(|frame| (frame as f32 * 0.01).sin()).collect();
    /// let render = |blocks: &[usize]| {
    ///     let host = TestHost::<Halving>::new();
    ///     host.activate(48_000.0, 4096, ProcessMode::Realtime).unwrap();
    ///     let (mut left, mut right) = (signal.clone(), signal.clone());
    ///     host.render(&mut [&mut left, &mut right], None, blocks, &[], Transport::default());
    ///     [left, right]
    /// };
    /// let whole = render(&[4096]);
    /// for length in BLOCK_LENGTHS {
    ///     let difference = compare(&whole, &render(&[length]));
    ///     assert!(difference.is_none(), "blocks of {length}: {difference}");
    /// }
    /// ```
    ///
    /// # Panics
    ///
    /// If `blocks` is empty or one of its lengths is 0, or a channel of `channels` or of `key` is not as long as
    /// the first of `channels`.
    pub fn render(
        &self,
        channels: &mut [&mut [f32]],
        key: Option<&[&[f32]]>,
        blocks: &[usize],
        changes: &[Change],
        transport: Transport,
    ) {
        assert!(
            !blocks.is_empty() && !blocks.contains(&0),
            "the blocks to render in are none, or one of them has no frames"
        );
        let frames = channels.first().map_or(0, |channel| channel.len());
        assert!(
            channels.iter().all(|channel| channel.len() == frames)
                && key.is_none_or(|key| key.iter().all(|channel| channel.len() == frames)),
            "a channel to render, or of its key, is not as long as the first channel"
        );
        let mut changes: Vec<&Change> = changes.iter().collect();
        changes.sort_by_key(|change| change.frame);
        let sample_rate = self
            .instance
            .prepared()
            .processing
            .map(|processing| processing.sample_rate);
        let mut next = 0;
        let mut start = 0;
        for &length in blocks.iter().cycle() {
            if start >= frames {
                break;
            }
            let end = start.saturating_add(length).min(frames);
            while let Some(change) = changes.get(next).filter(|change| change.frame < end) {
                self.change_at(change.index, change.frame - start, change.normalized);
                next += 1;
            }
            let mut block: Vec<&mut [f32]> = channels
                .iter_mut()
                .map(|channel| &mut channel[start..end])
                .collect();
            let key: Option<Vec<&[f32]>> =
                key.map(|key| key.iter().map(|channel| &channel[start..end]).collect());
            self.process_keyed(
                &mut block,
                key.as_deref(),
                sample_rate.map_or(transport, |rate| transport.advanced(start, rate)),
            );
            start = end;
        }
    }
}

/// How two outputs differ, sample by sample (`compare`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Difference {
    differing: usize,
    largest: f32,
    first: Option<(usize, usize)>,
}

impl Difference {
    /// Whether every sample of the one is the other's, bit for bit.
    pub fn is_none(&self) -> bool {
        self.differing == 0
    }

    /// How many samples differ.
    pub fn differing(&self) -> usize {
        self.differing
    }

    /// The largest distance between two samples that differ; infinite where one is not finite, or where one output has
    /// a sample the other lacks, and 0 where they differ in the sign of a zero alone.
    pub fn largest(&self) -> f32 {
        self.largest
    }

    /// The channel and the frame of the earliest sample that differs, the lowest channel's of those at its frame.
    pub fn first(&self) -> Option<(usize, usize)> {
        self.first
    }
}

impl fmt::Display for Difference {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.first {
            None => formatter.write_str("no sample differs"),
            Some((channel, frame)) => write!(
                formatter,
                "{} samples differ, by at most {:e}, the first at frame {frame} of channel {channel}",
                self.differing, self.largest
            ),
        }
    }
}

/// How `b` differs from `a`, channel by channel and frame by frame. Two samples differ where their bits do, so a NaN is
/// the same NaN alone and a zero differs from a zero of the other sign. A sample one has where the other has none, a
/// channel or a frame more, differs too.
pub fn compare<A: AsRef<[f32]>, B: AsRef<[f32]>>(a: &[A], b: &[B]) -> Difference {
    let mut difference = Difference {
        differing: 0,
        largest: 0.0,
        first: None,
    };
    let mut note = |channel: usize, frame: usize, distance: f32| {
        difference.differing += 1;
        difference.largest = difference.largest.max(distance);
        if difference.first.is_none_or(|(first_channel, first_frame)| {
            (frame, channel) < (first_frame, first_channel)
        }) {
            difference.first = Some((channel, frame));
        }
    };
    for channel in 0..a.len().max(b.len()) {
        let a = a.get(channel).map_or(&[][..], AsRef::as_ref);
        let b = b.get(channel).map_or(&[][..], AsRef::as_ref);
        for frame in 0..a.len().max(b.len()) {
            match (a.get(frame), b.get(frame)) {
                (Some(a), Some(b)) if a.to_bits() == b.to_bits() => {}
                (Some(a), Some(b)) if a.is_finite() && b.is_finite() => {
                    note(channel, frame, (a - b).abs());
                }
                _ => note(channel, frame, f32::INFINITY),
            }
        }
    }
    difference
}

/// How an output settles (`settling`): what samples it holds that a plugin should not give, and where it falls
/// silent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settling {
    non_finite: usize,
    subnormal: usize,
    silent_from: usize,
}

impl Settling {
    /// How many samples are NaN or infinite.
    pub fn non_finite(&self) -> usize {
        self.non_finite
    }

    /// How many samples are subnormal. A plugin's processing runs with subnormals flushed to zero, so that a
    /// subnormal reaches its output only where it passes one on as it is; a subnormal its own arithmetic gives shows in
    /// a test that runs its processing code without plugframe.
    pub fn subnormal(&self) -> usize {
        self.subnormal
    }

    /// The frame from which every channel is exactly zero to its end: how long the output takes to fall silent, 0 for
    /// one silent throughout, and the longest channel's length for one whose last frame is not silent.
    pub fn silent_from(&self) -> usize {
        self.silent_from
    }
}

impl fmt::Display for Settling {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} non-finite and {} subnormal samples, silent from frame {}",
            self.non_finite, self.subnormal, self.silent_from
        )
    }
}

/// How `channels`, an output, settles: as after an impulse or the end of a signal, to see that it gives nothing a host
/// should not get and how long it rings before it is exactly silent, as against the tail the plugin reports.
pub fn settling<A: AsRef<[f32]>>(channels: &[A]) -> Settling {
    let mut settling = Settling {
        non_finite: 0,
        subnormal: 0,
        silent_from: 0,
    };
    for channel in channels {
        let channel = channel.as_ref();
        settling.non_finite += channel.iter().filter(|sample| !sample.is_finite()).count();
        settling.subnormal += channel
            .iter()
            .filter(|sample| sample.is_subnormal())
            .count();
        let sounding = channel
            .iter()
            .rposition(|&sample| sample != 0.0)
            .map_or(0, |frame| frame + 1);
        settling.silent_from = settling.silent_from.max(sounding);
    }
    settling
}

/// How late an output follows its input (`measured_latency`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Latency {
    frames: usize,
    correlation: f64,
}

impl Latency {
    /// The delay in frames at which the output is most like the input.
    pub fn frames(&self) -> usize {
        self.frames
    }

    /// How alike they are at that delay: their normalized correlation, from -1 to 1, 1 for an output that is the
    /// input delayed and scaled, and -1 for one that is it inverted; what the output holds outside the input delayed
    /// brings it nearer 0. Far from either, the delay says little.
    pub fn correlation(&self) -> f64 {
        self.correlation
    }
}

impl fmt::Display for Latency {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} frames, at a correlation of {}",
            self.frames, self.correlation
        )
    }
}

/// The delay, of `most` frames at most, at which `output` is most like `input`, a channel of each, by their
/// cross-correlation over the frames both have, normalized by the whole output, the most alike in either polarity, the
/// shortest delay of those alike as much; `None` where no delay finds sound in both, or every one meets a sample that
/// is not finite. It measures a plugin's real latency, to compare with the one it reports: give it an input with no
/// period near `most`, as an impulse or noise, and the plugin settings where it changes the sound least, since a plugin
/// that shapes the sound much, as one that compresses it hard, is less like its input at any delay.
pub fn measured_latency(input: &[f32], output: &[f32], most: usize) -> Option<Latency> {
    // Normalized by the frames both have alone, a delay that leaves them one sounding sample would be a perfect match.
    let output_energy: f64 = output
        .iter()
        .map(|&sample| f64::from(sample))
        .filter(|sample| sample.is_finite())
        .map(|sample| sample * sample)
        .sum();
    let mut best: Option<Latency> = None;
    for frames in 0..=most.min(output.len()) {
        let output = &output[frames..];
        let length = input.len().min(output.len());
        let (mut product, mut input_energy, mut sounds) = (0.0f64, 0.0f64, false);
        for (&x, &y) in input[..length].iter().zip(&output[..length]) {
            let (x, y) = (f64::from(x), f64::from(y));
            product += x * y;
            input_energy += x * x;
            sounds |= y != 0.0;
        }
        let correlation = product / (input_energy * output_energy).sqrt();
        if sounds
            && correlation.is_finite()
            && best.is_none_or(|best| correlation.abs() > best.correlation.abs())
        {
            best = Some(Latency {
                frames,
                correlation,
            });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::block::{Block, TimeSignature};
    use crate::param::Param;
    use crate::parameter::{Parameter, Range};
    use crate::parameters::Parameters;
    use crate::plugin::{PluginError, ProcessMode, Processor, Setup};

    const PARAMETERS: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear { min: 0.0, max: 1.0 },
        1.0,
    )];
    const GAIN: Param<f64> = Param::new(&PARAMETERS, 0);

    /// The input times the gain, plus the key's first channel; notes each part's transport.
    struct Keyed {
        transports: Arc<Mutex<Vec<Transport>>>,
    }

    impl Processor for Keyed {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let gain = block.value(GAIN) as f32;
            let key = block.key().map(|key| key[0]);
            self.transports
                .lock()
                .expect("no test thread panicked while holding the lock")
                .push(*block.transport());
            for channel in block.channels() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = *sample * gain + key.map_or(0.0, |key| key[frame]);
                }
            }
        }

        fn reset(&mut self) {}
    }

    struct Tested {
        transports: Arc<Mutex<Vec<Transport>>>,
    }

    impl Plugin for Tested {
        const NAME: &'static str = "Tested";
        const VENDOR: &'static str = "plugframe";
        const VERSION: &'static str = "0";
        const PARAMETERS: &'static [Parameter] = &PARAMETERS;
        const SIDECHAIN: bool = true;
        type Processor = Keyed;

        fn new() -> Self {
            Tested {
                transports: Arc::default(),
            }
        }

        fn processor(
            &self,
            _setup: &Setup,
            _parameters: &Parameters,
        ) -> Result<Keyed, PluginError> {
            Ok(Keyed {
                transports: Arc::clone(&self.transports),
            })
        }
    }

    fn active() -> TestHost<Tested> {
        let host = TestHost::<Tested>::new();
        assert_eq!(
            host.activate(48_000.0, 1024, ProcessMode::Realtime).ok(),
            Some(0)
        );
        host
    }

    #[test]
    fn a_render_makes_the_changes_at_their_frames_whatever_the_blocks() {
        let changes = [
            Change::new(301, GAIN, 0.75),
            Change::new(0, GAIN, 0.5),
            Change::new(300, GAIN, 0.25),
            Change::new(1000, GAIN, 0.0),
        ];
        let key = vec![0.125f32; 1000];
        let mut expected = vec![0.625f32; 1000];
        expected[300] = 0.375;
        for sample in &mut expected[301..] {
            *sample = 0.875;
        }
        for blocks in [
            &[1000][..],
            &[64],
            &[1, 3, 7],
            &[300],
            &[301],
            &[13, usize::MAX],
        ] {
            let host = active();
            let (mut left, mut right) = (vec![1.0f32; 1000], vec![1.0f32; 1000]);
            host.render(
                &mut [&mut left, &mut right],
                Some(&[&key[..]]),
                blocks,
                &changes,
                Transport::default(),
            );
            let difference = compare(&[&expected[..], &expected[..]], &[left, right]);
            assert!(difference.is_none(), "blocks of {blocks:?}: {difference}");
            assert_eq!(host.parameters().value(GAIN), 0.75);
        }
    }

    #[test]
    fn each_block_of_a_render_starts_where_the_last_ended() {
        // A quarter note, a bar of the time signature, is 200 frames, so that bars start between the blocks.
        let stopped = Transport {
            position: Some(1000),
            seconds: Some(2.0),
            steady_position: Some(50),
            system_time: Some(7),
            tempo: Some(14_400.0),
            beats: Some(1.5),
            bar_start: Some(1.0),
            bar_number: Some(3),
            time_signature: Some(TimeSignature {
                numerator: 1,
                denominator: 4,
            }),
            ..Transport::default()
        };
        // One block split at the changes, and a block from each change to the next.
        let changes = [300, 600, 900].map(|frame| Change::new(frame, GAIN, 0.5));
        for playing in [false, true] {
            let transport = stopped.with_playing(playing);
            let [whole, blocks] = [1000, 300].map(|length| {
                let host = active();
                let mut channel = vec![0.0f32; 1000];
                host.render(&mut [&mut channel], None, &[length], &changes, transport);
                let transports = host.plugin().transports.lock();
                transports
                    .expect("no test thread panicked while holding the lock")
                    .clone()
            });
            assert_eq!(whole.len(), 4);
            assert_eq!(blocks, whole, "playing: {playing}");
        }
    }

    #[test]
    #[should_panic(expected = "the blocks to render in are none")]
    fn a_render_in_blocks_of_no_frames_is_mistaken() {
        active().render(
            &mut [&mut [0.0f32; 4][..]],
            None,
            &[4, 0],
            &[],
            Transport::default(),
        );
    }

    #[test]
    fn outputs_that_are_the_same_bit_for_bit_do_not_differ() {
        let a = [vec![0.5, f32::NAN, -1.0], vec![0.25; 3]];
        let difference = compare(&a, &a.clone());
        assert!(difference.is_none());
    }

    #[test]
    fn a_difference_tells_its_count_its_largest_and_its_earliest_sample() {
        let a = [vec![0.0f32; 8], vec![0.0; 8]];
        let mut b = a.clone();
        b[1][3] = 0.5;
        b[0][5] = -0.25;
        b[0][3] = 1e-7;
        let difference = compare(&a, &b);
        assert_eq!(difference.differing(), 3);
        assert_eq!(difference.largest(), 0.5);
        assert_eq!(difference.first(), Some((0, 3)));
    }

    #[test]
    fn a_zero_of_the_other_sign_differs_by_nothing() {
        let difference = compare(&[[0.0f32]], &[[-0.0f32]]);
        assert_eq!(difference.differing(), 1);
        assert_eq!(difference.largest(), 0.0);
    }

    #[test]
    fn a_missing_or_non_finite_sample_differs_infinitely() {
        let difference = compare(&[vec![1.0f32, 2.0]], &[vec![1.0f32]]);
        assert_eq!(
            (difference.first(), difference.largest()),
            (Some((0, 1)), f32::INFINITY)
        );
        let difference = compare(&[vec![1.0f32]], &[vec![1.0f32], vec![0.0]]);
        assert_eq!(
            (difference.first(), difference.largest()),
            (Some((1, 0)), f32::INFINITY)
        );
        let difference = compare(&[[f32::NAN]], &[[0.0f32]]);
        assert_eq!(difference.largest(), f32::INFINITY);
    }

    #[test]
    fn settling_counts_what_a_host_should_not_get_and_finds_the_silence() {
        let left = [1.0f32, f32::NAN, 0.0, f32::MIN_POSITIVE / 2.0, 0.0, 0.0];
        let right = [0.0f32, f32::INFINITY, -0.0, 0.0, 0.0, 0.0];
        let settling = settling(&[&left[..], &right[..]]);
        assert_eq!(
            (
                settling.non_finite(),
                settling.subnormal(),
                settling.silent_from()
            ),
            (2, 1, 4)
        );
    }

    #[test]
    fn a_silent_output_is_silent_from_its_start_and_a_sounding_one_from_its_end() {
        assert_eq!(settling(&[[0.0f32; 4]]).silent_from(), 0);
        assert_eq!(settling(&[[0.0f32, 0.0, 0.0, 1.0]]).silent_from(), 4);
    }

    /// Noise, the same for a seed.
    fn noise(seed: u32, frames: usize) -> Vec<f32> {
        let mut state = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        (0..frames)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as f32 / u32::MAX as f32 - 0.5
            })
            .collect()
    }

    #[test]
    fn the_latency_measured_is_the_delay_of_a_delayed_input() {
        let input = noise(1, 4096);
        let mut output = vec![0.0; 4096];
        output[100..].copy_from_slice(&input[..3996]);
        let latency =
            measured_latency(&input, &output, 512).expect("the test's input is not silent");
        assert_eq!(latency.frames(), 100);
        assert!((latency.correlation() - 1.0).abs() < 1e-9, "{latency}");
    }

    #[test]
    fn an_inverted_output_is_found_at_its_delay_with_a_negative_correlation() {
        let input = noise(2, 2048);
        let mut output = vec![0.0; 2048];
        for (out, sample) in output[7..].iter_mut().zip(&input) {
            *out = -0.5 * sample;
        }
        let latency =
            measured_latency(&input, &output, 64).expect("the test's input is not silent");
        assert_eq!(latency.frames(), 7);
        assert!((latency.correlation() + 1.0).abs() < 1e-9, "{latency}");
    }

    #[test]
    fn a_filtered_impulse_is_as_late_as_its_peak_and_not_as_its_last_sample() {
        let mut input = [0.0f32; 64];
        input[0] = 1.0;
        let mut output = [0.0f32; 64];
        output[10..13].copy_from_slice(&[0.25, 0.5, 0.25]);
        let latency = measured_latency(&input, &output, 64).expect("the input is not silent");
        assert_eq!(latency.frames(), 11, "{latency}");
    }

    #[test]
    fn silence_has_no_latency() {
        assert_eq!(measured_latency(&[0.0; 64], &[0.0; 64], 8), None);
        assert_eq!(measured_latency(&noise(3, 64), &[0.0; 64], 8), None);
        // The output sounds past the last frame both have.
        assert_eq!(measured_latency(&[1.0], &[0.0, 1.0], 0), None);
    }
}
