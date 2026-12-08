//! The ducker through each format, with a key and without.

use std::ops::Range;

use plugframe_example_ducker::{HOLD_SECONDS, RAMP_SECONDS};
use plugframe_test_host::plughost::Layout;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Ducker",
    clap_id: "dev.plugframe.example.ducker",
    au_unit: "aufx:PfDk:Pfrm",
};

/// The input's level, constant, so that the gain shows in each frame.
const INPUT: f32 = 0.5;
/// Where the key is loud.
const LOUD: Range<usize> = 500..1_500;
/// Long enough for the gain to come back after the hold and the ramp, and to cross several blocks.
const LENGTH: usize = 5_000;
/// The default depth, 12 dB, as a gain.
const LOWERED: f32 = 0.251_188_64;

fn frames(seconds: f64) -> usize {
    (seconds * SAMPLE_RATE) as usize
}

/// A key of `channels` channels at `level` over `LOUD`, silent elsewhere.
fn key(channels: usize, level: f32) -> Vec<Vec<f32>> {
    let channel: Vec<f32> = (0..LENGTH)
        .map(|frame| if LOUD.contains(&frame) { level } else { 0.0 })
        .collect();
    vec![channel; channels]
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

/// With a loud key: the input as it is until the key, lowered by the depth once the gain has ramped down, still lowered
/// for the hold after the key, and back once the gain has ramped up.
pub fn a_loud_key_lowers_the_input_by_the_depth(format: Format) {
    let mut plugin = Hosted::with_key(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let output = plugin.play_keyed(&[INPUT; LENGTH], &key(2, 0.5));
    let ramp = frames(RAMP_SECONDS) + 1;
    // The hold counts from the key's last loud frame.
    let released = LOUD.end - 1 + frames(HOLD_SECONDS);
    for channel in &output {
        assert_gain(channel, 0..LOUD.start, 1.0);
        assert_gain(channel, LOUD.start + ramp..released, LOWERED);
        assert_gain(channel, released + ramp..LENGTH, 1.0);
    }
}

/// A key at -40 dBFS, below the default threshold of -30.
pub fn a_key_below_the_threshold_lowers_nothing(format: Format) {
    let mut plugin = Hosted::with_key(&BUNDLE, format, Layout::Stereo, Layout::Stereo);
    let output = plugin.play_keyed(&[INPUT; LENGTH], &key(2, 0.01));
    assert_gain(&output[0], 0..LENGTH, 1.0);
}

pub fn without_a_key_nothing_is_lowered(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let output = plugin.play(&[INPUT; LENGTH]);
    assert_gain(&output, 0..LENGTH, 1.0);
}

/// A host that asks for 5.1, which the ducker does not list among its layouts, is refused it, for the main buses and
/// for the key.
pub fn a_layout_the_plugin_does_not_list_is_refused(format: Format) {
    let (took, main, _) =
        Hosted::asked_layouts(&BUNDLE, format, Layout::Surround51, Layout::Stereo);
    assert!(!took);
    assert_ne!(main, Some(Layout::Surround51), "main");
    let (took, _, key) = Hosted::asked_layouts(&BUNDLE, format, Layout::Stereo, Layout::Surround51);
    assert!(!took);
    assert_ne!(key, Some(Layout::Surround51), "key");
}
