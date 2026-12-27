//! Which of a synthesizer's voices plays which note. `VoiceAllocator` picks a voice for each note that starts, and says
//! which voices a note off, the sustain pedal or an expression is for; what the voices play is the plugin's own:
//!
//! ```
//! use plugframe::Message;
//! use plugframe::voices::VoiceAllocator;
//!
//! #[derive(Clone, Copy, Default)]
//! struct Voice {
//!     level: f32,
//!     releasing: bool,
//! }
//!
//! struct Synth {
//!     allocator: VoiceAllocator,
//!     voices: [Voice; 16],
//! }
//!
//! impl Synth {
//!     fn take(&mut self, message: Message<'_>) {
//!         let Self { allocator, voices } = self;
//!         let release = |voice: usize| voices[voice].releasing = true;
//!         match message {
//!             Message::NoteOn(note) => {
//!                 let voice = allocator.start(note).voice;
//!                 self.voices[voice] = Voice { level: note.velocity, releasing: false };
//!             }
//!             Message::NoteOff(note) => allocator.stop(note, release),
//!             Message::ControlChange { channel, controller: 64, value } => {
//!                 allocator.sustain(channel, value >= 0.5, release);
//!             }
//!             Message::ControlChange { channel, controller: 123, .. } => allocator.stop_all(channel, release),
//!             _ => {}
//!         }
//!     }
//! }
//!
//! let mut synth = Synth { allocator: VoiceAllocator::new(16), voices: Default::default() };
//! synth.take(Message::NoteOn(plugframe::Note::new(0, 60, 0.5)));
//! assert_eq!(synth.voices[0].level, 0.5);
//! ```
//!
//! As a voice's release ends, the plugin frees it (`VoiceAllocator::free`).

use crate::event::Note;

const CHANNELS: u8 = 16;
/// Bounds the storage and the scan for a free voice while allowing 32 notes per MIDI key on every channel.
const MAX_VOICES: usize = CHANNELS as usize * 128 * 32;

/// How far a voice's note is, in the order in which a note that finds no voice free takes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    /// It ended, and its release sounds.
    Released,
    /// It ended, and the sustain pedal holds it.
    Sustained,
    /// Its key is down.
    Held,
}

/// A note on a voice.
#[derive(Debug, Clone, Copy)]
struct Playing {
    note: Note,
    stage: Stage,
    /// When it started, among the notes: the lowest is the oldest.
    started: u64,
}

impl Playing {
    /// Whether it is the note `id`, or a note of `key` on `channel` where either has no id, as MIDI names notes.
    fn is(&self, id: Option<u32>, channel: u8, key: u8) -> bool {
        match (id, self.note.id) {
            (Some(id), Some(own)) => id == own,
            _ => self.note.channel == channel && self.note.key == key,
        }
    }
}

/// The voice a note got.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Started {
    /// The voice's index.
    pub voice: usize,
    /// The note it played until then, which gave it up; `None` for a voice that was free.
    pub taken: Option<Note>,
}

/// Which of a synthesizer's voices plays which note. The voices themselves are the plugin's: this names them by index,
/// from 0.
///
/// A voice is free until a note starts on it, and again once the plugin frees it (`free`), as the note's release ended.
/// A note is named by its id, or, where it or what names it has none, by its key and its channel, which every note of
/// the key on the channel is then. Construct and clone the allocator off the audio thread, as both allocate.
/// Its other methods can run on the audio thread.
#[derive(Debug, Clone)]
pub struct VoiceAllocator {
    voices: Box<[Option<Playing>]>,
    /// How many of the voices, from the first, notes start on.
    limit: usize,
    /// How many notes started.
    started: u64,
    /// The channels whose sustain pedal is down, a bit each.
    pedals: u16,
}

impl VoiceAllocator {
    /// Allocates `voices` free voices, clamped to the range 1 to 65,536.
    pub fn new(voices: usize) -> Self {
        let voices = voices.clamp(1, MAX_VOICES);
        Self {
            voices: vec![None; voices].into_boxed_slice(),
            limit: voices,
            started: 0,
            pedals: 0,
        }
    }

    /// Starts notes on the first `voices` voices alone, as a polyphony setting has it: at least one, and no more than
    /// there are. Notes playing on the voices past them go on until they end.
    pub fn set_limit(&mut self, voices: usize) {
        self.limit = voices.clamp(1, self.voices.len());
    }

    /// Starts `note`, on a free voice, or else on the one whose note started first among those released, or else among
    /// those that only the sustain pedal holds, or else among those held.
    pub fn start(&mut self, note: Note) -> Started {
        let voices = &mut self.voices[..self.limit];
        let voice = voices
            .iter()
            .position(Option::is_none)
            .or_else(|| {
                (0..voices.len()).min_by_key(|&voice| {
                    voices[voice].map(|playing| (playing.stage, playing.started))
                })
            })
            .unwrap_or(0);
        let taken = voices[voice].replace(Playing {
            note,
            stage: Stage::Held,
            started: self.started,
        });
        self.started += 1;
        Started {
            voice,
            taken: taken.map(|playing| playing.note),
        }
    }

    /// Ends the notes `note` names, and calls `release` with the voice of each; those of a channel whose sustain pedal is
    /// down wait for it to come up (`sustain`).
    pub fn stop(&mut self, note: Note, release: impl FnMut(usize)) {
        self.end(
            |playing| playing.is(note.id, note.channel, note.key),
            release,
        );
    }

    /// Ends every note of `channel`, as MIDI's "all notes off", controller 123, does, and calls `release` with the voice
    /// of each. The sustain pedal holds them as it does those of note offs.
    pub fn stop_all(&mut self, channel: u8, release: impl FnMut(usize)) {
        self.end(|playing| playing.note.channel == channel, release);
    }

    /// Puts the sustain pedal of `channel`, controller 64, `down` or up, and as it comes up calls `release` with the voice
    /// of each note that ended while it was down.
    pub fn sustain(&mut self, channel: u8, down: bool, release: impl FnMut(usize)) {
        if down {
            self.pedals |= pedal(channel);
        } else {
            self.pedals &= !pedal(channel);
            self.release(
                |playing| playing.stage == Stage::Sustained && playing.note.channel == channel,
                release,
            );
        }
    }

    /// Ends every note of `channel` whatever the sustain pedal, as MIDI's "all sound off", controller 120, does, and calls
    /// `silence` with the voice of each that is not free, those already released too, for the plugin to silence at once.
    pub fn silence(&mut self, channel: u8, silence: impl FnMut(usize)) {
        self.release(|playing| playing.note.channel == channel, silence);
    }

    /// Frees `voice`, as its note's release ended.
    pub fn free(&mut self, voice: usize) {
        if let Some(voice) = self.voices.get_mut(voice) {
            *voice = None;
        }
    }

    /// Frees every voice and puts every pedal up, as a processor's reset does. The limit stays.
    pub fn clear(&mut self) {
        self.voices.fill(None);
        self.pedals = 0;
    }

    /// The note `voice` plays, held or released; `None` for a free one.
    pub fn note(&self, voice: usize) -> Option<Note> {
        Some((*self.voices.get(voice)?)?.note)
    }

    /// Whether `voice` plays a note that is not released: its key is down, or the sustain pedal holds it.
    pub fn is_held(&self, voice: usize) -> bool {
        matches!(self.voices.get(voice), Some(Some(playing)) if playing.stage != Stage::Released)
    }

    /// The voices of the note `id`, or of every note of `key` on `channel` where either has no id, held or released: those
    /// an expression is for (`NoteExpression`).
    pub fn of_note(
        &self,
        id: Option<u32>,
        channel: u8,
        key: u8,
    ) -> impl Iterator<Item = usize> + '_ {
        self.each(move |playing| playing.is(id, channel, key))
    }

    /// The voices of the notes of `channel`, held or released: those its pitch bend is for.
    pub fn of_channel(&self, channel: u8) -> impl Iterator<Item = usize> + '_ {
        self.each(move |playing| playing.note.channel == channel)
    }

    /// The voices whose notes are `which`.
    fn each(&self, which: impl Fn(&Playing) -> bool) -> impl Iterator<Item = usize> {
        self.voices
            .iter()
            .enumerate()
            .filter(move |(_, playing)| playing.as_ref().is_some_and(&which))
            .map(|(voice, _)| voice)
    }

    /// Ends the notes held that are `which`: each is released, or waits for its channel's pedal.
    fn end(&mut self, which: impl Fn(&Playing) -> bool, release: impl FnMut(usize)) {
        let pedals = self.pedals;
        for playing in self.voices.iter_mut().flatten() {
            if playing.stage == Stage::Held && which(playing) {
                playing.stage = Stage::Sustained;
            }
        }
        self.release(
            |playing| {
                playing.stage == Stage::Sustained && pedals & pedal(playing.note.channel) == 0
            },
            release,
        );
    }

    /// Releases the notes that are `which`, and calls `release` with the voice of each.
    fn release(&mut self, which: impl Fn(&Playing) -> bool, mut release: impl FnMut(usize)) {
        for (voice, playing) in self.voices.iter_mut().enumerate() {
            if let Some(playing) = playing
                && which(playing)
            {
                playing.stage = Stage::Released;
                release(voice);
            }
        }
    }
}

/// The bit of `channel`'s pedal; none of a channel there is not.
fn pedal(channel: u8) -> u16 {
    if channel < CHANNELS { 1 << channel } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(channel: u8, key: u8) -> Note {
        Note::new(channel, key, 1.0)
    }

    /// `voices` voices, a note of channel 0 on each, from key 60 up.
    fn full(voices: usize) -> VoiceAllocator {
        let mut allocator = VoiceAllocator::new(voices);
        for (voice, key) in (0..voices).zip(60..) {
            let started = allocator.start(note(0, key));
            assert_eq!((started.voice, started.taken), (voice, None));
        }
        allocator
    }

    /// The voices `end` releases, in order.
    fn released(end: impl FnOnce(&mut dyn FnMut(usize))) -> Vec<usize> {
        let mut released = Vec::new();
        end(&mut |voice| released.push(voice));
        released
    }

    #[test]
    fn a_note_takes_a_released_voice_then_one_the_pedal_holds_then_the_oldest() {
        let mut allocator = full(4);
        allocator.stop(note(0, 63), |_| {});
        allocator.sustain(0, true, |_| {});
        allocator.stop(note(0, 62), |_| {});
        for (key, voice, taken) in [
            (70, 3, 63),
            (71, 2, 62),
            (72, 0, 60),
            (73, 1, 61),
            (74, 3, 70),
        ] {
            let started = allocator.start(note(0, key));
            assert_eq!(
                (started.voice, started.taken.map(|note| note.key)),
                (voice, Some(taken))
            );
        }
        allocator.free(2);
        let started = allocator.start(note(0, 75));
        assert_eq!(
            (started.voice, started.taken),
            (2, None),
            "a free voice first"
        );
    }

    #[test]
    fn past_the_limit_no_voice_starts_and_those_playing_go_on() {
        let mut allocator = full(4);
        allocator.set_limit(2);
        assert_eq!(allocator.start(note(0, 70)).voice, 0);
        allocator.free(3);
        assert_eq!(allocator.start(note(0, 71)).voice, 1, "voice 3 is past it");
        assert_eq!(allocator.note(2), Some(note(0, 62)));
        assert_eq!(
            released(|release| allocator.stop(note(0, 62), release)),
            [2]
        );
        // As few as one, and no more than there are.
        allocator.set_limit(0);
        assert_eq!(allocator.start(note(0, 72)).voice, 0);
        allocator.set_limit(100);
        assert_eq!(allocator.start(note(0, 73)).voice, 3);
        assert_eq!(VoiceAllocator::new(0).start(note(0, 60)).voice, 0);
        let mut many = VoiceAllocator::new(usize::MAX);
        assert_eq!(many.voices.len(), MAX_VOICES);
        assert_eq!(many.start(note(0, 60)).voice, 0);
    }

    #[test]
    fn a_note_off_ends_the_note_of_its_id_or_every_note_of_its_key() {
        let playing = || {
            let mut allocator = VoiceAllocator::new(8);
            allocator.start(note(0, 60).with_id(1));
            allocator.start(note(0, 60).with_id(2));
            allocator.start(note(0, 60));
            allocator.start(note(1, 60));
            allocator.start(note(0, 61));
            allocator
        };
        for (off, voices) in [
            // The note without an id is any of its key.
            (note(0, 60).with_id(2), &[1, 2][..]),
            (note(0, 60), &[0, 1, 2]),
            (note(1, 60), &[3]),
            (note(2, 60), &[]),
        ] {
            let mut allocator = playing();
            assert_eq!(
                allocator
                    .of_note(off.id, off.channel, off.key)
                    .collect::<Vec<_>>(),
                voices,
                "{off:?}"
            );
            assert_eq!(released(|release| allocator.stop(off, release)), voices);
            assert_eq!(released(|release| allocator.stop(off, release)), [], "once");
        }
    }

    #[test]
    fn the_pedal_holds_its_channel_s_notes_that_ended_until_it_comes_up() {
        let mut allocator = VoiceAllocator::new(8);
        for (channel, key) in [(0, 60), (0, 61), (1, 60), (0, 62)] {
            allocator.start(note(channel, key));
        }
        assert_eq!(released(|release| allocator.sustain(0, true, release)), []);
        assert_eq!(released(|release| allocator.stop(note(0, 60), release)), []);
        assert!(allocator.is_held(0));
        assert_eq!(
            released(|release| allocator.stop(note(1, 60), release)),
            [2]
        );
        assert!(!allocator.is_held(2));
        assert_eq!(released(|release| allocator.sustain(1, false, release)), []);
        assert_eq!(
            released(|release| allocator.sustain(0, false, release)),
            [0]
        );
        assert!(allocator.is_held(1), "its key is down");
        // All notes off is held back too; all sound off is not, and reaches what is released.
        allocator.sustain(0, true, |_| {});
        assert_eq!(released(|release| allocator.stop_all(0, release)), []);
        assert_eq!(
            released(|release| allocator.sustain(0, false, release)),
            [1, 3]
        );
        allocator.sustain(0, true, |_| {});
        allocator.start(note(0, 64));
        assert_eq!(
            released(|release| allocator.silence(0, release)),
            [0, 1, 3, 4]
        );
        assert_eq!(released(|release| allocator.sustain(0, false, release)), []);
    }

    #[test]
    fn a_voice_has_its_note_until_it_is_freed() {
        let mut allocator = full(2);
        allocator.start(note(3, 40));
        allocator.stop(note(3, 40), |_| {});
        assert_eq!(allocator.note(0), Some(note(3, 40)));
        assert_eq!(allocator.of_channel(3).collect::<Vec<_>>(), [0]);
        allocator.free(0);
        assert_eq!(allocator.note(0), None);
        assert_eq!(allocator.of_channel(3).count(), 0);
        allocator.free(9);
        assert_eq!((allocator.note(9), allocator.is_held(9)), (None, false));
        allocator.sustain(0, true, |_| {});
        allocator.clear();
        assert_eq!(allocator.of_channel(0).count(), 0);
        allocator.start(note(0, 60));
        assert_eq!(
            released(|release| allocator.stop(note(0, 60), release)),
            [0]
        );
    }
}
