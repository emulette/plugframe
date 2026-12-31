//! Notes and MIDI: the note ports, the host's events as the processor takes them, the processor's as the host takes
//! them, and the voices a plugin tells the host of.
//!
//! A plugin that takes notes has a note input, which takes CLAP's note events, its preferred dialect, and MIDI 1.0's
//! and 2.0's, with MPE for a plugin that reads it (`Plugin::MPE`); one that sends them has a note output, or one for
//! each MIDI output it names, which gives notes and their expressions as CLAP's note events, and what only MIDI says, a
//! controller, a channel's pressure, a pitch bend and a program change, as MIDI 2.0's events to a host that says it
//! takes them and as MIDI 1.0's to another, with system exclusive data as an event of its own. Neither takes MIDI's
//! system messages beside system exclusive data, which the transport stands for.
//!
//! A note off that names no key or no channel, as a host's "all notes off" does, or a note by its id alone, reaches the
//! processor as a note off for each note it holds that the event names; the crate's documentation says what a choke
//! does. An expression that names no key or no channel, as one of every note of a channel, or of a note by its id
//! alone, reaches it as one for each note it holds that the event names, with that note's key, channel and id, and so
//! reaches no note already released. The processor's notes end with their note offs: no NOTE_END goes out.

use std::ops::RangeInclusive;

use clack_extensions::note_ports::{
    HostNotePorts, NoteDialect, NoteDialects, NotePortInfo, NotePortInfoWriter, PluginNotePortsImpl,
};
use clack_extensions::voice_info::{PluginVoiceInfoImpl, VoiceInfo, VoiceInfoFlags};
use clack_plugin::events::event_types::{
    Midi2Event, MidiEvent, MidiSysExEvent, NoteExpressionEvent, NoteExpressionType, NoteOffEvent,
    NoteOnEvent,
};
use clack_plugin::events::io::{InputEvents, OutputEvents};
use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::events::{Event as _, EventFlags, Match, Pckn, UnknownEvent};
use clack_plugin::utils::ClapId;
use plugframe::wrapper::{PacketReader, PacketWriter, from_midi, midi_outputs, to_midi};
use plugframe::{Event, Events, Expression, MAX_BLOCK_EVENTS, Message, Note, NoteExpression};

use crate::ClapPlugin;
use crate::plugin::MainThread;

/// The index of the note input, the only one.
const NOTE_PORT: u16 = 0;
/// What each note port takes or gives.
const DIALECTS: NoteDialects = NoteDialects::CLAP
    .union(NoteDialects::MIDI)
    .union(NoteDialects::MIDI2);

/// The names of `P`'s note inputs, the one of a plugin that takes notes, or of its outputs, one for each of its MIDI
/// outputs.
fn note_ports<P: ClapPlugin>(is_input: bool) -> &'static [&'static str] {
    if !is_input {
        midi_outputs::<P>()
    } else if P::MIDI_INPUT {
        &["MIDI In"]
    } else {
        &[]
    }
}

/// The note input, or output, at `index` of `names`, for a plugin that takes MPE among its notes, `mpe`, or not; `None`
/// where there is none. Its id is its index.
fn note_port(
    names: &'static [&'static str],
    mpe: bool,
    is_input: bool,
    index: u32,
) -> Option<NotePortInfo<'static>> {
    let name = names.get(index as usize)?;
    Some(NotePortInfo {
        id: ClapId::new(index),
        name: name.as_bytes(),
        supported_dialects: if is_input && mpe {
            DIALECTS.union(NoteDialects::MIDI_MPE)
        } else {
            DIALECTS
        },
        preferred_dialect: Some(NoteDialect::Clap),
    })
}

impl<P: ClapPlugin> PluginNotePortsImpl for MainThread<'_, P> {
    fn count(&self, is_input: bool) -> u32 {
        note_ports::<P>(is_input).len() as u32
    }

    fn get(&self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if let Some(info) = note_port(note_ports::<P>(is_input), P::MPE, is_input, index) {
            writer.set(&info);
        }
    }
}

impl<P: ClapPlugin> MainThread<'_, P> {
    /// What writes the MIDI of each of the plugin's MIDI outputs as MIDI 2.0's packets, where the host says it takes
    /// them; none otherwise.
    pub(crate) fn packets(&self) -> Box<[PacketWriter]> {
        let takes = |ports: HostNotePorts| {
            ports
                .supported_dialects(&self.host)
                .contains(NoteDialects::MIDI2)
        };
        let outputs = note_ports::<P>(false).len();
        if outputs == 0 || !self.host.get_extension().is_some_and(takes) {
            return Box::default();
        }
        (0..outputs).map(|_| PacketWriter::default()).collect()
    }
}

impl<P: ClapPlugin> PluginVoiceInfoImpl for MainThread<'_, P> {
    /// The plugin's voices, as many as it plays at most now, at least one, and at most ever, and whether it plays
    /// overlapping notes.
    fn get(&self) -> Option<VoiceInfo> {
        let instance = &self.shared.instance;
        (P::VOICES > 0).then(|| VoiceInfo {
            voice_count: instance
                .plugin
                .voices(&instance.parameters)
                .clamp(1, P::VOICES),
            voice_capacity: P::VOICES,
            flags: if P::OVERLAPPING_NOTES {
                VoiceInfoFlags::SUPPORTS_OVERLAPPING_NOTES
            } else {
                VoiceInfoFlags::empty()
            },
        })
    }
}

/// The expression CLAP's `kind` is; `None` for one plugframe has not.
fn expression(kind: NoteExpressionType) -> Option<Expression> {
    Some(match kind {
        NoteExpressionType::Volume => Expression::Volume,
        NoteExpressionType::Pan => Expression::Pan,
        NoteExpressionType::Tuning => Expression::Tuning,
        NoteExpressionType::Vibrato => Expression::Vibrato,
        NoteExpressionType::Expression => Expression::Expression,
        NoteExpressionType::Brightness => Expression::Brightness,
        NoteExpressionType::Pressure => Expression::Pressure,
        _ => return None,
    })
}

/// CLAP's expression `kind` is; `None` for one CLAP has not.
fn expression_type(kind: Expression) -> Option<NoteExpressionType> {
    Some(match kind {
        Expression::Volume => NoteExpressionType::Volume,
        Expression::Pan => NoteExpressionType::Pan,
        Expression::Tuning => NoteExpressionType::Tuning,
        Expression::Vibrato => NoteExpressionType::Vibrato,
        Expression::Expression => NoteExpressionType::Expression,
        Expression::Brightness => NoteExpressionType::Brightness,
        Expression::Pressure => NoteExpressionType::Pressure,
        _ => return None,
    })
}

/// The note id, channel and key `pckn` names on the note input; `None` where it names another port, or names no key or
/// no channel, as a choke of every note does, which a plugframe note has.
fn addressed(pckn: Pckn) -> Option<(Option<u32>, u8, u8)> {
    if !pckn.port_index.matches(NOTE_PORT) {
        return None;
    }
    let channel = pckn
        .channel
        .into_specific()
        .filter(|&channel| channel < 16)?;
    let key = pckn.key.into_specific().filter(|&key| key < 128)?;
    Some((pckn.note_id.into_specific(), channel as u8, key as u8))
}

/// The host's `value` within `range`: the nearest in it, and its least for a NaN.
fn within(range: RangeInclusive<f32>, value: f64) -> f32 {
    let (least, most) = range.into_inner();
    if value.is_nan() {
        least
    } else {
        (value as f32).clamp(least, most)
    }
}

/// The velocity a host's note event gives, from 0 to 1.
fn velocity(value: f64) -> f32 {
    within(0.0..=1.0, value)
}

/// `key` on `channel` at `velocity`, of the host's `id` if it gave one.
fn identified(id: Option<u32>, channel: u8, key: u8, velocity: f32) -> Note {
    let note = Note::new(channel, key, velocity);
    match id {
        Some(id) => note.with_id(id),
        None => note,
    }
}

/// The note `pckn` names at `velocity`.
fn note(pckn: Pckn, velocity: f32) -> Option<Note> {
    let (id, channel, key) = addressed(pckn)?;
    Some(identified(id, channel, key, velocity))
}

/// When a host's event comes, as each event it is to the processor does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct When {
    /// The frame of the block.
    offset: usize,
    /// Whether the user plays it now.
    live: bool,
}

impl When {
    /// When the host's `event` comes.
    fn of(event: &UnknownEvent) -> Self {
        let header = event.header();
        Self {
            offset: header.time() as usize,
            live: header.flags().contains(EventFlags::IS_LIVE),
        }
    }

    /// `message` as an event that comes then.
    fn event(self, message: Message<'_>) -> Event<'_> {
        let mut event = Event::new(self.offset, message);
        event.live = self.live;
        event
    }
}

/// A host's event as the processor takes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Received<'a> {
    /// An event the processor takes as it is.
    Event(Event<'a>),
    /// The end, at `velocity`, of every note held that `pckn` names: a note off or a choke of the note input that names
    /// no key or no channel, as a host's "all notes off" does, or a note by its id alone.
    Release {
        when: When,
        pckn: Pckn,
        velocity: f32,
    },
    /// A choke of the note input that names no key and no note id, as a host's panic is: the end at velocity 0
    /// of every note held that `pckn` names, then All Sound Off on each channel it names.
    Silence { when: When, pckn: Pckn },
    /// The change of the expression `kind` to `value` of every note held that `pckn` names: an expression of the note
    /// input that names no key or no channel, as one of a channel's notes or of a note by its id alone.
    Express {
        when: When,
        pckn: Pckn,
        kind: Expression,
        value: f32,
    },
}

/// MIDI's All Sound Off, the controller that silences a channel's notes, those released too.
const ALL_SOUND_OFF: u8 = 120;

/// The choke `pckn` names, that comes `when`: the notes it names, and the sound of each channel where it names no key
/// and no note id; `None` for a note of another port, or of no key or channel there is.
fn choke(when: When, pckn: Pckn) -> Option<Received<'static>> {
    if pckn.port_index.matches(NOTE_PORT) && pckn.key.is_all() && pckn.note_id.is_all() {
        return Some(Received::Silence { when, pckn });
    }
    release(when, pckn, 0.0)
}

/// The end of the notes `pckn` names, at `velocity`, that comes `when`: one note where it names a key and a channel, or
/// else those held it names; `None` for a note of another port, or of no key or channel there is.
fn release(when: When, pckn: Pckn, velocity: f32) -> Option<Received<'static>> {
    if !pckn.port_index.matches(NOTE_PORT) {
        return None;
    }
    if pckn.channel.is_all() || pckn.key.is_all() {
        return Some(Received::Release {
            when,
            pckn,
            velocity,
        });
    }
    let off = Message::NoteOff(note(pckn, velocity)?);
    Some(Received::Event(when.event(off)))
}

/// What the host's `event` is to the processor, at its frame of the block; `None` for one that is nothing to it: a
/// parameter's, the transport, a system message, and a note or an expression of another port, and for MIDI 2.0's, which
/// `receive` reads. A choke is a note off of velocity 0, and one naming no key and no note id silences the channels it
/// names as well. System exclusive data borrows the host's bytes, which last the call.
pub(crate) fn received(event: &UnknownEvent) -> Option<Received<'_>> {
    let when = When::of(event);
    let message = match event.as_core_event()? {
        CoreEventSpace::NoteOn(on) => Message::NoteOn(note(on.pckn(), velocity(on.velocity()))?),
        CoreEventSpace::NoteOff(off) => return release(when, off.pckn(), velocity(off.velocity())),
        CoreEventSpace::NoteChoke(event) => return choke(when, event.pckn()),
        CoreEventSpace::NoteExpression(change) => {
            let pckn = change.pckn();
            let kind = expression(change.expression_type()?)?;
            let value = within(kind.range(), change.value());
            let Some((id, channel, key)) = addressed(pckn) else {
                return pckn
                    .port_index
                    .matches(NOTE_PORT)
                    .then_some(Received::Express {
                        when,
                        pckn,
                        kind,
                        value,
                    });
            };
            let expression = NoteExpression::new(channel, key, kind, value);
            Message::Expression(match id {
                Some(id) => expression.with_id(id),
                None => expression,
            })
        }
        CoreEventSpace::Midi(midi) if midi.port_index() == NOTE_PORT => from_midi(&midi.data())?,
        CoreEventSpace::MidiSysEx(sysex) if sysex.port_index() == NOTE_PORT => {
            // SAFETY: the host's bytes last as long as the call that gives them, which `event` is borrowed for.
            let bytes = unsafe { sysex.data() };
            if bytes.is_empty() {
                return None;
            }
            Message::SysEx(bytes)
        }
        _ => return None,
    };
    Some(Received::Event(when.event(message)))
}

/// The keys a note input has, each of every channel.
const KEYS: usize = 16 * 128;

/// A note the processor took and holds.
#[derive(Debug, Clone, Copy, PartialEq)]
struct HeldNote {
    channel: u8,
    key: u8,
    /// The id the host started it with.
    id: Option<u32>,
}

impl HeldNote {
    /// The address of `note` for as long as it is held.
    fn of(note: Note) -> Self {
        Self {
            channel: note.channel,
            key: note.key,
            id: note.id,
        }
    }

    /// The key on its channel, shared by notes a plugin plays together on it.
    fn place(&self) -> (u8, u8) {
        (self.channel, self.key)
    }

    /// Whether `pckn` names it.
    fn is(&self, pckn: Pckn) -> bool {
        pckn.channel.matches(u16::from(self.channel))
            && pckn.key.matches(u16::from(self.key))
            && match pckn.note_id {
                Match::All => true,
                Match::Specific(id) => self.id == Some(id),
            }
    }
}

/// What the note input holds between the host's events: the notes the processor took, with the ids the host started
/// them with, and the system exclusive message MIDI 2.0's packets are part of. Of a plugin that does not play
/// overlapping notes it holds one note of a key on a channel: a key started twice ends with its first note off.
pub(crate) struct Held {
    /// The notes, channel by channel, key by key and in the order they started. The whole set fits as note offs in
    /// one empty block, even for a plugin that plays overlapping notes.
    notes: Vec<HeldNote>,
    /// Whether the plugin plays a key again while an earlier note of it sounds.
    overlapping: bool,
    /// `None` for a plugin that takes no notes.
    packets: Option<PacketReader>,
}

impl Held {
    /// Nothing held, of the note input of a plugin that has one (`midi_input`), and plays overlapping notes or not.
    /// Allocates.
    pub(crate) fn new(midi_input: bool, overlapping: bool) -> Self {
        let room = match (midi_input, overlapping) {
            (false, _) => 0,
            (true, false) => KEYS,
            (true, true) => MAX_BLOCK_EVENTS,
        };
        Self {
            notes: Vec::with_capacity(room),
            overlapping,
            packets: midi_input.then(PacketReader::new),
        }
    }

    /// Whether a note is held.
    pub(crate) fn any(&self) -> bool {
        !self.notes.is_empty()
    }

    /// Forgets every note, as the processor does as it starts over, and the system exclusive message under way.
    pub(crate) fn clear(&mut self) {
        self.notes.clear();
        if let Some(packets) = &mut self.packets {
            packets.clear();
        }
    }

    /// Gives `push` the event and follows the notes it takes. At capacity a new note needs the room of an earlier
    /// one. End it first: forgetting its id alone would leave it playing when the host ends it by id.
    fn take(&mut self, event: Event<'_>, push: &mut impl FnMut(Event<'_>) -> bool) {
        if let Message::NoteOn(note) = event.message
            && self.overlapping
            && self.notes.len() == MAX_BLOCK_EVENTS
            && !self.notes.contains(&HeldNote::of(note))
        {
            // Some key holds at least two distinct addresses. End the oldest identified note on such a key,
            // preferring the new note's own: a note off without an id would end the whole key.
            const { assert!(MAX_BLOCK_EVENTS > KEYS) };
            let Some(oldest) = self
                .notes
                .chunk_by(|a, b| a.place() == b.place())
                .filter(|group| group.len() > 1)
                .filter_map(|group| group.iter().find(|held| held.id.is_some()))
                .min_by_key(|held| held.place() != (note.channel, note.key))
            else {
                return;
            };
            let off = Message::NoteOff(identified(oldest.id, oldest.channel, oldest.key, 0.0));
            if !push(Event::new(event.offset, off)) {
                return;
            }
            self.took(&off);
        }
        if push(event) {
            self.took(&event.message);
        }
    }

    /// Notes that the processor took `message`: a note on holds its note, a note off lets those it names go, and All
    /// Sound Off or All Notes Off, controller 120 or 123, every note of its channel.
    fn took(&mut self, message: &Message<'_>) {
        match *message {
            Message::NoteOn(note) => self.hold(note),
            Message::NoteOff(note) => {
                let overlapping = self.overlapping;
                self.notes.retain(|held| {
                    let other = (held.channel, held.key) != (note.channel, note.key);
                    // Without an id on either side, every note of the key, as the plugin takes it.
                    let kept = matches!((held.id, note.id), (Some(held), Some(id)) if held != id);
                    other || overlapping && kept
                });
            }
            Message::ControlChange {
                channel,
                controller: 120 | 123,
                ..
            } => self.notes.retain(|held| held.channel != channel),
            _ => {}
        }
    }

    /// Holds `note`, beside the others of its key for a plugin that plays them, or else in their place. Allocates
    /// nothing.
    fn hold(&mut self, note: Note) {
        if note.channel >= 16 || note.key >= 128 {
            return;
        }
        let started = HeldNote::of(note);
        let first = self
            .notes
            .partition_point(|held| held.place() < started.place());
        let past = self
            .notes
            .partition_point(|held| held.place() <= started.place());
        match self.notes.get_mut(first..past).unwrap_or_default() {
            [held, ..] if !self.overlapping => *held = started,
            held if held.contains(&started) => {}
            _ => self.notes.insert(past, started),
        }
    }

    /// Gives `push` the messages of the packet `midi` holds, that comes `when`, where it is the note input's, and
    /// follows the notes `push` takes.
    fn read(&mut self, when: When, midi: &Midi2Event, push: &mut impl FnMut(Event<'_>) -> bool) {
        if midi.port_index() != NOTE_PORT {
            return;
        }
        let Some(mut packets) = self.packets.take() else {
            return;
        };
        packets.read(midi.data(), |message| self.take(when.event(message), push));
        self.packets = Some(packets);
    }

    /// Gives `push` a note off at `velocity`, that comes `when`, for each note held that `pckn` names, with the id it
    /// was started with, channel by channel and key by key.
    fn release(
        &mut self,
        when: When,
        pckn: Pckn,
        velocity: f32,
        push: &mut impl FnMut(Event<'_>) -> bool,
    ) {
        self.notes.retain(|held| {
            let off = identified(held.id, held.channel, held.key, velocity);
            !(held.is(pckn) && push(when.event(Message::NoteOff(off))))
        });
    }

    /// Ends the notes of the channels `pckn` names, then silences those channels. Keep room for All Sound Off:
    /// notes a pedal sustains would sound on through a panic otherwise.
    fn silence(
        &mut self,
        when: When,
        pckn: Pckn,
        room: usize,
        push: &mut impl FnMut(Event<'_>) -> bool,
    ) {
        let channels = (0..16u8).filter(|&channel| pckn.channel.matches(u16::from(channel)));
        let mut left = room.saturating_sub(channels.clone().count());
        if self.notes.len() <= left
            || self.notes.iter().filter(|held| held.is(pckn)).count() <= left
        {
            self.release(when, pckn, 0.0, push);
        } else {
            // Only a choke of whole channels may end a key's overlapping notes together.
            let mut ended = None;
            self.notes.retain(|held| {
                if !held.is(pckn) {
                    return true;
                }
                if ended == Some(held.place()) {
                    return false;
                }
                let off = Message::NoteOff(Note::new(held.channel, held.key, 0.0));
                if left == 0 || !push(when.event(off)) {
                    return true;
                }
                left -= 1;
                ended = Some(held.place());
                false
            });
        }
        for channel in channels {
            let off = Message::ControlChange {
                channel,
                controller: ALL_SOUND_OFF,
                value: 0.0,
            };
            self.take(when.event(off), push);
        }
    }

    /// Gives `push` the change, that comes `when`, of the expression `kind` to `value` of each note held that `pckn`
    /// names, with the id it was started with.
    fn express(
        &self,
        when: When,
        pckn: Pckn,
        kind: Expression,
        value: f32,
        push: &mut impl FnMut(Event<'_>) -> bool,
    ) {
        for held in self.notes.iter().filter(|held| held.is(pckn)) {
            let change = NoteExpression::new(held.channel, held.key, kind, value);
            let change = match held.id {
                Some(id) => change.with_id(id),
                None => change,
            };
            push(when.event(Message::Expression(change)));
        }
    }
}

/// Offers the host's events to the processor through `give`, in the host's order. A note off or expression of no key
/// or no channel reaches each note it names. A choke of whole channels keeps room for All Sound Off (`Held::silence`).
/// `held` follows the notes the processor takes. Allocates nothing.
pub(crate) fn receive(
    input: &InputEvents,
    held: &mut Held,
    mut give: impl FnMut(Event<'_>) -> bool,
) {
    let mut room = MAX_BLOCK_EVENTS;
    for event in input {
        let before = room;
        let mut push = |event: Event<'_>| {
            let taken = give(event);
            room = room.saturating_sub(usize::from(taken));
            taken
        };
        if let Some(CoreEventSpace::Midi2(midi)) = event.as_core_event() {
            held.read(When::of(event), midi, &mut push);
            continue;
        }
        match received(event) {
            Some(Received::Event(event)) => held.take(event, &mut push),
            Some(Received::Release {
                when,
                pckn,
                velocity,
            }) => held.release(when, pckn, velocity, &mut push),
            Some(Received::Silence { when, pckn }) => held.silence(when, pckn, before, &mut push),
            Some(Received::Express {
                when,
                pckn,
                kind,
                value,
            }) => held.express(when, pckn, kind, value, &mut push),
            None => {}
        }
    }
}

/// The target, on the note output `port`, of a note of `id` (`None` for none), `channel` and `key`; `None` for a
/// channel or key MIDI has not.
fn target(port: u16, id: Option<u32>, channel: u8, key: u8) -> Option<Pckn> {
    if channel >= 16 || key >= 128 {
        return None;
    }
    // CLAP's ids are below 2^31; a larger one names no note of the host's.
    let id = id.filter(|&id| i32::try_from(id).is_ok());
    Some(Pckn::new(
        port,
        u16::from(channel),
        u16::from(key),
        id.map_or(Match::All, Match::Specific),
    ))
}

/// Sends the processor's `events` to the host in `output`, after what is already there, in their order, each on the
/// note output of its MIDI output: notes and expressions as CLAP's note events, the rest as MIDI 2.0's events that the
/// output's of `packets` writes, for a host that takes them, or else as MIDI 1.0's, which has no controllers of a note.
/// An event the host has no room for, or that neither says, as a note of a channel or key MIDI has not, is lost. System
/// exclusive data points into `events`' bytes, which last until the processor's next block. A note's end is its note
/// off: no NOTE_END goes out. Allocates nothing.
pub(crate) fn send(events: Events<'_>, packets: &mut [PacketWriter], output: &mut OutputEvents) {
    for event in events {
        let port = u16::from(event.output);
        let time = u32::try_from(event.offset).unwrap_or(u32::MAX);
        let flags = if event.live {
            EventFlags::IS_LIVE
        } else {
            EventFlags::empty()
        };
        // An event the host has no room for is lost, as the host's own would be.
        let _ = match event.message {
            Message::NoteOn(note) => {
                let Some(target) = target(port, note.id, note.channel, note.key) else {
                    continue;
                };
                output.try_push(
                    NoteOnEvent::new(time, target, f64::from(note.velocity)).with_flags(flags),
                )
            }
            Message::NoteOff(note) => {
                let Some(target) = target(port, note.id, note.channel, note.key) else {
                    continue;
                };
                output.try_push(
                    NoteOffEvent::new(time, target, f64::from(note.velocity)).with_flags(flags),
                )
            }
            Message::Expression(change) => {
                let (Some(kind), Some(target)) = (
                    expression_type(change.kind),
                    target(port, change.id, change.channel, change.key),
                ) else {
                    continue;
                };
                output.try_push(
                    NoteExpressionEvent::new(time, target, kind, f64::from(change.value))
                        .with_flags(flags),
                )
            }
            Message::SysEx(bytes) => {
                // SAFETY: the bytes outlast the push, past which the host does not read them.
                output.try_push(unsafe { MidiSysExEvent::new(time, port, bytes) }.with_flags(flags))
            }
            message if let Some(packets) = packets.get_mut(usize::from(port)) => {
                packets.write(&message, |words| {
                    let _ = output.try_push(Midi2Event::new(time, port, words).with_flags(flags));
                });
                continue;
            }
            message => {
                let Some(bytes) = to_midi(&message) else {
                    continue;
                };
                output.try_push(MidiEvent::new(time, port, bytes).with_flags(flags))
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use clack_plugin::events::event_types::{NoteChokeEvent, ParamValueEvent};
    use clack_plugin::events::io::EventBuffer;
    use plugframe::EventBuffer as Room;

    use super::*;
    use crate::testing::{
        Arpeggiator, Drums, Effect, Polyphonic, Synth, Vocoder, with_main_thread,
    };

    fn pckn(channel: i16, key: i16, id: i32) -> Pckn {
        Pckn::from_raw(0, channel, key, id)
    }

    #[test]
    fn the_host_s_notes_and_midi_reach_the_processor_at_their_frames() {
        let sysex = [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7];
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(3, pckn(1, 60, 7), 0.5));
        input.push(&NoteOffEvent::new(4, pckn(1, 60, -1), 0.25));
        input.push(&NoteChokeEvent::new(5, pckn(2, 61, 8)));
        input.push(&NoteExpressionEvent::new(
            6,
            pckn(1, 60, 7),
            NoteExpressionType::Tuning,
            -12.0,
        ));
        input.push(&MidiEvent::new(7, NOTE_PORT, [0x93, 64, 127]));
        input.push(&MidiEvent::new(7, NOTE_PORT, [0x83, 64, 0]));
        input.push(&MidiEvent::new(8, NOTE_PORT, [0xB2, 74, 127]));
        input.push(&MidiEvent::new(8, NOTE_PORT, [0xE0, 0, 0x40]));
        // SAFETY: the bytes outlast the buffer's reads.
        input.push(&unsafe { MidiSysExEvent::new(9, NOTE_PORT, &sysex) });
        // None of the processor's: a system message, another port's MIDI and note, an expression of every key while
        // none is held, a parameter's change, and a choke of every key of another port.
        input.push(&MidiEvent::new(10, NOTE_PORT, [0xF8, 0, 0]));
        input.push(&MidiEvent::new(10, 1, [0x90, 64, 127]));
        input.push(&NoteOnEvent::new(10, Pckn::from_raw(1, 0, 60, -1), 1.0));
        input.push(&NoteExpressionEvent::new(
            10,
            pckn(-1, -1, -1),
            NoteExpressionType::Volume,
            1.0,
        ));
        input.push(&ParamValueEvent::new(
            10,
            ClapId::new(0),
            Pckn::match_all(),
            1.0,
        ));
        input.push(&NoteChokeEvent::new(10, Pckn::from_raw(1, -1, -1, -1)));
        let mut received = Room::new();
        let mut held = Held::new(true, false);
        receive(&input.as_input(), &mut held, |event| received.push(event));
        assert!(!held.any());
        let events: Vec<_> = received.events().iter().collect();
        assert_eq!(
            events,
            [
                Event::new(3, Message::NoteOn(Note::new(1, 60, 0.5).with_id(7))),
                Event::new(4, Message::NoteOff(Note::new(1, 60, 0.25))),
                Event::new(5, Message::NoteOff(Note::new(2, 61, 0.0).with_id(8))),
                Event::new(
                    6,
                    Message::Expression(
                        NoteExpression::new(1, 60, Expression::Tuning, -12.0).with_id(7)
                    )
                ),
                Event::new(7, Message::NoteOn(Note::new(3, 64, 1.0))),
                Event::new(7, Message::NoteOff(Note::new(3, 64, 0.0))),
                Event::new(
                    8,
                    Message::ControlChange {
                        channel: 2,
                        controller: 74,
                        value: 1.0,
                    }
                ),
                Event::new(
                    8,
                    Message::PitchBend {
                        channel: 0,
                        value: 0.0,
                    }
                ),
                Event::new(9, Message::SysEx(&sysex)),
            ]
        );
    }

    #[test]
    fn a_note_off_of_no_key_ends_each_note_held_that_it_names() {
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(1, pckn(0, 60, 5), 1.0));
        input.push(&MidiEvent::new(2, NOTE_PORT, [0x90, 62, 127]));
        input.push(&NoteOnEvent::new(3, pckn(1, 60, 9), 1.0));
        // By its id alone.
        input.push(&NoteOffEvent::new(4, pckn(-1, -1, 9), 0.5));
        // Every key of a channel.
        input.push(&NoteOffEvent::new(5, pckn(0, -1, -1), 0.25));
        input.push(&NoteOnEvent::new(6, pckn(2, 64, -1), 1.0));
        // Every note, as a host's "all notes off" chokes them.
        input.push(&NoteChokeEvent::new(7, pckn(-1, -1, -1)));
        let mut received = Room::new();
        let mut held = Held::new(true, false);
        let mut offs = Vec::new();
        receive(&input.as_input(), &mut held, |event| {
            if let Message::NoteOff(note) = event.message {
                offs.push((event.offset, note));
            }
            received.push(event)
        });
        assert_eq!(
            offs,
            [
                (4, Note::new(1, 60, 0.5).with_id(9)),
                (5, Note::new(0, 60, 0.25).with_id(5)),
                (5, Note::new(0, 62, 0.25)),
                (7, Note::new(2, 64, 0.0)),
            ]
        );
        assert!(!held.any());
        // A note off the processor does not take leaves its note held.
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(0, pckn(3, 70, -1), 1.0));
        input.push(&NoteChokeEvent::new(1, pckn(-1, -1, -1)));
        receive(&input.as_input(), &mut held, |event| {
            matches!(event.message, Message::NoteOn(_))
        });
        assert!(held.any());
        held.clear();
        assert!(!held.any());
    }

    #[test]
    fn all_sound_off_and_all_notes_off_end_the_notes_held_on_their_channel() {
        for controller in [120, 123] {
            let mut input = EventBuffer::new();
            input.push(&MidiEvent::new(0, NOTE_PORT, [0x90, 60, 127]));
            input.push(&NoteOnEvent::new(0, pckn(0, 62, 3), 1.0));
            input.push(&MidiEvent::new(0, NOTE_PORT, [0x91, 64, 127]));
            input.push(&MidiEvent::new(1, NOTE_PORT, [0xB0, controller, 0]));
            let mut held = Held::new(true, false);
            receive(&input.as_input(), &mut held, |_| true);
            assert!(
                held.any(),
                "controller {controller}: channel 1's note is held"
            );
            let mut input = EventBuffer::new();
            input.push(&MidiEvent::new(0, NOTE_PORT, [0x81, 64, 0]));
            receive(&input.as_input(), &mut held, |_| true);
            assert!(
                !held.any(),
                "controller {controller}: channel 0's notes ended with it"
            );
        }
    }

    /// All Sound Off on `channel` at frame `offset`.
    fn sound_off(offset: usize, channel: u8) -> Event<'static> {
        Event::new(
            offset,
            Message::ControlChange {
                channel,
                controller: 120,
                value: 0.0,
            },
        )
    }

    #[test]
    fn a_choke_of_no_key_silences_each_channel_it_names_after_its_notes_end() {
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(0, pckn(3, 60, 4), 1.0));
        input.push(&NoteOnEvent::new(0, pckn(3, 62, -1), 1.0));
        input.push(&NoteOnEvent::new(0, pckn(5, 64, 6), 1.0));
        // A key, and a note by its id alone: their note offs, no more.
        input.push(&NoteChokeEvent::new(1, pckn(-1, 62, -1)));
        input.push(&NoteChokeEvent::new(2, pckn(-1, -1, 6)));
        // Every key of a channel.
        input.push(&NoteChokeEvent::new(3, pckn(3, -1, -1)));
        // Every note, as a host's panic chokes them, none held now: the notes released may still sound.
        input.push(&NoteChokeEvent::new(4, pckn(-1, -1, -1)));
        let mut received = Room::new();
        let mut held = Held::new(true, false);
        receive(&input.as_input(), &mut held, |event| received.push(event));
        assert!(!held.any());
        let events: Vec<_> = received.events().iter().skip(3).collect();
        let mut expected = vec![
            Event::new(1, Message::NoteOff(Note::new(3, 62, 0.0))),
            Event::new(2, Message::NoteOff(Note::new(5, 64, 0.0).with_id(6))),
            Event::new(3, Message::NoteOff(Note::new(3, 60, 0.0).with_id(4))),
            sound_off(3, 3),
        ];
        expected.extend((0..16).map(|channel| sound_off(4, channel)));
        assert_eq!(events, expected);
    }

    #[test]
    fn a_velocity_and_an_expression_past_their_ranges_reach_the_processor_within_them() {
        for (given, velocity, tuning) in [
            (2.0, 1.0, 2.0),
            (-1.0, 0.0, -1.0),
            (1e300, 1.0, 120.0),
            (f64::NEG_INFINITY, 0.0, -120.0),
            (f64::NAN, 0.0, -120.0),
        ] {
            let mut input = EventBuffer::new();
            input.push(&NoteOnEvent::new(0, pckn(1, 60, -1), given));
            let tuned = NoteExpressionType::Tuning;
            input.push(&NoteExpressionEvent::new(1, pckn(1, 60, -1), tuned, given));
            input.push(&NoteExpressionEvent::new(2, pckn(1, -1, -1), tuned, given));
            input.push(&NoteOffEvent::new(3, pckn(1, 60, -1), given));
            input.push(&NoteOnEvent::new(4, pckn(1, 60, -1), 0.5));
            input.push(&NoteOffEvent::new(5, pckn(1, -1, -1), given));
            let mut received = Room::new();
            let mut held = Held::new(true, false);
            receive(&input.as_input(), &mut held, |event| received.push(event));
            let note = Note::new(1, 60, velocity);
            let tuning = NoteExpression::new(1, 60, Expression::Tuning, tuning);
            assert_eq!(
                received.events().iter().collect::<Vec<_>>(),
                [
                    Event::new(0, Message::NoteOn(note)),
                    Event::new(1, Message::Expression(tuning)),
                    Event::new(2, Message::Expression(tuning)),
                    Event::new(3, Message::NoteOff(note)),
                    Event::new(4, Message::NoteOn(Note::new(1, 60, 0.5))),
                    Event::new(5, Message::NoteOff(note)),
                ],
                "{given}"
            );
        }
    }

    #[test]
    fn an_expression_of_no_key_or_no_channel_reaches_each_note_held_that_it_names() {
        let tuning =
            |offset, pckn| NoteExpressionEvent::new(offset, pckn, NoteExpressionType::Tuning, 2.0);
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(0, pckn(2, 60, 11), 1.0));
        input.push(&NoteOnEvent::new(0, pckn(2, 61, 12), 1.0));
        input.push(&MidiEvent::new(0, NOTE_PORT, [0x95, 64, 127]));
        // A note by its id alone, and by its id on its channel.
        input.push(&tuning(1, pckn(-1, -1, 11)));
        input.push(&tuning(2, pckn(2, -1, 12)));
        // An id no note held has, and an id on a channel its note is not of: none reached.
        input.push(&tuning(3, pckn(-1, -1, 13)));
        input.push(&tuning(3, pckn(3, -1, 12)));
        // Every note of a channel, every note, and a key on every channel.
        input.push(&tuning(4, pckn(2, -1, -1)));
        input.push(&tuning(5, pckn(-1, -1, -1)));
        input.push(&tuning(6, pckn(-1, 64, -1)));
        // A note no longer held.
        input.push(&NoteOffEvent::new(7, pckn(2, 60, 11), 0.0));
        input.push(&tuning(8, pckn(-1, -1, 11)));
        let mut received = Room::new();
        let mut held = Held::new(true, false);
        receive(&input.as_input(), &mut held, |event| received.push(event));
        let changes: Vec<_> = received
            .events()
            .iter()
            .filter(|event| matches!(event.message, Message::Expression(_)))
            .collect();
        let change = |offset, channel, key, id: Option<u32>| {
            let change = NoteExpression::new(channel, key, Expression::Tuning, 2.0);
            let change = id.map_or(change, |id| change.with_id(id));
            Event::new(offset, Message::Expression(change))
        };
        assert_eq!(
            changes,
            [
                change(1, 2, 60, Some(11)),
                change(2, 2, 61, Some(12)),
                change(4, 2, 60, Some(11)),
                change(4, 2, 61, Some(12)),
                change(5, 2, 60, Some(11)),
                change(5, 2, 61, Some(12)),
                change(5, 5, 64, None),
                change(6, 5, 64, None),
            ]
        );
    }

    #[test]
    fn each_of_a_key_s_overlapping_notes_is_held_until_the_host_ends_it() {
        let mut input = EventBuffer::new();
        for id in [1, 2, 3, 4] {
            input.push(&NoteOnEvent::new(0, pckn(0, 60, id), 1.0));
        }
        input.push(&NoteOnEvent::new(0, pckn(0, 62, 5), 1.0));
        input.push(&NoteOffEvent::new(1, pckn(0, 60, 2), 0.0));
        // By its id alone, and every note of the channel.
        input.push(&NoteOffEvent::new(2, pckn(-1, -1, 1), 0.0));
        input.push(&NoteExpressionEvent::new(
            3,
            pckn(0, -1, -1),
            NoteExpressionType::Tuning,
            2.0,
        ));
        input.push(&NoteChokeEvent::new(4, pckn(0, -1, -1)));
        let mut received = Room::new();
        let mut held = Held::new(true, true);
        receive(&input.as_input(), &mut held, |event| received.push(event));
        assert!(!held.any());
        let off = |offset, key, id| {
            Event::new(offset, Message::NoteOff(Note::new(0, key, 0.0).with_id(id)))
        };
        let tuned = |key, id| {
            let change = NoteExpression::new(0, key, Expression::Tuning, 2.0);
            Event::new(3, Message::Expression(change.with_id(id)))
        };
        let events: Vec<_> = received.events().iter().skip(5).collect();
        assert_eq!(
            events,
            [
                off(1, 60, 2),
                off(2, 60, 1),
                tuned(60, 3),
                tuned(60, 4),
                tuned(62, 5),
                off(4, 60, 3),
                off(4, 60, 4),
                off(4, 62, 5),
                sound_off(4, 0),
            ]
        );
    }

    #[test]
    fn a_full_block_of_overlapping_notes_keeps_each_id_across_blocks() {
        let mut held = Held::new(true, true);
        let mut input = EventBuffer::new();
        let mut room = Room::new();
        let count = MAX_BLOCK_EVENTS as i32;
        for id in 0..count {
            input.push(&NoteOnEvent::new(0, pckn(0, 60, id), 1.0));
        }
        receive(&input.as_input(), &mut held, |event| room.push(event));
        assert_eq!(room.events().len(), count as usize);
        input.clear();
        room.clear();
        for id in 0..count {
            input.push(&NoteExpressionEvent::new(
                0,
                pckn(-1, -1, id),
                NoteExpressionType::Tuning,
                2.0,
            ));
        }
        receive(&input.as_input(), &mut held, |event| room.push(event));
        assert!(
            room.events()
                .iter()
                .map(|event| match event.message {
                    Message::Expression(change) => change.id,
                    _ => panic!("expected tuning"),
                })
                .eq((0..count as u32).map(Some))
        );
        input.clear();
        room.clear();
        for id in (0..count).rev() {
            input.push(&NoteOffEvent::new(0, pckn(-1, -1, id), 0.0));
        }
        receive(&input.as_input(), &mut held, |event| room.push(event));
        assert!(
            room.events()
                .iter()
                .map(|event| match event.message {
                    Message::NoteOff(note) => note.id,
                    _ => panic!("expected a note off"),
                })
                .eq((0..count as u32).rev().map(Some))
        );
        assert!(!held.any());
    }

    #[test]
    fn a_choke_can_silence_every_channel_with_a_full_block_of_notes_held() {
        let mut input = EventBuffer::new();
        for id in 0..MAX_BLOCK_EVENTS as i32 {
            input.push(&NoteOnEvent::new(0, pckn(0, 60, id), 1.0));
        }
        let mut held = Held::new(true, true);
        receive(&input.as_input(), &mut held, |_| true);
        input.clear();
        // The pedal would sustain notes ended by note offs alone.
        input.push(&MidiEvent::new(1, NOTE_PORT, [0xB0, 64, 127]));
        input.push(&NoteChokeEvent::new(2, pckn(-1, -1, -1)));
        let mut room = Room::new();
        receive(&input.as_input(), &mut held, |event| room.push(event));
        assert_eq!(room.dropped(), 0);
        assert!(!held.any());
        let mut events = room.events().iter().skip(1);
        let off = Event::new(2, Message::NoteOff(Note::new(0, 60, 0.0)));
        assert_eq!(events.next(), Some(off));
        assert!(events.eq((0..16).map(|channel| sound_off(2, channel))));
    }

    #[test]
    fn notes_past_the_room_for_overlapping_ones_end_with_their_key() {
        let mut held = Held::new(true, true);
        let room = held.notes.capacity();
        let mut input = EventBuffer::new();
        input.push(&MidiEvent::new(0, NOTE_PORT, [0x90, 60, 127]));
        for id in 0..MAX_BLOCK_EVENTS as i32 - 1 {
            input.push(&NoteOnEvent::new(0, pckn(0, 60, id), 1.0));
        }
        receive(&input.as_input(), &mut held, |_| true);
        input.clear();
        // If the processor refuses the note off, the new note cannot start either.
        input.push(&NoteOnEvent::new(1, pckn(0, 60, 9_999), 1.0));
        receive(&input.as_input(), &mut held, |event| {
            assert!(matches!(event.message, Message::NoteOff(_)));
            false
        });
        input.clear();
        for (channel, key) in (0..16).flat_map(|channel| (0..128).map(move |key| (channel, key))) {
            let id = MAX_BLOCK_EVENTS as i32 + i32::from(channel) * 128 + i32::from(key);
            input.push(&NoteOnEvent::new(1, pckn(channel, key, id), 1.0));
        }
        // The first note off by id also ends the MIDI note. An off without an id would end the whole key.
        let mut sent = Room::new();
        receive(&input.as_input(), &mut held, |event| sent.push(event));
        assert_eq!(held.notes.capacity(), room, "no allocation");
        assert_eq!(sent.dropped(), 0);
        let mut events = sent.events().iter();
        for id in 0..KEYS as u32 {
            // The first release made two places, every later one a single place.
            if id != 1 {
                let displaced = id.saturating_sub(1);
                let off = Message::NoteOff(Note::new(0, 60, 0.0).with_id(displaced));
                assert_eq!(events.next(), Some(Event::new(1, off)));
            }
            let new = Note::new((id / 128) as u8, (id % 128) as u8, 1.0)
                .with_id(MAX_BLOCK_EVENTS as u32 + id);
            assert_eq!(events.next(), Some(Event::new(1, Message::NoteOn(new))));
        }
        input.clear();
        input.push(&NoteOffEvent::new(2, pckn(0, 60, -1), 0.0));
        receive(&input.as_input(), &mut held, |_| true);
        assert!(
            !held
                .notes
                .iter()
                .any(|note| (note.channel, note.key) == (0, 60))
        );
        assert_eq!(held.notes.len(), KEYS - 1);
    }

    #[test]
    fn the_processor_s_events_follow_what_the_call_sent_in_their_order() {
        let sysex = [0xF0, 0x43, 0x10, 0xF7];
        let mut room = Room::new();
        for event in [
            Event::new(9, Message::SysEx(&sysex)),
            Event::new(
                5,
                Message::Expression(NoteExpression::new(0, 60, Expression::Pressure, 0.5)),
            ),
            Event::new(2, Message::NoteOn(Note::new(0, 60, 1.0).with_id(3))),
            Event::new(
                5,
                Message::ControlChange {
                    channel: 1,
                    controller: 7,
                    value: 1.0,
                },
            ),
            Event::new(
                6,
                Message::ProgramChange {
                    channel: 1,
                    program: 5,
                },
            ),
            Event::new(
                6,
                Message::ChannelPressure {
                    channel: 1,
                    pressure: 1.0,
                },
            ),
            Event::new(8, Message::NoteOff(Note::new(0, 60, 0.0))),
            // Neither a key nor a channel MIDI has: not sent.
            Event::new(3, Message::NoteOn(Note::new(0, 128, 1.0))),
            Event::new(
                3,
                Message::Expression(NoteExpression::new(16, 60, Expression::Pan, 0.5)),
            ),
        ] {
            assert!(room.push(event));
        }
        let mut sent = EventBuffer::new();
        let mut output = sent.as_output();
        // As the editor's edits go first, at the block's start.
        let _ = output.try_push(ParamValueEvent::new(
            0,
            ClapId::new(0),
            Pckn::match_all(),
            1.0,
        ));
        send(room.events(), &mut [], &mut output);
        let times: Vec<u32> = sent.iter().map(|event| event.header().time()).collect();
        assert_eq!(times, [0, 2, 5, 5, 6, 6, 8, 9]);
        let mut events = sent.iter().map(UnknownEvent::as_core_event);
        assert!(matches!(
            events.next(),
            Some(Some(CoreEventSpace::ParamValue(_)))
        ));
        let Some(Some(CoreEventSpace::NoteOn(on))) = events.next() else {
            panic!("the test panics");
        };
        assert_eq!(
            (on.pckn(), on.velocity()),
            (Pckn::new(0u16, 0u16, 60u16, 3u32), 1.0)
        );
        let Some(Some(CoreEventSpace::NoteExpression(change))) = events.next() else {
            panic!("the test panics");
        };
        assert_eq!(
            (change.pckn(), change.expression_type(), change.value()),
            (
                Pckn::new(0u16, 0u16, 60u16, Match::All),
                Some(NoteExpressionType::Pressure),
                0.5
            )
        );
        for expected in [[0xB1, 7, 127], [0xC1, 5, 0], [0xD1, 127, 0]] {
            let Some(Some(CoreEventSpace::Midi(midi))) = events.next() else {
                panic!("the test panics");
            };
            assert_eq!((midi.port_index(), midi.data()), (NOTE_PORT, expected));
        }
        let Some(Some(CoreEventSpace::NoteOff(off))) = events.next() else {
            panic!("the test panics");
        };
        assert_eq!(off.pckn(), Pckn::new(0u16, 0u16, 60u16, Match::All));
        let Some(Some(CoreEventSpace::MidiSysEx(bytes))) = events.next() else {
            panic!("the test panics");
        };
        // SAFETY: the bytes are `room`'s, which outlasts the read.
        assert_eq!(unsafe { bytes.data() }, sysex);
    }

    #[test]
    fn what_the_user_plays_live_is_so_to_the_processor_and_to_the_host() {
        let sysex = [0xF0, 0x43, 0x10, 0xF7];
        let live = EventFlags::IS_LIVE;
        let tuning = NoteExpressionType::Tuning;
        let mut input = EventBuffer::new();
        input.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0).with_flags(live));
        input.push(&NoteOnEvent::new(1, pckn(0, 61, 2), 1.0).with_flags(EventFlags::DONT_RECORD));
        input.push(&NoteExpressionEvent::new(2, pckn(0, 60, 1), tuning, 1.0).with_flags(live));
        // Of the note held that it names.
        input.push(&NoteExpressionEvent::new(3, pckn(-1, -1, 1), tuning, 2.0).with_flags(live));
        input.push(&MidiEvent::new(4, NOTE_PORT, [0xB0, 1, 64]).with_flags(live));
        let volume = [0x40B0_0700, 0x4000_0000, 0, 0];
        input.push(&Midi2Event::new(5, NOTE_PORT, volume).with_flags(live));
        // SAFETY: the bytes outlast the buffer's reads.
        input.push(&unsafe { MidiSysExEvent::new(6, NOTE_PORT, &sysex) }.with_flags(live));
        input.push(&NoteOffEvent::new(7, pckn(-1, -1, 1), 0.0).with_flags(live));
        // The end of the other note, and its channel's silence.
        input.push(&NoteChokeEvent::new(8, pckn(0, -1, -1)).with_flags(live));
        input.push(&MidiEvent::new(9, NOTE_PORT, [0xB0, 1, 0]));
        let mut received = Room::new();
        receive(&input.as_input(), &mut Held::new(true, false), |event| {
            received.push(event)
        });
        let expected: Vec<(usize, bool)> = [0, 1, 2, 3, 4, 5, 6, 7, 8, 8, 9]
            .map(|offset| (offset, offset != 1 && offset != 9))
            .to_vec();
        let heard: Vec<_> = received
            .events()
            .iter()
            .map(|event| (event.offset, event.live))
            .collect();
        assert_eq!(heard, expected);
        for packets in [&mut [][..], &mut [PacketWriter::default()]] {
            let mut sent = EventBuffer::new();
            send(received.events(), packets, &mut sent.as_output());
            let sent: Vec<_> = sent
                .iter()
                .map(|event| event.header())
                .map(|header| (header.time() as usize, header.flags() == live))
                .collect();
            assert_eq!(sent, expected);
        }
    }

    #[test]
    fn midi_2_0_comes_as_messages_and_goes_to_a_host_that_takes_it_as_packets() {
        let mut input = EventBuffer::new();
        input.push(&Midi2Event::new(
            1,
            NOTE_PORT,
            [0x4090_3C00, 0x8000_0000, 0, 0],
        ));
        input.push(&Midi2Event::new(
            2,
            NOTE_PORT,
            [0x40B0_0700, 0x4000_0000, 0, 0],
        ));
        input.push(&Midi2Event::new(3, 1, [0x4080_3C00, 0, 0, 0]));
        let mut received = Room::new();
        let mut held = Held::new(true, false);
        receive(&input.as_input(), &mut held, |event| received.push(event));
        assert!(held.any(), "another port's note off ends no note");
        let volume = Message::ControlChange {
            channel: 0,
            controller: 7,
            value: 0.25,
        };
        let events: Vec<_> = received.events().iter().collect();
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0].message, Message::NoteOn(note) if note.key == 60));
        assert_eq!(events[1], Event::new(2, volume));

        let mut sent = EventBuffer::new();
        let mut packets = [PacketWriter::default()];
        send(received.events(), &mut packets, &mut sent.as_output());
        let sent: Vec<_> = sent
            .iter()
            .map(|event| event.as_core_event().expect("the test panics"))
            .collect();
        let [CoreEventSpace::NoteOn(_), CoreEventSpace::Midi2(midi)] = sent[..] else {
            panic!("a note goes as CLAP's and a controller as MIDI 2.0's: {sent:?}");
        };
        assert_eq!(midi.data(), [0x40B0_0700, 0x4000_0000, 0, 0]);
    }

    #[test]
    fn each_midi_output_s_events_go_out_of_its_port_and_its_controllers_join_apart() {
        let cc = |controller, value: u8| Message::ControlChange {
            channel: 0,
            controller,
            value: f32::from(value) / 127.0,
        };
        let sysex = Message::SysEx(&[0xF0, 0x7D, 0xF7]);
        let mut room = Room::new();
        // Both outputs choose a registered controller, at the same time, and each sets its own.
        for (message, output) in [
            (Message::NoteOn(Note::new(0, 60, 1.0)), 0),
            (Message::NoteOn(Note::new(0, 60, 1.0)), 1),
            (cc(101, 0), 0),
            (cc(101, 0), 1),
            (cc(100, 0), 0),
            (cc(100, 1), 1),
            (cc(6, 2), 0),
            (cc(6, 2), 1),
            (sysex, 1),
        ] {
            assert!(room.push(Event::new(0, message).with_output(output)));
        }
        let mut sent = EventBuffer::new();
        let mut packets = [PacketWriter::default(), PacketWriter::default()];
        send(room.events(), &mut packets, &mut sent.as_output());
        let came: Vec<(u16, Option<u32>)> = sent
            .iter()
            .map(|event| match event.as_core_event() {
                Some(CoreEventSpace::NoteOn(on)) => {
                    let port = on.pckn().port_index.into_specific();
                    (port.expect("the test panics"), None)
                }
                Some(CoreEventSpace::Midi2(midi)) => (midi.port_index(), Some(midi.data()[0])),
                Some(CoreEventSpace::MidiSysEx(bytes)) => (bytes.port_index(), None),
                other => panic!("no such event was sent: {other:?}"),
            })
            .collect();
        assert_eq!(
            came,
            [
                (0, None),
                (1, None),
                (0, Some(0x4020_0000)),
                (1, Some(0x4020_0001)),
                (1, None)
            ]
        );
    }

    /// The names of `P`'s note ports, inputs and outputs.
    fn names<P: ClapPlugin>() -> (Vec<&'static [u8]>, Vec<&'static [u8]>) {
        with_main_thread::<P, _>(|main_thread| {
            let ports = |is_input| -> Vec<&'static [u8]> {
                (0..PluginNotePortsImpl::count(main_thread, is_input))
                    .map(|index| {
                        let port = note_port(note_ports::<P>(is_input), P::MPE, is_input, index)
                            .expect("the test panics");
                        assert_eq!(port.id, ClapId::new(index));
                        let mut dialects =
                            NoteDialects::CLAP | NoteDialects::MIDI | NoteDialects::MIDI2;
                        dialects.set(NoteDialects::MIDI_MPE, is_input && P::MPE);
                        assert_eq!(port.supported_dialects, dialects);
                        assert_eq!(port.preferred_dialect, Some(NoteDialect::Clap));
                        port.name
                    })
                    .collect()
            };
            (ports(true), ports(false))
        })
    }

    /// The voices a host reads: how many now, how many at most, and the flags.
    fn voices<P: ClapPlugin>(main_thread: &MainThread<'_, P>) -> (u32, u32, VoiceInfoFlags) {
        let voices = PluginVoiceInfoImpl::get(main_thread).expect("the test panics");
        (voices.voice_count, voices.voice_capacity, voices.flags)
    }

    #[test]
    fn a_plugin_has_the_note_ports_and_the_voices_it_declares() {
        let none: Vec<&[u8]> = Vec::new();
        let midi_in: Vec<&[u8]> = vec![b"MIDI In"];
        assert_eq!(names::<Effect>(), (none.clone(), none.clone()));
        assert_eq!(names::<Vocoder>(), (midi_in.clone(), none.clone()));
        assert_eq!(names::<Synth>(), (midi_in.clone(), none));
        assert_eq!(
            names::<Arpeggiator>(),
            (midi_in.clone(), vec![&b"MIDI Out"[..]])
        );
        assert_eq!(
            names::<Drums>(),
            (midi_in, vec![&b"Kick"[..], &b"Snare"[..]])
        );
        assert!(note_port(note_ports::<Synth>(true), true, true, 1).is_none());
        with_main_thread::<Synth, _>(|main_thread| {
            assert_eq!(voices(main_thread), (16, 16, VoiceInfoFlags::empty()));
        });
        with_main_thread::<Polyphonic, _>(|main_thread| {
            let overlapping = VoiceInfoFlags::SUPPORTS_OVERLAPPING_NOTES;
            for (gain, count) in [(1.0, 16), (0.0, 1)] {
                let parameters = &main_thread.shared.instance.parameters;
                parameters.set_plain(0usize, gain);
                assert_eq!(voices(main_thread), (count, 16, overlapping));
            }
        });
        with_main_thread::<Effect, _>(|main_thread| {
            assert!(PluginVoiceInfoImpl::get(main_thread).is_none());
        });
    }
}
