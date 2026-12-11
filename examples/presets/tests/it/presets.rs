//! The saturator's sound, and the states a host saves and restores, through each format.

use plugframe::{Parameter, Plugin};
use plugframe_example_presets::errors;
use plugframe_example_presets::{CURVE, DRIVE, MIX, OUTPUT, RAMP_SECONDS, Saturator, TONE};
use plugframe_test_host::errors as host_errors;
use plugframe_test_host::plughost::StatePurpose;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted, SAMPLE_RATE};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Presets",
    clap_id: "dev.plugframe.example.presets",
    au_unit: "aufx:PfPs:Pfrm",
};

/// Long enough for the ramps to settle, and to cross a block's end.
const LENGTH: usize = 2_000;

fn parameter(param: impl Into<usize>) -> &'static Parameter {
    &Saturator::PARAMETERS[param.into()]
}

/// Sets `param` to the plain value `plain`, as a host's control does.
fn set(plugin: &mut Hosted, param: impl Into<usize>, plain: f64) {
    let parameter = parameter(param);
    plugin.set(parameter.numeric_id(), parameter.normalized(plain));
}

/// The plain value the host reads `param` at.
fn plain(plugin: &mut Hosted, param: impl Into<usize>) -> f64 {
    let parameter = parameter(param);
    let normalized = plugin
        .value(parameter.numeric_id())
        .expect(errors::TEST_PARAMETER_READS);
    parameter.plain(normalized)
}

/// A ramp from 0 by 1/1000 a sample, which reaches 2.
fn ramp() -> Vec<f32> {
    (0..LENGTH).map(|frame| frame as f32 / 1_000.0).collect()
}

pub fn a_hot_input_is_held_below_full_scale(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    set(&mut plugin, DRIVE, 36.0);
    set(&mut plugin, TONE, 20_000.0);
    let output = plugin.play(&ramp());
    let peak = output
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    // The saturation holds the driven input to 1, and the low-pass and the mix, blending values below 1, do not
    // exceed it; at the ramp's end the saturation is full.
    assert!(peak <= 1.0 + 1e-5, "the peak {peak} exceeds full scale");
    assert!(peak > 0.99, "the peak {peak} is not saturated");
}

pub fn at_no_mix_the_input_passes(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    set(&mut plugin, MIX, 0.0);
    let input = ramp();
    let output = plugin.play(&input);
    let settled = (RAMP_SECONDS * SAMPLE_RATE) as usize + 1;
    for frame in settled..LENGTH {
        assert!(
            (output[frame] - input[frame]).abs() < 1e-5,
            "frame {frame}: {} is not {}",
            output[frame],
            input[frame]
        );
    }
}

pub fn a_hosts_preset_holds_the_sound_and_leaves_the_view_out(format: Format) {
    let mut plugin = Hosted::new(&BUNDLE, format, None);
    let sound = [(DRIVE, 18.0), (TONE, 1_000.0), (MIX, 40.0), (OUTPUT, -3.0)];
    for (param, value) in sound {
        set(&mut plugin, param, value);
    }
    set(&mut plugin, CURVE, 1.0);
    let preset = plugin
        .chain
        .save_state(0, StatePurpose::Preset)
        .expect(host_errors::STATE_SAVES);
    let project = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect(host_errors::STATE_SAVES);

    // plughost restores a state onto a new instance, which starts at the plugin's defaults.
    plugin
        .chain
        .restore_state(0, &preset, StatePurpose::Preset)
        .expect(errors::TEST_STATE_RESTORES);
    for (param, expected) in sound {
        let restored = plain(&mut plugin, param);
        assert!(
            (restored - expected).abs() < 1e-6,
            "{}: {restored} is not {expected}",
            parameter(param).id()
        );
    }
    // A CLAP host says a state is a preset's, and the plugin leaves the view out of it. A VST3 host does not say, so
    // plugframe takes every VST3 state as the project's, which holds the view setting.
    if matches!(format, Format::Clap) {
        assert!(plain(&mut plugin, CURVE) < 0.5, "the preset set the view");
    }

    plugin
        .chain
        .restore_state(0, &project, StatePurpose::Project)
        .expect(errors::TEST_STATE_RESTORES);
    assert!(plain(&mut plugin, CURVE) > 0.5, "the project lost the view");
}
