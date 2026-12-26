//! Native panels on macOS: the save panel that asks where to save a file, the open panels that pick files or folders,
//! moving a file to the Trash, the Finder window that shows a folder or a file, a web address in the user's browser, and
//! an alert that tells the user something failed. Each runs on the main thread. The panels and the alert wait for the user as menus do;
//! moving a file, showing one and opening an address ask the user nothing.

use std::path::{Path, PathBuf};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAlert, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSWorkspace};
use objc2_foundation::{NSArray, NSFileManager, NSString, NSURL};
use objc2_uniform_type_identifiers::UTType;

use crate::errors::TrashError;

/// Asks in a save panel opened on `folder`, or where the system last saved without one, saying `message`, its button
/// `prompt`, for a file of `extension` named as `suggested` at first, and returns the path chosen. The panel saves the
/// type the system knows by `extension` and no other: the path ends in one of that type's extensions, which it adds as
/// the type's own to a name without one, as `jpeg` for `jpg`, a `suggested` name of another type's extension taking the
/// type's in its place, and it asks before replacing the file of the name it saves. An extension the system has not
/// heard of is a type of its own, which the panel adds as it is. An `extension` of more than one part, as `tar.gz`,
/// which names no type, or an empty one saves any name as typed.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn save_path(
    folder: Option<&Path>,
    suggested: &str,
    extension: &str,
    message: &str,
    prompt: &str,
) -> Option<PathBuf> {
    let mtm = MainThreadMarker::new().expect("the editor opens panels on the main thread");
    let panel = NSSavePanel::savePanel(mtm);
    if let Some(folder) = folder {
        panel.setDirectoryURL(Some(&file_url(folder)));
    }
    panel.setNameFieldStringValue(&NSString::from_str(suggested));
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str(prompt)));
    panel.setCanCreateDirectories(true);
    // The panel checks for and asks before replacing the file of the name it saves: with the extension, which the
    // panel adds as the type's.
    if let Some(kind) = (!extension.is_empty())
        .then(|| UTType::typeWithFilenameExtension(&NSString::from_str(extension)))
        .flatten()
    {
        panel.setAllowedContentTypes(&NSArray::from_retained_slice(&[kind]));
        panel.setAllowsOtherFileTypes(false);
    }
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    Some(PathBuf::from(panel.URL()?.path()?.to_string()))
}

/// Asks in an open panel opened on `folder`, or where the system last opened without one, saying `message`, its
/// button `prompt`, for one file, and returns its path.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn open_path(folder: Option<&Path>, message: &str, prompt: &str) -> Option<PathBuf> {
    let mtm = MainThreadMarker::new().expect("the editor opens panels on the main thread");
    let panel = NSOpenPanel::openPanel(mtm);
    if let Some(folder) = folder {
        panel.setDirectoryURL(Some(&file_url(folder)));
    }
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str(prompt)));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    Some(PathBuf::from(panel.URL()?.path()?.to_string()))
}

/// Asks in an open panel opened on `folder`, or where the system last opened without one, saying `message`, its
/// button `prompt`, for files, or for folders if `folders`, as many as wanted, and returns their paths; none when the
/// panel is cancelled.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn open_paths(
    folder: Option<&Path>,
    message: &str,
    prompt: &str,
    folders: bool,
) -> Vec<PathBuf> {
    let mtm = MainThreadMarker::new().expect("the editor opens panels on the main thread");
    let panel = NSOpenPanel::openPanel(mtm);
    if let Some(folder) = folder {
        panel.setDirectoryURL(Some(&file_url(folder)));
    }
    panel.setCanChooseDirectories(folders);
    panel.setCanChooseFiles(!folders);
    panel.setAllowsMultipleSelection(true);
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str(prompt)));
    if panel.runModal() != NSModalResponseOK {
        return Vec::new();
    }
    panel
        .URLs()
        .iter()
        .filter_map(|url| Some(PathBuf::from(url.path()?.to_string())))
        .collect()
}

/// Shows the file at `path` in a Finder window, selected.
pub fn reveal(path: &Path) {
    let urls = NSArray::from_retained_slice(&[file_url(path)]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
}

/// Moves the file at `path` to the Trash, from where it can be put back.
///
/// # Errors
///
/// [`TrashError::System`], with the system's description of why, when the file was not moved.
pub fn trash(path: &Path) -> Result<(), TrashError> {
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&file_url(path), None)
        .map_err(|error| TrashError::System(error.localizedDescription().to_string()))
}

/// Shows `folder` in the Finder.
pub fn show_folder(folder: &Path) {
    NSWorkspace::sharedWorkspace().openURL(&file_url(folder));
}

/// Opens the web address `url` in the user's browser; whether the system took it.
pub(crate) fn open_url(url: &str) -> bool {
    NSURL::URLWithString(&NSString::from_str(url))
        .is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url))
}

/// Tells the user `message`, with `detail` under it, and waits until they close the alert. The log takes the message
/// only: the system's detail may name the user's files.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn alert(message: &str, detail: &str) {
    log::warn!("{message}");
    let mtm = MainThreadMarker::new().expect("the editor opens panels on the main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.runModal();
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_there_is_not_moved_for_the_system_s_reason() {
        let path = std::env::temp_dir().join(format!("plugframe-trash-{}", std::process::id()));
        assert!(matches!(trash(&path), Err(TrashError::System(reason)) if !reason.is_empty()));
    }
}
