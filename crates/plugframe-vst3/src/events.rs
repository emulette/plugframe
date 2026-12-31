//! Notes and MIDI as VST3 hosts give and take them, for a plugin that takes or sends them: the host's events of a
//! process call, notes, poly pressure, note expressions, scales, chords and system exclusive data, with the changes of
//! the MIDI controllers' parameters turned back into the events they were, and the plugin's own events back to the
//! host, its controllers, pressure, pitch bend and program changes as MIDI's (`LegacyMIDICCOutEvent`).
//!
//! VST3 names a note expression's note by its id alone: the notes the host gives ids are kept, as they start, with their
//! channel and key, which plugframe's expressions carry. An expression of a note not kept is dropped. A note on's
//! tuning follows it as the note's tuning expression, which names the note by its id too: a note without one plays
//! untuned. Every id but -1 is one, negative ones too, as those another plugin gives the notes it sends. A note's
//! articulation comes and goes as an event of its own beside the note's (`articulations`).
//!
//! The notes the plugin sends go out under ids of VST3's range for plugins, which plugframe gives them as they start,
//! whether the plugin gave them one or not: a plugin's own id could be the host's of another note. What the plugin
//! sends of a note goes out under the same: with an id, of the note it sent under that id, key and channel, and without
//! one of every note of the key and channel, an event for each. So the notes plugframe ends for the plugin, as after a
//! reset, end under the ids they started under. Each of the plugin's MIDI outputs is an event bus: their notes have ids
//! of one range, and what the plugin sends through one is of its notes alone.

use std::ops::RangeInclusive;
use std::slice;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use plugframe::wrapper::to_midi;
use plugframe::{
    Chord, Event, Events, Expression, MAX_BLOCK_EVENTS, Message, Note, NoteExpression,
    NoteExpressionLane, Scale,
};
use vst3::ComRef;
use vst3::Steinberg::Vst::ControllerNumbers_::{kAfterTouch, kCtrlProgramChange, kPitchBend};
use vst3::Steinberg::Vst::DataEvent_::DataTypes_::kMidiSysEx;
use vst3::Steinberg::Vst::Event_::EventFlags_::kIsLive;
use vst3::Steinberg::Vst::Event_::EventTypes;
use vst3::Steinberg::Vst::Event_::EventTypes_::{
    kChordEvent, kDataEvent, kLegacyMIDICCOutEvent, kNoteExpressionIntValueEvent,
    kNoteExpressionValueEvent, kNoteOffEvent, kNoteOnEvent, kPolyPressureEvent, kScaleEvent,
};
use vst3::Steinberg::Vst::NoteIDUserRange_::{
    kNoteIDUserRangeLowerBound, kNoteIDUserRangeUpperBound,
};
use vst3::Steinberg::Vst::{
    ChordEvent, DataEvent, Event__type0, IEventList, IEventListTrait, IParameterChanges,
    LegacyMIDICCOutEvent, NoteExpressionValueEvent, NoteOffEvent, NoteOnEvent, PolyPressureEvent,
    ScaleEvent,
};
use vst3::Steinberg::kResultOk;

use crate::articulations::{self, Tag};
use crate::enums;
use crate::expressions::{self, expression_value, normalized};
use crate::midi;
use crate::parameters;

/// The most notes kept at once, the host's with ids and the plugin's each; past it, the note kept longest is forgotten.
/// Chosen well past the notes a performance holds at once, all 128 keys of several channels, so that what is forgotten
/// is a note whose end never came; each takes 8 bytes, or 16 of the plugin's, made room for from the processor's start
/// so that the audio thread does not allocate.
const KEPT_NOTES: usize = 1024;

/// VST3's id of a note that has none.
const NO_ID: i32 = -1;

/// The ids VST3 leaves the notes a plugin sends, which a host gives none of its own: many more than `KEPT_NOTES`.
const SENT_IDS: RangeInclusive<i32> = kNoteIDUserRangeLowerBound..=kNoteIDUserRangeUpperBound;

/// What the processor's side keeps between the host's events: room for the controllers' events of a call, made before
/// processing, the value each controller last gave the plugin, and the notes playing that the host gave ids.
pub(crate) struct Incoming {
    /// The controllers' events of a call, at their frames, each with the order it came in.
    controllers: Vec<(usize, usize, Message<'static>)>,
    /// The normalized value of each controller's parameter, by its index in the block, that the controller's last event
    /// given the plugin was of; its default before.
    values: Box<[f64]>,
    /// The notes playing that the host gave ids, oldest first: their id, channel and key.
    notes: Vec<(i32, u8, u8)>,
    /// The note expressions the plugin lists; another's change is left out.
    lanes: &'static [NoteExpressionLane],
    /// Whether the plugin plays the articulations the host gives its notes.
    articulated: bool,
    /// The articulations of a call's notes, in the order of `TagKey`: each with its frame and its place in the list.
    tags: Vec<(TagKey, usize, Tag)>,
}

/// What a note's event and its articulation's have alike: the frame, the host's id of the note, and whether it ends.
type TagKey = (usize, i32, bool);

impl Incoming {
    /// The room a plugin that takes notes and MIDI (`midi_input`), and the changes of the note expressions `lanes`,
    /// needs; none for another. Allocates.
    pub(crate) fn new(midi_input: bool, lanes: &'static [NoteExpressionLane]) -> Self {
        let room = |capacity| if midi_input { capacity } else { 0 };
        Self {
            controllers: Vec::with_capacity(room(MAX_BLOCK_EVENTS)),
            values: (0..room(midi::COUNT))
                .filter_map(midi::id_at)
                .map(midi::default_normalized)
                .collect(),
            notes: Vec::with_capacity(room(KEPT_NOTES)),
            lanes,
            articulated: false,
            tags: Vec::new(),
        }
    }

    /// The same, giving the notes the articulations the host gives them if `articulated`. Allocates.
    pub(crate) fn with_articulations(mut self, articulated: bool) -> Self {
        self.articulated = articulated;
        self.tags = Vec::with_capacity(if articulated { MAX_BLOCK_EVENTS } else { 0 });
        self
    }

    /// Forgets the notes playing and the controllers' values, each its default again, as the plugin, reset, forgets
    /// them too.
    pub(crate) fn restart(&mut self) {
        self.notes.clear();
        for (index, value) in self.values.iter_mut().enumerate() {
            *value = midi::id_at(index).map_or(0.0, midi::default_normalized);
        }
    }

    /// Keeps the note `id` of `key` on `channel`, which its expressions name it by. Allocates nothing.
    fn keep(&mut self, id: i32, channel: u8, key: u8) {
        if let Some(kept) = self.notes.iter_mut().find(|(each, ..)| *each == id) {
            *kept = (id, channel, key);
            return;
        }
        if self.notes.len() >= KEPT_NOTES {
            self.notes.remove(0);
        }
        self.notes.push((id, channel, key));
    }

    /// Forgets the note `id`, which ended.
    fn forget(&mut self, id: i32) {
        if let Some(index) = self.notes.iter().position(|&(each, ..)| each == id) {
            self.notes.remove(index);
        }
    }

    /// The channel and key of the note `id`.
    fn note(&self, id: i32) -> Option<(u8, u8)> {
        self.notes
            .iter()
            .find(|&&(each, ..)| each == id)
            .map(|&(_, channel, key)| (channel, key))
    }

    /// Gives `give` the host's events of a process call, in the order of their frames: the changes of the MIDI
    /// controllers' parameters among `changes`, as their events, and `events`' notes, poly pressure, note expressions
    /// and system exclusive data, on the event input bus; a controller's change before an event at its frame, as it
    /// sets what the event plays with. Notes in `noted`, which the host reads back, the value each controller's last
    /// event is of, by its index in the block. How many `give` took. Allocates nothing.
    ///
    /// The controllers' events past the room of a block's events reach `give` last, which has no room left for them
    /// either: the processor drops them, and counts them among the events it had no room for.
    pub(crate) fn take(
        &mut self,
        changes: Option<ComRef<'_, IParameterChanges>>,
        events: Option<ComRef<'_, IEventList>>,
        noted: &[AtomicU64],
        mut give: impl FnMut(Event<'_>) -> bool,
    ) -> usize {
        let past = self.take_controllers(changes, noted);
        self.take_articulations(events);
        let mut taken = 0;
        let mut next = 0;
        let mut push = |event: Event<'_>| taken += usize::from(give(event));
        for event in events.into_iter().flat_map(listed) {
            // SAFETY: the event is the host's, its data valid for the process call.
            let Some((event, tuning)) = (unsafe { self.incoming(&event) }) else {
                continue;
            };
            while let Some(&(offset, _, message)) = self.controllers.get(next)
                && offset <= event.offset
            {
                push(Event::new(offset, message));
                next += 1;
            }
            push(event);
            if let Some(tuning) = tuning {
                push(tuning);
            }
        }
        for &(offset, _, message) in &self.controllers[next..] {
            push(Event::new(offset, message));
        }
        if let Some((event, count)) = past {
            for _ in 0..count {
                push(event);
            }
        }
        taken
    }

    /// Holds the controllers' events of the changes among `changes` to their parameters, at their frames and in the
    /// order of them, for `take`; as many as a block has room for. Of those past it: the first, and how many. Notes the
    /// value of each event in `noted`. Allocates nothing.
    ///
    /// A point is an event only where it changes what the controller last gave the plugin: a host puts a point holding
    /// the value before a change at the frame before it, which is no event. A controller the host sends twice at one
    /// value, as a pedal pressed again, so reaches the plugin once, as no parameter change can say it twice either.
    fn take_controllers(
        &mut self,
        changes: Option<ComRef<'_, IParameterChanges>>,
        noted: &[AtomicU64],
    ) -> Option<(Event<'static>, usize)> {
        self.controllers.clear();
        let mut past: Option<(Event<'static>, usize)> = None;
        parameters::for_each_point(
            changes,
            |id| Some((midi::controller(id)?, midi::index(id)?)),
            |&((channel, controller), index), offset, value| {
                let Some(message) = midi::message(channel, controller, value) else {
                    return;
                };
                if let Some(last) = self.values.get_mut(index) {
                    if !midi::is_mode(controller)
                        && midi::message(channel, controller, *last) == Some(message)
                    {
                        return;
                    }
                    *last = value;
                }
                if let Some(noted) = noted.get(index) {
                    noted.store(value.to_bits(), Ordering::Relaxed);
                }
                if self.controllers.len() >= MAX_BLOCK_EVENTS {
                    match &mut past {
                        Some((_, count)) => *count += 1,
                        None => past = Some((Event::new(offset, message), 1)),
                    }
                    return;
                }
                let order = self.controllers.len();
                self.controllers.push((offset, order, message));
            },
        );
        self.controllers
            .sort_unstable_by_key(|&(offset, order, _)| (offset, order));
        past
    }

    /// Holds the articulations `events` give notes for the notes' own events to take, whichever side of them they stand
    /// on, as many as a block has room for notes; none for a plugin that plays none. Allocates nothing.
    fn take_articulations(&mut self, events: Option<ComRef<'_, IEventList>>) {
        if !self.articulated {
            return;
        }
        self.tags.clear();
        for event in events.into_iter().flat_map(listed) {
            // SAFETY: the event is the host's, its data valid for the process call.
            let Some(tag) = (unsafe { articulations::tag(&event) }) else {
                continue;
            };
            if self.tags.len() >= MAX_BLOCK_EVENTS {
                break;
            }
            let key = (offset_of(&event), tag.note, tag.end);
            self.tags.push((key, self.tags.len(), tag));
        }
        self.tags
            .sort_unstable_by_key(|&(key, order, _)| (key, order));
    }

    /// `note`, of the host's id `id`, which starts, or ends where `end`, at frame `offset`, with the last articulation
    /// the host gave it there, if any.
    fn tagged(&self, mut note: Note, offset: usize, id: i32, end: bool) -> Note {
        let key = (offset, id, end);
        let after = self.tags.partition_point(|&(each, ..)| each <= key);
        note.articulation = after
            .checked_sub(1)
            .and_then(|last| self.tags.get(last))
            .filter(|&&(each, ..)| each == key && id != NO_ID)
            .map(|(_, _, tag)| tag.articulation);
        note
    }

    /// The event the host's `event` is for the processor, its system exclusive data borrowed from it, with the tuning
    /// expression that follows a tuned note on with an id; none for one plugframe does not take, or of a channel, key
    /// or note out of range. Keeps the notes with ids that start, and forgets those that end.
    ///
    /// # Safety
    ///
    /// `event` is valid as the host gives it: its type says which of its data it holds, and a system exclusive
    /// message's bytes live while the event it gives does.
    unsafe fn incoming<'a>(
        &mut self,
        event: &'a vst3::Steinberg::Vst::Event,
    ) -> Option<(Event<'a>, Option<Event<'a>>)> {
        let offset = offset_of(event);
        let at = |message: Message<'a>| {
            let mut at = Event::new(offset, message);
            at.live = u32::from(event.flags) & enums::as_u32(kIsLive) != 0;
            at
        };
        let kind = u32::from(event.r#type);
        let mut tuned = None;
        let message = if kind == enums::as_u32(kNoteOnEvent) {
            // SAFETY: the event's type says it is a note on.
            let NoteOnEvent {
                channel,
                pitch,
                tuning,
                velocity,
                noteId,
                ..
            } = unsafe { event.__field0.noteOn };
            let (channel, key) = channel_key(channel, pitch)?;
            if noteId != NO_ID {
                self.keep(noteId, channel, key);
            }
            let note = with_id(Note::new(channel, key, level(velocity)), noteId);
            // VST3 tunes a note on in cents, plugframe's tuning expression in semitones.
            tuned = note
                .id
                .filter(|_| tuning != 0.0 && tuning.is_finite())
                .map(|id| {
                    let semitones = (tuning / 100.0).clamp(-120.0, 120.0);
                    let expression =
                        NoteExpression::new(channel, key, Expression::Tuning, semitones);
                    at(Message::Expression(expression.with_id(id)))
                });
            Message::NoteOn(self.tagged(note, offset, noteId, false))
        } else if kind == enums::as_u32(kNoteOffEvent) {
            // SAFETY: the event's type says it is a note off.
            let NoteOffEvent {
                channel,
                pitch,
                velocity,
                noteId,
                ..
            } = unsafe { event.__field0.noteOff };
            let (channel, key) = channel_key(channel, pitch)?;
            if noteId != NO_ID {
                self.forget(noteId);
            }
            let note = with_id(Note::new(channel, key, level(velocity)), noteId);
            Message::NoteOff(self.tagged(note, offset, noteId, true))
        } else if kind == enums::as_u32(kPolyPressureEvent) {
            // SAFETY: the event's type says it is poly pressure.
            let PolyPressureEvent {
                channel,
                pitch,
                pressure,
                noteId,
            } = unsafe { event.__field0.polyPressure };
            let (channel, key) = channel_key(channel, pitch)?;
            let expression =
                NoteExpression::new(channel, key, Expression::Pressure, level(pressure));
            Message::Expression(match given_id(noteId) {
                Some(id) => expression.with_id(id),
                None => expression,
            })
        } else if kind == enums::as_u32(kNoteExpressionValueEvent) {
            // SAFETY: the event's type says it is a note expression's value.
            let NoteExpressionValueEvent {
                typeId,
                noteId,
                value,
            } = unsafe { event.__field0.noteExpressionValue };
            let kind = expressions::expression(typeId)
                .filter(|&kind| expressions::lists(self.lanes, kind))?;
            let (channel, key) = self.note(noteId)?;
            Message::Expression(
                NoteExpression::new(channel, key, kind, expression_value(kind, value))
                    .with_id(given_id(noteId)?),
            )
        } else if kind == enums::as_u32(kDataEvent) {
            // SAFETY: the event's type says it is data.
            let DataEvent {
                size,
                r#type,
                bytes,
            } = unsafe { event.__field0.data };
            if r#type != enums::as_u32(kMidiSysEx) || bytes.is_null() || size == 0 {
                return None;
            }
            // SAFETY: the host's data holds `size` bytes, alive while the event is, as the caller passes it.
            Message::SysEx(unsafe { slice::from_raw_parts(bytes, size as usize) })
        } else if kind == enums::as_u32(kScaleEvent) {
            // SAFETY: the event's type says it is a scale.
            let ScaleEvent { root, mask, .. } = unsafe { event.__field0.scale };
            // The header writes the mask from C on for a scale of C, which the root transposes: its lowest bit is the
            // root's.
            Message::Scale(Scale::new(note_name(root), mask.cast_unsigned()))
        } else if kind == enums::as_u32(kChordEvent) {
            // SAFETY: the event's type says it is a chord.
            let ChordEvent {
                root,
                bassNote,
                mask,
                ..
            } = unsafe { event.__field0.chord };
            Message::Chord(Chord::new(
                note_name(root),
                note_name(bassNote),
                mask.cast_unsigned(),
            ))
        } else {
            return None;
        };
        Some((at(message), tuned))
    }
}

/// The events of `events` on the event input bus, in their order; one the host does not give is left out.
fn listed(events: ComRef<'_, IEventList>) -> impl Iterator<Item = vst3::Steinberg::Vst::Event> {
    // SAFETY: the host's event list is valid for the process call.
    let count = unsafe { events.getEventCount() };
    (0..count).filter_map(move |index| {
        // SAFETY: an Event is plain C data, all of it zero a valid one.
        let mut event: vst3::Steinberg::Vst::Event = unsafe { std::mem::zeroed() };
        // SAFETY: the host's event list is valid for the process call, `index` is within its count, and the event
        // outlives the call.
        let given = unsafe { events.getEvent(index, &mut event) };
        (given == kResultOk && event.busIndex == 0).then_some(event)
    })
}

/// The frame `event` comes at, from the call's first.
fn offset_of(event: &vst3::Steinberg::Vst::Event) -> usize {
    event.sampleOffset.max(0) as usize
}

/// The channel and key VST3's `channel` and `pitch` are; none out of MIDI's range.
fn channel_key(channel: i16, pitch: i16) -> Option<(u8, u8)> {
    let channel = u8::try_from(channel).ok().filter(|&channel| channel < 16)?;
    let key = u8::try_from(pitch).ok().filter(|&key| key < 128)?;
    Some((channel, key))
}

/// The velocity or pressure from 0 to 1 the host's `value` is; none of it for a NaN.
fn level(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// The note of the octave VST3's `pitch` is, 0 to 11, C 0.
fn note_name(pitch: i16) -> u8 {
    pitch.rem_euclid(12) as u8
}

/// The id plugframe gives the plugin for VST3's note id `id`: its bits, as a negative one is an id too; `None` for
/// none.
fn given_id(id: i32) -> Option<u32> {
    (id != NO_ID).then_some(id.cast_unsigned())
}

/// `note` with VST3's note id `id`, if it is one.
fn with_id(note: Note, id: i32) -> Note {
    match given_id(id) {
        Some(id) => note.with_id(id),
        None => note,
    }
}

/// VST3's channel and pitch of plugframe's `channel` and `key`; none out of MIDI's range.
fn channel_pitch(channel: u8, key: u8) -> Option<(i16, i16)> {
    (channel < 16 && key < 128).then(|| (i16::from(channel), i16::from(key)))
}

/// A note the plugin sent that has not ended.
struct Sent {
    /// The id it went out under, of `SENT_IDS`.
    number: i32,
    /// The plugin's id of it, if it gave one.
    id: Option<u32>,
    channel: u8,
    key: u8,
    /// The MIDI output it went out through.
    output: u8,
}

/// The notes the plugin sent that have not ended, each under an id of its own of VST3's range for plugins.
pub(crate) struct Outgoing {
    /// The notes, the one started first at the front.
    notes: Vec<Sent>,
    /// The id the next note goes out under, unless a note playing has it: each in turn, so that an ended note's is
    /// taken again as late as can be.
    next: i32,
    /// The note expressions the plugin lists; another's change is left out.
    lanes: &'static [NoteExpressionLane],
}

impl Outgoing {
    /// The room a plugin that sends notes and MIDI (`midi_output`), and the changes of the note expressions `lanes`,
    /// needs; none for another. Allocates.
    pub(crate) fn new(midi_output: bool, lanes: &'static [NoteExpressionLane]) -> Self {
        Self {
            notes: Vec::with_capacity(if midi_output { KEPT_NOTES } else { 0 }),
            next: *SENT_IDS.start(),
            lanes,
        }
    }

    /// Forgets the notes playing, which nothing the plugin or plugframe sends from here on ends. Allocates nothing.
    pub(crate) fn restart(&mut self) {
        self.notes.clear();
    }

    /// Forgets the notes playing of the MIDI output `output`, as `restart` does those of each. Allocates nothing.
    pub(crate) fn forget(&mut self, output: u8) {
        self.notes.retain(|sent| sent.output != output);
    }

    /// Gives `list` the events the processor sent through the MIDI outputs that are `on`, by their index, at their
    /// frames: system exclusive data points into `events`, whose bytes the host reads before the next process call. An
    /// event VST3 cannot say is dropped: an expression other than pressure that the plugin does not list or that is of
    /// no note playing, and one out of MIDI's range. Allocates nothing.
    pub(crate) fn send(
        &mut self,
        events: Events<'_>,
        on: &[AtomicBool],
        list: ComRef<'_, IEventList>,
    ) {
        for event in events {
            let on = on.get(usize::from(event.output));
            if !on.is_some_and(|on| on.load(Ordering::Relaxed)) {
                continue;
            }
            self.each(event, |mut event| {
                // SAFETY: the host's event list is valid for the process call, and copies the event it is given.
                unsafe { list.addEvent(&mut event) };
            });
        }
    }

    /// Gives `give` the host's events that `event` is: one of a note that starts, one for each note playing that an
    /// end, poly pressure or an expression names, each naming its note by the id it went out under, and one of anything
    /// else VST3 can say. Where no note playing is named, an end and poly pressure go once without an id. Keeps the
    /// notes that start, and forgets those that end. Allocates nothing.
    fn each(&mut self, event: Event<'_>, mut give: impl FnMut(vst3::Steinberg::Vst::Event)) {
        let mut named = false;
        let mut say = |number| {
            named = true;
            let Some(said) = Self::event(event, number) else {
                return;
            };
            // How a note ends is said while it plays.
            match (Self::articulation(event, number), event.message) {
                (Some(ending), Message::NoteOff(_)) => {
                    give(ending);
                    give(said);
                }
                (Some(articulation), _) => {
                    give(said);
                    give(articulation);
                }
                (None, _) => give(said),
            }
        };
        match event.message {
            Message::NoteOn(note) => {
                if channel_pitch(note.channel, note.key).is_some() {
                    say(self.start(note, event.output));
                }
                return;
            }
            Message::NoteOff(note) => self.notes.retain(|sent| {
                let ends =
                    sent.output == event.output && sent.is_named(note.id, note.channel, note.key);
                if ends {
                    say(sent.number);
                }
                !ends
            }),
            Message::ControlChange {
                channel,
                controller: 120 | 123,
                ..
            } => {
                // All Sound Off and All Notes Off release the keys on just this bus and channel.
                self.notes
                    .retain(|sent| sent.output != event.output || sent.channel != channel);
            }
            Message::Expression(change) => {
                if change.kind != Expression::Pressure
                    && !expressions::lists(self.lanes, change.kind)
                {
                    return;
                }
                for sent in &self.notes {
                    if sent.output == event.output
                        && sent.is_named(change.id, change.channel, change.key)
                    {
                        say(sent.number);
                    }
                }
                if change.kind != Expression::Pressure {
                    return;
                }
            }
            _ => {}
        }
        if !named && let Some(event) = Self::event(event, NO_ID) {
            give(event);
        }
    }

    /// Keeps `note`, which starts at the MIDI output `output`; the id it goes out under.
    fn start(&mut self, note: Note, output: u8) -> i32 {
        if self.notes.len() >= KEPT_NOTES {
            self.notes.remove(0);
        }
        let after = |number: i32| {
            if number < *SENT_IDS.end() {
                number + 1
            } else {
                *SENT_IDS.start()
            }
        };
        let mut number = self.next;
        // Ends, as there are more ids than notes kept.
        while self.notes.iter().any(|sent| sent.number == number) {
            number = after(number);
        }
        self.next = after(number);
        self.notes.push(Sent {
            number,
            id: note.id,
            channel: note.channel,
            key: note.key,
            output,
        });
        number
    }

    /// The host's event that gives the note of VST3's id `number`, which `event` starts or ends, its articulation; none
    /// for a note without one and any other event.
    fn articulation(event: Event<'_>, number: i32) -> Option<vst3::Steinberg::Vst::Event> {
        let (note, end) = match event.message {
            Message::NoteOn(note) => (note, false),
            Message::NoteOff(note) => (note, true),
            _ => return None,
        };
        let value = articulations::event_data(Tag {
            note: number,
            end,
            articulation: note.articulation?,
        })?;
        let data = Event__type0 {
            noteExpressionIntValue: value,
        };
        Some(Self::host_event(event, kNoteExpressionIntValueEvent, data))
    }

    /// The host's event `event` is, its velocity or pressure within 0 to 1, its note, if it is of one, the note of
    /// VST3's id `number`; none for one VST3 cannot say, or of a channel or key out of MIDI's range.
    fn event(event: Event<'_>, number: i32) -> Option<vst3::Steinberg::Vst::Event> {
        let (kind, data) = match event.message {
            Message::NoteOn(note) => {
                let (channel, pitch) = channel_pitch(note.channel, note.key)?;
                (
                    kNoteOnEvent,
                    Event__type0 {
                        noteOn: NoteOnEvent {
                            channel,
                            pitch,
                            tuning: 0.0,
                            velocity: note.velocity.clamp(0.0, 1.0),
                            length: 0,
                            noteId: number,
                        },
                    },
                )
            }
            Message::NoteOff(note) => {
                let (channel, pitch) = channel_pitch(note.channel, note.key)?;
                (
                    kNoteOffEvent,
                    Event__type0 {
                        noteOff: NoteOffEvent {
                            channel,
                            pitch,
                            velocity: note.velocity.clamp(0.0, 1.0),
                            noteId: number,
                            tuning: 0.0,
                        },
                    },
                )
            }
            Message::Expression(expression) if expression.kind == Expression::Pressure => {
                let (channel, pitch) = channel_pitch(expression.channel, expression.key)?;
                (
                    kPolyPressureEvent,
                    Event__type0 {
                        polyPressure: PolyPressureEvent {
                            channel,
                            pitch,
                            pressure: expression.value.clamp(0.0, 1.0),
                            noteId: number,
                        },
                    },
                )
            }
            Message::Expression(expression) => (
                kNoteExpressionValueEvent,
                Event__type0 {
                    noteExpressionValue: NoteExpressionValueEvent {
                        typeId: expressions::type_id(expression.kind)?,
                        noteId: number,
                        value: normalized(expression.kind, expression.value),
                    },
                },
            ),
            Message::SysEx(bytes) => (
                kDataEvent,
                Event__type0 {
                    data: DataEvent {
                        size: u32::try_from(bytes.len()).ok()?,
                        r#type: enums::as_u32(kMidiSysEx),
                        bytes: bytes.as_ptr(),
                    },
                },
            ),
            ref message => (
                kLegacyMIDICCOutEvent,
                Event__type0 {
                    midiCCOut: controller_out(message)?,
                },
            ),
        };
        Some(Self::host_event(event, kind, data))
    }

    /// The host's event of the type `kind` with `data`, on the bus and at the frame of `event`.
    fn host_event(
        event: Event<'_>,
        kind: EventTypes,
        data: Event__type0,
    ) -> vst3::Steinberg::Vst::Event {
        vst3::Steinberg::Vst::Event {
            busIndex: i32::from(event.output),
            sampleOffset: i32::try_from(event.offset).unwrap_or(i32::MAX),
            ppqPosition: 0.0,
            flags: if event.live {
                enums::as_u32(kIsLive) as u16
            } else {
                0
            },
            r#type: enums::as_u32(kind) as u16,
            __field0: data,
        }
    }
}

impl Sent {
    /// Whether what the plugin sends of `key` on `channel` is of it: with an `id`, where it is the note's too.
    fn is_named(&self, id: Option<u32>, channel: u8, key: u8) -> bool {
        (self.channel, self.key) == (channel, key) && (id.is_none() || id == self.id)
    }
}

/// A controller's, a channel's pressure's, a pitch bend's or a program change's event as VST3 sends MIDI's: the
/// controller's number, or VST3's for the others, and MIDI's data bytes, a pitch bend's least significant first.
fn controller_out(message: &Message<'_>) -> Option<LegacyMIDICCOutEvent> {
    let [status, first, second] = to_midi(message)?;
    let channel = (status & 0x0F) as i8;
    let (number, value, value2) = match message {
        Message::ControlChange { .. } => (first, data_byte(second), 0),
        Message::ChannelPressure { .. } => (enums::as_i32(kAfterTouch) as u8, data_byte(first), 0),
        Message::PitchBend { .. } => (
            enums::as_i32(kPitchBend) as u8,
            data_byte(first),
            data_byte(second),
        ),
        Message::ProgramChange { .. } => {
            (enums::as_i32(kCtrlProgramChange) as u8, data_byte(first), 0)
        }
        _ => return None,
    };
    Some(LegacyMIDICCOutEvent {
        controlNumber: number,
        channel,
        value,
        value2,
    })
}

/// A MIDI data byte, 0 to 127, as VST3's `int8`.
fn data_byte(byte: u8) -> i8 {
    (byte & 0x7F) as i8
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use plugframe::articulation::{Articulation, ArticulationClass};
    use plugframe::{
        Block, Buses, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    };
    use vst3::Steinberg::Vst::BusTypes_;
    use vst3::Steinberg::Vst::NoteExpressionIntValueEvent;
    use vst3::Steinberg::Vst::{
        AudioBusBuffers, BusDirection, BusDirections_, BusInfo, IAudioProcessor,
        IAudioProcessorTrait, IComponent, IComponentTrait, IEditController, IEditControllerTrait,
        IMidiMapping, IMidiMappingTrait, INoteExpressionController, IParamValueQueue,
        IParamValueQueueTrait, IParameterChangesTrait, IProcessContextRequirements, IUnitInfo,
        MediaType, MediaTypes_, ParamID, ParamValue, ParameterInfo, ProcessData, ProcessModes_,
        ProcessSetup, SpeakerArr, SymbolicSampleSizes_,
    };
    use vst3::Steinberg::{
        FUnknown, IPluginBase, int32, kInvalidArgument, kResultFalse, kResultTrue, tresult,
    };
    use vst3::{Class, ComPtr, ComWrapper};

    use super::*;
    use crate::Vst3Plugin;
    use crate::component::Component;
    use crate::stream::tests::Kinds;

    /// An event as the processor got it, its system exclusive data, if any, apart.
    type Got = (usize, Result<Message<'static>, Vec<u8>>);

    /// What a recording processor got: its events, and the frames of each block, and its key's first sample, if any.
    #[derive(Default)]
    struct Log {
        events: Vec<Got>,
        frames: Vec<usize>,
        keys: Vec<Option<f32>>,
    }

    /// `event` borrowing nothing.
    fn got(event: Event<'_>) -> Got {
        let message = match event.message {
            Message::SysEx(bytes) => Err(bytes.to_vec()),
            Message::NoteOn(note) => Ok(Message::NoteOn(note)),
            Message::NoteOff(note) => Ok(Message::NoteOff(note)),
            Message::Expression(expression) => Ok(Message::Expression(expression)),
            Message::ControlChange {
                channel,
                controller,
                value,
            } => Ok(Message::ControlChange {
                channel,
                controller,
                value,
            }),
            Message::ChannelPressure { channel, pressure } => {
                Ok(Message::ChannelPressure { channel, pressure })
            }
            Message::PitchBend { channel, value } => Ok(Message::PitchBend { channel, value }),
            Message::ProgramChange { channel, program } => {
                Ok(Message::ProgramChange { channel, program })
            }
            Message::Scale(scale) => Ok(Message::Scale(scale)),
            Message::Chord(chord) => Ok(Message::Chord(chord)),
            _ => Err(Vec::new()),
        };
        (event.offset, message)
    }

    /// The system exclusive message the recording processor sends.
    const SYSEX: [u8; 4] = [0xF0, 0x7E, 0x01, 0xF7];

    /// Keeps what it gets; its channels are its input's first channel, or 0.5 without an input. For each note on of
    /// key 60 it gets, it sends a note and one event of each other kind, from the note's frame on.
    struct Recorder(Arc<Mutex<Log>>);

    impl Processor for Recorder {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let mut log = self
                .0
                .lock()
                .expect("no test thread panicked while holding the processor's log");
            log.frames.push(block.frames());
            let key = block.key().and_then(|key| key.first()?.first().copied());
            log.keys.push(key);
            let mut played = None;
            for event in block.events() {
                if let Message::NoteOn(note) = event.message
                    && note.key == 60
                {
                    played = Some(event.offset);
                }
                log.events.push(got(event));
            }
            let input = block.input().first().copied();
            for channel in block.channels() {
                for (frame, sample) in channel.iter_mut().enumerate() {
                    *sample = input.map_or(0.5, |input| input[frame]);
                }
            }
            let Some(at) = played else {
                return;
            };
            let id = |expression: NoteExpression| Message::Expression(expression.with_id(7));
            for (offset, message) in [
                (at, Message::NoteOn(Note::new(0, 64, 1.0).with_id(7))),
                (
                    at + 1,
                    Message::ControlChange {
                        channel: 1,
                        controller: 74,
                        value: 1.0,
                    },
                ),
                (
                    at + 1,
                    Message::PitchBend {
                        channel: 2,
                        value: 0.0,
                    },
                ),
                (
                    at + 1,
                    Message::ChannelPressure {
                        channel: 0,
                        pressure: 1.0,
                    },
                ),
                (
                    at + 1,
                    Message::ProgramChange {
                        channel: 3,
                        program: 5,
                    },
                ),
                (at + 2, Message::SysEx(&SYSEX)),
                (
                    at + 2,
                    id(NoteExpression::new(0, 64, Expression::Pressure, 0.5)),
                ),
                (
                    at + 2,
                    id(NoteExpression::new(0, 64, Expression::Tuning, 12.0)),
                ),
                (
                    at + 2,
                    Message::Expression(NoteExpression::new(0, 64, Expression::Brightness, 1.0)),
                ),
            ] {
                block.send(Event::new(offset, message));
            }
        }

        fn reset(&mut self) {}
    }

    const GAIN: [Parameter; 1] = [Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 12.0,
        },
        0.0,
    )];

    /// A plugin of a recording processor, of the pairs of buses `$buses`, taking and sending notes and MIDI as
    /// `$input` and `$output` say, with a key input if `$sidechain` says so.
    macro_rules! recording {
        ($name:ident, $buses:expr, $input:expr, $output:expr, $id:expr $(, $sidechain:expr)?) => {
            struct $name(Arc<Mutex<Log>>);

            impl Plugin for $name {
                const NAME: &'static str = stringify!($name);
                const VENDOR: &'static str = "plugframe";
                const VERSION: &'static str = "0";
                const PARAMETERS: &'static [Parameter] = &GAIN;
                const BUSES: &'static [Buses] = $buses;
                const MIDI_INPUT: bool = $input;
                const MIDI_OUTPUT: bool = $output;
                const SIDECHAIN: bool = false $(|| $sidechain)?;
                type Processor = Recorder;

                fn new() -> Self {
                    Self(Arc::default())
                }

                fn processor(
                    &self,
                    _setup: &Setup,
                    _parameters: &Parameters,
                ) -> Result<Recorder, PluginError> {
                    Ok(Recorder(Arc::clone(&self.0)))
                }
            }

            impl Vst3Plugin for $name {
                const CLASS_ID: [u32; 4] = $id;
                const SUBCATEGORIES: &'static str = "Fx";
            }
        };
    }

    recording!(Arpeggiator, &[Buses::NONE], true, true, [20, 21, 22, 23]);
    recording!(
        Synth,
        &[Buses::instrument(Layout::Stereo)],
        true,
        false,
        [24, 25, 26, 27]
    );
    recording!(
        KeyedSynth,
        &[Buses::instrument(Layout::Stereo)],
        true,
        false,
        [32, 33, 34, 35],
        true
    );
    recording!(
        Widener,
        &[Buses::new(Layout::Mono, Layout::Stereo)],
        false,
        false,
        [28, 29, 30, 31]
    );

    /// A host's event list: those it gives, or those the plugin gives it.
    struct List(RefCell<Vec<vst3::Steinberg::Vst::Event>>);

    impl Class for List {
        type Interfaces = (IEventList,);
    }

    impl IEventListTrait for List {
        unsafe fn getEventCount(&self) -> int32 {
            self.0.borrow().len() as int32
        }

        unsafe fn getEvent(&self, index: int32, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
            match usize::try_from(index)
                .ok()
                .and_then(|index| self.0.borrow().get(index).copied())
            {
                Some(event) => {
                    // SAFETY: the plugin passes a writable event.
                    unsafe { *e = event };
                    kResultOk
                }
                None => kInvalidArgument,
            }
        }

        unsafe fn addEvent(&self, e: *mut vst3::Steinberg::Vst::Event) -> tresult {
            // SAFETY: the plugin passes a valid event.
            self.0.borrow_mut().push(unsafe { *e });
            kResultOk
        }
    }

    /// A host's changes of one parameter: its id, and its points, offset and value.
    struct Queue(ParamID, Vec<(int32, ParamValue)>);

    impl Class for Queue {
        type Interfaces = (IParamValueQueue,);
    }

    impl IParamValueQueueTrait for Queue {
        unsafe fn getParameterId(&self) -> ParamID {
            self.0
        }

        unsafe fn getPointCount(&self) -> int32 {
            self.1.len() as int32
        }

        unsafe fn getPoint(
            &self,
            index: int32,
            sample_offset: *mut int32,
            value: *mut ParamValue,
        ) -> tresult {
            let Some(&(offset, normalized)) = usize::try_from(index)
                .ok()
                .and_then(|index| self.1.get(index))
            else {
                return kInvalidArgument;
            };
            // SAFETY: the plugin passes writable values.
            unsafe {
                *sample_offset = offset;
                *value = normalized;
            }
            kResultOk
        }

        unsafe fn addPoint(
            &self,
            _sample_offset: int32,
            _value: ParamValue,
            _index: *mut int32,
        ) -> tresult {
            kResultFalse
        }
    }

    /// A host's parameter changes of a process call.
    struct Changes(Vec<ComPtr<IParamValueQueue>>);

    impl Class for Changes {
        type Interfaces = (IParameterChanges,);
    }

    impl IParameterChangesTrait for Changes {
        unsafe fn getParameterCount(&self) -> int32 {
            self.0.len() as int32
        }

        unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
            usize::try_from(index)
                .ok()
                .and_then(|index| self.0.get(index))
                .map_or(std::ptr::null_mut(), ComPtr::as_ptr)
        }

        unsafe fn addParameterData(
            &self,
            _id: *const ParamID,
            _index: *mut int32,
        ) -> *mut IParamValueQueue {
            std::ptr::null_mut()
        }
    }

    /// The host's changes of the parameters of `queues`, by id, each with its points.
    fn changes(queues: Vec<(ParamID, Vec<(int32, ParamValue)>)>) -> ComPtr<IParameterChanges> {
        let queues = queues
            .into_iter()
            .map(|(id, points)| {
                ComWrapper::new(Queue(id, points))
                    .to_com_ptr::<IParamValueQueue>()
                    .expect("the class implements the interface it is cast to")
            })
            .collect();
        ComWrapper::new(Changes(queues))
            .to_com_ptr::<IParameterChanges>()
            .expect("the class implements the interface it is cast to")
    }

    /// A host's event list of `events`.
    fn list(events: Vec<vst3::Steinberg::Vst::Event>) -> ComWrapper<List> {
        ComWrapper::new(List(RefCell::new(events)))
    }

    /// The host's event of `kind` at `offset`, holding `data`, on the event input bus.
    fn host_event(offset: i32, kind: u32, data: Event__type0) -> vst3::Steinberg::Vst::Event {
        vst3::Steinberg::Vst::Event {
            busIndex: 0,
            sampleOffset: offset,
            ppqPosition: 0.0,
            flags: 0,
            r#type: kind as u16,
            __field0: data,
        }
    }

    /// A note on, of the host's id `id`, -1 for none.
    fn note_on(pitch: i16, velocity: f32, id: i32) -> Event__type0 {
        Event__type0 {
            noteOn: NoteOnEvent {
                channel: 0,
                pitch,
                tuning: 0.0,
                velocity,
                length: 0,
                noteId: id,
            },
        }
    }

    /// A note off, of the host's id `id`, -1 for none.
    fn note_off(pitch: i16, id: i32) -> Event__type0 {
        Event__type0 {
            noteOff: NoteOffEvent {
                channel: 0,
                pitch,
                velocity: 0.0,
                noteId: id,
                tuning: 0.0,
            },
        }
    }

    /// The events `incoming` gives the processor of the host's `changes` and `events`, each taken while the processor
    /// has room for fewer than `room`; and how many it took.
    fn given(
        incoming: &mut Incoming,
        changes: Option<&ComPtr<IParameterChanges>>,
        events: Option<&ComPtr<IEventList>>,
        room: usize,
    ) -> (Vec<Got>, usize) {
        let mut given = Vec::new();
        let taken = incoming.take(
            changes.map(ComPtr::as_com_ref),
            events.map(ComPtr::as_com_ref),
            &[],
            |event| {
                given.push(got(event));
                given.len() <= room
            },
        );
        (given, taken)
    }

    /// A component of `P` processing in blocks of up to 16 frames.
    fn active<P: Vst3Plugin>() -> Component<P> {
        let component = Component::<P>::new();
        let mut setup = ProcessSetup {
            processMode: enums::as_i32(ProcessModes_::kRealtime),
            symbolicSampleSize: enums::as_i32(SymbolicSampleSizes_::kSample32),
            maxSamplesPerBlock: 16,
            sampleRate: 48_000.0,
        };
        // SAFETY: the setup lives for the call.
        assert_eq!(unsafe { component.setupProcessing(&mut setup) }, kResultOk);
        // SAFETY: a plain call on a component that is set up.
        assert_eq!(unsafe { component.setActive(1) }, kResultOk);
        component
    }

    /// Process data of `frames` frames, without audio, events or changes.
    fn data(frames: i32) -> ProcessData {
        // SAFETY: ProcessData is plain C data, all of it null or zero.
        let mut data: ProcessData = unsafe { std::mem::zeroed() };
        data.numSamples = frames;
        data
    }

    /// A host's bus of `channels`.
    fn bus(channels: &mut [*mut f32]) -> AudioBusBuffers {
        // SAFETY: AudioBusBuffers is plain C data, all of it null or zero.
        let mut bus: AudioBusBuffers = unsafe { std::mem::zeroed() };
        bus.numChannels = channels.len() as i32;
        bus.__field0.channelBuffers32 = channels.as_mut_ptr();
        bus
    }

    #[test]
    fn the_host_s_events_and_controllers_reach_the_processor_at_their_frames_in_order() {
        let component = active::<Synth>();
        let log = Arc::clone(&component.shared.instance.plugin.0);
        let sysex = [0xF0u8, 0x43, 0x10, 0xF7];
        let tuning = crate::expressions::type_id(Expression::Tuning);
        let events = list(vec![
            host_event(
                2,
                enums::as_u32(kDataEvent),
                Event__type0 {
                    data: DataEvent {
                        size: sysex.len() as u32,
                        r#type: enums::as_u32(kMidiSysEx),
                        bytes: sysex.as_ptr(),
                    },
                },
            ),
            host_event(4, enums::as_u32(kNoteOnEvent), note_on(60, 0.5, 3)),
            host_event(
                6,
                enums::as_u32(kNoteExpressionValueEvent),
                Event__type0 {
                    noteExpressionValue: NoteExpressionValueEvent {
                        typeId: tuning
                            .expect("the note expression is one VST3 hosts give the plugin"),
                        noteId: 3,
                        value: 0.75,
                    },
                },
            ),
            host_event(
                6,
                enums::as_u32(kPolyPressureEvent),
                Event__type0 {
                    polyPressure: PolyPressureEvent {
                        channel: 0,
                        pitch: 60,
                        pressure: 0.25,
                        noteId: 3,
                    },
                },
            ),
            // Of a note the host gave no such id.
            host_event(
                7,
                enums::as_u32(kNoteExpressionValueEvent),
                Event__type0 {
                    noteExpressionValue: NoteExpressionValueEvent {
                        typeId: 0,
                        noteId: 99,
                        value: 0.5,
                    },
                },
            ),
            // On a bus the plugin does not have.
            vst3::Steinberg::Vst::Event {
                busIndex: 1,
                ..host_event(7, enums::as_u32(kNoteOnEvent), note_on(61, 0.5, -1))
            },
            // Of no number for a velocity or a pressure.
            host_event(7, enums::as_u32(kNoteOnEvent), note_on(62, f32::NAN, -1)),
            host_event(
                7,
                enums::as_u32(kPolyPressureEvent),
                Event__type0 {
                    polyPressure: PolyPressureEvent {
                        channel: 0,
                        pitch: 62,
                        pressure: f32::NAN,
                        noteId: -1,
                    },
                },
            ),
            host_event(
                7,
                enums::as_u32(kNoteOffEvent),
                Event__type0 {
                    noteOff: NoteOffEvent {
                        velocity: f32::NAN,
                        // SAFETY: `note_off` gives a note off.
                        ..unsafe { note_off(62, -1).noteOff }
                    },
                },
            ),
        ])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let gain = GAIN[0].numeric_id();
        let modulation = midi::id(0, 1).expect("the controller has a parameter of its own");
        let bend = midi::id(0, 129).expect("the controller has a parameter of its own");
        let changes = changes(vec![
            (modulation, vec![(1, 0.0), (4, 1.0)]),
            (gain, vec![(0, 1.0)]),
            (bend, vec![(4, 1.0)]),
        ]);
        let mut left = [9.0f32; 8];
        let mut right = [9.0f32; 8];
        let mut outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut outputs);
        let mut data = data(8);
        data.numOutputs = 1;
        data.outputs = &mut output;
        data.inputEvents = events.as_ptr();
        data.inputParameterChanges = changes.as_ptr();
        // SAFETY: the data, its bus, its events and its changes live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        let cc = |offset, value| {
            (
                offset,
                Ok(Message::ControlChange {
                    channel: 0,
                    controller: 1,
                    value,
                }),
            )
        };
        let expression = |kind, value| {
            Ok(Message::Expression(
                NoteExpression::new(0, 60, kind, value).with_id(3),
            ))
        };
        {
            let log = log
                .lock()
                .expect("no test thread panicked while holding the processor's log");
            assert_eq!(
                log.events,
                [
                    (2, Err(sysex.to_vec())),
                    cc(4, 1.0),
                    (
                        4,
                        Ok(Message::PitchBend {
                            channel: 0,
                            value: 8_191.0 / 8_192.0
                        })
                    ),
                    (4, Ok(Message::NoteOn(Note::new(0, 60, 0.5).with_id(3)))),
                    (6, expression(Expression::Tuning, 60.0)),
                    (6, expression(Expression::Pressure, 0.25)),
                    (7, Ok(Message::NoteOn(Note::new(0, 62, 0.0)))),
                    (
                        7,
                        Ok(Message::Expression(NoteExpression::new(
                            0,
                            62,
                            Expression::Pressure,
                            0.0
                        )))
                    ),
                    (7, Ok(Message::NoteOff(Note::new(0, 62, 0.0)))),
                ]
            );
            assert_eq!(log.frames, [8]);
        }
        assert_eq!((left, right), ([0.5; 8], [0.5; 8]), "the instrument plays");
        let parameters = &component.shared.instance.parameters;
        assert_eq!(parameters.normalized(0usize), 1.0, "the gain changed");
        // SAFETY: plain calls on the component.
        unsafe {
            assert_eq!(
                component.getParamNormalized(modulation),
                1.0,
                "as the processor got it"
            );
            assert_eq!(component.setParamNormalized(modulation, 0.5), kResultOk);
            assert_eq!(component.getParamNormalized(modulation), 0.5);
            for past in [1 << 31, u32::MAX] {
                assert_eq!(
                    component.setParamNormalized(past, 0.5),
                    kInvalidArgument,
                    "no parameter's id"
                );
            }
        }
    }

    #[test]
    fn the_host_s_scales_and_chords_come_from_their_roots_up() {
        let scale = |root, mask| {
            let scale = ScaleEvent {
                root,
                mask,
                textLen: 0,
                text: std::ptr::null(),
            };
            host_event(1, enums::as_u32(kScaleEvent), Event__type0 { scale })
        };
        let chord = |root, bass, mask| {
            let chord = ChordEvent {
                root,
                bassNote: bass,
                mask,
                textLen: 0,
                text: std::ptr::null(),
            };
            host_event(2, enums::as_u32(kChordEvent), Event__type0 { chord })
        };
        let events = list(vec![
            // Major scales, the first with the bits past the twelfth the SDK's own example sets.
            scale(60, 0x5AB5),
            scale(2, 0x0AB5),
            // F over A, and no chord, of notes that are no keys.
            chord(65, 45, 0x0091),
            chord(-1, i16::MIN, 0),
        ])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let (given, _) = given(
            &mut Incoming::new(true, &NoteExpressionLane::ALL),
            None,
            Some(&events),
            usize::MAX,
        );
        assert_eq!(
            given,
            [
                (1, Ok(Message::Scale(Scale::new(0, 0xAB5)))),
                (1, Ok(Message::Scale(Scale::new(2, 0xAB5)))),
                (2, Ok(Message::Chord(Chord::new(5, 9, 0x91)))),
                (2, Ok(Message::Chord(Chord::new(11, 4, 0)))),
            ]
        );
    }

    #[test]
    fn a_note_s_id_is_kept_while_it_plays_and_its_tuning_follows_it() {
        let mut incoming = Incoming::new(true, &NoteExpressionLane::ALL);
        let tuning = crate::expressions::type_id(Expression::Tuning)
            .expect("the note expression is one VST3 hosts give the plugin");
        let expression = |offset| {
            host_event(
                offset,
                enums::as_u32(kNoteExpressionValueEvent),
                Event__type0 {
                    noteExpressionValue: NoteExpressionValueEvent {
                        typeId: tuning,
                        noteId: 5,
                        value: 0.5,
                    },
                },
            )
        };
        let mut tuned = note_on(60, 1.0, 5);
        let mut untuned = note_on(61, 1.0, -1);
        tuned.noteOn.tuning = -50.0;
        untuned.noteOn.tuning = 100.0;
        let events = list(vec![
            host_event(0, enums::as_u32(kNoteOnEvent), tuned),
            host_event(0, enums::as_u32(kNoteOnEvent), untuned),
            expression(1),
            host_event(2, enums::as_u32(kNoteOffEvent), note_off(60, 5)),
            expression(3),
        ])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let (given, taken) = given(&mut incoming, None, Some(&events), usize::MAX);
        let note = Note::new(0, 60, 1.0).with_id(5);
        let expression = |value| {
            Ok(Message::Expression(
                NoteExpression::new(0, 60, Expression::Tuning, value).with_id(5),
            ))
        };
        assert_eq!(
            given,
            [
                (0, Ok(Message::NoteOn(note))),
                (0, expression(-0.5)),
                (0, Ok(Message::NoteOn(Note::new(0, 61, 1.0)))),
                (1, expression(0.0)),
                (2, Ok(Message::NoteOff(Note::new(0, 60, 0.0).with_id(5)))),
            ],
            "a note without an id plays untuned, and an ended note's expression is dropped"
        );
        assert_eq!(taken, 5);
        // The most notes kept at once, and one more, which takes the place of the note kept longest.
        for id in 0..=KEPT_NOTES as i32 {
            incoming.keep(id, 1, (id % 128) as u8);
        }
        assert_eq!(incoming.note(0), None);
        assert_eq!(incoming.note(1), Some((1, 1)));
        assert_eq!(incoming.note(KEPT_NOTES as i32), Some((1, 0)));
        incoming.keep(1, 2, 3);
        assert_eq!(incoming.note(1), Some((2, 3)), "kept anew");
        incoming.forget(1);
        assert_eq!(incoming.note(1), None);
    }

    #[test]
    fn an_event_played_live_is_so_to_the_processor_with_its_tuning_and_to_the_host() {
        let mut tuned = note_on(60, 1.0, 5);
        tuned.noteOn.tuning = 50.0;
        let live = vst3::Steinberg::Vst::Event {
            flags: enums::as_u32(kIsLive) as u16,
            ..host_event(0, enums::as_u32(kNoteOnEvent), tuned)
        };
        // Another flag, `kUserReserved1`, is not it.
        let other = vst3::Steinberg::Vst::Event {
            flags: 1 << 14,
            ..host_event(1, enums::as_u32(kNoteOffEvent), note_off(60, 5))
        };
        let events = list(vec![live, other])
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
        let mut outgoing = Outgoing::new(true, &NoteExpressionLane::ALL);
        let mut given = Vec::new();
        let mut sent = Vec::new();
        Incoming::new(true, &NoteExpressionLane::ALL).take(
            None,
            Some(events.as_com_ref()),
            &[],
            |event| {
                given.push(event.live);
                outgoing.each(event, |event| sent.push(event.flags));
                true
            },
        );
        assert_eq!(given, [true, true, false], "the note, its tuning, its end");
        assert_eq!(sent, [live.flags, live.flags, 0]);
    }

    #[test]
    fn controllers_past_a_block_s_room_reach_the_processor_last_which_drops_them() {
        let mut incoming = Incoming::new(true, &NoteExpressionLane::ALL);
        let modulation = midi::id(0, 1).expect("the controller has a parameter of its own");
        let volume = midi::id(0, 7).expect("the controller has a parameter of its own");
        // Each point changes its controller's value.
        let changes = changes(vec![
            (
                modulation,
                (0..MAX_BLOCK_EVENTS - 1)
                    .map(|point| (1, if point % 2 == 0 { 1.0 } else { 0.5 }))
                    .collect(),
            ),
            (volume, vec![(0, 1.0), (0, 0.5), (0, 1.0)]),
            (modulation, vec![(0, 0.25), (0, 0.75)]),
        ]);
        let events = list(vec![host_event(
            0,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let (given, taken) = given(
            &mut incoming,
            Some(&changes),
            Some(&events),
            MAX_BLOCK_EVENTS,
        );
        assert_eq!(given.len(), MAX_BLOCK_EVENTS + 1 + 4);
        assert_eq!(taken, MAX_BLOCK_EVENTS, "the processor's room");
        let volume = |value| {
            Ok(Message::ControlChange {
                channel: 0,
                controller: 7,
                value,
            })
        };
        assert_eq!(given[0], (0, volume(1.0)));
        assert_eq!(given[1], (0, Ok(Message::NoteOn(Note::new(0, 60, 1.0)))));
        assert_eq!(
            given[MAX_BLOCK_EVENTS + 1..],
            vec![(0, volume(0.5)); 4],
            "the first past the room, as many times as there were"
        );
    }

    #[test]
    fn a_host_s_hold_points_and_repeated_values_are_no_events() {
        let mut incoming = Incoming::new(true, &NoteExpressionLane::ALL);
        let noted: Vec<AtomicU64> = (0..midi::COUNT)
            .filter_map(midi::id_at)
            .map(|id| AtomicU64::new(midi::default_normalized(id).to_bits()))
            .collect();
        let modulation = midi::id(0, 1).expect("the controller has a parameter of its own");
        let sustain = midi::id(0, 64).expect("the controller has a parameter of its own");
        let call = |incoming: &mut Incoming, queues| {
            let changes = changes(queues);
            let mut given = Vec::new();
            incoming.take(Some(changes.as_com_ref()), None, &noted, |event| {
                given.push(got(event));
                true
            });
            given
        };
        let cc = |offset, controller, value| {
            (
                offset,
                Ok(Message::ControlChange {
                    channel: 0,
                    controller,
                    value,
                }),
            )
        };
        let half = 64.0 / 127.0;
        // A host's change of controller 1 to 64 at frame 10, with the point holding its value before at frame 9.
        assert_eq!(
            call(
                &mut incoming,
                vec![(modulation, vec![(9, 0.0), (10, half)])]
            ),
            [cc(10, 1, half as f32)]
        );
        let value = |id| {
            let index = midi::index(id).expect("the controller has a parameter of its own");
            f64::from_bits(noted[index].load(Ordering::Relaxed))
        };
        assert_eq!(value(modulation), half, "as the host reads it back");
        assert_eq!(
            call(
                &mut incoming,
                vec![
                    (modulation, vec![(2, half), (3, half), (5, 0.0)]),
                    (sustain, vec![(0, 1.0), (4, 1.0)]),
                ]
            ),
            [cc(0, 64, 1.0), cc(5, 1, 0.0)],
            "a point at the value the controller last gave is none"
        );
        assert_eq!(
            call(&mut incoming, vec![(sustain, vec![(0, 1.0)])]),
            [],
            "a pedal pressed again at its value"
        );
        assert_eq!((value(modulation), value(sustain)), (0.0, 1.0));
        incoming.restart();
        assert_eq!(
            call(&mut incoming, vec![(sustain, vec![(0, 1.0)])]),
            [cc(0, 64, 1.0)],
            "the plugin, reset, gets the value again"
        );
        let notes_off = midi::id(0, 123).expect("the controller has a parameter of its own");
        let sound_off = midi::id(0, 120).expect("the controller has a parameter of its own");
        for _ in 0..2 {
            assert_eq!(
                call(
                    &mut incoming,
                    vec![(notes_off, vec![(1, 0.0)]), (sound_off, vec![(2, 0.0)])]
                ),
                [cc(1, 123, 0.0), cc(2, 120, 0.0)],
                "a channel mode message is an event at its value each time"
            );
        }
    }

    #[test]
    fn a_pitch_bend_starts_at_its_centre_and_each_controller_at_its_default_again_after_a_reset() {
        let component = active::<Synth>();
        let log = Arc::clone(&component.shared.instance.plugin.0);
        let bend = midi::id(0, 129).expect("the controller has a parameter of its own");
        let volume = midi::id(0, 7).expect("the controller has a parameter of its own");
        let centre = midi::default_normalized(bend);
        let call = |queues| {
            let changes = changes(queues);
            let mut left = [0.0f32; 8];
            let mut right = [0.0f32; 8];
            let mut outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
            let mut output = bus(&mut outputs);
            let mut data = data(8);
            data.numOutputs = 1;
            data.outputs = &mut output;
            data.inputParameterChanges = changes.as_ptr();
            // SAFETY: the data, its bus and its changes live for the call.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            std::mem::take(
                &mut log
                    .lock()
                    .expect("no test thread panicked while holding the processor's log")
                    .events,
            )
        };
        let bent = |offset, value| (offset, Ok(Message::PitchBend { channel: 0, value }));
        // SAFETY: plain calls on the component.
        let read = |id| unsafe { component.getParamNormalized(id) };
        assert_eq!((read(bend), read(volume)), (centre, 0.0));
        assert_eq!(
            call(vec![
                (bend, vec![(0, 0.5), (3, 1.0)]),
                (volume, vec![(1, 0.0)]),
            ]),
            [bent(3, 8_191.0 / 8_192.0)],
            "a host's centre and a controller at 0 hold the values the plugin starts with"
        );
        assert_eq!((read(bend), read(volume)), (1.0, 0.0));
        let held = vec![(bend, vec![(0, 1.0)]), (volume, vec![(0, 1.0)])];
        assert_eq!(call(held.clone()).len(), 1, "the volume alone changes");
        for activated in [false, true] {
            // SAFETY: plain calls on the component, which processes no call meanwhile.
            unsafe {
                if activated {
                    assert_eq!(component.setActive(0), kResultOk);
                    assert_eq!(component.setActive(1), kResultOk);
                } else {
                    assert_eq!(component.setProcessing(0), kResultOk);
                    assert_eq!(component.setProcessing(1), kResultOk);
                }
            }
            assert_eq!((read(bend), read(volume)), (centre, 0.0));
            assert_eq!(
                call(held.clone()).len(),
                2,
                "the plugin, reset, gets the values again"
            );
        }
    }

    #[test]
    fn the_processor_s_scales_chords_and_events_out_of_midi_s_range_are_dropped_and_its_values_kept_within_it()
     {
        let mut outgoing = Outgoing::new(true, &NoteExpressionLane::ALL);
        let mut send = |message| sent(&mut outgoing, &[message]).pop();
        assert!(send(Message::NoteOn(Note::new(16, 60, 1.0))).is_none());
        assert!(send(Message::NoteOff(Note::new(0, 128, 1.0))).is_none());
        let pressure = |channel, key, value| {
            Message::Expression(NoteExpression::new(
                channel,
                key,
                Expression::Pressure,
                value,
            ))
        };
        assert!(send(Message::Scale(Scale::new(0, 0xAB5))).is_none());
        assert!(send(Message::Chord(Chord::new(0, 0, 0x91))).is_none());
        assert!(send(pressure(16, 60, 0.5)).is_none());
        assert!(send(pressure(0, 128, 0.5)).is_none());
        let on = send(Message::NoteOn(Note::new(15, 127, 2.0)))
            .expect("an event within MIDI's range goes to the host");
        let off = send(Message::NoteOff(Note::new(0, 0, -1.0)))
            .expect("an event within MIDI's range goes to the host");
        let pressed =
            send(pressure(0, 60, 1.5)).expect("an event within MIDI's range goes to the host");
        // SAFETY: each event holds the data its type says.
        let (on, off, pressed) = unsafe {
            (
                on.__field0.noteOn,
                off.__field0.noteOff,
                pressed.__field0.polyPressure,
            )
        };
        assert_eq!((on.channel, on.pitch, on.velocity), (15, 127, 1.0));
        assert_eq!(off.velocity, 0.0);
        assert_eq!(pressed.pressure, 1.0);
    }

    /// The host's events `outgoing` gives of `messages`, in their order.
    fn sent(
        outgoing: &mut Outgoing,
        messages: &[Message<'static>],
    ) -> Vec<vst3::Steinberg::Vst::Event> {
        let mut sent = Vec::new();
        for &message in messages {
            outgoing.each(Event::new(0, message), |event| sent.push(event));
        }
        sent
    }

    /// The note's id of a note on, a note off, poly pressure or a note expression.
    fn note_id(event: &vst3::Steinberg::Vst::Event) -> i32 {
        let kind = u32::from(event.r#type);
        // SAFETY: the event holds the data its type says.
        unsafe {
            if kind == enums::as_u32(kNoteOnEvent) {
                event.__field0.noteOn.noteId
            } else if kind == enums::as_u32(kNoteOffEvent) {
                event.__field0.noteOff.noteId
            } else if kind == enums::as_u32(kPolyPressureEvent) {
                event.__field0.polyPressure.noteId
            } else {
                event.__field0.noteExpressionValue.noteId
            }
        }
    }

    /// Key 60 on channel 0, of the plugin's `id`.
    fn sixty(id: Option<u32>) -> Note {
        let note = Note::new(0, 60, 1.0);
        id.map_or(note, |id| note.with_id(id))
    }

    /// `kind` of key 60 on channel 0, of the plugin's `id`, set to 1.
    fn change(kind: Expression, id: Option<u32>) -> Message<'static> {
        let change = NoteExpression::new(0, 60, kind, 1.0);
        Message::Expression(id.map_or(change, |id| change.with_id(id)))
    }

    #[test]
    fn the_notes_a_plugin_sends_reach_another_s_input_each_with_its_own_expressions() {
        let ids = [Some(7), Some(8), Some(9)];
        let on = ids.map(|id| Message::NoteOn(sixty(id)));
        let tune = ids.map(|id| change(Expression::Tuning, id));
        let press = ids.map(|id| change(Expression::Pressure, id));
        let off = ids.map(|id| Message::NoteOff(sixty(id)));
        let sent = sent(
            &mut Outgoing::new(true, &NoteExpressionLane::ALL),
            &[on, tune, press, off].concat(),
        );
        let numbers: Vec<i32> = sent[..3].iter().map(note_id).collect();
        assert!(numbers.iter().all(|number| SENT_IDS.contains(number)));
        let events = list(sent)
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
        let (given, _) = given(
            &mut Incoming::new(true, &NoteExpressionLane::ALL),
            None,
            Some(&events),
            usize::MAX,
        );
        let ids: Vec<Option<u32>> = given
            .iter()
            .map(|(_, message)| match message {
                Ok(Message::NoteOn(note) | Message::NoteOff(note)) => note.id,
                Ok(Message::Expression(expression)) => expression.id,
                _ => None,
            })
            .collect();
        let each: Vec<Option<u32>> = numbers
            .iter()
            .map(|number| Some(number.cast_unsigned()))
            .collect();
        assert!(each[0] != each[1] && each[1] != each[2] && each[0] != each[2]);
        assert_eq!(ids, [&each[..]; 4].concat());
    }

    #[test]
    fn an_expression_the_plugin_does_not_list_neither_comes_nor_goes() {
        const LANES: &[NoteExpressionLane] = &[
            NoteExpressionLane::new(Expression::Volume),
            NoteExpressionLane::custom(2, "Grain"),
        ];
        let [volume, grain] = LANES else {
            unreachable!("two lanes");
        };
        let note = Some(7);
        let own = change(grain.expression(), note);
        let messages = [
            Message::NoteOn(sixty(note)),
            change(Expression::Pan, note),
            change(volume.expression(), note),
            change(Expression::Custom(3), note),
            own,
            change(Expression::Pressure, note),
        ];
        let every = sent(
            &mut Outgoing::new(true, &NoteExpressionLane::ALL),
            &messages,
        );
        assert_eq!(every.len(), 4, "the plugin's own are not of the seven");
        let listed = sent(&mut Outgoing::new(true, LANES), &messages);
        assert_eq!(listed.len(), 4, "neither the pan nor another of its own");

        // What another plugin that lists the seven, and one that lists these, sends this one.
        for (events, kinds) in [
            (every, vec![Expression::Volume, Expression::Pressure]),
            (
                listed,
                vec![
                    Expression::Volume,
                    Expression::Custom(2),
                    Expression::Pressure,
                ],
            ),
        ] {
            let events = list(events)
                .to_com_ptr::<IEventList>()
                .expect("the class implements the interface it is cast to");
            let (given, _) = given(
                &mut Incoming::new(true, LANES),
                None,
                Some(&events),
                usize::MAX,
            );
            let came: Vec<Expression> = given
                .iter()
                .filter_map(|(_, message)| match message {
                    Ok(Message::Expression(expression)) => Some(expression.kind),
                    _ => None,
                })
                .collect();
            assert_eq!(came, kinds);
        }
    }

    /// The type ids of the articulation of a note that starts, of the short sounds, and of one that ends.
    const SHORT_TYPE_ID: u32 = 203_017;
    const END_TYPE_ID: u32 = 204_016;

    /// The articulation of the type id `type_id` and the 16 bits `bits` of the host's note `note`, as an integer.
    fn tagged(offset: i32, type_id: u32, note: i32, bits: u64) -> vst3::Steinberg::Vst::Event {
        let data = Event__type0 {
            noteExpressionIntValue: NoteExpressionIntValueEvent {
                typeId: type_id,
                noteId: note,
                value: bits,
            },
        };
        host_event(offset, enums::as_u32(kNoteExpressionIntValueEvent), data)
    }

    /// The same as a normalized value.
    fn normalized_tag(
        offset: i32,
        type_id: u32,
        note: i32,
        value: f64,
    ) -> vst3::Steinberg::Vst::Event {
        let data = Event__type0 {
            noteExpressionValue: NoteExpressionValueEvent {
                typeId: type_id,
                noteId: note,
                value,
            },
        };
        host_event(offset, enums::as_u32(kNoteExpressionValueEvent), data)
    }

    #[test]
    fn a_note_has_the_articulation_the_host_gives_it_on_either_side_of_it_at_its_frame() {
        let on = |offset, id| host_event(offset, enums::as_u32(kNoteOnEvent), note_on(60, 1.0, id));
        let off = |offset, id| host_event(offset, enums::as_u32(kNoteOffEvent), note_off(60, id));
        let short = |kind| Some(Articulation::new(ArticulationClass::Short, kind));
        let ending = |kind| Some(Articulation::new(ArticulationClass::Core, kind));
        let cases = [
            (
                "after",
                vec![on(4, 1), tagged(4, SHORT_TYPE_ID, 1, 0x2000)],
                short(2),
            ),
            (
                "before",
                vec![tagged(4, SHORT_TYPE_ID, 1, 0x2000), on(4, 1)],
                short(2),
            ),
            (
                "as a normalized value",
                vec![
                    on(4, 1),
                    normalized_tag(4, SHORT_TYPE_ID, 1, f64::from(0x2000) / 65_535.0),
                ],
                short(2),
            ),
            (
                "twice, the last standing",
                vec![
                    on(4, 1),
                    tagged(4, SHORT_TYPE_ID, 1, 0x2000),
                    tagged(4, SHORT_TYPE_ID, 1, 0x3000),
                ],
                short(3),
            ),
            (
                "how it ends",
                vec![tagged(4, END_TYPE_ID, 1, 0x1000), off(4, 1)],
                ending(1),
            ),
            (
                "at another frame",
                vec![on(4, 1), tagged(5, SHORT_TYPE_ID, 1, 0x2000)],
                None,
            ),
            (
                "of another note",
                vec![on(4, 1), tagged(4, SHORT_TYPE_ID, 2, 0x2000)],
                None,
            ),
            (
                "of no note",
                vec![on(4, NO_ID), tagged(4, SHORT_TYPE_ID, NO_ID, 0x2000)],
                None,
            ),
            (
                "of a note that ends for one that starts",
                vec![on(4, 1), tagged(4, END_TYPE_ID, 1, 0x1000)],
                None,
            ),
            (
                "past 16 bits",
                vec![on(4, 1), tagged(4, SHORT_TYPE_ID, 1, 0x1_2000)],
                None,
            ),
            (
                "no number",
                vec![on(4, 1), normalized_tag(4, SHORT_TYPE_ID, 1, f64::NAN)],
                None,
            ),
            (
                "of a reserved class",
                vec![on(4, 1), tagged(4, 203_024, 1, 0x2000)],
                None,
            ),
        ];
        for (how, events, articulation) in cases {
            let events = list(events)
                .to_com_ptr::<IEventList>()
                .expect("the class implements the interface it is cast to");
            for articulated in [true, false] {
                let mut incoming =
                    Incoming::new(true, &NoteExpressionLane::ALL).with_articulations(articulated);
                let (given, _) = given(&mut incoming, None, Some(&events), usize::MAX);
                let [(4, Ok(Message::NoteOn(note) | Message::NoteOff(note)))] = given[..] else {
                    panic!("{how}: the note alone comes, at its frame: {given:?}");
                };
                assert_eq!(
                    note.articulation,
                    articulation.filter(|_| articulated),
                    "{how}"
                );
            }
        }
    }

    #[test]
    fn a_note_the_plugin_sends_has_its_articulation_beside_it_under_its_id() {
        let mut outgoing = Outgoing::new(true, &[]);
        let short = Articulation::new(ArticulationClass::Short, 2).with_variation(1);
        let soft = Articulation::new(ArticulationClass::Core, 1);
        let on = |id| Message::NoteOn(sixty(Some(id)).with_articulation(short));
        let off = Message::NoteOff(sixty(None).with_articulation(soft));
        let started = sent(&mut outgoing, &[on(1), on(2)]);
        let ended = sent(&mut outgoing, &[off]);
        let ids = [note_id(&started[0]), note_id(&started[2])];
        /// An event's type, its note's id, and an articulation's type id and value.
        type Said = (u32, i32, Option<(u32, u64)>);
        let said = |events: &[vst3::Steinberg::Vst::Event]| -> Vec<Said> {
            events
                .iter()
                .map(|event| {
                    let kind = u32::from(event.r#type);
                    let tag = (kind == enums::as_u32(kNoteExpressionIntValueEvent)).then(|| {
                        // SAFETY: the event's type says it is a note expression's integer.
                        let tag = unsafe { event.__field0.noteExpressionIntValue };
                        (tag.typeId, tag.value)
                    });
                    (kind, note_id(event), tag)
                })
                .collect()
        };
        let tag = enums::as_u32(kNoteExpressionIntValueEvent);
        let start = enums::as_u32(kNoteOnEvent);
        let end = enums::as_u32(kNoteOffEvent);
        assert_eq!(
            said(&started),
            ids.map(|id| [(start, id, None), (tag, id, Some((SHORT_TYPE_ID, 0x2100)))])
                .concat()
        );
        assert_eq!(
            said(&ended),
            ids.map(|id| [(tag, id, Some((END_TYPE_ID, 0x1000))), (end, id, None)])
                .concat()
        );
        // Of no note playing, the note off goes out alone, as no id names it.
        assert_eq!(said(&sent(&mut outgoing, &[off])), [(end, NO_ID, None)]);
    }

    #[test]
    fn what_a_plugin_sends_without_an_id_is_of_every_note_of_its_key() {
        let mut outgoing = Outgoing::new(true, &NoteExpressionLane::ALL);
        let on = |id| Message::NoteOn(sixty(id));
        let off = |id| Message::NoteOff(sixty(id));
        let press = |id| change(Expression::Pressure, id);
        let pan = |id| change(Expression::Pan, id);
        let mut ids = |messages: &[Message<'static>]| -> Vec<i32> {
            sent(&mut outgoing, messages).iter().map(note_id).collect()
        };
        let other = ids(&[Message::NoteOn(Note::new(0, 61, 1.0))]);
        let started = ids(&[on(None), on(None), on(Some(3))]);
        assert_eq!(ids(&[pan(None)]), started);
        assert_eq!(ids(&[press(None)]), started);
        assert_eq!(ids(&[pan(Some(3)), off(Some(3))]), [started[2]; 2]);
        assert_eq!(ids(&[off(None)]), started[..2]);
        assert_eq!(
            ids(&[
                pan(None),
                pan(Some(9)),
                press(None),
                off(None),
                off(Some(3))
            ]),
            [NO_ID; 3],
            "of no note playing, an expression is dropped, pressure and an end go without an id"
        );
        assert_eq!(ids(&[Message::NoteOff(Note::new(0, 61, 0.0))]), other);
        // Two notes of one id, which names both.
        let twice = ids(&[on(Some(3)), on(Some(3))]);
        assert_ne!(twice[0], twice[1]);
        assert_eq!(ids(&[off(Some(3))]), twice);
    }

    #[test]
    fn what_a_plugin_sends_through_an_output_is_of_that_output_s_notes_alone() {
        let mut outgoing = Outgoing::new(true, &NoteExpressionLane::ALL);
        // The buses and the ids of what goes out as the plugin sends `message` through the output `output`.
        let mut buses = |message, output| -> Vec<(i32, i32)> {
            let mut sent = Vec::new();
            outgoing.each(Event::new(0, message).with_output(output), |event| {
                let id = if u32::from(event.r#type) == enums::as_u32(kLegacyMIDICCOutEvent) {
                    NO_ID
                } else {
                    note_id(&event)
                };
                sent.push((event.busIndex, id));
            });
            sent
        };
        let on = Message::NoteOn(sixty(Some(3)));
        let off = Message::NoteOff(sixty(None));
        let first = buses(on, 0);
        let second = buses(on, 1);
        assert_eq!((first[0].0, second[0].0), (0, 1));
        assert_ne!(first[0].1, second[0].1, "the ids are of one pool");
        assert_eq!(buses(change(Expression::Pan, None), 1), second);
        assert_eq!(buses(change(Expression::Pressure, Some(3)), 0), first);
        assert_eq!(buses(off, 1), second);
        assert_eq!(buses(off, 1), [(1, NO_ID)], "the first output's plays on");
        assert_eq!(buses(off, 0), first);
        for controller in [120, 123] {
            let first = buses(on, 0);
            let _ = buses(on, 1);
            let other = buses(Message::NoteOn(Note::new(1, 60, 1.0)), 1);
            let end = Message::ControlChange {
                channel: 0,
                controller,
                value: 0.0,
            };
            assert_eq!(buses(end, 1).len(), 1);
            assert!(buses(change(Expression::Pan, None), 1).is_empty());
            assert_eq!(buses(off, 1), [(1, NO_ID)]);
            assert_eq!(buses(off, 0), first);
            assert_eq!(buses(Message::NoteOff(Note::new(1, 60, 0.0)), 1), other);
        }
    }

    #[test]
    fn each_midi_output_is_an_event_bus_the_host_turns_on_and_off_for_itself() {
        let component = active::<QuietSplitter>();
        let event = MediaTypes_::kEvent as MediaType;
        let output = BusDirections_::kOutput as BusDirection;
        let events = list(vec![host_event(
            0,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let sent = list(Vec::new());
        let sent_list = sent
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
        let mut data = data(16);
        data.inputEvents = events.as_ptr();
        data.outputEvents = sent_list.as_ptr();
        // SAFETY: plain calls on the component, what they write living for each, and the data and its event lists live
        // for each process call.
        unsafe {
            assert_eq!(component.getBusCount(event, output), 2);
            // SAFETY: BusInfo is plain C data, all of it zero.
            let mut info: BusInfo = std::mem::zeroed();
            for (index, name) in [(0, "Main"), (1, "Dry")] {
                let result = component.getBusInfo(event, output, index, &mut info);
                assert_eq!(result, kResultOk);
                assert_eq!(crate::strings::read_utf16(&info.name), name);
                assert_eq!(info.channelCount, 16);
            }
            for none in [-1, 2] {
                let result = component.getBusInfo(event, output, none, &mut info);
                assert_eq!(result, kInvalidArgument);
            }
            for (on, buses) in [([1, 1], &[0, 1][..]), ([0, 1], &[1]), ([1, 0], &[0])] {
                for (index, on) in (0..).zip(on) {
                    let result = component.activateBus(event, output, index, on);
                    assert_eq!(result, kResultOk);
                }
                sent.0.borrow_mut().clear();
                assert_eq!(component.process(&mut data), kResultOk);
                let came: Vec<i32> = sent.0.borrow().iter().map(|event| event.busIndex).collect();
                assert_eq!(came, buses);
                let outgoing = component.outgoing.lock();
                let outgoing =
                    outgoing.expect("no test thread panicked while holding the notes sent");
                assert!(
                    outgoing
                        .notes
                        .iter()
                        .all(|sent| buses.contains(&i32::from(sent.output))),
                    "a note whose end the host would not get"
                );
            }
        }
    }

    #[test]
    fn a_note_plugframe_ends_ends_under_the_id_it_started_under() {
        // What has plugframe end the processor's note as the next block starts.
        type End = fn(&Component<Arpeggiator>);
        let ends: [(&str, End); 3] = [
            ("processing stopped and started", |component| {
                // SAFETY: plain calls on the component, which processes no call meanwhile.
                unsafe {
                    assert_eq!(component.setProcessing(0), kResultOk);
                    assert_eq!(component.setProcessing(1), kResultOk);
                }
            }),
            ("another processor handed over", |component| {
                let (made, _) = component
                    .shared
                    .instance
                    .activate()
                    .expect("the test plugin makes a processor for the processing set up");
                component.shared.audio.hand_over(made);
            }),
            ("bypassed", |component| {
                let parameters = &component.shared.instance.parameters;
                parameters.set_normalized(parameters.bypass_index(), 1.0);
            }),
        ];
        for (name, end) in ends {
            let component = active::<Arpeggiator>();
            let given = list(vec![host_event(
                0,
                enums::as_u32(kNoteOnEvent),
                note_on(60, 1.0, -1),
            )])
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
            let sent = list(Vec::new());
            let sent_list = sent
                .to_com_ptr::<IEventList>()
                .expect("the class implements the interface it is cast to");
            let mut data = data(16);
            data.inputEvents = given.as_ptr();
            data.outputEvents = sent_list.as_ptr();
            // SAFETY: the data and its event lists live for the call.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            let started = note_id(&sent.0.borrow()[0]);
            sent.0.borrow_mut().clear();
            data.inputEvents = std::ptr::null_mut();
            end(&component);
            // SAFETY: as above.
            assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
            let sent = sent.0.borrow();
            let ended: Vec<_> = sent
                .iter()
                .map(|event| (u32::from(event.r#type), note_id(event)))
                .collect();
            assert_eq!(ended, [(enums::as_u32(kNoteOffEvent), started)], "{name}");
        }
    }

    #[test]
    fn a_note_playing_keeps_its_id_to_itself_and_the_oldest_past_the_most_is_forgotten() {
        let mut outgoing = Outgoing::new(true, &NoteExpressionLane::ALL);
        let ends = |outgoing: &mut Outgoing, id| -> Vec<i32> {
            let off = Message::NoteOff(sixty(Some(id)));
            sent(outgoing, &[off]).iter().map(note_id).collect()
        };
        let held = outgoing.start(sixty(Some(0)), 0);
        for _ in SENT_IDS {
            let number = outgoing.start(sixty(Some(1)), 0);
            assert_ne!(number, held);
            assert_eq!(ends(&mut outgoing, 1), [number]);
        }
        let numbers: Vec<i32> = (1..=KEPT_NOTES as u32)
            .map(|id| outgoing.start(sixty(Some(id)), 0))
            .collect();
        assert_eq!(ends(&mut outgoing, 0), [NO_ID], "forgotten");
        for (id, &number) in (1..).zip(&numbers) {
            assert!(SENT_IDS.contains(&number));
            assert_eq!(ends(&mut outgoing, id), [number], "its own");
        }
    }

    #[test]
    fn a_call_without_frames_reads_and_writes_no_audio() {
        let component = active::<Synth>();
        let log = Arc::clone(&component.shared.instance.plugin.0);
        let events = list(vec![host_event(
            0,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        // A host that gives a bus without buffers in a call of no frames, and one without the second's in another.
        let mut none = [std::ptr::null_mut(); 2];
        let mut output = bus(&mut none);
        let mut data = data(0);
        data.numOutputs = 1;
        data.outputs = &mut output;
        data.inputEvents = events.as_ptr();
        // SAFETY: the data, its bus and its events live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        let mut left = [9.0f32; 8];
        let mut outputs = [left.as_mut_ptr(), std::ptr::null_mut()];
        let mut output = bus(&mut outputs);
        data.numSamples = 8;
        data.outputs = &mut output;
        // SAFETY: as above, and the first channel lives for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        assert_eq!(
            left, [0.5; 8],
            "the channels up to the first without a buffer"
        );
        assert_eq!(
            log.lock()
                .expect("no test thread panicked while holding the processor's log")
                .frames,
            [0, 8]
        );
    }

    #[test]
    fn an_event_bus_the_host_turns_off_passes_no_events() {
        let component = active::<Arpeggiator>();
        let log = Arc::clone(&component.shared.instance.plugin.0);
        let event = MediaTypes_::kEvent as MediaType;
        let (input, output) = (
            BusDirections_::kInput as BusDirection,
            BusDirections_::kOutput as BusDirection,
        );
        let events = list(vec![host_event(
            0,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let sent = list(Vec::new());
        let sent_list = sent
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
        let mut data = data(16);
        data.inputEvents = events.as_ptr();
        data.outputEvents = sent_list.as_ptr();
        // SAFETY: plain calls on the component, and the data and its event lists live for each process call.
        unsafe {
            assert_eq!(component.activateBus(event, input, 0, 0), kResultOk);
            assert_eq!(component.process(&mut data), kResultOk);
            assert!(
                log.lock()
                    .expect("no test thread panicked while holding the processor's log")
                    .events
                    .is_empty()
            );
            assert_eq!(component.activateBus(event, input, 0, 1), kResultOk);
            assert_eq!(component.activateBus(event, output, 0, 0), kResultOk);
            assert_eq!(component.process(&mut data), kResultOk);
            assert_eq!(
                log.lock()
                    .expect("no test thread panicked while holding the processor's log")
                    .events
                    .len(),
                1
            );
            assert!(sent.0.borrow().is_empty(), "the processor sent events");
            assert_eq!(component.activateBus(event, output, 0, 1), kResultOk);
            assert_eq!(component.process(&mut data), kResultOk);
            assert!(!sent.0.borrow().is_empty());
            let playing = || {
                let outgoing = component.outgoing.lock();
                outgoing
                    .expect("no test thread panicked while holding the notes sent")
                    .notes
                    .len()
            };
            assert_eq!(playing(), 1);
            assert_eq!(component.activateBus(event, output, 0, 0), kResultOk);
            assert_eq!(component.process(&mut data), kResultOk);
            assert_eq!(playing(), 0, "a note whose end the host would not get");
        }
    }

    #[test]
    fn an_instrument_s_key_input_is_its_first_input_bus() {
        let synth = active::<KeyedSynth>();
        let log = Arc::clone(&synth.shared.instance.plugin.0);
        let (mut mono, mut stereo) = (SpeakerArr::kMono, SpeakerArr::kStereo);
        let audio = MediaTypes_::kAudio as MediaType;
        let input = BusDirections_::kInput as BusDirection;
        // SAFETY: plain calls on the component, what they write living for each.
        unsafe {
            assert_eq!(synth.getBusCount(audio, input), 1);
            // SAFETY: BusInfo is plain C data, all of it zero.
            let mut info: BusInfo = std::mem::zeroed();
            assert_eq!(synth.getBusInfo(audio, input, 0, &mut info), kResultOk);
            assert_eq!(info.busType, enums::as_i32(BusTypes_::kAux));
            assert_eq!(
                synth.getBusInfo(audio, input, 1, &mut info),
                kInvalidArgument
            );
            assert_eq!(synth.setActive(0), kResultOk);
            assert_eq!(
                synth.setBusArrangements(&mut mono, 1, &mut stereo, 1),
                kResultTrue
            );
            assert_eq!(synth.setActive(1), kResultOk);
            let mut arrangement = 0;
            assert_eq!(
                synth.getBusArrangement(input, 0, &mut arrangement),
                kResultOk
            );
            assert_eq!(arrangement, SpeakerArr::kMono);
            assert_eq!(synth.activateBus(audio, input, 0, 1), kResultOk);
        }
        let mut key = [0.75f32; 8];
        let mut left = [9.0f32; 8];
        let mut right = [9.0f32; 8];
        let mut keys = [key.as_mut_ptr()];
        let mut outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
        let (mut key_bus, mut output_bus) = (bus(&mut keys), bus(&mut outputs));
        let mut data = data(8);
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut key_bus;
        data.outputs = &mut output_bus;
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { synth.process(&mut data) }, kResultOk);
        assert_eq!(
            log.lock()
                .expect("no test thread panicked while holding the processor's log")
                .keys,
            [Some(0.75)]
        );
        assert_eq!((left, right), ([0.5; 8], [0.5; 8]), "no main input");
    }

    #[test]
    fn a_call_without_frames_hands_on_its_events_and_without_them_sets_the_parameters() {
        let component = active::<Synth>();
        let log = Arc::clone(&component.shared.instance.plugin.0);
        let events = list(vec![host_event(
            0,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let mut with_events = data(0);
        with_events.inputEvents = events.as_ptr();
        // SAFETY: the data and its events live for the call.
        assert_eq!(unsafe { component.process(&mut with_events) }, kResultOk);
        {
            let log = log
                .lock()
                .expect("no test thread panicked while holding the processor's log");
            assert_eq!(log.frames, [0]);
            assert_eq!(
                log.events,
                [(0, Ok(Message::NoteOn(Note::new(0, 60, 1.0))))]
            );
        }
        let changes = changes(vec![(GAIN[0].numeric_id(), vec![(0, 1.0)])]);
        let mut without_events = data(0);
        without_events.inputParameterChanges = changes.as_ptr();
        // SAFETY: the data and its changes live for the call.
        assert_eq!(unsafe { component.process(&mut without_events) }, kResultOk);
        assert_eq!(
            log.lock()
                .expect("no test thread panicked while holding the processor's log")
                .frames,
            [0]
        );
        let parameters = &component.shared.instance.parameters;
        assert_eq!(parameters.normalized(0usize), 1.0);
    }

    #[test]
    fn while_the_host_processes_the_controller_s_values_leave_the_processor_s() {
        let component = active::<Synth>();
        let gain = GAIN[0].numeric_id();
        let parameters = &component.shared.instance.parameters;
        // What the controller is told, and then the parameter's value.
        let told = |value| {
            // SAFETY: a plain call on the component.
            let result = unsafe { component.setParamNormalized(gain, value) };
            assert_eq!(result, kResultOk);
            parameters.normalized(0usize)
        };
        let changes = changes(vec![(gain, vec![(0, 0.5)])]);
        // A host that does not process hands its changes to the processor in calls without frames.
        let mut flush = data(0);
        flush.inputParameterChanges = changes.as_ptr();
        // SAFETY: the data and its changes live for the call.
        assert_eq!(unsafe { component.process(&mut flush) }, kResultOk);
        assert_eq!(told(0.25), 0.25, "before a block");
        let mut playing = playing(0);
        // With the transport playing, and from a host that says nothing of it.
        for context in [&raw mut playing, std::ptr::null_mut()] {
            let mut block = data(8);
            // However long this thread waits between the calls.
            block.processMode = enums::as_i32(ProcessModes_::kOffline);
            let mut next = block;
            block.processContext = context;
            block.inputParameterChanges = changes.as_ptr();
            // SAFETY: the data, its context and its changes live for the call.
            assert_eq!(unsafe { component.process(&mut block) }, kResultOk);
            assert_eq!(told(1.0), 0.5, "the value the host sent the processor");
            // SAFETY: the data lives for the call.
            assert_eq!(unsafe { component.process(&mut next) }, kResultOk);
            assert_eq!(told(1.0), 0.5, "after a block without changes");
            // SAFETY: a plain call on the component.
            assert_eq!(unsafe { component.setProcessing(0) }, kResultOk);
            assert_eq!(told(1.0), 1.0, "once processing stops");
        }
    }

    #[test]
    fn a_midi_effect_has_no_audio_and_its_events_reach_the_host() {
        let component = active::<Arpeggiator>();
        let (audio, event) = (
            MediaTypes_::kAudio as MediaType,
            MediaTypes_::kEvent as MediaType,
        );
        // SAFETY: plain calls on the component, what they write living for each.
        unsafe {
            for dir in [BusDirections_::kInput, BusDirections_::kOutput] {
                let dir = dir as BusDirection;
                assert_eq!(component.getBusCount(audio, dir), 0);
                assert_eq!(component.getBusCount(event, dir), 1);
                // SAFETY: BusInfo is plain C data, all of it zero.
                let mut info: BusInfo = std::mem::zeroed();
                assert_eq!(component.getBusInfo(event, dir, 0, &mut info), kResultOk);
                assert_eq!(info.channelCount, 16);
                assert_eq!(
                    component.getBusInfo(audio, dir, 0, &mut info),
                    kInvalidArgument
                );
            }
            assert_eq!(component.setActive(0), kResultOk);
            let none = std::ptr::null_mut();
            assert_eq!(component.setBusArrangements(none, 0, none, 0), kResultTrue);
            let mut stereo = SpeakerArr::kStereo;
            assert_eq!(
                component.setBusArrangements(none, 0, &mut stereo, 1),
                kResultFalse
            );
            assert_eq!(component.setActive(1), kResultOk);
        }
        let events = list(vec![host_event(
            3,
            enums::as_u32(kNoteOnEvent),
            note_on(60, 1.0, -1),
        )])
        .to_com_ptr::<IEventList>()
        .expect("the class implements the interface it is cast to");
        let sent = list(Vec::new());
        let sent_list = sent
            .to_com_ptr::<IEventList>()
            .expect("the class implements the interface it is cast to");
        let mut data = data(16);
        data.inputEvents = events.as_ptr();
        data.outputEvents = sent_list.as_ptr();
        // SAFETY: the data and its event lists live for the call.
        assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
        let sent = sent.0.borrow();
        let kind = |kind| enums::as_u32(kind) as u16;
        let cc = kind(kLegacyMIDICCOutEvent);
        let kinds: Vec<(i32, u16)> = sent
            .iter()
            .map(|event| (event.sampleOffset, event.r#type))
            .collect();
        assert_eq!(
            kinds,
            [
                (3, kind(kNoteOnEvent)),
                (4, cc),
                (4, cc),
                (4, cc),
                (4, cc),
                (5, kind(kDataEvent)),
                (5, kind(kPolyPressureEvent)),
                (5, kind(kNoteExpressionValueEvent)),
                (5, kind(kNoteExpressionValueEvent)),
            ]
        );
        // SAFETY: each event holds the data its type says.
        let (note, controllers, data, pressure, tuning) = unsafe {
            (
                sent[0].__field0.noteOn,
                sent[1..5]
                    .iter()
                    .map(|event| event.__field0.midiCCOut)
                    .map(|out| (out.controlNumber, out.channel, out.value, out.value2))
                    .collect::<Vec<_>>(),
                sent[5].__field0.data,
                sent[6].__field0.polyPressure,
                sent[7].__field0.noteExpressionValue,
            )
        };
        assert_eq!((note.channel, note.pitch), (0, 64));
        assert!(SENT_IDS.contains(&note.noteId), "an id of a plugin's");
        assert_eq!(
            controllers,
            [
                (74, 1, 127, 0),
                (129, 2, 0, 64),
                (128, 0, 127, 0),
                (130, 3, 5, 0)
            ]
        );
        // SAFETY: the bytes are the processor's output's, which lives until the next process call.
        let bytes = unsafe { slice::from_raw_parts(data.bytes, data.size as usize) };
        assert_eq!(bytes, SYSEX);
        assert_eq!(
            (pressure.pitch, pressure.pressure, pressure.noteId),
            (64, 0.5, note.noteId)
        );
        let tuning_id = crate::expressions::type_id(Expression::Tuning);
        assert_eq!(
            (Some(tuning.typeId), tuning.noteId),
            (tuning_id, note.noteId)
        );
        assert!((tuning.value - 0.55).abs() < 1e-9);
        assert_eq!(
            note_id(&sent[8]),
            note.noteId,
            "an expression without an id is of the key's note"
        );
    }

    #[test]
    fn a_processor_handed_over_runs_from_the_next_call_with_the_host_s_controllers_started_over() {
        let synth = active::<Synth>();
        let modulation = midi::FIRST_ID + 1;
        let changes = changes(vec![(modulation, vec![(0, 0.75)])]);
        let mut call = data(0);
        call.inputParameterChanges = changes.as_ptr();
        // SAFETY: plain calls on a live component, the data and its changes living for each.
        let (started, changed) = unsafe {
            let started = synth.getParamNormalized(modulation);
            assert_eq!(synth.process(&mut call), kResultOk);
            (started, synth.getParamNormalized(modulation))
        };
        assert_eq!(changed, 0.75);
        let (made, _) = synth
            .shared
            .instance
            .activate()
            .expect("the test plugin makes a processor for the processing set up");
        synth.shared.audio.hand_over(made);
        // SAFETY: plain calls on a live component, the data living for the call.
        let after = unsafe {
            assert_eq!(synth.process(&mut data(0)), kResultOk);
            synth.getParamNormalized(modulation)
        };
        assert!(!synth.shared.audio.take_handed_over(), "the call took it");
        assert_eq!(after, started);
    }

    #[test]
    fn a_plugin_that_takes_midi_maps_mpe_s_gestures_onto_tuning_brightness_and_pressure() {
        use vst3::Steinberg::Vst::PhysicalUITypeIDs_::{
            kPUIPressure, kPUITypeCount, kPUIXMovement, kPUIYMovement,
        };
        use vst3::Steinberg::Vst::{
            INoteExpressionPhysicalUIMapping, INoteExpressionPhysicalUIMappingTrait, PhysicalUIMap,
            PhysicalUIMapList,
        };

        let plain = ComWrapper::new(Component::<Kinds>::new());
        assert!(
            plain
                .to_com_ptr::<INoteExpressionPhysicalUIMapping>()
                .is_none()
        );
        let synth = ComWrapper::new(Component::<Synth>::new());
        let mapping = synth
            .to_com_ptr::<INoteExpressionPhysicalUIMapping>()
            .expect("the class implements the interface it is cast to");
        let mut maps =
            [kPUIXMovement, kPUIYMovement, kPUIPressure, kPUITypeCount].map(|id| PhysicalUIMap {
                physicalUITypeID: enums::as_u32(id),
                noteExpressionTypeID: 0,
            });
        let mut list = PhysicalUIMapList {
            count: maps.len() as u32,
            map: maps.as_mut_ptr(),
        };
        // SAFETY: the list and its maps live for each call.
        unsafe {
            assert_eq!(
                mapping.getPhysicalUIMapping(1, 0, &mut list),
                kInvalidArgument,
                "no event input bus of its index"
            );
            assert_eq!(
                mapping.getPhysicalUIMapping(0, 3, &mut list),
                vst3::Steinberg::kResultOk
            );
        }
        assert_eq!(
            maps.map(|map| crate::expressions::expression(map.noteExpressionTypeID)),
            [
                Some(Expression::Tuning),
                Some(Expression::Brightness),
                Some(Expression::Pressure),
                None
            ]
        );
    }

    #[test]
    fn only_a_plugin_that_takes_midi_maps_controllers_and_lists_their_parameters() {
        let synth = ComWrapper::new(Component::<Synth>::new());
        let plain = ComWrapper::new(Component::<Kinds>::new());
        assert!(plain.to_com_ptr::<FUnknown>().is_some());
        assert!(plain.to_com_ptr::<IPluginBase>().is_some());
        assert!(plain.to_com_ptr::<IComponent>().is_some());
        assert!(plain.to_com_ptr::<IAudioProcessor>().is_some());
        assert!(plain.to_com_ptr::<IProcessContextRequirements>().is_some());
        assert!(plain.to_com_ptr::<IEditController>().is_some());
        assert!(plain.to_com_ptr::<IUnitInfo>().is_some());
        assert!(plain.to_com_ptr::<IMidiMapping>().is_none());
        assert!(plain.to_com_ptr::<INoteExpressionController>().is_none());
        assert!(synth.to_com_ptr::<INoteExpressionController>().is_some());
        let mapping = synth
            .to_com_ptr::<IMidiMapping>()
            .expect("the class implements the interface it is cast to");
        let mut id = 0;
        // SAFETY: plain calls on live components, what they write living for each.
        unsafe {
            assert_eq!(
                plain.getParameterCount() as usize,
                plain.shared.instance.parameters.count()
            );
            assert_eq!(synth.getParameterCount() as usize, 2 + midi::COUNT);
            assert_eq!(
                mapping.getMidiControllerAssignment(0, 0, 7, &mut id),
                kResultTrue
            );
            assert_eq!(
                mapping.getMidiControllerAssignment(1, 0, 7, &mut id),
                kResultFalse
            );
            // SAFETY: ParameterInfo is plain C data, all of it zero.
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(synth.getParameterInfo(2, &mut info), kResultOk);
            assert_eq!(info.id, midi::FIRST_ID);
            let past = (2 + midi::COUNT) as i32;
            assert_eq!(synth.getParameterInfo(past, &mut info), kInvalidArgument);
        }
    }

    #[test]
    fn an_instrument_has_an_output_alone_and_an_effect_may_widen_its_input() {
        let synth = Component::<Synth>::new();
        let widener = active::<Widener>();
        let (mut mono, mut stereo) = (SpeakerArr::kMono, SpeakerArr::kStereo);
        let audio = MediaTypes_::kAudio as MediaType;
        let (input, output) = (
            BusDirections_::kInput as BusDirection,
            BusDirections_::kOutput as BusDirection,
        );
        // SAFETY: plain calls on the components, the arrangements living for each.
        unsafe {
            assert_eq!(synth.getBusCount(audio, input), 0);
            assert_eq!(synth.getBusCount(audio, output), 1);
            let none = std::ptr::null_mut();
            assert_eq!(
                synth.setBusArrangements(none, 0, &mut stereo, 1),
                kResultTrue
            );
            assert_eq!(
                synth.setBusArrangements(&mut mono, 1, &mut stereo, 1),
                kResultFalse
            );
            assert_eq!(widener.setActive(0), kResultOk);
            assert_eq!(
                widener.setBusArrangements(&mut stereo, 1, &mut stereo, 1),
                kResultFalse,
                "not a pair it lists"
            );
            assert_eq!(
                widener.setBusArrangements(&mut mono, 1, &mut stereo, 1),
                kResultTrue
            );
            assert_eq!(widener.setActive(1), kResultOk);
            let mut arrangement = 0;
            assert_eq!(
                widener.getBusArrangement(input, 0, &mut arrangement),
                kResultOk
            );
            assert_eq!(arrangement, SpeakerArr::kMono);
            assert_eq!(
                widener.getBusArrangement(output, 0, &mut arrangement),
                kResultOk
            );
            assert_eq!(arrangement, SpeakerArr::kStereo);
        }
        let mut samples = [0.25f32; 8];
        let mut left = [9.0f32; 8];
        let mut right = [9.0f32; 8];
        let mut inputs = [samples.as_mut_ptr()];
        let mut outputs = [left.as_mut_ptr(), right.as_mut_ptr()];
        let (mut input_bus, mut output_bus) = (bus(&mut inputs), bus(&mut outputs));
        let mut data = data(8);
        data.numInputs = 1;
        data.numOutputs = 1;
        data.inputs = &mut input_bus;
        data.outputs = &mut output_bus;
        // SAFETY: the data, its buses and their channels live for the call.
        assert_eq!(unsafe { widener.process(&mut data) }, kResultOk);
        assert_eq!(
            (left, right),
            ([0.25; 8], [0.25; 8]),
            "the input in each channel"
        );
    }

    /// Scales its channels by the gain, the key added in, and sends each of the host's events back, allocating nothing.
    struct Quiet;

    impl Processor for Quiet {
        fn process(&mut self, block: &mut Block<'_, '_>) {
            let gain = block.plain(0usize) as f32;
            let key = block
                .key()
                .and_then(|key| key.first().copied())
                .unwrap_or(&[]);
            let input = block.input().first().copied().unwrap_or(&[]);
            let frames = block.frames();
            for channel in block.channels().iter_mut() {
                for frame in 0..frames {
                    let given = input.get(frame).copied().unwrap_or(channel[frame]);
                    channel[frame] = given * gain + key.get(frame).copied().unwrap_or(0.0);
                }
            }
            for event in block.events() {
                block.send(event);
                block.send(event.with_output(1));
            }
        }

        fn reset(&mut self) {}
    }

    /// A plugin of `Quiet`, of the pairs of buses `$buses`, taking and sending notes and MIDI as `$midi` says, with a
    /// key input as `$key` says, and what else `$more` declares.
    macro_rules! quiet {
        ($name:ident, $buses:expr, $midi:expr, $key:expr, $id:expr $(, { $($more:tt)* })?) => {
            struct $name;

            impl Plugin for $name {
                const NAME: &'static str = stringify!($name);
                const VENDOR: &'static str = "plugframe";
                const VERSION: &'static str = "0";
                const PARAMETERS: &'static [Parameter] = &GAIN;
                const BUSES: &'static [Buses] = $buses;
                const MIDI_INPUT: bool = $midi;
                const MIDI_OUTPUT: bool = $midi;
                $($($more)*)?
                const SIDECHAIN: bool = $key;
                type Processor = Quiet;

                fn new() -> Self {
                    $name
                }

                fn processor(
                    &self,
                    _setup: &Setup,
                    _parameters: &Parameters,
                ) -> Result<Quiet, PluginError> {
                    Ok(Quiet)
                }
            }

            impl Vst3Plugin for $name {
                const CLASS_ID: [u32; 4] = $id;
                const SUBCATEGORIES: &'static str = "Fx";
            }
        };
    }

    quiet!(
        QuietEffect,
        &[Buses::effect(Layout::Stereo)],
        true,
        true,
        [40, 41, 42, 43]
    );
    quiet!(
        QuietWidener,
        &[Buses::new(Layout::Mono, Layout::Stereo)],
        false,
        true,
        [44, 45, 46, 47]
    );
    quiet!(
        QuietSynth,
        &[Buses::instrument(Layout::Stereo)],
        true,
        true,
        [48, 49, 50, 51]
    );
    quiet!(
        QuietArpeggiator,
        &[Buses::NONE],
        true,
        false,
        [52, 53, 54, 55]
    );
    quiet!(
        QuietSplitter,
        &[Buses::NONE],
        true,
        false,
        [56, 57, 58, 59],
        {
            const MIDI_OUTPUTS: &'static [&'static str] = &["Main", "Dry"];
        }
    );
    quiet!(
        QuietSelector,
        &[Buses::NONE],
        true,
        false,
        [64, 65, 66, 67],
        {
            const ARTICULATIONS: bool = true;
        }
    );

    /// The host's process context: playing from `position` at 120 beats a minute in 4/4.
    fn playing(position: i64) -> vst3::Steinberg::Vst::ProcessContext {
        use vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::{
            kPlaying, kProjectTimeMusicValid, kTempoValid, kTimeSigValid,
        };
        // SAFETY: ProcessContext is plain C data, all of it zero.
        let mut context: vst3::Steinberg::Vst::ProcessContext = unsafe { std::mem::zeroed() };
        context.state =
            enums::as_u32(kPlaying | kTempoValid | kTimeSigValid | kProjectTimeMusicValid);
        context.sampleRate = 48_000.0;
        context.projectTimeSamples = position;
        context.tempo = 120.0;
        context.timeSigNumerator = 4;
        context.timeSigDenominator = 4;
        context
    }

    /// The process calls of a component of `P`, its main input apart from its output, of `layout`, where `apart`, with
    /// the host's parameter changes, the bypass switching among them, its notes and controllers, its transport, a key
    /// and an output event list with room for what the plugin sends; what they allocate. Each call's lists are made
    /// before it.
    fn calls_of<P: Vst3Plugin>(
        apart: Option<(i32, vst3::Steinberg::Vst::SpeakerArrangement)>,
    ) -> u64 {
        const MOST: usize = 16;
        let component = active::<P>();
        let audio = MediaTypes_::kAudio as MediaType;
        let input = BusDirections_::kInput as BusDirection;
        // SAFETY: plain calls on the component, the arrangements living for each.
        unsafe {
            if let Some((inputs, mut output)) = apart {
                let mut mono = SpeakerArr::kMono;
                let main = if inputs > 0 {
                    &raw mut mono
                } else {
                    std::ptr::null_mut()
                };
                assert_eq!(component.setActive(0), kResultOk);
                assert_eq!(
                    component.setBusArrangements(main, inputs, &mut output, 1),
                    kResultTrue
                );
                assert_eq!(component.setActive(1), kResultOk);
            }
            if P::SIDECHAIN {
                let key = Component::<P>::key_bus();
                assert_eq!(component.activateBus(audio, input, key, 1), kResultOk);
            }
        }
        let shape = plugframe::wrapper::Shape::of::<P>();
        let gain = GAIN[0].numeric_id();
        let bypass = plugframe::BYPASS.numeric_id();
        let mut samples = vec![vec![0.25f32; MOST * 3]; 6];
        let mut calls = 0;
        let mut position = 0;
        for frames in [1, 7, MOST, MOST * 3] {
            for bypassed in [false, true, false] {
                let last = frames as i32 - 1;
                let middle = frames as i32 / 2;
                let changes = changes(vec![
                    (gain, vec![(0, 0.5), (last, 0.25)]),
                    (bypass, vec![(middle, f64::from(u8::from(bypassed)))]),
                    (midi::FIRST_ID + 1, vec![(middle, 0.5)]),
                ]);
                let given = list(vec![
                    host_event(0, enums::as_u32(kNoteOnEvent), note_on(60, 1.0, 1)),
                    tagged(0, SHORT_TYPE_ID, 1, 0x2100),
                    tagged(last, END_TYPE_ID, 1, 0x2000),
                    host_event(last, enums::as_u32(kNoteOffEvent), note_off(60, 1)),
                ])
                .to_com_ptr::<IEventList>()
                .expect("the class implements the interface it is cast to");
                let sent = ComWrapper::new(List(RefCell::new(Vec::with_capacity(1024))))
                    .to_com_ptr::<IEventList>()
                    .expect("the class implements the interface it is cast to");
                let mut context = playing(position);
                position += frames as i64;
                let mut channels: Vec<*mut f32> = samples
                    .iter_mut()
                    .map(|channel| channel.as_mut_ptr())
                    .collect();
                let (main, rest) = channels.split_at_mut(2);
                let (key, output) = rest.split_at_mut(2);
                let mut inputs = if shape.input {
                    vec![
                        bus(&mut main[..if apart.is_some() { 1 } else { 2 }]),
                        bus(key),
                    ]
                } else {
                    vec![bus(key)]
                };
                let mut outputs = [bus(output)];
                let mut data = data(frames as i32);
                if shape.output {
                    data.numInputs = inputs.len() as i32;
                    data.inputs = inputs.as_mut_ptr();
                    data.numOutputs = 1;
                    data.outputs = outputs.as_mut_ptr();
                }
                data.inputParameterChanges = changes.as_ptr();
                data.inputEvents = given.as_ptr();
                data.outputEvents = sent.as_ptr();
                data.processContext = &mut context;
                calls += plugframe::audit::allocator_calls(|| {
                    // SAFETY: the data, its buses, lists and context, and their channels live for the call.
                    assert_eq!(unsafe { component.process(&mut data) }, kResultOk);
                });
            }
        }
        calls
    }

    /// One test, as the count is the whole binary's while a test counts: tests counting at once would count each
    /// other's.
    #[test]
    fn process_calls_allocate_nothing() {
        assert_eq!(calls_of::<QuietEffect>(None), 0, "an effect's");
        assert_eq!(
            calls_of::<QuietWidener>(Some((1, SpeakerArr::kStereo))),
            0,
            "a widening effect's"
        );
        assert_eq!(
            calls_of::<QuietSynth>(Some((0, SpeakerArr::kStereo))),
            0,
            "an instrument's"
        );
        assert_eq!(calls_of::<QuietArpeggiator>(None), 0, "a MIDI effect's");
        assert_eq!(calls_of::<QuietSplitter>(None), 0, "one's of two outputs");
        assert_eq!(calls_of::<QuietSelector>(None), 0, "one's of articulations");
    }
}
