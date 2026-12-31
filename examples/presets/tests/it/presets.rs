//! The states a host saves and restores, through each format.

use plugframe::{Parameter, Plugin};
use plugframe_example_presets::{CURVE, DRIVE, MIX, OUTPUT, Saturator, TONE};
use plugframe_test_host::plughost::StatePurpose;
use plugframe_test_host::{Bundle, Format, Plugin as Hosted};

const BUNDLE: Bundle = Bundle {
    name: "plugframe Presets",
    clap_id: "dev.plugframe.example.presets",
    au_unit: "aufx:PfPs:Pfrm",
};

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
        .expect("the host lists the parameter and reads its value");
    parameter.plain(normalized)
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
        .expect("the plugin saves its state");
    let project = plugin
        .chain
        .save_state(0, StatePurpose::Project)
        .expect("the plugin saves its state");

    // plughost restores a preset onto the project's state, whose view differs here from the one the preset was saved in.
    set(&mut plugin, CURVE, 0.0);
    plugin
        .chain
        .restore_state(0, &preset, StatePurpose::Preset)
        .expect("plughost restores the state it saved");
    for (param, expected) in sound {
        let restored = plain(&mut plugin, param);
        assert!(
            (restored - expected).abs() < 1e-6,
            "{}: {restored} is not {expected}",
            parameter(param).id()
        );
    }
    // Over CLAP plughost says a state is a preset's, and the plugin leaves the view out of it. Over VST3 it gives the
    // stream no state type and no path, so plugframe takes the state as a project's, which holds the view setting.
    if matches!(format, Format::Clap) {
        assert!(plain(&mut plugin, CURVE) < 0.5, "the preset set the view");
    }

    plugin
        .chain
        .restore_state(0, &project, StatePurpose::Project)
        .expect("plughost restores the state it saved");
    assert!(plain(&mut plugin, CURVE) > 0.5, "the project lost the view");
}
