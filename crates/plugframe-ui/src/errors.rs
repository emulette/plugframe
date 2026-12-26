//! The editor's errors. Each system's side has its own as well.

use std::fmt;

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

/// The host did not resize its window to the editor's new size.
#[derive(Debug)]
pub(crate) struct ResizeRefused;

impl fmt::Display for ResizeRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the host refused to resize the editor")
    }
}

impl std::error::Error for ResizeRefused {}
