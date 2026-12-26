//! plugframe's instrument probe: notes in, audio out, to check plugframe's instruments in hosts and in its bundle
//! tests, not to learn from. It plays up to `VOICES` notes at once, or fewer as its Voices has it, which it tells the
//! host, a new note past them taking the place of the oldest; notes of one key over each other end by their ids. Its
//! Shape plays each note as a sine at the note's pitch, or as a level that tells a test which notes play: the note's
//! velocity times its pitch's fraction `(key + tuning + 1) / 128`. Each note's volume and tuning expressions shape it,
//! and its Gain all of it, from the frame a change comes at; a VST3 host lists the two and the probe's own, Note Gain,
//! a note's own value of Gain. It reads MPE, in a zone the host's configuration message sets or its MPE turned on, a
//! lower one of 15 members. It takes a key, which its Key set to Listen adds to the output, a mono key to every
//! channel. Its state holds a level, which multiplies the output: the factory preset Soft halves it, through the bytes
//! the preset keeps beside its values. A state saved while Mark is on is marked: the plugin refuses to take it back,
//! before any of its parameters is set.
//!
//! Two controllers stand for what changes an instrument outside its editor, as a remote control or the plugin's own
//! work: turned on, `REMOTE_CONTROLLER` sets the Gain to `REMOTE_GAIN` as an edit the host is told of
//! (`ParameterEdits`), and `QUIET_CONTROLLER` sets the state's level to `QUIET_LEVEL` and tells the host the state
//! changed (`Notice::State`). The processor does either from the audio thread, at the change that turns the controller
//! on, of any channel: to half or more from less. They are controllers, not parameters, so that a host that sets the
//! parameters, whether it processes or not, reads the values it set.
//!
//! It plays three articulations (`SOUNDS`), or the nearest of them to the one a host tags a note with: two variations
//! of the core sound, the second at `SECOND_LEVEL` of the first, and a short one, silent after `SHORT_FRAMES`. A note
//! without a tag plays as the first.
//!
//! Its editor has a keyboard, whose notes start at the next block's first frame, and shows which notes sound.
//!
//! Its log says of the last note started whether the host gave it as played live (`Event::live`) and with which
//! articulation, and which scale and which chord the host's track last gave as events.

mod editor;
mod errors;
mod keys;

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use plugframe::articulation::{Articulation, ArticulationClass, Articulations, Stroke};
use plugframe::mpe::{Mpe, Zone};
use plugframe::voices::VoiceAllocator;
use plugframe::{
    Automation, Block, Buses, Chord, Editor, Event, Expression, HostNotifier, Layout, Message,
    Note, NoteExpressionLane, Notice, Param, Parameter, ParameterEdits, Parameters, Plugin,
    PluginError, Preset, Processor, Range, Scale, Setup, StateKind, Worker, units,
};
use plugframe_clap::{ClapPlugin, features};
use plugframe_vst3::Vst3Plugin;

use keys::{Keys, Played};

const PARAMETERS: [Parameter; 6] = [
    Parameter::new("shape", "Shape", Range::Choice(&["Sine", "Level"]), 0.0),
    Parameter::new(
        "gain",
        "Gain",
        Range::Linear {
            min: -24.0,
            max: 0.0,
        },
        -12.0,
    )
    .with_unit("dB"),
    Parameter::new("key", "Key", Range::Choice(&["Off", "Listen"]), 0.0),
    Parameter::new("mark", "Mark", Range::Toggle, 0.0)
        .with_automation(Automation::NotAutomatable)
        .excluded_from_presets(),
    Parameter::new("mpe", "MPE", Range::Toggle, 0.0).with_automation(Automation::NotAutomatable),
    Parameter::new(
        "voices",
        "Voices",
        Range::Steps {
            min: 1,
            max: VOICES as i32,
        },
        VOICES as f64,
    )
    .with_automation(Automation::NotAutomatable),
];
/// Shape's choice: `SHAPE_SINE`, or `SHAPE_LEVEL`, a level that tells which notes play.
pub const SHAPE: Param<usize> = Param::new(&PARAMETERS, 0);
pub const SHAPE_SINE: usize = 0;
pub const SHAPE_LEVEL: usize = 1;
/// The gain in dB, applied from the frame it changes at.
pub const GAIN: Param<f64> = Param::new(&PARAMETERS, 1);
/// The key's choice: Off, or `KEY_LISTEN`, the key added to the output.
pub const KEY: Param<usize> = Param::new(&PARAMETERS, 2);
pub const KEY_LISTEN: usize = 1;
/// While on, a project's state is saved marked, and the plugin refuses to take it back.
pub const MARK: Param<bool> = Param::new(&PARAMETERS, 3);
/// Turned on, sets MPE's lower zone to 15 members; turned off, to none.
pub const MPE: Param<bool> = Param::new(&PARAMETERS, 4);
/// How many notes play at once, at most `VOICES`.
pub const VOICE_LIMIT: Param<i32> = Param::new(&PARAMETERS, 5);
/// The controller, MIDI's undefined 85, that, turned on, sets the Gain to `REMOTE_GAIN` as an edit from outside the
/// editor.
pub const REMOTE_CONTROLLER: u8 = 85;
/// The Gain, in dB, the remote controller sets.
pub const REMOTE_GAIN: f64 = -3.0;
/// The controller, MIDI's undefined 86, that, turned on, sets the state's level to `QUIET_LEVEL` and tells the host
/// the state changed.
pub const QUIET_CONTROLLER: u8 = 86;
/// The level the quiet controller sets.
pub const QUIET_LEVEL: f32 = 0.25;
/// The host's bypass, which plugframe adds after the plugin's parameters.
pub const BYPASS: Param<bool> = Param::bypass(&PARAMETERS);

/// The factory preset Soft, playing levels, whose state halves the level.
pub const PRESETS: [Preset; 1] = [Preset::new(
    "soft",
    "Soft",
    &[("shape", SHAPE_LEVEL as f64), ("gain", -18.0)],
)];
/// The level Soft's state holds.
pub const SOFT_LEVEL: f32 = 0.5;

/// How many notes play at once at most.
pub const VOICES: usize = 8;

/// The number of the probe's own note expression, a note's own Gain in place of the parameter's.
pub const NOTE_GAIN: u8 = 0;

/// The articulations the probe plays.
pub const SOUNDS: Articulations = Articulations::new()
    .with(ArticulationClass::Core, 0, 2)
    .with(ArticulationClass::Short, 0, 1);
/// How loud the core sound's second variation is beside its first.
pub const SECOND_LEVEL: f32 = 0.5;
/// How long the short sound lasts, in samples: 0.1 seconds at 48 kHz, told from a held note by ear.
pub const SHORT_FRAMES: u32 = 4_800;

/// How often the worker looks for a note, a scale or a chord to log.
const LOG_INTERVAL: Duration = Duration::from_millis(100);

/// The classes of articulations, each by its place in `packed`.
const CLASSES: [ArticulationClass; 14] = [
    ArticulationClass::Core,
    ArticulationClass::Short,
    ArticulationClass::Repeat,
    ArticulationClass::Trill,
    ArticulationClass::Color,
    ArticulationClass::Gesture,
    ArticulationClass::Run,
    ArticulationClass::Effect,
    ArticulationClass::Own(0),
    ArticulationClass::Own(1),
    ArticulationClass::Own(2),
    ArticulationClass::Own(3),
    ArticulationClass::Own(4),
    ArticulationClass::Own(5),
];

/// How many bits `packed` gives.
const PACKED_BITS: u32 = 18;

/// `articulation` as bits: from the lowest on its class's place in `CLASSES`, past them for none, its kind and its
/// variation in 4 each, its string in 3, its stroke in 2, and whether it restarts the round robin in 1.
fn packed(articulation: Option<Articulation>) -> u64 {
    let Some(articulation) = articulation else {
        return CLASSES.len() as u64;
    };
    let class = CLASSES
        .iter()
        .position(|&class| class == articulation.class())
        .unwrap_or(CLASSES.len());
    let stroke = match articulation.stroke() {
        None => 0,
        Some(Stroke::Down) => 1,
        Some(Stroke::Up) => 2,
    };
    class as u64
        | u64::from(articulation.kind()) << 4
        | u64::from(articulation.variation()) << 8
        | u64::from(articulation.string().unwrap_or(0)) << 12
        | stroke << 15
        | u64::from(articulation.restarts_round_robin()) << 17
}

/// What the log says of the articulation `packed` gave as `bits`.
fn articulation_text(bits: u64) -> String {
    let Some(class) = CLASSES.get((bits & 0x0F) as usize) else {
        return "without an articulation".to_owned();
    };
    let mut text = format!(
        "with the articulation {class:?} {}, variation {}",
        bits >> 4 & 0x0F,
        bits >> 8 & 0x0F
    );
    match bits >> 12 & 0x07 {
        0 => {}
        string => text.push_str(&format!(", string {string}")),
    }
    match bits >> 15 & 0x03 {
        1 => text.push_str(", down"),
        2 => text.push_str(", up"),
        _ => {}
    }
    if bits >> 17 & 1 == 1 {
        text.push_str(", restarting the round robin");
    }
    text
}

/// The last note started, for the worker to log: from the lowest bit on its key in 7, its channel in 4, whether it is
/// played live in 1, its articulation in `PACKED_BITS`, and how many notes started, which tells it from the one before.
/// 0 before any.
#[derive(Default)]
struct LastNote(AtomicU64);

impl LastNote {
    fn set(&self, note: Note, live: bool, started: u64) {
        let articulation = packed(note.articulation);
        let note = u64::from(note.key & 0x7F) | u64::from(note.channel & 0x0F) << 7;
        self.0.store(
            note | u64::from(live) << 11 | articulation << 12 | started << (12 + PACKED_BITS),
            Ordering::Relaxed,
        );
    }

    /// Logs the note, if it is not the one `logged` holds, which it then does.
    fn log(&self, logged: &mut u64) {
        let last = self.0.load(Ordering::Relaxed);
        if last != *logged {
            *logged = last;
            log::info!(
                "The last note, key {} on channel {}, is {}, {}",
                last & 0x7F,
                (last >> 7 & 0x0F) + 1,
                if last >> 11 & 1 == 1 {
                    "live"
                } else {
                    "not live"
                },
                articulation_text(last >> 12 & ((1 << PACKED_BITS) - 1))
            );
        }
    }
}

/// The last scale and the last chord the host gave as events, for the worker to log: the notes in the lowest 16 bits,
/// then a chord's bass and the root, 8 bits each, then 1, which tells it from the 0 before any.
#[derive(Default)]
struct LastHarmony {
    scale: AtomicU64,
    chord: AtomicU64,
}

impl LastHarmony {
    fn set_scale(&self, scale: Scale) {
        let scale = u64::from(scale.notes()) | u64::from(scale.root()) << 24 | 1 << 32;
        self.scale.store(scale, Ordering::Relaxed);
    }

    fn set_chord(&self, chord: Chord) {
        let bass = u64::from(chord.bass()) << 16;
        let chord = u64::from(chord.notes()) | bass | u64::from(chord.root()) << 24 | 1 << 32;
        self.chord.store(chord, Ordering::Relaxed);
    }

    /// Logs the scale and the chord that are not the ones `logged` holds, which it then does.
    fn log(&self, logged: &mut (u64, u64)) {
        let scale = self.scale.load(Ordering::Relaxed);
        if scale != logged.0 {
            logged.0 = scale;
            log::info!(
                "The last scale has root {} and notes {:#05x}",
                scale >> 24 & 0xFF,
                scale & 0xFFFF
            );
        }
        let chord = self.chord.load(Ordering::Relaxed);
        if chord != logged.1 {
            logged.1 = chord;
            log::info!(
                "The last chord has root {}, bass {} and notes {:#05x}",
                chord >> 24 & 0xFF,
                chord >> 16 & 0xFF,
                chord & 0xFFFF
            );
        }
    }
}

/// What a state starts with; then the level, an `f32`'s bytes in little-endian order, then 1 for a marked state or 0.
pub const STATE_MARK: &[u8; 4] = b"PfIn";

/// A state of `level`, marked or not.
fn state_bytes(level: f32, marked: bool) -> Vec<u8> {
    let mut bytes = STATE_MARK.to_vec();
    bytes.extend_from_slice(&level.to_le_bytes());
    bytes.push(u8::from(marked));
    bytes
}

/// The level and the mark a state's `bytes` hold.
fn read_state(bytes: &[u8]) -> Result<(f32, bool), PluginError> {
    let rest = bytes
        .strip_prefix(&STATE_MARK[..])
        .filter(|rest| rest.len() == 5)
        .ok_or(errors::STATE_UNREAD)?;
    let level = f32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
    if !level.is_finite() || rest[4] > 1 {
        return Err(errors::STATE_UNREAD.into());
    }
    Ok((level, rest[4] == 1))
}

/// The level a state's `bytes` hold, refusing a marked state.
fn unmarked(bytes: &[u8]) -> Result<f32, PluginError> {
    let (level, marked) = read_state(bytes)?;
    if marked {
        return Err(
            "the state was saved marked, and the instrument probe refuses to take it back".into(),
        );
    }
    Ok(level)
}

pub struct ProbeInstrument {
    /// The level the state holds, as the bits of an `f32`.
    level: Arc<AtomicU32>,
    /// Whether the state is saved marked: Mark's value as the last processor saw it.
    marked: Arc<AtomicU32>,
    edits: OnceLock<ParameterEdits>,
    notifier: OnceLock<HostNotifier>,
    /// What the editor's keyboard plays and shows.
    keys: Arc<Keys>,
}

impl ProbeInstrument {
    /// Takes back a state's `bytes`, refusing one that is marked.
    fn take(&self, bytes: &[u8]) -> Result<(), PluginError> {
        let level = unmarked(bytes)?;
        self.level.store(level.to_bits(), Ordering::Relaxed);
        Ok(())
    }
}

impl Plugin for ProbeInstrument {
    const NAME: &'static str = "plugframe Probe Instrument";
    const VENDOR: &'static str = "plugframe";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");
    const PARAMETERS: &'static [Parameter] = &PARAMETERS;
    const PRESETS: &'static [Preset] = &PRESETS;
    const BUSES: &'static [Buses] = &[
        Buses::instrument(Layout::Stereo),
        Buses::instrument(Layout::Mono),
    ];
    const SIDECHAIN: bool = true;
    const MIDI_INPUT: bool = true;
    const MPE: bool = true;
    const NOTE_EXPRESSIONS: &'static [NoteExpressionLane] = &[
        NoteExpressionLane::new(Expression::Volume),
        NoteExpressionLane::new(Expression::Tuning),
        NoteExpressionLane::custom(NOTE_GAIN, "Note Gain").with_parameter("gain"),
    ];
    const VOICES: u32 = VOICES as u32;
    const OVERLAPPING_NOTES: bool = true;
    const ARTICULATIONS: bool = true;

    type Processor = InstrumentProcessor;

    fn new() -> Self {
        ProbeInstrument {
            level: Arc::new(AtomicU32::new(1f32.to_bits())),
            marked: Arc::default(),
            edits: OnceLock::new(),
            notifier: OnceLock::new(),
            keys: Arc::default(),
        }
    }

    fn set_host_notifier(&self, notifier: HostNotifier) {
        let _ = self.notifier.set(notifier);
    }

    fn set_parameter_edits(&self, edits: ParameterEdits) {
        let _ = self.edits.set(edits);
    }

    fn processor(
        &self,
        setup: &Setup,
        _parameters: &Parameters,
    ) -> Result<InstrumentProcessor, PluginError> {
        let last_note = Arc::new(LastNote::default());
        let noted = Arc::clone(&last_note);
        let harmony = Arc::new(LastHarmony::default());
        let told = Arc::clone(&harmony);
        let mut logged = 0;
        let mut harmony_logged = (0, 0);
        let worker = Worker::spawn(
            "plugframe probe instrument",
            LOG_INTERVAL,
            LOG_INTERVAL,
            move || {
                noted.log(&mut logged);
                told.log(&mut harmony_logged);
                false
            },
        )?;
        Ok(InstrumentProcessor {
            mpe: Mpe::new(),
            zone: false,
            limit: VOICES as i32,
            playing: Playing {
                sample_rate: setup.sample_rate,
                allocator: VoiceAllocator::new(VOICES),
                voices: [Voice::default(); VOICES],
                started: 0,
                level: Arc::clone(&self.level),
                edits: self.edits.get().cloned().unwrap_or_default(),
                notifier: self.notifier.get().cloned().unwrap_or_default(),
                remote: false,
                quiet: false,
                last_note,
                harmony,
            },
            marked: Arc::clone(&self.marked),
            played: Played::new(self.keys.queue()),
            keys: Arc::clone(&self.keys),
            _worker: worker,
        })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::editor(Arc::clone(&self.keys))))
    }

    fn voices(&self, parameters: &Parameters) -> u32 {
        parameters.value(VOICE_LIMIT).unsigned_abs()
    }

    fn articulations(&self, _channel: u8, _parameters: &Parameters) -> Articulations {
        SOUNDS
    }

    fn save(&self, _kind: StateKind) -> Vec<u8> {
        state_bytes(
            f32::from_bits(self.level.load(Ordering::Relaxed)),
            self.marked.load(Ordering::Relaxed) != 0,
        )
    }

    fn restore(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
        self.take(bytes)
    }

    fn check_state(&self, bytes: &[u8], _kind: StateKind) -> Result<(), PluginError> {
        unmarked(bytes).map(|_| ())
    }

    fn preset_state(&self, preset: usize) -> Option<Vec<u8>> {
        (preset == 0).then(|| state_bytes(SOFT_LEVEL, false))
    }
}

impl Vst3Plugin for ProbeInstrument {
    const CLASS_ID: [u32; 4] = [0x5046_5052, 0x4F42_0003, 0x2B7E_91C4, 0xD05A_6F13];
    const SUBCATEGORIES: &'static str = "Instrument|Synth";
}

impl ClapPlugin for ProbeInstrument {
    const ID: &'static str = "dev.plugframe.probe.instrument";
    const DESCRIPTION: &'static str =
        "Plays notes as sines, or as levels that tell which notes play";
    const FEATURES: &'static [&'static std::ffi::CStr] = &[features::SYNTHESIZER];
}

/// What a voice keeps of the note it plays.
#[derive(Clone, Copy)]
struct Voice {
    /// Its volume expression, a linear gain.
    volume: f32,
    /// Its tuning expression, in semitones.
    tuning: f32,
    /// Its own Gain, a linear gain, once its expression sets it.
    gain: Option<f32>,
    /// Where its sine is, in turns.
    phase: f64,
    /// How loud its articulation is, a linear gain.
    level: f32,
    /// How many frames it goes on sounding, for the short sound; `None` until the note ends.
    left: Option<u32>,
}

impl Voice {
    /// As a note starts with `articulation`, played as the nearest of `SOUNDS`.
    fn articulated(articulation: Option<Articulation>) -> Self {
        let Some(sound) = articulation.map(|articulation| SOUNDS.nearest(articulation)) else {
            return Self::default();
        };
        Self {
            level: if sound.variation() == 1 {
                SECOND_LEVEL
            } else {
                1.0
            },
            left: (sound.class() == ArticulationClass::Short).then_some(SHORT_FRAMES),
            ..Self::default()
        }
    }
}

impl Default for Voice {
    /// As a note without an articulation starts.
    fn default() -> Self {
        Self {
            volume: 1.0,
            tuning: 0.0,
            gain: None,
            phase: 0.0,
            level: 1.0,
            left: None,
        }
    }
}

/// The voices, sounding from the frame of each event. It allocates nothing as it processes.
pub struct InstrumentProcessor {
    mpe: Mpe,
    /// Whether MPE is on, as the processor last saw it.
    zone: bool,
    /// Voices, as the processor last saw it.
    limit: i32,
    playing: Playing,
    marked: Arc<AtomicU32>,
    /// The keys played on the editor's keyboard, and where it reads which notes sound.
    played: Played,
    keys: Arc<Keys>,
    /// Logs the last note, scale and chord, until the processor is dropped.
    _worker: Worker,
}

/// The voices, and what the messages change beside them.
struct Playing {
    sample_rate: f64,
    allocator: VoiceAllocator,
    voices: [Voice; VOICES],
    /// How many notes it started.
    started: u64,
    level: Arc<AtomicU32>,
    edits: ParameterEdits,
    notifier: HostNotifier,
    /// Whether the remote controller is on, as the processor last saw it.
    remote: bool,
    /// Whether the quiet controller is on, as the processor last saw it.
    quiet: bool,
    last_note: Arc<LastNote>,
    harmony: Arc<LastHarmony>,
}

impl Playing {
    fn start(&mut self, note: Note, live: bool) {
        let voice = self.allocator.start(note).voice;
        self.voices[voice] = Voice::articulated(note.articulation);
        self.started += 1;
        self.last_note.set(note, live, self.started);
    }

    /// Ends the notes `note` names, at once.
    fn end(&mut self, note: Note) {
        self.allocator.stop(note, |_| {});
        for voice in 0..VOICES {
            if !self.allocator.is_held(voice) {
                self.allocator.free(voice);
            }
        }
    }

    /// Takes a message, played live or not.
    fn take(&mut self, message: Message<'_>, live: bool) {
        match message {
            Message::NoteOn(note) => self.start(note, live),
            Message::NoteOff(note) => self.end(note),
            Message::Expression(expression) => {
                let voices =
                    self.allocator
                        .of_note(expression.id, expression.channel, expression.key);
                for voice in voices {
                    let voice = &mut self.voices[voice];
                    match expression.kind {
                        Expression::Volume => voice.volume = expression.value,
                        Expression::Tuning => voice.tuning = expression.value,
                        Expression::Custom(NOTE_GAIN) => {
                            let db = PARAMETERS[GAIN.index()].plain(f64::from(expression.value));
                            voice.gain = Some(units::db_to_gain(db) as f32);
                        }
                        _ => {}
                    }
                }
            }
            Message::ControlChange {
                controller, value, ..
            } => {
                let on = value >= 0.5;
                if controller == REMOTE_CONTROLLER {
                    if on && !self.remote {
                        self.edits.begin(GAIN);
                        self.edits.set_value(GAIN, REMOTE_GAIN);
                        self.edits.end(GAIN);
                    }
                    self.remote = on;
                } else if controller == QUIET_CONTROLLER {
                    if on && !self.quiet {
                        self.level.store(QUIET_LEVEL.to_bits(), Ordering::Relaxed);
                        self.notifier.notify(Notice::State);
                    }
                    self.quiet = on;
                }
            }
            Message::Scale(scale) => self.harmony.set_scale(scale),
            Message::Chord(chord) => self.harmony.set_chord(chord),
            _ => {}
        }
    }

    /// The voices' sum at the next frame, each advanced by it and at `gain`, or its own.
    fn next(&mut self, level: bool, gain: f32) -> f32 {
        let mut sum = 0.0;
        for (index, voice) in self.voices.iter_mut().enumerate() {
            let Some(note) = self.allocator.note(index) else {
                continue;
            };
            match &mut voice.left {
                Some(0) => continue,
                Some(left) => *left -= 1,
                None => {}
            }
            let pitch = f64::from(note.key) + f64::from(voice.tuning);
            let amplitude = note.velocity * voice.volume * voice.level * voice.gain.unwrap_or(gain);
            if level {
                sum += amplitude * (pitch as f32 + 1.0) / 128.0;
                continue;
            }
            let frequency = units::key_to_hz(pitch);
            sum += amplitude * (voice.phase * TAU).sin() as f32;
            voice.phase = (voice.phase + frequency / self.sample_rate).fract();
        }
        sum
    }
}

impl InstrumentProcessor {
    fn take(&mut self, event: Event<'_>) {
        self.mpe.read(event.message, |message| {
            self.playing.take(message, event.live);
        });
    }
}

impl Processor for InstrumentProcessor {
    fn process(&mut self, block: &mut Block<'_, '_>) {
        let zone = block.value(MPE);
        if zone != self.zone {
            self.zone = zone;
            self.mpe.set_zone(Zone::Lower, if zone { 15 } else { 0 });
        }
        let limit = block.value(VOICE_LIMIT);
        if limit != self.limit {
            self.limit = limit;
            self.playing
                .allocator
                .set_limit(limit.unsigned_abs() as usize);
            self.playing.notifier.notify(Notice::Voices);
        }
        self.marked
            .store(u32::from(block.value(MARK)), Ordering::Relaxed);
        let gain = units::db_to_gain(block.value(GAIN)) as f32;
        let level = block.value(SHAPE) == SHAPE_LEVEL;
        let key = block
            .key()
            .filter(|_| block.value(KEY) == KEY_LISTEN)
            .unwrap_or_default();
        let ends = block.starts_over() || !block.editor_open();
        self.played
            .take(ends, |message| self.playing.take(message, true));
        let events = block.events();
        let mut events = events.iter().peekable();
        let frames = block.frames();
        let channels = block.channels();
        for frame in 0..frames {
            while let Some(event) = events.next_if(|event| event.offset <= frame) {
                self.take(event);
            }
            // The quiet controller changes the level at its frame.
            let sample = f32::from_bits(self.playing.level.load(Ordering::Relaxed))
                * self.playing.next(level, gain);
            for (index, channel) in channels.iter_mut().enumerate() {
                let keyed = key
                    .get(index.min(key.len().saturating_sub(1)))
                    .map_or(0.0, |key| key[frame]);
                channel[frame] = sample + keyed;
            }
        }
        for event in events {
            self.take(event);
        }
        self.keys.show_notes(&self.playing.allocator);
    }

    /// Ends every note.
    fn reset(&mut self) {
        self.playing.allocator.clear();
        self.mpe.reset();
        self.keys.show_notes(&self.playing.allocator);
    }
}

plugframe_vst3::export!(ProbeInstrument);
plugframe_clap::export!(ProbeInstrument);
plugframe_glue::export!(ProbeInstrument);
