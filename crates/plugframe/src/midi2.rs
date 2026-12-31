//! MIDI 2.0 as the formats that carry it give and take it, in Universal MIDI Packets, and the messages it is to a
//! plugin (`Message`), which are the ones MIDI 1.0 gives it, with MIDI 2.0's finer values.
//!
//! A registered or an assignable controller is to the plugin the controllers MIDI 1.0 says it by, 101 and 100 or 99 and
//! 98, then 6 and 38, and a program change's bank controllers 0 and 32 before it, so that a plugin that reads them
//! reads both; joined again as the plugin sends them. What a message has for a note, a per-note pitch bend, the pitch a
//! note starts at and the per-note controllers of pan, expression and brightness, is the note's expression; how a note
//! is to be played or ends, which its attribute says too, is the note's own (`Note::articulation`). A note's tuning is
//! its pitch and its bend together, as MIDI 2.0 bends a note from its own pitch.
//!
//! The packets are of group 0, the channels a plugin's messages have; those of other groups are left out. So are the
//! relative controllers, whose step only their receiver knows, and per-note management, but that it sets a key's
//! registered pitch and its bend back.

use crate::articulation::{Articulation, ArticulationClass};
use crate::event::{Expression, MAX_BLOCK_SYSEX, Message, Note, NoteExpression};
use crate::event::{from_midi, seven_bit, to_midi};
use crate::rpn::{
    ASSIGNABLE_BANK, ASSIGNABLE_INDEX, Chosen, DATA_ENTRY, DATA_ENTRY_FINE, REGISTERED_BANK,
    REGISTERED_INDEX, Taken,
};

/// A packet's message types: a MIDI 1.0 channel message, system exclusive data and a MIDI 2.0 channel message.
const MIDI1: u32 = 0x2;
const DATA64: u32 = 0x3;
const MIDI2: u32 = 0x4;

const REGISTERED_PER_NOTE: u8 = 0x0;
const ASSIGNABLE_PER_NOTE: u8 = 0x1;
const REGISTERED: u8 = 0x2;
const ASSIGNABLE: u8 = 0x3;
const PER_NOTE_PITCH_BEND: u8 = 0x6;
const NOTE_OFF: u8 = 0x8;
const NOTE_ON: u8 = 0x9;
const POLY_PRESSURE: u8 = 0xA;
const CONTROL_CHANGE: u8 = 0xB;
const PROGRAM_CHANGE: u8 = 0xC;
const CHANNEL_PRESSURE: u8 = 0xD;
const PITCH_BEND: u8 = 0xE;
const PER_NOTE_MANAGEMENT: u8 = 0xF;

/// The system exclusive packets of a whole message, and of a longer one's start, middle and end.
const SYSEX_COMPLETE: u8 = 0x0;
const SYSEX_START: u8 = 0x1;
const SYSEX_CONTINUE: u8 = 0x2;
const SYSEX_END: u8 = 0x3;
/// The most bytes of system exclusive data a packet holds.
const SYSEX_PACKET_BYTES: usize = 6;

/// The bit of a program change's options that says its bank is valid.
const BANK_VALID: u8 = 1;
/// The bit of per-note management's options that sets a key's controllers back.
const RESET_PER_NOTE: u8 = 1;
/// A note's attribute that is the pitch it starts at, in semitones of 1/512.
const PITCH_ATTRIBUTE: u8 = 3;
/// The attribute of a note on that is an articulation of the first class, those of the others following it, and that of
/// a note off that is how the note ends.
const ARTICULATION_ATTRIBUTE: u8 = 0x10;
/// The bits of a note off's articulation that say something: its kind, its variation and its string.
const END_BITS: u16 = 0xFF07;
/// The registered per-note controller that is a note's pitch, in semitones of 1/2^25.
const PITCH_PER_NOTE: u8 = 3;

/// MIDI 1.0's controllers that select a bank.
const BANK: u8 = 0;
const BANK_FINE: u8 = 32;

/// How far a per-note pitch bend reaches each way, in semitones, until `PER_NOTE_BEND_RANGE` is sent, which MPE's member
/// channels have too.
const BEND_SEMITONES: f64 = 48.0;
/// The bank and the index of the registered controller that is how far a channel's per-note pitch bends reach.
const PER_NOTE_BEND_RANGE: (u8, u8) = (0, 7);

/// The registered per-note controllers that are a note's expressions, numbered as MIDI 1.0's controllers.
const PER_NOTE_EXPRESSIONS: [(u8, Expression); 3] = [
    (10, Expression::Pan),
    (11, Expression::Expression),
    (74, Expression::Brightness),
];

/// The centre of a 32-bit pitch bend.
const CENTRE: f64 = (1u32 << 31) as f64;

/// A 32-bit value as 0 to 1.
fn unit(value: u32) -> f32 {
    (f64::from(value) / f64::from(u32::MAX)) as f32
}

/// `value`, 0 to 1, as 32 bits.
fn thirty_two_bit(value: f32) -> u32 {
    (f64::from(value).clamp(0.0, 1.0) * f64::from(u32::MAX)).round() as u32
}

/// A 32-bit pitch bend as -1 to 1.
fn bend(value: u32) -> f64 {
    (f64::from(value) - CENTRE) / CENTRE
}

/// `value`, -1 to 1, as a 32-bit pitch bend; one that is no number bends nothing, as `to_midi` has it.
fn bend_bits(value: f64) -> u32 {
    let value = if value.is_nan() { 0.0 } else { value };
    (CENTRE + value.clamp(-1.0, 1.0) * CENTRE).round() as u32
}

/// `value`, 7 bits of semitones and 25 of their fraction, in semitones: a pitch, or what `PER_NOTE_BEND_RANGE` says,
/// where the range of a channel's pitch bend (`rpn::PITCH_BEND_RANGE`) has cents.
fn semitones(value: u32) -> f64 {
    f64::from(value) / f64::from(1u32 << 25)
}

/// `key` tuned to `pitch`, in semitones as keys are, as far as the tuning reaches (`Expression::range`).
pub fn tuned(channel: u8, key: u8, pitch: f64) -> NoteExpression {
    let range = Expression::Tuning.range();
    let off = (pitch - f64::from(key)) as f32;
    let off = off.clamp(*range.start(), *range.end());
    NoteExpression::new(channel, key, Expression::Tuning, off)
}

/// The articulation the attribute numbered `attribute`, of the 16 bits `data`, gives a note on, or a note off where
/// `end`; `None` for an attribute of another kind, a reserved class and a reserved stroke.
pub fn attribute_articulation(end: bool, attribute: u8, data: u16) -> Option<Articulation> {
    let number = attribute.checked_sub(ARTICULATION_ATTRIBUTE)?;
    let class = ArticulationClass::of_number(number)?;
    if end {
        return (class == ArticulationClass::Core)
            .then(|| Articulation::from_bits(class, data & END_BITS))
            .flatten();
    }
    Articulation::from_bits(class, data)
}

/// The number and the 16 bits of data of the attribute that gives a note on `articulation`, or a note off where `end`;
/// `None` for a note off whose class is not `ArticulationClass::Core`, which no attribute says.
pub fn articulation_attribute(end: bool, articulation: Articulation) -> Option<(u8, u16)> {
    let attribute = ARTICULATION_ATTRIBUTE + articulation.class().number();
    if !end {
        return Some((attribute, articulation.bits()));
    }
    (articulation.class() == ArticulationClass::Core)
        .then(|| (attribute, articulation.bits() & END_BITS))
}

/// How many words the packet whose first is `first` has.
pub fn packet_words(first: u32) -> usize {
    match first >> 28 {
        0x0..=0x2 | 0x6 | 0x7 => 1,
        0x3 | 0x4 | 0x8..=0xA => 2,
        0xB | 0xC => 3,
        _ => 4,
    }
}

/// What tunes a key's notes, in semitones off the key.
#[derive(Debug, Clone, Copy, Default)]
struct KeyTuning {
    /// The registered per-note controller's pitch, which a note that says none of its own starts at.
    registered: f32,
    /// The pitch of the note last started, or as the registered controller moved it since.
    pitch: f32,
    /// The key's bend, which its next notes have too until it is set anew.
    bend: f32,
}

/// What tunes the notes of a channel.
#[derive(Debug, Clone, Copy)]
struct ChannelTuning {
    /// How far a per-note pitch bend reaches each way, in semitones.
    bend_range: f64,
    /// By key.
    keys: [KeyTuning; 128],
}

impl ChannelTuning {
    /// The tuning of `key`, one of MIDI's, on `channel`, as this one has it.
    fn of(&self, channel: u8, key: u8) -> Message<'static> {
        let KeyTuning { pitch, bend, .. } = self.keys[usize::from(key)];
        let pitch = f64::from(key) + f64::from(pitch) + f64::from(bend);
        Message::Expression(tuned(channel, key, pitch))
    }
}

/// Reads the messages of the packets a host gives, a system exclusive message's over as many as it takes.
#[derive(Debug)]
pub struct PacketReader {
    /// The bytes of the system exclusive message under way, from its F0.
    sysex: Vec<u8>,
    /// Whether a system exclusive message is under way.
    open: bool,
    /// Each channel's tuning. On the heap, as the adapters move the reader for each packet.
    tunings: Box<[ChannelTuning; 16]>,
}

impl PacketReader {
    /// A reader with room for a block's system exclusive data. Allocates; make it before processing starts.
    pub fn new() -> Self {
        let tuning = ChannelTuning {
            bend_range: BEND_SEMITONES,
            keys: [KeyTuning::default(); 128],
        };
        Self {
            sysex: Vec::with_capacity(MAX_BLOCK_SYSEX),
            open: false,
            tunings: Box::new([tuning; 16]),
        }
    }

    /// Forgets the system exclusive message under way and the keys' bends. The bends' ranges and the keys' registered
    /// pitches stay, as a host sends them once, not after each reset.
    pub fn clear(&mut self) {
        self.open = false;
        for tuning in self.tunings.iter_mut() {
            for key in &mut tuning.keys {
                key.bend = 0.0;
            }
        }
    }

    /// Gives `give` the messages of the packet `words` hold, as many words as its type has and the rest unread: none
    /// for a packet that is nothing to a plugin, or that has a data byte out of MIDI's range, one for most, and for a
    /// note started at another pitch than its key's the note, then its tuning. A system exclusive message is given with
    /// its last packet, and left out where it is longer than a block's room for them. Allocates nothing.
    pub fn read(&mut self, words: [u32; 4], mut give: impl FnMut(Message<'_>)) {
        let [first, value, ..] = words;
        let [head, status, index, extra] = first.to_be_bytes();
        if head & 0x0F != 0 {
            return;
        }
        match first >> 28 {
            MIDI1 => {
                if let Some(message) = from_midi(&[status, index, extra]) {
                    give(message);
                }
            }
            DATA64 => {
                let [a, b, c, d] = value.to_be_bytes();
                let bytes = [index, extra, a, b, c, d];
                let count = usize::from(status & 0x0F).min(SYSEX_PACKET_BYTES);
                self.system_exclusive(status >> 4, &bytes[..count], give);
            }
            MIDI2 if index < 128 || matches!(status >> 4, PROGRAM_CHANGE..=PITCH_BEND) => {
                let channel = status & 0x0F;
                let tuning = &mut self.tunings[usize::from(channel)];
                voice(tuning, status >> 4, channel, index, extra, value, &mut give);
            }
            _ => {}
        }
    }

    fn system_exclusive(&mut self, part: u8, bytes: &[u8], mut give: impl FnMut(Message<'_>)) {
        if matches!(part, SYSEX_COMPLETE | SYSEX_START) {
            self.sysex.clear();
            self.sysex.push(0xF0);
            self.open = true;
        }
        // Room is left for the F7 that ends the message.
        if part > SYSEX_END
            || bytes.iter().any(|&byte| byte >= 128)
            || self.sysex.len() + bytes.len() >= MAX_BLOCK_SYSEX
        {
            self.open = false;
        }
        if !self.open {
            return;
        }
        self.sysex.extend_from_slice(bytes);
        if matches!(part, SYSEX_COMPLETE | SYSEX_END) {
            self.sysex.push(0xF7);
            self.open = false;
            give(Message::SysEx(&self.sysex));
        }
    }
}

impl Default for PacketReader {
    fn default() -> Self {
        Self::new()
    }
}

/// Gives `give` the messages of a MIDI 2.0 channel message of `channel`, whose notes `tuning` tunes and which may set it.
fn voice(
    tuning: &mut ChannelTuning,
    opcode: u8,
    channel: u8,
    index: u8,
    extra: u8,
    value: u32,
    give: &mut impl FnMut(Message<'_>),
) {
    let expression =
        |kind, value| Message::Expression(NoteExpression::new(channel, index, kind, value));
    let control = |controller, byte: u8| Message::ControlChange {
        channel,
        controller,
        value: f32::from(byte & 0x7F) / 127.0,
    };
    match opcode {
        NOTE_ON | NOTE_OFF => {
            let velocity = f32::from((value >> 16) as u16) / f32::from(u16::MAX);
            let mut note = Note::new(channel, index, velocity);
            note.articulation = attribute_articulation(opcode == NOTE_OFF, extra, value as u16);
            if opcode == NOTE_OFF {
                give(Message::NoteOff(note));
                return;
            }
            give(Message::NoteOn(note));
            let own = (extra == PITCH_ATTRIBUTE)
                .then(|| (f64::from(value & 0xFFFF) / 512.0 - f64::from(index)) as f32);
            let key = &mut tuning.keys[usize::from(index)];
            key.pitch = own.unwrap_or(key.registered);
            // Without one of its own, a note at its key's pitch starts so.
            if own.is_some() || key.pitch != 0.0 || key.bend != 0.0 {
                give(tuning.of(channel, index));
            }
        }
        POLY_PRESSURE => give(expression(Expression::Pressure, unit(value))),
        PER_NOTE_PITCH_BEND => {
            tuning.keys[usize::from(index)].bend = (bend(value) * tuning.bend_range) as f32;
            give(tuning.of(channel, index));
        }
        REGISTERED_PER_NOTE if extra == PITCH_PER_NOTE => {
            let pitch = semitones(value) - f64::from(index);
            let key = &mut tuning.keys[usize::from(index)];
            key.registered = pitch as f32;
            key.pitch = key.registered;
            give(tuning.of(channel, index));
        }
        // What it does to a note that sounds is left out: the next starts at its key's pitch, unbent.
        PER_NOTE_MANAGEMENT if extra & RESET_PER_NOTE != 0 => {
            let key = &mut tuning.keys[usize::from(index)];
            key.registered = 0.0;
            key.bend = 0.0;
        }
        REGISTERED_PER_NOTE | ASSIGNABLE_PER_NOTE => {
            let assignable = opcode == ASSIGNABLE_PER_NOTE;
            let known = PER_NOTE_EXPRESSIONS
                .into_iter()
                .find(|&(controller, _)| !assignable && controller == extra);
            give(match known {
                Some((_, kind)) => expression(kind, unit(value)),
                None => Message::NoteController {
                    channel,
                    key: index,
                    controller: extra,
                    assignable,
                    value: unit(value),
                },
            });
        }
        REGISTERED | ASSIGNABLE if extra < 128 => {
            let (bank, chosen) = if opcode == REGISTERED {
                (REGISTERED_BANK, REGISTERED_INDEX)
            } else {
                (ASSIGNABLE_BANK, ASSIGNABLE_INDEX)
            };
            if opcode == REGISTERED && (index, extra) == PER_NOTE_BEND_RANGE {
                tuning.bend_range = semitones(value);
            }
            give(control(bank, index));
            give(control(chosen, extra));
            give(control(DATA_ENTRY, (value >> 25) as u8));
            give(control(DATA_ENTRY_FINE, (value >> 18) as u8));
        }
        CONTROL_CHANGE => give(Message::ControlChange {
            channel,
            controller: index,
            value: unit(value),
        }),
        PROGRAM_CHANGE => {
            let [program, _, bank, bank_fine] = value.to_be_bytes();
            if program >= 128 {
                return;
            }
            if extra & BANK_VALID != 0 {
                give(control(BANK, bank));
                give(control(BANK_FINE, bank_fine));
            }
            give(Message::ProgramChange { channel, program });
        }
        CHANNEL_PRESSURE => give(Message::ChannelPressure {
            channel,
            pressure: unit(value),
        }),
        PITCH_BEND => give(Message::PitchBend {
            channel,
            value: bend(value) as f32,
        }),
        _ => {}
    }
}

/// What a channel's controllers chose, for the messages MIDI 2.0 joins with them.
#[derive(Debug, Clone, Copy)]
struct Joined {
    /// The registered or assignable controller.
    chosen: Chosen,
    /// The bank a program change selects, once it is given.
    bank: Option<(u8, u8)>,
    /// How far the per-note pitch bends sent reach each way, in semitones, as the host has it of what was sent.
    bend_range: f64,
}

impl Default for Joined {
    fn default() -> Self {
        Self {
            chosen: Chosen::default(),
            bank: None,
            bend_range: BEND_SEMITONES,
        }
    }
}

/// Writes the packets of the messages a plugin sends, joining the controllers that MIDI 2.0 says with one message.
#[derive(Debug, Default)]
pub struct PacketWriter {
    channels: [Joined; 16],
}

impl PacketWriter {
    /// Forgets what the controllers sent before chose. The per-note bends' ranges stay, as the host keeps them.
    pub fn clear(&mut self) {
        for joined in &mut self.channels {
            *joined = Joined {
                bend_range: joined.bend_range,
                ..Joined::default()
            };
        }
    }

    /// Gives `give` the packets of `message`, of group 0, each of `packet_words` words with the rest 0. A controller
    /// that only chooses what a later message sets gives none. Nor does what MIDI 2.0's messages of a channel cannot
    /// say: a scale, a chord, the expressions of volume and vibrato and the plugin's own, one of a single note's id,
    /// and a channel, key, controller or program out of MIDI's range. A tuning past the range the plugin set its
    /// per-note bends, 48 semitones until it does, is sent as that range. A note's one attribute is its articulation: the
    /// pitch it starts at is the tuning sent after it. Allocates nothing.
    pub fn write(&mut self, message: &Message<'_>, mut give: impl FnMut([u32; 4])) {
        let mut send = |opcode: u8, channel: u8, index: u8, extra: u8, value: u32| {
            let head = (MIDI2 as u8) << 4;
            let status = opcode << 4 | channel;
            if channel < 16 && index < 128 {
                give([
                    u32::from_be_bytes([head, status, index, extra]),
                    value,
                    0,
                    0,
                ]);
            }
        };
        match *message {
            Message::NoteOn(note) | Message::NoteOff(note) => {
                let end = matches!(message, Message::NoteOff(_));
                let opcode = if end { NOTE_OFF } else { NOTE_ON };
                let (attribute, data) = note
                    .articulation
                    .and_then(|articulation| articulation_attribute(end, articulation))
                    .unwrap_or_default();
                let velocity = (note.velocity.clamp(0.0, 1.0) * f32::from(u16::MAX)).round() as u32;
                let value = velocity << 16 | u32::from(data);
                send(opcode, note.channel, note.key, attribute, value);
            }
            Message::Expression(NoteExpression { id: Some(_), .. }) => {}
            Message::Expression(NoteExpression {
                channel,
                key,
                kind,
                value,
                ..
            }) => match kind {
                Expression::Pressure => {
                    send(POLY_PRESSURE, channel, key, 0, thirty_two_bit(value));
                }
                Expression::Tuning => {
                    let range = self
                        .channels
                        .get(usize::from(channel))
                        .map_or(BEND_SEMITONES, |joined| joined.bend_range);
                    let value = bend_bits(f64::from(value) / range);
                    send(PER_NOTE_PITCH_BEND, channel, key, 0, value);
                }
                _ => {
                    if let Some((controller, _)) = PER_NOTE_EXPRESSIONS
                        .into_iter()
                        .find(|&(_, each)| each == kind)
                    {
                        let value = thirty_two_bit(value);
                        send(REGISTERED_PER_NOTE, channel, key, controller, value);
                    }
                }
            },
            Message::NoteController {
                channel,
                key,
                controller,
                assignable,
                value,
            } => {
                let opcode = if assignable {
                    ASSIGNABLE_PER_NOTE
                } else {
                    REGISTERED_PER_NOTE
                };
                send(opcode, channel, key, controller, thirty_two_bit(value));
            }
            Message::ControlChange {
                channel,
                controller,
                value,
            } => {
                let Some(joined) = self.channels.get_mut(usize::from(channel)) else {
                    return;
                };
                match joined.take(controller, seven_bit(value)) {
                    Taken::Plain => {
                        let value = thirty_two_bit(value);
                        send(CONTROL_CHANGE, channel, controller, 0, value);
                    }
                    Taken::Chooses => {}
                    Taken::Sets {
                        assignable,
                        bank,
                        index,
                        value,
                    } => {
                        let value = fourteen_up(value.into());
                        if !assignable && (bank, index) == PER_NOTE_BEND_RANGE {
                            joined.bend_range = semitones(value);
                        }
                        let opcode = if assignable { ASSIGNABLE } else { REGISTERED };
                        send(opcode, channel, bank, index, value);
                    }
                }
            }
            Message::ChannelPressure { channel, pressure } => {
                send(CHANNEL_PRESSURE, channel, 0, 0, thirty_two_bit(pressure));
            }
            Message::PitchBend { channel, value } => {
                send(PITCH_BEND, channel, 0, 0, bend_bits(f64::from(value)));
            }
            Message::ProgramChange { channel, program } => {
                let Some(joined) = self.channels.get(usize::from(channel)) else {
                    return;
                };
                if program >= 128 {
                    return;
                }
                let (options, (bank, bank_fine)) = match joined.bank {
                    Some(bank) => (BANK_VALID, bank),
                    None => (0, (0, 0)),
                };
                let value = u32::from_be_bytes([program, 0, bank, bank_fine]);
                send(PROGRAM_CHANGE, channel, 0, options, value);
            }
            Message::SysEx(bytes) => write_system_exclusive(bytes, give),
            Message::Scale(_) | Message::Chord(_) => {}
        }
    }
}

impl Joined {
    /// Takes `controller` at `value`, 0 to 127: what it is in MIDI 2.0, of which nothing is sent as it chooses what a
    /// later message sets.
    fn take(&mut self, controller: u8, value: u8) -> Taken {
        match controller {
            BANK => self.bank = Some((value, self.bank.map_or(0, |(_, fine)| fine))),
            BANK_FINE => self.bank = Some((self.bank.map_or(0, |(coarse, _)| coarse), value)),
            _ => return self.chosen.take(controller, value),
        }
        Taken::Chooses
    }
}

/// `value`, of 14 bits, as 32: 0, the centre and the largest value stay what they are.
fn fourteen_up(value: u32) -> u32 {
    let shifted = value << 18;
    if value <= 1 << 13 {
        return shifted;
    }
    // The 13 bits below the centre's repeated into the 18 the value has not.
    let low = value & 0x1FFF;
    shifted | low << 5 | low >> 8
}

/// Gives `give` the packets of `message` as MIDI 1.0's, of group 0, for a host that takes packets but not MIDI 2.0's:
/// a channel message in one of its own (`to_midi`), and system exclusive data as MIDI 2.0 has it. Allocates nothing.
pub fn write_midi_1_0(message: &Message<'_>, mut give: impl FnMut([u32; 4])) {
    if let Message::SysEx(bytes) = message {
        write_system_exclusive(bytes, give);
    } else if let Some([status, first, second]) = to_midi(message) {
        let head = (MIDI1 as u8) << 4;
        give([u32::from_be_bytes([head, status, first, second]), 0, 0, 0]);
    }
}

/// Gives `give` the packets of the system exclusive message `bytes`, from its F0 to its F7.
fn write_system_exclusive(bytes: &[u8], mut give: impl FnMut([u32; 4])) {
    let Some(data) = bytes
        .strip_prefix(&[0xF0])
        .and_then(|bytes| bytes.strip_suffix(&[0xF7]))
    else {
        return;
    };
    let last = data.len().div_ceil(SYSEX_PACKET_BYTES).max(1) - 1;
    for packet in 0..=last {
        let start = packet * SYSEX_PACKET_BYTES;
        let part = &data[start..data.len().min(start + SYSEX_PACKET_BYTES)];
        let kind = match packet {
            0 if last == 0 => SYSEX_COMPLETE,
            0 => SYSEX_START,
            _ if packet == last => SYSEX_END,
            _ => SYSEX_CONTINUE,
        };
        let mut held = [0; 8];
        held[0] = (DATA64 as u8) << 4;
        held[1] = kind << 4 | part.len() as u8;
        held[2..2 + part.len()].copy_from_slice(part);
        let [a, b, c, d, e, f, g, h] = held;
        give([
            u32::from_be_bytes([a, b, c, d]),
            u32::from_be_bytes([e, f, g, h]),
            0,
            0,
        ]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::articulation::Stroke;
    use crate::event::{Event, EventBuffer};
    use crate::harmony::{Chord, Scale};

    /// The events `reader` gives of `packets`, each at its place among them, of two words with the rest 0.
    fn read(reader: &mut PacketReader, packets: &[[u32; 2]]) -> EventBuffer {
        let mut events = EventBuffer::new();
        for (offset, &[first, second]) in packets.iter().enumerate() {
            reader.read([first, second, 0, 0], |message| {
                events.push(Event::new(offset, message));
            });
        }
        events
    }

    fn written(messages: &[Message<'_>]) -> Vec<[u32; 2]> {
        let mut writer = PacketWriter::default();
        let mut packets = Vec::new();
        for message in messages {
            writer.write(message, |[first, second, third, fourth]| {
                assert_eq!((third, fourth), (0, 0), "{message:?}");
                packets.push([first, second]);
            });
        }
        packets
    }

    fn control(channel: u8, controller: u8, value: u8) -> Message<'static> {
        Message::ControlChange {
            channel,
            controller,
            value: f32::from(value) / 127.0,
        }
    }

    #[test]
    fn a_message_is_the_same_both_ways() {
        let note_controller = |assignable| Message::NoteController {
            channel: 2,
            key: 60,
            controller: 200,
            assignable,
            value: 1.0,
        };
        let expression = |kind, value| Message::Expression(NoteExpression::new(2, 60, kind, value));
        let cases =
            [
                // The velocity 0 of a note on stays one.
                ([0x4092_3C00, 0], Message::NoteOn(Note::new(2, 60, 0.0))),
                (
                    [0x4082_3C00, 0xFFFF_0000],
                    Message::NoteOff(Note::new(2, 60, 1.0)),
                ),
                (
                    [0x4092_3C1A, 0xFFFF_2183],
                    Message::NoteOn(
                        Note::new(2, 60, 1.0).with_articulation(
                            Articulation::new(ArticulationClass::Own(0), 2)
                                .with_variation(1)
                                .with_stroke(Stroke::Up)
                                .on_string(3),
                        ),
                    ),
                ),
                (
                    [0x4082_3C10, 0xFFFF_4001],
                    Message::NoteOff(Note::new(2, 60, 1.0).with_articulation(
                        Articulation::new(ArticulationClass::Core, 4).on_string(1),
                    )),
                ),
                (
                    [0x40A2_3C00, 0x8000_0000],
                    expression(Expression::Pressure, 0.5),
                ),
                (
                    [0x4062_3C00, 0xC000_0000],
                    expression(Expression::Tuning, 24.0),
                ),
                ([0x4002_3C0A, 0x8000_0000], expression(Expression::Pan, 0.5)),
                (
                    [0x4002_3C4A, u32::MAX],
                    expression(Expression::Brightness, 1.0),
                ),
                ([0x4002_3CC8, u32::MAX], note_controller(false)),
                ([0x4012_3CC8, u32::MAX], note_controller(true)),
                (
                    [0x40B2_0700, 0x4000_0000],
                    Message::ControlChange {
                        channel: 2,
                        controller: 7,
                        value: 0.25,
                    },
                ),
                (
                    [0x40D2_0000, 0x8000_0000],
                    Message::ChannelPressure {
                        channel: 2,
                        pressure: 0.5,
                    },
                ),
                (
                    [0x40E2_0000, 0x4000_0000],
                    Message::PitchBend {
                        channel: 2,
                        value: -0.5,
                    },
                ),
                (
                    [0x40C2_0000, 0x0500_0000],
                    Message::ProgramChange {
                        channel: 2,
                        program: 5,
                    },
                ),
            ];
        for (packet, message) in cases {
            let mut events = read(&mut PacketReader::new(), &[packet]);
            let events: Vec<_> = events.events().iter().collect();
            assert_eq!(events, [Event::new(0, message)], "{packet:08X?}");
            assert_eq!(written(&[message]), [packet], "{message:?}");
        }
    }

    #[test]
    fn a_midi_1_0_value_comes_back_from_the_packet_written_of_it() {
        for value in 0..128u8 {
            let [[_, sent]] = written(&[control(0, 7, value)])[..] else {
                panic!("a controller is one packet");
            };
            assert_eq!(sent >> 25, u32::from(value));
        }
        for value in 0..1u16 << 14 {
            let bend = Message::PitchBend {
                channel: 0,
                value: (f32::from(value) - 8192.0) / 8192.0,
            };
            let [[_, sent]] = written(&[bend])[..] else {
                panic!("a pitch bend is one packet");
            };
            assert_eq!(sent >> 18, u32::from(value));
        }
    }

    #[test]
    fn an_attribute_that_says_no_articulation_leaves_the_note_without_one() {
        let on = Message::NoteOn(Note::new(0, 60, 1.0));
        let off = Message::NoteOff(Note::new(0, 60, 1.0));
        for (first, data, message) in [
            // A reserved class, a reserved stroke, attributes on either side, and one of a note on on a note off.
            (0x4090_3C18, 0, on),
            (0x4090_3C19, 0, on),
            (0x4090_3C10, 0x00C0, on),
            (0x4090_3C0F, 0, on),
            (0x4090_3C20, 0, on),
            (0x4080_3C11, 0, off),
        ] {
            let mut events = read(&mut PacketReader::new(), &[[first, 0xFFFF_0000 | data]]);
            let events: Vec<_> = events.events().iter().collect();
            assert_eq!(events, [Event::new(0, message)], "{first:08X}");
        }
        // What a note off has not is left out, the reserved bits as they come and the rest as it goes.
        let ending = Articulation::new(ArticulationClass::Core, 2);
        let mut events = read(&mut PacketReader::new(), &[[0x4080_3C10, 0xFFFF_20F8]]);
        let hard = Message::NoteOff(Note::new(0, 60, 1.0).with_articulation(ending));
        let events: Vec<_> = events.events().iter().collect();
        assert_eq!(events, [Event::new(0, hard)]);
        let stroke = ending.with_stroke(Stroke::Down).restarting_round_robin();
        let note = Note::new(0, 60, 1.0).with_articulation(stroke);
        assert_eq!(
            written(&[Message::NoteOff(note)]),
            [[0x4080_3C10, 0xFFFF_2000]]
        );
        let other = Articulation::new(ArticulationClass::Short, 0);
        let note = Note::new(0, 60, 1.0).with_articulation(other);
        assert_eq!(
            written(&[Message::NoteOff(note)]),
            [[0x4080_3C00, 0xFFFF_0000]]
        );
    }

    #[test]
    fn a_note_started_at_a_pitch_of_its_own_is_tuned_to_it() {
        // 60.5, as the note's attribute and as its registered controller.
        let packets = [
            [0x4090_3C03, 0xFFFF_7900],
            [0x4000_3C03, (60 << 25) | (1 << 24)],
        ];
        let mut events = read(&mut PacketReader::new(), &packets);
        let events: Vec<_> = events.events().iter().collect();
        let tuning = Message::Expression(NoteExpression::new(0, 60, Expression::Tuning, 0.5));
        assert_eq!(
            events,
            [
                Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0))),
                Event::new(0, tuning),
                Event::new(1, tuning),
            ]
        );
    }

    #[test]
    fn a_note_s_bend_adds_to_its_own_pitch_over_its_channel_s_range() {
        let mut reader = PacketReader::new();
        let mut tunings = |packets: &[[u32; 2]]| -> Vec<f32> {
            let mut events = read(&mut reader, packets);
            let tunings = events
                .events()
                .iter()
                .filter_map(|event| match event.message {
                    Message::Expression(NoteExpression {
                        kind: Expression::Tuning,
                        value,
                        ..
                    }) => Some(value),
                    _ => None,
                });
            let tunings = tunings.collect();
            reader.clear();
            tunings
        };
        let half_up = [0x4060_3C00, 0xC000_0000];
        let on = [0x4090_3C00, 0xFFFF_0000];
        // Started at 60.5, then bent, on a channel whose bends reach 48 semitones and then 12.5.
        let started = [0x4090_3C03, 0xFFFF_7900];
        assert_eq!(tunings(&[started, half_up]), [0.5, 24.5]);
        let range = [0x4020_0007, 25 << 24];
        assert_eq!(tunings(&[range, half_up]), [6.75]);
        // The registered pitch moves the note, and the key's next one starts there, bent as it was.
        let registered = [0x4000_3C03, 61 << 25];
        assert_eq!(tunings(&[registered, half_up, on]), [1.0, 7.25, 7.25]);
        assert_eq!(tunings(&[started, on]), [0.5, 1.0]);
        // Until per-note management sets both back.
        assert_eq!(tunings(&[half_up, [0x40F0_3C01, 0], on]), [7.25]);
        // Another channel has a range of its own, and no tuning is past what an expression reaches.
        assert_eq!(tunings(&[[0x4061_3C00, 0xC000_0000]]), [24.0]);
        assert_eq!(tunings(&[[0x4000_0003, 127 << 25]]), [120.0]);
    }

    #[test]
    fn a_tuning_is_written_over_the_range_the_plugin_set() {
        let mut writer = PacketWriter::default();
        let mut last = |message| {
            let mut last = None;
            writer.write(&message, |[first, second, ..]| last = Some([first, second]));
            writer.clear();
            last
        };
        let tuning = |value| {
            let tuning = NoteExpression::new(0, 60, Expression::Tuning, value);
            Message::Expression(tuning)
        };
        assert_eq!(last(tuning(6.0)), Some([0x4060_3C00, 0x9000_0000]));
        // One that is no number bends nothing.
        let centre = 0x8000_0000;
        assert_eq!(last(tuning(f32::NAN)), Some([0x4060_3C00, centre]));
        let bend = Message::PitchBend {
            channel: 0,
            value: f32::NAN,
        };
        assert_eq!(last(bend), Some([0x40E0_0000, centre]));
        for message in [control(0, 101, 0), control(0, 100, 7), control(0, 6, 12)] {
            writer.write(&message, |_| {});
        }
        writer.clear();
        let mut sent = Vec::new();
        writer.write(&tuning(6.0), |[first, second, ..]| {
            sent.push([first, second])
        });
        assert_eq!(sent, [[0x4060_3C00, 0xC000_0000]]);
    }

    #[test]
    fn controllers_that_choose_and_set_are_one_message() {
        // Registered controller 0, the pitch bend's range, at its centre, and a program of bank 3, 4.
        let packets = [[0x4021_0000, 0x8000_0000], [0x40C1_0001, 0x0900_0304]];
        let mut events = read(&mut PacketReader::new(), &packets);
        let messages = [
            control(1, 101, 0),
            control(1, 100, 0),
            control(1, 6, 64),
            control(1, 38, 0),
            control(1, 0, 3),
            control(1, 32, 4),
            Message::ProgramChange {
                channel: 1,
                program: 9,
            },
        ];
        let read: Vec<_> = events.events().iter().map(|event| event.message).collect();
        assert_eq!(read, messages);
        // Each half of the value sets it.
        assert_eq!(written(&messages), [packets[0], packets[0], packets[1]]);
        // A value with no controller chosen is a controller's, and one of the choice of none is nobody's.
        assert_eq!(written(&[control(0, 6, 127)]), [[0x40B0_0600, u32::MAX]]);
        let none = [control(0, 99, 127), control(0, 98, 127), control(0, 6, 1)];
        assert_eq!(written(&none), [[0; 2]; 0]);
    }

    #[test]
    fn system_exclusive_data_is_whole_over_its_packets() {
        for length in [0, 5, 6, 7, 12, 40] {
            let message: Vec<u8> = [0xF0]
                .into_iter()
                .chain((0..length).map(|byte| byte as u8))
                .chain([0xF7])
                .collect();
            let packets = written(&[Message::SysEx(&message)]);
            let mut reader = PacketReader::new();
            // The start of one never ended is forgotten.
            read(&mut reader, &[[0x3016_0102, 0]]);
            let mut events = read(&mut reader, &packets);
            let read: Vec<_> = events.events().iter().map(|event| event.message).collect();
            assert_eq!(read, [Message::SysEx(&message)], "{length}");
        }
        // Longer than a block's room.
        let long = vec![[0x3026_0000, 0]; MAX_BLOCK_SYSEX / SYSEX_PACKET_BYTES + 1];
        let mut reader = PacketReader::new();
        read(&mut reader, &[[0x3016_0000, 0]]);
        read(&mut reader, &long);
        assert!(read(&mut reader, &[[0x3030_0000, 0]]).events().is_empty());
    }

    #[test]
    fn a_packet_that_is_nothing_to_a_plugin_gives_no_message() {
        for packet in [
            // Another group, a system message, the relative controllers, per-note management, and data out of range.
            [0x4190_3C00, u32::MAX],
            [0x10F8_0000, 0],
            [0x4040_0000, 1],
            [0x4050_0000, 1],
            [0x40F0_3C03, 0],
            [0x4090_8000, u32::MAX],
            [0x4020_0080, 0],
            [0x40C0_0000, 0x8000_0000],
            [0x3001_8000, 0],
            [0x3031_0100, 0],
            [0xF000_0000, 0],
        ] {
            let mut events = read(&mut PacketReader::new(), &[packet]);
            assert!(events.events().is_empty(), "{packet:08X?}");
        }
        // And MIDI 1.0's channel messages come in packets too.
        let mut events = read(&mut PacketReader::new(), &[[0x2090_3C7F, 0]]);
        let on = Event::new(0, Message::NoteOn(Note::new(0, 60, 1.0)));
        assert_eq!(events.events().iter().collect::<Vec<_>>(), [on]);
    }

    #[test]
    fn what_midi_2_0_cannot_say_gives_no_packet() {
        for message in [
            Message::Expression(NoteExpression::new(0, 60, Expression::Volume, 1.0)),
            Message::Expression(NoteExpression::new(0, 60, Expression::Pan, 1.0).with_id(3)),
            Message::NoteOn(Note::new(16, 60, 1.0)),
            Message::NoteOn(Note::new(0, 128, 1.0)),
            control(16, 7, 0),
            Message::ProgramChange {
                channel: 0,
                program: 128,
            },
            Message::SysEx(&[0xF0, 1]),
            Message::Scale(Scale::new(0, 0xAB5)),
            Message::Chord(Chord::new(0, 0, 0x91)),
        ] {
            assert_eq!(written(&[message]), [[0; 2]; 0], "{message:?}");
        }
    }
}
