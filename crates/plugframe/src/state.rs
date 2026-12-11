//! The state plugframe saves for a host: the parameters' plain values by id, and the plugin's own bytes.
//!
//! The format, little-endian: the magic `PFST`, the format version (`u16`), the count of parameters (`u32`), each
//! parameter's id (`u16` length, UTF-8 bytes) and plain value (`f64`), then the plugin's bytes (`u32` length, bytes).
//! Restoring keeps the parameters a state does not name at their defaults and skips the ids it does not know, so that
//! a plugin may add and remove parameters between versions.
//!
//! A preset makes the sound, which the host bypass is not part of: a preset's state leaves the bypass out, and taking
//! one back leaves the bypass as it is.

use std::fmt;

use crate::errors;
use crate::parameter::Parameter;
use crate::parameters::Parameters;
use crate::plugin::StateKind;

const MAGIC: &[u8; 4] = b"PFST";
const VERSION: u16 = 1;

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
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::NotPlugframe => f.write_str(errors::STATE_NOT_PLUGFRAME),
            StateError::NewerVersion(version) => {
                write!(f, "{}: {version}", errors::STATE_NEWER_VERSION)
            }
            StateError::Truncated => f.write_str(errors::STATE_TRUNCATED),
            StateError::NotCompressed => f.write_str(errors::STATE_NOT_COMPRESSED),
        }
    }
}

impl std::error::Error for StateError {}

/// A decoded state.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub(crate) values: Vec<(String, f64)>,
    pub(crate) plugin: Vec<u8>,
}

impl Saved {
    /// A state giving each parameter of `values` its plain value, by id, with the plugin's own bytes `plugin`.
    pub const fn new(values: Vec<(String, f64)>, plugin: Vec<u8>) -> Self {
        Self { values, plugin }
    }

    /// Each parameter's id and plain value, as saved.
    pub const fn values(&self) -> &[(String, f64)] {
        self.values.as_slice()
    }

    /// What the plugin kept beside its parameters, as `Plugin::save` gave it.
    pub const fn plugin(&self) -> &[u8] {
        self.plugin.as_slice()
    }

    /// Each parameter's id and plain value, and what the plugin kept beside them, taken from the state.
    pub fn into_parts(self) -> (Vec<(String, f64)>, Vec<u8>) {
        (self.values, self.plugin)
    }
}

/// The indices of the parameters a state of `kind` holds: a preset's leave out the bypass and the parameters excluded
/// from presets.
pub(crate) fn kept(
    parameters: &Parameters,
    kind: StateKind,
) -> impl Iterator<Item = (usize, &'static Parameter)> {
    let bypass = parameters.bypass_index();
    parameters.all().filter(move |&(index, parameter)| {
        kind == StateKind::Project || (index != bypass && parameter.in_presets)
    })
}

/// The state of `kind` of `parameters` and the plugin's own `plugin` bytes.
pub fn encode(parameters: &Parameters, plugin: &[u8], kind: StateKind) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(MAGIC);
    bytes.extend_from_slice(&VERSION.to_le_bytes());
    bytes.extend_from_slice(&(kept(parameters, kind).count() as u32).to_le_bytes());
    for (index, parameter) in kept(parameters, kind) {
        let id = parameter.id.as_bytes();
        bytes.extend_from_slice(&(id.len() as u16).to_le_bytes());
        bytes.extend_from_slice(id);
        bytes.extend_from_slice(&parameters.plain(index).to_le_bytes());
    }
    bytes.extend_from_slice(&(plugin.len() as u32).to_le_bytes());
    bytes.extend_from_slice(plugin);
    bytes
}

/// Reads a state `encode` made.
///
/// # Errors
///
/// [`StateError::NotPlugframe`] for bytes that do not start as a state does, [`StateError::NewerVersion`] for a state
/// in a format version newer than this plugframe reads, and [`StateError::Truncated`] for one shorter than what it says
/// it holds.
pub fn decode(bytes: &[u8]) -> Result<Saved, StateError> {
    let mut reader = Reader(bytes);
    if reader.take(MAGIC.len())? != MAGIC {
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
    let length = u32::from_le_bytes(reader.array()?) as usize;
    let plugin = reader.take(length)?.to_vec();
    Ok(Saved { values, plugin })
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
            .expect(errors::TEST_STATE_DECODES);
        let restored = Parameters::new(&LIST);
        apply(&saved, &restored, StateKind::Project);
        assert_eq!(restored.plain(0usize), -6.0);
        assert_eq!(restored.plain(1usize), 1.0);
        assert_eq!(saved.plugin, b"own");
    }

    #[test]
    fn unknown_ids_are_skipped_and_missing_ones_take_their_defaults() {
        let older = Parameters::new(&LIST);
        older.set_plain(0usize, 3.0);
        let saved =
            decode(&encode(&older, &[], StateKind::Project)).expect(errors::TEST_STATE_DECODES);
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
        let saved =
            decode(&encode(&saved_from, &[], StateKind::Preset)).expect(errors::TEST_STATE_DECODES);
        assert_eq!(saved.values.len(), 1);
        let taking = Parameters::new(&VIEW);
        taking.set_plain(1usize, 1.0);
        apply(&saved, &taking, StateKind::Preset);
        assert_eq!(taking.plain(0usize), -6.0);
        assert_eq!(taking.plain(1usize), 1.0);
        assert!(matches(&saved, &taking, StateKind::Preset));
        let project =
            decode(&encode(&taking, &[], StateKind::Project)).expect(errors::TEST_STATE_DECODES);
        assert_eq!(project.values.len(), 3);
    }

    #[test]
    fn a_preset_leaves_the_bypass_as_it_is() {
        let saved_from = Parameters::new(&LIST);
        saved_from.set_plain(0usize, -6.0);
        saved_from.set_normalized(saved_from.bypass_index(), 1.0);
        let preset =
            decode(&encode(&saved_from, &[], StateKind::Preset)).expect(errors::TEST_STATE_DECODES);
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
        assert!(compressed.len() < 100);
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
        assert_eq!(decode(b"PFST\x01"), Err(StateError::Truncated));
        assert_eq!(decode(b"PFST\x09\x00"), Err(StateError::NewerVersion(9)));
    }
}
