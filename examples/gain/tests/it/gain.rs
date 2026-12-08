//! The gain through each format.

use plugframe::Plugin;
use plugframe_example_gain::{GAIN, Gain, RAMP_SECONDS};
use plugframe_test_host::plughost::Layout;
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

/// In 7.1.4, each of the twelve channels is scaled alike.
pub fn the_gain_scales_each_channel_of_a_surround_layout(format: Format) {
    let gain = &Gain::PARAMETERS[GAIN.index()];
    let mut plugin = Hosted::with_layout(&BUNDLE, format, Layout::Surround714);
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    // Each channel its own ramp, so that a channel dropped, or one output in another's place, shows.
    let input: Vec<Vec<f32>> = (1..=12)
        .map(|channel| {
            ramp()
                .iter()
                .map(|sample| sample * channel as f32)
                .collect()
        })
        .collect();
    let output = plugin.play_channels(&input);
    assert_eq!(output.len(), 12);
    let settled = (RAMP_SECONDS * SAMPLE_RATE) as usize + 1;
    let expected = 10f32.powf(-6.0 / 20.0);
    for (channel, (output, input)) in output.iter().zip(&input).enumerate() {
        for frame in settled..LENGTH {
            assert!(
                (output[frame] - input[frame] * expected).abs() < 1e-3,
                "channel {channel}, frame {frame}: {} is not {}",
                output[frame],
                input[frame] * expected
            );
        }
    }
}
