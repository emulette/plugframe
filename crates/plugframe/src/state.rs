//! The state plugframe saves for a host: the parameters' plain values by id, and the plugin's own bytes.
//!
//! The format, little-endian: the magic `PFST`, the format version (`u16`), the count of parameters (`u32`), each
//! parameter's id (`u16` length, UTF-8 bytes) and plain value (`f64`), then, from format version 2, the version of the
//! plugin's bytes (`u32`, `Plugin::STATE_VERSION`), then the plugin's bytes (`u32` length, bytes). A state whose
//! plugin's bytes are of version 0 is written in format version 1, which has no field for it.
//! Restoring keeps the parameters a state does not name at their defaults and skips the ids it does not know, so that
//! a plugin may add and remove parameters between versions.
//!
//! A preset makes the sound, which the host bypass is not part of: a preset's state leaves the bypass out, and taking
//! one back leaves the bypass as it is.

use std::fmt;

use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::plugin::StateKind;

const MAGIC: &[u8; 4] = b"PFST";
/// The format version of a state whose plugin's bytes are of version 0, which has no field for it.
const UNVERSIONED: u16 = 1;
const VERSION: u16 = 2;

/// A state that is not one plugframe saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum StateError {
    /// Not a state plugframe saved: it does not start as one does.
    NotPlugframe,
    /// Saved by a newer plugframe, in a format version this one does not read.
    NewerVersion(u16),
    /// Shorter than what it says it holds.
    Truncated,
    /// Not bytes `compress` made, or more than the limit once decompressed.
    NotCompressed,
    /// The plugin's bytes are of a newer version (`Plugin::STATE_VERSION`) than the plugin taking them back.
    NewerPluginVersion(u32),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NotPlugframe => f.write_str("not a state plugframe saved"),
            StateError::NewerVersion(version) => {
                write!(f, "saved in a newer state format: {version}")
            }
            StateError::Truncated => f.write_str("the state ends early"),
            StateError::NotCompressed => {
                f.write_str("not compressed state, or larger than its limit")
            }
            StateError::NewerPluginVersion(version) => {
                write!(
                    f,
                    "saved by a newer version of the plugin, whose state version is: {version}"
                )
            }
        }
    }
}

impl std::error::Error for StateError {}

/// A decoded state.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub(crate) values: Vec<(String, f64)>,
    pub(crate) plugin: Vec<u8>,
    pub(crate) plugin_version: u32,
}

impl Saved {
    /// A state giving each parameter of `values` its plain value, by id, with the plugin's own bytes `plugin`, of
    /// version 0.
    pub const fn new(values: Vec<(String, f64)>, plugin: Vec<u8>) -> Self {
        Self {
            values,
            plugin,
            plugin_version: 0,
        }
    }

    /// Each parameter's id and plain value, as saved.
    pub const fn values(&self) -> &[(String, f64)] {
        self.values.as_slice()
    }

    /// What the plugin kept beside its parameters, as `Plugin::save` gave it.
    pub const fn plugin(&self) -> &[u8] {
        self.plugin.as_slice()
    }

    /// The version of the plugin's bytes, `Plugin::STATE_VERSION` as it was when they were saved.
    pub const fn plugin_version(&self) -> u32 {
        self.plugin_version
    }

    /// Each parameter's id and plain value, and what the plugin kept beside them, taken from the state; the version of
    /// the plugin's bytes is `plugin_version`'s.
    pub fn into_parts(self) -> (Vec<(String, f64)>, Vec<u8>) {
        (self.values, self.plugin)
    }
}

/// The indices of the parameters a state of `kind` holds, none of them read-only: a preset's leave out the bypass and
/// the parameters excluded from presets.
pub(crate) fn kept(
    parameters: &Parameters,
    kind: StateKind,
) -> impl Iterator<Item = (usize, &'static Parameter)> {
    let bypass = parameters.bypass_index();
    parameters.all().filter(move |&(index, parameter)| {
        !parameter.read_only
            && (kind != StateKind::Preset || (index != bypass && parameter.in_presets))
    })
}

/// The state of `kind` of `parameters` and the plugin's own `plugin` bytes, of version 0: bytes of another version, as
/// `Saved::plugin_version` gives it, are only written by the instance, which saves its plugin's `STATE_VERSION`. A
/// state holds an id of at most 65,535 bytes, which a plugin's build checks, and at most 4 GiB less a byte of the
/// plugin's own: a parameter of a longer id, or longer bytes, are logged and left out.
pub fn encode(parameters: &Parameters, plugin: &[u8], kind: StateKind) -> Vec<u8> {
    let plain = |index| parameters.plain(index);
    encode_versioned(parameters, plain, plugin, 0, kind)
}

/// The state of `kind` of `parameters`, each at the plain value `plain` gives for its index, and the plugin's own
/// `plugin` bytes, of version `plugin_version`.
pub(crate) fn encode_versioned(
    parameters: &Parameters,
    plain: impl Fn(usize) -> f64,
    plugin: &[u8],
    plugin_version: u32,
    kind: StateKind,
) -> Vec<u8> {
    let version = if plugin_version == 0 {
        UNVERSIONED
    } else {
        VERSION
    };
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&version.to_le_bytes());
    // A length past what the state gives in 16 bits would read back as a shorter one, and the rest of the id as what
    // follows it: a plugin's build refuses such an id (`parameters::check`), but `Parameters::new` does not.
    let fits = |&(_, parameter): &(usize, &Parameter)| {
        let fits = u16::try_from(parameter.id.len()).is_ok();
        if !fits {
            log::error!(
                "a parameter's id is longer than a state holds, 65,535 bytes, and was saved without the parameter"
            );
        }
        fits
    };
    let count = kept(parameters, kind)
        .filter(|(_, parameter)| u16::try_from(parameter.id.len()).is_ok())
        .count();
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    for (index, parameter) in kept(parameters, kind).filter(fits) {
        let id = parameter.id.as_bytes();
        bytes.extend_from_slice(&(id.len() as u16).to_le_bytes());
        bytes.extend_from_slice(id);
        bytes.extend_from_slice(&plain(index).to_le_bytes());
    }
    if version > UNVERSIONED {
        bytes.extend_from_slice(&plugin_version.to_le_bytes());
    }
    // A length past what the state gives in 32 bits would read back as a shorter one, and part of the bytes as all.
    let plugin = if u32::try_from(plugin.len()).is_ok() {
        plugin
    } else {
        log::error!(
            "the plugin's own state is longer than a state holds, 4 GiB less a byte, and was saved without it"
        );
        &[]
    };
    bytes.extend_from_slice(&(plugin.len() as u32).to_le_bytes());
    bytes.extend_from_slice(plugin);
    bytes
}

/// Reads a state plugframe saved, of any `Plugin::STATE_VERSION`.
///
/// # Errors
///
/// [`StateError::NotPlugframe`] for bytes that do not start as a state does, [`StateError::NewerVersion`] for a state
/// in a format version newer than this plugframe reads, and [`StateError::Truncated`] for one shorter than what it says
/// it holds.
pub fn decode(bytes: &[u8]) -> Result<Saved, StateError> {
    let mut reader = Reader(bytes);
    // Bytes too short for the magic are no state either.
    if reader.take(MAGIC.len()).ok() != Some(MAGIC.as_slice()) {
        return Err(StateError::NotPlugframe);
    }
    let version = u16::from_le_bytes(reader.array()?);
    if version > VERSION {
        return Err(StateError::NewerVersion(version));
    }
    let count = u32::from_le_bytes(reader.array()?);
    let mut values = Vec::new();
    for _ in 0..count {
        let length = u16::from_le_bytes(reader.array()?);
        let id = String::from_utf8_lossy(reader.take(usize::from(length))?).into_owned();
        let value = f64::from_le_bytes(reader.array()?);
        values.push((id, value));
    }
    let plugin_version = if version > UNVERSIONED {
        u32::from_le_bytes(reader.array()?)
    } else {
        0
    };
    let length = u32::from_le_bytes(reader.array()?) as usize;
    let plugin = reader.take(length)?.to_vec();
    Ok(Saved {
        values,
        plugin,
        plugin_version,
    })
}

/// `bytes` zlib-compressed at `level`, from 0 (stored) to 10, for a plugin whose own state is large, as a meter's
/// measurements are; `decompress` takes them back. 1 is the fastest that compresses, for a state saved often; 6, zlib's
/// default, gives most of the gain at a fraction of the time of the highest.
pub fn compress(bytes: &[u8], level: u8) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, level)
}

/// What `compress` made, back, if it decompresses to at most `limit` bytes.
///
/// # Errors
///
/// [`StateError::NotCompressed`] for bytes `compress` did not make, or that decompress to more than `limit` bytes.
pub fn decompress(bytes: &[u8], limit: usize) -> Result<Vec<u8>, StateError> {
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(bytes, limit)
        .map_err(|_| StateError::NotCompressed)
}

/// Whether `apply` would leave `parameters` as they are.
pub fn matches(saved: &Saved, parameters: &Parameters, kind: StateKind) -> bool {
    let values = parameters.values_by_index(&saved.values);
    kept(parameters, kind).all(|(index, parameter)| {
        let value = values[index].unwrap_or(parameter.default);
        parameter.plain(parameter.normalized(value)) == parameters.plain(index)
    })
}

/// How far apart two normalized values of a continuous parameter may be and be one value that a host gave back in a
/// `f32`: past what the `f32` loses, and less than the last digit a parameter shows.
const SAME_IN_A_FLOAT: f64 = 1e-5;

/// Whether `apply`, of a preset, would leave `parameters` at the plain value `plain` gives for each one's index, but
/// for what a continuous one's loses in a host that keeps it in a `f32`.
pub(crate) fn matches_as_preset(
    saved: &Saved,
    parameters: &Parameters,
    plain: impl Fn(usize) -> f64,
) -> bool {
    let values = parameters.values_by_index(&saved.values);
    kept(parameters, StateKind::Preset).all(|(index, parameter)| {
        let value = parameter.normalized(values[index].unwrap_or(parameter.default));
        let now = plain(index);
        if parameter.step_count() > 0 {
            parameter.plain(value) == now
        } else {
            (value - parameter.normalized(now)).abs() <= SAME_IN_A_FLOAT
        }
    })
}

/// Sets `parameters` to the values in `saved`, a state of `kind`, those it does not name to their defaults.
pub fn apply(saved: &Saved, parameters: &Parameters, kind: StateKind) {
    let values = parameters.values_by_index(&saved.values);
    for (index, parameter) in kept(parameters, kind) {
        parameters.set_plain(index, values[index].unwrap_or(parameter.default));
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], StateError> {
        if self.0.len() < length {
            return Err(StateError::Truncated);
        }
        let (taken, rest) = self.0.split_at(length);
        self.0 = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], StateError> {
        let mut array = [0; N];
        array.copy_from_slice(self.take(N)?);
        Ok(array)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parameter::{Parameter, Range};

    const LIST: [Parameter; 2] = [
        Parameter::new(
            "gain",
            "Gain",
            Range::Linear {
                min: -24.0,
                max: 24.0,
            },
            0.0,
        ),
        Parameter::new("mode", "Mode", Range::Choice(&["A", "B"]), 0.0),
    ];
    const NEWER: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 24.0,
        },
        0.0,
    )];

    #[test]
    fn a_state_round_trips() {
        let parameters = Parameters::new(&LIST);
        parameters.set_plain(0usize, -6.0);
        parameters.set_plain(1usize, 1.0);
        let saved = decode(&encode(&parameters, b"own", StateKind::Project))
            .expect("the state just encoded decodes");
        let restored = Parameters::new(&LIST);
        apply(&saved, &restored, StateKind::Project);
        assert_eq!(restored.plain(0usize), -6.0);
        assert_eq!(restored.plain(1usize), 1.0);
        assert_eq!(saved.plugin, b"own");
    }

    #[test]
    fn a_value_a_host_gave_back_in_a_float_is_the_preset_s_and_a_moved_one_or_another_step_is_not()
    {
        let parameters = Parameters::new(&LIST);
        for position in 1..100 {
            parameters.set_normalized(0usize, f64::from(position) / 100.0);
            let gain = parameters.plain(0usize);
            let saved = decode(&encode(&parameters, b"", StateKind::Project)).expect("a state");
            let with = |gain: f64, mode: f64| {
                let plain = |index: usize| [gain, mode][index];
                matches_as_preset(&saved, &parameters, plain)
            };
            assert!(with(f64::from(gain as f32), 0.0), "{gain}");
            assert!(!with(gain + 0.01, 0.0), "{gain}");
            assert!(!with(gain, 1.0), "{gain}");
        }
    }

    // Zeroed memory is mapped only as it is first written, so these bytes, which a state that leaves them out never
    // reads, take no memory where `calloc` maps them so, as macOS and Linux do; Windows commits them.
    #[cfg(all(target_pointer_width = "64", not(windows)))]
    #[test]
    fn a_plugin_s_own_state_a_state_cannot_hold_is_left_out_and_the_parameters_read_back() {
        let long = vec![0_u8; (1_usize << 32) + 1];
        let parameters = Parameters::new(&LIST);
        parameters.set_plain(0usize, -6.0);
        let saved = decode(&encode(&parameters, &long, StateKind::Project))
            .expect("the state just encoded decodes");
        drop(long);
        let restored = Parameters::new(&LIST);
        apply(&saved, &restored, StateKind::Project);
        assert_eq!(restored.plain(0usize), -6.0);
        assert!(saved.plugin.is_empty());
    }

    #[test]
    fn a_parameter_whose_id_a_state_cannot_hold_is_left_out_and_the_rest_read_back() {
        let id: &'static str = String::leak("i".repeat(usize::from(u16::MAX) + 1));
        let list: &'static [Parameter] = Vec::leak(vec![
            Parameter::new(id, "Long", Range::Toggle, 0.0),
            LIST[1],
        ]);
        let parameters = Parameters::new(list);
        parameters.set_plain(1usize, 1.0);
        let saved = decode(&encode(&parameters, b"own", StateKind::Preset))
            .expect("the state just encoded decodes");
        let (values, plugin) = saved.into_parts();
        assert_eq!(values, [("mode".to_owned(), 1.0)]);
        assert_eq!(plugin, b"own");
    }

    #[test]
    fn a_plugin_s_version_comes_back_and_version_0_keeps_the_first_format() {
        let parameters = Parameters::new(&LIST);
        let unversioned = encode(&parameters, b"own", StateKind::Project);
        assert_eq!(unversioned[4..6], UNVERSIONED.to_le_bytes());
        let saved = decode(&encode_versioned(
            &parameters,
            |index| parameters.plain(index),
            b"own",
            3,
            StateKind::Project,
        ))
        .expect("the state just encoded decodes");
        assert_eq!(saved.plugin_version(), 3);
        assert_eq!(saved.plugin(), b"own");
        assert_eq!(saved.values().len(), 3);
    }

    #[test]
    fn unknown_ids_are_skipped_and_missing_ones_take_their_defaults() {
        let older = Parameters::new(&LIST);
        older.set_plain(0usize, 3.0);
        let saved = decode(&encode(&older, &[], StateKind::Project))
            .expect("the state just encoded decodes");
        let newer = Parameters::new(&NEWER);
        newer.set_normalized(1usize, 1.0);
        apply(&saved, &newer, StateKind::Project);
        assert_eq!(newer.plain(0usize), 3.0);
        assert!(!newer.bypassed());
    }

    #[test]
    fn a_preset_leaves_a_parameter_excluded_from_presets_as_it_is() {
        const VIEW: [Parameter; 2] = [
            LIST[0],
            Parameter::new("mode", "Mode", Range::Choice(&["A", "B"]), 0.0).excluded_from_presets(),
        ];
        let saved_from = Parameters::new(&VIEW);
        saved_from.set_plain(0usize, -6.0);
        let saved = decode(&encode(&saved_from, &[], StateKind::Preset))
            .expect("the state just encoded decodes");
        assert_eq!(saved.values.len(), 1);
        let taking = Parameters::new(&VIEW);
        taking.set_plain(1usize, 1.0);
        apply(&saved, &taking, StateKind::Preset);
        assert_eq!(taking.plain(0usize), -6.0);
        assert_eq!(taking.plain(1usize), 1.0);
        assert!(matches(&saved, &taking, StateKind::Preset));
        let project = decode(&encode(&taking, &[], StateKind::Project))
            .expect("the state just encoded decodes");
        assert_eq!(project.values.len(), 3);
        // A duplicate holds what a project does.
        assert_eq!(
            encode(&taking, &[], StateKind::Duplicate),
            encode(&taking, &[], StateKind::Project)
        );
        let copy = Parameters::new(&VIEW);
        assert!(!matches(&project, &copy, StateKind::Duplicate));
        apply(&project, &copy, StateKind::Duplicate);
        assert_eq!(copy.plain(1usize), 1.0);
        assert!(matches(&project, &copy, StateKind::Duplicate));
    }

    #[test]
    fn a_state_neither_holds_nor_compares_nor_sets_a_read_only_parameter() {
        const SHOWING: [Parameter; 2] = [LIST[0], LIST[1].read_only()];
        let before = Parameters::new(&LIST);
        before.set_plain(1usize, 1.0);
        let earlier = decode(&encode(&before, &[], StateKind::Project))
            .expect("the state just encoded decodes");
        let parameters = Parameters::new(&SHOWING);
        apply(&earlier, &parameters, StateKind::Project);
        assert_eq!(parameters.plain(1usize), 0.0, "of a state that has it");
        parameters.show(1, 1.0);
        for kind in [StateKind::Project, StateKind::Preset] {
            let saved =
                decode(&encode(&parameters, &[], kind)).expect("the state just encoded decodes");
            assert!(saved.values.iter().all(|(id, _)| id != SHOWING[1].id));
            assert!(matches(&saved, &parameters, kind));
        }
    }

    #[test]
    fn a_preset_leaves_the_bypass_as_it_is() {
        let saved_from = Parameters::new(&LIST);
        saved_from.set_plain(0usize, -6.0);
        saved_from.set_normalized(saved_from.bypass_index(), 1.0);
        let preset = decode(&encode(&saved_from, &[], StateKind::Preset))
            .expect("the state just encoded decodes");
        assert!(preset.values.iter().all(|(id, _)| id != "bypass"));
        let bypassed = Parameters::new(&LIST);
        bypassed.set_normalized(bypassed.bypass_index(), 1.0);
        apply(&preset, &bypassed, StateKind::Preset);
        assert_eq!(bypassed.plain(0usize), -6.0);
        assert!(bypassed.bypassed());
        let active = Parameters::new(&LIST);
        apply(&preset, &active, StateKind::Preset);
        assert!(!active.bypassed());
    }

    #[test]
    fn compressed_bytes_come_back_within_their_limit() {
        let bytes = vec![7u8; 10_000];
        let compressed = compress(&bytes, 6);
        assert_eq!(decompress(&compressed, 10_000), Ok(bytes));
        assert_eq!(
            decompress(&compressed, 9_999),
            Err(StateError::NotCompressed)
        );
        assert_eq!(decompress(b"nope", 10), Err(StateError::NotCompressed));
    }

    #[test]
    fn other_bytes_are_refused() {
        assert_eq!(decode(b"nope"), Err(StateError::NotPlugframe));
        assert_eq!(decode(b""), Err(StateError::NotPlugframe));
        assert_eq!(decode(b"PF"), Err(StateError::NotPlugframe));
        assert_eq!(decode(b"PFST\x01"), Err(StateError::Truncated));
        assert_eq!(decode(b"PFST\x09\x00"), Err(StateError::NewerVersion(9)));
    }
}
