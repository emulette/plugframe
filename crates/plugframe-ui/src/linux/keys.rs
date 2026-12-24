//! Where a key is on the keyboard, as X11 and the input methods number it: baseview gives a key's place by the name the
//! W3C gives it alone.

use keyboard_types::Code;

/// The X11 keycode of the key at `code`; none for a key without a known place.
pub(super) fn keycode(code: Code) -> Option<u8> {
    Some(match code {
        Code::Escape => 9,
        Code::Digit1 => 10,
        Code::Digit2 => 11,
        Code::Digit3 => 12,
        Code::Digit4 => 13,
        Code::Digit5 => 14,
        Code::Digit6 => 15,
        Code::Digit7 => 16,
        Code::Digit8 => 17,
        Code::Digit9 => 18,
        Code::Digit0 => 19,
        Code::Minus => 20,
        Code::Equal => 21,
        Code::Backspace => 22,
        Code::Tab => 23,
        Code::KeyQ => 24,
        Code::KeyW => 25,
        Code::KeyE => 26,
        Code::KeyR => 27,
        Code::KeyT => 28,
        Code::KeyY => 29,
        Code::KeyU => 30,
        Code::KeyI => 31,
        Code::KeyO => 32,
        Code::KeyP => 33,
        Code::BracketLeft => 34,
        Code::BracketRight => 35,
        Code::Enter => 36,
        Code::ControlLeft => 37,
        Code::KeyA => 38,
        Code::KeyS => 39,
        Code::KeyD => 40,
        Code::KeyF => 41,
        Code::KeyG => 42,
        Code::KeyH => 43,
        Code::KeyJ => 44,
        Code::KeyK => 45,
        Code::KeyL => 46,
        Code::Semicolon => 47,
        Code::Quote => 48,
        Code::Backquote => 49,
        Code::ShiftLeft => 50,
        Code::Backslash => 51,
        Code::KeyZ => 52,
        Code::KeyX => 53,
        Code::KeyC => 54,
        Code::KeyV => 55,
        Code::KeyB => 56,
        Code::KeyN => 57,
        Code::KeyM => 58,
        Code::Comma => 59,
        Code::Period => 60,
        Code::Slash => 61,
        Code::ShiftRight => 62,
        Code::NumpadMultiply => 63,
        Code::AltLeft => 64,
        Code::Space => 65,
        Code::CapsLock => 66,
        Code::F1 => 67,
        Code::F2 => 68,
        Code::F3 => 69,
        Code::F4 => 70,
        Code::F5 => 71,
        Code::F6 => 72,
        Code::F7 => 73,
        Code::F8 => 74,
        Code::F9 => 75,
        Code::F10 => 76,
        Code::NumLock => 77,
        Code::ScrollLock => 78,
        Code::Numpad7 => 79,
        Code::Numpad8 => 80,
        Code::Numpad9 => 81,
        Code::NumpadSubtract => 82,
        Code::Numpad4 => 83,
        Code::Numpad5 => 84,
        Code::Numpad6 => 85,
        Code::NumpadAdd => 86,
        Code::Numpad1 => 87,
        Code::Numpad2 => 88,
        Code::Numpad3 => 89,
        Code::Numpad0 => 90,
        Code::NumpadDecimal => 91,
        Code::IntlBackslash => 94,
        Code::F11 => 95,
        Code::F12 => 96,
        Code::IntlRo => 97,
        Code::Convert => 100,
        Code::KanaMode => 101,
        Code::NonConvert => 102,
        Code::NumpadEnter => 104,
        Code::ControlRight => 105,
        Code::NumpadDivide => 106,
        Code::PrintScreen => 107,
        Code::AltRight => 108,
        Code::Home => 110,
        Code::ArrowUp => 111,
        Code::PageUp => 112,
        Code::ArrowLeft => 113,
        Code::ArrowRight => 114,
        Code::End => 115,
        Code::ArrowDown => 116,
        Code::PageDown => 117,
        Code::Insert => 118,
        Code::Delete => 119,
        Code::NumpadEqual => 125,
        Code::Pause => 127,
        Code::NumpadComma => 129,
        Code::Lang1 => 130,
        Code::Lang2 => 131,
        Code::IntlYen => 132,
        Code::MetaLeft => 133,
        Code::MetaRight => 134,
        Code::ContextMenu => 135,
        _ => return None,
    })
}

/// The keysym that types `character`, as X11 numbers them.
pub(super) fn keysym(character: char) -> u32 {
    /// What Unicode's characters are over, beyond Latin-1's, whose keysyms are their own numbers.
    const UNICODE: u32 = 0x0100_0000;
    match u32::from(character) {
        latin @ (0x20..=0x7E | 0xA0..=0xFF) => latin,
        other => UNICODE | other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_character_beyond_latin_1_types_by_its_unicode_number() {
        assert_eq!(keysym('a'), 0x61);
        assert_eq!(keysym('é'), 0xE9);
        assert_eq!(keysym('ㅎ'), 0x0100_314E);
    }
}
