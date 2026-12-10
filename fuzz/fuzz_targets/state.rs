//! A state as a host hands it to a plugin, from a session or a preset file: decoding takes any bytes without panicking,
//! what it decodes encodes again, in the format `state` describes, as bytes that decode to the same state, and
//! decompressing never gives more than its limit.
#![no_main]

use libfuzzer_sys::fuzz_target;
use plugframe::state::{self, Saved};

/// The most bytes a decompressed state may take here.
const LIMIT: usize = 1 << 20;

/// `saved` in the state format of version 1: `None` where an id is longer than the format holds, as one that was not
/// UTF-8 can be once decoded.
fn encoded(saved: &Saved) -> Option<Vec<u8>> {
    let mut bytes = b"PFST".to_vec();
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(saved.values.len()).ok()?.to_le_bytes());
    for (id, value) in &saved.values {
        bytes.extend_from_slice(&u16::try_from(id.len()).ok()?.to_le_bytes());
        bytes.extend_from_slice(id.as_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&u32::try_from(saved.plugin.len()).ok()?.to_le_bytes());
    bytes.extend_from_slice(&saved.plugin);
    Some(bytes)
}

/// `saved`'s values with each value's bits, so that a NaN equals itself.
fn bits(saved: &Saved) -> Vec<(&str, u64)> {
    saved
        .values
        .iter()
        .map(|(id, value)| (id.as_str(), value.to_bits()))
        .collect()
}

fuzz_target!(|bytes: &[u8]| {
    if let Ok(saved) = state::decode(bytes)
        && let Some(again) = encoded(&saved)
    {
        match state::decode(&again) {
            Ok(decoded) => {
                assert_eq!(bits(&decoded), bits(&saved));
                assert_eq!(decoded.plugin, saved.plugin);
            }
            Err(error) => panic!("{error}"),
        }
    }
    if let Ok(decompressed) = state::decompress(bytes, LIMIT) {
        assert!(decompressed.len() <= LIMIT);
    }
});
