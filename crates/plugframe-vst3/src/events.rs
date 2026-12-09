//! Notes and MIDI as VST3 hosts give and take them, for a plugin that takes or sends them: the host's events of a
//! process call, notes, poly pressure, note expressions and system exclusive data, with the changes of the MIDI
//! controllers' parameters turned back into the events they were, and the plugin's own events back to the host, its
//! controllers, pressure, pitch bend and program changes as MIDI's (`LegacyMIDICCOutEvent`).
//!
//! VST3 names a note expression's note by its id alone: the notes the host gives ids are kept, as they start, with their
//! channel and key, which plugframe's expressions carry. An expression of a note not kept is dropped.

use std::slice;

use plugframe::wrapper::to_midi;
use plugframe::{Event, Events, Expression, MAX_BLOCK_EVENTS, Message, Note, NoteExpression};
use vst3::ComRef;
use vst3::Steinberg::Vst::ControllerNumbers_::{kAfterTouch, kCtrlProgramChange, kPitchBend};
use vst3::Steinberg::Vst::DataEvent_::DataTypes_::kMidiSysEx;
use vst3::Steinberg::Vst::Event_::EventTypes_::{
    kDataEvent, kLegacyMIDICCOutEvent, kNoteExpressionValueEvent, kNoteOffEvent, kNoteOnEvent,
    kPolyPressureEvent,
};
use vst3::Steinberg::Vst::{
    DataEvent, Event__type0, IEventList, IEventListTrait, IParamValueQueueTrait, IParameterChanges,
    IParameterChangesTrait, LegacyMIDICCOutEvent, NoteExpressionValueEvent, NoteOffEvent,
    NoteOnEvent, PolyPressureEvent,
};
use vst3::Steinberg::kResultOk;

use crate::enums;
use crate::expressions::{self, expression_value, normalized};
use crate::midi;

/// The most notes with ids kept at once; past it, the note kept longest is forgotten.
const KEPT_NOTES: usize = 1024;

/// What the processor's side keeps between the host's events: room for the controllers' events of a call, made before
/// processing, and the notes playing that the host gave ids.
pub(crate) struct Incoming {
    /// The controllers' events of a call, at their frames, each with the order it came in.
    controllers: Vec<(usize, usize, Message<'static>)>,
    /// The notes playing that the host gave ids, oldest first: their id, channel and key.
    notes: Vec<(i32, u8, u8)>,
}

impl Incoming {
    /// The room a plugin that takes notes and MIDI (`midi_input`) needs; none for another. Allocates.
    pub(crate) fn new(midi_input: bool) -> Self {
        let room = |capacity| if midi_input { capacity } else { 0 };
        Self {
            controllers: Vec::with_capacity(room(MAX_BLOCK_EVENTS)),
            notes: Vec::with_capacity(room(KEPT_NOTES)),
        }
    }

    /// Forgets the notes playing, as processing starts again.
    pub(crate) fn forget_notes(&mut self) {
        self.notes.clear();
    }

    /// Keeps the note `id` of `key` on `channel`, which its expressions name it by. Allocates nothing.
    fn keep(&mut self, id: i32, channel: u8, key: u8) {
        if let Some(kept) = self.notes.iter_mut().find(|(each, ..)| *each == id) {
            *kept = (id, channel, key);
            return;
        }
        if self.notes.len() == self.notes.capacity() {
            if self.notes.is_empty() {
                return;
            }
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
    /// sets what the event plays with. How many `give` took. Allocates nothing.
    pub(crate) fn take(
        &mut self,
        changes: Option<ComRef<'_, IParameterChanges>>,
        events: Option<ComRef<'_, IEventList>>,
        mut give: impl FnMut(Event<'_>) -> bool,
    ) -> usize {
        self.take_controllers(changes);
        let mut taken = 0;
        let mut next = 0;
        let mut push = |event: Event<'_>| taken += usize::from(give(event));
        if let Some(events) = events {
            // SAFETY: the host's event list is valid for the process call.
            let count = unsafe { events.getEventCount() };
            for index in 0..count {
                // SAFETY: an Event is plain C data, all of it zero a valid one.
                let mut event: vst3::Steinberg::Vst::Event = unsafe { std::mem::zeroed() };
                // SAFETY: the host's event list is valid for the process call, `index` is within its count, and the
                // event outlives the call.
                if unsafe { events.getEvent(index, &mut event) } != kResultOk || event.busIndex != 0
                {
                    continue;
                }
                // SAFETY: the event is the host's, its data valid for the process call.
                let Some(event) = (unsafe { self.incoming(&event) }) else {
                    continue;
                };
                while let Some(&(offset, _, message)) = self.controllers.get(next)
                    && offset <= event.offset
                {
                    push(Event::new(offset, message));
                    next += 1;
                }
                push(event);
            }
        }
        for &(offset, _, message) in &self.controllers[next..] {
            push(Event::new(offset, message));
        }
        taken
    }

    /// Holds the controllers' events of the changes among `changes` to their parameters, at their frames and in the
    /// order of them, for `take`; as many as there is room for. Allocates nothing.
    fn take_controllers(&mut self, changes: Option<ComRef<'_, IParameterChanges>>) {
        self.controllers.clear();
        let Some(changes) = changes else {
            return;
        };
        // SAFETY: the host's parameter changes are valid for the process call.
        let count = unsafe { changes.getParameterCount() };
        for index in 0..count {
            // SAFETY: as above; `index` is within the count the host gave.
            let Some(queue) = (unsafe { ComRef::from_raw(changes.getParameterData(index)) }) else {
                continue;
            };
            // SAFETY: the host's queue is valid for the process call.
            let (id, points) = unsafe { (queue.getParameterId(), queue.getPointCount()) };
            let Some((channel, controller)) = midi::controller(id) else {
                continue;
            };
            for point in 0..points {
                let mut offset = 0;
                let mut value = 0.0;
                // SAFETY: as above; the point is within the count, and the out values outlive the call.
                if unsafe { queue.getPoint(point, &mut offset, &mut value) } != kResultOk {
                    continue;
                }
                if self.controllers.len() == self.controllers.capacity() {
                    break;
                }
                if let Some(message) = midi::message(channel, controller, value) {
                    let order = self.controllers.len();
                    self.controllers
                        .push((offset.max(0) as usize, order, message));
                }
            }
        }
        self.controllers
            .sort_unstable_by_key(|&(offset, order, _)| (offset, order));
    }

    /// The event the host's `event` is for the processor, its system exclusive data borrowed from it; none for one
    /// plugframe does not take, or of a channel, key or note out of range. Keeps the notes with ids that start, and
    /// forgets those that end.
    ///
    /// # Safety
    ///
    /// `event` is valid as the host gives it: its type says which of its data it holds, and a system exclusive
    /// message's bytes live while the event it gives does.
    unsafe fn incoming<'a>(&mut self, event: &'a vst3::Steinberg::Vst::Event) -> Option<Event<'a>> {
        let offset = event.sampleOffset.max(0) as usize;
        let kind = u32::from(event.r#type);
        let message = if kind == enums::as_u32(kNoteOnEvent) {
            // SAFETY: the event's type says it is a note on.
            let NoteOnEvent {
                channel,
                pitch,
                velocity,
                noteId,
                ..
            } = unsafe { event.__field0.noteOn };
            let (channel, key) = channel_key(channel, pitch)?;
            if noteId >= 0 {
                self.keep(noteId, channel, key);
            }
            Message::NoteOn(with_id(
                Note::new(channel, key, velocity.clamp(0.0, 1.0)),
                noteId,
            ))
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
            if noteId >= 0 {
                self.forget(noteId);
            }
            Message::NoteOff(with_id(
                Note::new(channel, key, velocity.clamp(0.0, 1.0)),
                noteId,
            ))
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
                NoteExpression::new(channel, key, Expression::Pressure, pressure.clamp(0.0, 1.0));
            Message::Expression(match u32::try_from(noteId) {
                Ok(id) => expression.with_id(id),
                Err(_) => expression,
            })
        } else if kind == enums::as_u32(kNoteExpressionValueEvent) {
            // SAFETY: the event's type says it is a note expression's value.
            let NoteExpressionValueEvent {
                typeId,
                noteId,
                value,
            } = unsafe { event.__field0.noteExpressionValue };
            let kind = expressions::expression(typeId)?;
            let (channel, key) = self.note(noteId)?;
            Message::Expression(
                NoteExpression::new(channel, key, kind, expression_value(kind, value))
                    .with_id(u32::try_from(noteId).ok()?),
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
        } else {
            return None;
        };
        Some(Event::new(offset, message))
    }
}

/// The channel and key VST3's `channel` and `pitch` are; none out of MIDI's range.
fn channel_key(channel: i16, pitch: i16) -> Option<(u8, u8)> {
    let channel = u8::try_from(channel).ok().filter(|&channel| channel < 16)?;
    let key = u8::try_from(pitch).ok().filter(|&key| key < 128)?;
    Some((channel, key))
}

/// `note` with VST3's note id `id`, which is none below 0.
fn with_id(note: Note, id: i32) -> Note {
    match u32::try_from(id) {
        Ok(id) => note.with_id(id),
        Err(_) => note,
    }
}

/// VST3's note id of plugframe's `id`: -1 for none, and for one past VST3's.
fn note_id(id: Option<u32>) -> i32 {
    id.and_then(|id| i32::try_from(id).ok()).unwrap_or(-1)
}

/// Gives `list` the events the processor sent, at their frames: system exclusive data points into `events`, whose
/// bytes the host reads before the next process call. An event VST3 cannot say is dropped: an expression other than
/// pressure of no note's id, and one out of MIDI's range.
pub(crate) fn send(events: Events<'_>, list: ComRef<'_, IEventList>) {
    for event in events {
        let Some(mut event) = outgoing(event) else {
            continue;
        };
        // SAFETY: the host's event list is valid for the process call, and copies the event it is given.
        unsafe { list.addEvent(&mut event) };
    }
}

/// The host's event `event` is; none for one VST3 cannot say.
fn outgoing(event: Event<'_>) -> Option<vst3::Steinberg::Vst::Event> {
    let (kind, data) = match event.message {
        Message::NoteOn(note) => (
            kNoteOnEvent,
            Event__type0 {
                noteOn: NoteOnEvent {
                    channel: i16::from(note.channel),
                    pitch: i16::from(note.key),
                    tuning: 0.0,
                    velocity: note.velocity,
                    length: 0,
                    noteId: note_id(note.id),
                },
            },
        ),
        Message::NoteOff(note) => (
            kNoteOffEvent,
            Event__type0 {
                noteOff: NoteOffEvent {
                    channel: i16::from(note.channel),
                    pitch: i16::from(note.key),
                    velocity: note.velocity,
                    noteId: note_id(note.id),
                    tuning: 0.0,
                },
            },
        ),
        Message::Expression(expression) if expression.kind == Expression::Pressure => (
            kPolyPressureEvent,
            Event__type0 {
                polyPressure: PolyPressureEvent {
                    channel: i16::from(expression.channel),
                    pitch: i16::from(expression.key),
                    pressure: expression.value,
                    noteId: note_id(expression.id),
                },
            },
        ),
        Message::Expression(expression) => (
            kNoteExpressionValueEvent,
            Event__type0 {
                noteExpressionValue: NoteExpressionValueEvent {
                    typeId: expressions::type_id(expression.kind)?,
                    noteId: i32::try_from(expression.id?).ok()?,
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
    Some(vst3::Steinberg::Vst::Event {
        busIndex: 0,
        sampleOffset: i32::try_from(event.offset).unwrap_or(i32::MAX),
        ppqPosition: 0.0,
        flags: 0,
        r#type: enums::as_u32(kind) as u16,
        __field0: data,
    })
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

    use plugframe::{
        Block, Buses, Layout, Parameter, Parameters, Plugin, PluginError, Processor, Range, Setup,
    };
    use vst3::Steinberg::Vst::{
        AudioBusBuffers, BusDirection, BusDirections_, BusInfo, IAudioProcessorTrait,
        IComponentTrait, IEditControllerTrait, IMidiMapping, IMidiMappingTrait,
        INoteExpressionController, IParamValueQueue, MediaType, MediaTypes_, ParamID, ParamValue,
        ParameterInfo, ProcessData, ProcessModes_, ProcessSetup, SpeakerArr, SymbolicSampleSizes_,
    };
    use vst3::Steinberg::{int32, kInvalidArgument, kResultFalse, kResultTrue, tresult};
    use vst3::{Class, ComPtr, ComWrapper};

    use super::*;
    use crate::Vst3Plugin;
    use crate::component::Component;
    use crate::errors;
    use crate::stream::tests::Kinds;

    /// An event as the processor got it, its system exclusive data, if any, apart.
    type Got = (usize, Result<Message<'static>, Vec<u8>>);

    /// What a recording processor got: its events, and the frames of each block.
    #[derive(Default)]
    struct Log {
        events: Vec<Got>,
        frames: Vec<usize>,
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
            let mut log = self.0.lock().expect(errors::TEST_LOG_LOCK);
            log.frames.push(block.frames());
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
    /// `$input` and `$output` say.
    macro_rules! recording {
        ($name:ident, $buses:expr, $input:expr, $output:expr, $id:expr) => {
            struct $name(Arc<Mutex<Log>>);

            impl Plugin for $name {
                const NAME: &'static str = stringify!($name);
                const VENDOR: &'static str = "plugframe";
                const VERSION: &'static str = "0";
                const PARAMETERS: &'static [Parameter] = &GAIN;
                const BUSES: &'static [Buses] = $buses;
                const MIDI_INPUT: bool = $input;
                const MIDI_OUTPUT: bool = $output;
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
                    .expect(errors::VST3_INTERFACE)
            })
            .collect();
        ComWrapper::new(Changes(queues))
            .to_com_ptr::<IParameterChanges>()
            .expect(errors::VST3_INTERFACE)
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
                        typeId: tuning.expect(errors::TEST_CONTROLLER_MAPPED),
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
        ])
        .to_com_ptr::<IEventList>()
        .expect(errors::VST3_INTERFACE);
        let gain = GAIN[0].numeric_id();
        let modulation = midi::id(0, 1).expect(errors::TEST_CONTROLLER_MAPPED);
        let bend = midi::id(0, 129).expect(errors::TEST_CONTROLLER_MAPPED);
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
            let log = log.lock().expect(errors::TEST_LOG_LOCK);
            assert_eq!(
                log.events,
                [
                    cc(1, 0.0),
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
                0.0,
                "not set by the host"
            );
            assert_eq!(component.setParamNormalized(modulation, 0.5), kResultOk);
            assert_eq!(component.getParamNormalized(modulation), 0.5);
        }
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
        .expect(errors::VST3_INTERFACE);
        let mut with_events = data(0);
        with_events.inputEvents = events.as_ptr();
        // SAFETY: the data and its events live for the call.
        assert_eq!(unsafe { component.process(&mut with_events) }, kResultOk);
        {
            let log = log.lock().expect(errors::TEST_LOG_LOCK);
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
        assert_eq!(log.lock().expect(errors::TEST_LOG_LOCK).frames, [0]);
        let parameters = &component.shared.instance.parameters;
        assert_eq!(parameters.normalized(0usize), 1.0);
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
        .expect(errors::VST3_INTERFACE);
        let sent = list(Vec::new());
        let sent_list = sent
            .to_com_ptr::<IEventList>()
            .expect(errors::VST3_INTERFACE);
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
            ],
            "an expression of no note's id is dropped"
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
        assert_eq!((note.channel, note.pitch, note.noteId), (0, 64, 7));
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
            (64, 0.5, 7)
        );
        let tuning_id = crate::expressions::type_id(Expression::Tuning);
        assert_eq!((Some(tuning.typeId), tuning.noteId), (tuning_id, 7));
        assert!((tuning.value - 0.55).abs() < 1e-9);
    }

    #[test]
    fn only_a_plugin_that_takes_midi_maps_controllers_and_lists_their_parameters() {
        let synth = ComWrapper::new(Component::<Synth>::new());
        let plain = ComWrapper::new(Component::<Kinds>::new());
        assert!(plain.to_com_ptr::<IMidiMapping>().is_none());
        assert!(plain.to_com_ptr::<INoteExpressionController>().is_none());
        assert!(synth.to_com_ptr::<INoteExpressionController>().is_some());
        let mapping = synth
            .to_com_ptr::<IMidiMapping>()
            .expect(errors::VST3_INTERFACE);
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
            assert_eq!(id, midi::FIRST_ID + 7);
            assert_eq!(
                mapping.getMidiControllerAssignment(0, 15, 129, &mut id),
                kResultTrue
            );
            assert_eq!(id, (1 << 31) - 1);
            assert_eq!(
                mapping.getMidiControllerAssignment(0, 0, 130, &mut id),
                kResultFalse,
                "the program change"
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
}
