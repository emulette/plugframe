//! The host's state streams: reading and writing a whole state.

use std::ffi::c_void;

use vst3::ComRef;
use vst3::Steinberg::{IBStream, IBStreamTrait, kResultOk, tresult};

use super::errors;

const READ_CHUNK_BYTES: usize = 64 * 1024;

/// The bytes from the stream's position to its end. The end is the first read that returns fewer bytes than asked
/// for, whatever result it gives with them: some hosts answer a read at the end with an error. A state cut short by a
/// real error fails to decode.
pub(super) fn read_all(stream: ComRef<'_, IBStream>) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0u8; READ_CHUNK_BYTES];
    loop {
        let mut read = 0;
        // SAFETY: `chunk` is writable for the length passed, and `read` outlives the call.
        unsafe {
            stream.read(
                chunk.as_mut_ptr().cast::<c_void>(),
                chunk.len() as i32,
                &mut read,
            )
        };
        let read = (read.max(0) as usize).min(chunk.len());
        bytes.extend_from_slice(&chunk[..read]);
        if read < chunk.len() {
            return bytes;
        }
    }
}

/// Writes all of `bytes` at the stream's position.
pub(super) fn write_all(stream: ComRef<'_, IBStream>, bytes: &[u8]) -> tresult {
    let length = i32::try_from(bytes.len()).expect(errors::STATE_FITS_STREAM);
    let mut written = 0;
    // SAFETY: `bytes` is readable for the length passed; the host only reads from it.
    let result = unsafe {
        stream.write(
            bytes.as_ptr().cast_mut().cast::<c_void>(),
            length,
            &mut written,
        )
    };
    if result != kResultOk || written != length {
        return vst3::Steinberg::kResultFalse;
    }
    kResultOk
}
