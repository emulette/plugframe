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

/// The editor goes on without an input method, as on a desktop without one.
#[derive(Debug)]
pub(super) struct NoInputMethod<E>(pub(super) E);

impl<E: fmt::Display> fmt::Display for NoInputMethod<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor has no input method: {}", self.0)
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for NoInputMethod<E> {}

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

/// A file did not go to the trash.
#[derive(Debug)]
pub(super) enum NotTrashed {
    /// It is a link, whose file elsewhere would go in its place.
    Link,
    File(io::Error),
    /// The desktop has no trash to give it to.
    Desktop(zbus::Error),
    /// The desktop did not take it, as from a drive without a trash.
    Refused,
    Unanswered,
}

impl From<io::Error> for NotTrashed {
    fn from(error: io::Error) -> Self {
        Self::File(error)
    }
}

impl From<zbus::Error> for NotTrashed {
    fn from(error: zbus::Error) -> Self {
        Self::Desktop(error)
    }
}

impl fmt::Display for NotTrashed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Link => f.write_str("a link does not go to the trash"),
            Self::File(error) => write!(f, "the file does not open: {error}"),
            Self::Desktop(error) => write!(f, "the desktop's trash does not answer: {error}"),
            Self::Refused => f.write_str("the desktop did not move the file to the trash"),
            Self::Unanswered => f.write_str("the desktop's trash was not asked"),
        }
    }
}

impl std::error::Error for NotTrashed {}
