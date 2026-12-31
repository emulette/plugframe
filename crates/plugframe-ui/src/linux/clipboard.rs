//! The desktop's clipboard, which on X11 the program that copied keeps the text of. The windows of a thread hold it
//! together: as the last of them closes, the text goes to the desktop's clipboard manager, where there is one.

use std::sync::Arc;
use std::thread;

use arboard::Clipboard;
use plugframe::panics;

use super::errors::NoClipboard;
use super::painter::Sent;
use super::window::WindowContext;
use super::x11;

/// Reads the text on the clipboard, which `window`'s handler takes as `pasted`, once for each call, whether or not there
/// is any. A thread of its own waits for it: the program that copied may be the host, which gives the text on this one.
pub(crate) fn read(window: &WindowContext) {
    let link = Arc::clone(window.link());
    let reading = thread::Builder::new()
        .name("plugframe clipboard".to_owned())
        .spawn(move || {
            let text = panics::caught(None, || {
                given(Clipboard::new().and_then(|mut clipboard| clipboard.get_text()))
            });
            link.send(Sent::Read(text));
        });
    if let Err(error) = reading {
        log::warn!("{}", NoClipboard(error));
        window.link().send(Sent::Read(None));
    }
}

/// Puts `text` on the clipboard in place of what it held.
pub(crate) fn set_text(text: &str) {
    if let Some(display) = x11::current() {
        given(display.with_clipboard(|clipboard| clipboard.set_text(text)));
    }
}

/// What the clipboard gave; none where it failed, as for one that holds no text.
fn given<T>(result: Result<T, arboard::Error>) -> Option<T> {
    match result {
        Ok(given) => Some(given),
        Err(arboard::Error::ContentNotAvailable) => None,
        Err(error) => {
            log::warn!("{}", NoClipboard(error));
            None
        }
    }
}
