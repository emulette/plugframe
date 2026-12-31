//! What baseview's input is to egui: the keys a field takes, the cursor egui asks for, and the files dragged over a
//! window.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use baseview::{DropData, MouseCursor, ScrollDelta};
use egui::{
    DroppedFile, DroppedFileHandle, HoveredFile, Modifiers, MouseWheelSource, TouchPhase, Vec2,
    vec2,
};
use keyboard_types::{Code, Key, KeyState, KeyboardEvent, NamedKey};

/// A key pressed or released, as the system gave it to the editor's window, before egui reads it: a frame gives the
/// editor the keys its window took since the frame before (`Frame::raw_keys`). Every key the window takes comes so,
/// those egui has no key for or takes as text, and those an input method takes as it composes, included: in a host's
/// view, those `Frame::take_keys` and `Frame::take_shortcut` say go to egui. Esc pressed in a popup is the
/// one exception: it closes the popups and comes to no frame.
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
    /// The modifiers held with it, as egui has them: `command` is ⌘ on macOS and Ctrl on Windows and Linux.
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

/// `modifiers` as egui has them.
pub(crate) fn modifiers(modifiers: &keyboard_types::Modifiers) -> Modifiers {
    #[cfg(target_os = "macos")]
    let (mac_cmd, command) = (modifiers.meta(), modifiers.meta());
    #[cfg(not(target_os = "macos"))]
    let (mac_cmd, command) = (false, modifiers.ctrl());
    Modifiers {
        alt: modifiers.alt(),
        ctrl: modifiers.ctrl(),
        shift: modifiers.shift(),
        mac_cmd,
        command,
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

/// The keys held of those the window took.
#[derive(Default)]
pub(crate) struct KeysHeld(RefCell<Vec<RawKey>>);

impl KeysHeld {
    /// Follows a key the window took.
    pub(crate) fn follow(&self, key: &RawKey) {
        let mut held = self.0.borrow_mut();
        held.retain(|held| held.code != key.code);
        if key.pressed {
            held.push(key.clone());
        }
    }

    /// The releases of the keys held, none of which is from then on.
    pub(crate) fn release_all(&self) -> Vec<RawKey> {
        let held = self.0.take();
        held.into_iter()
            .map(|key| RawKey::new(key.code, key.key, false))
            .collect()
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
/// as Ctrl and Alt, and Linux takes the same rule.
#[cfg(not(target_os = "macos"))]
pub(crate) fn typed(modifiers: &Modifiers) -> Typed {
    if modifiers.ctrl && !modifiers.alt {
        Typed::Shortcut
    } else {
        Typed::Text
    }
}

/// The egui key for `key` at `code`, `modifiers` held: the key it types or names, as egui reads a key's text and W3C
/// name, or else the key at its place on a US keyboard. A named key egui has no name for, as a modifier, which egui
/// knows only by its side, is the key at its place. A character egui has no name for, as a letter of a keyboard of no
/// Latin letters, is the key at its place only as a shortcut, so that Ctrl-C works from the key where C is, as in
/// egui-winit; typed as text, as "ф" alone or "ą" with AltGr, which Windows gives as Ctrl and Alt, it is no egui key,
/// so that neither a shortcut nor an editor's hotkey of a letter fires as the user types.
/// None for a key an input method takes, nor for a dead key, which composes the next: the key at its place, as
/// Backspace taking a syllable apart, is not what it does.
pub(crate) fn egui_key(key: &Key, code: Code, modifiers: &Modifiers) -> Option<egui::Key> {
    match key {
        Key::Character(text) => egui::Key::from_name(text).or_else(|| {
            matches!(typed(modifiers), Typed::Shortcut)
                .then(|| physical_key(code))
                .flatten()
        }),
        Key::Named(NamedKey::Process | NamedKey::Dead) => None,
        Key::Named(named) => {
            egui::Key::from_name(&named.to_string()).or_else(|| physical_key(code))
        }
    }
}

/// The egui event of `event`, `modifiers` held, for the key `egui_key` says it is; none for a key egui has no key for.
pub(crate) fn key_event(event: &KeyboardEvent, modifiers: Modifiers) -> Option<egui::Event> {
    Some(egui::Event::Key {
        key: egui_key(&event.key, event.code, &modifiers)?,
        physical_key: physical_key(event.code),
        pressed: event.state == KeyState::Down,
        repeat: event.repeat,
        modifiers,
    })
}

/// The egui key at `code`'s place on the keyboard, the key there on a US keyboard, whatever the layout.
pub(crate) fn physical_key(code: Code) -> Option<egui::Key> {
    egui::Key::from_name(&code.to_string())
}

/// How far a precise scroll, as of a trackpad, goes for a notch of a wheel, in logical pixels: as far as egui scrolls
/// for a line by default (`InputOptions::line_scroll_speed`).
const NOTCH: f32 = 40.0;

/// What the system says of a scroll beside how far it goes.
pub(crate) struct Scrolled {
    pub(crate) source: MouseWheelSource,
    /// Where in the gesture of a trackpad's fingers, or the momentum after it, it is: `TouchPhase::Move` for one that
    /// has no start or end.
    pub(crate) phase: TouchPhase,
    /// It goes against the device's movement, as macOS' natural scrolling does.
    pub(crate) inverted: bool,
}

/// How far the wheel moved in a scroll by `delta`, in notches, above 0 to the right and up, `shift` being held: a
/// wheel's line is a notch. None for the momentum of a trackpad's scroll, which nobody turns.
pub(crate) fn notches(delta: ScrollDelta, scrolled: &Scrolled, shift: bool) -> Vec2 {
    if scrolled.source == MouseWheelSource::Momentum {
        return Vec2::ZERO;
    }
    let by = match delta {
        ScrollDelta::Lines { x, y } => vec2(x, y),
        ScrollDelta::Pixels { x, y } => vec2(x, y) / NOTCH,
    };
    // AppKit counts what is moved to the right, a scroll to the left, as above 0; Windows and X11 the scroll.
    let by = if cfg!(target_os = "macos") {
        // It takes a wheel turned with Shift held as one turned sideways.
        if shift && scrolled.source == MouseWheelSource::Wheel && by.y == 0.0 {
            vec2(0.0, by.x)
        } else {
            vec2(-by.x, by.y)
        }
    } else {
        by
    };
    if scrolled.inverted { -by } else { by }
}

/// The cursor for what egui asks: the arrow for the one of a context menu, which baseview has none of, and the pointing
/// hand for the open one. Every shape is named, so that one egui adds is not passed over.
pub(crate) fn mouse_cursor(icon: egui::CursorIcon) -> MouseCursor {
    use egui::CursorIcon;
    match icon {
        CursorIcon::Default | CursorIcon::ContextMenu => MouseCursor::Default,
        CursorIcon::None => MouseCursor::Hidden,
        CursorIcon::Help => MouseCursor::Help,
        CursorIcon::PointingHand | CursorIcon::Grab => MouseCursor::Hand,
        CursorIcon::Grabbing => MouseCursor::HandGrabbing,
        CursorIcon::Progress => MouseCursor::PtrWorking,
        CursorIcon::Wait => MouseCursor::Working,
        CursorIcon::Cell => MouseCursor::Cell,
        CursorIcon::Crosshair => MouseCursor::Crosshair,
        CursorIcon::Text => MouseCursor::Text,
        CursorIcon::VerticalText => MouseCursor::VerticalText,
        CursorIcon::Alias => MouseCursor::Alias,
        CursorIcon::Copy => MouseCursor::Copy,
        CursorIcon::Move => MouseCursor::Move,
        CursorIcon::NoDrop => MouseCursor::PtrNotAllowed,
        CursorIcon::NotAllowed => MouseCursor::NotAllowed,
        CursorIcon::AllScroll => MouseCursor::AllScroll,
        CursorIcon::ResizeHorizontal => MouseCursor::EwResize,
        CursorIcon::ResizeNeSw => MouseCursor::NeswResize,
        CursorIcon::ResizeNwSe => MouseCursor::NwseResize,
        CursorIcon::ResizeVertical => MouseCursor::NsResize,
        CursorIcon::ResizeEast => MouseCursor::EResize,
        CursorIcon::ResizeSouthEast => MouseCursor::SeResize,
        CursorIcon::ResizeSouth => MouseCursor::SResize,
        CursorIcon::ResizeSouthWest => MouseCursor::SwResize,
        CursorIcon::ResizeWest => MouseCursor::WResize,
        CursorIcon::ResizeNorthWest => MouseCursor::NwResize,
        CursorIcon::ResizeNorth => MouseCursor::NResize,
        CursorIcon::ResizeNorthEast => MouseCursor::NeResize,
        CursorIcon::ResizeColumn => MouseCursor::ColResize,
        CursorIcon::ResizeRow => MouseCursor::RowResize,
        CursorIcon::ZoomIn => MouseCursor::ZoomIn,
        CursorIcon::ZoomOut => MouseCursor::ZoomOut,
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

    /// The egui key for the key that types `text` at `code`, nothing held.
    fn typing(text: &str, code: Code) -> Option<egui::Key> {
        egui_key(&Key::Character(text.to_owned()), code, &Modifiers::NONE)
    }

    /// The egui key for the key named `named` at `code`, nothing held.
    fn named(named: NamedKey, code: Code) -> Option<egui::Key> {
        egui_key(&Key::Named(named), code, &Modifiers::NONE)
    }

    /// The modifiers of an edit shortcut, as the window has them: Ctrl on Windows and Linux, ⌘ on macOS.
    fn command() -> Modifiers {
        Modifiers {
            ctrl: cfg!(not(target_os = "macos")),
            mac_cmd: cfg!(target_os = "macos"),
            command: true,
            ..Modifiers::NONE
        }
    }

    /// The modifiers the window has with AltGr held on Windows, Ctrl and Alt, which Linux takes as Windows does, or on
    /// macOS with Option, which types characters as AltGr does.
    fn alt_graph() -> Modifiers {
        Modifiers {
            alt: true,
            ctrl: cfg!(not(target_os = "macos")),
            command: cfg!(not(target_os = "macos")),
            ..Modifiers::NONE
        }
    }

    /// The egui event of a press of the key that types `text` at `code`, `modifiers` held.
    fn pressing(text: &str, code: Code, modifiers: Modifiers) -> Option<egui::Event> {
        key_event(
            &KeyboardEvent::key_down(Key::Character(text.to_owned()), code),
            modifiers,
        )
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
    }

    #[test]
    fn a_key_egui_has_no_name_for_is_the_egui_key_at_its_place_as_a_shortcut_only() {
        // Cyrillic and Korean letters, on the key where C is.
        let shortcut =
            |text: &str| egui_key(&Key::Character(text.to_owned()), Code::KeyC, &command());
        assert_eq!(shortcut("с"), Some(egui::Key::C));
        assert_eq!(shortcut("ㅊ"), Some(egui::Key::C));
        // Typed as text, a letter is no hotkey.
        assert_eq!(typing("с", Code::KeyC), None);
        assert_eq!(typing("ㅊ", Code::KeyC), None);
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
    fn a_character_typed_with_alt_graph_is_no_shortcut_and_a_shortcut_on_any_layout_is_one() {
        // Polish AltGr-A types "ą": no Ctrl-A, which would select the field's text for the "ą" to replace.
        assert_eq!(pressing("ą", Code::KeyA, alt_graph()), None);
        assert_eq!(pressing("ś", Code::KeyS, alt_graph()), None);
        // Ctrl-A, or ⌘-A, on a Russian keyboard is still the shortcut, its place given too.
        assert_eq!(
            pressing("ф", Code::KeyA, command()),
            Some(egui::Event::Key {
                key: egui::Key::A,
                physical_key: Some(egui::Key::A),
                pressed: true,
                repeat: false,
                modifiers: command(),
            })
        );
        // On AZERTY the key where Q is types A, and is A.
        assert!(matches!(
            pressing("a", Code::KeyQ, command()),
            Some(egui::Event::Key {
                key: egui::Key::A,
                physical_key: Some(egui::Key::Q),
                ..
            })
        ));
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
    fn the_keys_still_held_are_released_once_each() {
        let held = KeysHeld::default();
        let repeated = RawKey {
            repeat: true,
            ..RawKey::new("KeyA", "a", true)
        };
        for key in [
            RawKey::new("KeyA", "a", true),
            repeated,
            RawKey::new("KeyB", "b", true),
            RawKey::new("KeyB", "b", false),
        ] {
            held.follow(&key);
        }
        assert_eq!(held.release_all(), [RawKey::new("KeyA", "a", false)]);
        assert_eq!(held.release_all(), []);
    }

    #[test]
    fn every_cursor_egui_asks_for_but_a_context_menu_s_has_a_shape_of_its_own_or_a_hand_s() {
        for icon in egui::CursorIcon::ALL {
            let arrow = matches!(
                icon,
                egui::CursorIcon::Default | egui::CursorIcon::ContextMenu
            );
            assert_eq!(
                mouse_cursor(icon) == MouseCursor::Default,
                arrow,
                "{icon:?}"
            );
        }
        assert_eq!(mouse_cursor(egui::CursorIcon::None), MouseCursor::Hidden);
    }

    #[test]
    fn a_scroll_up_or_to_the_right_is_notches_above_0_whichever_way_the_system_scrolls() {
        let scrolled = |source, inverted| Scrolled {
            source,
            phase: TouchPhase::Move,
            inverted,
        };
        let wheel = || scrolled(MouseWheelSource::Wheel, false);
        let up = ScrollDelta::Lines { x: 0.0, y: 2.0 };
        assert_eq!(notches(up, &wheel(), false), vec2(0.0, 2.0));
        assert_eq!(notches(up, &wheel(), true), vec2(0.0, 2.0));
        // A trackpad's fingers, as many points as egui scrolls for a line.
        let line = egui::InputOptions::default().line_scroll_speed;
        let fingers = ScrollDelta::Pixels { x: 0.0, y: line };
        let trackpad = |inverted| scrolled(MouseWheelSource::Trackpad, inverted);
        assert_eq!(notches(fingers, &trackpad(false), false), vec2(0.0, 1.0));
        assert_eq!(notches(fingers, &trackpad(true), false), vec2(0.0, -1.0));
        let left_over = scrolled(MouseWheelSource::Momentum, false);
        assert_eq!(notches(fingers, &left_over, false), Vec2::ZERO);

        let sideways = ScrollDelta::Lines { x: 1.0, y: 0.0 };
        let right = if cfg!(target_os = "macos") { -1.0 } else { 1.0 };
        assert_eq!(notches(sideways, &wheel(), false), vec2(right, 0.0));
        #[cfg(target_os = "macos")]
        assert_eq!(notches(sideways, &wheel(), true), vec2(0.0, 1.0));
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
