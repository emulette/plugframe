//! The Linux editor's errors.

use std::fmt;
use std::io;

/// The editor could not set up OpenGL to draw with, or a call to it failed.
#[derive(Debug)]
pub(super) enum NoOpenGl {
    /// The window has no OpenGL context.
    NoContext,
    /// OpenGL refused a call, with what it said, whose error stays on the thread it came on.
    Refused(String),
}

impl NoOpenGl {
    pub(super) fn called(error: impl fmt::Display) -> Self {
        Self::Refused(error.to_string())
    }
}

impl fmt::Display for NoOpenGl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoContext => f.write_str("the editor's window has no OpenGL context"),
            Self::Refused(error) => write!(f, "the editor could not draw with OpenGL: {error}"),
        }
    }
}

impl std::error::Error for NoOpenGl {}

/// The editor could not reach the X11 display.
#[derive(Debug)]
pub(super) struct NoDisplay(pub(super) x11rb::errors::ConnectError);

impl fmt::Display for NoDisplay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor could not reach the X11 display: {}", self.0)
    }
}

impl std::error::Error for NoDisplay {}

/// The X11 display lacks the extension named, or refused it: the editor goes on without what it tells.
#[derive(Debug)]
pub(super) struct ExtensionMissing(
    pub(super) &'static str,
    pub(super) x11rb::errors::ReplyError,
);

impl fmt::Display for ExtensionMissing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the X11 display has no {} extension: {}", self.0, self.1)
    }
}

impl std::error::Error for ExtensionMissing {}

/// The window's thread could not be asked for something.
#[derive(Debug)]
pub(super) struct WindowNotAnswering(pub(super) baseview::Error);

impl fmt::Display for WindowNotAnswering {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor's window does not answer: {}", self.0)
    }
}

impl std::error::Error for WindowNotAnswering {}

/// The display does not tell the editor of its window: its input method gets no keys.
#[derive(Debug)]
pub(super) struct WindowNotWatched(pub(super) x11rb::errors::ReplyError);

impl fmt::Display for WindowNotWatched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor's window has no input method: {}", self.0)
    }
}

impl std::error::Error for WindowNotWatched {}

/// The editor goes on without an input method, as on a desktop without one.
#[derive(Debug)]
pub(super) struct NoInputMethod<E>(pub(super) E);

impl<E: fmt::Display> fmt::Display for NoInputMethod<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor has no input method: {}", self.0)
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for NoInputMethod<E> {}

/// The editor could not read or write the clipboard.
#[derive(Debug)]
pub(super) struct NoClipboard<E>(pub(super) E);

impl<E: fmt::Display> fmt::Display for NoClipboard<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor did not reach the clipboard: {}", self.0)
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for NoClipboard<E> {}

/// The desktop showed no file or folder.
#[derive(Debug)]
pub(super) struct FileManagerNotOpened(pub(super) io::Error);

impl fmt::Display for FileManagerNotOpened {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the file manager did not open: {}", self.0)
    }
}

impl std::error::Error for FileManagerNotOpened {}

/// The desktop opened no browser on a link, with the error or the status of the program that opens it.
#[derive(Debug)]
pub(super) struct LinkNotOpened<E>(pub(super) E);

impl<E: fmt::Display> fmt::Display for LinkNotOpened<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the desktop did not open the editor's link: {}", self.0)
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for LinkNotOpened<E> {}
