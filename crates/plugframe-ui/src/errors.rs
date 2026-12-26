//! The editor's errors. Each system's side has its own as well.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// The GPU refused the texture `id` for good, as `why` says: the editor draws without it.
#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub(crate) struct TextureRefused<E> {
    pub(crate) id: egui::TextureId,
    pub(crate) why: E,
}

#[cfg(not(target_os = "linux"))]
impl<E: fmt::Display> fmt::Display for TextureRefused<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, why } = self;
        write!(
            f,
            "the GPU refused an editor texture for good, which is drawn without ({id:?}): {why}"
        )
    }
}

#[cfg(not(target_os = "linux"))]
impl<E: fmt::Debug + fmt::Display> std::error::Error for TextureRefused<E> {}

/// The window did not take the cursor egui asks for, with what the window library says.
#[derive(Debug)]
pub(crate) struct CursorNotShown<E>(pub(crate) E);

impl<E: fmt::Display> fmt::Display for CursorNotShown<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor's cursor is not shown: {}", self.0)
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for CursorNotShown<E> {}

/// A popup's window could not be placed and styled: the window that opened it is in no window on a screen.
#[derive(Debug)]
pub(crate) struct PopupNotPlaced;

impl fmt::Display for PopupNotPlaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the popup could not be placed beside the window that opened it")
    }
}

impl std::error::Error for PopupNotPlaced {}

/// A file the editor asked to drag out that is left out of the drag.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotDragged {
    /// Its path is relative, which the program it is dropped on may take from another folder.
    Relative(PathBuf),
    /// Nothing is there.
    Missing(PathBuf),
}

impl fmt::Display for NotDragged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (path, why) = match self {
            Self::Relative(path) => (path, "its path is relative"),
            Self::Missing(path) => (path, "there is no such file"),
        };
        write!(f, "{} is not dragged out: {why}", path.display())
    }
}

impl std::error::Error for NotDragged {}

/// The system did not start a drag of files, with what it says.
#[cfg(not(target_os = "macos"))]
#[derive(Debug)]
pub(crate) struct DragNotStarted<E>(pub(crate) E);

#[cfg(not(target_os = "macos"))]
impl<E: fmt::Display> fmt::Display for DragNotStarted<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the editor's files are not dragged out: {}", self.0)
    }
}

#[cfg(not(target_os = "macos"))]
impl<E: fmt::Debug + fmt::Display> std::error::Error for DragNotStarted<E> {}

/// The host did not resize its window to the editor's new size.
#[derive(Debug)]
pub(crate) struct ResizeRefused;

impl fmt::Display for ResizeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the host refused to resize the editor")
    }
}

impl std::error::Error for ResizeRefused {}

/// Why [`dialogs::trash`](crate::dialogs::trash) did not move a file.
#[non_exhaustive]
#[derive(Debug)]
pub enum TrashError {
    /// On Windows, the user, asked whether to delete for good a file the Recycle Bin cannot take, said no: there is
    /// nothing to tell them.
    Cancelled,
    /// On Linux, the path is a link, whose file elsewhere would go in its place.
    Link,
    /// On Linux, the file does not open to be written, as only who may change a file may move it to the trash.
    File(io::Error),
    /// The system did not move the file, for the reason it gives.
    System(String),
}

impl fmt::Display for TrashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // The shell's code for an operation the user cancelled.
            Self::Cancelled => {
                f.write_str("Windows could not move it to the Recycle Bin: error 0x4c7")
            }
            Self::Link => f.write_str("a link does not go to the trash"),
            Self::File(error) => write!(f, "the file does not open: {error}"),
            Self::System(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for TrashError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(error) => Some(error),
            Self::Cancelled | Self::Link | Self::System(_) => None,
        }
    }
}
