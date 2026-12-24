//! The desktop's clipboard, which on X11 the program that copied keeps the text of. The windows of a thread hold it
//! together: as the last of them closes, the text goes to the desktop's clipboard manager, where there is one.

use super::x11;

/// The text on the clipboard, if it holds any.
pub(crate) fn text() -> Option<String> {
    x11::current()?.with_clipboard(arboard::Clipboard::get_text)
}

/// Puts `text` on the clipboard in place of what it held.
pub(crate) fn set_text(text: &str) {
    if let Some(display) = x11::current() {
        display.with_clipboard(|clipboard| clipboard.set_text(text));
    }
}
