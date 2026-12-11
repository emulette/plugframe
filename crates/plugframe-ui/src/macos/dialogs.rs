//! Native panels for preset files, exports and the app's files: the save panel that names a preset or picks where to
//! export one or the lines, the open panels that pick a preset to import or the files and folders the app measures,
//! moving one to the Trash, the Finder window that shows the presets folder or a file, and an alert when one of these
//! fails. Each runs on the main thread, and the panels wait for the user as menus do.

use std::path::{Path, PathBuf};

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSAlert, NSModalResponseOK, NSOpenPanel, NSSavePanel, NSWorkspace};
use objc2_foundation::{NSArray, NSFileManager, NSString, NSURL};

use super::errors;

/// Asks in a save panel opened on `folder`, or where the system last saved without one, saying `message`, its button
/// `prompt`, for a file named as `suggested` at first, and returns the path chosen. The panel shows no type of file, as
/// Windows' dialog does from `_extension`.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn save_path(
    folder: Option<&Path>,
    suggested: &str,
    _extension: &str,
    message: &str,
    prompt: &str,
) -> Option<PathBuf> {
    let mtm = MainThreadMarker::new().expect(errors::PANEL_ON_MAIN_THREAD);
    let panel = NSSavePanel::savePanel(mtm);
    if let Some(folder) = folder {
        panel.setDirectoryURL(Some(&file_url(folder)));
    }
    panel.setNameFieldStringValue(&NSString::from_str(suggested));
    panel.setMessage(Some(&NSString::from_str(message)));
    panel.setPrompt(Some(&NSString::from_str(prompt)));
    panel.setCanCreateDirectories(true);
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
    let mtm = MainThreadMarker::new().expect(errors::PANEL_ON_MAIN_THREAD);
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
    let mtm = MainThreadMarker::new().expect(errors::PANEL_ON_MAIN_THREAD);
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

/// Moves the file at `path` to the Trash, from where it can be put back; the reason when it was not moved.
///
/// # Errors
///
/// The system's description of why, when the file was not moved.
pub fn trash(path: &Path) -> Result<(), String> {
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&file_url(path), None)
        .map_err(|error| error.localizedDescription().to_string())
}

/// Shows `folder` in the Finder.
pub fn show_folder(folder: &Path) {
    NSWorkspace::sharedWorkspace().openURL(&file_url(folder));
}

/// Tells the user `message`, with `detail` under it, and waits until they close the alert. The log takes the message
/// only: the system's detail may name the user's files.
///
/// # Panics
///
/// If called on a thread other than the main thread, where AppKit's panels and alerts live.
pub fn alert(message: &str, detail: &str) {
    log::warn!("{message}");
    let mtm = MainThreadMarker::new().expect(errors::PANEL_ON_MAIN_THREAD);
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(detail));
    alert.runModal();
}

fn file_url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}
