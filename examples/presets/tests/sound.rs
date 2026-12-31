//! The saturator's sound, at the declared defaults where a test sets nothing, whatever default the user saved.

use plugframe::testing::TestHost;
use plugframe::{PluginError, ProcessMode, Transport};
use plugframe_example_presets::{DRIVE, MIX, RAMP_SECONDS, Saturator, TONE};

const SAMPLE_RATE: f64 = 48_000.0;
/// The frames in a block the tests play.
const BLOCK: usize = 512;
/// Long enough for the ramps to settle, and to cross a block's end.
const LENGTH: usize = 2_000;

/// The saturator at 48 kHz, its parameters at their defaults, active.
fn saturator() -> Result<TestHost<Saturator>, PluginError> {
    let host = TestHost::<Saturator>::at_defaults();
    host.activate(SAMPLE_RATE, BLOCK, ProcessMode::Realtime)?;
    Ok(host)
}

/// A ramp from 0 by 1/1000 a sample, which reaches 2.
fn ramp() -> Vec<f32> {
    (0..LENGTH).map(|frame| frame as f32 / 1_000.0).collect()
}

/// Plays `input` on both channels in blocks of `BLOCK`, one following on from the other; the left channel out.
fn play(host: &TestHost<Saturator>, input: &[f32]) -> Vec<f32> {
    let mut output = Vec::with_capacity(input.len());
    for (block, samples) in input.chunks(BLOCK).enumerate() {
        let mut left = samples.to_vec();
        let mut right = samples.to_vec();
        let transport = Transport::new()
            .with_playing(true)
            .with_position(Some((block * BLOCK) as i64));
        host.process(&mut [&mut left, &mut right], transport);
        output.extend(left);
    }
    output
}

#[test]
fn a_hot_input_is_held_below_full_scale() -> Result<(), PluginError> {
    let host = saturator()?;
    host.parameters().set_value(DRIVE, 36.0);
    host.parameters().set_value(TONE, 20_000.0);
    let output = play(&host, &ramp());
    let peak = output
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    // The saturation holds the driven input to 1, and the low-pass and the mix, blending values below 1, do not
    // exceed it; at the ramp's end the saturation is full.
    assert!(peak <= 1.0 + 1e-5, "the peak {peak} exceeds full scale");
    assert!(peak > 0.99, "the peak {peak} is not saturated");
    Ok(())
}

#[test]
fn a_nan_in_the_input_does_not_stay() -> Result<(), PluginError> {
    let host = saturator()?;
    let mut input = ramp();
    input[100] = f32::NAN;
    let output = play(&host, &input);
    assert!(output[101..].iter().all(|sample| sample.is_finite()));
    Ok(())
}

#[test]
fn at_no_mix_the_input_passes() -> Result<(), PluginError> {
    let host = saturator()?;
    host.parameters().set_value(MIX, 0.0);
    let input = ramp();
    let output = play(&host, &input);
    let settled = (RAMP_SECONDS * SAMPLE_RATE) as usize + 1;
    for frame in settled..LENGTH {
        assert!(
            (output[frame] - input[frame]).abs() < 1e-5,
            "frame {frame}: {} is not {}",
            output[frame],
            input[frame]
        );
    }
    Ok(())
}
