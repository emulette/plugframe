//! Files dragged out of the editor on Windows: the shell's own data object of them, dragged by OLE, which runs the
//! thread's messages until the drop.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::DROPEFFECT_COPY;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, ReleaseCapture, VK_LBUTTON};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    BHID_DataObject, ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
};
use windows::core::{Error, HSTRING};

use super::touch::{self, Finger};
use crate::errors::DragNotStarted;

/// A file as the shell names it, freed with it.
struct IdList(*const ITEMIDLIST);

impl IdList {
    fn of(file: &Path) -> Result<Self, Error> {
        // SAFETY: the string outlives the call, which only reads it.
        let list = unsafe { ILCreateFromPathW(&HSTRING::from(file)) };
        if list.is_null() {
            return Err(Error::from_thread());
        }
        Ok(Self(list))
    }
}

impl Drop for IdList {
    fn drop(&mut self) {
        // SAFETY: the shell made the list for this one, and nothing else frees it.
        unsafe { ILFree(Some(self.0)) };
    }
}

/// Whether the mouse's primary button is held, as OLE takes it to be: a finger the window follows itself is no button.
pub(crate) fn is_held() -> bool {
    // SAFETY: reads the button's state alone, as of the message the thread last took.
    let held = unsafe { GetKeyState(i32::from(VK_LBUTTON.0)) } < 0;
    held && !matches!(touch::finger(), Some(Finger::Down(_)))
}

/// Drags `files` until the user drops them or ends the drag, running the thread's messages meanwhile, the editor's own
/// among them: the caller holds nothing they need. Logged where Windows does not start it.
pub(crate) fn run(files: &[PathBuf]) {
    if let Err(error) = dragged(files) {
        log::error!("{}", DragNotStarted(error));
    }
}

fn dragged(files: &[PathBuf]) -> Result<(), Error> {
    let lists: Vec<IdList> = files
        .iter()
        .map(|file| IdList::of(file))
        .collect::<Result<_, _>>()?;
    let ids: Vec<*const ITEMIDLIST> = lists.iter().map(|list| list.0).collect();
    // SAFETY: the lists live until the array has copied them. OLE is initialised on this thread, as baseview does for
    // each window it opens, to take drops, and never undoes. The data object is used on this thread alone.
    unsafe {
        let data: IDataObject =
            SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_DataObject)?;
        // baseview's window has the mouse since the press, and lets whoever takes it next lose it again: let go of
        // before, it is OLE's. One that has none refuses nothing.
        let _ = ReleaseCapture();
        // The shell asks the mouse and Esc itself, and shows the files.
        SHDoDragDrop(None, &data, None, DROPEFFECT_COPY)?;
    }
    Ok(())
}
