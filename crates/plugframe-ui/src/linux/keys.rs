//! Where a key is on the keyboard, as X11 and the input methods number it, as baseview gives a key's place by the name the
//! W3C gives it alone, and what it types as the keyboard is laid out.

use keyboard_types::{Code, Key, NamedKey};
use x11rb::protocol::xkb::{KeySymMap, KeyType};
use x11rb::protocol::xproto::KeyButMask;
use xkeysym::Keysym;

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

/// The keysym of a key whose keysyms are `symbols`, of the kinds in `types`, struck with `state`, the modifiers held and
/// the layout chosen; none where it has none.
pub(super) fn symbol(types: &[KeyType], symbols: &KeySymMap, state: KeyButMask) -> Option<u32> {
    let state = u16::from(state);
    let layout = layout(symbols.group_info, state >> 13 & 0b11)?;
    let kind = types.get(usize::from(*symbols.kt_index.get(layout)?))?;
    let mask = u16::from(kind.mods_mask);
    let entry = kind
        .map
        .iter()
        .position(|entry| entry.active && u16::from(entry.mods_mask) == state & mask);
    let level = entry
        .and_then(|at| kind.map.get(at))
        .map_or(0, |entry| usize::from(entry.level));
    let preserved = entry
        .and_then(|at| kind.preserve.get(at))
        .map_or(0, |preserved| u16::from(preserved.mask));
    let symbol = *symbols
        .syms
        .get(layout * usize::from(symbols.width) + level)
        .filter(|&&symbol| symbol != x11rb::NO_SYMBOL)?;
    // Caps Lock makes a capital of what a kind of key that leaves it out, or preserves it, gives.
    let lock = u16::from(KeyButMask::LOCK);
    let capital = (state & lock != 0 && mask & !preserved & lock == 0)
        .then(|| capital(symbol))
        .flatten();
    Some(capital.unwrap_or(symbol))
}

/// The layout a key gives for the one `chosen`, by its `group_info`: how many it has, and what it does with one it does
/// not have. None for a key without any.
fn layout(group_info: u8, chosen: u16) -> Option<usize> {
    /// What a key does with a layout beyond its own: it takes its last, or the one named, or counts on from the first.
    const CLAMPS: u8 = 0x40;
    const REDIRECTS: u8 = 0x80;
    let count = usize::from(group_info & 0x0F);
    let chosen = usize::from(chosen);
    if chosen < count {
        return Some(chosen);
    }
    let last = count.checked_sub(1)?;
    Some(if group_info & REDIRECTS != 0 {
        let named = usize::from(group_info >> 4 & 0b11);
        if named < count { named } else { 0 }
    } else if group_info & CLAMPS != 0 {
        last
    } else {
        chosen % count
    })
}

/// The keysym of the capital of the letter `symbol` types; none for one that types no letter with a capital.
fn capital(symbol: u32) -> Option<u32> {
    let letter = Keysym::new(symbol).key_char()?;
    let mut capital = letter.to_uppercase();
    match (capital.next(), capital.next()) {
        (Some(capital), None) if capital != letter => Some(Keysym::from_char(capital).raw()),
        _ => None,
    }
}

/// What a key with the keysym `symbol`, struck to type, is: the character it types, or the name of one that types none by
/// itself.
pub(super) fn typed(symbol: u32) -> Key {
    /// The keysyms of the accents that wait for their letter.
    const DEAD: std::ops::RangeInclusive<u32> =
        xkeysym::key::dead_grave..=xkeysym::key::dead_longsolidusoverlay;
    if DEAD.contains(&symbol) {
        return Key::Named(NamedKey::Dead);
    }
    match Keysym::new(symbol).key_char() {
        Some(character) if !character.is_control() => Key::Character(character.to_string()),
        _ => Key::Named(NamedKey::Unidentified),
    }
}

#[cfg(test)]
mod tests {
    use x11rb::protocol::xkb::{KTMapEntry, ModDef};
    use x11rb::protocol::xproto::ModMask;

    use super::*;

    const SHIFT: ModMask = ModMask::SHIFT;
    const LOCK: ModMask = ModMask::LOCK;
    const ALT_GR: ModMask = ModMask::M5;

    /// A kind of key whose level is that of the modifiers `levels` names it for, the first for any other.
    fn kind(mods_mask: ModMask, levels: &[(ModMask, u8)]) -> KeyType {
        let map = levels.iter().map(|&(mods_mask, level)| KTMapEntry {
            active: true,
            mods_mask,
            level,
            mods_mods: mods_mask,
            mods_vmods: 0_u16.into(),
        });
        KeyType {
            mods_mask,
            mods_mods: mods_mask,
            mods_vmods: 0_u16.into(),
            num_levels: 4,
            has_preserve: false,
            map: map.collect(),
            preserve: Vec::new(),
        }
    }

    /// The modifiers `held` with the layout `layout` chosen.
    fn state(held: ModMask, layout: u16) -> KeyButMask {
        (u16::from(held) | layout << 13).into()
    }

    #[test]
    fn a_key_has_the_keysym_of_the_layout_chosen_and_the_modifiers_held() {
        let types = [
            kind(SHIFT | LOCK, &[(SHIFT, 1), (LOCK, 1)]),
            kind(
                SHIFT | ALT_GR,
                &[(SHIFT, 1), (ALT_GR, 2), (SHIFT | ALT_GR, 3)],
            ),
        ];
        // The key right of L on a US, a Russian and a German keyboard, each layout as wide as the widest.
        let symbols = |out_of_range: u8| KeySymMap {
            kt_index: [0, 0, 1, 0],
            group_info: 3 | out_of_range,
            width: 4,
            syms: [
                [0x3b, 0x3a, 0, 0],
                [0x6d6, 0x6f6, 0, 0],
                [0xf6, 0xd6, 0xfe59, 0xfe60],
            ]
            .concat(),
        };
        let (wraps, clamps, to_the_second) = (0, 0x40, 0x80 | 1 << 4);
        for (out_of_range, held, layout, expected) in [
            (wraps, ModMask::default(), 0, 0x3b),
            (wraps, SHIFT, 0, 0x3a),
            (wraps, ModMask::CONTROL, 0, 0x3b),
            (wraps, ModMask::default(), 1, 0x6d6),
            (wraps, LOCK, 1, 0x6f6),
            // Shift and Caps Lock make up for each other.
            (wraps, SHIFT | LOCK, 1, 0x6d6),
            (wraps, ALT_GR, 2, 0xfe59),
            (wraps, SHIFT | ALT_GR, 2, 0xfe60),
            // Caps Lock is no part of this key's kind.
            (wraps, LOCK, 2, 0xd6),
            (wraps, ModMask::default(), 3, 0x3b),
            (clamps, ModMask::default(), 3, 0xf6),
            (to_the_second, ModMask::default(), 3, 0x6d6),
        ] {
            assert_eq!(
                symbol(&types, &symbols(out_of_range), state(held, layout)),
                Some(expected),
                "{held:?} {layout}"
            );
        }
        // AltGr on a key of two levels leaves it as it is, and a level without a keysym gives none.
        assert_eq!(
            symbol(&types, &symbols(wraps), state(ALT_GR, 0)),
            Some(0x3b)
        );
        let none = KeySymMap {
            group_info: 0,
            syms: Vec::new(),
            ..symbols(wraps)
        };
        assert_eq!(symbol(&types, &none, state(SHIFT, 0)), None);
        // A kind that has a level for Caps Lock, but with AltGr leaves it to make the capital.
        let preserves = |mask| ModDef {
            mask,
            ..ModDef::default()
        };
        let types = [KeyType {
            has_preserve: true,
            preserve: [ModMask::default(), ModMask::default(), LOCK]
                .map(preserves)
                .into(),
            ..kind(LOCK | ALT_GR, &[(LOCK, 1), (ALT_GR, 2), (LOCK | ALT_GR, 2)])
        }];
        let letter = KeySymMap {
            kt_index: [0; 4],
            group_info: 1,
            width: 3,
            syms: vec![0x61, 0x41, 0xe6],
        };
        for (held, expected) in [(LOCK, 0x41), (ALT_GR, 0xe6), (LOCK | ALT_GR, 0xc6)] {
            assert_eq!(
                symbol(&types, &letter, state(held, 0)),
                Some(expected),
                "{held:?}"
            );
        }
    }

    #[test]
    fn a_keysym_types_its_character_and_an_accent_that_waits_is_a_dead_key() {
        assert_eq!(typed(0x61), Key::Character("a".to_owned()));
        assert_eq!(typed(0x6c6), Key::Character("ф".to_owned()));
        assert_eq!(typed(0x0100_314e), Key::Character("ㅎ".to_owned()));
        assert_eq!(typed(0xfe51), Key::Named(NamedKey::Dead));
        // The key that chooses the third level.
        assert_eq!(typed(0xfe03), Key::Named(NamedKey::Unidentified));
    }
}
