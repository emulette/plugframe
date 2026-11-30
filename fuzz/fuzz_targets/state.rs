//! A state as a host hands it to a plugin, from a session or a preset file: decoding takes any bytes without panicking,
//! and decompressing never gives more than its limit.
#![no_main]

use libfuzzer_sys::fuzz_target;
use plugframe::state;

/// The most bytes a decompressed state may take here.
const LIMIT: usize = 1 << 20;

fuzz_target!(|bytes: &[u8]| {
    let _ = state::decode(bytes);
    if let Ok(decompressed) = state::decompress(bytes, LIMIT) {
        assert!(decompressed.len() <= LIMIT);
    }
});
