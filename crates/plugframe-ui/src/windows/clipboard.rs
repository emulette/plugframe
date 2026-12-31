//! The system's clipboard, which the editor's fields copy to and paste from, as Unicode text.

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::{Error, Result};

use super::errors::NotCopied;

/// The clipboard, open while this lives.
struct Open;

impl Open {
    fn new() -> Result<Self> {
        // SAFETY: opened for this thread, and closed when dropped.
        unsafe { OpenClipboard(None) }.map(|()| Self)
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: the clipboard was opened by `new`.
        let _ = unsafe { CloseClipboard() };
    }
}

/// The text on the clipboard, if it holds any.
pub(crate) fn text() -> Option<String> {
    let _open = Open::new().ok()?;
    // SAFETY: the clipboard is open; the data stays the clipboard's, read while it is locked and within its size.
    unsafe {
        let data = HGLOBAL(GetClipboardData(u32::from(CF_UNICODETEXT.0)).ok()?.0);
        let units = GlobalLock(data).cast::<u16>();
        if units.is_null() {
            return None;
        }
        // Another application's text may fill its memory without a nul.
        let capacity = GlobalSize(data) / size_of::<u16>();
        let length = (0..capacity)
            .take_while(|&index| *units.add(index) != 0)
            .count();
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(units, length));
        let _ = GlobalUnlock(data);
        Some(with_line_feeds(&text))
    }
}

/// `text` with its lines ended as egui's fields have them, by a line feed alone: Windows ends a line on the clipboard by
/// a carriage return and a line feed, which a field would show or keep.
fn with_line_feeds(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Puts `text` on the clipboard in place of what it held; a failure is logged.
pub(crate) fn set_text(text: &str) {
    if let Err(error) = put(text) {
        log::warn!("{}", NotCopied(error));
    }
}

fn put(text: &str) -> Result<()> {
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let _open = Open::new()?;
    // SAFETY: the clipboard is open; the memory is filled while locked, and the clipboard owns it once it is set.
    unsafe {
        EmptyClipboard()?;
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * size_of::<u16>())?;
        let target = GlobalLock(memory).cast::<u16>();
        if target.is_null() {
            let error = Error::from_thread();
            let _ = GlobalFree(Some(memory));
            return Err(error);
        }
        target.copy_from_nonoverlapping(units.as_ptr(), units.len());
        let _ = GlobalUnlock(memory);
        SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(memory.0)))
            .inspect_err(|_| {
                let _ = GlobalFree(Some(memory));
            })
            .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_lines_end_by_a_line_feed_alone() {
        assert_eq!(with_line_feeds("a\r\n\r\nb\nc\r\n"), "a\n\nb\nc\n");
    }
}
