//! A factory preset: a name and the plain values it gives the plugin's parameters by id, those it does not name at
//! their defaults; parameters excluded from presets stay as they are. The host bypass is no part of one. The editor
//! applies one as the user's edits; VST3, CLAP and AU hosts list the plugin's in their preset menus. Bytes the plugin
//! keeps beside a preset's values (`Plugin::preset_state`) come back to it after them.

use crate::errors;
use crate::hashes::{self, Hashes};
use crate::parameter::{self, Parameter};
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
    pub(crate) values: Vec<(String, f64)>,
}

impl Settings {
    /// The settings giving each parameter of `values` its plain value, by id, in that order.
    pub fn from_values<I, S>(values: I) -> Self
    where
        I: IntoIterator<Item = (S, f64)>,
        S: Into<String>,
    {
        Self {
            values: values
                .into_iter()
                .map(|(id, value)| (id.into(), value))
                .collect(),
        }
    }

    /// Each parameter's id and plain value, in the settings' order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, f64)> {
        self.values.iter().map(|(id, value)| (id.as_str(), *value))
    }

    /// Each parameter's id and plain value, in the settings' order, taken from the settings.
    pub fn into_values(self) -> Vec<(String, f64)> {
        self.values
    }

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
/// plugin's build. `ids` are `Hashes::ids(parameters)`.
pub(crate) const fn check(parameters: &[Parameter], ids: &Hashes, presets: &[Preset]) {
    let named_again = if presets.len() <= hashes::CAPACITY {
        first_named_again(presets)
    } else {
        first_named_again_pairwise(presets)
    };
    let count = parameters.len();
    let mut preset = 0;
    while preset < presets.len() {
        if preset == named_again {
            panic!("{}", errors::PRESET_NAME_SHARED);
        }
        // A preset lists its values in the parameters' order, as a rule: each id is compared with the parameter after
        // the last one found before it is looked up, which takes the compiler fewer of the steps it limits.
        let mut next = 0;
        let mut values = presets[preset].values;
        while let [(id, _), rest @ ..] = values {
            next = if next < count && parameters[next].in_presets && same(parameters[next].id, id) {
                next + 1
            } else {
                match held(parameters, ids, id) {
                    Some(index) => index + 1,
                    None => panic!("{}", errors::PRESET_ID_UNKNOWN),
                }
            };
            values = rest;
        }
        preset += 1;
    }
}

/// The index of the first preset of `presets`, of at most `hashes::CAPACITY`, whose name a later one has;
/// `presets.len()` if none's is. Each name is hashed once, and the names compared only with those of their hash.
const fn first_named_again(presets: &[Preset]) -> usize {
    let mut names = Hashes::new();
    let mut index = 0;
    while index < presets.len() {
        names.add(parameter::numeric_id_of(presets[index].name));
        index += 1;
    }
    names.sort();
    let mut first = presets.len();
    let mut at = 0;
    while at < names.len() {
        // A hash's presets are sorted by their indices: those after `at` of its hash are later.
        let mut later = at + 1;
        while later < names.len() && names.hash(later) == names.hash(at) {
            let (index, other) = (names.index(at), names.index(later));
            if same(presets[index].name, presets[other].name) {
                if index < first {
                    first = index;
                }
                break;
            }
            later += 1;
        }
        at += 1;
    }
    first
}

/// What `first_named_again` gives, for any number of presets, each pair of them compared.
const fn first_named_again_pairwise(presets: &[Preset]) -> usize {
    let mut preset = 0;
    while preset < presets.len() {
        let mut other = preset + 1;
        while other < presets.len() {
            if same(presets[preset].name, presets[other].name) {
                return preset;
            }
            other += 1;
        }
        preset += 1;
    }
    presets.len()
}

/// The index of a parameter of `parameters` that presets hold whose id is `id`, found by its hash among `ids`,
/// `Hashes::ids(parameters)`, or each parameter compared with it where they are more than those hold; none if no
/// parameter's is.
const fn held(parameters: &[Parameter], ids: &Hashes, id: &str) -> Option<usize> {
    if parameters.len() > hashes::CAPACITY {
        return held_scanning(parameters, id);
    }
    let hash = parameter::numeric_id_of(id);
    let mut at = ids.first(hash);
    while at < ids.len() && ids.hash(at) == hash {
        let index = ids.index(at);
        if parameters[index].in_presets && same(parameters[index].id, id) {
            return Some(index);
        }
        at += 1;
    }
    None
}

/// What `held` gives, each parameter compared with `id`.
const fn held_scanning(parameters: &[Parameter], id: &str) -> Option<usize> {
    let mut index = 0;
    while index < parameters.len() {
        if parameters[index].in_presets && same(parameters[index].id, id) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Whether `one` and `other` are the same text, as a `const fn` compares them.
const fn same(one: &str, other: &str) -> bool {
    let (whole, other_whole) = (one.as_bytes(), other.as_bytes());
    if whole.len() != other_whole.len() {
        return false;
    }
    // Eight bytes a step, which takes the compiler fewer of the steps it limits as a plugin's build compares every id
    // its presets name.
    let (mut one, mut other) = (whole, other_whole);
    while let (
        [a0, a1, a2, a3, a4, a5, a6, a7, one_rest @ ..],
        [b0, b1, b2, b3, b4, b5, b6, b7, other_rest @ ..],
    ) = (one, other)
    {
        if (*a0 ^ *b0)
            | (*a1 ^ *b1)
            | (*a2 ^ *b2)
            | (*a3 ^ *b3)
            | (*a4 ^ *b4)
            | (*a5 ^ *b5)
            | (*a6 ^ *b6)
            | (*a7 ^ *b7)
            != 0
        {
            return false;
        }
        (one, other) = (one_rest, other_rest);
    }
    // The last eight bytes of a text of eight or more, some or all of them compared already.
    if let ([.., a0, a1, a2, a3, a4, a5, a6, a7], [.., b0, b1, b2, b3, b4, b5, b6, b7]) =
        (whole, other_whole)
    {
        return (*a0 ^ *b0)
            | (*a1 ^ *b1)
            | (*a2 ^ *b2)
            | (*a3 ^ *b3)
            | (*a4 ^ *b4)
            | (*a5 ^ *b5)
            | (*a6 ^ *b6)
            | (*a7 ^ *b7)
            == 0;
    }
    while let ([a, one_rest @ ..], [b, other_rest @ ..]) = (one, other) {
        if *a != *b {
            return false;
        }
        (one, other) = (one_rest, other_rest);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::Range;

    fn checked(parameters: &[Parameter], presets: &[Preset]) {
        check(parameters, &Hashes::ids(parameters), presets);
    }

    #[test]
    fn texts_are_the_same_only_byte_for_byte() {
        let text = "abcdefghijklmnopqrstu";
        for length in 0..=text.len() {
            let one = &text[..length];
            assert!(same(one, one), "{one}");
            assert!(!same(one, &text[..length.saturating_sub(1)]) || length == 0);
            for at in 0..length {
                let other = format!("{}_{}", &one[..at], &one[at + 1..]);
                assert!(!same(one, &other), "{one} {other}");
            }
        }
    }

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
        checked(&LIST, &[preset]);
        assert_eq!(preset.value(&LIST[0]), -12.0);
        assert_eq!(preset.value(&LIST[1]), 0.0);
    }

    #[test]
    fn settings_read_back_from_their_text_and_give_defaults_for_the_rest() {
        let settings = Settings::from_values([("gain", -6.5)]);
        let read = Settings::from_text(&format!("{}phase = oops\n\n", settings.to_text()));
        assert_eq!(read, settings);
        assert_eq!(read.value(&LIST[0]), -6.5);
        assert_eq!(read.value(&LIST[1]), 0.0);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn a_misspelt_id_fails_the_check() {
        checked(&LIST, &[Preset::new("Loud", &[("gian", 6.0)])]);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn an_id_that_hashes_as_a_parameter_s_fails_the_check() {
        let list = [Parameter::new("liquid", "Liquid", Range::Toggle, 0.0)];
        checked(&list, &[Preset::new("Wet", &[("costarring", 1.0)])]);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn the_id_of_a_parameter_excluded_from_presets_fails_the_check() {
        let list = [LIST[0], LIST[1].excluded_from_presets()];
        checked(&list, &[Preset::new("Inverted", &[("phase", 1.0)])]);
    }

    #[test]
    #[should_panic(expected = "share a name")]
    fn a_shared_name_before_an_unknown_id_fails_the_check_for_its_name() {
        checked(
            &LIST,
            &[
                Preset::new("Loud", &[("gain", 6.0)]),
                Preset::new("Wrong", &[("gian", 6.0)]),
                Preset::new("Loud", &[("gain", 3.0)]),
            ],
        );
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn an_unknown_id_before_a_shared_name_fails_the_check_for_its_id() {
        checked(
            &LIST,
            &[
                Preset::new("Wrong", &[("gain", 1.0), ("gian", 6.0)]),
                Preset::new("Loud", &[("gain", 6.0)]),
                Preset::new("Loud", &[("gain", 3.0)]),
            ],
        );
    }

    #[test]
    fn the_first_name_given_again_is_the_same_sorted_as_compared_pairwise() {
        let named = |names: &[&'static str]| -> Vec<Preset> {
            names.iter().map(|&name| Preset::new(name, &[])).collect()
        };
        let lists = [
            named(&[]),
            named(&["A", "B", "C"]),
            named(&["A", "B", "C", "B", "A"]),
            named(&["costarring", "B", "liquid", "C"]),
            named(&["liquid", "B", "costarring", "B", "liquid"]),
            named(&["zinke", "altarage", "B", "altarage"]),
        ];
        let firsts: Vec<usize> = lists.iter().map(|list| first_named_again(list)).collect();
        assert_eq!(firsts, [0, 3, 0, 4, 0, 1]);
        let pairwise: Vec<usize> = lists
            .iter()
            .map(|list| first_named_again_pairwise(list))
            .collect();
        assert_eq!(pairwise, firsts);
        let ids = [
            Parameter::new("liquid", "Liquid", Range::Toggle, 0.0),
            Parameter::new("altarage", "Altarage", Range::Toggle, 0.0).excluded_from_presets(),
            Parameter::new("zinke", "Zinke", Range::Toggle, 0.0),
            LIST[0],
        ];
        let sorted = Hashes::ids(&ids);
        for id in ["liquid", "costarring", "altarage", "zinke", "gain", "gian"] {
            assert_eq!(held(&ids, &sorted, id), held_scanning(&ids, id), "{id}");
        }
        assert_eq!(held(&ids, &sorted, "zinke"), Some(2));
        assert_eq!(held(&ids, &sorted, "altarage"), None);
    }

    #[test]
    #[should_panic(expected = "share a name")]
    fn presets_of_one_name_fail_the_check() {
        checked(
            &LIST,
            &[
                Preset::new("Loud", &[("gain", 6.0)]),
                Preset::new("Loud", &[("gain", 3.0)]),
            ],
        );
    }
}
