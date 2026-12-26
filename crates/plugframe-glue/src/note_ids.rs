//! The ids of the notes a host starts through the Audio Unit's music device calls, which it ends them by. AudioToolbox
//! asks for an id of each note's own, as two notes may be of one key and pitches a fraction apart, that is neither 0
//! nor `u32::MAX`.
//!
//! An id holds the note's key and channel, so that ending the note needs nothing kept of it: from the lowest bit on the
//! key in 7, the channel in 4 and a serial number in 21.

use std::sync::atomic::{AtomicU32, Ordering};

const KEY_BITS: u32 = 7;
const CHANNEL_BITS: u32 = 4;
const SERIAL_SHIFT: u32 = KEY_BITS + CHANNEL_BITS;
/// The last serial number, after which they go round to 1: one less than all 21 bits set, so that no id is `u32::MAX`.
/// None is 0, so that no id is 0.
const LAST_SERIAL: u32 = (u32::MAX >> SERIAL_SHIFT) - 1;

/// Gives an instance's notes their ids: two of the same id are `LAST_SERIAL` notes apart.
#[derive(Debug, Default)]
pub(crate) struct NoteIds {
    /// The serial number given last; 0 before any.
    last: AtomicU32,
}

impl NoteIds {
    /// The id of a new note of `key`, 0 to 127, on `channel`, 0 to 15. On any thread; allocates nothing.
    pub(crate) fn next(&self, channel: u8, key: u8) -> u32 {
        let after = |last: u32| last % LAST_SERIAL + 1;
        let last = self
            .last
            .update(Ordering::Relaxed, Ordering::Relaxed, after);
        pack(channel, key, after(last))
    }
}

fn pack(channel: u8, key: u8, serial: u32) -> u32 {
    debug_assert!(channel < 16 && key < 128 && (1..=LAST_SERIAL).contains(&serial));
    serial << SERIAL_SHIFT | u32::from(channel) << KEY_BITS | u32::from(key)
}

/// The channel and the key of the note of `id`; `None` for an id `NoteIds` gives no note.
pub(crate) fn note_of(id: u32) -> Option<(u8, u8)> {
    let key = (id & ((1 << KEY_BITS) - 1)) as u8;
    let channel = (id >> KEY_BITS & ((1 << CHANNEL_BITS) - 1)) as u8;
    (1..=LAST_SERIAL)
        .contains(&(id >> SERIAL_SHIFT))
        .then_some((channel, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_gives_its_note_back_and_is_neither_0_nor_all_ones() {
        for serial in [1, 2, LAST_SERIAL] {
            for (channel, key) in [(0, 0), (0, 127), (15, 0), (15, 127), (9, 60)] {
                let id = pack(channel, key, serial);
                assert_eq!(note_of(id), Some((channel, key)), "serial {serial}");
                assert!(id != 0 && id != u32::MAX);
            }
        }
    }

    #[test]
    fn an_id_no_note_is_given_names_none() {
        // A bare key, and the serial number past the last.
        for id in [0, 60, (1 << SERIAL_SHIFT) - 1, u32::MAX, u32::MAX - 127] {
            assert_eq!(note_of(id), None, "{id:#x}");
        }
    }

    #[test]
    fn notes_of_one_key_have_ids_apart_and_the_numbers_go_round_past_the_last() {
        let ids = NoteIds::default();
        assert_eq!(ids.next(3, 60), pack(3, 60, 1));
        assert_eq!(ids.next(3, 60), pack(3, 60, 2));
        ids.last.store(LAST_SERIAL - 1, Ordering::Relaxed);
        assert_eq!(ids.next(3, 60), pack(3, 60, LAST_SERIAL));
        assert_eq!(ids.next(3, 60), pack(3, 60, 1));
    }
}
