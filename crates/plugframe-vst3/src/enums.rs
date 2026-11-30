//! The VST3 SDK's enums, which are `u32` on macOS and `i32` on Windows, as the `u32` its structures' fields hold.

/// `value`, an SDK enum's, as a `u32`.
#[cfg(not(windows))]
pub(super) fn as_u32(value: u32) -> u32 {
    value
}

/// `value`, an SDK enum's, as a `u32`: its bits, the SDK's flags being bit masks.
#[cfg(windows)]
pub(super) fn as_u32(value: i32) -> u32 {
    value as u32
}

/// `value`, an SDK enum's, as an `i32`: its bits, the SDK's enum values all fitting.
#[cfg(not(windows))]
pub(super) fn as_i32(value: u32) -> i32 {
    value as i32
}

/// `value`, an SDK enum's, as an `i32`.
#[cfg(windows)]
pub(super) fn as_i32(value: i32) -> i32 {
    value
}
