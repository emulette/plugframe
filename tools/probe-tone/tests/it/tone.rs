//! The tone probe's tone through each format.

use std::f64::consts::TAU;

use plugframe::Plugin;
use plugframe_probe_tone::{FREQUENCY, LEVEL, ProbeTone};
use plugframe_test_host::plughost::{Layout, Tail};
use plugframe_test_host::{BLOCK, Bundle, Format, Play, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Probe Tone",
    clap_id: "dev.plugframe.probe.tone",
    au_unit: "augn:PfTn:Pfrm",
};

pub fn the_tone_plays_at_its_level_without_notes(format: Format) {
    let mut plugin = Hosted::with_buses(&BUNDLE, format, Layout::None, Layout::Stereo);
    let level = &ProbeTone::PARAMETERS[LEVEL.index()];
    plugin.set(level.numeric_id(), level.normalized(-6.0));
    // A host that hears of no tail may stop processing a plugin with nothing in.
    assert_eq!(plugin.chain.tail(), Tail::Infinite);
    let output = plugin.play_with(Play::new(2 * BLOCK)).channels;
    assert_eq!(output.len(), 2);
    let peak = 10f64.powf(-6.0 / 20.0);
    for channel in &output {
        for (frame, &sample) in channel.iter().enumerate() {
            let expected = peak * (frame as f64 * FREQUENCY / SAMPLE_RATE * TAU).sin();
            assert!(
                (f64::from(sample) - expected).abs() < 1e-5,
                "frame {frame}: {sample} is not {expected}"
            );
        }
    }
}
