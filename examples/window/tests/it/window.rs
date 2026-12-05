//! The gain, and the editor the app opens in a window of its own, here in a host's view.

use plugframe::Plugin;
use plugframe_example_window::{GAIN, RAMP_SECONDS, Windowed};
use plugframe_test_host::errors;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Window",
    clap_id: "dev.plugframe.example.window",
    au_unit: "aufx:PfWn:Pfrm",
};

/// Long enough for the ramp to settle, and to cross a block's end.
const LENGTH: usize = 2_000;

pub fn the_gain_scales_the_audio(format: Format) {
    let gain = &Windowed::PARAMETERS[GAIN.index()];
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin.set(gain.numeric_id(), gain.normalized(-6.0));
    let input = vec![0.5; LENGTH];
    let output = plugin.play(&input);
    let settled = (RAMP_SECONDS * SAMPLE_RATE) as usize + 1;
    let expected = 0.5 * 10f32.powf(-6.0 / 20.0);
    for (frame, sample) in output.iter().enumerate().skip(settled) {
        assert!(
            (sample - expected).abs() < 1e-5,
            "frame {frame}: {sample} is not {expected}"
        );
    }
}

pub fn the_editor_opens_in_the_host(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    plugin
        .chain
        .open_editor_without_focus(0)
        .expect(errors::EDITOR_OPENS);
    assert!(plugin.chain.editor_open(0).expect(errors::EDITOR_OPENS));
    plugin.play(&vec![0.5; LENGTH]);
    plugin.chain.close_editor(0).expect(errors::EDITOR_OPENS);
}
