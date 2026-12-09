//! What baseview's input is to egui: the keys a field takes, the cursor egui asks for, and the files dragged over a
//! window.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use baseview::{DropData, MouseCursor};
use egui::{DroppedFile, DroppedFileHandle, HoveredFile, Modifiers};
use keyboard_types::{Code, Key, KeyState, KeyboardEvent, NamedKey};

/// A key pressed or released, as the system gave it to the editor's window, before egui reads it: a frame gives the
/// editor the keys its window took since the frame before (`Frame::raw_keys`). Every key the window takes comes so,
/// those egui has no key for or takes as text, and those an input method takes as it composes, included: in a host's
/// view, the keys a frame takes with `Frame::take_keys`, or while a field is typed in.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawKey {
    /// The key's place on the keyboard, whatever its layout, as the W3C UI Events `code` names it: `"KeyA"` for the key
    /// where A is on a US keyboard, `"ShiftLeft"`, `"Numpad1"`; `"Unidentified"` for a key the system did not place.
    pub code: String,
    /// What the key is under the keyboard's layout and the modifiers held, as the W3C UI Events `key` gives it: the
    /// text it types, as `"a"`, `"A"` or `"ф"`, or its name, as `"Enter"`, `"Shift"` or `"F13"`.
    pub key: String,
    /// Whether it was pressed, rather than released.
    pub pressed: bool,
    /// Whether it is a press the system repeats as the key is held.
    pub repeat: bool,
    /// The modifiers held with it, as egui has them: `command` is ⌘ on macOS and Ctrl on Windows.
    pub modifiers: Modifiers,
}

impl RawKey {
    /// The key at `code` that is `key`, as `RawKey::code` and `RawKey::key` name them, pressed if `pressed`, not
    /// repeated, with no modifiers held; an editor's test gives it to a detached frame with `Frame::with_raw_keys`.
    pub fn new(code: impl Into<String>, key: impl Into<String>, pressed: bool) -> Self {
        Self {
            code: code.into(),
            key: key.into(),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }
}

/// `event`, with `modifiers` held as egui has them, as the editor gets it.
pub(crate) fn raw_key(event: &KeyboardEvent, modifiers: Modifiers) -> RawKey {
    RawKey {
        code: event.code.to_string(),
        key: event.key.to_string(),
        pressed: event.state == KeyState::Down,
        repeat: event.repeat,
        modifiers,
    }
}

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

/// The egui key for `key` at `code`: the key it types or names, as egui reads a key's text and W3C name, or else the
/// key at its place on a US keyboard, as for a modifier, which egui knows only by its place, and for a letter of a
/// keyboard of no Latin letters, so that a shortcut, as Ctrl-C, works from the key where C is, as egui-winit has it.
/// None for a key an input method takes, nor for a dead key, which composes the next: the key at its place, as
/// Backspace taking a syllable apart, is not what it does.
pub(crate) fn egui_key(key: &Key, code: Code) -> Option<egui::Key> {
    let named = match key {
        Key::Character(text) => egui::Key::from_name(text),
        Key::Named(NamedKey::Process | NamedKey::Dead) => return None,
        Key::Named(named) => egui::Key::from_name(&named.to_string()),
    };
    named.or_else(|| physical_key(code))
}

/// The egui key at `code`'s place on the keyboard, the key there on a US keyboard, whatever the layout.
pub(crate) fn physical_key(code: Code) -> Option<egui::Key> {
    egui::Key::from_name(&code.to_string())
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

    /// The egui key for the key that types `text` at `code`.
    fn typing(text: &str, code: Code) -> Option<egui::Key> {
        egui_key(&Key::Character(text.to_owned()), code)
    }

    /// The egui key for the key named `named` at `code`.
    fn named(named: NamedKey, code: Code) -> Option<egui::Key> {
        egui_key(&Key::Named(named), code)
    }

    #[test]
    fn a_key_is_the_egui_key_it_types_or_names_whatever_its_place() {
        assert_eq!(typing("a", Code::KeyA), Some(egui::Key::A));
        assert_eq!(typing("A", Code::KeyA), Some(egui::Key::A));
        // French AZERTY types A where a US keyboard has Q.
        assert_eq!(typing("a", Code::KeyQ), Some(egui::Key::A));
        assert_eq!(typing(" ", Code::Space), Some(egui::Key::Space));
        assert_eq!(typing("!", Code::Digit1), Some(egui::Key::Exclamationmark));
        assert_eq!(
            named(NamedKey::Enter, Code::NumpadEnter),
            Some(egui::Key::Enter)
        );
        assert_eq!(named(NamedKey::F13, Code::F13), Some(egui::Key::F13));
        assert_eq!(
            named(NamedKey::MediaPlayPause, Code::MediaPlayPause),
            Some(egui::Key::MediaPlayPause)
        );
        assert_eq!(
            named(NamedKey::CapsLock, Code::CapsLock),
            Some(egui::Key::CapsLock)
        );
        assert_eq!(physical_key(Code::KeyQ), Some(egui::Key::Q));
    }

    #[test]
    fn a_key_egui_has_no_name_for_is_the_egui_key_at_its_place() {
        // Cyrillic and Korean letters, on the key where C is.
        assert_eq!(typing("с", Code::KeyC), Some(egui::Key::C));
        assert_eq!(typing("ㅊ", Code::KeyC), Some(egui::Key::C));
        // A modifier alone, which egui knows by its side.
        assert_eq!(
            named(NamedKey::Shift, Code::ShiftLeft),
            Some(egui::Key::ShiftLeft)
        );
        assert_eq!(
            named(NamedKey::Control, Code::ControlRight),
            Some(egui::Key::ControlRight)
        );
        assert_eq!(
            named(NamedKey::Meta, Code::MetaLeft),
            Some(egui::Key::SuperLeft)
        );
        assert_eq!(
            named(NamedKey::AltGraph, Code::AltRight),
            Some(egui::Key::AltRight)
        );
        assert_eq!(named(NamedKey::Unidentified, Code::Unidentified), None);
    }

    #[test]
    fn a_key_an_input_method_takes_or_a_dead_key_is_no_egui_key() {
        assert_eq!(named(NamedKey::Process, Code::Backspace), None);
        assert_eq!(named(NamedKey::Dead, Code::Equal), None);
    }

    #[test]
    fn a_raw_key_names_its_place_and_what_it_is_as_the_w3c_does() {
        let event = KeyboardEvent {
            repeat: true,
            ..KeyboardEvent::key_down(Key::Character("ф".to_owned()), Code::KeyA)
        };
        let raw = raw_key(&event, Modifiers::SHIFT);
        let mut expected = RawKey::new("KeyA", "ф", true);
        expected.repeat = true;
        expected.modifiers = Modifiers::SHIFT;
        assert_eq!(raw, expected);
        let released = raw_key(
            &KeyboardEvent::key_up(NamedKey::Shift, Code::ShiftRight),
            Modifiers::NONE,
        );
        assert_eq!(released, RawKey::new("ShiftRight", "Shift", false));
    }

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
