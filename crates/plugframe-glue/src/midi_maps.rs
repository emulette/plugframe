//! The MIDI messages an Audio Unit's host maps to parameters (`kAudioUnitProperty_AllParameterMIDIMappings` and the
//! properties beside it), as a host's MIDI Learn does: each message the unit gets sets the parameters mapped to it, and
//! the next one becomes the mapping a host has asked the unit to learn.
//!
//! The host's threads change the table and the audio thread reads it, trying its lock alone: a message that comes while
//! the table changes moves nothing. What the audio thread did, the parameters it moved and the mapping it learned, is
//! kept in atomics until the main thread takes it to tell the host.

use std::mem::offset_of;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError, TryLockError};

use plugframe::{Expression, Message, Parameter, Parameters};

/// AudioToolbox's `kAudioUnitScope_Global`, the scope of every parameter of the unit.
const GLOBAL_SCOPE: u32 = 0;

/// AudioToolbox's `AUParameterMIDIMappingFlags`: a message on any channel matches.
const ANY_CHANNEL: u32 = 1 << 0;
/// A note, or its pressure, of any key matches.
const ANY_NOTE: u32 = 1 << 1;
/// The message moves the parameter between `sub_range_min` and `sub_range_max`, plain values.
const SUB_RANGE: u32 = 1 << 2;
/// The message turns the parameter from its one end to the other.
const TOGGLE: u32 = 1 << 3;
/// The message sets the parameter to one of its ends, as a switch does.
const BIPOLAR: u32 = 1 << 4;
/// The parameter is on as the message's switch is on, rather than as it is off.
const BIPOLAR_ON: u32 = 1 << 5;

const NOTE_OFF: u8 = 0x80;
const NOTE_ON: u8 = 0x90;
const KEY_PRESSURE: u8 = 0xA0;
const CONTROL_CHANGE: u8 = 0xB0;
const PROGRAM_CHANGE: u8 = 0xC0;
const CHANNEL_PRESSURE: u8 = 0xD0;
const PITCH_BEND: u8 = 0xE0;
/// MIDI's first channel mode message, as all notes off: those are controllers in form alone, and carry no value.
const FIRST_CHANNEL_MODE: u8 = 120;
/// The most value of a switch that is off, 64 of 127, as Apple's header has it.
const SWITCH_OFF: f64 = 64.0 / 127.0;
/// The most a MIDI 1.0 pitch bend rises, of 14 bits around 8192.
const MOST_BEND: f64 = 8191.0 / 8192.0;

/// AudioToolbox's `AUParameterMIDIMapping`, which the C header knows as `PfMidiMapping`: any bits are one.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct PfMidiMapping {
    pub(crate) scope: u32,
    pub(crate) element: u32,
    pub(crate) parameter: u32,
    pub(crate) flags: u32,
    pub(crate) sub_range_min: f32,
    pub(crate) sub_range_max: f32,
    /// The message's status, its channel in the lowest 4 bits.
    pub(crate) status: u8,
    /// The message's key, controller or program; unused for the others.
    pub(crate) data1: u8,
    pub(crate) reserved1: u8,
    pub(crate) reserved2: u8,
    pub(crate) reserved3: u32,
}

// The C++ glue asserts that Apple's has the same layout.
const _: () = assert!(
    size_of::<PfMidiMapping>() == 32
        && offset_of!(PfMidiMapping, parameter) == 8
        && offset_of!(PfMidiMapping, flags) == 12
        && offset_of!(PfMidiMapping, sub_range_min) == 16
        && offset_of!(PfMidiMapping, status) == 24
        && offset_of!(PfMidiMapping, data1) == 25
        && offset_of!(PfMidiMapping, reserved3) == 28
);

impl PfMidiMapping {
    fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    /// Whether the numbers in it are ones a message and a parameter can have.
    fn is_valid(&self) -> bool {
        let ranged = !self.has(SUB_RANGE)
            || (self.sub_range_min.is_finite() && self.sub_range_max.is_finite());
        (NOTE_OFF..0xF0).contains(&self.status) && self.data1 < 128 && ranged
    }

    /// How far, from 0 to 1, `heard` moves a parameter along the mapping's range; `None` for another message than the
    /// mapping's.
    fn along(&self, heard: &Heard) -> Option<f64> {
        if self.status & 0xF0 != heard.command
            || (!self.has(ANY_CHANNEL) && self.status & 0x0F != heard.channel)
        {
            return None;
        }
        let any_note = self.has(ANY_NOTE);
        match (heard.command, heard.data1) {
            (NOTE_OFF | NOTE_ON, Some(key)) if any_note => Some(f64::from(key) / 127.0),
            (KEY_PRESSURE, _) if any_note => Some(heard.value),
            (_, Some(data1)) if data1 != self.data1 => None,
            _ => Some(heard.value),
        }
    }

    /// The normalized value of `parameter` at `along`, from 0 to 1, of the mapping's range: the parameter's own, or
    /// the plain one the mapping gives, as far as it is within the parameter's.
    fn normalized(&self, parameter: &Parameter, along: f64) -> f64 {
        if !self.has(SUB_RANGE) {
            return along;
        }
        let (min, max) = (f64::from(self.sub_range_min), f64::from(self.sub_range_max));
        parameter.normalized(min + (max - min) * along)
    }

    /// The normalized value `heard` sets `parameter` to, whose value is `current`; `None` where it does not.
    fn target(&self, parameter: &Parameter, heard: &Heard, current: f64) -> Option<f64> {
        let along = self.along(heard)?;
        let along = if self.has(TOGGLE) {
            let [off, on] = [0.0, 1.0].map(|end| self.normalized(parameter, end));
            let is_on = (current - on).abs() < (current - off).abs();
            f64::from(u8::from(!is_on))
        } else if self.has(BIPOLAR) {
            let switched_on = along > SWITCH_OFF;
            f64::from(u8::from(switched_on == self.has(BIPOLAR_ON)))
        } else {
            along
        };
        Some(self.normalized(parameter, along))
    }
}

/// A channel message as a mapping takes it.
struct Heard {
    /// Its status without the channel.
    command: u8,
    channel: u8,
    /// Its key, controller or program; `None` for the others.
    data1: Option<u8>,
    /// Its value, from 0 to 1.
    value: f64,
}

impl Heard {
    /// `message` as a mapping takes it; `None` for one no mapping names.
    fn of(message: &Message<'_>) -> Option<Self> {
        let (command, channel, data1, value) = match *message {
            Message::NoteOff(note) => (NOTE_OFF, note.channel, Some(note.key), note.velocity),
            Message::NoteOn(note) => (NOTE_ON, note.channel, Some(note.key), note.velocity),
            Message::Expression(expression) if expression.kind == Expression::Pressure => (
                KEY_PRESSURE,
                expression.channel,
                Some(expression.key),
                expression.value,
            ),
            Message::ControlChange {
                channel,
                controller,
                value,
            } => (CONTROL_CHANGE, channel, Some(controller), value),
            Message::ProgramChange { channel, program } => {
                (PROGRAM_CHANGE, channel, Some(program), 1.0)
            }
            Message::ChannelPressure { channel, pressure } => {
                (CHANNEL_PRESSURE, channel, None, pressure)
            }
            Message::PitchBend { channel, value } => (PITCH_BEND, channel, None, value),
            _ => return None,
        };
        let mut value = f64::from(value);
        if command == PITCH_BEND {
            // MIDI 1.0's most is a step short of 1, which is to reach the parameter's end all the same.
            value = (value / if value > 0.0 { MOST_BEND } else { 1.0 } + 1.0) / 2.0;
        }
        Some(Self {
            command,
            channel: channel & 0x0F,
            data1,
            value: value.clamp(0.0, 1.0),
        })
    }

    /// Whether a host that asks the unit to learn a message takes this one: not a note's end, which follows each start,
    /// nor a channel mode message, which a host sends as it stops.
    fn is_learned(&self) -> bool {
        match self.command {
            NOTE_OFF => false,
            CONTROL_CHANGE => self.data1.is_some_and(|data1| data1 < FIRST_CHANNEL_MODE),
            _ => true,
        }
    }
}

/// How `MidiMaps::change` changes the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// Restores the mappings from a project, leaving out parameters the plugin no longer has.
    Replace,
    /// The host sets the whole table. Refuse it if even one entry cannot be used.
    SetAll,
    /// Each takes the place of its parameter's.
    Add,
    /// Each names a parameter, whose mapping goes, whatever its message.
    Remove,
}

struct Table {
    /// Each parameter's mapping, by the parameter's index.
    slots: Box<[Option<PfMidiMapping>]>,
    /// The mapping whose message is the next to come, and its parameter's index.
    learning: Option<(usize, PfMidiMapping)>,
    /// The mapping learned last, until the host asks for another or clears it.
    learned: Option<PfMidiMapping>,
}

/// Where a parameter a message moved is on its way to the host.
#[derive(Clone, Copy)]
#[repr(u8)]
enum Move {
    /// Not moved, or told.
    None,
    /// Set in the block to come, which has yet to be processed.
    Held,
    /// In the parameter's value, for the main thread to tell.
    Made,
}

/// A parameter a message moved.
struct Moved {
    /// A `Move`.
    state: AtomicU8,
    /// The normalized value it is moved to, as the bits of an `f64`.
    target: AtomicU64,
}

/// An instance's mappings of MIDI messages to its parameters, at most one a parameter.
pub(crate) struct MidiMaps {
    table: Mutex<Table>,
    /// Whether the table has a mapping, or one is to be learned: read first, so that a unit without pays nothing else.
    active: AtomicBool,
    /// Each parameter's, by its index.
    moved: Box<[Moved]>,
    /// Whether any of `moved` is `Held`.
    any_held: AtomicBool,
    /// Whether any of `moved` may be `Made`.
    any_made: AtomicBool,
    /// A mapping was learned that the host is yet to be told of.
    untold: AtomicBool,
}

impl MidiMaps {
    /// Without a mapping, for the plugin's `count` parameters, the first ones, which excludes the host's bypass; none
    /// for a plugin that takes no MIDI.
    pub(crate) fn new(count: usize) -> Self {
        Self {
            table: Mutex::new(Table {
                slots: vec![None; count].into_boxed_slice(),
                learning: None,
                learned: None,
            }),
            active: AtomicBool::new(false),
            moved: (0..count)
                .map(|_| Moved {
                    state: AtomicU8::new(Move::None as u8),
                    target: AtomicU64::new(0),
                })
                .collect(),
            any_held: AtomicBool::new(false),
            any_made: AtomicBool::new(false),
            untold: AtomicBool::new(false),
        }
    }

    /// The table, once no thread holds it; off the audio thread.
    fn table(&self) -> MutexGuard<'_, Table> {
        self.table.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes whether `table`, which the caller holds, has the audio thread look into it.
    fn note_active(&self, table: &Table) {
        let active = table.learning.is_some() || table.slots.iter().any(Option::is_some);
        self.active.store(active, Ordering::Release);
    }

    /// The index of the parameter `mapping` names; `None` for one the unit has not, or whose value hosts do not set.
    fn index_of(&self, mapping: &PfMidiMapping, parameters: &Parameters) -> Option<usize> {
        if mapping.scope != GLOBAL_SCOPE || mapping.element != 0 {
            return None;
        }
        let index = parameters.index_of(mapping.parameter)?;
        let parameter = parameters.info(index)?;
        (index < self.moved.len() && !parameter.is_read_only() && !parameter.is_hidden())
            .then_some(index)
    }

    /// Off the audio thread: calls `each` with every mapping, in the parameters' order.
    pub(crate) fn mappings(&self, each: impl FnMut(PfMidiMapping)) {
        self.table().slots.iter().flatten().copied().for_each(each);
    }

    /// Takes the last mapping of each parameter. `SetAll` tells whether the host's whole table was accepted, even
    /// where unchanged. The other changes ignore unusable entries and tell whether the host needs a notification.
    pub(crate) fn change(
        &self,
        how: Change,
        mappings: impl IntoIterator<Item = PfMidiMapping>,
        parameters: &Parameters,
    ) -> bool {
        let mut table = self.table();
        let mut slots = match how {
            Change::Replace | Change::SetAll => vec![None; table.slots.len()].into_boxed_slice(),
            Change::Add | Change::Remove => table.slots.clone(),
        };
        for mapping in mappings {
            let index = self.index_of(&mapping, parameters);
            if let Some(index) = index
                && (how == Change::Remove || mapping.is_valid())
            {
                slots[index] = (how != Change::Remove).then_some(mapping);
            } else if how == Change::SetAll {
                return false;
            }
        }
        let changed = table.slots != slots;
        table.slots = slots;
        self.note_active(&table);
        how == Change::SetAll || changed
    }

    /// Off the audio thread: has the next message that can be mapped become `mapping`'s, in place of what was to be
    /// learned, and forgets the mapping learned before; `None` only does the latter two. Whether it is to be learned:
    /// not one `change` would leave out for more than its message.
    pub(crate) fn learn(&self, mapping: Option<PfMidiMapping>, parameters: &Parameters) -> bool {
        let request = mapping.and_then(|mapping| {
            let index = self.index_of(&mapping, parameters)?;
            // The message is the one to come, whatever the request has in its place.
            let mapping = PfMidiMapping {
                status: NOTE_ON,
                data1: 0,
                ..mapping
            };
            mapping.is_valid().then_some((index, mapping))
        });
        let mut table = self.table();
        table.learning = request;
        table.learned = None;
        self.untold.store(false, Ordering::Release);
        self.note_active(&table);
        request.is_some()
    }

    /// Off the audio thread: the mapping learned last; `None` where the host asked for none, or for another since, or
    /// cleared it, and until its message comes.
    pub(crate) fn learned(&self) -> Option<PfMidiMapping> {
        self.table().learned
    }

    /// On the main thread: whether a mapping was learned since the last time, for the host to be told.
    pub(crate) fn take_untold(&self) -> bool {
        self.untold.swap(false, Ordering::AcqRel)
    }

    /// On the audio thread: `message` becomes the mapping's to be learned, or sets each parameter mapped to it, `set`
    /// called with the parameter's index and its normalized value, from the message's frame of the block to come. It
    /// neither waits nor allocates: a message that comes while another thread holds the table does nothing.
    pub(crate) fn hear(
        &self,
        message: &Message<'_>,
        parameters: &Parameters,
        mut set: impl FnMut(usize, f64),
    ) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let Some(heard) = Heard::of(message) else {
            return;
        };
        let mut table = match self.table.try_lock() {
            Ok(table) => table,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if heard.is_learned()
            && let Some((index, request)) = table.learning.take()
        {
            let mapping = PfMidiMapping {
                status: heard.command | heard.channel,
                data1: heard.data1.unwrap_or(0),
                ..request
            };
            table.slots[index] = Some(mapping);
            table.learned = Some(mapping);
            self.untold.store(true, Ordering::Release);
            return;
        }
        for (index, mapping) in table.slots.iter().enumerate() {
            let (Some(mapping), Some(parameter)) = (mapping, parameters.info(index)) else {
                continue;
            };
            let moved = &self.moved[index];
            // An earlier message of the block set the parameter to a value it has yet to take.
            let current = if moved.state.load(Ordering::Relaxed) == Move::Held as u8 {
                f64::from_bits(moved.target.load(Ordering::Relaxed))
            } else {
                parameters.normalized(index)
            };
            if let Some(target) = mapping.target(parameter, &heard, current) {
                set(index, target);
                moved.target.store(target.to_bits(), Ordering::Relaxed);
                moved.state.store(Move::Held as u8, Ordering::Relaxed);
                self.any_held.store(true, Ordering::Relaxed);
            }
        }
    }

    /// On the audio thread, once a block has taken its changes: the parameters moved in it have their values, which the
    /// host may be told. It neither waits nor allocates.
    pub(crate) fn settle(&self) {
        if !self.any_held.swap(false, Ordering::Relaxed) {
            return;
        }
        for moved in &self.moved {
            if moved.state.load(Ordering::Relaxed) == Move::Held as u8 {
                moved.state.store(Move::Made as u8, Ordering::Release);
            }
        }
        self.any_made.store(true, Ordering::Release);
    }

    /// On the main thread: writes to `indices` those of the parameters messages moved since the last time, as many as
    /// fit, the rest left for the next time; how many it wrote.
    pub(crate) fn take_moved(&self, indices: &mut [u32]) -> usize {
        if !self.any_made.swap(false, Ordering::AcqRel) {
            return 0;
        }
        let mut count = 0;
        for (index, moved) in (0..).zip(&self.moved) {
            if moved.state.load(Ordering::Acquire) != Move::Made as u8 {
                continue;
            }
            let Some(slot) = indices.get_mut(count) else {
                self.any_made.store(true, Ordering::Release);
                break;
            };
            // One moved again meanwhile is told once that block is processed.
            let taken = moved.state.compare_exchange(
                Move::Made as u8,
                Move::None as u8,
                Ordering::AcqRel,
                Ordering::Relaxed,
            );
            if taken.is_ok() {
                *slot = index;
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use plugframe::audit::allocator_calls;
    use plugframe::{Note, NoteExpression, Range};

    use super::*;

    const PARAMETERS: &[Parameter] = &[
        Parameter::new(
            "level",
            "Level",
            Range::Linear {
                min: -20.0,
                max: 20.0,
            },
            0.0,
        ),
        Parameter::new("on", "On", Range::Toggle, 0.0),
        Parameter::new("peak", "Peak", Range::Toggle, 0.0).read_only(),
        Parameter::new("mode", "Mode", Range::Toggle, 0.0).hidden(),
    ];
    const LEVEL: usize = 0;
    const ON: usize = 1;
    const PEAK: usize = 2;
    const MODE: usize = 3;

    fn mapping(index: usize, status: u8, data1: u8, flags: u32) -> PfMidiMapping {
        PfMidiMapping {
            parameter: PARAMETERS[index].numeric_id(),
            status,
            data1,
            flags,
            ..PfMidiMapping::default()
        }
    }

    /// `mapping` between `min` and `max`.
    fn between(min: f32, max: f32, mapping: PfMidiMapping) -> PfMidiMapping {
        PfMidiMapping {
            flags: mapping.flags | SUB_RANGE,
            sub_range_min: min,
            sub_range_max: max,
            ..mapping
        }
    }

    fn control(channel: u8, controller: u8, value: u8) -> Message<'static> {
        Message::ControlChange {
            channel,
            controller,
            value: f32::from(value) / 127.0,
        }
    }

    fn note_on(channel: u8, key: u8, velocity: f32) -> Message<'static> {
        Message::NoteOn(Note::new(channel, key, velocity))
    }

    fn maps(mappings: &[PfMidiMapping], parameters: &Parameters) -> MidiMaps {
        let maps = MidiMaps::new(PARAMETERS.len());
        maps.change(Change::Add, mappings.iter().copied(), parameters);
        maps
    }

    /// The parameters `message` sets, each by index with its normalized value.
    fn heard(maps: &MidiMaps, parameters: &Parameters, message: &Message<'_>) -> Vec<(usize, f64)> {
        let mut set = Vec::with_capacity(PARAMETERS.len());
        let calls = allocator_calls(|| {
            maps.hear(message, parameters, |index, value| set.push((index, value)));
        });
        assert_eq!(calls, 0, "the audio thread allocates nothing");
        set
    }

    fn all(maps: &MidiMaps) -> Vec<PfMidiMapping> {
        let mut all = Vec::new();
        maps.mappings(|mapping| all.push(mapping));
        all
    }

    #[test]
    fn a_message_sets_the_parameter_its_mapping_says_to_the_value_it_says() {
        let poly_pressure =
            |key| Message::Expression(NoteExpression::new(2, key, Expression::Pressure, 0.25));
        let tuning = Message::Expression(NoteExpression::new(2, 60, Expression::Tuning, 0.25));
        let note_off = Message::NoteOff(Note::new(2, 60, 0.5));
        let bend = |value| Message::PitchBend { channel: 2, value };
        let pressure = Message::ChannelPressure {
            channel: 2,
            pressure: 0.75,
        };
        let program = |program| Message::ProgramChange {
            channel: 2,
            program,
        };
        let cc = |flags| mapping(LEVEL, 0xB2, 7, flags);
        let note = |flags| mapping(LEVEL, 0x92, 60, flags);
        for (what, mapping, message, expected) in [
            ("the controller", cc(0), control(2, 7, 127), Some(1.0)),
            ("its least", cc(0), control(2, 7, 0), Some(0.0)),
            ("another", cc(0), control(2, 8, 127), None),
            ("another channel", cc(0), control(3, 7, 127), None),
            (
                "any channel",
                cc(ANY_CHANNEL),
                control(3, 7, 127),
                Some(1.0),
            ),
            ("a note", note(0), note_on(2, 60, 0.5), Some(0.5)),
            ("another key", note(0), note_on(2, 61, 0.5), None),
            ("the note's end", note(0), note_off, None),
            ("any key", note(ANY_NOTE), note_on(2, 127, 0.5), Some(1.0)),
            (
                "a note's end",
                mapping(LEVEL, 0x82, 60, 0),
                note_off,
                Some(0.5),
            ),
            (
                "a poly pressure",
                mapping(LEVEL, 0xA2, 60, 0),
                poly_pressure(60),
                Some(0.25),
            ),
            (
                "another's",
                mapping(LEVEL, 0xA2, 60, 0),
                poly_pressure(61),
                None,
            ),
            (
                "any's",
                mapping(LEVEL, 0xA2, 60, ANY_NOTE),
                poly_pressure(61),
                Some(0.25),
            ),
            ("a tuning", mapping(LEVEL, 0xA2, 60, 0), tuning, None),
            (
                "a program",
                mapping(LEVEL, 0xC2, 5, 0),
                program(5),
                Some(1.0),
            ),
            (
                "another program",
                mapping(LEVEL, 0xC2, 5, 0),
                program(6),
                None,
            ),
            (
                "a pressure",
                mapping(LEVEL, 0xD2, 99, 0),
                pressure,
                Some(0.75),
            ),
            ("no bend", mapping(LEVEL, 0xE2, 99, 0), bend(0.0), Some(0.5)),
            (
                "the least bend",
                mapping(LEVEL, 0xE2, 99, 0),
                bend(-1.0),
                Some(0.0),
            ),
            (
                "MIDI 1.0's most",
                mapping(LEVEL, 0xE2, 0, 0),
                bend(8191.0 / 8192.0),
                Some(1.0),
            ),
            (
                "the most bend",
                mapping(LEVEL, 0xE2, 0, 0),
                bend(1.0),
                Some(1.0),
            ),
            (
                "a range's end",
                between(-10.0, 10.0, cc(0)),
                control(2, 7, 127),
                Some(0.75),
            ),
            (
                "its start",
                between(-10.0, 10.0, cc(0)),
                control(2, 7, 0),
                Some(0.25),
            ),
            (
                "one turned round",
                between(10.0, -10.0, cc(0)),
                control(2, 7, 0),
                Some(0.75),
            ),
            (
                "one past the parameter's",
                between(0.0, 1e30, cc(0)),
                control(2, 7, 127),
                Some(1.0),
            ),
            (
                "a switch at 64",
                cc(BIPOLAR | BIPOLAR_ON),
                control(2, 7, 64),
                Some(0.0),
            ),
            (
                "a switch at 65",
                cc(BIPOLAR | BIPOLAR_ON),
                control(2, 7, 65),
                Some(1.0),
            ),
            (
                "one turned round at 64",
                cc(BIPOLAR),
                control(2, 7, 64),
                Some(1.0),
            ),
            (
                "one turned round at 65",
                cc(BIPOLAR),
                control(2, 7, 65),
                Some(0.0),
            ),
        ] {
            let parameters = Parameters::new(PARAMETERS);
            let maps = maps(&[mapping], &parameters);
            let set = heard(&maps, &parameters, &message);
            assert_eq!(
                set.len(),
                usize::from(expected.is_some()),
                "{what}: {set:?}"
            );
            for ((index, value), expected) in set.into_iter().zip(expected) {
                assert_eq!(index, LEVEL, "{what}");
                assert!(
                    (value - expected).abs() < 1e-6,
                    "{what}: {value} is not {expected}"
                );
            }
        }
    }

    #[test]
    fn a_toggle_turns_with_each_message_it_is_mapped_to() {
        let parameters = Parameters::new(PARAMETERS);
        let maps = maps(
            &[
                mapping(ON, 0x92, 60, TOGGLE),
                between(-10.0, 10.0, mapping(LEVEL, 0xB2, 7, TOGGLE)),
            ],
            &parameters,
        );
        // Within one block, before the parameter has the value of the first.
        let start = note_on(2, 60, 1.0);
        assert_eq!(heard(&maps, &parameters, &start), [(ON, 1.0)]);
        assert_eq!(heard(&maps, &parameters, &start), [(ON, 0.0)]);
        assert_eq!(heard(&maps, &parameters, &start), [(ON, 1.0)]);
        let end = Message::NoteOff(Note::new(2, 60, 0.0));
        assert_eq!(heard(&maps, &parameters, &end), []);
        maps.change(Change::Add, [mapping(ON, 0x82, 60, TOGGLE)], &parameters);
        assert_eq!(heard(&maps, &parameters, &start), []);
        assert_eq!(heard(&maps, &parameters, &end), [(ON, 0.0)]);
        assert_eq!(heard(&maps, &parameters, &end), [(ON, 1.0)]);
        // After it, from the parameter's own value, which the host may have set.
        maps.settle();
        parameters.set_normalized(LEVEL, 0.9);
        assert_eq!(
            heard(&maps, &parameters, &control(2, 7, 0)),
            [(LEVEL, 0.25)]
        );
        maps.settle();
        parameters.set_normalized(LEVEL, 0.25);
        assert_eq!(
            heard(&maps, &parameters, &control(2, 7, 0)),
            [(LEVEL, 0.75)]
        );
    }

    #[test]
    fn a_parameter_has_one_mapping_and_one_that_cannot_be_is_left_out() {
        let parameters = Parameters::new(PARAMETERS);
        let maps = MidiMaps::new(PARAMETERS.len());
        let (level, on) = (mapping(LEVEL, 0xB0, 7, 0), mapping(ON, 0x90, 60, TOGGLE));
        assert!(maps.change(Change::Add, [on, level], &parameters));
        assert_eq!(all(&maps), [level, on]);
        assert!(!maps.change(Change::Add, [level], &parameters));
        let other = mapping(LEVEL, 0xB0, 8, 0);
        assert!(maps.change(Change::Add, [other], &parameters));
        assert_eq!(all(&maps), [other, on]);

        let bypass = PfMidiMapping {
            parameter: Parameters::new(PARAMETERS)
                .info(PARAMETERS.len())
                .map_or(0, Parameter::numeric_id),
            ..level
        };
        let refused = [
            PfMidiMapping {
                parameter: !level.parameter,
                ..level
            },
            bypass,
            mapping(PEAK, 0xB0, 7, 0),
            mapping(MODE, 0xB0, 7, 0),
            PfMidiMapping { scope: 1, ..level },
            PfMidiMapping {
                element: 1,
                ..level
            },
            PfMidiMapping {
                status: 0x7F,
                ..level
            },
            PfMidiMapping {
                status: 0xF0,
                ..level
            },
            between(f32::NAN, 0.0, level),
            between(0.0, f32::INFINITY, level),
        ];
        assert!(!maps.change(Change::Add, refused, &parameters));
        assert!(maps.change(
            Change::Replace,
            refused.into_iter().chain([level]),
            &parameters
        ));
        assert_eq!(all(&maps), [level], "the rest is taken");

        // The parameter alone names the mapping to remove.
        assert!(!maps.change(Change::Remove, [on], &parameters));
        assert!(maps.change(Change::Remove, [other], &parameters));
        assert_eq!(all(&maps), []);
        assert_eq!(heard(&maps, &parameters, &control(0, 7, 127)), []);
    }

    #[test]
    fn the_next_message_that_can_be_mapped_is_learned() {
        let parameters = Parameters::new(PARAMETERS);
        let maps = maps(&[mapping(LEVEL, 0xB0, 1, 0)], &parameters);
        // The message in the request stands for none, as a host leaves it empty.
        let request = between(-10.0, 10.0, mapping(LEVEL, 0, 0, 0));
        assert!(maps.learn(Some(request), &parameters));
        assert_eq!(maps.learned(), None);
        for passed in [
            Message::NoteOff(Note::new(2, 60, 0.5)),
            control(2, 123, 0),
            Message::SysEx(&[0xF0, 0xF7]),
        ] {
            assert_eq!(heard(&maps, &parameters, &passed), []);
            assert_eq!(maps.learned(), None);
            assert!(!maps.take_untold());
        }
        assert_eq!(heard(&maps, &parameters, &control(2, 7, 127)), []);
        let learned = PfMidiMapping {
            status: 0xB2,
            data1: 7,
            ..request
        };
        assert_eq!(maps.learned(), Some(learned));
        assert_eq!(all(&maps), [learned], "in place of the parameter's");
        assert!(maps.take_untold());
        assert!(!maps.take_untold());
        assert_eq!(
            heard(&maps, &parameters, &control(2, 7, 127)),
            [(LEVEL, 0.75)]
        );

        assert!(!maps.learn(None, &parameters));
        assert_eq!(maps.learned(), None);
        assert_eq!(all(&maps), [learned], "clearing it leaves the mapping");
    }

    #[test]
    fn a_request_cleared_or_of_no_parameter_learns_nothing() {
        let parameters = Parameters::new(PARAMETERS);
        let maps = MidiMaps::new(PARAMETERS.len());
        let request = mapping(LEVEL, 0, 0, 0);
        assert!(maps.learn(Some(request), &parameters));
        maps.learn(None, &parameters);
        assert!(!maps.learn(
            Some(PfMidiMapping {
                parameter: !request.parameter,
                ..request
            }),
            &parameters
        ));
        assert_eq!(heard(&maps, &parameters, &control(2, 7, 127)), []);
        assert_eq!((maps.learned(), all(&maps)), (None, Vec::new()));
    }

    #[test]
    fn a_moved_parameter_is_told_once_its_block_is_processed() {
        let parameters = Parameters::new(PARAMETERS);
        let maps = maps(
            &[mapping(ON, 0xB0, 7, 0), mapping(LEVEL, 0xB0, 7, 0)],
            &parameters,
        );
        let mut indices = [u32::MAX; 2];
        heard(&maps, &parameters, &control(0, 7, 127));
        assert_eq!(maps.take_moved(&mut indices), 0);
        maps.settle();
        assert_eq!(maps.take_moved(&mut indices[..1]), 1, "as many as fit");
        assert_eq!(maps.take_moved(&mut indices[1..]), 1);
        assert_eq!(indices, [LEVEL as u32, ON as u32]);
        assert_eq!(maps.take_moved(&mut indices), 0);
    }
}
