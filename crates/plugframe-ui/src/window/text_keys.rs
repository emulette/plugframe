//! The keys Windows translates into the characters they type. baseview reads what a key types from the keyboard's
//! layout, by Shift and AltGr alone: Caps Lock, and an accent waiting for its letter, are in what the system makes of
//! the key.

/// Whether the key of the virtual key code `key` types a character, `ctrl` and `alt` held or not, on some layout: the
/// space bar, the digits, the letters, the numeric keypad's keys and those each layout gives its own characters. With
/// Ctrl it is a shortcut, unless with Alt too, as Windows sends AltGr. A key that names what it does, as Backspace,
/// types none, though the system makes a control character of it.
pub(crate) fn types_text(key: usize, ctrl: bool, alt: bool) -> bool {
    let of_text = matches!(
        key,
        0x20 | 0x30..=0x39
            | 0x41..=0x5A
            | 0x60..=0x6B
            | 0x6D..=0x6F
            | 0xBA..=0xC2
            | 0xDB..=0xDF
            | 0xE1..=0xE4
    );
    of_text && (!ctrl || alt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_types_text_unless_it_is_a_shortcut_or_names_what_it_does() {
        const LETTER: usize = 0x41;
        // The space bar, a digit, the keypad's 1, and the keys of ; and ' on a US keyboard, the latter an accent on
        // others.
        for key in [LETTER, 0x20, 0x36, 0x61, 0xBA, 0xDE] {
            assert!(types_text(key, false, false), "{key:#x}");
        }
        // Backspace, Tab, Enter, Shift, Caps Lock, Esc, the left arrow, Delete, F1, and what an input method takes.
        for key in [
            0x08, 0x09, 0x0D, 0x10, 0x14, 0x1B, 0x25, 0x2E, 0x70, 0xE5, 0xE7,
        ] {
            assert!(!types_text(key, false, false), "{key:#x}");
        }
        assert!(!types_text(LETTER, true, false), "a shortcut");
        assert!(types_text(LETTER, true, true), "AltGr");
    }
}
