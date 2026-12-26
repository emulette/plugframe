//! MPE, MIDI Polyphonic Expression, from plain MIDI: each note on a channel of its own, whose pitch bend, pressure and
//! brightness are the note's. VST3 hosts turn it into note expressions by themselves; CLAP, AU and AAX hosts send it as
//! MIDI, which `Mpe` turns into the messages a host that gives notes expressions sends, so that the plugin plays both
//! alike:
//!
//! ```
//! use plugframe::mpe::{Mpe, Zone};
//! use plugframe::{Expression, Message, Note};
//!
//! let mut mpe = Mpe::new();
//! mpe.set_zone(Zone::Lower, 15);
//! let mut tuning = 0.0;
//! for message in [
//!     Message::PitchBend { channel: 1, value: 0.25 },
//!     Message::NoteOn(Note::new(1, 60, 1.0)),
//! ] {
//!     mpe.read(message, |message| match message {
//!         Message::Expression(change) if change.kind == Expression::Tuning => tuning = change.value,
//!         _ => {}
//!     });
//! }
//! assert_eq!(tuning, 12.0, "a quarter of 48 semitones");
//! ```

use crate::event::{Expression, Message, Note, NoteExpression};
use crate::rpn::{self, RpnReader};

const CHANNELS: u8 = 16;
/// The most members a zone has: every channel but its manager's.
const MOST_MEMBERS: u8 = CHANNELS - 1;
/// The most members two zones have between them: every channel but their managers'.
const MOST_SHARED: u8 = CHANNELS - 2;

/// How far a pitch bend reaches each way in a zone set anew, in semitones: a member's and the manager's.
const MEMBER_RANGE: f32 = 48.0;
const MANAGER_RANGE: f32 = 2.0;

/// The controller that is a note's brightness.
const BRIGHTNESS: u8 = 74;
/// The controllers that set a parameter number, by its data entry or by steps, and those that choose one.
const DATA_INCREMENT: u8 = 96;
const DATA_DECREMENT: u8 = 97;
/// The channel mode messages that change what a channel's notes have, or end them.
const ALL_SOUND_OFF: u8 = 120;
const RESET_ALL_CONTROLLERS: u8 = 121;
const ALL_NOTES_OFF: u8 = 123;

/// A part of the channels that MPE plays notes on: a manager channel, for what is every note's, and beside it member
/// channels, which each play a note at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Zone {
    /// The manager on channel 0, the members from channel 1 up.
    Lower,
    /// The manager on channel 15, the members from channel 14 down.
    Upper,
}

impl Zone {
    const BOTH: [Self; 2] = [Self::Lower, Self::Upper];

    const fn manager(self) -> u8 {
        match self {
            Self::Lower => 0,
            Self::Upper => CHANNELS - 1,
        }
    }

    const fn other(self) -> Self {
        match self {
            Self::Lower => Self::Upper,
            Self::Upper => Self::Lower,
        }
    }

    /// The manager's channel for 0, the `count`th member's for another of at most `MOST_MEMBERS`.
    const fn channel(self, count: u8) -> u8 {
        self.manager().abs_diff(count)
    }
}

/// A zone's members and its pitch bends' ranges, in semitones.
#[derive(Debug, Clone, Copy)]
struct Zoned {
    /// None for a zone there is not.
    members: u8,
    member_range: f32,
    manager_range: f32,
}

impl Zoned {
    const fn new(members: u8) -> Self {
        Self {
            members,
            member_range: MEMBER_RANGE,
            manager_range: MANAGER_RANGE,
        }
    }
}

/// What a channel is in a zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    zone: Zone,
    /// It is the zone's manager channel, or else a member.
    is_manager: bool,
}

/// What a channel of a zone has, which its notes take.
#[derive(Debug, Clone, Copy)]
struct Channel {
    /// Its pitch bend, -1 to 1.
    bend: f32,
    /// The tuning its notes were last given, its bend and the manager's, in semitones.
    tuning: f32,
    pressure: f32,
    brightness: f32,
}

impl Channel {
    /// As a note has them that no expression changed.
    const REST: Self = Self {
        bend: 0.0,
        tuning: 0.0,
        pressure: 0.0,
        brightness: 0.5,
    };
}

/// A channel's notes that its changes reach, a bit of each key.
#[derive(Debug, Clone, Copy, Default)]
struct Notes {
    held: u128,
    /// Those that ended since a note last started on the channel, which may sound on through their release.
    ended: u128,
}

impl Notes {
    /// Notes that every note ended, its sound too if `silenced`.
    fn end_all(&mut self, silenced: bool) {
        self.ended = if silenced { 0 } else { self.ended | self.held };
        self.held = 0;
    }
}

/// The bit of `key`; none of a key there is not.
fn key_bit(key: u8) -> u128 {
    1u128.checked_shl(key.into()).unwrap_or(0)
}

/// Reads MPE from plain MIDI, as CLAP, AU and AAX hosts send it: each note on a channel of its own, whose bend, pressure
/// and brightness (controller 74) are the note's.
///
/// A plugin holds one, passes each message through `read`, and handles what comes out as from a host that gives notes
/// expressions of their own. Outside a zone every message passes as it is.
///
/// In a zone:
///
/// - A member channel's pitch bend becomes the `Expression::Tuning` of its notes, in semitones, with the manager's added;
///   its channel pressure their `Expression::Pressure`; and its controller 74 their `Expression::Brightness`.
/// - The manager channel's bend tunes every note of the zone, those on its own channel too, and its pressure and
///   controller 74 go to every note as the notes' own channels' would. Its other controllers and its program changes are
///   given once for each of the zone's channels, the manager's first, so that a plugin that keeps a sustain pedal for each
///   channel needs to know nothing of zones.
/// - A note that starts gets, right after its start, the tuning, the pressure and the brightness its channel already has,
///   where they differ from a note's at rest, 0, 0 and 0.5: MPE sends them ahead of the note. One that ended goes on
///   being changed until another starts on its channel, for its release.
/// - The controllers that set parameter numbers pass once, as they are.
///
/// There is no zone at first. A host or a controller that sends MPE's configuration message sets them, but not every one
/// sends it: give the user a switch that sets one (`set_zone`), as most MPE instruments have.
///
/// A plugin that uses it says that it takes MPE (`Plugin::MPE`). It allocates nothing.
#[derive(Debug, Clone)]
pub struct Mpe {
    rpn: RpnReader,
    lower: Zoned,
    upper: Zoned,
    channels: [Channel; CHANNELS as usize],
    notes: [Notes; CHANNELS as usize],
}

impl Default for Mpe {
    fn default() -> Self {
        Self::new()
    }
}

impl Mpe {
    /// A reader without a zone.
    pub fn new() -> Self {
        Self {
            rpn: RpnReader::new(),
            lower: Zoned::new(0),
            upper: Zoned::new(0),
            channels: [Channel::REST; CHANNELS as usize],
            notes: [Notes::default(); CHANNELS as usize],
        }
    }

    /// Sets `zone` to `members` member channels, at most 15, or to none with 0, as MPE's configuration message does: its
    /// bend ranges go back to 48 semitones for the members and 2 for the manager, and the channels it takes leave the
    /// other zone. A channel that comes into a zone or leaves one starts at rest. Call it as the user's setting changes,
    /// not at each block; the notes held keep the tuning they have until the next bend.
    pub fn set_zone(&mut self, zone: Zone, members: u8) {
        self.configure(zone, members);
        self.tune(zone, &mut |_| {});
    }

    /// How many member channels `zone` has; 0 where there is no such zone.
    pub fn members(&self, zone: Zone) -> u8 {
        self.zoned(zone).members
    }

    /// Forgets the notes and what the channels have, for a processor's reset. The zones and their bend ranges stay.
    pub fn reset(&mut self) {
        self.rpn = RpnReader::new();
        self.channels = [Channel::REST; CHANNELS as usize];
        self.notes = [Notes::default(); CHANNELS as usize];
    }

    /// Gives `take` what `message` is to a plugin that plays notes with expressions of their own, none, one or more, in
    /// order. Allocates nothing.
    pub fn read(&mut self, message: Message<'_>, mut take: impl FnMut(Message<'_>)) {
        match message {
            Message::NoteOn(note) => {
                take(message);
                self.start(note, &mut take);
            }
            Message::NoteOff(note) => {
                if let Some(notes) = self.notes.get_mut(usize::from(note.channel)) {
                    let key = key_bit(note.key) & notes.held;
                    notes.held &= !key;
                    notes.ended |= key;
                }
                take(message);
            }
            Message::PitchBend { channel, value } => match self.place(channel) {
                Some(place) => {
                    self.channels[usize::from(channel)].bend = value;
                    self.tune(place.zone, &mut take);
                }
                None => take(message),
            },
            Message::ChannelPressure { channel, pressure } if self.place(channel).is_some() => {
                self.change(channel, Expression::Pressure, pressure, &mut take);
            }
            Message::ControlChange {
                channel,
                controller,
                value,
            } => self.control(channel, controller, value, &mut take),
            Message::ProgramChange { channel, program } => {
                for channel in self.reached(channel) {
                    take(Message::ProgramChange { channel, program });
                }
            }
            _ => take(message),
        }
    }

    /// Notes that `note` starts, and gives `take` what its channel already has that a note at rest has not.
    fn start(&mut self, note: Note, take: &mut impl FnMut(Message<'_>)) {
        let Some(notes) = self.notes.get_mut(usize::from(note.channel)) else {
            return;
        };
        notes.ended = 0;
        notes.held |= key_bit(note.key);
        if self.place(note.channel).is_none() {
            return;
        }
        let has = self.channels[usize::from(note.channel)];
        for (kind, value, rest) in [
            (Expression::Tuning, has.tuning, Channel::REST.tuning),
            (Expression::Pressure, has.pressure, Channel::REST.pressure),
            (
                Expression::Brightness,
                has.brightness,
                Channel::REST.brightness,
            ),
        ] {
            if value != rest {
                let change = NoteExpression::new(note.channel, note.key, kind, value);
                take(Message::Expression(match note.id {
                    Some(id) => change.with_id(id),
                    None => change,
                }));
            }
        }
    }

    /// Reads the change of `controller` of `channel` to `value`.
    fn control(
        &mut self,
        channel: u8,
        controller: u8,
        value: f32,
        take: &mut impl FnMut(Message<'_>),
    ) {
        let message = Message::ControlChange {
            channel,
            controller,
            value,
        };
        let set = self.rpn.read(&message);
        let place = self.place(channel);
        match (controller, place) {
            (BRIGHTNESS, Some(_)) => {
                self.change(channel, Expression::Brightness, value, take);
            }
            (
                rpn::DATA_ENTRY
                | rpn::DATA_ENTRY_FINE
                | DATA_INCREMENT
                | DATA_DECREMENT
                | rpn::ASSIGNABLE_INDEX..=rpn::REGISTERED_BANK,
                _,
            ) => take(message),
            _ => {
                for channel in self.reached(channel) {
                    take(Message::ControlChange {
                        channel,
                        controller,
                        value,
                    });
                }
            }
        }
        match (controller, place) {
            (ALL_SOUND_OFF | ALL_NOTES_OFF, _) => {
                for channel in self.reached(channel) {
                    if let Some(notes) = self.notes.get_mut(usize::from(channel)) {
                        notes.end_all(controller == ALL_SOUND_OFF);
                    }
                }
            }
            // The plugin sets back what it was given as controllers; what it was given as expressions is set back here.
            (RESET_ALL_CONTROLLERS, Some(place)) => {
                for channel in self.reached(channel) {
                    self.channels[usize::from(channel)].bend = Channel::REST.bend;
                }
                self.tune(place.zone, take);
                self.change(channel, Expression::Pressure, Channel::REST.pressure, take);
            }
            _ => {}
        }
        if let Some(set) = set {
            self.set(set, take);
        }
    }

    /// Takes a parameter number set: MPE's configuration message, or a bend range.
    fn set(&mut self, set: rpn::Rpn, take: &mut impl FnMut(Message<'_>)) {
        if let Some((semitones, cents)) = set.bend_range() {
            let Some(place) = self.place(set.channel) else {
                return;
            };
            let range = f32::from(semitones) + f32::from(cents) / 100.0;
            let zoned = self.zoned_mut(place.zone);
            if place.is_manager {
                zoned.manager_range = range;
            } else {
                zoned.member_range = range;
            }
            self.tune(place.zone, take);
        } else if !set.assignable
            && set.number == rpn::MPE_CONFIGURATION
            && let Some(zone) = Zone::BOTH
                .into_iter()
                .find(|zone| zone.manager() == set.channel)
            // MPE has more members reserved, a message of which sets nothing.
            && let Ok(members @ 0..=MOST_MEMBERS) = u8::try_from(set.value >> 7)
        {
            self.configure(zone, members);
            self.tune(zone, take);
        }
    }

    /// Sets `zone` to `members` members, with the bend ranges MPE gives it, as `set_zone` says.
    fn configure(&mut self, zone: Zone, members: u8) {
        let before: [Option<Place>; CHANNELS as usize] =
            std::array::from_fn(|channel| self.place(channel as u8));
        let members = members.min(MOST_MEMBERS);
        *self.zoned_mut(zone) = Zoned::new(members);
        if members > 0 {
            let other = self.zoned_mut(zone.other());
            other.members = other.members.min(MOST_SHARED.saturating_sub(members));
        }
        for (channel, before) in (0..CHANNELS).zip(before) {
            if self.place(channel) != before {
                self.channels[usize::from(channel)] = Channel::REST;
            }
        }
    }

    /// Tunes the channels of `zone` by their bends and their ranges, and gives `take` the tuning of the notes of each
    /// where that changed it.
    fn tune(&mut self, zone: Zone, take: &mut impl FnMut(Message<'_>)) {
        let Zoned {
            members,
            member_range,
            manager_range,
        } = *self.zoned(zone);
        if members == 0 {
            return;
        }
        let manager = self.channels[usize::from(zone.manager())].bend * manager_range;
        let range = Expression::Tuning.range();
        for count in 0..=members {
            let channel = zone.channel(count);
            let has = &mut self.channels[usize::from(channel)];
            let own = if count == 0 {
                0.0
            } else {
                has.bend * member_range
            };
            let tuning = (own + manager).clamp(*range.start(), *range.end());
            if tuning != has.tuning {
                has.tuning = tuning;
                self.express(channel, Expression::Tuning, tuning, take);
            }
        }
    }

    /// Changes `kind`, the pressure or the brightness, to `value` for the channels a message of `channel` is for, and
    /// gives `take` the changes of their notes.
    fn change(
        &mut self,
        channel: u8,
        kind: Expression,
        value: f32,
        take: &mut impl FnMut(Message<'_>),
    ) {
        for channel in self.reached(channel) {
            let has = &mut self.channels[usize::from(channel)];
            if kind == Expression::Pressure {
                has.pressure = value;
            } else {
                has.brightness = value;
            }
            self.express(channel, kind, value, take);
        }
    }

    /// Gives `take` the change of `kind` to `value` of each note of `channel` that changes reach, key by key.
    fn express(
        &self,
        channel: u8,
        kind: Expression,
        value: f32,
        take: &mut impl FnMut(Message<'_>),
    ) {
        let notes = self.notes[usize::from(channel)];
        let mut keys = notes.held | notes.ended;
        while keys != 0 {
            let key = keys.trailing_zeros() as u8;
            keys &= keys - 1;
            take(Message::Expression(NoteExpression::new(
                channel, key, kind, value,
            )));
        }
    }

    /// What `channel` is in a zone; `None` outside of both, and for a channel there is not.
    fn place(&self, channel: u8) -> Option<Place> {
        if channel >= CHANNELS {
            return None;
        }
        Zone::BOTH.into_iter().find_map(|zone| {
            let members = self.zoned(zone).members;
            let count = channel.abs_diff(zone.manager());
            (members > 0 && count <= members).then_some(Place {
                zone,
                is_manager: count == 0,
            })
        })
    }

    /// The channels a message of `channel` is for: every one of a zone, the manager's first, for a manager's, and
    /// otherwise its own.
    fn reached(&self, channel: u8) -> impl Iterator<Item = u8> + use<> {
        let zone = self
            .place(channel)
            .filter(|place| place.is_manager)
            .map(|place| place.zone);
        let members = zone.map_or(0, |zone| self.zoned(zone).members);
        (0..=members).map(move |count| zone.map_or(channel, |zone| zone.channel(count)))
    }

    fn zoned(&self, zone: Zone) -> &Zoned {
        match zone {
            Zone::Lower => &self.lower,
            Zone::Upper => &self.upper,
        }
    }

    fn zoned_mut(&mut self, zone: Zone) -> &mut Zoned {
        match zone {
            Zone::Lower => &mut self.lower,
            Zone::Upper => &mut self.upper,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(channel: u8, key: u8) -> Message<'static> {
        Message::NoteOn(Note::new(channel, key, 1.0))
    }

    fn off(channel: u8, key: u8) -> Message<'static> {
        Message::NoteOff(Note::new(channel, key, 0.0))
    }

    fn bend(channel: u8, value: f32) -> Message<'static> {
        Message::PitchBend { channel, value }
    }

    fn press(channel: u8, pressure: f32) -> Message<'static> {
        Message::ChannelPressure { channel, pressure }
    }

    fn control(channel: u8, controller: u8, value: f32) -> Message<'static> {
        Message::ControlChange {
            channel,
            controller,
            value,
        }
    }

    fn program(channel: u8) -> Message<'static> {
        Message::ProgramChange {
            channel,
            program: 5,
        }
    }

    /// The controllers that set the registered number `index` on `channel` to `value`, 0 to 127.
    fn rpn(channel: u8, index: u8, value: u8) -> [Message<'static>; 3] {
        [(101, 0), (100, index), (6, value)]
            .map(|(controller, value)| control(channel, controller, f32::from(value) / 127.0))
    }

    fn change(channel: u8, key: u8, kind: Expression, value: f32) -> Message<'static> {
        Message::Expression(NoteExpression::new(channel, key, kind, value))
    }

    fn tuned(channel: u8, key: u8, semitones: f32) -> Message<'static> {
        change(channel, key, Expression::Tuning, semitones)
    }

    fn pressed(channel: u8, key: u8, pressure: f32) -> Message<'static> {
        change(channel, key, Expression::Pressure, pressure)
    }

    fn bright(channel: u8, key: u8, brightness: f32) -> Message<'static> {
        change(channel, key, Expression::Brightness, brightness)
    }

    /// What `mpe` makes of `messages`, borrowing nothing: system exclusive data is none of the tests'.
    fn read(mpe: &mut Mpe, messages: &[Message<'static>]) -> Vec<Message<'static>> {
        let mut given = Vec::new();
        for &message in messages {
            mpe.read(message, |message| {
                given.push(match message {
                    Message::NoteOn(note) => Message::NoteOn(note),
                    Message::NoteOff(note) => Message::NoteOff(note),
                    Message::Expression(change) => Message::Expression(change),
                    Message::ControlChange {
                        channel,
                        controller,
                        value,
                    } => control(channel, controller, value),
                    Message::ProgramChange { channel, .. } => program(channel),
                    Message::ChannelPressure { channel, pressure } => press(channel, pressure),
                    Message::PitchBend { channel, value } => bend(channel, value),
                    other => panic!("{other:?} is none of the tests'"),
                });
            });
        }
        given
    }

    /// A reader with a lower zone of `lower` members and an upper one of `upper`.
    fn zones(lower: u8, upper: u8) -> Mpe {
        let mut mpe = Mpe::new();
        mpe.set_zone(Zone::Lower, lower);
        mpe.set_zone(Zone::Upper, upper);
        mpe
    }

    fn members(mpe: &Mpe) -> (u8, u8) {
        (mpe.members(Zone::Lower), mpe.members(Zone::Upper))
    }

    #[test]
    fn each_message_becomes_what_a_host_with_note_expressions_gives() {
        type Case = (
            &'static str,
            (u8, u8),
            Vec<Message<'static>>,
            Vec<Message<'static>>,
        );
        let everything = vec![
            on(1, 60),
            bend(1, 0.5),
            press(1, 0.5),
            control(1, 74, 1.0),
            control(0, 64, 1.0),
            program(0),
            off(1, 60),
        ];
        let cases: Vec<Case> = vec![
            ("no zone", (0, 0), everything.clone(), everything.clone()),
            (
                "a channel outside the zone, and one there is not",
                (0, 3),
                [
                    everything.clone(),
                    vec![bend(16, 1.0), control(200, 74, 1.0)],
                ]
                .concat(),
                [everything, vec![bend(16, 1.0), control(200, 74, 1.0)]].concat(),
            ),
            (
                "a member's gestures are its note's",
                (15, 0),
                vec![
                    on(1, 60),
                    on(2, 64),
                    bend(1, 0.25),
                    press(2, 0.75),
                    control(1, 74, 1.0),
                ],
                vec![
                    on(1, 60),
                    on(2, 64),
                    tuned(1, 60, 12.0),
                    pressed(2, 64, 0.75),
                    bright(1, 60, 1.0),
                ],
            ),
            (
                "what comes ahead of a note follows its start",
                (15, 0),
                vec![
                    bend(1, -0.25),
                    press(1, 0.5),
                    control(1, 74, 0.25),
                    on(1, 60),
                    on(2, 60),
                ],
                vec![
                    on(1, 60),
                    tuned(1, 60, -12.0),
                    pressed(1, 60, 0.5),
                    bright(1, 60, 0.25),
                    on(2, 60),
                ],
            ),
            (
                "a note's id names it as it starts",
                (15, 0),
                vec![
                    press(1, 0.5),
                    Message::NoteOn(Note::new(1, 60, 1.0).with_id(7)),
                ],
                vec![
                    Message::NoteOn(Note::new(1, 60, 1.0).with_id(7)),
                    Message::Expression(
                        NoteExpression::new(1, 60, Expression::Pressure, 0.5).with_id(7),
                    ),
                ],
            ),
            (
                "the manager's bend is added to every note's, its own channel's too",
                (0, 2),
                vec![
                    on(15, 40),
                    on(14, 60),
                    on(13, 64),
                    on(12, 67),
                    bend(14, 0.25),
                    bend(15, 0.5),
                    on(13, 65),
                ],
                vec![
                    on(15, 40),
                    on(14, 60),
                    on(13, 64),
                    on(12, 67),
                    tuned(14, 60, 12.0),
                    tuned(15, 40, 1.0),
                    tuned(14, 60, 13.0),
                    tuned(13, 64, 1.0),
                    on(13, 65),
                    tuned(13, 65, 1.0),
                ],
            ),
            (
                "the manager's pressure and brightness go to every note, and to those that start",
                (2, 0),
                vec![
                    on(0, 40),
                    on(1, 60),
                    press(0, 0.5),
                    control(0, 74, 1.0),
                    on(2, 64),
                ],
                vec![
                    on(0, 40),
                    on(1, 60),
                    pressed(0, 40, 0.5),
                    pressed(1, 60, 0.5),
                    bright(0, 40, 1.0),
                    bright(1, 60, 1.0),
                    on(2, 64),
                    pressed(2, 64, 0.5),
                    bright(2, 64, 1.0),
                ],
            ),
            (
                "the manager's pedal and program are each channel's, a member's its own",
                (0, 2),
                vec![
                    control(15, 64, 1.0),
                    program(15),
                    control(14, 64, 0.0),
                    program(13),
                ],
                vec![
                    control(15, 64, 1.0),
                    control(14, 64, 1.0),
                    control(13, 64, 1.0),
                    program(15),
                    program(14),
                    program(13),
                    control(14, 64, 0.0),
                    program(13),
                ],
            ),
            (
                "a note goes on being changed through its release, until another starts",
                (15, 0),
                vec![
                    on(1, 60),
                    off(1, 60),
                    press(1, 0.5),
                    on(1, 64),
                    press(1, 0.25),
                ],
                vec![
                    on(1, 60),
                    off(1, 60),
                    pressed(1, 60, 0.5),
                    on(1, 64),
                    pressed(1, 64, 0.5),
                    pressed(1, 64, 0.25),
                ],
            ),
            (
                "all sound off leaves no note to change, where all notes off leaves releases",
                (1, 0),
                vec![
                    on(1, 60),
                    control(0, 123, 0.0),
                    press(1, 0.5),
                    control(0, 120, 0.0),
                    press(1, 0.25),
                ],
                vec![
                    on(1, 60),
                    control(0, 123, 0.0),
                    control(1, 123, 0.0),
                    pressed(1, 60, 0.5),
                    control(0, 120, 0.0),
                    control(1, 120, 0.0),
                ],
            ),
            (
                "reset all controllers sets back the bend and the pressure",
                (15, 0),
                vec![
                    on(1, 60),
                    bend(1, 0.25),
                    press(1, 0.5),
                    control(1, 121, 0.0),
                    on(1, 64),
                ],
                vec![
                    on(1, 60),
                    tuned(1, 60, 12.0),
                    pressed(1, 60, 0.5),
                    control(1, 121, 0.0),
                    tuned(1, 60, 0.0),
                    pressed(1, 60, 0.0),
                    on(1, 64),
                ],
            ),
        ];
        for (what, (lower, upper), messages, expected) in cases {
            let given = read(&mut zones(lower, upper), &messages);
            assert_eq!(given, expected, "{what}");
        }
    }

    #[test]
    fn a_configuration_message_or_the_plugin_sets_a_zone_which_takes_its_channels_from_the_other() {
        for (lower, upper, zones) in [
            (15, 0, (15, 0)),
            (200, 0, (15, 0)),
            (7, 7, (7, 7)),
            (10, 7, (7, 7)),
            (3, 15, (0, 15)),
            (15, 1, (13, 1)),
            (3, 14, (0, 14)),
        ] {
            assert_eq!(
                members(&self::zones(lower, upper)),
                zones,
                "{lower}, {upper}"
            );
        }
        let mut mpe = Mpe::new();
        let messages = rpn(0, 6, 15);
        assert_eq!(read(&mut mpe, &messages), messages, "each passes once");
        assert_eq!(members(&mpe), (15, 0));
        read(&mut mpe, &rpn(15, 6, 5));
        assert_eq!(members(&mpe), (9, 5));
        read(&mut mpe, &rpn(3, 6, 2));
        read(&mut mpe, &rpn(0, 6, 16));
        assert_eq!(
            members(&mpe),
            (9, 5),
            "a member's sets none, nor 16 members"
        );
        read(&mut mpe, &rpn(15, 6, 0));
        assert_eq!(members(&mpe), (9, 0));
    }

    #[test]
    fn a_bend_range_is_every_member_s_or_the_manager_s_until_the_zone_is_set_anew() {
        let mut mpe = zones(15, 0);
        read(
            &mut mpe,
            &[on(1, 60), on(2, 64), bend(2, 0.5), bend(0, 0.5)],
        );
        let given = read(&mut mpe, &rpn(1, 0, 24));
        assert_eq!(given[..3], rpn(1, 0, 24), "the controllers pass");
        assert_eq!(given[3..], [tuned(2, 64, 13.0)]);
        let given = read(&mut mpe, &rpn(0, 0, 12));
        assert_eq!(given[3..], [tuned(1, 60, 6.0), tuned(2, 64, 18.0)]);
        // The fine half gives cents.
        let given = read(&mut mpe, &[control(0, 38, 50.0 / 127.0)]);
        assert_eq!(given[1..], [tuned(1, 60, 6.25), tuned(2, 64, 18.25)]);
        let given = read(&mut mpe, &rpn(0, 6, 15));
        assert_eq!(given[3..], [tuned(1, 60, 1.0), tuned(2, 64, 25.0)]);

        read(&mut mpe, &rpn(1, 0, 24));
        mpe.set_zone(Zone::Lower, 15);
        assert_eq!(
            read(&mut mpe, &[on(2, 65)]),
            [on(2, 65), tuned(2, 65, 25.0)]
        );
        // Past an expression's range.
        read(&mut mpe, &rpn(1, 0, 127));
        assert_eq!(read(&mut mpe, &[bend(1, 1.0)]), [tuned(1, 60, 120.0)]);
    }

    #[test]
    fn a_channel_that_leaves_a_zone_starts_at_rest_and_a_reset_leaves_the_zones() {
        let mut mpe = zones(15, 0);
        read(&mut mpe, &rpn(1, 0, 24));
        read(&mut mpe, &[on(1, 60), bend(1, 0.5), press(14, 0.5)]);
        mpe.set_zone(Zone::Upper, 1);
        assert_eq!(read(&mut mpe, &[on(14, 60)]), [on(14, 60)]);
        mpe.reset();
        assert_eq!(members(&mpe), (13, 1));
        assert_eq!(read(&mut mpe, &[bend(1, 1.0)]), [], "no note plays");
        assert_eq!(
            read(&mut mpe, &[on(1, 60)]),
            [on(1, 60), tuned(1, 60, 24.0)],
            "the range stays"
        );
    }
}
