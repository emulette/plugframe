//! The system's dialogs on Windows: Explorer's save dialog that asks where to save a file, its open dialogs that pick
//! files or folders, moving a file to the Recycle Bin, the Explorer window that shows a folder or a file, a web address
//! in the user's browser, and a message box that tells the user something failed. Each runs on the window's thread. The dialogs, the message box and what
//! the system asks before deleting a file are modal to its active window and wait for the user as menus do; showing a
//! folder or a file and opening an address ask the user nothing.

use std::ffi::OsString;
use std::fmt::Display;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOS_ALLOWMULTISELECT,
    FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FOS_STRICTFILETYPES, FileOpenDialog,
    FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, SHFILEINFOW, SHFILEOPSTRUCTW, SHFileOperationW, SHGFI_TYPENAME,
    SHGFI_USEFILEATTRIBUTES, SHGetFileInfoW, SIGDN_FILESYSPATH, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW, SW_SHOWNORMAL};
use windows::core::{HSTRING, Interface, PCWSTR, w};

use crate::errors::TrashError;

/// `DE_OPCANCELLED`, another code the shell gives for a file operation the user cancelled.
const OPERATION_CANCELLED: i32 = 0x75;

/// COM on this thread while this lives, as the file dialogs need it: initialised here unless it was already.
struct Com {
    /// Whether this initialised it, and so ends it.
    initialised: bool,
}

impl Com {
    fn new() -> Self {
        // SAFETY: balanced by `drop` when it succeeds; a thread already in another apartment keeps it.
        let initialised = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        Self { initialised }
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.initialised {
            // SAFETY: balances the successful `CoInitializeEx` of `new`.
            unsafe { CoUninitialize() };
        }
    }
}

/// Asks in a save dialog opened on `folder`, or where the system last saved without one, titled `message`, its button
/// `prompt`, its type box showing files of `extension` by the system's name for them, named as `suggested` at first,
/// and returns the path chosen, which ends in `extension`. The dialog adds `extension` to a name without it, one that
/// ends in another type's extension included, and asks before replacing the file of the name it saves. An `extension` of
/// more than one part, as `tar.gz`, is not added to a name that ends in an extension Windows knows. An empty `extension`
/// saves any name as typed.
pub fn save_path(
    folder: Option<&Path>,
    suggested: &str,
    extension: &str,
    message: &str,
    prompt: &str,
) -> Option<PathBuf> {
    let _com = Com::new();
    let pattern = format!("*.{extension}");
    let type_name = HSTRING::from(match type_name(extension) {
        Some(name) => format!("{name} ({pattern})"),
        None => pattern.clone(),
    });
    let type_pattern = HSTRING::from(pattern);
    // SAFETY: the dialog and the items are COM objects used on this thread while COM is initialised, and the strings
    // outlive the calls, which copy them.
    unsafe {
        let dialog: IFileSaveDialog =
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        open_on(&dialog, folder);
        dialog
            .SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: PCWSTR(type_name.as_ptr()),
                pszSpec: PCWSTR(type_pattern.as_ptr()),
            }])
            .ok()?;
        let mut options = dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM;
        // The dialog checks for and asks before replacing the file of the name it saves: with the extension it adds.
        if !extension.is_empty() {
            dialog.SetDefaultExtension(&HSTRING::from(extension)).ok()?;
        }
        // Only with strict types does it add it to a name that ends in an extension Windows knows, as `x.txt`. They
        // compare a name's last part alone, and would add an extension of more parts to a name that has it.
        if !extension.is_empty() && !extension.contains('.') {
            options |= FOS_STRICTFILETYPES;
        }
        dialog.SetFileName(&HSTRING::from(suggested)).ok()?;
        dialog.SetOptions(options).ok()?;
        chosen_path(&dialog.cast().ok()?, message, prompt)
    }
}

/// What the system calls files of `extension`, as Explorer names their type: the program's name for them where one is
/// installed for it ("Microsoft Excel Worksheet"), else the extension's ("XLSX File"); `None` when it gives none.
fn type_name(extension: &str) -> Option<String> {
    let mut info = SHFILEINFOW::default();
    // SAFETY: `info` is as large as the call is told, and the name a string it only reads. COM is initialised by the
    // caller, as the shell asks.
    let found = unsafe {
        SHGetFileInfoW(
            &HSTRING::from(format!(".{extension}")),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        )
    };
    let length = info
        .szTypeName
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(info.szTypeName.len());
    (found != 0 && length > 0).then(|| String::from_utf16_lossy(&info.szTypeName[..length]))
}

/// Asks in an open dialog opened on `folder`, or where the system last opened without one, titled `message`, its
/// button `prompt`, for one file, and returns its path.
pub fn open_path(folder: Option<&Path>, message: &str, prompt: &str) -> Option<PathBuf> {
    let _com = Com::new();
    // SAFETY: the dialog and the item are COM objects used on this thread while COM is initialised.
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        open_on(&dialog, folder);
        dialog
            .SetOptions(dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST)
            .ok()?;
        chosen_path(&dialog.cast().ok()?, message, prompt)
    }
}

/// Asks in an open dialog opened on `folder`, or where the system last opened without one, titled `message`, its
/// button `prompt`, for files, or for folders if `folders`, as many as wanted, and returns their paths; none when the
/// dialog is cancelled.
pub fn open_paths(
    folder: Option<&Path>,
    message: &str,
    prompt: &str,
    folders: bool,
) -> Vec<PathBuf> {
    let _com = Com::new();
    // SAFETY: the dialog and the items are COM objects used on this thread while COM is initialised, and the strings
    // outlive the calls, which copy them.
    let chosen = unsafe {
        || -> Option<Vec<PathBuf>> {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            open_on(&dialog, folder);
            let kind = if folders {
                FOS_PICKFOLDERS
            } else {
                FOS_FILEMUSTEXIST
            };
            dialog
                .SetOptions(
                    dialog.GetOptions().ok()? | FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT | kind,
                )
                .ok()?;
            dialog.SetTitle(&HSTRING::from(message)).ok()?;
            dialog.SetOkButtonLabel(&HSTRING::from(prompt)).ok()?;
            // Cancelled, the dialog returns an error.
            dialog.Show(Some(owner())).ok()?;
            let items = dialog.GetResults().ok()?;
            let mut paths = Vec::new();
            for index in 0..items.GetCount().ok()? {
                let path = items
                    .GetItemAt(index)
                    .ok()?
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .ok()?;
                paths.push(PathBuf::from(path.to_hstring().to_os_string()));
                CoTaskMemFree(Some(path.0.cast()));
            }
            Some(paths)
        }()
    };
    chosen.unwrap_or_default()
}

/// Opens `dialog` on `folder`, if there is one the system can name and the dialog takes.
///
/// # Safety
///
/// COM is initialised on this thread, as the dialog was made on it.
unsafe fn open_on(dialog: &IFileDialog, folder: Option<&Path>) {
    let Some(folder) = folder else {
        return;
    };
    // SAFETY: the caller made the dialog on this thread, and the string outlives the call, which copies it.
    unsafe {
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(for_shell(folder).as_os_str()),
            None,
        ) {
            // A folder the dialog refuses leaves it where it would open without one.
            let _ = dialog.SetFolder(&item);
        }
    }
}

/// Shows `dialog`, titled `message`, its button `prompt`, modal to the host's active window, and returns the path of
/// the file chosen; `None` when none was.
///
/// # Safety
///
/// COM is initialised on this thread, as the dialog was made on it.
unsafe fn chosen_path(dialog: &IFileDialog, message: &str, prompt: &str) -> Option<PathBuf> {
    // SAFETY: the caller made the dialog on this thread, and the strings outlive the calls, which copy them.
    unsafe {
        dialog.SetTitle(&HSTRING::from(message)).ok()?;
        dialog.SetOkButtonLabel(&HSTRING::from(prompt)).ok()?;
        // Cancelled, the dialog returns an error.
        dialog.Show(Some(owner())).ok()?;
        let path = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let chosen = path.to_hstring();
        CoTaskMemFree(Some(path.0.cast()));
        Some(PathBuf::from(chosen.to_os_string()))
    }
}

/// Moves the file at `path` to the Recycle Bin, from where it can be put back. A file the Recycle Bin cannot take, as
/// one on a drive without one, is deleted for good only if the user agrees when the system asks. A user who has Windows
/// confirm every delete is asked before a move to the Recycle Bin too.
///
/// # Errors
///
/// When the file was not moved or deleted: [`TrashError::Cancelled`] when the user declines, or else
/// [`TrashError::System`] with the shell's error code.
pub fn trash(path: &Path) -> Result<(), TrashError> {
    // The shell puts in the Recycle Bin only a file named by its whole path.
    let path = std::path::absolute(path).map_err(not_recycled)?;
    // The operation takes a list of paths, each ended by a nul, the list by another.
    let mut from: Vec<u16> = HSTRING::from(path.as_os_str()).to_vec();
    from.extend([0, 0]);
    let mut operation = SHFILEOPSTRUCTW {
        hwnd: owner(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        // Without `FOF_NOCONFIRMATION`, with which the shell deletes for good a file on a network drive without asking,
        // `FOF_WANTNUKEWARNING` or not.
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..SHFILEOPSTRUCTW::default()
    };
    // SAFETY: the operation's list of paths is nul-ended twice and outlives the call.
    let code = unsafe { SHFileOperationW(&mut operation) };
    if code != 0 || operation.fAnyOperationsAborted.as_bool() {
        return Err(not_trashed(code));
    }
    Ok(())
}

/// The error of a file operation that ended with the shell's `code`. One aborted without a code is the system's: it
/// aborts one silently too, as `FOF_NOERRORUI` has it.
fn not_trashed(code: i32) -> TrashError {
    if code == OPERATION_CANCELLED || code as u32 == ERROR_CANCELLED.0 {
        TrashError::Cancelled
    } else {
        not_recycled(format_args!("{code:#x}"))
    }
}

/// The error of a file the system did not move, with `why`.
fn not_recycled(why: impl Display) -> TrashError {
    TrashError::System(format!(
        "Windows could not move it to the Recycle Bin: error {why}"
    ))
}

/// Shows `folder` in Explorer.
pub fn show_folder(folder: &Path) {
    // SAFETY: the strings outlive the call, which copies them.
    unsafe {
        ShellExecuteW(
            Some(owner()),
            w!("open"),
            &HSTRING::from(folder.as_os_str()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Opens the web address `url` in the user's browser; whether the system took it.
pub(crate) fn open_url(url: &str) -> bool {
    // SAFETY: the strings outlive the call, which copies them.
    let opened = unsafe {
        ShellExecuteW(
            Some(owner()),
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // An error is a value of 32 or less in the place of the handle.
    opened.0 as usize > 32
}

/// Shows the file at `path` in an Explorer window, selected.
pub fn reveal(path: &Path) {
    // SAFETY: the strings outlive the call, which copies them.
    unsafe {
        ShellExecuteW(
            Some(owner()),
            w!("open"),
            w!("explorer.exe"),
            &HSTRING::from(selecting(path)),
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// What has Explorer show the file at `path` selected, as its arguments.
fn selecting(path: &Path) -> OsString {
    let mut select = OsString::from("/select,\"");
    select.push(for_shell(path));
    select.push("\"");
    select
}

/// `path` as the shell takes one: whole, its parts separated by `\` alone, where Rust's paths have `/` too. One Windows
/// cannot make whole, as an empty one, stays as it is, for the shell to refuse.
fn for_shell(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_owned())
}

/// Tells the user `message`, with `detail` under it, and waits until they close the message box, which the system
/// titles. The log takes the message only: the system's detail may name the user's files.
pub fn alert(message: &str, detail: &str) {
    log::warn!("{message}");
    let text = if detail.is_empty() {
        HSTRING::from(message)
    } else {
        HSTRING::from(format!("{message}\n\n{detail}"))
    };
    // SAFETY: the string outlives the call, which copies it.
    unsafe {
        MessageBoxW(Some(owner()), &text, None, MB_OK | MB_ICONWARNING);
    }
}

/// The host's active window, which a dialog is modal to.
fn owner() -> HWND {
    // SAFETY: reads which window of this thread is active.
    unsafe { GetActiveWindow() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_gets_a_path_of_backslashes() {
        // Compared as text: paths that differ in their separators alone are equal.
        assert_eq!(
            for_shell(Path::new("C:/Takes/My songs\\a.wav")).as_os_str(),
            r"C:\Takes\My songs\a.wav"
        );
        assert_eq!(
            selecting(Path::new("C:/Takes/My songs/a.wav")),
            r#"/select,"C:\Takes\My songs\a.wav""#
        );
    }

    #[test]
    fn only_the_shell_s_codes_for_a_cancelled_operation_are_the_user_s_no() {
        for code in [0x4c7, 0x75] {
            assert!(matches!(not_trashed(code), TrashError::Cancelled));
        }
        // Aborted without a code, and access denied.
        for code in [0, 0x5] {
            assert!(matches!(not_trashed(code), TrashError::System(_)));
        }
    }
}
