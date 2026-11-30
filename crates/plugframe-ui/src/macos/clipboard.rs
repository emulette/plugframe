//! The system's pasteboard, which the editor's fields copy to and paste from.

use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
use objc2_foundation::NSString;

/// The text on the general pasteboard, if it holds any.
pub(crate) fn text() -> Option<String> {
    // SAFETY: a constant AppKit defines, alive for the life of the process.
    let string_type = unsafe { NSPasteboardTypeString };
    NSPasteboard::generalPasteboard()
        .stringForType(string_type)
        .map(|text| text.to_string())
}

/// Puts `text` on the general pasteboard in place of what it held.
pub(crate) fn set_text(text: &str) {
    // SAFETY: a constant AppKit defines, alive for the life of the process.
    let string_type = unsafe { NSPasteboardTypeString };
    let pasteboard = NSPasteboard::generalPasteboard();
    pasteboard.clearContents();
    pasteboard.setString_forType(&NSString::from_str(text), string_type);
}
