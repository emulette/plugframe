//! The factory presets, applied as a host's preset menu applies one: each gives the values it names and the defaults of the rest,
//! and leaves the setting of the view as it is.

use plugframe::Plugin;
use plugframe::wrapper::Instance;
use plugframe_example_presets::{CURVE, Saturator};

#[test]
fn a_factory_preset_sets_its_values_and_the_defaults_of_the_rest_and_leaves_the_view() {
    let instance = Instance::<Saturator>::new();
    let parameters = &instance.parameters;
    for (number, preset) in Saturator::PRESETS.iter().enumerate() {
        // Every setting of the sound at its least, which no default is, and the view setting on.
        for (index, parameter) in Saturator::PARAMETERS.iter().enumerate() {
            parameters.set_plain(index, parameter.bounds().0);
        }
        parameters.set_value(CURVE, true);

        assert!(instance.apply_preset(number));

        for (index, parameter) in Saturator::PARAMETERS
            .iter()
            .enumerate()
            .filter(|(_, parameter)| parameter.in_presets)
        {
            let expected = preset
                .values
                .iter()
                .find(|(id, _)| *id == parameter.id)
                .map_or(parameter.default, |(_, plain)| *plain);
            let plain = parameters.plain(index);
            assert!(
                (plain - expected).abs() < 1e-6,
                "{} gives {} {plain}, not {expected}",
                preset.name,
                parameter.id
            );
        }
        assert!(
            parameters.value(CURVE),
            "{} changed the view setting",
            preset.name
        );
    }
}
