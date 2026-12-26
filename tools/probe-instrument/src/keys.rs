//! The editor's keyboard's way to the processor and back: the keys played on it, through a queue that is the
//! processor's own, and which notes sound, a bit for each key.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use plugframe::ring::{self, QueueReader, QueueWriter};
use plugframe::voices::VoiceAllocator;
use plugframe::{Message, Note};
use plugframe_ui::widgets::KeyPlayed;

use crate::VOICES;

/// How many keys the queue holds: more than a hand plays while a host waits between two blocks.
const QUEUE_KEYS: usize = 256;
/// The first id of the keyboard's notes, one for each key, past those hosts count from 0: a host's note of the same key
/// goes on as the keyboard's ends.
const FIRST_ID: u32 = 1 << 30;

/// What the editor and the processors share.
#[derive(Default)]
pub(crate) struct Keys {
    /// The queue to the last processor made; none before the first.
    played: Mutex<Option<QueueWriter<KeyPlayed>>>,
    /// The keys whose notes sound, the lower 64 first.
    sounding: [AtomicU64; 2],
}

impl Keys {
    /// The queue to a new processor, in place of the one before it. On the main thread.
    pub(crate) fn queue(&self) -> QueueReader<KeyPlayed> {
        let (writer, reader) = ring::queue(QUEUE_KEYS);
        *self.played.lock().unwrap_or_else(PoisonError::into_inner) = Some(writer);
        self.show(0);
        reader
    }

    /// Hands `played` to the processor. On the main thread.
    pub(crate) fn play(&self, played: KeyPlayed) {
        let mut writer = self.played.lock().unwrap_or_else(PoisonError::into_inner);
        if !writer.as_mut().is_some_and(|writer| writer.push(played)) {
            log::warn!("no processor takes the editor's key {}", played.key);
        }
    }

    /// The keys whose notes sound, a bit for each.
    pub(crate) fn sounding(&self) -> u128 {
        let [low, high] = &self.sounding;
        u128::from(low.load(Ordering::Relaxed)) | u128::from(high.load(Ordering::Relaxed)) << 64
    }

    /// Says which keys' notes sound, a bit for each.
    fn show(&self, keys: u128) {
        let [low, high] = &self.sounding;
        low.store(keys as u64, Ordering::Relaxed);
        high.store((keys >> 64) as u64, Ordering::Relaxed);
    }

    /// Says which notes `allocator` plays.
    pub(crate) fn show_notes(&self, allocator: &VoiceAllocator) {
        let notes = (0..VOICES).filter_map(|voice| allocator.note(voice));
        self.show(notes.fold(0, |keys, note| keys | 1 << (note.key & 0x7F)));
    }
}

/// The processor's end of the queue.
pub(crate) struct Played {
    queue: QueueReader<KeyPlayed>,
    /// The keys pressed on the keyboard and not released, a bit for each.
    held: u128,
}

impl Played {
    pub(crate) fn new(queue: QueueReader<KeyPlayed>) -> Self {
        Self { queue, held: 0 }
    }

    /// Gives `play` the notes played since the last block. Where `ends`, the keys held end first: the editor that was
    /// to release them closed, or the block starts over.
    pub(crate) fn take(&mut self, ends: bool, mut play: impl FnMut(Message<'_>)) {
        if ends {
            for key in (0..=127).filter(|key| self.held >> key & 1 == 1) {
                play(Message::NoteOff(note(key, 0.0)));
            }
            self.held = 0;
        }
        while let Some(KeyPlayed { key, velocity, .. }) = self.queue.pop() {
            let bit = 1 << (key & 0x7F);
            if let Some(velocity) = velocity {
                self.held |= bit;
                play(Message::NoteOn(note(key, velocity)));
            } else {
                self.held &= !bit;
                play(Message::NoteOff(note(key, 0.0)));
            }
        }
    }
}

/// The keyboard's note of `key`, on the first channel.
fn note(key: u8, velocity: f32) -> Note {
    let mut note = Note::new(0, key, velocity);
    note.id = Some(FIRST_ID + u32::from(key));
    note
}

#[cfg(test)]
mod tests {
    use plugframe::testing::TestHost;
    use plugframe::{PluginError, ProcessMode, Transport};

    use super::*;
    use crate::ProbeInstrument;

    #[test]
    fn a_key_of_the_editor_plays_until_it_is_released_or_the_editor_closes()
    -> Result<(), PluginError> {
        let host = TestHost::<ProbeInstrument>::new();
        host.activate(48_000.0, 64, ProcessMode::Realtime)?;
        host.set_editor_open(true);
        let keys = &host.plugin().keys;
        // The loudest sample of the next block, and the keys that sound.
        let process = || {
            let (mut left, mut right) = ([0.0_f32; 64], [0.0_f32; 64]);
            host.process(&mut [&mut left, &mut right], Transport::default());
            let loudest = left.iter().fold(0.0_f32, |most, at| most.max(at.abs()));
            (loudest, keys.sounding())
        };
        let press = |velocity| {
            let mut played = KeyPlayed::default();
            played.key = 60;
            played.velocity = velocity;
            keys.play(played);
        };
        assert_eq!(process(), (0.0, 0));

        press(Some(1.0));
        let (loudest, sounding) = process();
        assert!(loudest > 0.0);
        assert_eq!(sounding, 1 << 60);
        press(None);
        assert_eq!(process(), (0.0, 0));

        press(Some(1.0));
        assert_eq!(process().1, 1 << 60);
        host.set_editor_open(false);
        assert_eq!(process(), (0.0, 0));
        Ok(())
    }
}
