//! The gain the key gives the input: the depth while the key is above the threshold, and for the hold after.

use std::ops::Range;

use plugframe::testing::TestHost;
use plugframe::{Layout, PluginError, ProcessMode, Transport};
use plugframe_example_ducker::{DEPTH, Ducker, HOLD_SECONDS, RAMP_SECONDS, THRESHOLD};

const SAMPLE_RATE: f64 = 48_000.0;
/// The input's level, constant, so that the gain shows in each frame.
const INPUT: f32 = 0.5;
/// Where the key is loud.
const LOUD: Range<usize> = 500..1_500;
/// Long enough for the gain to come back after the hold and the ramp.
const LENGTH: usize = 5_000;

fn frames(seconds: f64) -> usize {
    (seconds * SAMPLE_RATE) as usize
}

/// The left channel out of a stereo input at `INPUT`, the threshold at -30 dB and the depth at 12, with a mono key at
/// `level` over `LOUD`, silent elsewhere.
fn ducked(level: f32) -> Result<Vec<f32>, PluginError> {
    let host = TestHost::<Ducker>::new().with_key(Layout::Mono);
    host.parameters().set_value(THRESHOLD, -30.0);
    host.parameters().set_value(DEPTH, 12.0);
    host.activate(SAMPLE_RATE, LENGTH, ProcessMode::Realtime)?;
    let mut key = vec![0.0; LENGTH];
    key[LOUD].fill(level);
    let (mut left, mut right) = (vec![INPUT; LENGTH], vec![INPUT; LENGTH]);
    host.process_keyed(
        &mut [&mut left, &mut right],
        Some(&[&key]),
        Transport::default(),
    );
    Ok(left)
}

fn assert_gain(output: &[f32], frames: Range<usize>, gain: f32) {
    for frame in frames {
        assert!(
            (output[frame] - INPUT * gain).abs() < 1e-5,
            "frame {frame}: {} is not {}",
            output[frame],
            INPUT * gain
        );
    }
}

#[test]
fn a_loud_key_lowers_the_input_by_the_depth_until_the_hold_ends() -> Result<(), PluginError> {
    let output = ducked(0.5)?;
    let ramp = frames(RAMP_SECONDS) + 1;
    // The hold counts from the key's last loud frame.
    let released = LOUD.end - 1 + frames(HOLD_SECONDS);
    assert_gain(&output, 0..LOUD.start, 1.0);
    assert_gain(
        &output,
        LOUD.start + ramp..released,
        10f32.powf(-12.0 / 20.0),
    );
    assert_gain(&output, released + ramp..LENGTH, 1.0);
    Ok(())
}

#[test]
fn a_key_below_the_threshold_lowers_nothing() -> Result<(), PluginError> {
    // -40 dBFS.
    assert_gain(&ducked(0.01)?, 0..LENGTH, 1.0);
    Ok(())
}
