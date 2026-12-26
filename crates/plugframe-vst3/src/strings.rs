//! The fixed-size strings VST3 structures hold: UTF-8 `char8` arrays and UTF-16 `TChar` arrays, both nul-terminated.
//! A text cut to fit is cut between characters, so that a host never reads half of one. And the texts of a host's
//! attribute list.

use std::ffi::c_char;

use vst3::ComRef;
use vst3::Steinberg::Vst::{IAttributeList, IAttributeListTrait, TChar};
use vst3::Steinberg::{kResultOk, kResultTrue};

/// The longest text read of an attribute list, in UTF-16 units, its nul among them: the room the SDK asks for a file's
/// path, the longest of them.
const TEXT_UNITS: usize = 1_024;

/// Copies `text` into `target` as UTF-8, its whole characters that fit with its terminating nul.
pub(super) fn copy_utf8(text: &str, target: &mut [c_char]) {
    let Some((last, room)) = target.split_last_mut() else {
        return;
    };
    let length = text
        .char_indices()
        .map(|(start, character)| start + character.len_utf8())
        .take_while(|&end| end <= room.len())
        .last()
        .unwrap_or(0);
    for (to, from) in room.iter_mut().zip(&text.as_bytes()[..length]) {
        *to = *from as c_char;
    }
    if let Some(end) = room.get_mut(length) {
        *end = 0;
    }
    *last = 0;
}

/// Copies `text` into `target` as UTF-16, its whole characters that fit with its terminating nul.
pub(super) fn copy_utf16(text: &str, target: &mut [TChar]) {
    let Some((last, room)) = target.split_last_mut() else {
        return;
    };
    let mut length = 0;
    for character in text.chars() {
        let mut units = [0; 2];
        let units = character.encode_utf16(&mut units);
        let Some(to) = room.get_mut(length..length + units.len()) else {
            break;
        };
        to.copy_from_slice(units);
        length += units.len();
    }
    if let Some(end) = room.get_mut(length) {
        *end = 0;
    }
    *last = 0;
}

/// The UTF-8 text in `bytes` up to its nul.
#[cfg(test)]
pub(super) fn read_utf8(bytes: &[c_char]) -> String {
    let text: Vec<u8> = bytes
        .iter()
        .map(|&byte| byte as u8)
        .take_while(|&byte| byte != 0)
        .collect();
    String::from_utf8_lossy(&text).into_owned()
}

/// The text in `units` up to its nul.
pub(super) fn read_utf16(units: &[TChar]) -> String {
    let length = units
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..length])
}

/// The text `list` holds at `key`, the SDK's nul-terminated constant, if it holds any.
pub(super) fn text(list: &ComRef<'_, IAttributeList>, key: *const c_char) -> Option<String> {
    let mut units = [0 as TChar; TEXT_UNITS];
    // SAFETY: the key is nul-terminated, and the buffer holds as many bytes as are given.
    let result = unsafe { list.getString(key, units.as_mut_ptr(), size_of_val(&units) as u32) };
    (result == kResultOk || result == kResultTrue).then(|| read_utf16(&units))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_cut_to_fit_keeps_whole_characters() {
        let mut ascii = [1 as c_char; 4];
        copy_utf8("Gain", &mut ascii);
        assert_eq!(ascii, [b'G', b'a', b'i', 0].map(|byte| byte as c_char));
        let mut utf8 = [1 as c_char; 5];
        copy_utf8("게인", &mut utf8);
        assert_eq!(&utf8[..4], [0xEA, 0xB2, 0x8C, 0].map(|byte| byte as c_char));
        let mut utf16 = [1; 3];
        copy_utf16("a🎚", &mut utf16);
        assert_eq!(utf16, [u16::from(b'a'), 0, 0]);
    }
}
