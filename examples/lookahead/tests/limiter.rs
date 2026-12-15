//! The limiter's delay, ceiling and delta; how the processor starts over where the transport jumps and a block that
//! follows on does not; the latency and tail at each sample rate and release; and that processing allocates nothing.

use std::f64::consts::TAU;

use plugframe::testing::TestHost;
use plugframe::{PluginError, ProcessMode, Tail, Transport, audit};
use plugframe_example_lookahead::{BYPASS, CEILING, DELTA, LOOKAHEAD, Lookahead, RELEASE};

#[global_allocator]
static ALLOCATOR: audit::CountingAllocator = audit::CountingAllocator;

const SAMPLE_RATE: f64 = 48_000.0;
const MAX_FRAMES: usize = 1_024;
/// The frames in a block the tests play.
const BLOCK: usize = 1_000;
/// The 5 ms lookahead's choice, and its latency in samples at 48 kHz.
const FIVE_MS: usize = 1;
const LATENCY: usize = 240;
const CEILING_DB: f64 = -12.0;

/// The limiter at 48 kHz with a 5 ms lookahead and the ceiling at -12 dB, active.
fn limiter() -> Result<TestHost<Lookahead>, PluginError> {
    let host = TestHost::<Lookahead>::new();
    host.parameters().set_value(CEILING, CEILING_DB);
    host.parameters().set_value(LOOKAHEAD, FIVE_MS);
    host.activate(SAMPLE_RATE, MAX_FRAMES, ProcessMode::Realtime)?;
    Ok(host)
}

/// The transport while playing, `position` samples in.
fn playing(position: i64) -> Transport {
    Transport::new()
        .with_playing(true)
        .with_position(Some(position))
}

/// Plays `input` as one block at `position` on both channels; the left channel out.
fn play(host: &TestHost<Lookahead>, input: &[f32], position: i64) -> Vec<f32> {
    let mut left = input.to_vec();
    let mut right = input.to_vec();
    host.process(&mut [&mut left, &mut right], playing(position));
    left
}

/// Plays `input` on both channels in blocks of `BLOCK`, one following on from the other; the left channel out.
fn play_through(host: &TestHost<Lookahead>, input: &[f32]) -> Vec<f32> {
    let mut output = Vec::with_capacity(input.len());
    for (block, samples) in input.chunks(BLOCK).enumerate() {
        output.extend(play(host, samples, (block * BLOCK) as i64));
    }
    output
}

/// The ceiling as an amplitude.
fn ceiling() -> f32 {
    10f32.powf(CEILING_DB as f32 / 20.0)
}

/// Long enough for the burst to come out of the lookahead.
const LENGTH: usize = 4_000;
/// Where the burst starts in the input, and how many samples it has.
const BURST: usize = 2_000;
const BURST_LENGTH: usize = 100;

/// A 1 kHz sine at 0.1, which stays below the ceiling.
fn quiet() -> Vec<f32> {
    (0..LENGTH)
        .map(|frame| (0.1 * (TAU * 1_000.0 * frame as f64 / SAMPLE_RATE).sin()) as f32)
        .collect()
}

/// The sine with 0.8, above the ceiling, for `BURST_LENGTH` samples.
fn with_burst() -> Vec<f32> {
    let mut input = quiet();
    input[BURST..BURST + BURST_LENGTH].fill(0.8);
    input
}

/// `input` delayed by the lookahead.
fn delayed(input: &[f32]) -> Vec<f32> {
    (0..input.len())
        .map(|frame| frame.checked_sub(LATENCY).map_or(0.0, |at| input[at]))
        .collect()
}

fn assert_close(actual: &[f32], expected: &[f32]) {
    assert_eq!(actual.len(), expected.len());
    for (frame, (actual, expected)) in actual.iter().zip(expected).enumerate() {
        assert!(
            (actual - expected).abs() < 1e-5,
            "frame {frame}: {actual} is not {expected}"
        );
    }
}

#[test]
fn a_signal_below_the_ceiling_comes_out_delayed_and_unchanged() -> Result<(), PluginError> {
    let host = limiter()?;
    let input = quiet();
    assert_close(&play_through(&host, &input), &delayed(&input));
    Ok(())
}

#[test]
fn a_peak_above_the_ceiling_comes_out_no_higher_than_the_ceiling() -> Result<(), PluginError> {
    let host = limiter()?;
    let output = play_through(&host, &with_burst());
    // The burst comes out of the delay, brought down to the ceiling and no further.
    let arrives = BURST + LATENCY;
    for (frame, sample) in output.iter().enumerate().skip(arrives).take(BURST_LENGTH) {
        assert!(
            (sample - ceiling()).abs() < 1e-4,
            "frame {frame}: {sample} is not the ceiling {}",
            ceiling()
        );
    }
    for (frame, sample) in output.iter().enumerate() {
        assert!(
            sample.abs() <= ceiling() + 1e-5,
            "frame {frame}: {sample} is above the ceiling {}",
            ceiling()
        );
    }
    Ok(())
}

#[test]
fn the_delta_is_what_the_limiter_takes_away() -> Result<(), PluginError> {
    let input = with_burst();
    let limited = play_through(&limiter()?, &input);
    let host = limiter()?;
    host.parameters().set_value(DELTA, true);
    let output = play_through(&host, &input);
    let taken: Vec<f32> = limited
        .iter()
        .zip(delayed(&input))
        .map(|(kept, original)| kept - original)
        .collect();
    assert_close(&output, &taken);
    assert!(output.iter().any(|sample| sample.abs() > 0.1));
    Ok(())
}

#[test]
fn a_jump_of_the_transport_starts_the_limiter_over() -> Result<(), PluginError> {
    let host = limiter()?;
    play(&host, &[0.8; BLOCK], 0);
    // Playback jumps: the delay holds the audio from before, which must not play, and the gain starts at 1.
    let quiet: Vec<f32> = (0..BLOCK).map(|frame| frame as f32 * 1e-4).collect();
    let output = play(&host, &quiet, 100_000);
    assert!(output[..LATENCY].iter().all(|&sample| sample == 0.0));
    for (frame, (sample, original)) in output[LATENCY..].iter().zip(&quiet).enumerate() {
        assert!(
            (sample - original).abs() < 1e-6,
            "frame {}: {sample} is not {original}",
            frame + LATENCY
        );
    }
    Ok(())
}

#[test]
fn a_block_that_follows_on_plays_the_delay_and_keeps_the_gain() -> Result<(), PluginError> {
    let host = limiter()?;
    play(&host, &[0.8; BLOCK], 0);
    let output = play(&host, &[0.1; BLOCK], BLOCK as i64);
    // The loud audio still in the delay comes out, held to the ceiling by the gain the lookahead brought down.
    for (frame, sample) in output[..LATENCY].iter().enumerate() {
        assert!(
            (sample - ceiling()).abs() < 1e-4,
            "frame {frame}: {sample} is not the ceiling {}",
            ceiling()
        );
    }
    Ok(())
}

#[test]
fn the_latency_and_tail_follow_the_sample_rate_and_the_parameters() -> Result<(), PluginError> {
    let host = TestHost::<Lookahead>::new();
    host.parameters().set_value(LOOKAHEAD, 3usize);
    host.parameters().set_value(RELEASE, 250.0);
    // The 85 ms lookahead and the 250 ms release, in samples.
    for (sample_rate, latency, tail) in [
        (48_000.0, 4_080, 12_000),
        (88_200.0, 7_497, 22_050),
        (96_000.0, 8_160, 24_000),
    ] {
        let told = host.activate(sample_rate, MAX_FRAMES, ProcessMode::Realtime)?;
        assert_eq!(told, latency);
        assert_eq!(host.tail(), Tail::Samples(tail));
    }
    Ok(())
}

#[test]
fn processing_allocates_nothing() -> Result<(), PluginError> {
    let host = limiter()?;
    let mut left = vec![0.8; MAX_FRAMES * 2];
    let mut right = vec![-0.8; MAX_FRAMES * 2];
    let calls = audit::allocator_calls(|| {
        let mut position = 0;
        for (frames, delta, bypassed) in [
            (1, false, false),
            (7, true, false),
            (MAX_FRAMES, false, true),
            (MAX_FRAMES * 2, true, false),
        ] {
            let parameters = host.parameters();
            parameters.set_plain(CEILING, -(frames as f64) / 100.0);
            parameters.set_value(DELTA, delta);
            parameters.set_value(BYPASS, bypassed);
            host.process(
                &mut [&mut left[..frames], &mut right[..frames]],
                playing(position),
            );
            position += frames as i64;
            host.reset();
        }
    });
    assert_eq!(calls, 0);
    Ok(())
}
