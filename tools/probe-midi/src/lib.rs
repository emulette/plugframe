//! plugframe's MIDI effect probe: notes and MIDI in and out, without audio, to check plugframe's MIDI effects in hosts
//! and in its bundle tests, not to learn from. It transposes the notes it takes by its Transpose, and sends every other
//! message on as it came: controllers, channel pressure, pitch bend, program changes and system exclusive data. Its
//! Delay sends everything later by 64 or 256 samples, which is its latency, and tells the host so as it changes. Its
//! Echo plays each note again an octave up, `ECHO_FRAMES` later, at half its velocity. A note ends at the key its start
//! was transposed to, whatever Transpose is by then. While its Dry is on, a second MIDI output sends what the probe
//! takes as it came, as late as the rest.

use std::mem;

use plugframe::{
    Automation, Block, Buses, Event, EventBuffer, Message, Param, Parameter, Parameters, Plugin,
    PluginError, Processor, Range, Setup,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

/// The Delay choices, in samples.
pub const DELAY_SAMPLES: [u32; 3] = [0, 64, 256];
/// How long after a note Echo plays it again.
pub const ECHO_FRAMES: usize = 32;
/// How far up Echo plays a note again, in semitones.
pub const ECHO_INTERVAL: u8 = 12;

const PARAMETERS: [Parameter; 4] = [
    Parameter::new(
        "transpose",
        "Transpose",
        Range::Steps { min: -24, max: 24 },
        0.0,
    )
    .with_unit("st"),
    Parameter::new("delay", "Delay", Range::Choice(&["Off", "64", "256"]), 0.0)
        .with_automation(Automation::ChangesLatency),
    Parameter::new("echo", "Echo", Range::Toggle, 0.0),
    Parameter::new("dry", "Dry", Range::Toggle, 0.0),
];
/// How far the notes are transposed, in semitones.
pub const TRANSPOSE: Param<i32> = Param::new(&PARAMETERS, 0);
/// The delay's choice, an index into `DELAY_SAMPLES`.
pub const DELAY: Param<usize> = Param::new(&PARAMETERS, 1);
/// While on, each note plays again `ECHO_FRAMES` later.
pub const ECHO: Param<bool> = Param::new(&PARAMETERS, 2);
/// While on, `DRY_OUTPUT` sends what the probe takes as it came.
pub const DRY: Param<bool> = Param::new(&PARAMETERS, 3);
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// The MIDI output Dry sends through, by its place in the probe's `MIDI_OUTPUTS`.
pub const DRY_OUTPUT: u8 = 1;

pub struct ProbeMidi;

impl Plugin for ProbeMidi {
    const NAME: &'static str = "plugframe Probe MIDI";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const BUSES: &'static [Buses] = &[Buses::NONE];
    const MIDI_INPUT: bool = true;
    const MIDI_OUTPUT: bool = true;
    const MIDI_OUTPUTS: &'static [&'static str] = &["Main", "Dry"];

    type Processor = MidiProcessor;

    fn new() -> Self {
        ProbeMidi
    }

    fn processor(
        &self,
        setup: &Setup,
        parameters: &Parameters,
    ) -> Result<MidiProcessor, PluginError> {
        Ok(MidiProcessor {
            delay: self.latency(setup, parameters) as usize,
            started: [[None; 128]; 16],
            dry: [[false; 128]; 16],
            pending: EventBuffer::new(),
            kept: EventBuffer::new(),
            now: 0,
        })
    }

    fn latency(&self, _setup: &Setup, parameters: &Parameters) -> u32 {
        DELAY_SAMPLES[parameters.value(DELAY)]
    }
}

impl Vst3Plugin for ProbeMidi {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0002, 0x9D41_2E7B, 0x60C3_A518];
    const SUBCATEGORIES: &'static str = "Fx";
}

impl ClapPlugin for ProbeMidi {
    const ID: &'static str = "dev.plugframe.probe.midi";
    const DESCRIPTION: &'static str =
        "Transposes notes, delays and echoes them, and passes MIDI on";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::UTILITY];
}

/// A note the processor started: the key it was sent at, and its echo's, if Echo was on as it started.
#[derive(Clone, Copy)]
struct Started {
    key: u8,
    echo: Option<u8>,
}

/// The notes transposed, everything delayed by the latency, and the echoes. It allocates nothing as it processes.
pub struct MidiProcessor {
    /// The latency the processor was made with, in samples.
    delay: usize,
    /// The note each channel's key started, as Transpose and Echo took it, while it plays.
    started: [[Option<Started>; 128]; 16],
    /// Whether each channel's key plays on the dry output.
    dry: [[bool; 128]; 16],
    /// What is sent in a later block, at its frame counted from the processor's first.
    pending: EventBuffer,
    /// Room the pending events not yet due move to.
    kept: EventBuffer,
    /// The frame the block starts at, counted from the processor's first.
    now: usize,
}

impl MidiProcessor {
    /// Sends `event` at its offset from the block's first frame, in this block if it falls in it and later otherwise.
    fn send(&mut self, block: &mut Block<'_, '_>, mut event: Event<'_>) {
        if event.offset < block.frames() {
            block.send(event);
        } else {
            event.offset += self.now;
            self.pending.push(event);
        }
    }

    /// The key the note of `key` on `channel` was sent at, or the one `transpose` gives where the processor started
    /// none.
    fn key_of(&self, channel: u8, key: u8, transpose: i32) -> Option<u8> {
        self.started[usize::from(channel & 0x0F)][usize::from(key)]
            .map(|started| started.key)
            .or_else(|| transposed(key, transpose))
    }

    /// Sends the pending events due in a block of `frames` frames, in their order, and keeps the others.
    fn send_due(&mut self, block: &mut Block<'_, '_>, frames: usize) {
        let end = self.now + frames;
        for mut event in self.pending.events() {
            if event.offset < end {
                event.offset -= self.now;
                block.send(event);
            } else {
                self.kept.push(event);
            }
        }
        self.pending.clear();
        mem::swap(&mut self.pending, &mut self.kept);
    }
}

impl MidiProcessor {
    /// Sends the host's `event` as it came, the latency later, on the dry output, if Dry is `on`; a note that started
    /// there ends there whatever Dry is by then.
    fn send_dry(&mut self, block: &mut Block<'_, '_>, mut event: Event<'_>, on: bool) {
        let mut sends = on;
        if let Message::NoteOn(note) | Message::NoteOff(note) = event.message {
            let plays = &mut self.dry[usize::from(note.channel & 0x0F)][usize::from(note.key)];
            let starts = matches!(event.message, Message::NoteOn(_));
            sends |= !starts && *plays;
            *plays = starts && on;
        }
        if sends {
            event.offset += self.delay;
            event.output = DRY_OUTPUT;
            self.send(block, event);
        }
    }
}

impl Processor for MidiProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let frames = block.frames();
        self.send_due(block, frames);
        let transpose = block.value(TRANSPOSE);
        let echo = block.value(ECHO);
        let dry = block.value(DRY);
        let delay = self.delay;
        for event in block.events() {
            self.send_dry(block, event, dry);
            // `message`, `later` than the event it is of comes out, as live as it.
            let out = |later: usize, message| {
                let mut sent = event;
                sent.offset += delay + later;
                sent.message = message;
                sent
            };
            match event.message {
                Message::NoteOn(mut note) => {
                    let Some(key) = transposed(note.key, transpose) else {
                        continue;
                    };
                    let echoed = echo
                        .then(|| key.checked_add(ECHO_INTERVAL).filter(|&key| key < 128))
                        .flatten();
                    self.started[usize::from(note.channel & 0x0F)][usize::from(note.key)] =
                        Some(Started { key, echo: echoed });
                    note.key = key;
                    self.send(block, out(0, Message::NoteOn(note)));
                    if let Some(key) = echoed {
                        note.key = key;
                        note.id = None;
                        note.velocity /= 2.0;
                        self.send(block, out(ECHO_FRAMES, Message::NoteOn(note)));
                    }
                }
                Message::NoteOff(mut note) => {
                    // A note off ends the echo its note started, whatever Echo is now; one of a note the processor
                    // did not start ends the key Transpose gives, and no echo.
                    let started = self.started[usize::from(note.channel & 0x0F)]
                        [usize::from(note.key)]
                    .take()
                    .or_else(|| {
                        transposed(note.key, transpose).map(|key| Started { key, echo: None })
                    });
                    let Some(started) = started else {
                        continue;
                    };
                    note.key = started.key;
                    self.send(block, out(0, Message::NoteOff(note)));
                    if let Some(key) = started.echo {
                        note.key = key;
                        note.id = None;
                        self.send(block, out(ECHO_FRAMES, Message::NoteOff(note)));
                    }
                }
                Message::Expression(mut expression) => {
                    let Some(key) = self.key_of(expression.channel, expression.key, transpose)
                    else {
                        continue;
                    };
                    expression.key = key;
                    self.send(block, out(0, Message::Expression(expression)));
                }
                Message::NoteController {
                    channel,
                    key,
                    controller,
                    assignable,
                    value,
                } => {
                    let Some(key) = self.key_of(channel, key, transpose) else {
                        continue;
                    };
                    let message = Message::NoteController {
                        channel,
                        key,
                        controller,
                        assignable,
                        value,
                    };
                    self.send(block, out(0, message));
                }
                message => self.send(block, out(0, message)),
            }
        }
        self.now += frames;
    }

    /// Forgets the notes it transposed and what it was to send later.
    fn reset(&mut self) {
        self.started = [[None; 128]; 16];
        self.dry = [[false; 128]; 16];
        self.pending.clear();
        self.kept.clear();
        self.now = 0;
    }
}

/// `key` transposed by `semitones`; `None` past MIDI's keys.
fn transposed(key: u8, semitones: i32) -> Option<u8> {
    u8::try_from(i32::from(key) + semitones)
        .ok()
        .filter(|&key| key < 128)
}

plugframe_vst3::export!(ProbeMidi);
plugframe_clap::export!(ProbeMidi);
plugframe_glue::export!(ProbeMidi);
