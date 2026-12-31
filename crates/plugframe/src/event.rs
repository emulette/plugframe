//! Notes and MIDI as a block holds them: the events the host gives a plugin that takes them, and those a plugin that
//! sends them gives the host, each at a frame of the block.
//!
//! A block's events are held in room made before processing starts, so that neither taking nor sending one allocates:
//! at most `MAX_BLOCK_EVENTS` events and `MAX_BLOCK_SYSEX` bytes of system exclusive data a block, either way. An event
//! past them is dropped and counted.

use std::fmt;
use std::ops::RangeInclusive;

use crate::articulation::Articulation;
use crate::harmony::{Chord, Scale};

/// The most events a block holds, the host's to the plugin and the plugin's to the host each. A choice of room: two for
/// each key of each MIDI channel, so that all of them can end and start again in one block, in 224 KiB a buffer.
pub const MAX_BLOCK_EVENTS: usize = 4096;
/// The most bytes of system exclusive data a block's events hold, the host's to the plugin and the plugin's to the host
/// each. A choice of room, over 20 seconds of what a MIDI 1.0 cable carries, 3125 bytes a second.
pub const MAX_BLOCK_SYSEX: usize = 64 * 1024;

/// A note, or a MIDI message, at a frame of a block.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Event<'a> {
    /// The frame it comes at, from the block's first.
    pub offset: usize,
    /// What it is.
    pub message: Message<'a>,
    /// Whether the user plays it now, as on a keyboard, rather than the host from its timeline. VST3 and CLAP hosts say
    /// so of the notes and MIDI they send as events, and are told so of a plugin's; false of all else: VST3's
    /// controllers, channel pressure and pitch bend, which come as parameter changes, everything in AU and AAX, which
    /// have no such flag, and the note offs plugframe itself ends notes with.
    pub live: bool,
    /// Which of the plugin's MIDI outputs an event it sends goes to, by its place in `Plugin::MIDI_OUTPUTS`; the first
    /// unless the plugin says another. 0 for every event a host gives.
    pub output: u8,
}

impl<'a> Event<'a> {
    /// `message` at frame `offset` of the block, not played live, for the first of the plugin's MIDI outputs.
    pub const fn new(offset: usize, message: Message<'a>) -> Self {
        Self {
            offset,
            message,
            live: false,
            output: 0,
        }
    }

    /// The event for the plugin's MIDI output at `output` in `Plugin::MIDI_OUTPUTS`.
    pub const fn with_output(mut self, output: u8) -> Self {
        self.output = output;
        self
    }
}

/// What an event says. Channels are 0 to 15, keys, controllers and programs 0 to 127, as MIDI numbers them; values
/// are in the ranges each variant gives, which MIDI 1.0's 7-bit and 14-bit values map onto, and MIDI 2.0's 16-bit and
/// 32-bit ones, whose messages come as these with finer values.
///
/// A registered or an assignable controller of MIDI 2.0 comes as the controllers MIDI 1.0 sets it by, 101 and 100 or 99
/// and 98, then 6 and 38, and a program change's bank as controllers 0 and 32 before it; they are joined again as the
/// plugin sends them in MIDI 2.0. Its messages of a note alone come as the note's expressions, or as `NoteController`.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Message<'a> {
    /// A note starts.
    NoteOn(Note),
    /// A note ends; its velocity is how it is released.
    NoteOff(Note),
    /// A change of one expression of the notes it addresses: MIDI's poly pressure is `Expression::Pressure`.
    Expression(NoteExpression),
    /// A controller of the notes of a key on a channel changes that no `Expression` is: MIDI 2.0's per-note
    /// controllers. MIDI 1.0 and VST3 have none: a host of theirs gives none, and one sent to it is left out.
    NoteController {
        /// The channel.
        channel: u8,
        /// The key.
        key: u8,
        /// The controller, 0 to 255.
        controller: u8,
        /// Whether it is an assignable controller, whose use the plugin gives it, rather than a registered one, whose
        /// use MIDI's specification gives it.
        assignable: bool,
        /// Its value, 0 to 1.
        value: f32,
    },
    /// A controller of a channel changes.
    ControlChange {
        /// The channel.
        channel: u8,
        /// The controller.
        controller: u8,
        /// Its value, 0 to 1: MIDI's 0 to 127.
        value: f32,
    },
    /// The pressure on a channel's keys, all of them as one, changes.
    ChannelPressure {
        /// The channel.
        channel: u8,
        /// The pressure, 0 to 1: MIDI's 0 to 127.
        pressure: f32,
    },
    /// A channel's pitch bends.
    PitchBend {
        /// The channel.
        channel: u8,
        /// How far, -1 to 1, 0 not bent: MIDI's 14-bit value less its centre, 8192, over 8192.
        value: f32,
    },
    /// A channel changes its program.
    ProgramChange {
        /// The channel.
        channel: u8,
        /// The program.
        program: u8,
    },
    /// A whole system exclusive message, from its F0 to its F7.
    SysEx(&'a [u8]),
    /// The scale the host's track gives from here on, as VST3 hosts alone give; the text it names it by is not given.
    /// One a plugin sends is left out in every format, as no host takes a scale from a plugin.
    Scale(Scale),
    /// The chord the host's track gives from here on, one without notes for no chord, as VST3 hosts alone give; the
    /// text it names it by is not given. One a plugin sends is left out in every format, as no host takes a chord from
    /// a plugin.
    Chord(Chord),
}

/// A note: its key on its channel, how hard it is played or released, and the id a host that tells notes apart by it
/// gives.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Note {
    /// The id the host gives the note, which its expressions and its end name, as VST3 and CLAP hosts may, or plugframe
    /// for a note an Audio Unit's host starts through the music device calls; `None` where there is none, as MIDI's
    /// have none, and the note is its key on its channel. Its number means nothing but which note it is: VST3's ids
    /// below 0 come as their bits, past `i32::MAX`. Of a note the plugin sends, it is the plugin's own choice, a host's
    /// id passed on or another, by which it names the note in what it sends after; a VST3 host gets an id plugframe
    /// gives the note in its place, with one or without.
    pub id: Option<u32>,
    /// The channel.
    pub channel: u8,
    /// The key.
    pub key: u8,
    /// How hard it is played or released, 0 to 1: MIDI's 0 to 127.
    pub velocity: f32,
    /// How the note is to be played, or, of a note off, how it ends, as MIDI 2.0's profile for orchestral articulations
    /// tags it; `None` where the host says nothing, which leaves it to the plugin. Of a note off, the kinds of
    /// `ArticulationClass::Core` are the endings: 0 without a sound of its own, 1 soft, 2 hard, and 3 rising and 4
    /// falling in pitch; it has no other class, no stroke and no round robin.
    ///
    /// Given by VST3 hosts, to a plugin with `Plugin::ARTICULATIONS`, for a note with an id, and in the MIDI 2.0 notes
    /// AU and CLAP hosts send. What a plugin sends carries it to VST3 hosts, and to AU hosts that take MIDI 2.0; a CLAP
    /// host gets the note without.
    pub articulation: Option<Articulation>,
}

impl Note {
    /// `key` on `channel` at `velocity`, without an id.
    pub const fn new(channel: u8, key: u8, velocity: f32) -> Self {
        Self {
            id: None,
            channel,
            key,
            velocity,
            articulation: None,
        }
    }

    /// The note with the id `id`, the host's or, for a note the plugin sends, the plugin's.
    pub const fn with_id(mut self, id: u32) -> Self {
        self.id = Some(id);
        self
    }

    /// The note played, or of a note off ended, as `articulation` says.
    pub const fn with_articulation(mut self, articulation: Articulation) -> Self {
        self.articulation = Some(articulation);
        self
    }
}

/// A change of one expression of a note, or of every note of a key on a channel.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct NoteExpression {
    /// The id of the note it changes; `None` for every note of its key on its channel.
    pub id: Option<u32>,
    /// The channel.
    pub channel: u8,
    /// The key.
    pub key: u8,
    /// The expression it changes.
    pub kind: Expression,
    /// The expression's new value, in its range (`Expression::range`).
    pub value: f32,
}

impl NoteExpression {
    /// `kind` of `key` on `channel` changing to `value`, for every note of the key.
    pub const fn new(channel: u8, key: u8, kind: Expression, value: f32) -> Self {
        Self {
            id: None,
            channel,
            key,
            kind,
            value,
        }
    }

    /// The change for the note of the id `id` alone.
    pub const fn with_id(mut self, id: u32) -> Self {
        self.id = Some(id);
        self
    }
}

/// An expression of a single note, in CLAP's ranges, which VST3's note expressions map onto. A VST3 host gives those
/// the plugin lists (`Plugin::NOTE_EXPRESSIONS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Expression {
    /// Its gain, linear, 0 to 4: 1 leaves it as played.
    Volume,
    /// Where it sits between the speakers, 0 to 1: 0 left, 0.5 centre, 1 right.
    Pan,
    /// How far it is tuned off its key, -120 to 120 semitones.
    Tuning,
    /// How much vibrato it has, 0 to 1.
    Vibrato,
    /// Its expression, as a controller's, 0 to 1.
    Expression,
    /// How bright it sounds, 0 to 1.
    Brightness,
    /// How hard its key is pressed, 0 to 1: MIDI's poly pressure.
    Pressure,
    /// One of the plugin's own, by the number it gives it (`Plugin::NOTE_EXPRESSIONS`), 0 to 1. From VST3 hosts alone,
    /// which list the plugin's own beside the others; one a plugin sends is left out in the other formats, which have
    /// no way to say it.
    Custom(u8),
}

impl Expression {
    /// The range of the expression's values.
    pub const fn range(self) -> RangeInclusive<f32> {
        match self {
            Self::Volume => 0.0..=4.0,
            Self::Tuning => -120.0..=120.0,
            Self::Pan
            | Self::Vibrato
            | Self::Expression
            | Self::Brightness
            | Self::Pressure
            | Self::Custom(_) => 0.0..=1.0,
        }
    }
}

/// An event as a buffer holds it: its system exclusive data, if any, as the place of its bytes among the buffer's.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record {
    offset: usize,
    /// The order it was pushed in, among the buffer's.
    order: usize,
    message: Stored,
    live: bool,
    output: u8,
}

#[derive(Debug, Clone, Copy)]
enum Stored {
    Message(Message<'static>),
    SysEx { start: usize, len: usize },
}

impl Record {
    fn sysex_start(&self) -> Option<usize> {
        match self.message {
            Stored::SysEx { start, .. } => Some(start),
            Stored::Message(_) => None,
        }
    }
}

/// `message` borrowing nothing; `None` for system exclusive data, which a buffer holds apart.
fn owned(message: Message<'_>) -> Option<Message<'static>> {
    Some(match message {
        Message::NoteOn(note) => Message::NoteOn(note),
        Message::NoteOff(note) => Message::NoteOff(note),
        Message::Expression(expression) => Message::Expression(expression),
        Message::NoteController {
            channel,
            key,
            controller,
            assignable,
            value,
        } => Message::NoteController {
            channel,
            key,
            controller,
            assignable,
            value,
        },
        Message::ControlChange {
            channel,
            controller,
            value,
        } => Message::ControlChange {
            channel,
            controller,
            value,
        },
        Message::ChannelPressure { channel, pressure } => {
            Message::ChannelPressure { channel, pressure }
        }
        Message::PitchBend { channel, value } => Message::PitchBend { channel, value },
        Message::ProgramChange { channel, program } => Message::ProgramChange { channel, program },
        Message::Scale(scale) => Message::Scale(scale),
        Message::Chord(chord) => Message::Chord(chord),
        Message::SysEx(_) => return None,
    })
}

/// A block's events in the order of their offsets, earlier first; events at one offset in the order they came.
#[derive(Clone, Copy)]
pub struct Events<'a> {
    records: &'a [Record],
    sysex: &'a [u8],
    /// Taken from each record's offset, for a part of the block the records' offsets count from the start of.
    base: usize,
    /// The most an offset is: the last frame of the part, where records at or past its end go.
    last: usize,
}

impl<'a> Events<'a> {
    /// No events.
    pub const fn empty() -> Self {
        Self {
            records: &[],
            sysex: &[],
            base: 0,
            last: usize::MAX,
        }
    }

    /// How many events there are.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// The events, in order. Allocates nothing.
    pub fn iter(&self) -> EventsIter<'a> {
        EventsIter { events: *self }
    }

    fn event(&self, record: &Record) -> Event<'a> {
        let offset = record.offset.saturating_sub(self.base).min(self.last);
        let message = match record.message {
            Stored::Message(message) => message,
            Stored::SysEx { start, len } => {
                Message::SysEx(self.sysex.get(start..start + len).unwrap_or_default())
            }
        };
        Event {
            offset,
            message,
            live: record.live,
            output: record.output,
        }
    }
}

impl Default for Events<'_> {
    fn default() -> Self {
        Self::empty()
    }
}

impl fmt::Debug for Events<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_list().entries(self.iter()).finish()
    }
}

impl<'a> IntoIterator for Events<'a> {
    type Item = Event<'a>;
    type IntoIter = EventsIter<'a>;

    fn into_iter(self) -> EventsIter<'a> {
        self.iter()
    }
}

impl<'a> IntoIterator for &Events<'a> {
    type Item = Event<'a>;
    type IntoIter = EventsIter<'a>;

    fn into_iter(self) -> EventsIter<'a> {
        self.iter()
    }
}

/// The events of `Events`, in order.
#[derive(Clone)]
pub struct EventsIter<'a> {
    events: Events<'a>,
}

impl<'a> Iterator for EventsIter<'a> {
    type Item = Event<'a>;

    fn next(&mut self) -> Option<Event<'a>> {
        let (first, rest) = self.events.records.split_first()?;
        let event = self.events.event(first);
        self.events.records = rest;
        Some(event)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.events.len();
        (len, Some(len))
    }
}

impl DoubleEndedIterator for EventsIter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        let (last, rest) = self.events.records.split_last()?;
        let event = self.events.event(last);
        self.events.records = rest;
        Some(event)
    }
}

impl ExactSizeIterator for EventsIter<'_> {}

/// Room for a block's events, made before processing starts: at most `MAX_BLOCK_EVENTS` events and `MAX_BLOCK_SYSEX`
/// bytes of system exclusive data, given in the order of their offsets. Nothing allocates after it is made.
pub struct EventBuffer {
    records: Vec<Record>,
    sysex: Vec<u8>,
    dropped: usize,
    /// How many events were pushed since the buffer was cleared, which orders those at one offset.
    pushed: usize,
    /// Whether the records are in order: no push came before an earlier one's offset since they were last sorted.
    sorted: bool,
}

impl EventBuffer {
    /// An empty buffer, with room for `MAX_BLOCK_EVENTS` events and `MAX_BLOCK_SYSEX` bytes. Allocates; make it before
    /// processing starts.
    pub fn new() -> Self {
        Self {
            records: Vec::with_capacity(MAX_BLOCK_EVENTS),
            sysex: Vec::with_capacity(MAX_BLOCK_SYSEX),
            dropped: 0,
            pushed: 0,
            sorted: true,
        }
    }

    /// Adds `event`, which `events` gives after those of its offset or an earlier one pushed before; whether it fits. One
    /// past `MAX_BLOCK_EVENTS`, or whose system exclusive data would take the bytes past `MAX_BLOCK_SYSEX`, is dropped
    /// and counted (`dropped`). Allocates nothing, and takes as long whatever its offset.
    pub fn push(&mut self, event: Event<'_>) -> bool {
        if self.records.len() >= MAX_BLOCK_EVENTS {
            self.dropped += 1;
            return false;
        }
        let message = match owned(event.message) {
            Some(message) => Stored::Message(message),
            None => {
                let Message::SysEx(bytes) = event.message else {
                    return false;
                };
                if bytes.len() > MAX_BLOCK_SYSEX - self.sysex.len() {
                    self.dropped += 1;
                    return false;
                }
                let start = self.sysex.len();
                self.sysex.extend_from_slice(bytes);
                Stored::SysEx {
                    start,
                    len: bytes.len(),
                }
            }
        };
        if self
            .records
            .last()
            .is_some_and(|last| last.offset > event.offset)
        {
            self.sorted = false;
        }
        self.records.push(Record {
            offset: event.offset,
            order: self.pushed,
            message,
            live: event.live,
            output: event.output,
        });
        self.pushed += 1;
        true
    }

    /// Empties the buffer, its count of dropped events too. Allocates nothing.
    pub fn clear(&mut self) {
        self.records.clear();
        self.sysex.clear();
        self.dropped = 0;
        self.pushed = 0;
        self.sorted = true;
    }

    /// The events, in the order of their offsets, and those at one offset in the order they were pushed. Puts them in
    /// that order first, without allocating.
    pub fn events(&mut self) -> Events<'_> {
        self.sort_from(0);
        self.held()
    }

    /// How many events were dropped since the buffer was made or cleared, as there was no room for them.
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// How many events it holds.
    pub(crate) fn len(&self) -> usize {
        self.records.len()
    }

    /// The events as they are held: in order once sorted.
    pub(crate) fn held(&self) -> Events<'_> {
        self.window(0..self.records.len(), 0, usize::MAX)
    }

    /// Puts the events from `from` on in order, where a push came out of order: for a buffer whose events before `from`
    /// come before those after. Allocates nothing.
    pub(crate) fn sort_from(&mut self, from: usize) {
        if !self.sorted {
            if let Some(tail) = self.records.get_mut(from..) {
                tail.sort_unstable_by_key(|record| (record.offset, record.order));
            }
            self.sorted = true;
        }
    }

    /// The index of the first event from `from` on whose offset is `offset` or later; the buffer's length where none is.
    pub(crate) fn index_from(&self, from: usize, offset: usize) -> usize {
        let from = from.min(self.records.len());
        from + self.records[from..].partition_point(|record| record.offset < offset)
    }

    /// The events at `indices`, their offsets less `base` and at most `last`.
    pub(crate) fn window(
        &self,
        indices: std::ops::Range<usize>,
        base: usize,
        last: usize,
    ) -> Events<'_> {
        Events {
            records: self.records.get(indices).unwrap_or_default(),
            sysex: &self.sysex,
            base,
            last,
        }
    }

    /// Takes away the first `count` events, of a buffer whose events were pushed in order, so that their system
    /// exclusive data is held in their order. Allocates nothing.
    pub(crate) fn remove_front(&mut self, count: usize) {
        let count = count.min(self.records.len());
        let cut = self.records[count..]
            .iter()
            .find_map(Record::sysex_start)
            .unwrap_or(self.sysex.len());
        self.records.drain(..count);
        self.sysex.copy_within(cut.., 0);
        self.sysex.truncate(self.sysex.len() - cut);
        for record in &mut self.records {
            if let Stored::SysEx { start, .. } = &mut record.message {
                *start -= cut;
            }
        }
    }

    /// Moves every event `frames` earlier, to its offset from a block that starts `frames` later; at 0 at the earliest.
    pub(crate) fn advance(&mut self, frames: usize) {
        for record in &mut self.records {
            record.offset = record.offset.saturating_sub(frames);
        }
    }

    /// Counts `count` events more as dropped.
    pub(crate) fn count_dropped(&mut self, count: usize) {
        self.dropped += count;
    }
}

impl Default for EventBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for EventBuffer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EventBuffer")
            .field("events", &self.held())
            .field("dropped", &self.dropped)
            .finish()
    }
}

/// A 7-bit MIDI value for `value`, 0 to 1.
pub(crate) fn seven_bit(value: f32) -> u8 {
    (value * 127.0).round().clamp(0.0, 127.0) as u8
}

/// The three bytes of the MIDI message `message` is, for a format whose events are MIDI; the third is 0 for a message
/// of two, a program change or a channel pressure. `None` for what MIDI's channel messages cannot say: system exclusive
/// data, a scale, a chord, a note's controller, an expression other than pressure, one of a single note's id, and a
/// channel, key, controller or program out of MIDI's range. A note on's velocity is at least 1, as MIDI's note on of
/// velocity 0 is a note off.
pub fn to_midi(message: &Message<'_>) -> Option<[u8; 3]> {
    let status = |kind: u8, channel: u8| (channel < 16).then_some(kind | channel);
    let data = |byte: u8| (byte < 128).then_some(byte);
    Some(match *message {
        Message::NoteOn(note) => [
            status(0x90, note.channel)?,
            data(note.key)?,
            seven_bit(note.velocity).max(1),
        ],
        Message::NoteOff(note) => [
            status(0x80, note.channel)?,
            data(note.key)?,
            seven_bit(note.velocity),
        ],
        Message::Expression(expression) => {
            if expression.kind != Expression::Pressure || expression.id.is_some() {
                return None;
            }
            [
                status(0xA0, expression.channel)?,
                data(expression.key)?,
                seven_bit(expression.value),
            ]
        }
        Message::ControlChange {
            channel,
            controller,
            value,
        } => [status(0xB0, channel)?, data(controller)?, seven_bit(value)],
        Message::ProgramChange { channel, program } => [status(0xC0, channel)?, data(program)?, 0],
        Message::ChannelPressure { channel, pressure } => {
            [status(0xD0, channel)?, seven_bit(pressure), 0]
        }
        Message::PitchBend { channel, value } => {
            let bent = if value.is_nan() {
                8192
            } else {
                (value * 8192.0 + 8192.0).round().clamp(0.0, 16383.0) as u16
            };
            [
                status(0xE0, channel)?,
                (bent & 0x7F) as u8,
                (bent >> 7) as u8,
            ]
        }
        Message::NoteController { .. }
        | Message::SysEx(_)
        | Message::Scale(_)
        | Message::Chord(_) => return None,
    })
}

/// The event MIDI's channel message `bytes` is, status 0x80 to 0xEF and its one or two data bytes: a note on of
/// velocity 0 is a note off of velocity 0, and poly pressure `Expression::Pressure` for every note of its key. `None`
/// for anything else, as a system message (a clock, a start), running status, or bytes too few or out of range.
pub fn from_midi(bytes: &[u8]) -> Option<Message<'static>> {
    let (&status, data) = bytes.split_first()?;
    let channel = status & 0x0F;
    let byte = |index: usize| data.get(index).copied().filter(|&byte| byte < 128);
    let value = |index: usize| byte(index).map(|byte| f32::from(byte) / 127.0);
    Some(match status & 0xF0 {
        0x80 => Message::NoteOff(Note::new(channel, byte(0)?, value(1)?)),
        0x90 => {
            let note = Note::new(channel, byte(0)?, value(1)?);
            if byte(1)? == 0 {
                Message::NoteOff(note)
            } else {
                Message::NoteOn(note)
            }
        }
        0xA0 => Message::Expression(NoteExpression::new(
            channel,
            byte(0)?,
            Expression::Pressure,
            value(1)?,
        )),
        0xB0 => Message::ControlChange {
            channel,
            controller: byte(0)?,
            value: value(1)?,
        },
        0xC0 => Message::ProgramChange {
            channel,
            program: byte(0)?,
        },
        0xD0 => Message::ChannelPressure {
            channel,
            pressure: value(0)?,
        },
        0xE0 => {
            let bent = u16::from(byte(0)?) | u16::from(byte(1)?) << 7;
            Message::PitchBend {
                channel,
                value: (f32::from(bent) - 8192.0) / 8192.0,
            }
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offsets(events: Events<'_>) -> Vec<usize> {
        events.iter().map(|event| event.offset).collect()
    }

    fn note_on(offset: usize, key: u8) -> Event<'static> {
        Event::new(offset, Message::NoteOn(Note::new(0, key, 1.0)))
    }

    #[test]
    fn a_buffer_keeps_its_events_in_order_and_those_at_one_offset_as_they_came() {
        let mut buffer = EventBuffer::new();
        for (offset, key) in [(4, 1), (2, 2), (4, 3), (0, 4), (2, 5)] {
            assert!(buffer.push(note_on(offset, key)));
        }
        let keys: Vec<(usize, u8)> = buffer
            .events()
            .iter()
            .map(|event| match event.message {
                Message::NoteOn(note) => (event.offset, note.key),
                _ => (event.offset, 0),
            })
            .collect();
        assert_eq!(keys, [(0, 4), (2, 2), (2, 5), (4, 1), (4, 3)]);
        buffer.clear();
        assert!(buffer.events().is_empty());
    }

    #[test]
    fn system_exclusive_data_keeps_its_bytes_wherever_its_event_goes() {
        let mut buffer = EventBuffer::new();
        assert!(buffer.push(Event::new(8, Message::SysEx(&[0xF0, 1, 0xF7]))));
        assert!(buffer.push(Event::new(2, Message::SysEx(&[0xF0, 2, 2, 0xF7]))));
        assert!(buffer.push(note_on(5, 60)));
        assert!(buffer.push(Event::new(9, Message::SysEx(&[0xF0, 3, 0xF7]))));
        let held: Vec<Event<'_>> = buffer.events().iter().collect();
        assert_eq!(
            held,
            [
                Event::new(2, Message::SysEx(&[0xF0, 2, 2, 0xF7])),
                note_on(5, 60),
                Event::new(8, Message::SysEx(&[0xF0, 1, 0xF7])),
                Event::new(9, Message::SysEx(&[0xF0, 3, 0xF7])),
            ]
        );
    }

    #[test]
    fn events_taken_from_the_front_leave_their_bytes_behind() {
        let mut buffer = EventBuffer::new();
        assert!(buffer.push(Event::new(2, Message::SysEx(&[0xF0, 2, 2, 0xF7]))));
        assert!(buffer.push(note_on(5, 60)));
        assert!(buffer.push(Event::new(8, Message::SysEx(&[0xF0, 1, 0xF7]))));
        assert!(buffer.push(Event::new(9, Message::SysEx(&[0xF0, 3, 0xF7]))));
        buffer.remove_front(2);
        buffer.advance(8);
        assert_eq!(buffer.sysex.len(), 6, "the bytes of those taken are gone");
        let held: Vec<Event<'_>> = buffer.events().iter().collect();
        assert_eq!(
            held,
            [
                Event::new(0, Message::SysEx(&[0xF0, 1, 0xF7])),
                Event::new(1, Message::SysEx(&[0xF0, 3, 0xF7])),
            ]
        );
    }

    #[test]
    fn events_pushed_in_reverse_come_out_in_order() {
        let mut buffer = EventBuffer::new();
        for offset in (0..MAX_BLOCK_EVENTS).rev() {
            let message = if offset % 2 == 0 {
                Message::SysEx(&[0xF0, 0xF7])
            } else {
                Message::NoteOn(Note::new(0, 60, 1.0))
            };
            assert!(buffer.push(Event::new(offset, message)));
        }
        let events = buffer.events();
        assert!(
            events
                .iter()
                .map(|event| event.offset)
                .eq(0..MAX_BLOCK_EVENTS)
        );
        assert!(
            events
                .iter()
                .step_by(2)
                .all(|event| event.message == Message::SysEx(&[0xF0, 0xF7]))
        );
    }

    #[test]
    fn an_event_past_the_room_is_dropped_and_counted() {
        let mut buffer = EventBuffer::new();
        for _ in 0..MAX_BLOCK_EVENTS {
            assert!(buffer.push(note_on(0, 60)));
        }
        assert!(!buffer.push(note_on(0, 61)));
        assert_eq!(
            (buffer.events().len(), buffer.dropped()),
            (MAX_BLOCK_EVENTS, 1)
        );
        buffer.clear();
        let large = vec![0u8; MAX_BLOCK_SYSEX];
        assert!(buffer.push(Event::new(0, Message::SysEx(&large))));
        assert!(!buffer.push(Event::new(0, Message::SysEx(&[0xF0, 0xF7]))));
        assert_eq!(buffer.dropped(), 1);
        assert!(
            buffer.push(note_on(0, 60)),
            "an event without data still fits"
        );
    }

    #[test]
    fn a_window_counts_offsets_from_its_part_and_holds_later_ones_at_its_last_frame() {
        let mut buffer = EventBuffer::new();
        for offset in [1, 4, 6, 9] {
            buffer.push(note_on(offset, 60));
        }
        let from = buffer.index_from(0, 4);
        assert_eq!(from, 1);
        assert_eq!(offsets(buffer.window(from..buffer.len(), 4, 3)), [0, 2, 3]);
    }

    #[test]
    fn midi_s_channel_messages_convert_both_ways() {
        let messages = [
            Message::NoteOn(Note::new(3, 60, 100.0 / 127.0)),
            Message::NoteOff(Note::new(3, 60, 0.0)),
            Message::Expression(NoteExpression::new(1, 64, Expression::Pressure, 1.0)),
            Message::ControlChange {
                channel: 15,
                controller: 7,
                value: 0.0,
            },
            Message::ProgramChange {
                channel: 0,
                program: 12,
            },
            Message::ChannelPressure {
                channel: 2,
                pressure: 64.0 / 127.0,
            },
            Message::PitchBend {
                channel: 0,
                value: 0.0,
            },
            Message::PitchBend {
                channel: 0,
                value: -1.0,
            },
        ];
        let bytes = [
            [0x93, 60, 100],
            [0x83, 60, 0],
            [0xA1, 64, 127],
            [0xBF, 7, 0],
            [0xC0, 12, 0],
            [0xD2, 64, 0],
            [0xE0, 0, 64],
            [0xE0, 0, 0],
        ];
        for (message, bytes) in messages.iter().zip(bytes) {
            assert_eq!(to_midi(message), Some(bytes), "{message:?}");
            assert_eq!(from_midi(&bytes).as_ref(), Some(message), "{bytes:?}");
        }
    }

    #[test]
    fn midi_s_edges_convert_as_midi_means_them() {
        assert_eq!(
            to_midi(&Message::PitchBend {
                channel: 0,
                value: f32::NAN
            }),
            Some([0xE0, 0, 64]),
            "no number bends nothing"
        );
        assert_eq!(
            from_midi(&[0x90, 60, 0]),
            Some(Message::NoteOff(Note::new(0, 60, 0.0))),
            "a note on of velocity 0 ends the note"
        );
        assert_eq!(
            to_midi(&Message::NoteOn(Note::new(0, 60, 0.0))),
            Some([0x90, 60, 1]),
            "a note on stays one"
        );
        assert_eq!(
            to_midi(&Message::PitchBend {
                channel: 0,
                value: 1.0
            }),
            Some([0xE0, 0x7F, 0x7F])
        );
        assert_eq!(
            to_midi(&Message::ControlChange {
                channel: 0,
                controller: 1,
                value: 2.0
            }),
            Some([0xB0, 1, 127]),
            "clamped"
        );
        for refused in [
            Message::NoteOn(Note::new(16, 60, 1.0)),
            Message::NoteOn(Note::new(0, 128, 1.0)),
            Message::Expression(NoteExpression::new(0, 60, Expression::Tuning, 1.0)),
            Message::Expression(NoteExpression::new(0, 60, Expression::Pressure, 1.0).with_id(3)),
            Message::SysEx(&[0xF0, 0xF7]),
            Message::Scale(Scale::new(0, 0xAB5)),
            Message::Chord(Chord::new(0, 0, 0x91)),
        ] {
            assert_eq!(to_midi(&refused), None, "{refused:?}");
        }
        for refused in [
            &[0xF8][..],
            &[0xFA],
            &[0x40, 0x40],
            &[0x90, 60],
            &[0x90, 200, 1],
            &[],
        ] {
            assert_eq!(from_midi(refused), None, "{refused:?}");
        }
    }
}
