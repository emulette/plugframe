//! The meter's audio through each format, with its fall-off set and its editor open.

use std::f32::consts::TAU;

use plugframe::Plugin;
use plugframe_example_meter::{FALLOFF, Meter};
use plugframe_test_host::errors;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Meter",
    clap_id: "dev.plugframe.example.meter",
    au_unit: "aufx:PfMt:Pfrm",
};

/// Several blocks and a bit, so that the worker takes more than one reading.
const LENGTH: usize = 2_000;

/// A 440 Hz sine that peaks at 0.8, so that the meter has something to measure.
fn sine() -> Vec<f32> {
    (0..LENGTH)
        .map(|frame| 0.8 * (TAU * 440.0 * frame as f32 / SAMPLE_RATE as f32).sin())
        .collect()
}

/// Plays the sine through `plugin`, which gives it back as it was.
fn assert_passes(plugin: &mut Hosted) {
    let input = sine();
    assert_eq!(plugin.play(&input), input);
}

pub fn the_audio_passes_unchanged(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    // The fall-off is a setting of the meter's own, which the audio does not hear.
    let falloff = &Meter::PARAMETERS[FALLOFF.index()];
    plugin.set(falloff.numeric_id(), falloff.normalized(60.0));
    assert_passes(&mut plugin);
}

pub fn the_audio_passes_unchanged_while_the_editor_is_open(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect(errors::EDITOR_OPENS);
    assert!(plugin.chain.editor_open(0).expect(errors::EDITOR_OPENS));
    assert_passes(&mut plugin);
    plugin.chain.close_editor(0).expect(errors::EDITOR_OPENS);
}
