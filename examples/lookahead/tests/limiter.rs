//! What the bundles cannot show: how the processor starts over where the transport jumps and a block that follows on
//! does not, the latency and tail at each sample rate and release, and that processing allocates nothing.

use plugframe::wrapper::{AudioSlot, Instance, Processing};
use plugframe::{PluginError, ProcessMode, Tail, Transport, audit};
use plugframe_example_lookahead::{
    CEILING, DELTA, LOOKAHEAD, LimiterProcessor, Lookahead, RELEASE,
};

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

/// The limiter at 48 kHz with a 5 ms lookahead and the ceiling at -12 dB, active in a slot as a format adapter
/// holds it.
fn limiter() -> Result<(Instance<Lookahead>, AudioSlot<LimiterProcessor>), PluginError> {
    let instance = Instance::<Lookahead>::new();
    instance.parameters.set_value(CEILING, CEILING_DB);
    instance.parameters.set_value(LOOKAHEAD, FIVE_MS);
    instance.set_up(Processing {
        sample_rate: SAMPLE_RATE,
        max_frames: MAX_FRAMES,
        mode: ProcessMode::Realtime,
    });
    let (active, latency) = instance.activate()?;
    assert_eq!(latency as usize, LATENCY);
    let slot = AudioSlot::default();
    slot.set(Some(active));
    Ok((instance, slot))
}

/// The transport while playing, `position` samples in.
fn playing(position: i64) -> Transport {
    Transport {
        playing: true,
        position: Some(position),
        ..Transport::default()
    }
}

/// Plays `input` as one block at `position` on both channels; the left channel out.
fn play(
    (instance, slot): &(Instance<Lookahead>, AudioSlot<LimiterProcessor>),
    input: &[f32],
    position: i64,
) -> Vec<f32> {
    let mut left = input.to_vec();
    let mut right = input.to_vec();
    let mut channels = [left.as_mut_slice(), right.as_mut_slice()];
    slot.process(
        &mut channels,
        &instance.parameters,
        playing(position),
        ProcessMode::Realtime,
    );
    left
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
    let ceiling = 10f32.powf(CEILING_DB as f32 / 20.0);
    for (frame, sample) in output[..LATENCY].iter().enumerate() {
        assert!(
            (sample - ceiling).abs() < 1e-4,
            "frame {frame}: {sample} is not the ceiling {ceiling}"
        );
    }
    Ok(())
}

#[test]
fn the_latency_and_tail_follow_the_sample_rate_and_the_parameters() {
    let instance = Instance::<Lookahead>::new();
    instance.parameters.set_value(LOOKAHEAD, 3usize);
    instance.parameters.set_value(RELEASE, 250.0);
    // The 85 ms lookahead and the 250 ms release, in samples.
    for (sample_rate, latency, tail) in [
        (48_000.0, 4_080, 12_000),
        (88_200.0, 7_497, 22_050),
        (96_000.0, 8_160, 24_000),
    ] {
        instance.set_up(Processing {
            sample_rate,
            max_frames: MAX_FRAMES,
            mode: ProcessMode::Realtime,
        });
        assert_eq!(instance.latency(), latency);
        assert_eq!(instance.tail(), Tail::Samples(tail));
    }
}

#[test]
fn processing_allocates_nothing() -> Result<(), PluginError> {
    let (instance, slot) = limiter()?;
    let mut left = vec![0.8; MAX_FRAMES * 2];
    let mut right = vec![-0.8; MAX_FRAMES * 2];
    let bypass = instance.parameters.bypass_index();
    let calls = audit::allocator_calls(|| {
        let mut position = 0;
        for (frames, delta, bypassed) in [
            (1, false, false),
            (7, true, false),
            (MAX_FRAMES, false, true),
            (MAX_FRAMES * 2, true, false),
        ] {
            instance
                .parameters
                .set_plain(CEILING, -(frames as f64) / 100.0);
            instance.parameters.set_value(DELTA, delta);
            instance
                .parameters
                .set_plain(bypass, f64::from(u8::from(bypassed)));
            let mut channels = [&mut left[..frames], &mut right[..frames]];
            slot.process(
                &mut channels,
                &instance.parameters,
                playing(position),
                ProcessMode::Realtime,
            );
            position += frames as i64;
            slot.reset();
        }
    });
    assert_eq!(calls, 0);
    Ok(())
}
