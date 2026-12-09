//! A factory preset: a name and the plain values it gives the plugin's parameters by id, those it does not name at
//! their defaults; parameters excluded from presets stay as they are. The host bypass is no part of one. The editor
//! applies one as the user's edits; VST3, CLAP and AU hosts list the plugin's in their preset menus. Bytes the plugin
//! keeps beside a preset's values (`Plugin::preset_state`) come back to it after them.

use crate::errors;
use crate::parameter::Parameter;
use crate::plugin::{Plugin, StateKind};

/// One of the plugin's factory presets.
#[derive(Debug, Clone, Copy)]
pub struct Preset {
    /// The name hosts and the editor show.
    pub name: &'static str,
    /// Each parameter's id and plain value.
    pub values: &'static [(&'static str, f64)],
}

impl Preset {
    /// A preset named `name` giving each parameter of `values` its plain value, by id.
    pub const fn new(name: &'static str, values: &'static [(&'static str, f64)]) -> Self {
        Self { name, values }
    }

    /// The plain value the preset gives `parameter`: its own, or the parameter's default.
    pub fn value(&self, parameter: &Parameter) -> f64 {
        self.values
            .iter()
            .find(|(id, _)| *id == parameter.id)
            .map_or(parameter.default, |(_, value)| *value)
    }
}

/// The values of the parameters presets hold, as the editor takes them at run time: what the user saves as a preset
/// of their own, or what an A/B comparison keeps in each slot. A text of one `<id> = <plain value>` a line keeps it in a
/// file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// Each parameter's id and plain value.
    pub values: Vec<(String, f64)>,
}

impl Settings {
    /// The plain value the settings give `parameter`: their own, or the parameter's default.
    pub fn value(&self, parameter: &Parameter) -> f64 {
        self.values
            .iter()
            .find(|(id, _)| id == parameter.id)
            .map_or(parameter.default, |(_, value)| *value)
    }

    /// The settings as text, one `<id> = <plain value>` a line.
    pub fn to_text(&self) -> String {
        self.values
            .iter()
            .map(|(id, value)| format!("{id} = {value}\n"))
            .collect()
    }

    /// The settings of `text` as `to_text` writes it; a line that is not `<id> = <number>` is left out.
    pub fn from_text(text: &str) -> Self {
        let values = text
            .lines()
            .filter_map(|line| {
                let (id, value) = line.split_once('=')?;
                let value: f64 = value.trim().parse().ok()?;
                value.is_finite().then(|| (id.trim().to_owned(), value))
            })
            .collect();
        Self { values }
    }
}

/// A plugin as an instance's editor context reaches it to apply one of its factory presets, its type erased.
pub(crate) trait FactoryPresets: Send + Sync {
    /// Applies `preset`, with the bytes `Plugin::preset_state` gives it if it is one of the plugin's `PRESETS`, its
    /// values set by `set_values`, as `apply` does; whether it was applied.
    fn apply_factory(&self, preset: &Preset, set_values: &mut dyn FnMut()) -> bool;
}

impl<P: Plugin> FactoryPresets for P {
    fn apply_factory(&self, preset: &Preset, set_values: &mut dyn FnMut()) -> bool {
        let bytes = P::PRESETS
            .iter()
            .position(|factory| factory.name == preset.name && factory.values == preset.values)
            .and_then(|index| self.preset_state(index));
        apply(self, bytes, set_values)
    }
}

/// Applies a factory preset whose bytes beside its values are `bytes`: asks the plugin's `check_state` of them, and on
/// a refusal changes nothing; otherwise sets the values with `set_values`, then has the plugin's `restore` take the
/// bytes back. Whether the values were set: a `restore` that fails after `check_state` passed leaves them set, and is
/// logged.
pub(crate) fn apply<P: Plugin>(
    plugin: &P,
    bytes: Option<Vec<u8>>,
    set_values: impl FnOnce(),
) -> bool {
    if let Some(bytes) = &bytes
        && let Err(error) = plugin.check_state(bytes, StateKind::Preset)
    {
        log::warn!("{}: {error}", errors::PRESET_REFUSED);
        return false;
    }
    set_values();
    if let Some(bytes) = &bytes
        && let Err(error) = plugin.restore(bytes, StateKind::Preset)
    {
        log::warn!("{}: {error}", errors::PRESET_STATE_NOT_RESTORED);
    }
    true
}

/// Panics if a preset of `presets` names an id none of `parameters` has, as a misspelt one, or one excluded from
/// presets, or if two presets share a name, which hosts know a preset by. Evaluated as a constant, it stops the
/// plugin's build.
pub(crate) const fn check(parameters: &[Parameter], presets: &[Preset]) {
    let mut preset = 0;
    while preset < presets.len() {
        let mut other = preset + 1;
        while other < presets.len() {
            if same(presets[preset].name, presets[other].name) {
                panic!("{}", errors::PRESET_NAME_SHARED);
            }
            other += 1;
        }
        let values = presets[preset].values;
        let mut value = 0;
        while value < values.len() {
            let mut found = false;
            let mut index = 0;
            while index < parameters.len() {
                found |=
                    parameters[index].in_presets && same(parameters[index].id, values[value].0);
                index += 1;
            }
            if !found {
                panic!("{}", errors::PRESET_ID_UNKNOWN);
            }
            value += 1;
        }
        preset += 1;
    }
}

const fn same(one: &str, other: &str) -> bool {
    let (one, other) = (one.as_bytes(), other.as_bytes());
    if one.len() != other.len() {
        return false;
    }
    let mut index = 0;
    while index < one.len() {
        if one[index] != other[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::Range;

    const LIST: [Parameter; 2] = [
        Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 12.0,
            },
            0.0,
        ),
        Parameter::new("phase", "Phase", Range::Toggle, 0.0),
    ];

    #[test]
    fn a_preset_gives_its_values_and_the_defaults_of_the_rest() {
        let preset = Preset::new("Quiet", &[("gain", -12.0)]);
        check(&LIST, &[preset]);
        assert_eq!(preset.value(&LIST[0]), -12.0);
        assert_eq!(preset.value(&LIST[1]), 0.0);
    }

    #[test]
    fn settings_read_back_from_their_text_and_give_defaults_for_the_rest() {
        let settings = Settings {
            values: vec![("gain".to_owned(), -6.5)],
        };
        let read = Settings::from_text(&format!("{}phase = oops\n\n", settings.to_text()));
        assert_eq!(read, settings);
        assert_eq!(read.value(&LIST[0]), -6.5);
        assert_eq!(read.value(&LIST[1]), 0.0);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn a_misspelt_id_fails_the_check() {
        check(&LIST, &[Preset::new("Loud", &[("gian", 6.0)])]);
    }

    #[test]
    #[should_panic(expected = "share a name")]
    fn presets_of_one_name_fail_the_check() {
        check(
            &LIST,
            &[
                Preset::new("Loud", &[("gain", 6.0)]),
                Preset::new("Loud", &[("gain", 3.0)]),
            ],
        );
    }
}
