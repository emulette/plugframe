//! What baseview's input is to egui: the keys a field takes, the cursor egui asks for, and the files dragged over a
//! window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use baseview::{DropData, MouseCursor};
use egui::{DroppedFile, DroppedFileHandle, HoveredFile, Modifiers};
use keyboard_types::{Key, NamedKey};

/// What a character key typed into a field is, by the modifiers held.
pub(crate) enum Typed {
    /// An edit shortcut: copy, cut, paste.
    Shortcut,
    /// The character itself.
    Text,
    /// Neither: a key with Control on macOS, which a field does not take.
    #[cfg(target_os = "macos")]
    Neither,
}

/// A key with ⌘ is a shortcut, one with Control is neither, and any other is text.
#[cfg(target_os = "macos")]
pub(crate) fn typed(modifiers: &Modifiers) -> Typed {
    if modifiers.command {
        Typed::Shortcut
    } else if modifiers.ctrl {
        Typed::Neither
    } else {
        Typed::Text
    }
}

/// A key with Ctrl is a shortcut, unless with Alt too: Windows sends AltGr, which types characters on many keyboards,
/// as Ctrl and Alt.
#[cfg(windows)]
pub(crate) fn typed(modifiers: &Modifiers) -> Typed {
    if modifiers.ctrl && !modifiers.alt {
        Typed::Shortcut
    } else {
        Typed::Text
    }
}

/// The egui key for a key: editing, moving and paging keys, the function keys up to F12, and characters, as in
/// Command-A.
pub(crate) fn egui_key(key: &Key) -> Option<egui::Key> {
    match key {
        Key::Named(NamedKey::Enter) => Some(egui::Key::Enter),
        Key::Named(NamedKey::Tab) => Some(egui::Key::Tab),
        Key::Named(NamedKey::Escape) => Some(egui::Key::Escape),
        Key::Named(NamedKey::Backspace) => Some(egui::Key::Backspace),
        Key::Named(NamedKey::Delete) => Some(egui::Key::Delete),
        Key::Named(NamedKey::ArrowLeft) => Some(egui::Key::ArrowLeft),
        Key::Named(NamedKey::ArrowRight) => Some(egui::Key::ArrowRight),
        Key::Named(NamedKey::ArrowUp) => Some(egui::Key::ArrowUp),
        Key::Named(NamedKey::ArrowDown) => Some(egui::Key::ArrowDown),
        Key::Named(NamedKey::Home) => Some(egui::Key::Home),
        Key::Named(NamedKey::End) => Some(egui::Key::End),
        Key::Named(NamedKey::PageUp) => Some(egui::Key::PageUp),
        Key::Named(NamedKey::PageDown) => Some(egui::Key::PageDown),
        Key::Named(NamedKey::Insert) => Some(egui::Key::Insert),
        Key::Named(NamedKey::F1) => Some(egui::Key::F1),
        Key::Named(NamedKey::F2) => Some(egui::Key::F2),
        Key::Named(NamedKey::F3) => Some(egui::Key::F3),
        Key::Named(NamedKey::F4) => Some(egui::Key::F4),
        Key::Named(NamedKey::F5) => Some(egui::Key::F5),
        Key::Named(NamedKey::F6) => Some(egui::Key::F6),
        Key::Named(NamedKey::F7) => Some(egui::Key::F7),
        Key::Named(NamedKey::F8) => Some(egui::Key::F8),
        Key::Named(NamedKey::F9) => Some(egui::Key::F9),
        Key::Named(NamedKey::F10) => Some(egui::Key::F10),
        Key::Named(NamedKey::F11) => Some(egui::Key::F11),
        Key::Named(NamedKey::F12) => Some(egui::Key::F12),
        Key::Character(text) if text == " " => Some(egui::Key::Space),
        Key::Character(text) => egui::Key::from_name(&text.to_uppercase()),
        Key::Named(_) => None,
    }
}

/// The cursor for what egui asks.
pub(crate) fn mouse_cursor(icon: egui::CursorIcon) -> MouseCursor {
    match icon {
        egui::CursorIcon::PointingHand => MouseCursor::Hand,
        egui::CursorIcon::Text => MouseCursor::Text,
        egui::CursorIcon::ResizeVertical | egui::CursorIcon::ResizeRow => MouseCursor::NsResize,
        egui::CursorIcon::ResizeHorizontal | egui::CursorIcon::ResizeColumn => {
            MouseCursor::EwResize
        }
        egui::CursorIcon::ResizeNwSe => MouseCursor::NwseResize,
        egui::CursorIcon::Grab => MouseCursor::Hand,
        egui::CursorIcon::Grabbing => MouseCursor::HandGrabbing,
        _ => MouseCursor::Default,
    }
}

/// The files of a drag; none for a drag of anything else.
fn paths(data: &DropData) -> &[PathBuf] {
    match data {
        DropData::Files(paths) => paths,
        _ => &[],
    }
}

/// The files of a drag over the window, as egui's `RawInput::hovered_files` takes them.
pub(crate) fn hovered_files(data: &DropData) -> Vec<HoveredFile> {
    paths(data)
        .iter()
        .map(|path| HoveredFile {
            path: Some(path.clone()),
            ..HoveredFile::default()
        })
        .collect()
}

/// A file dropped on the window, by its path.
#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|error| error.to_string())
    }
}

/// The files of a drag dropped on the window, as egui's `RawInput::dropped_files` takes them.
pub(crate) fn dropped_files(data: &DropData) -> Vec<DroppedFileHandle> {
    paths(data)
        .iter()
        .map(|path| Arc::new(Dropped(path.clone())) as DroppedFileHandle)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_of_files_gives_egui_their_paths_and_one_of_anything_else_none() {
        let data = DropData::Files(vec![
            PathBuf::from("/a/one.wav"),
            PathBuf::from("/b/two.wav"),
        ]);
        let hovered: Vec<_> = hovered_files(&data)
            .into_iter()
            .map(|file| file.path)
            .collect();
        let dropped: Vec<_> = dropped_files(&data)
            .iter()
            .map(|file| file.path().to_owned())
            .collect();
        let expected = [PathBuf::from("/a/one.wav"), PathBuf::from("/b/two.wav")];
        assert_eq!(hovered, expected.clone().map(Some));
        assert_eq!(dropped, expected);
        assert!(dropped_files(&DropData::None).is_empty());
    }
}
