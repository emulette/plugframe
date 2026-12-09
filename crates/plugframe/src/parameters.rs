//! The values of an instance's parameters, shared by the host's threads: hosts and the editor set them, the audio
//! thread reads them. Each is held normalized, as hosts give it.
//!
//! Hosts see the plugin's parameters followed by the host bypass, which plugframe adds and handles itself.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::errors;
use crate::hashes::{self, Hashes};
use crate::param::{Param, Value};
use crate::parameter::{Parameter, Range};

/// The host bypass: on, the output is the input delayed by the plugin's latency.
pub const BYPASS: Parameter =
    Parameter::new("bypass", "Bypass", Range::Toggle, 0.0).with_short_name("Byp");

/// Panics if two of the parameters `list` describes and the bypass have one numeric id (the same id, or ids whose
/// hashes are the same), which hosts could not tell apart, or if a range cannot map its values: a logarithmic one
/// not above 0, a skewed one's factor not above 0, or a continuous one whose least is not below its most. Evaluated as
/// a constant, it stops the plugin's build.
pub(crate) const fn check(list: &[Parameter]) {
    let shared = if list.len() <= hashes::CAPACITY {
        first_shared(list)
    } else {
        first_shared_pairwise(list)
    };
    let mut index = 0;
    while index < list.len() {
        let range_maps = match list[index].range {
            Range::Linear { min, max } => min < max,
            Range::Logarithmic { min, max } => 0.0 < min && min < max,
            Range::Skewed { min, max, factor } => min < max && factor > 0.0,
            Range::Steps { min, max } => min < max,
            Range::Toggle | Range::Choice(_) => true,
        };
        if !range_maps {
            panic!("{}", errors::PARAMETER_RANGE_UNMAPPED);
        }
        if index == shared {
            panic!("{}", errors::PARAMETER_IDS_SHARED);
        }
        index += 1;
    }
}

/// The index of the first parameter of `list`, of at most `hashes::CAPACITY`, whose numeric id is the bypass's or a
/// later parameter's; `list.len()` if none's is. Each id is hashed once, and the numeric ids sorted.
const fn first_shared(list: &[Parameter]) -> usize {
    let mut ids = Hashes::new();
    let mut index = 0;
    while index < list.len() {
        ids.add(list[index].numeric_id());
        index += 1;
    }
    ids.sort();
    let bypass = BYPASS.numeric_id();
    let mut first = list.len();
    let mut at = 0;
    while at < ids.len() {
        // A numeric id's parameters are sorted by their indices: each but the last has a later one.
        let shared =
            ids.hash(at) == bypass || (at + 1 < ids.len() && ids.hash(at + 1) == ids.hash(at));
        if shared && ids.index(at) < first {
            first = ids.index(at);
        }
        at += 1;
    }
    first
}

/// What `first_shared` gives, for a list of any length, each pair of parameters compared.
const fn first_shared_pairwise(list: &[Parameter]) -> usize {
    let bypass = BYPASS.numeric_id();
    let mut index = 0;
    while index < list.len() {
        let id = list[index].numeric_id();
        if id == bypass {
            return index;
        }
        let mut other = index + 1;
        while other < list.len() {
            if list[other].numeric_id() == id {
                return index;
            }
            other += 1;
        }
        index += 1;
    }
    list.len()
}

/// The values of the parameters `list` describes, then of the bypass.
pub struct Parameters {
    list: &'static [Parameter],
    /// Each parameter's numeric id, by index, so that the audio thread finds a host's change without hashing.
    ids: Box<[u32]>,
    values: Box<[AtomicU64]>,
    /// The groups the parameters are in, each once, in the order of the first parameter in each.
    groups: Box<[&'static str]>,
}

impl Parameters {
    /// Every parameter at its default.
    pub fn new(list: &'static [Parameter]) -> Self {
        let all = || list.iter().chain([&BYPASS]);
        Self {
            list,
            ids: all().map(Parameter::numeric_id).collect(),
            values: all()
                .map(|parameter| AtomicU64::new(parameter.default_normalized().to_bits()))
                .collect(),
            groups: list
                .iter()
                .fold(Vec::new(), |mut groups: Vec<&'static str>, parameter| {
                    if !parameter.group.is_empty() && !groups.contains(&parameter.group) {
                        groups.push(parameter.group);
                    }
                    groups
                })
                .into(),
        }
    }

    /// The values now, held apart, so that what reads them twice reads the same while a host or the editor changes
    /// them. Allocates.
    pub(crate) fn snapshot(&self) -> Self {
        Self {
            list: self.list,
            ids: self.ids.clone(),
            values: self
                .values
                .iter()
                .map(|value| AtomicU64::new(value.load(Ordering::Relaxed)))
                .collect(),
            groups: self.groups.clone(),
        }
    }

    /// Sets every value to `other`'s, a snapshot of the same parameters taking the values now. Allocates nothing.
    pub(crate) fn copy_from(&self, other: &Parameters) {
        debug_assert!(std::ptr::eq(self.list, other.list));
        for (value, other) in self.values.iter().zip(&other.values) {
            value.store(other.load(Ordering::Relaxed), Ordering::Relaxed);
        }
    }

    /// How many parameters hosts see: the plugin's and the bypass.
    pub fn count(&self) -> usize {
        self.values.len()
    }

    /// The parameter at `index` as hosts list them, an index or a `Param`; the bypass after the plugin's.
    pub fn info(&self, index: impl Into<usize>) -> Option<&'static Parameter> {
        let index = index.into();
        match self.list.get(index) {
            Some(parameter) => Some(parameter),
            None if index == self.list.len() => Some(&BYPASS),
            None => None,
        }
    }

    /// Every parameter with its index, the bypass last.
    pub(crate) fn all(&self) -> impl Iterator<Item = (usize, &'static Parameter)> {
        self.list.iter().chain([&BYPASS]).enumerate()
    }

    /// The plugin's parameters that presets hold, with their indices.
    pub(crate) fn in_presets(&self) -> impl Iterator<Item = (usize, &'static Parameter)> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, parameter)| parameter.in_presets)
    }

    /// The index of the parameter whose numeric id is `id`. Allocates nothing.
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.ids.iter().position(|&own| own == id)
    }

    /// The parameter whose numeric id is `id`, with its index. Allocates nothing.
    pub fn by_id(&self, id: u32) -> Option<(usize, &'static Parameter)> {
        let index = self.index_of(id)?;
        Some((index, self.list.get(index).unwrap_or(&BYPASS)))
    }

    /// The index of the parameter whose id is `id`.
    pub fn index_of_id(&self, id: &str) -> Option<usize> {
        (0..self.count()).find(|&index| self.info(index).is_some_and(|p| p.id == id))
    }

    /// The groups the parameters are in, each once, in the order of the first parameter in each.
    pub fn groups(&self) -> &[&'static str] {
        &self.groups
    }

    /// The number of the group the parameter at `index` is in, counting the groups from 1 in the order `groups` gives
    /// them; 0 for a parameter in none, as the bypass, or past the last.
    pub fn group(&self, index: impl Into<usize>) -> u32 {
        self.info(index)
            .and_then(|parameter| {
                self.groups
                    .iter()
                    .position(|&group| group == parameter.group)
            })
            .map_or(0, |position| position as u32 + 1)
    }

    /// The bypass's index.
    pub fn bypass_index(&self) -> usize {
        self.list.len()
    }

    /// The normalized value of the parameter at `index`; 0 past the last.
    pub fn normalized(&self, index: impl Into<usize>) -> f64 {
        self.values
            .get(index.into())
            .map_or(0.0, |value| f64::from_bits(value.load(Ordering::Relaxed)))
    }

    /// The plain value of the parameter at `index`; 0 past the last.
    pub fn plain(&self, index: impl Into<usize>) -> f64 {
        let index = index.into();
        self.info(index)
            .map_or(0.0, |parameter| parameter.plain(self.normalized(index)))
    }

    /// Sets the parameter at `index` to `normalized`, clamped from 0 to 1, a stepped one to its nearest step; whether
    /// that changed its value. Nothing past the last.
    pub fn set_normalized(&self, index: impl Into<usize>, normalized: f64) -> bool {
        let index = index.into();
        let (Some(parameter), Some(value)) = (self.info(index), self.values.get(index)) else {
            return false;
        };
        let normalized = parameter.normalized(parameter.plain(normalized));
        value.swap(normalized.to_bits(), Ordering::Relaxed) != normalized.to_bits()
    }

    /// Sets the parameter at `index` to the plain value `plain`; whether that changed its value.
    pub fn set_plain(&self, index: impl Into<usize>, plain: f64) -> bool {
        let index = index.into();
        match self.info(index) {
            Some(parameter) => self.set_normalized(index, parameter.normalized(plain)),
            None => false,
        }
    }

    /// The value of the parameter `param`.
    pub fn value<T: Value>(&self, param: Param<T>) -> T {
        T::from_plain(self.plain(param))
    }

    /// Sets the parameter `param` to `value`; whether that changed its value.
    pub fn set_value<T: Value>(&self, param: Param<T>, value: T) -> bool {
        self.set_plain(param, value.to_plain())
    }

    /// Whether the host bypasses the plugin.
    pub fn bypassed(&self) -> bool {
        self.normalized(self.bypass_index()) >= 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: [Parameter; 1] = [Parameter::new(
        "mix",
        "Mix",
        Range::Linear {
            min: 0.0,
            max: 100.0,
        },
        50.0,
    )];

    #[test]
    fn the_bypass_follows_the_plugins_parameters() {
        let parameters = Parameters::new(&LIST);
        assert_eq!(parameters.count(), 2);
        assert_eq!(parameters.info(1usize).map(|p| p.id), Some("bypass"));
        assert_eq!(parameters.index_of(BYPASS.numeric_id()), Some(1));
        assert!(!parameters.bypassed());
        assert!(parameters.set_normalized(1usize, 1.0));
        assert!(parameters.bypassed());
    }

    #[test]
    fn groups_are_numbered_from_1_in_the_order_their_first_parameter_comes() {
        const fn grouped(id: &'static str, group: &'static str) -> Parameter {
            Parameter::new(id, id, Range::Toggle, 0.0).with_group(group)
        }
        const GROUPED: [Parameter; 4] = [
            grouped("low", "EQ"),
            Parameter::new("mix", "Mix", Range::Toggle, 0.0),
            grouped("ratio", "Dynamics"),
            grouped("high", "EQ"),
        ];
        let parameters = Parameters::new(&GROUPED);
        assert_eq!(parameters.groups(), ["EQ", "Dynamics"]);
        assert_eq!(
            (0usize..5)
                .map(|index| parameters.group(index))
                .collect::<Vec<_>>(),
            [1, 0, 2, 1, 0],
            "the bypass is in none"
        );
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn an_id_given_twice_fails_the_check() {
        check(&[LIST[0], LIST[0]]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn a_logarithmic_range_from_0_fails_the_check() {
        check(&[Parameter::new(
            "frequency",
            "Frequency",
            Range::Logarithmic {
                min: 0.0,
                max: 20_000.0,
            },
            1_000.0,
        )]);
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn the_bypass_s_id_fails_the_check() {
        check(&[Parameter::new("bypass", "Bypass", Range::Toggle, 0.0)]);
    }

    const fn toggle(id: &'static str) -> Parameter {
        Parameter::new(id, id, Range::Toggle, 0.0)
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn ids_that_hash_the_same_fail_the_check() {
        assert_eq!(
            toggle("costarring").numeric_id(),
            toggle("liquid").numeric_id()
        );
        check(&[toggle("costarring"), LIST[0], toggle("liquid")]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn a_range_that_cannot_map_before_a_shared_id_fails_the_check_for_its_range() {
        let unmapped = Parameter::new("steps", "Steps", Range::Steps { min: 1, max: 1 }, 1.0);
        check(&[toggle("a"), unmapped, toggle("b"), toggle("b")]);
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn a_shared_id_before_a_range_that_cannot_map_fails_the_check_for_its_id() {
        let unmapped = Parameter::new("steps", "Steps", Range::Steps { min: 1, max: 1 }, 1.0);
        check(&[toggle("a"), toggle("b"), unmapped, toggle("a")]);
    }

    #[test]
    fn the_first_shared_id_is_the_same_sorted_as_compared_pairwise() {
        let lists: [&[Parameter]; 6] = [
            &[],
            &[toggle("a"), toggle("b"), toggle("c")],
            &[
                toggle("a"),
                toggle("b"),
                toggle("c"),
                toggle("b"),
                toggle("a"),
            ],
            &[
                toggle("a"),
                toggle("liquid"),
                toggle("b"),
                toggle("costarring"),
            ],
            &[toggle("a"), BYPASS, toggle("b"), toggle("b")],
            &[
                toggle("zinke"),
                toggle("b"),
                toggle("b"),
                toggle("altarage"),
            ],
        ];
        let firsts: Vec<usize> = lists.iter().map(|list| first_shared(list)).collect();
        assert_eq!(firsts, [0, 3, 0, 1, 1, 0]);
        let pairwise: Vec<usize> = lists
            .iter()
            .map(|list| first_shared_pairwise(list))
            .collect();
        assert_eq!(pairwise, firsts);
    }

    #[test]
    fn a_value_set_again_is_no_change() {
        let parameters = Parameters::new(&LIST);
        assert_eq!(parameters.plain(0usize), 50.0);
        assert!(!parameters.set_plain(0usize, 50.0));
        assert!(parameters.set_plain(0usize, 150.0));
        assert_eq!(parameters.plain(0usize), 100.0);
    }
}
