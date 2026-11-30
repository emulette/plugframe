//! The gain and the host's bypass through each format.

use plugframe::Plugin;
use plugframe_example_gain::{GAIN, Gain, RAMP_SECONDS};
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Gain",
    clap_id: "dev.plugframe.example.gain",
    au_unit: "aufx:PfGn:Pfrm",
};

/// Long enough for the ramp to settle, and to cross a block's end.
const LENGTH: usize = 2_000;

/// A ramp from 0 by 1/1000 a sample.
fn ramp() -> Vec<f32> {
    (0..LENGTH).map(|frame| frame as f32 / 1_000.0).collect()
}

pub fn the_gain_scales_the_audio(format: Format) {
    let gain = &Gain::PARAMETERS[GAIN.index()];
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    let input = ramp();
    let output = plugin.play(&input);
    let settled = (RAMP_SECONDS * SAMPLE_RATE) as usize + 1;
    let expected = 10f32.powf(-6.0 / 20.0);
    for frame in settled..LENGTH {
        assert!(
            (output[frame] - input[frame] * expected).abs() < 1e-4,
            "frame {frame}: {} is not {}",
            output[frame],
            input[frame] * expected
        );
    }
}

pub fn bypassed_the_input_passes(format: Format) {
    let gain = &Gain::PARAMETERS[GAIN.index()];
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.set(gain.numeric_id(), gain.normalized(-24.0));
    plugin.bypass();
    let input = ramp();
    let output = plugin.play(&input);
    // The bypass crossfades over 10 ms, then the input passes as it is: a gain has no latency.
    let crossfaded = (0.01 * SAMPLE_RATE) as usize + 2;
    for frame in crossfaded..LENGTH {
        assert!(
            (output[frame] - input[frame]).abs() < 1e-5,
            "frame {frame}: {} is not {}",
            output[frame],
            input[frame]
        );
    }
}
