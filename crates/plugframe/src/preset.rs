//! A factory preset: an id that never changes, a name, and the plain values it gives the plugin's parameters by
//! parameter id, those it does not name at their defaults; parameters excluded from presets stay as they are. The host
//! bypass is no part of one. The editor applies one as the user's edits; VST3, CLAP and AU hosts list the plugin's in
//! their preset menus. Bytes the plugin keeps beside a preset's values (`Plugin::preset_state`) come back to it after
//! them.

use crate::hashes::{self, Hashes};
use crate::parameter::{self, Parameter};
use crate::parameters;
use crate::plugin::{Plugin, StateKind};

/// One of the plugin's factory presets. Made with `new`, and read with the accessor of each property's name.
#[derive(Debug, Clone, Copy)]
pub struct Preset {
    pub(crate) id: &'static str,
    pub(crate) name: &'static str,
    pub(crate) values: &'static [(&'static str, f64)],
    creator: &'static str,
    description: &'static str,
    tags: &'static [PresetTag],
}

/// What a preset is found by in a host's browser of presets, beside its name: the text is the tag's as the host shows
/// it.
///
/// VST3 hosts, as Cubase, know the names of the instruments, styles and characters
/// [the VST3 SDK lists](https://steinbergmedia.github.io/vst3_doc/vstinterfaces/vstpresetkeys_8h.html)
/// (`MusicalInstrument`, `MusicalStyle`, `MusicalCharacter`), and show others as they are or not at all; so take a tag
/// from those lists where one fits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum PresetTag {
    /// The instrument it sounds as, or is for, as `Piano`, or a group and a member of it, as `Piano|A. Piano`.
    Instrument(&'static str),
    /// The style of music, as `Jazz`, or a style and one of its kinds, as `Electronica/Dance|Techno`.
    Style(&'static str),
    /// How it sounds, as `Bright`, without a bar (`|`).
    Character(&'static str),
}

impl Preset {
    /// A preset whose id is `id`, named `name`, giving each parameter of `values` its plain value, by id.
    pub const fn new(
        id: &'static str,
        name: &'static str,
        values: &'static [(&'static str, f64)],
    ) -> Self {
        Self {
            id,
            name,
            values,
            creator: "",
            description: "",
            tags: &[],
        }
    }

    /// The preset with the name of who made it, which VST3 and CLAP hosts show. One that holds a nul does not build.
    pub const fn with_creator(self, creator: &'static str) -> Self {
        Self { creator, ..self }
    }

    /// The preset with a text on what it is for, which VST3 and CLAP hosts show. One that holds a nul does not build.
    pub const fn with_description(self, description: &'static str) -> Self {
        Self {
            description,
            ..self
        }
    }

    /// The preset with what VST3 and CLAP hosts find it by. A VST3 host is told the first instrument and the first
    /// style of them and every character, a CLAP host each part between the bars of each tag as a feature, in lower
    /// case. A tag that is empty or holds a nul, and a character with a bar, do not build.
    pub const fn with_tags(self, tags: &'static [PresetTag]) -> Self {
        Self { tags, ..self }
    }

    /// The id hosts know the preset by, which never changes, whatever its name: a CLAP host's load key, and what a
    /// session that chose the preset keeps. No two of a plugin's presets share one.
    pub const fn id(&self) -> &'static str {
        self.id
    }

    /// The name hosts and the editor show, which may change between versions, as it is translated or corrected.
    pub const fn name(&self) -> &str {
        self.name
    }

    /// Each parameter's id and plain value.
    pub const fn values(&self) -> &'static [(&'static str, f64)] {
        self.values
    }

    /// Who made the preset; empty where it does not say.
    pub const fn creator(&self) -> &'static str {
        self.creator
    }

    /// What the preset is for; empty where it does not say.
    pub const fn description(&self) -> &'static str {
        self.description
    }

    /// What hosts find the preset by.
    pub const fn tags(&self) -> &'static [PresetTag] {
        self.tags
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

    /// The settings of `text` as `to_text` writes it, `-inf` for −∞; a line that is not `<id> = <number>` is left out.
    /// An id may have a `=` in it: the number is what follows the line's last.
    pub fn from_text(text: &str) -> Self {
        let values = text
            .lines()
            .filter_map(|line| {
                let (id, value) = line.rsplit_once('=')?;
                let value: f64 = value.trim().parse().ok()?;
                (value.is_finite() || value == f64::NEG_INFINITY)
                    .then(|| (id.trim().to_owned(), value))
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
            .position(|factory| factory.id == preset.id && factory.values == preset.values)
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
        log::warn!(
            "the plugin refused the factory preset's state, and the preset was not applied: {error}"
        );
        return false;
    }
    set_values();
    if let Some(bytes) = &bytes
        && let Err(error) = plugin.restore(bytes, StateKind::Preset)
    {
        log::warn!(
            "the factory preset's values were set, but the plugin did not take back its state: {error}"
        );
    }
    true
}

/// Panics if a preset of `presets` names a parameter id none of `parameters` has, as a misspelt one, or one excluded
/// from presets, if a preset's id is empty or holds a nul, or if two presets share an id, which hosts know a preset by,
/// or a name, which the user knows it by, or if what a preset says of itself is no text a host can show.
/// Evaluated as a constant, it stops the plugin's build. `ids` are `Hashes::ids(parameters)`.
pub(crate) const fn check(parameters: &[Parameter], ids: &Hashes, presets: &[Preset]) {
    let (identified_again, named_again) = if presets.len() <= hashes::CAPACITY {
        (
            first_given_again(presets, Key::Id),
            first_given_again(presets, Key::Name),
        )
    } else {
        (
            first_given_again_pairwise(presets, Key::Id),
            first_given_again_pairwise(presets, Key::Name),
        )
    };
    let count = parameters.len();
    let mut preset = 0;
    while preset < presets.len() {
        if !usable_id(presets[preset].id) {
            panic!(
                "a factory preset's id is empty or holds a nul, which ends the text a host reads: give it one of letters and dashes"
            );
        }
        if preset == identified_again {
            panic!(
                "two factory presets share an id, which hosts know a preset by: give one another id"
            );
        }
        if preset == named_again {
            panic!(
                "two factory presets share a name, which the user knows a preset by: give one another name"
            );
        }
        check_described(&presets[preset]);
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
                    None => panic!(
                        "a factory preset names no parameter of the plugin it holds: the ids its values name are the parameters' ids, the host bypass and the parameters excluded from presets not among them"
                    ),
                }
            };
            values = rest;
        }
        preset += 1;
    }
}

/// Panics if the creator or the description of `preset` holds a nul, or a tag of it is empty or holds one, or if a
/// character holds a bar, which VST3 separates characters by.
const fn check_described(preset: &Preset) {
    if has(preset.creator, 0) || has(preset.description, 0) {
        panic!(
            "a factory preset's creator or description holds a nul, which ends the text a host reads"
        );
    }
    let mut tags = preset.tags;
    while let [tag, rest @ ..] = tags {
        let (PresetTag::Instrument(text) | PresetTag::Style(text) | PresetTag::Character(text)) =
            tag;
        if text.is_empty() || has(text, 0) {
            panic!(
                "a factory preset's tag is empty or holds a nul, which ends the text a host reads"
            );
        }
        if matches!(tag, PresetTag::Character(_)) && has(text, b'|') {
            panic!(
                "a factory preset's character holds a bar, which separates one from the next: give each a tag of its own"
            );
        }
        tags = rest;
    }
}

/// Whether `id` can be a preset's: not empty, and without a nul, which ends the text a host reads.
const fn usable_id(id: &str) -> bool {
    !id.is_empty() && !has(id, 0)
}

/// Whether `text` holds the ASCII character `byte`.
pub(crate) const fn has(text: &str, byte: u8) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == byte {
            return true;
        }
        index += 1;
    }
    false
}

/// What a preset is told apart from the others by.
#[derive(Clone, Copy)]
enum Key {
    Id,
    Name,
}

impl Key {
    /// `preset`'s text of this key.
    const fn of(self, preset: &Preset) -> &'static str {
        match self {
            Key::Id => preset.id,
            Key::Name => preset.name,
        }
    }
}

/// The index of the first preset of `presets`, of at most `hashes::CAPACITY`, whose `key` a later one has;
/// `presets.len()` if none's is. Each text is hashed once, and the texts compared only with those of their hash.
const fn first_given_again(presets: &[Preset], key: Key) -> usize {
    let mut keys = Hashes::new();
    let mut index = 0;
    while index < presets.len() {
        keys.add(parameter::numeric_id_of(key.of(&presets[index])));
        index += 1;
    }
    keys.sort();
    let mut first = presets.len();
    let mut at = 0;
    while at < keys.len() {
        // A hash's presets are sorted by their indices: those after `at` of its hash are later.
        let mut later = at + 1;
        while later < keys.len() && keys.hash(later) == keys.hash(at) {
            let (index, other) = (keys.index(at), keys.index(later));
            if same(key.of(&presets[index]), key.of(&presets[other])) {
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

/// What `first_given_again` gives, for any number of presets, each pair of them compared.
const fn first_given_again_pairwise(presets: &[Preset], key: Key) -> usize {
    let mut preset = 0;
    while preset < presets.len() {
        let mut other = preset + 1;
        while other < presets.len() {
            if same(key.of(&presets[preset]), key.of(&presets[other])) {
                return preset;
            }
            other += 1;
        }
        preset += 1;
    }
    presets.len()
}

/// The index of a parameter of `parameters` that presets hold whose id is `id`, as `parameters::index_in` finds it.
const fn held(parameters: &[Parameter], ids: &Hashes, id: &str) -> Option<usize> {
    match parameters::index_in(parameters, ids, id) {
        Some(index) if parameters[index].in_presets => Some(index),
        _ => None,
    }
}

/// Whether `one` and `other` are the same text, as a `const fn` compares them.
pub(crate) const fn same(one: &str, other: &str) -> bool {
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
        let preset = Preset::new("quiet", "Quiet", &[("gain", -12.0)]);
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
        let silent = Settings::from_values([("gain", f64::NEG_INFINITY)]);
        assert_eq!(silent.to_text(), "gain = -inf\n");
        assert_eq!(Settings::from_text(&silent.to_text()), silent);
        let equals = Settings::from_values([("a=b", 1.5), ("c = d", -2.0)]);
        assert_eq!(Settings::from_text(&equals.to_text()), equals);
        assert_eq!(
            Settings::from_text("gain = inf\ngain = NaN\n"),
            Settings::default()
        );
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn a_misspelt_id_fails_the_check() {
        checked(&LIST, &[Preset::new("loud", "Loud", &[("gian", 6.0)])]);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn an_id_that_hashes_as_a_parameter_s_fails_the_check() {
        let list = [Parameter::new("liquid", "Liquid", Range::Toggle, 0.0)];
        checked(&list, &[Preset::new("wet", "Wet", &[("costarring", 1.0)])]);
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn the_id_of_a_parameter_excluded_from_presets_fails_the_check() {
        let list = [LIST[0], LIST[1].excluded_from_presets()];
        checked(
            &list,
            &[Preset::new("inverted", "Inverted", &[("phase", 1.0)])],
        );
    }

    #[test]
    #[should_panic(expected = "share a name")]
    fn a_shared_name_before_an_unknown_id_fails_the_check_for_its_name() {
        checked(
            &LIST,
            &[
                Preset::new("loud", "Loud", &[("gain", 6.0)]),
                Preset::new("wrong", "Wrong", &[("gian", 6.0)]),
                Preset::new("loud-again", "Loud", &[("gain", 3.0)]),
            ],
        );
    }

    #[test]
    #[should_panic(expected = "names no parameter")]
    fn an_unknown_id_before_a_shared_name_fails_the_check_for_its_id() {
        checked(
            &LIST,
            &[
                Preset::new("wrong", "Wrong", &[("gain", 1.0), ("gian", 6.0)]),
                Preset::new("loud", "Loud", &[("gain", 6.0)]),
                Preset::new("loud-again", "Loud", &[("gain", 3.0)]),
            ],
        );
    }

    #[test]
    fn the_first_name_given_again_is_the_same_sorted_as_compared_pairwise() {
        let named = |names: &[&'static str]| -> Vec<Preset> {
            names
                .iter()
                .map(|&name| Preset::new(name, name, &[]))
                .collect()
        };
        let lists = [
            named(&[]),
            named(&["A", "B", "C"]),
            named(&["A", "B", "C", "B", "A"]),
            named(&["costarring", "B", "liquid", "C"]),
            named(&["liquid", "B", "costarring", "B", "liquid"]),
            named(&["zinke", "altarage", "B", "altarage"]),
        ];
        let firsts: Vec<usize> = lists
            .iter()
            .map(|list| first_given_again(list, Key::Name))
            .collect();
        assert_eq!(firsts, [0, 3, 0, 4, 0, 1]);
        let pairwise: Vec<usize> = lists
            .iter()
            .map(|list| first_given_again_pairwise(list, Key::Name))
            .collect();
        assert_eq!(pairwise, firsts);
        let ids = [
            Parameter::new("liquid", "Liquid", Range::Toggle, 0.0),
            Parameter::new("altarage", "Altarage", Range::Toggle, 0.0).excluded_from_presets(),
            Parameter::new("zinke", "Zinke", Range::Toggle, 0.0),
            LIST[0],
        ];
        let sorted = Hashes::ids(&ids);
        assert_eq!(held(&ids, &sorted, "zinke"), Some(2));
        assert_eq!(held(&ids, &sorted, "altarage"), None);
    }

    #[test]
    #[should_panic(expected = "share an id")]
    fn presets_of_one_id_fail_the_check() {
        checked(
            &LIST,
            &[
                Preset::new("loud", "Loud", &[("gain", 6.0)]),
                Preset::new("loud", "Louder", &[("gain", 9.0)]),
            ],
        );
    }

    #[test]
    #[should_panic(expected = "empty or holds a nul")]
    fn a_preset_of_no_id_fails_the_check() {
        checked(&LIST, &[Preset::new("", "Loud", &[("gain", 6.0)])]);
    }

    #[test]
    #[should_panic(expected = "empty or holds a nul")]
    fn a_preset_whose_id_holds_a_nul_fails_the_check() {
        checked(&LIST, &[Preset::new("lo\0ud", "Loud", &[("gain", 6.0)])]);
    }

    #[test]
    fn a_preset_says_what_it_is_given_and_nothing_else() {
        const TAGS: &[PresetTag] = &[
            PresetTag::Style("Jazz"),
            PresetTag::Instrument("Bass|Other"),
        ];
        let bare = Preset::new("quiet", "Quiet", &[]);
        assert_eq!(
            (bare.creator(), bare.description(), bare.tags()),
            ("", "", &[][..])
        );
        let described = bare
            .with_creator("Ann")
            .with_description("For a bass")
            .with_tags(TAGS);
        checked(&LIST, &[described]);
        assert_eq!(
            (
                described.creator(),
                described.description(),
                described.tags()
            ),
            ("Ann", "For a bass", TAGS)
        );
    }

    #[test]
    #[should_panic(expected = "creator or description")]
    fn a_description_with_a_nul_fails_the_check() {
        checked(
            &LIST,
            &[Preset::new("quiet", "Quiet", &[]).with_description("a\0b")],
        );
    }

    #[test]
    #[should_panic(expected = "tag is empty or holds a nul")]
    fn an_empty_tag_fails_the_check() {
        checked(
            &LIST,
            &[Preset::new("quiet", "Quiet", &[]).with_tags(&[PresetTag::Style("")])],
        );
    }

    #[test]
    #[should_panic(expected = "tag is empty or holds a nul")]
    fn a_tag_with_a_nul_fails_the_check() {
        checked(
            &LIST,
            &[Preset::new("quiet", "Quiet", &[]).with_tags(&[PresetTag::Instrument("Ba\0ss")])],
        );
    }

    #[test]
    #[should_panic(expected = "holds a bar")]
    fn a_character_with_a_bar_fails_the_check() {
        checked(
            &LIST,
            &[Preset::new("quiet", "Quiet", &[]).with_tags(&[PresetTag::Character("Dry|Soft")])],
        );
    }

    #[test]
    fn the_first_id_given_again_is_the_same_sorted_as_compared_pairwise() {
        let presets = [
            Preset::new("a", "One", &[]),
            Preset::new("b", "Two", &[]),
            Preset::new("a", "Three", &[]),
        ];
        assert_eq!(first_given_again(&presets, Key::Id), 0);
        assert_eq!(first_given_again_pairwise(&presets, Key::Id), 0);
        assert_eq!(first_given_again(&presets, Key::Name), 3);
    }

    #[test]
    #[should_panic(expected = "share a name")]
    fn presets_of_one_name_fail_the_check() {
        checked(
            &LIST,
            &[
                Preset::new("loud", "Loud", &[("gain", 6.0)]),
                Preset::new("loud-again", "Loud", &[("gain", 3.0)]),
            ],
        );
    }
}
