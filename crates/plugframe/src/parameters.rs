//! The values of an instance's parameters, shared by the host's threads: hosts and the editor set them, the audio
//! thread reads them. Each is held normalized, as hosts give it.
//!
//! Hosts see the plugin's parameters followed by the host bypass, which plugframe adds and handles itself.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::hashes::{self, Hashes};
use crate::param::{Param, Value};
use crate::parameter::{self, Automation, Function, Parameter, Range};
use crate::preset::same;

/// The host bypass: on, the output is the input delayed by the plugin's latency.
pub const BYPASS: Parameter =
    Parameter::new("bypass", "Bypass", Range::Toggle, 0.0).with_short_name("Byp");

/// How far from a multiple of its interval, in intervals, a default is taken as on it: well above what two rounded
/// decimals are off, as 0.7 less 0.1 by 0.1, and well below any part of an interval meant.
const DECIMAL_ROUNDING: f64 = 1e-6;

/// Panics if two of the parameters `list` describes and the bypass have one numeric id (the same id, or ids whose
/// hashes are the same), which hosts could not tell apart, or if a range cannot map its values: a logarithmic one not
/// above 0, a skewed one's factor not finite or not above 0, a continuous or stepped one whose least is not below its
/// most, a continuous one or a taper whose least or most is not finite, one of segments not in order, not rising or not
/// ending at 1, or a slotted choice without labels or with more labels than slots; or if a parameter's id is longer
/// than 65,535 bytes, its function does not fit it, two parameters have one function, a read-only one can be automated
/// or modulated, a group's path has an empty step, an interval cannot space its range's values or misses its default,
/// a toggle or a choice is reversed, or its dependents are not other parameters hosts know, each once. Evaluated as a
/// constant, it stops the plugin's build. `ids` are `Hashes::ids(list)`.
pub(crate) const fn check(list: &[Parameter], ids: &Hashes) {
    let shared = if list.len() <= hashes::CAPACITY {
        first_shared(ids)
    } else {
        first_shared_pairwise(list)
    };
    let mut index = 0;
    while index < list.len() {
        let range_maps = match list[index].range {
            // An infinite end or factor makes the values not numbers, as an infinite span times 0 is.
            Range::Linear { min, max } => min.is_finite() && max.is_finite() && min < max,
            Range::Logarithmic { min, max } => {
                0.0 < min && min.is_finite() && max.is_finite() && min < max
            }
            Range::Skewed { min, max, factor } => {
                min.is_finite()
                    && max.is_finite()
                    && min < max
                    && factor.is_finite()
                    && factor > 0.0
            }
            Range::Steps { min, max } => min < max,
            Range::Toggle | Range::Choice(_) => true,
            Range::SlottedChoice { labels, slots } => {
                !labels.is_empty() && labels.len() <= slots as usize
            }
            Range::Tapered(taper) => taper.maps(),
        };
        if !range_maps {
            panic!(
                "a parameter's range cannot map its values: a logarithmic one must be above 0, a skewed one's factor finite and above 0, a continuous one's and a taper's least and most finite and its segments in order, rising and ending at 1, a slotted choice's choices at least one and no more than its slots, and every least below its most"
            );
        }
        if index == shared {
            panic!(
                "two parameters, the host bypass among them, share a numeric id: their ids are the same, or hash the same; give one another id"
            );
        }
        if !is_path(list[index].group) {
            panic!(
                "a parameter's group is a path with an empty step: name each step between the slashes, with none before the first or after the last"
            );
        }
        // A saved state gives each id's length in 16 bits.
        if list[index].id.len() > u16::MAX as usize {
            panic!("a parameter's id is longer than a saved state holds one, 65,535 bytes");
        }
        if let Some(function) = list[index].function {
            check_function(list, index, function);
        }
        // A latency the host is told of anew at each modulation would restart a CLAP plugin as often.
        if list[index].modulatable && matches!(list[index].automation, Automation::ChangesLatency) {
            panic!(
                "a parameter that changes the latency is modulatable: a CLAP host would restart the plugin at each modulation; leave with_modulation off it"
            );
        }
        if list[index].read_only
            && (list[index].modulatable
                || !matches!(list[index].automation, Automation::NotAutomatable))
        {
            panic!(
                "a read-only parameter is automatable, modulatable or changes the latency, which no host sets: leave with_automation and with_modulation off it"
            );
        }
        if list[index].hidden
            && (list[index].modulatable
                || list[index].read_only
                || list[index].function.is_some()
                || !matches!(list[index].automation, Automation::NotAutomatable))
        {
            panic!(
                "a hidden parameter is automatable, modulatable, read-only, changes the latency or has a function, which are for hosts to use: leave with_automation, with_modulation, read_only and with_function off it"
            );
        }
        if list[index].wrapping && !wraps(&list[index].range) {
            panic!(
                "a wrapping parameter's most value lies next to no least: give it a continuous range, steps, or a taper without negative infinity and a top label"
            );
        }
        if let Some(interval) = list[index].interval
            && !spaces(&list[index].range, interval)
        {
            panic!(
                "a parameter's interval cannot space its values: give a continuous range or a taper one that is finite, above 0 and at most as wide as the range"
            );
        }
        if let Some(interval) = list[index].interval
            && !is_spaced(&list[index].range, interval, list[index].default)
        {
            panic!(
                "a parameter's default falls on no multiple of its interval from the least value, so no host could set it again: take one that does"
            );
        }
        if list[index].reversed
            && matches!(
                list[index].range,
                Range::Toggle | Range::Choice(_) | Range::SlottedChoice { .. }
            )
        {
            panic!(
                "a reversed parameter is a toggle or a choice, whose values have no direction: leave reversed off it, or list the choices the other way around"
            );
        }
        if let Some(dependents) = list[index].dependents {
            check_dependents(list, ids, index, dependents);
        }
        index += 1;
    }
}

/// Panics if `dependents`, of the parameter at `index` of `list`, are none, or name no parameter, a hidden one, the one at
/// `index` or one twice. `ids` are `Hashes::ids(list)`.
const fn check_dependents(list: &[Parameter], ids: &Hashes, index: usize, dependents: &[&str]) {
    if dependents.is_empty() {
        panic!(
            "a parameter's list of dependents is empty: name those that change as it does, or leave with_dependents off it"
        );
    }
    let mut at = 0;
    while at < dependents.len() {
        match index_in(list, ids, dependents[at]) {
            Some(found) if found != index && !list[found].hidden => {}
            _ => panic!(
                "a parameter's dependent is none of the plugin's other parameters that hosts know: name them by their ids, not the parameter itself, the host bypass or a hidden one"
            ),
        }
        if is_listed(dependents, at) {
            panic!("a parameter lists a dependent twice: name each once");
        }
        at += 1;
    }
}

/// Panics if `overview`, a plugin's `OVERVIEW`, names no parameter of `list`, a hidden or a read-only one, or one
/// twice. Evaluated as a constant, it stops the plugin's build. `ids` are `Hashes::ids(list)`.
pub(crate) const fn check_overview(list: &[Parameter], ids: &Hashes, overview: &[&str]) {
    let mut at = 0;
    while at < overview.len() {
        match index_in(list, ids, overview[at]) {
            Some(found) if !list[found].hidden && !list[found].read_only => {}
            _ => panic!(
                "OVERVIEW names no parameter of the plugin's that hosts set: name them by their ids, not the host bypass or a hidden or read-only one"
            ),
        }
        if is_listed(overview, at) {
            panic!("OVERVIEW names a parameter twice: name each once");
        }
        at += 1;
    }
}

/// Whether the id at `at` of `ids` is in the list before it too.
const fn is_listed(ids: &[&str], at: usize) -> bool {
    let mut other = 0;
    while other < at {
        if same(ids[other], ids[at]) {
            return true;
        }
        other += 1;
    }
    false
}

/// The index of the parameter of `list` whose id is `id`, found by its hash among `ids`, `Hashes::ids(list)`, or each
/// parameter compared with it where they are more than those hold; `None` if no parameter's is.
pub(crate) const fn index_in(list: &[Parameter], ids: &Hashes, id: &str) -> Option<usize> {
    if list.len() > hashes::CAPACITY {
        return index_scanning(list, id);
    }
    let hash = parameter::numeric_id_of(id);
    let mut at = ids.first(hash);
    while at < ids.len() && ids.hash(at) == hash {
        let index = ids.index(at);
        if same(list[index].id, id) {
            return Some(index);
        }
        at += 1;
    }
    None
}

/// What `index_in` gives, each parameter compared with `id`.
const fn index_scanning(list: &[Parameter], id: &str) -> Option<usize> {
    let mut index = 0;
    while index < list.len() {
        if same(list[index].id, id) {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Whether `group` is empty, for no group, or each of its steps, apart by `/`, is named.
const fn is_path(group: &str) -> bool {
    let bytes = group.as_bytes();
    let mut named = bytes.is_empty();
    let mut index = 0;
    while index < bytes.len() {
        let slash = bytes[index] == b'/';
        if slash && !named {
            return false;
        }
        named = !slash;
        index += 1;
    }
    named
}

/// The least and the most of a continuous `range`; `None` for another.
const fn continuous(range: &Range) -> Option<(f64, f64)> {
    match range {
        Range::Linear { min, max }
        | Range::Logarithmic { min, max }
        | Range::Skewed { min, max, .. } => Some((*min, *max)),
        Range::Tapered(taper) => Some((taper.min(), taper.max())),
        Range::Steps { .. } | Range::Toggle | Range::Choice(_) | Range::SlottedChoice { .. } => {
            None
        }
    }
}

/// Whether `plain`, in `range` or a taper's −∞, is the most value or falls on a multiple of `interval` from the least,
/// but for the rounding of decimals.
const fn is_spaced(range: &Range, interval: f64, plain: f64) -> bool {
    let Some((min, max)) = continuous(range) else {
        return false;
    };
    let multiple = (plain - min) / interval;
    plain <= min || plain >= max || (multiple - multiple.round()).abs() < DECIMAL_ROUNDING
}

/// Whether the values of `range` can fall on multiples of `interval`.
const fn spaces(range: &Range, interval: f64) -> bool {
    let Some((min, max)) = continuous(range) else {
        return false;
    };
    // The count of intervals is finite for all but one so small that no value could tell it.
    interval > 0.0 && interval <= max - min && ((max - min) / interval).is_finite()
}

/// Whether a most value of `range` can lie next to its least: a range of values, each as far from the next.
const fn wraps(range: &Range) -> bool {
    match range {
        Range::Linear { .. }
        | Range::Logarithmic { .. }
        | Range::Skewed { .. }
        | Range::Steps { .. } => true,
        Range::Tapered(taper) => !taper.has_negative_infinity() && taper.top_label().is_none(),
        Range::Toggle | Range::Choice(_) | Range::SlottedChoice { .. } => false,
    }
}

/// The most plain value of `range`.
const fn most(range: &Range) -> f64 {
    match range {
        Range::Linear { max, .. } | Range::Logarithmic { max, .. } | Range::Skewed { max, .. } => {
            *max
        }
        Range::Steps { max, .. } => *max as f64,
        Range::Toggle => 1.0,
        Range::Choice(labels) => labels.len().saturating_sub(1) as f64,
        Range::SlottedChoice { slots, .. } => slots.saturating_sub(1) as f64,
        Range::Tapered(taper) => taper.max(),
    }
}

/// Panics if `function`, the function of the parameter at `index` of `list`, does not fit it, or a later parameter has
/// it too.
const fn check_function(list: &[Parameter], index: usize, function: Function) {
    let parameter = &list[index];
    match function {
        Function::LowLatencyMode => {
            if !(matches!(parameter.range, Range::Toggle)
                && matches!(parameter.automation, Automation::ChangesLatency))
            {
                panic!(
                    "a parameter with the function LowLatencyMode is a toggle that changes the latency: give it Range::Toggle and Automation::ChangesLatency"
                );
            }
        }
        Function::GainReduction => {
            if !parameter.read_only || most(&parameter.range) > 0.0 {
                panic!(
                    "a parameter with the function GainReduction is a read-only gain in decibels, at most 0: give it read_only and a range that ends at 0 or below"
                );
            }
        }
        Function::Randomize => {
            if parameter.read_only || !matches!(parameter.range, Range::Toggle) {
                panic!(
                    "a parameter with the function Randomize is a toggle that a host turns on: give it Range::Toggle and leave read_only off it"
                );
            }
        }
        Function::EqualizerBypass | Function::DynamicsBypass => {
            if !(matches!(parameter.range, Range::Toggle)
                && matches!(parameter.automation, Automation::Automatable))
                || parameter.read_only
            {
                panic!(
                    "a parameter with the function EqualizerBypass or DynamicsBypass is a switch that a control surface turns: give it Range::Toggle, and leave Automation and read_only off it"
                );
            }
        }
        Function::DryWetMix | Function::PannerX | Function::PannerY | Function::PannerZ => {
            if parameter.read_only {
                panic!(
                    "a read-only parameter has the function of a control that a host sets: leave read_only off it"
                );
            }
        }
    }
    let mut other = index + 1;
    while other < list.len() {
        // `==` is not for constants.
        let shared = match list[other].function {
            Some(others) => others as u8 == function as u8,
            None => false,
        };
        if shared {
            panic!(
                "two parameters have one function, which a host finds one parameter by: give it to one"
            );
        }
        other += 1;
    }
}

/// The index of the first parameter of those whose numeric ids `ids` holds, sorted, whose numeric id is the bypass's or
/// a later parameter's; their count if none's is.
const fn first_shared(ids: &Hashes) -> usize {
    let bypass = BYPASS.numeric_id();
    let mut first = ids.len();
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
    /// Each parameter's numeric id with its index, sorted, so that the audio thread finds a host's change without
    /// hashing, in a time that grows with the logarithm of the parameters' count.
    ids: Box<[(u32, usize)]>,
    values: Box<[AtomicU64]>,
    /// The bypass stays off, whatever sets it (`refuse_bypass`).
    refuses_bypass: AtomicBool,
    /// How many states the instance took back, so that the audio thread ends the parameters' modulation after one.
    taken_back: Arc<AtomicU32>,
    /// The groups the parameters are in, each once, in the order of the first parameter in each.
    groups: Box<[&'static str]>,
}

impl Parameters {
    /// Every parameter at its default.
    pub fn new(list: &'static [Parameter]) -> Self {
        let all = || list.iter().chain([&BYPASS]);
        let mut ids: Box<[(u32, usize)]> = all()
            .enumerate()
            .map(|(index, parameter)| (parameter.numeric_id(), index))
            .collect();
        ids.sort_unstable();
        Self {
            list,
            ids,
            values: all()
                .map(|parameter| AtomicU64::new(parameter.default_normalized().to_bits()))
                .collect(),
            refuses_bypass: AtomicBool::new(false),
            taken_back: Arc::default(),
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
    #[doc(hidden)]
    pub fn snapshot(&self) -> Self {
        Self {
            list: self.list,
            ids: self.ids.clone(),
            values: self
                .values
                .iter()
                .map(|value| AtomicU64::new(value.load(Ordering::Relaxed)))
                .collect(),
            refuses_bypass: AtomicBool::new(self.refuses_bypass.load(Ordering::Relaxed)),
            // A processor holds a snapshot, but needs to know of a restore even before it takes its next values.
            taken_back: Arc::clone(&self.taken_back),
            groups: self.groups.clone(),
        }
    }

    /// Notes that the instance took a state back, its values now the state's.
    pub(crate) fn note_taken_back(&self) {
        self.taken_back.fetch_add(1, Ordering::Relaxed);
    }

    /// How many states the instance took back (`note_taken_back`), wrapping.
    pub(crate) fn taken_back(&self) -> u32 {
        self.taken_back.load(Ordering::Relaxed)
    }

    /// Sets every value to `other`'s, a snapshot of the same parameters taking the values now. Allocates nothing.
    #[doc(hidden)]
    pub fn copy_from(&self, other: &Parameters) {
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
    pub fn info(&self, index: impl Into<usize>) -> Option<&Parameter> {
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

    /// The index of the parameter whose numeric id is `id`, the first if more than one's is. Allocates nothing.
    pub fn index_of(&self, id: u32) -> Option<usize> {
        self.of_numeric_id(id).next()
    }

    /// The indices of the parameters whose numeric id is `id`, in order.
    fn of_numeric_id(&self, id: u32) -> impl Iterator<Item = usize> {
        let first = self.ids.partition_point(|&(own, _)| own < id);
        self.ids[first..]
            .iter()
            .take_while(move |&&(own, _)| own == id)
            .map(|&(_, index)| index)
    }

    /// The parameter whose numeric id is `id`, with its index. Allocates nothing.
    pub fn by_id(&self, id: u32) -> Option<(usize, &Parameter)> {
        let index = self.index_of(id)?;
        Some((index, self.list.get(index).unwrap_or(&BYPASS)))
    }

    /// The index of the parameter whose id is `id`, the first if more than one's is.
    pub fn index_of_id(&self, id: &str) -> Option<usize> {
        self.of_id(id).next()
    }

    /// The indices of the parameters whose id is `id`, in order.
    fn of_id<'a>(&'a self, id: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.of_numeric_id(parameter::numeric_id_of(id))
            .filter(move |&index| self.info(index).is_some_and(|parameter| parameter.id == id))
    }

    /// The plain value `values` gives each parameter, by index: the first of its id, as `Preset::value` takes it, or
    /// none. Each value is found in a time that grows with the logarithm of the parameters' count. Allocates.
    pub(crate) fn values_by_index<S: AsRef<str>>(&self, values: &[(S, f64)]) -> Vec<Option<f64>> {
        let mut by_index = vec![None; self.count()];
        // The last first, so that the first of an id given twice is the one kept.
        for (id, value) in values.iter().rev() {
            for index in self.of_id(id.as_ref()) {
                by_index[index] = Some(*value);
            }
        }
        by_index
    }

    /// The groups the parameters are in, each once, in the order of the first parameter in each: the whole path of one
    /// within another (`Parameter::with_group`), whose steps no parameter is directly in are not among them.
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
    /// that changed its value. Nothing past the last, nor for a read-only one (`Parameter::read_only`), which the
    /// processor alone sets. A bypass the instance refuses (`refuse_bypass`) stays off.
    pub fn set_normalized(&self, index: impl Into<usize>, normalized: f64) -> bool {
        let index = index.into();
        let (Some(parameter), Some(value)) = (self.info(index), self.values.get(index)) else {
            return false;
        };
        // The one way in of hosts, the editor, the plugin's edits, presets and states.
        if parameter.read_only {
            return false;
        }
        let normalized =
            if index == self.bypass_index() && self.refuses_bypass.load(Ordering::Relaxed) {
                0.0
            } else {
                parameter.normalized(parameter.plain(normalized))
            };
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

    /// Sets the read-only parameter at `index` to the plain value `plain`, for its hosts and the editor to read;
    /// nothing for another. Allocates nothing.
    pub(crate) fn show(&self, index: usize, plain: f64) {
        if let (Some(parameter), Some(value)) = (self.info(index), self.values.get(index))
            && parameter.read_only
        {
            let mut normalized = parameter.normalized(plain);
            if parameter.interval().is_some() {
                // The host compares normalized values, so everything on one interval must have the same one.
                normalized = parameter.normalized(parameter.plain(normalized));
            }
            value.store(normalized.to_bits(), Ordering::Relaxed);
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

    /// Turns the bypass off and has it stay off, whatever sets it from now: the host, a state or the editor. For a
    /// format whose host bypasses no plugin of the buses set up; called before processing is.
    #[doc(hidden)]
    pub fn refuse_bypass(&self) {
        self.refuses_bypass.store(true, Ordering::Relaxed);
        self.set_normalized(self.bypass_index(), 0.0);
    }

    /// The parameters' values as they are now, as a parameter's text reads them (`Parameter::text_in`).
    pub fn values(&self) -> Values<'_> {
        Values {
            parameters: Some(self),
        }
    }
}

/// The plugin's parameter values as a parameter's text and parse read them (`Parameter::with_text_of`): borrowed, as
/// they are when the host asks, or each at its default where no values are given (`Parameter::text`).
#[derive(Clone, Copy)]
pub struct Values<'a> {
    parameters: Option<&'a Parameters>,
}

impl std::fmt::Debug for Values<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Values")
            .field("defaults", &self.parameters.is_none())
            .finish_non_exhaustive()
    }
}

impl Values<'_> {
    /// Each parameter at its default.
    pub(crate) const DEFAULTS: Values<'static> = Values { parameters: None };

    /// The value of the parameter `param`: its value now, or its default.
    pub fn value<T: Value>(&self, param: Param<T>) -> T {
        match self.parameters {
            Some(parameters) => parameters.value(param),
            None => T::from_plain(param.default_plain()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::{Segment, Taper};

    fn checked(list: &[Parameter]) {
        check(list, &Hashes::ids(list));
    }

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

    const LOW_LATENCY: Parameter = Parameter::new("low_latency", "Low Latency", Range::Toggle, 0.0)
        .with_automation(Automation::ChangesLatency)
        .with_function(Function::LowLatencyMode);

    #[test]
    fn a_low_latency_switch_passes_the_check() {
        checked(&[LIST[0], LOW_LATENCY]);
    }

    #[test]
    #[should_panic(expected = "LowLatencyMode is a toggle that changes the latency")]
    fn a_low_latency_mode_that_does_not_change_the_latency_fails_the_check() {
        checked(&[LOW_LATENCY.with_automation(Automation::Automatable)]);
    }

    #[test]
    #[should_panic(expected = "LowLatencyMode is a toggle that changes the latency")]
    fn a_low_latency_mode_of_more_than_two_values_fails_the_check() {
        checked(&[Parameter::new(
            "mode",
            "Mode",
            Range::Choice(&["Off", "Low", "Lowest"]),
            0.0,
        )
        .with_automation(Automation::ChangesLatency)
        .with_function(Function::LowLatencyMode)]);
    }

    #[test]
    #[should_panic(expected = "a parameter that changes the latency is modulatable")]
    fn a_modulatable_parameter_that_changes_the_latency_fails_the_check() {
        checked(
            &[Parameter::new("lookahead", "Lookahead", Range::Toggle, 0.0)
                .with_automation(Automation::ChangesLatency)
                .with_modulation()],
        );
    }

    const REDUCTION: Parameter = Parameter::new(
        "reduction",
        "Reduction",
        Range::Linear {
            min: -60.0,
            max: 0.0,
        },
        0.0,
    )
    .with_unit("dB")
    .read_only()
    .with_function(Function::GainReduction);

    /// Whether a plugin of `parameter` alone fails to build.
    fn refused(parameter: Parameter) -> bool {
        std::panic::catch_unwind(|| checked(&[parameter])).is_err()
    }

    #[test]
    fn a_read_only_parameter_a_host_could_set_fails_the_check() {
        checked(&[REDUCTION, LOW_LATENCY]);
        for parameter in [
            REDUCTION.with_automation(Automation::Automatable),
            REDUCTION.with_automation(Automation::ChangesLatency),
            LIST[0]
                .with_automation(Automation::ChangesLatency)
                .read_only(),
            REDUCTION.with_modulation(),
        ] {
            assert!(refused(parameter), "{parameter:?}");
        }
    }

    #[test]
    fn a_hidden_parameter_a_host_could_use_fails_the_check() {
        const OWN: Parameter = LIST[0].hidden();
        checked(&[OWN, LOW_LATENCY]);
        for parameter in [
            OWN.with_automation(Automation::Automatable),
            LIST[0].with_automation(Automation::ChangesLatency).hidden(),
            OWN.with_modulation(),
            OWN.read_only(),
            LOW_LATENCY.hidden(),
        ] {
            assert!(refused(parameter), "{parameter:?}");
        }
    }

    #[test]
    fn dependents_that_are_not_other_parameters_hosts_know_fail_the_check() {
        let of = |ids| {
            [
                toggle("macro").with_dependents(ids),
                toggle("one"),
                toggle("two"),
                toggle("own").hidden(),
            ]
        };
        checked(&of(&["two", "one"]));
        for ids in [
            &[][..],
            &["three"],
            &["macro"],
            &["own"],
            &["one", "two", "one"],
        ] {
            assert!(
                std::panic::catch_unwind(|| checked(&of(ids))).is_err(),
                "{ids:?}"
            );
        }
    }

    #[test]
    fn an_overview_of_what_hosts_do_not_set_fails_the_check() {
        let list = [
            toggle("one"),
            toggle("two"),
            toggle("own").hidden(),
            REDUCTION,
        ];
        let check = |overview: &[&str]| {
            std::panic::catch_unwind(|| check_overview(&list, &Hashes::ids(&list), overview))
        };
        assert!(check(&[]).is_ok() && check(&["two", "one"]).is_ok());
        for overview in [&["three"][..], &["own"], &[REDUCTION.id()], &["one", "one"]] {
            assert!(check(overview).is_err(), "{overview:?}");
        }
    }

    #[test]
    fn a_wrapping_parameter_without_a_least_next_to_its_most_fails_the_check() {
        const LEVEL: Taper = Taper::from_segments(&[Segment::linear(1.0, -60.0, 0.0)]);
        let of = |range| Parameter::new("angle", "Angle", range, 0.0).wrapping();
        checked(&[of(Range::Steps { min: 0, max: 11 })]);
        checked(&[of(Range::Tapered(LEVEL))]);
        for range in [
            Range::Toggle,
            Range::Choice(&["A", "B"]),
            Range::SlottedChoice {
                labels: &["A", "B"],
                slots: 4,
            },
            Range::Tapered(LEVEL.with_negative_infinity()),
            Range::Tapered(LEVEL.with_top_label("Auto")),
        ] {
            assert!(refused(of(range)), "{range:?}");
        }
    }

    #[test]
    fn an_interval_that_spaces_no_values_or_misses_the_default_fails_the_check() {
        let of = |min, max, default, interval| {
            let range = Range::Linear { min, max };
            Parameter::new("p", "P", range, default).with_interval(interval)
        };
        checked(&[of(0.0, 100.0, 0.0, 100.0)]);
        checked(&[of(0.1, 3.6, 0.7, 0.1)]);
        checked(&[of(0.0, 9.0, 9.0, 2.0)]);
        assert!(refused(of(0.0, 9.0, 1.0, 2.0)));
        for interval in [0.0, -1.0, 100.5, f64::NAN, f64::INFINITY, 1e-310] {
            assert!(refused(of(0.0, 100.0, 0.0, interval)), "{interval}");
        }
        for range in [
            Range::Toggle,
            Range::Steps { min: 0, max: 10 },
            Range::Choice(&["A", "B"]),
        ] {
            assert!(refused(
                Parameter::new("p", "P", range, 0.0).with_interval(1.0)
            ));
        }
    }

    #[test]
    fn a_group_with_an_empty_step_fails_the_check() {
        for group in ["", "EQ", "EQ/Low", "EQ/Low/Shelf"] {
            checked(&[LIST[0].with_group(group)]);
        }
        for group in ["/", "/EQ", "EQ/", "EQ//Low"] {
            assert!(refused(LIST[0].with_group(group)), "{group}");
        }
    }

    #[test]
    fn a_reversed_toggle_or_choice_fails_the_check() {
        let of = |range| Parameter::new("p", "P", range, 0.0).reversed();
        checked(&[of(Range::Steps { min: 0, max: 10 })]);
        for range in [
            Range::Toggle,
            Range::Choice(&["A", "B"]),
            Range::SlottedChoice {
                labels: &["A", "B"],
                slots: 4,
            },
        ] {
            assert!(refused(of(range)), "{range:?}");
        }
    }

    #[test]
    fn a_gain_reduction_a_host_could_set_or_above_0_fails_the_check() {
        assert!(refused(LIST[0].with_function(Function::GainReduction)));
        assert!(refused(
            LIST[0].read_only().with_function(Function::GainReduction)
        ));
    }

    #[test]
    fn a_function_of_a_host_s_control_on_a_parameter_it_cannot_set_fails_the_check() {
        const RANDOMIZE: Parameter = Parameter::new("randomize", "Randomize", Range::Toggle, 0.0)
            .with_function(Function::Randomize);
        checked(&[RANDOMIZE, LIST[0].with_function(Function::DryWetMix)]);
        assert!(refused(RANDOMIZE.read_only()));
        assert!(refused(LIST[0].with_function(Function::Randomize)));
        for function in [
            Function::DryWetMix,
            Function::PannerX,
            Function::PannerY,
            Function::PannerZ,
        ] {
            assert!(
                refused(LIST[0].with_function(function).read_only()),
                "{function:?}"
            );
        }
    }

    #[test]
    fn a_section_s_bypass_that_is_no_automatable_toggle_fails_the_check() {
        const SWITCH: Parameter = Parameter::new("eq_out", "EQ Out", Range::Toggle, 0.0);
        const EQUALIZER: Parameter = SWITCH.with_function(Function::EqualizerBypass);
        let dynamics = Parameter::new("dyn_out", "Dynamics Out", Range::Toggle, 0.0)
            .with_function(Function::DynamicsBypass);
        checked(&[EQUALIZER, dynamics]);
        for function in [Function::EqualizerBypass, Function::DynamicsBypass] {
            let switch = SWITCH.with_function(function);
            assert!(refused(LIST[0].with_function(function)), "{function:?}");
            assert!(refused(switch.read_only()), "{function:?}");
            for automation in [Automation::NotAutomatable, Automation::ChangesLatency] {
                assert!(refused(switch.with_automation(automation)), "{function:?}");
            }
        }
    }

    #[test]
    fn a_read_only_parameter_takes_what_the_processor_shows_alone() {
        const SHOWN: [Parameter; 2] = [REDUCTION, LIST[0]];
        let parameters = Parameters::new(&SHOWN);
        assert!(!parameters.set_normalized(0usize, 0.5));
        assert!(!parameters.set_plain(0usize, -30.0));
        assert_eq!(parameters.plain(0usize), 0.0);
        parameters.show(0, -30.0);
        assert_eq!(parameters.plain(0usize), -30.0);
        parameters.show(1, 10.0);
        assert_eq!(parameters.plain(1usize), 50.0, "a host's");
    }

    #[test]
    #[should_panic(expected = "two parameters have one function")]
    fn a_function_given_twice_fails_the_check() {
        checked(&[
            LOW_LATENCY,
            Parameter::new("other", "Other", Range::Toggle, 0.0)
                .with_automation(Automation::ChangesLatency)
                .with_function(Function::LowLatencyMode),
        ]);
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn an_id_given_twice_fails_the_check() {
        checked(&[LIST[0], LIST[0]]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn a_logarithmic_range_from_0_fails_the_check() {
        checked(&[Parameter::new(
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
    #[should_panic(expected = "cannot map")]
    fn a_linear_range_to_infinity_fails_the_check() {
        checked(&[Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: 0.0,
                max: f64::INFINITY,
            },
            0.0,
        )]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn steps_of_one_value_fail_the_check() {
        checked(&[Parameter::new(
            "steps",
            "Steps",
            Range::Steps { min: 1, max: 1 },
            1.0,
        )]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn an_infinite_skew_fails_the_check() {
        checked(&[Parameter::new(
            "time",
            "Time",
            Range::Skewed {
                min: 0.0,
                max: 1.0,
                factor: f64::INFINITY,
            },
            0.0,
        )]);
    }

    #[test]
    #[should_panic(expected = "longer than a saved state holds")]
    fn an_id_longer_than_a_state_holds_fails_the_check() {
        let id: &'static str = String::leak("i".repeat(usize::from(u16::MAX) + 1));
        checked(&[Parameter::new(id, "Long", Range::Toggle, 0.0)]);
    }

    #[test]
    #[should_panic(expected = "share a numeric id")]
    fn the_bypass_s_id_fails_the_check() {
        checked(&[Parameter::new("bypass", "Bypass", Range::Toggle, 0.0)]);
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
        checked(&[toggle("costarring"), LIST[0], toggle("liquid")]);
    }

    #[test]
    fn a_slotted_choice_of_no_more_choices_than_slots_passes_the_check() {
        let slotted = |labels, slots| {
            Parameter::new(
                "shape",
                "Shape",
                Range::SlottedChoice { labels, slots },
                0.0,
            )
        };
        checked(&[slotted(&["Bell", "Shelf"], 2)]);
        checked(&[slotted(&["Bell", "Shelf"], 24)]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn a_slotted_choice_of_more_choices_than_slots_fails_the_check() {
        let slotted = Parameter::new(
            "shape",
            "Shape",
            Range::SlottedChoice {
                labels: &["Bell", "Shelf", "Notch"],
                slots: 2,
            },
            0.0,
        );
        checked(&[slotted]);
    }

    #[test]
    #[should_panic(expected = "cannot map")]
    fn a_slotted_choice_of_no_choice_fails_the_check() {
        let slotted = Parameter::new(
            "shape",
            "Shape",
            Range::SlottedChoice {
                labels: &[],
                slots: 4,
            },
            0.0,
        );
        checked(&[slotted]);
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
        let firsts: Vec<usize> = lists
            .iter()
            .map(|list| first_shared(&Hashes::ids(list)))
            .collect();
        assert_eq!(firsts, [0, 3, 0, 1, 1, 0]);
        let pairwise: Vec<usize> = lists
            .iter()
            .map(|list| first_shared_pairwise(list))
            .collect();
        assert_eq!(pairwise, firsts);
    }

    #[test]
    fn an_id_is_found_the_same_by_its_hash_as_compared_with_each() {
        let list = [toggle("liquid"), toggle("altarage"), toggle("zinke")];
        let sorted = Hashes::ids(&list);
        for id in ["liquid", "costarring", "altarage", "zinke", "gain"] {
            assert_eq!(
                index_in(&list, &sorted, id),
                index_scanning(&list, id),
                "{id}"
            );
        }
        assert_eq!(index_in(&list, &sorted, "zinke"), Some(2));
        assert_eq!(index_in(&list, &sorted, "costarring"), None);
    }

    #[test]
    fn parameters_are_found_by_id_and_values_by_index_as_their_first_of_each_id() {
        const LISTED: [Parameter; 5] = [
            toggle("zinke"),
            toggle("b"),
            toggle("altarage"),
            toggle("b"),
            toggle("a"),
        ];
        let parameters = Parameters::new(&LISTED);
        assert_eq!(parameters.index_of(toggle("b").numeric_id()), Some(1));
        assert_eq!(
            parameters.index_of(toggle("altarage").numeric_id()),
            Some(0)
        );
        assert_eq!(parameters.index_of(BYPASS.numeric_id()), Some(5));
        assert_eq!(parameters.index_of(toggle("c").numeric_id()), None);
        assert_eq!(parameters.index_of_id("altarage"), Some(2));
        assert_eq!(parameters.index_of_id("b"), Some(1));
        assert_eq!(parameters.index_of_id("bypass"), Some(5));
        assert_eq!(parameters.index_of_id("c"), None);
        let values = [
            ("a", 1.0),
            ("b", 2.0),
            ("liquid", 3.0),
            ("a", 4.0),
            ("altarage", 5.0),
        ];
        assert_eq!(
            parameters.values_by_index(&values),
            [None, Some(2.0), Some(5.0), Some(2.0), Some(1.0), None]
        );
    }

    #[test]
    fn a_value_set_again_is_no_change() {
        let parameters = Parameters::new(&LIST);
        assert_eq!(parameters.plain(0usize), 50.0);
        assert!(!parameters.set_plain(0usize, 50.0));
        assert!(parameters.set_plain(0usize, 150.0));
        assert_eq!(parameters.plain(0usize), 100.0);
    }

    #[test]
    fn tapers_that_map_their_values_pass_the_check() {
        const SEGMENTS: [Segment; 2] = [
            Segment::linear(0.5, 0.0, 1.0),
            Segment::linear(1.0, 2.0, 2.0),
        ];
        checked(&[Parameter::new(
            "a",
            "A",
            Range::Tapered(Taper::from_segments(&SEGMENTS)),
            0.0,
        )]);
        let functions = Taper::new(0.0, 1.0, |n| n, |p| p).with_negative_infinity();
        checked(&[Parameter::new("b", "B", Range::Tapered(functions), 0.0)]);
    }

    #[test]
    fn tapers_that_cannot_map_their_values_fail_the_check() {
        use crate::parameter::{Segment, Taper};
        let unchecked = |taper: Taper| {
            std::panic::catch_unwind(|| {
                checked(&[Parameter::new("t", "T", Range::Tapered(taper), 0.0)])
            })
            .is_err()
        };
        const SHORT: [Segment; 1] = [Segment::linear(0.9, 0.0, 1.0)];
        const FALLING: [Segment; 1] = [Segment::linear(1.0, 1.0, 0.0)];
        const BACKWARDS: [Segment; 2] = [
            Segment::linear(0.5, 0.0, 1.0),
            Segment::linear(1.0, 0.5, 2.0),
        ];
        const OUT_OF_ORDER: [Segment; 2] = [
            Segment::linear(0.5, 0.0, 1.0),
            Segment::linear(0.5, 1.0, 2.0),
        ];
        const LOGARITHMIC_AT_0: [Segment; 1] = [Segment::logarithmic(1.0, 0.0, 1.0)];
        for segments in [
            &SHORT[..],
            &FALLING,
            &BACKWARDS,
            &OUT_OF_ORDER,
            &LOGARITHMIC_AT_0,
            &[],
        ] {
            assert!(unchecked(Taper::from_segments(segments)), "{segments:?}");
        }
        assert!(unchecked(Taper::new(1.0, 1.0, |n| n, |p| p)));
        assert!(unchecked(Taper::new(f64::NEG_INFINITY, 1.0, |n| n, |p| p)));
    }
}
